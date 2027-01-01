//! Everything RustleMix asks of Linux besides sound.

use crate::settings::Action;
use crate::update::{Problem, VERSION};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, GrabMode, ModMask};

pub const NAME: &str = "Linux";
/// The file the updater looks for in a release.
pub const ASSET: &str = "RustleMix-linux-x86_64";
pub const PROGRAM_START: &[u8] = b"\x7fELF";
/// Regular, strong and display fonts, best first. egui's own font is the spare.
pub const FONTS: [&[&str]; 3] = [
    &["Inter-Regular.ttf", "Inter-Regular.otf", "NotoSans-Regular.ttf", "DejaVuSans.ttf"],
    &["Inter-SemiBold.ttf", "Inter-SemiBold.otf", "NotoSans-SemiBold.ttf", "NotoSans-Bold.ttf", "DejaVuSans-Bold.ttf"],
    &["Inter-SemiBold.ttf", "Inter-SemiBold.otf", "NotoSans-SemiBold.ttf", "NotoSans-Bold.ttf", "DejaVuSans-Bold.ttf"],
];

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// A folder from the desktop's own list, or the usual place for it.
fn base(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(usual))
}

pub fn font(file: &str) -> Option<Vec<u8>> {
    fn search(folder: &Path, file: &str, depth: u32) -> Option<Vec<u8>> {
        if let Ok(bytes) = std::fs::read(folder.join(file)) {
            return Some(bytes);
        }
        let inside = std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir());
        if depth == 0 { None } else { inside.into_iter().find_map(|p| search(&p, file, depth - 1)) }
    }
    ["/usr/share/fonts".into(), "/usr/local/share/fonts".into(), base("XDG_DATA_HOME", ".local/share").join("fonts")]
        .iter()
        .find_map(|f: &PathBuf| search(f, file, 3))
}

pub fn settings_folder() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config").join("rustlemix")
}

pub fn videos() -> PathBuf {
    home().join("Videos")
}

pub fn quiet(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

/// Open a folder, file or web page in the program the desktop uses for it.
pub fn open(path: &Path) {
    if let Ok(mut child) = Command::new("xdg-open").arg(path).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        // Collect it when it ends, so no finished process is left behind.
        std::thread::spawn(move || child.wait());
    }
}

fn on_wayland() -> bool {
    match std::env::var("XDG_SESSION_TYPE") {
        Ok(kind) if kind == "x11" || kind == "wayland" => kind == "wayland",
        _ => std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()),
    }
}

/// What ffmpeg should read to record a monitor.
pub fn screen(monitor: u32, fps: u32) -> Result<Vec<String>, String> {
    if on_wayland() {
        return Err("Clips need an X11 session for now. Choose \"Xorg\" or \"X11\" on the sign-in screen.".into());
    }
    let find = || {
        let (x, at) = x11rb::connect(None).ok()?;
        let root = x.setup().roots[at].root;
        let all = x.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
        all.get(monitor as usize).map(|m| (m.width & !1, m.height & !1, m.x, m.y))
    };
    let (w, h, left, top) = find().ok_or("That monitor was not found. Check the monitor number.")?;
    let display = std::env::var("DISPLAY").unwrap_or(":0".into());
    Ok(["-f", "x11grab", "-framerate", &fps.to_string(), "-video_size", &format!("{w}x{h}"), "-i", &format!("{display}+{left},{top}")].map(str::to_owned).to_vec())
}

pub fn free_bytes(folder: &Path) -> Option<u64> {
    let out = Command::new("df").args(["-B1", "--output=avail"]).arg(folder).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().nth(1)?.trim().parse().ok()
}

pub fn steam_root() -> Option<PathBuf> {
    let places = [".local/share/Steam", ".steam/steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam", "snap/steam/common/.local/share/Steam"];
    places.iter().map(|p| home().join(p)).find(|p| p.join("steamapps").is_dir())
}

/// The Epic launcher does not exist for Linux, so nothing is found here.
pub fn epic_manifests() -> PathBuf {
    PathBuf::from("/nonexistent")
}

/// The program file of every running process that can be read. Windows games
/// run inside Wine, so the files named on the command line count too.
pub fn process_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !entry.file_name().to_string_lossy().starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        paths.extend(std::fs::read_link(entry.path().join("exe")));
        let line = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let first = String::from_utf8_lossy(line.split(|b| *b == 0).next().unwrap_or_default()).replace('\\', "/");
        // Wine calls the whole disk "Z:".
        let first = first.strip_prefix("Z:").unwrap_or(&first);
        if first.starts_with('/') {
            paths.push(first.into());
        }
    }
    paths
}

pub fn make_runnable(file: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
}

/// GNOME and the desktops built on it have a switch for animations.
pub fn allows_motion() -> bool {
    let asked = Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "enable-animations"]).stderr(Stdio::null()).output();
    asked.map_or(true, |out| String::from_utf8_lossy(&out.stdout).trim() != "false")
}

/// Wait for another RustleMix to end, for at most `limit` milliseconds.
pub fn wait_for(pid: u32, limit: u32) {
    let start = Instant::now();
    let alive = || {
        // A process that ended but was not collected yet counts as gone.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        stat.rsplit(") ").next().is_some_and(|rest| !rest.is_empty() && !rest.starts_with('Z'))
    };
    while alive() && (limit == u32::MAX || start.elapsed() < Duration::from_millis(limit.into())) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn autostart() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config").join("autostart/rustlemix.desktop")
}

pub fn starts_by_itself() -> bool {
    autostart().exists()
}

