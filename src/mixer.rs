//! Devices, per-app volume, and the groups that set it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Mixer, open_apps};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{Mixer, open_apps};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Group {
    Play,
    Talk,
    Music,
    #[default]
    Other,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Play, Group::Talk, Group::Music, Group::Other];

    pub fn label(self) -> &'static str {
        match self {
            Group::Play => "Play",
            Group::Talk => "Talk",
            Group::Music => "Music",
            Group::Other => "Everything else",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fader {
    pub volume: f32,
    pub muted: bool,
}

impl Default for Fader {
    fn default() -> Self {
        Fader { volume: 1.0, muted: false }
    }
}

/// What the user has set up. Nothing is sent to the system unless `on` is true.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MixPlan {
    pub on: bool,
    pub groups: BTreeMap<Group, Fader>,
    pub apps: BTreeMap<String, Group>,
    /// The user's own level for single apps, kept for the next time they open.
    pub levels: BTreeMap<String, Fader>,
    /// -1.0 favours Play, 1.0 favours Talk, 0.0 leaves both alone.
    pub balance: f32,
}

impl MixPlan {
    pub fn group_of(&self, exe: &str) -> Group {
        let exe = exe.to_lowercase();
        self.apps.get(&exe).copied().unwrap_or(match exe.trim_end_matches(".exe") {
            "discord" | "teams" | "ms-teams" | "zoom" | "skype" | "slack" | "telegram" | "whatsapp" => Group::Talk,
            "spotify" | "itunes" | "applemusic" | "vlc" | "foobar2000" | "musicbee" | "tidal" => Group::Music,
            _ => Group::default(),
        })
    }

    pub fn app_level(&self, exe: &str) -> Option<Fader> {
        self.levels.get(&exe.to_lowercase()).copied()
    }

    pub fn level(&self, group: Group) -> Fader {
        let fader = self.groups.get(&group).copied().unwrap_or_default();
        let trim = match group {
            Group::Play => 1.0 - self.balance.max(0.0),
            Group::Talk => 1.0 + self.balance.min(0.0),
            _ => 1.0,
        };
        Fader { volume: (fader.volume * trim).clamp(0.0, 1.0), muted: fader.muted }
    }
}

#[derive(Clone, Debug)]
pub struct AppSession {
    pub exe: String,
    pub pid: u32,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

impl Device {
    /// Software outputs that carry sound but have no speaker behind them.
    pub fn is_virtual(&self) -> bool {
        let name = self.name.to_lowercase();
        ["virtual", "steam streaming", "sonar", "cable", "voicemeeter", "vb-audio", "rustlemix"].iter().any(|v| name.contains(v))
    }

    /// The virtual device that carries the microphone, kept free for it.
    pub fn is_cable(&self) -> bool {
        self.name.contains("VB-Audio") || self.id == MIC_CABLE
    }

    pub fn is_sonar(&self) -> bool {
        self.name.to_lowercase().contains("sonar")
    }
}

pub const SYSTEM_SOUNDS: &str = "System sounds";

/// Everything needed to put the outputs back after a whole-computer route.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub carrier: String,
    pub main: String,
    pub calls: String,
}

/// Devices RustleMix makes for itself where the system allows it (Linux).
pub const PLAY_CABLE: &str = "rustlemix_play";
pub const MIC_CABLE: &str = "rustlemix_mic";
pub const MIC_SOURCE: &str = "rustlemix";

