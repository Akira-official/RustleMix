//! Devices and volumes through PulseAudio, or PipeWire's stand-in for it.
//!
//! `pactl` comes with every desktop that uses either. A thread keeps an
//! up-to-date copy of its answer, so the window never waits for it.

use super::{AppSession, Device, Fader, MIC_CABLE, MIC_SOURCE, MixPlan, PLAY_CABLE, SYSTEM_SOUNDS};
use crate::system;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

type Result<T> = std::result::Result<T, String>;

const TALK_CABLE: &str = "rustlemix_talk";
/// PulseAudio's number for full volume.
const FULL: f64 = 65_536.0;

#[derive(Default)]
struct Node {
    index: u64,
    device: Device,
    level: Fader,
    db: f32,
    channels: usize,
    /// What an output is playing, listed as if it were a microphone.
    monitor: bool,
}

struct Stream {
    index: u64,
    exe: String,
    pid: u32,
    level: Fader,
    channels: usize,
}

#[derive(Default)]
struct State {
    sinks: Vec<Node>,
    sources: Vec<Node>,
    playing: Vec<Stream>,
    /// Source number and app name.
    recording: Vec<(u64, String)>,
    sink: String,
    source: String,
    pipewire: bool,
    /// How many volume changes were made here. A reading begun before one is out of date.
    changes: u64,
}

pub struct Mixer {
    state: Arc<Mutex<State>>,
    /// Streams that already had the user's remembered level applied.
    greeted: RefCell<HashSet<u64>>,
}

/// Written on each device, to tell one copy's from another's.
fn made_by(pid: u32) -> String {
    format!("rustlemix.pid={pid}")
}