pub fn set_starts_by_itself(on: bool) -> Result<(), String> {
    let file = autostart();
    let result = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // Inside the quotes, these characters need a backslash.
        let exe: String = exe.to_string_lossy().chars().flat_map(|c| "\"`$\\".contains(c).then_some('\\').into_iter().chain([c])).collect();
        let text = format!("[Desktop Entry]\nType=Application\nName=RustleMix\nExec=\"{exe}\" --background\n");
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/"))).and_then(|()| std::fs::write(file, text))
    } else {
        std::fs::remove_file(file)
    };
    result.map_err(|e| e.to_string())
}

/// Nothing to do: the virtual devices do not outlive a restart, and the sound
/// system then goes back to the real ones by itself.
pub fn repair_after_restart(_on: bool) -> Result<(), String> {
    Ok(())
}

pub(super) fn guard() {
    use std::os::unix::process::CommandExt;
    if let Ok(exe) = std::env::current_exe() {
        // In a group of its own, so closing a terminal does not end it too.
        let _ = Command::new(exe).args(["--guard", &std::process::id().to_string()]).process_group(0).spawn();
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Fetch over HTTPS, and never follow a link to an unencrypted address.
pub fn get(url: &str, limit: usize, mut so_far: impl FnMut(usize)) -> Result<Vec<u8>, Problem> {
    let problem = |e: ureq::Error| match e {
        ureq::Error::StatusCode(code) => Problem::Status(code.into()),
        other => Problem::Offline(other.to_string()),
    };
    let config = ureq::Agent::config_builder().https_only(true).timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(30))).build();
    let answer = ureq::Agent::new_with_config(config).get(url).header("User-Agent", format!("RustleMix/{VERSION}")).call().map_err(problem)?;
    let (mut body, mut all, mut part) = (answer.into_body().into_reader(), Vec::new(), vec![0u8; 64 << 10]);
    loop {
        let read = body.read(&mut part).map_err(|e| Problem::Offline(e.to_string()))?;
        if read == 0 {
            return Ok(all);
        }
        all.extend_from_slice(&part[..read]);
        if all.len() > limit {
            return Err(Problem::TooBig);
        }
        so_far(all.len());
    }
}

/// Process numbers behind the open windows, as far as X11 knows them.
pub fn window_owners() -> Vec<u32> {
    let read = || -> Option<Vec<u32>> {
        let (x, at) = x11rb::connect(None).ok()?;
        let root = x.setup().roots[at].root;
        let atom = |name: &str| Some(x.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
        let (windows, owner) = (atom("_NET_CLIENT_LIST")?, atom("_NET_WM_PID")?);
        let all = x.get_property(false, root, windows, AtomEnum::WINDOW, 0, 1024).ok()?.reply().ok()?;
        let pid = |w| x.get_property(false, w, owner, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()?.value32()?.next();
        Some(all.value32()?.filter_map(pid).collect())
    };
    let mut all = read().unwrap_or_default();
    all.sort_unstable();
    all.dedup();
    all
}

/// Global hotkeys, held until this is dropped.
#[derive(Default)]
pub struct Keys {
    stop: Arc<AtomicBool>,
}

impl Keys {
    /// Each letter goes with Ctrl and Alt. `heard` returns false to stop.
    /// Wayland lets no program listen for keys, so there every one is refused.
    pub fn listen(wanted: Vec<(Action, char)>, heard: impl Fn(Action) -> bool + Send + 'static) -> (Keys, Vec<char>) {
        let keys = Keys::default();
        let all: Vec<char> = wanted.iter().map(|(_, c)| *c).collect();
        if all.is_empty() || on_wayland() {
            return (keys, all);
        }
        let (stop, (ready, started)) = (keys.stop.clone(), channel());
        std::thread::spawn(move || {
            let Some((x, held, refused)) = grab(&wanted) else { return };
            let _ = ready.send(refused);
            let mut last: Option<(Action, Instant)> = None;
            while !stop.load(Ordering::Relaxed) {
                let Ok(event) = x.poll_for_event() else { return };
                let Some(event) = event else {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                };
                let Event::KeyPress(press) = event else { continue };
                let Some((_, action)) = held.iter().find(|(code, _)| *code == press.detail) else { continue };
                // A key held down repeats, but should count once.
                let again = last.is_some_and(|(a, t)| a == *action && t.elapsed() < Duration::from_millis(600));
                last = Some((*action, Instant::now()));
                if !again && !heard(*action) {
                    return;
                }
            }
        });
        let refused = started.recv().unwrap_or(all);
        (keys, refused)
    }
}

type Held = Vec<(u8, Action)>;

fn grab(wanted: &[(Action, char)]) -> Option<(x11rb::rust_connection::RustConnection, Held, Vec<char>)> {
    let (x, at) = x11rb::connect(None).ok()?;
    let root = x.setup().roots[at].root;
    let (first, last) = (x.setup().min_keycode, x.setup().max_keycode);
    let map = x.get_keyboard_mapping(first, last - first + 1).ok()?.reply().ok()?;
    let (mut held, mut refused) = (vec![], vec![]);
    for (action, key) in wanted {
        // Letters have the same number in X11 as in plain text.
        let symbol = key.to_ascii_lowercase() as u32;
        let code = map.keysyms.chunks(map.keysyms_per_keycode.max(1).into()).position(|row| row.contains(&symbol)).map(|i| first + i as u8);
        // Caps Lock and Num Lock must not get in the way.
        let taken = |code: u8| {
            [ModMask::default(), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2].into_iter().all(|extra| {
                let mods = ModMask::CONTROL | ModMask::M1 | extra;
                x.grab_key(false, root, mods, code, GrabMode::ASYNC, GrabMode::ASYNC).is_ok_and(|c| c.check().is_ok())
            })
        };
        match code.filter(|c| taken(*c)) {
            Some(code) => held.push((code, *action)),
            None => refused.push(*key),
        }
    }
    Some((x, held, refused))
}

impl Drop for Keys {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
