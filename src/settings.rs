//! Saved settings, and global hotkeys.

use crate::aim::{ReactionScore, Score};
use crate::clips::ClipSettings;
use crate::dsp::Tone;
use crate::games::Game;
use crate::mixer::{MixPlan, Route};
use crate::presets::{self, Strip};
use crate::system;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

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
    base.unwrap_or_else(system::settings_folder)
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
    _keys: system::Keys,
}

impl HotkeyListener {
    pub fn start(keys: &Hotkeys, wake: impl Fn() + Send + 'static) -> HotkeyListener {
        let (send, pressed) = channel();
        let wanted = [(Action::SaveClip, keys.save_clip), (Action::ToggleRecording, keys.toggle_recording), (Action::ToggleMic, keys.toggle_mic)];
        let wanted = if keys.on { wanted.to_vec() } else { vec![] };
        let (keys, refused) = system::Keys::listen(wanted, move |action| {
            let heard = send.send(action).is_ok();
            wake();
            heard
        });
        HotkeyListener { pressed, refused, _keys: keys }
    }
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