fn pactl(args: &[&str]) -> Result<String> {
    let out = system::quiet("pactl").env("LC_ALL", "C.UTF-8").args(args).output().map_err(|_| "pactl was not found. Install pulseaudio-utils.")?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

fn ask(args: &[&str]) -> Result<Value> {
    let text = pactl(&[&["--format=json"], args].concat())?;
    serde_json::from_str(&text).map_err(|e| format!("The sound system's answer could not be read: {e}"))
}

fn level(v: &Value) -> (Fader, f32, usize) {
    let channels: Vec<&Value> = v["volume"].as_object().map(|o| o.values().collect()).unwrap_or_default();
    let loudest = channels.iter().filter_map(|c| c["value"].as_f64()).fold(0.0, f64::max);
    // "-6.02 dB"; silence is "-inf dB".
    let db = channels.iter().filter_map(|c| c["db"].as_str()?.split_whitespace().next()?.parse::<f32>().ok()).fold(f32::NEG_INFINITY, f32::max);
    (Fader { volume: (loudest / FULL) as f32, muted: v["mute"].as_bool().unwrap_or(false) }, db.max(-96.0), channels.len().max(1))
}

fn node(v: &Value) -> Option<Node> {
    let id = v["name"].as_str()?.to_owned();
    let name = v["description"].as_str().filter(|d| !d.is_empty() && *d != "(null)").unwrap_or(&id).to_owned();
    let (level, db, channels) = level(v);
    let monitor = id.ends_with(".monitor");
    Some(Node { index: v["index"].as_u64()?, device: Device { id, name }, level, db, channels, monitor })
}

/// The program behind a stream. Windows games run inside Wine, which names them itself.
fn app(v: &Value) -> Option<(String, u32)> {
    let p = &v["properties"];
    let text = |key: &str| p[key].as_str().map(str::trim).filter(|t| !t.is_empty());
    let (shown, binary) = (text("application.name"), text("application.process.binary"));
    let pid = text("application.process.id").and_then(|t| t.parse().ok()).unwrap_or(0);
    let mine = std::process::id();
    if pid == mine || shown.is_some_and(|n| n == format!("cpal-pulseaudio-{mine}")) {
        return None;
    }
    if text("media.role") == Some("event") {
        return Some((SYSTEM_SOUNDS.to_owned(), 0));
    }
    // Modules that only join devices together are not apps.
    let name = match binary {
        Some(b) if b.starts_with("wine") => shown.or(binary),
        _ => binary.or(shown),
    }?;
    Some((name.to_owned(), pid))
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn read() -> Result<State> {
    let info = ask(&["info"])?;
    let get = |kind: &str| ask(&["list", kind]);
    let (sinks, sources, inputs, outputs) = (get("sinks")?, get("sources")?, get("sink-inputs")?, get("source-outputs")?);
    let text = |key: &str| info[key].as_str().unwrap_or_default().to_owned();
    let playing = list(&inputs).filter_map(|v| {
        let (exe, pid) = app(v)?;
        let (level, _, channels) = level(v);
        let index = v["index"].as_u64()?;
        // Without a process number, use one no process can have.
        Some(Stream { index, exe, pid: if pid == 0 { 1 << 31 | index as u32 } else { pid }, level, channels })
    });
    Ok(State {
        sinks: list(&sinks).filter_map(node).collect(),
        sources: list(&sources).filter_map(node).collect(),
        playing: playing.collect(),
        recording: list(&outputs).filter_map(|v| Some((v["source"].as_u64()?, app(v)?.0))).collect(),
        sink: text("default_sink_name"),
        source: text("default_source_name"),
        pipewire: text("server_name").contains("PipeWire"),
        changes: 0,
    })
}

fn refresh(state: &Mutex<State>) -> Result<()> {
    let before = state.lock().unwrap().changes;
    let fresh = read()?;
    let mut held = state.lock().unwrap();
    if held.changes == before {
        *held = State { changes: before, ..fresh };
    }
    Ok(())
}

impl Mixer {
    pub fn new() -> Result<Self> {
        let state = Arc::new(Mutex::new(read()?));
        let weak = Arc::downgrade(&state);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(700));
                // Ends with the mixer it belongs to.
                let Some(state) = weak.upgrade() else { return };
                let _ = refresh(&state);
            }
        });
        Ok(Mixer { state, greeted: RefCell::default() })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Change something, then see the result at once.
    fn run(&self, args: &[&str]) -> Result<()> {
        pactl(args)?;
        refresh(&self.state)
    }

    /// Virtual devices need no driver here, so RustleMix makes its own: an
    /// output each for Play and Talk, and a microphone called RustleMix.
    pub fn make_cables(&self) {
        self.drop_cables();
        // PipeWire can hand over the sound before the volume is applied;
        // PulseAudio cannot, and `carrier_fades` says so.
        let mine = made_by(std::process::id());
        let sink = |id: &str, name: &str| {
            let (id, looks) = (format!("sink_name={id}"), format!("sink_properties=\"device.description='{name}' monitor.channel-volumes=false {mine}\""));
            let _ = pactl(&["load-module", "module-null-sink", &id, "rate=48000", "channels=2", &looks]);
        };
        sink(PLAY_CABLE, "RustleMix Play");
        sink(TALK_CABLE, "RustleMix Talk");
        sink(MIC_CABLE, "RustleMix Mic input");
        let _ = pactl(&["load-module", "module-remap-source", &format!("source_name={MIC_SOURCE}"), &format!("master={MIC_CABLE}.monitor"), &format!("source_properties=\"device.description=RustleMix {mine}\"")]);
        let _ = refresh(&self.state);
    }

    /// Remove only the devices RustleMix made.
    pub fn drop_cables(&self) {
        self.drop_made(|_| true);
    }

    /// Remove what one copy of RustleMix left behind. Returns false if a newer
    /// copy is open and has devices of its own.
    pub fn drop_cables_of(&self, pid: u32) -> bool {
        let mark = made_by(pid) + "\"";
        self.drop_made(|line| line.contains(&mark)) == 0
    }

    /// Returns how many of RustleMix's devices were kept.
    fn drop_made(&self, wanted: impl Fn(&str) -> bool) -> usize {
        let Ok(modules) = pactl(&["list", "short", "modules"]) else { return 0 };
        let ours = |line: &&str| line.split_whitespace().any(|w| matches!(w.split_once('='), Some(("sink_name" | "source_name", v)) if [PLAY_CABLE, TALK_CABLE, MIC_CABLE, MIC_SOURCE].contains(&v)));
        // The microphone reads from a sink, so the newest goes first.
        let (gone, kept): (Vec<_>, Vec<_>) = modules.lines().filter(ours).partition(|l| wanted(l));
        for line in gone.into_iter().rev() {
            let _ = pactl(&["unload-module", line.split_whitespace().next().unwrap_or_default()]);
        }
        let _ = refresh(&self.state);
        kept.len()
    }

    /// Whether a virtual output's own volume also turns down what is captured from it.
    pub fn carrier_fades(&self) -> bool {
        !self.state().pipewire
    }

    pub fn list(&self, input: bool) -> Vec<Device> {
        let state = self.state();
        let all = if input { &state.sources } else { &state.sinks };
        all.iter().filter(|n| !n.monitor).map(|n| n.device.clone()).collect()
    }

    /// Linux has one default for everything, so `calls` changes nothing.
    pub fn default_id(&self, input: bool, _calls: bool) -> Option<String> {
        let state = self.state();
        Some(if input { &state.source } else { &state.sink }).filter(|id| !id.is_empty()).cloned()
    }

    pub fn set_default(&self, id: &str, calls: bool) -> Result<()> {
        if calls {
            return Ok(());
        }
        let input = self.state().sources.iter().any(|n| n.device.id == id);
        self.run(&[if input { "set-default-source" } else { "set-default-sink" }, id])
    }

    /// RustleMix's own microphone already has its name.
    pub fn rename(&self, _id: &str, _name: &str) -> Result<()> {
        Ok(())
    }

    fn look<T>(&self, id: &str, take: impl Fn(&Node) -> T) -> Result<T> {
        let state = self.state();
        state.sinks.iter().chain(&state.sources).find(|n| n.device.id == id).map(take).ok_or("That device is not connected.".into())
    }

    pub fn device_level(&self, id: &str) -> Result<Fader> {
        self.look(id, |n| n.level)
    }

    /// How far a device's volume turns its sound down, in dB (0 is full).
    pub fn device_db(&self, id: &str) -> Result<f32> {
        self.look(id, |n| n.db)
    }

    pub fn set_device_level(&self, id: &str, fader: Fader) -> Result<()> {
        let fader = Fader { volume: fader.volume.clamp(0.0, 1.0), ..fader };
        let (kind, channels) = {
            let mut state = self.state();
            state.changes += 1;
            let input = state.sources.iter().any(|n| n.device.id == id);
            let State { sinks, sources, .. } = &mut *state;
            let node = sinks.iter_mut().chain(sources).find(|n| n.device.id == id).ok_or("That device is not connected.")?;
            node.level = fader;
            node.db = if fader.volume > 0.0 { (60.0 * fader.volume.log10()).max(-96.0) } else { -96.0 };
            (if input { "source" } else { "sink" }, node.channels)
        };
        send(kind, id, fader, channels)
    }

    pub fn master(&self) -> Result<Fader> {
        let id = self.state().sink.clone();
        self.device_level(&id)
    }

    pub fn set_master(&self, fader: Fader) -> Result<()> {
        let id = self.state().sink.clone();
        self.set_device_level(&id, fader)
    }

    pub fn mic(&self) -> Result<Fader> {
        let id = self.state().source.clone();
        self.device_level(&id)
    }

    pub fn set_mic(&self, fader: Fader) -> Result<()> {
        let id = self.state().source.clone();
        self.set_device_level(&id, fader)
    }

    /// Flip the default microphone's mute and return the new state.
    pub fn toggle_mic(&self) -> Result<bool> {
        let now = self.mic()?;
        self.set_mic(Fader { muted: !now.muted, ..now })?;
        Ok(!now.muted)
    }

    /// Apps recording from this microphone right now, except RustleMix itself.
    pub fn listeners(&self, id: &str) -> Vec<String> {
        let state = self.state();
        let Some(index) = state.sources.iter().find(|n| n.device.id == id).map(|n| n.index) else { return vec![] };
        let mut found: Vec<String> = state.recording.iter().filter(|(source, _)| *source == index).map(|(_, app)| app.clone()).collect();
        found.sort();
        found.dedup();
        found
    }

    /// Apps making sound. Linux does not report how loud each one is.
    pub fn sessions(&self) -> Result<Vec<AppSession>> {
        let state = self.state();
        let session = |s: &Stream| AppSession { exe: s.exe.clone(), pid: s.pid, volume: s.level.volume.min(1.0), muted: s.level.muted, peak: 0.0 };
        let mut found: Vec<_> = state.playing.iter().map(session).collect();
        found.sort_by_key(|s| (s.exe.to_lowercase(), s.pid));
        Ok(found)
    }

    fn write(&self, index: u64, fader: Fader) -> Result<()> {
        let fader = Fader { volume: fader.volume.clamp(0.0, 1.0), ..fader };
        let channels = {
            let mut state = self.state();
            let Some(stream) = state.playing.iter_mut().find(|s| s.index == index) else { return Ok(()) };
            // Each change starts a program, so leave alone what is already right.
            if (stream.level.volume - fader.volume).abs() < 0.004 && stream.level.muted == fader.muted {
                return Ok(());
            }
            stream.level = fader;
            let channels = stream.channels;
            state.changes += 1;
            channels
        };
        // An app can close between listing and use, so skip it rather than fail.
        let _ = send("sink-input", &index.to_string(), fader, channels);
        Ok(())
    }

    pub fn set_app(&self, pid: u32, fader: Fader) -> Result<()> {
        let streams: Vec<u64> = self.state().playing.iter().filter(|s| s.pid == pid).map(|s| s.index).collect();
        streams.into_iter().try_for_each(|i| self.write(i, fader))
    }

    /// Push group levels, and the user's own app levels, to every app. With the
    /// group mix off, each app is set only once, when its sound first appears,
    /// so changes made elsewhere are left alone.
    pub fn apply(&self, plan: &MixPlan) -> Result<()> {
        if !plan.on && plan.levels.is_empty() {
            return Ok(());
        }
        let streams: Vec<(u64, String)> = self.state().playing.iter().map(|s| (s.index, s.exe.clone())).collect();
        let mut greeted = self.greeted.borrow_mut();
        for (index, exe) in streams {
            let own = plan.app_level(&exe);
            if plan.on {
                let (group, own) = (plan.level(plan.group_of(&exe)), own.unwrap_or_default());
                self.write(index, Fader { volume: group.volume * own.volume, muted: group.muted || own.muted })?;
            } else if let Some(own) = own
                && greeted.insert(index)
            {
                self.write(index, own)?;
            }
        }
        Ok(())
    }
}