impl Mixer {
    /// Undo a route, unless the user has already chosen another default.
    pub fn undo(&self, input: bool, route: &Route) {
        for (calls, back) in [(false, &route.main), (true, &route.calls)] {
            if self.default_id(input, calls).as_ref() == Some(&route.carrier) {
                let _ = self.set_default(back, calls);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_only_lowers_the_other_side() {
        let mut plan = MixPlan { balance: 0.5, ..Default::default() };
        assert_eq!(plan.level(Group::Play).volume, 0.5);
        assert_eq!(plan.level(Group::Talk).volume, 1.0);
        plan.balance = -1.0;
        assert_eq!(plan.level(Group::Play).volume, 1.0);
        assert_eq!(plan.level(Group::Talk).volume, 0.0);
        assert_eq!(plan.level(Group::Music).volume, 1.0);
    }

    #[test]
    fn app_lookup_ignores_case_and_has_a_default() {
        let mut plan = MixPlan::default();
        plan.apps.insert("game.exe".into(), Group::Play);
        assert_eq!(plan.group_of("Game.EXE"), Group::Play);
        assert_eq!(plan.group_of("unknown.exe"), Group::Other);
    }

    #[test]
    fn reads_live_sessions_without_changing_them() {
        let Ok(mixer) = Mixer::new() else { return };
        let Ok(before) = mixer.master() else { return };
        for s in mixer.sessions().expect("list sessions") {
            assert!((0.0..=1.0).contains(&s.volume) && !s.exe.is_empty());
        }
        assert!(mixer.sessions().unwrap().iter().all(|s| s.pid != std::process::id()));
        mixer.apply(&MixPlan::default()).expect("an off plan does nothing");
        assert_eq!(mixer.master().unwrap(), before);
    }

    /// Prints the default outputs. With RUSTLEMIX_SET="main|calls" it sets them.
    #[test]
    #[ignore]
    fn show_default_outputs() {
        let mixer = Mixer::new().unwrap();
        // RUSTLEMIX_NAME="id|name" puts a device name right.
        if let Ok(fix) = std::env::var("RUSTLEMIX_NAME") {
            let (id, name) = fix.split_once('|').unwrap();
            mixer.rename(id, name).unwrap();
            println!("main={:?}", mixer.list(false));
        }
        if let Ok(ids) = std::env::var("RUSTLEMIX_SET") {
            let (main, calls) = ids.split_once('|').unwrap();
            mixer.set_default(main, false).unwrap();
            mixer.set_default(calls, true).unwrap();
        }
        let (main, calls) = (mixer.default_id(false, false).unwrap(), mixer.default_id(false, true).unwrap());
        let name = |id: &str| mixer.list(false).into_iter().find(|d| d.id == id).map(|d| d.name);
        let peak = mixer.sessions().unwrap().iter().map(|s| s.peak).fold(0.0, f32::max);
        println!("peak={peak}");
        println!("ids={main}|{calls}\nmain={:?} calls={:?}", name(&main), name(&calls));
    }

    /// Renames the Steam virtual output for a moment, then puts its name back.
    #[test]
    #[ignore]
    fn renames_a_device() {
        let mixer = Mixer::new().unwrap();
        let find = |part: &str| mixer.list(false).into_iter().find(|d| d.name.contains(part));
        let before = find("Steam Streaming Speakers").unwrap();
        let first = before.name.split(" (").next().unwrap();
        mixer.rename(&before.id, "RustleMix test").unwrap();
        let during = find("Steam Streaming Speakers").unwrap().name;
        mixer.rename(&before.id, first).unwrap();
        println!("{} -> {during} -> {}", before.name, find("Steam Streaming Speakers").unwrap().name);
        assert!(during.starts_with("RustleMix test"));
        assert_eq!(find("Steam Streaming Speakers"), Some(before));
    }

    #[test]
    fn lists_devices_and_can_name_the_default() {
        let Ok(mixer) = Mixer::new() else { return };
        for input in [false, true] {
            let all = mixer.list(input);
            assert!(all.iter().all(|d| !d.id.is_empty() && !d.name.is_empty()));
            if let Some(id) = mixer.default_id(input, false) {
                assert!(all.iter().any(|d| d.id == id));
                // Choosing the device that is already chosen proves the call works and changes nothing.
                mixer.set_default(&id, false).unwrap();
                assert_eq!(mixer.default_id(input, false), Some(id));
            }
        }
    }

    #[test]
    fn a_route_is_left_alone_once_the_user_moves_on() {
        let Ok(mixer) = Mixer::new() else { return };
        let before = mixer.default_id(false, false);
        mixer.undo(false, &Route { carrier: "not the default".into(), main: "x".into(), calls: "y".into() });
        assert_eq!(mixer.default_id(false, false), before);
    }

    #[test]
    fn polling_is_cheap_enough_to_run_during_a_game() {
        let Ok(mixer) = Mixer::new() else { return };
        let start = std::time::Instant::now();
        for _ in 0..10 {
            let _ = mixer.sessions();
        }
        println!("one poll takes {:?}, open apps {:?}", start.elapsed() / 10, open_apps());
        assert!(start.elapsed().as_millis() < 1000);
    }
}
