//! Saved settings, global hotkeys and the start-with-Windows switch.

use crate::aim::{ReactionScore, Score};
use crate::clips::ClipSettings;
use crate::dsp::Tone;
use crate::games::Game;
use crate::mixer::{MixPlan, Route};
use crate::presets::{self, Strip};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;

/// One processed channel. Empty device names mean the Windows default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StripSettings {
    pub preset: String,
    pub tone: Tone,
    pub source: String,
    pub output: String,
    pub starred: Vec<String>,
}

impl Default for StripSettings {
    fn default() -> Self {
        StripSettings {
            preset: "Flat".into(),
            tone: Tone::default(),
            source: String::new(),
            output: String::new(),
            starred: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub night: bool,
    /// Animations and the light that follows the mouse.
    pub motion: bool,
    /// Look for new versions now and then. Installing always waits for a click.
    pub look_for_updates: bool,
    /// Send the whole computer through Play whenever RustleMix runs.
    pub whole_on: bool,
    /// How to put the Windows outputs back. Only set while they are changed.
    pub route: Option<Route>,
    /// Offer the Mic channel to other apps whenever RustleMix runs.
    pub mic_on: bool,
    pub mic_route: Option<Route>,
    pub reactions: Vec<ReactionScore>,
    pub mix: MixPlan,
    pub strips: BTreeMap<Strip, StripSettings>,
    /// Presets the user saved, by name.
    pub profiles: BTreeMap<String, Tone>,
    pub clips: ClipSettings,
    pub clip_on_loud: bool,
    pub loud_level: f32,
    pub clip_on_event: bool,
    pub event_names: String,
    pub games: Vec<Game>,
    pub game_profiles: BTreeMap<String, String>,
    pub hotkeys: Hotkeys,
    pub scores: Vec<Score>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            night: true,
            motion: true,
            look_for_updates: true,
            whole_on: true,
            route: None,
            mic_on: false,
            mic_route: None,
            reactions: Vec::new(),
            mix: MixPlan::default(),
            strips: Strip::ALL.map(|s| (s, StripSettings::default())).into(),
            profiles: BTreeMap::new(),
            clips: ClipSettings::default(),
            clip_on_loud: false,
            loud_level: 0.6,
            clip_on_event: false,
            event_names: "win, ace, goal".into(),
            games: Vec::new(),
            game_profiles: BTreeMap::new(),
            hotkeys: Hotkeys::default(),
            scores: Vec::new(),
        }
    }
}

pub fn settings_file() -> PathBuf {
    let base = std::env::var_os("RUSTLEMIX_HOME").map(PathBuf::from);
    base.unwrap_or_else(|| PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("RustleMix"))
        .join("settings.json")
}