fn send(kind: &str, id: &str, fader: Fader, channels: usize) -> Result<()> {
    let volume = ((f64::from(fader.volume) * FULL).round() as u32).to_string();
    let each = vec![volume.as_str(); channels];
    pactl(&[&[format!("set-{kind}-volume").as_str(), id][..], &each].concat())?;
    pactl(&[&format!("set-{kind}-mute"), id, if fader.muted { "1" } else { "0" }])?;
    Ok(())
}

/// Names of apps with a window open, whether or not they play sound.
pub fn open_apps() -> Vec<String> {
    let mut found = HashMap::new();
    for pid in system::window_owners() {
        let path: Option<PathBuf> = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
        if let Some(name) = path.as_ref().and_then(|p| p.file_name()).filter(|_| pid != std::process::id()) {
            let name = name.to_string_lossy().trim_end_matches(" (deleted)").to_owned();
            found.insert(name.to_lowercase(), name);
        }
    }
    let mut names: Vec<String> = found.into_values().collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_pactl_says() {
        let v: Value = serde_json::from_str(
            r#"{"index":7,"name":"alsa_output.usb","description":"Headphones","mute":false,"volume":{"front-left":{"value":32768,"value_percent":"50%","db":"-18.06 dB"},"front-right":{"value":16384,"db":"-36.12 dB"}}}"#,
        )
        .unwrap();
        let n = node(&v).unwrap();
        assert_eq!((n.index, n.device.name.as_str(), n.level.volume, n.db, n.channels), (7, "Headphones", 0.5, -18.06, 2));
        let quiet: Value = serde_json::from_str(r#"{"mute":true,"volume":{"mono":{"value":0,"db":"-inf dB"}}}"#).unwrap();
        assert_eq!(level(&quiet), (Fader { volume: 0.0, muted: true }, -96.0, 1));
    }

    #[test]
    fn names_apps_by_program_and_skips_itself() {
        let made = |name: &str, binary: &str, pid: u32| serde_json::json!({"properties": {"application.name": name, "application.process.binary": binary, "application.process.id": pid.to_string()}});
        assert_eq!(app(&made("WEBRTC VoiceEngine", "Discord", 5)), Some(("Discord".into(), 5)));
        assert_eq!(app(&made("Nova.exe", "wine64-preloader", 6)), Some(("Nova.exe".into(), 6)));
        assert_eq!(app(&made("RustleMix", "rustlemix", std::process::id())), None);
        assert_eq!(app(&serde_json::json!({"properties": {"media.name": "Loopback"}})), None);
    }

    /// Loudest sample the RustleMix microphone hears over a second.
    fn heard() -> f32 {
        use cpal::traits::{DeviceTrait, StreamTrait};
        let (mic, cfg) = crate::lab::source("RustleMix", false).unwrap();
        let peak = Arc::new(Mutex::new(0f32));
        let held = peak.clone();
        let listen = move |data: &[f32], _: &cpal::InputCallbackInfo| {
            let mut p = held.lock().unwrap();
            *p = data.iter().fold(*p, |m, v| m.max(v.abs()));
        };
        let stream = mic.build_input_stream(cfg, listen, |e| println!("stream: {e}"), None).unwrap();
        stream.play().unwrap();
        std::thread::sleep(Duration::from_millis(700));
        *peak.lock().unwrap() = 0.0;
        std::thread::sleep(Duration::from_secs(1));
        *peak.lock().unwrap()
    }

    /// Sends a tone through RustleMix Play, the live channel and the RustleMix
    /// microphone, checks an app volume, then puts everything back.
    #[test]
    #[ignore = "uses a real sound server"]
    fn made_devices_carry_sound() {
        use crate::dsp::Tone;
        use crate::lab::Lab;
        let mixer = Mixer::new().unwrap();
        let before = (mixer.default_id(false, false), mixer.default_id(true, false));
        println!("server: PipeWire={} defaults={before:?}", mixer.state().pipewire);
        mixer.make_cables();
        // The helper of an older copy must leave these alone.
        assert!(!mixer.drop_cables_of(1) && mixer.list(true).iter().any(|d| d.id == MIC_SOURCE));
        let names = |input| mixer.list(input).into_iter().map(|d| d.name).collect::<Vec<_>>();
        println!("outputs {:?} inputs {:?}", names(false), names(true));
        assert!(mixer.list(false).iter().any(|d| d.id == PLAY_CABLE && d.is_virtual()));
        assert!(mixer.list(true).iter().any(|d| d.id == MIC_SOURCE));
        mixer.set_default(PLAY_CABLE, false).unwrap();
        mixer.set_default(MIC_SOURCE, false).unwrap();
        let now = (mixer.default_id(false, false), mixer.default_id(true, false));
        assert_eq!(now, (Some(PLAY_CABLE.into()), Some(MIC_SOURCE.into())));

        let sine = (0..48_000 * 12).map(|i| [0.25 * (i as f32 * 0.131).sin(); 2]).collect();
        let tone = Lab::play(sine, "RustleMix Play", Tone::default()).unwrap();
        let live = Lab::start("RustleMix Play", true, "RustleMix Mic input", Tone::default()).unwrap();
        let full = heard();
        mixer.set_device_level(PLAY_CABLE, Fader { volume: 0.5, muted: false }).unwrap();
        live.set_boost(if mixer.carrier_fades() { -mixer.device_db(PLAY_CABLE).unwrap() } else { 0.0 });
        let turned_down = heard();
        println!("heard {full:.3} at full volume, {turned_down:.3} at half, {} dropouts", live.dropouts());
        drop((tone, live));

        let mut other = std::process::Command::new("pacat").args(["--playback", "/dev/zero"]).spawn().unwrap();
        std::thread::sleep(Duration::from_secs(1));
        refresh(&mixer.state).unwrap();
        let app = mixer.sessions().unwrap().into_iter().find(|s| s.pid == other.id());
        mixer.set_app(other.id(), Fader { volume: 0.4, muted: true }).unwrap();
        refresh(&mixer.state).unwrap();
        let after = mixer.sessions().unwrap().into_iter().find(|s| s.pid == other.id());
        let _ = other.kill();
        let _ = other.wait();

        mixer.set_default(before.0.as_ref().unwrap(), false).unwrap();
        if let Some(mic) = &before.1 {
            mixer.set_default(mic, false).unwrap();
        }
        mixer.drop_cables();
        assert!(!mixer.list(false).iter().chain(&mixer.list(true)).any(|d| d.id.starts_with("rustlemix")));
        assert_eq!(mixer.default_id(false, false), before.0);
        assert!((0.2..0.3).contains(&full) && (0.2..0.3).contains(&turned_down));
        println!("{app:?} -> {after:?}");
        let after = after.unwrap();
        assert!(app.is_some_and(|a| a.exe == "pacat") && after.muted && (after.volume - 0.4).abs() < 0.01);
    }
}
