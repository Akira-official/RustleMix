//! A small local endpoint so games and scripts can report what happened.
//!
//! `POST http://127.0.0.1:48620/event` with `{"game": "...", "event": "..."}`

use serde::Deserialize;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::time::Duration;

pub const PORT: u16 = 48620;
const MAX_REQUEST: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct GameEvent {
    pub game: String,
    pub event: String,
}

pub struct EventServer {
    pub inbox: Receiver<GameEvent>,
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl EventServer {
    pub fn start(port: u16) -> std::io::Result<EventServer> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = listener.local_addr()?.port();
        let (send, inbox) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(stream) = stream {
                    let _ = answer(stream, &send);
                }
            }
        });
        Ok(EventServer { inbox, port, stop })
    }
}

impl Drop for EventServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the listener so it sees the flag.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

fn answer(mut stream: TcpStream, send: &Sender<GameEvent>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let status = match read_event(&mut stream) {
        Ok(event) => {
            let _ = send.send(event);
            "204 No Content"
        }
        Err(status) => status,
    };
    write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

fn read_event(stream: &mut impl Read) -> Result<GameEvent, &'static str> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).to_lowercase();
            if !head.starts_with("post /event ") {
                return Err("404 Not Found");
            }
            // Browsers add this header; web pages have no business sending events.
            if head.lines().any(|l| l.starts_with("origin:")) {
                return Err("403 Forbidden");
            }
            let size: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse().ok())
                .ok_or("411 Length Required")?;
            if size > MAX_REQUEST {
                return Err("413 Content Too Large");
            }
            let body = end + 4;
            if data.len() >= body + size {
                return serde_json::from_slice(&data[body..body + size]).map_err(|_| "400 Bad Request");
            }
        }
        if data.len() > MAX_REQUEST * 2 {
            return Err("413 Content Too Large");
        }
        match stream.read(&mut chunk) {
            Ok(n) if n > 0 => data.extend_from_slice(&chunk[..n]),
            _ => return Err("400 Bad Request"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(port: u16, request: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        let _ = s.read_to_string(&mut reply);
        reply
    }

    fn post(body: &str, extra: &str) -> String {
        format!("POST /event HTTP/1.1\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len())
    }

    #[test]
    fn accepts_events_and_refuses_the_rest() {
        let server = EventServer::start(0).unwrap();
        let good = r#"{"game":"Nova","event":"win"}"#;
        assert!(send(server.port, &post(good, "")).contains(" 204 "));
        assert_eq!(server.inbox.recv().unwrap(), GameEvent { game: "Nova".into(), event: "win".into() });
        assert!(send(server.port, &post(good, "Origin: https://example.com\r\n")).contains(" 403 "));
        assert!(send(server.port, &post("not json", "")).contains(" 400 "));
        assert!(send(server.port, "GET / HTTP/1.1\r\n\r\n").contains(" 404 "));
        assert!(send(server.port, "POST /event HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n").contains(" 413 "));
        assert!(server.inbox.try_recv().is_err());
    }
}