impl Settings {
    /// Returns a warning when an existing file could not be read; that file is kept as a backup.
    pub fn load(path: &Path) -> (Settings, Option<String>) {
        let Ok(text) = std::fs::read_to_string(path) else {
            return (Settings::default(), None);
        };
        match serde_json::from_str::<Settings>(&text) {
            Ok(mut s) => {
                // The first version stored an untouched "Flat" here; it is built in now.
                if s.profiles.get("Flat") == Some(&Tone::default()) {
                    s.profiles.remove("Flat");
                }
                for strip in Strip::ALL {
                    let held = s.strips.entry(strip).or_default();
                    held.tone = std::mem::take(&mut held.tone).tidy();
                }
                for tone in s.profiles.values_mut() {
                    *tone = std::mem::take(tone).tidy();
                }
                (s, None)
            }
            Err(_) => {
                let backup = path.with_extension("damaged.json");
                let _ = std::fs::copy(path, &backup);
                (Settings::default(), Some(format!("Settings could not be read. A copy is at {}", backup.display())))
            }
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Write beside the real file, then swap, so a crash cannot leave half a file.
        let draft = path.with_extension("new");
        std::fs::write(&draft, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(draft, path)
    }

    /// A saved preset by that name, or a built-in one.
    pub fn find_preset(&self, strip: Strip, name: &str) -> Option<Tone> {
        let built_in = || presets::list(strip).into_iter().find(|p| p.name == name).map(|p| p.tone);
        self.profiles.get(name).cloned().or_else(built_in)
    }

    pub fn use_preset(&mut self, strip: Strip, name: &str) -> bool {
        let Some(tone) = self.find_preset(strip, name) else { return false };
        let held = self.strips.entry(strip).or_default();
        held.tone = tone;
        held.preset = name.to_owned();
        true
    }

    pub fn wants_event(&self, name: &str) -> bool {
        self.event_names.split(',').any(|n| !n.trim().is_empty() && n.trim().eq_ignore_ascii_case(name.trim()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    SaveClip = 1,
    ToggleRecording = 2,
    ToggleMic = 3,
}

/// Each letter is pressed together with Ctrl and Alt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub on: bool,
    pub save_clip: char,
    pub toggle_recording: char,
    pub toggle_mic: char,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Hotkeys { on: true, save_clip: 'S', toggle_recording: 'R', toggle_mic: 'M' }
    }
}

pub struct HotkeyListener {
    pub pressed: Receiver<Action>,
    pub refused: Vec<char>,
    thread: u32,
}

impl HotkeyListener {
    pub fn start(keys: &Hotkeys, wake: impl Fn() + Send + 'static) -> HotkeyListener {
        let (send, pressed) = channel();
        let (ready, started) = channel();
        let keys = keys.clone();
        std::thread::spawn(move || unsafe {
            let mut refused = Vec::new();
            for (action, key) in [
                (Action::SaveClip, keys.save_clip),
                (Action::ToggleRecording, keys.toggle_recording),
                (Action::ToggleMic, keys.toggle_mic),
            ] {
                let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
                if keys.on && RegisterHotKey(None, action as i32, mods, key.to_ascii_uppercase() as u32).is_err() {
                    refused.push(key);
                }
            }
            let _ = ready.send((GetCurrentThreadId(), refused));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let action = match (msg.message, msg.wParam.0) {
                    (WM_HOTKEY, 1) => Action::SaveClip,
                    (WM_HOTKEY, 2) => Action::ToggleRecording,
                    (WM_HOTKEY, 3) => Action::ToggleMic,
                    _ => continue,
                };
                if send.send(action).is_err() {
                    break;
                }
                wake();
            }
            for id in 1..=3 {
                let _ = UnregisterHotKey(None, id);
            }
        });
        let (thread, refused) = started.recv().unwrap_or_default();
        HotkeyListener { pressed, refused, thread }
    }
}

impl Drop for HotkeyListener {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

const RUN_ONCE_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";

pub fn starts_with_windows() -> bool {
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from("RustleMix"), RRF_RT_REG_SZ, None, None, None)
            .is_ok()
    }
}

pub fn set_start_with_windows(on: bool) -> Result<(), String> {
    run_entry(RUN_KEY, "--background", on)
}

/// Ask Windows to run the repair once at the next sign-in. This covers a
/// power cut or restart while the outputs are changed.
pub fn repair_after_restart(on: bool) -> Result<(), String> {
    run_entry(RUN_ONCE_KEY, "--repair", on)
}

/// A second copy that waits for this one to end, then repairs the outputs.
pub fn start_guard() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(guard);
}

fn guard() {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(["--guard", &std::process::id().to_string()]).creation_flags(NO_WINDOW).spawn();
    }
}

fn run_entry(key: &str, argument: &str, on: bool) -> Result<(), String> {
    let (key, name) = (HSTRING::from(key), HSTRING::from("RustleMix"));
    let result = unsafe {
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let text: Vec<u16> = format!("\"{}\" {argument}\0", exe.display()).encode_utf16().collect();
            RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, Some(text.as_ptr().cast()), (text.len() * 2) as u32)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name)
        }
    };
    result.ok().map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_round_trip_and_a_damaged_file() {
        let dir = std::env::temp_dir().join(format!("rustlemix-settings-{}", std::process::id()));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        s.mix.apps.insert("game.exe".into(), crate::mixer::Group::Play);
        s.mix.groups.insert(crate::mixer::Group::Talk, Default::default());
        s.save(&file).unwrap();
        assert_eq!(Settings::load(&file), (s, None));
        std::fs::write(&file, "{ broken").unwrap();
        let (fresh, warning) = Settings::load(&file);
        assert_eq!(fresh, Settings::default());
        assert!(warning.is_some() && dir.join("settings.damaged.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_the_first_versions_file() {
        let dir = std::env::temp_dir().join(format!("rustlemix-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let old = r#"{"profile":"Mine","lab_source":"X","profiles":{"Mine":{"bass_db":4.0}},"event_names":"win"}"#;
        std::fs::write(&file, old).unwrap();
        let (mut s, warning) = Settings::load(&file);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(warning.is_none());
        assert!(s.use_preset(Strip::Play, "Mine") && s.strips[&Strip::Play].tone.bass_db == 4.0);
        assert!(s.use_preset(Strip::Mic, "Radio host") && !s.use_preset(Strip::Play, "Radio host"));
    }

    #[test]
    fn event_list_matches_whole_names() {
        let s = Settings { event_names: "win, Ace,,".into(), ..Settings::default() };
        assert!(s.wants_event("ACE") && s.wants_event("win"));
        assert!(!s.wants_event("") && !s.wants_event("winner"));
    }
}
