//! RustleMix as a microphone: the real mic goes through the Mic channel into a
//! virtual cable, and the far end of that cable is the microphone apps pick.

use super::{App, open};
use super::look::*;
use super::parts::*;
use super::skin::strong;
use crate::lab::Lab;
use crate::mixer::{Device, Fader, MIC_CABLE, MIC_SOURCE, Route};
use crate::presets::Strip;
use crate::system::{self, Shown};
use eframe::egui::{RichText, Sense, Ui, vec2};

const CABLE_PAGE: &str = "https://vb-audio.com/Cable/";

/// The microphone route that is running.
pub(super) struct Voice {
    pub route: Route,
    /// The real microphone.
    pub mic: Device,
    /// What other apps see.
    pub shown: Device,
    /// Apps recording from the real mic, which miss all of this.
    pub bypass: Vec<String>,
    /// Apps recording from RustleMix.
    pub heard_by: Vec<String>,
}

/// The playback and recording ends of one virtual cable.
#[derive(Clone, Debug, PartialEq)]
pub struct Cable {
    pub into: Device,
    pub out: Device,
}

/// "CABLE Input (VB-Audio Virtual Cable)" -> "VB-Audio Virtual Cable"
fn driver(name: &str) -> &str {
    name.split_once(" (").map_or("", |(_, d)| d.trim_end_matches(')'))
}

/// Prefer VB-CABLE. Sonar's own microphone works too while it is installed.
pub fn find_cable(outputs: &[Device], inputs: &[Device]) -> Option<Cable> {
    let pair = |fits: &dyn Fn(&Device) -> bool| {
        outputs.iter().filter(|d| fits(d)).find_map(|into| {
            let out = inputs.iter().find(|i| fits(i) && driver(&i.name) == driver(&into.name))?;
            Some(Cable { into: into.clone(), out: out.clone() })
        })
    };
    // On Linux both ends are RustleMix's own.
    let own = |list: &[Device], id: &str| list.iter().find(|d| d.id == id).cloned();
    if let (Some(into), Some(out)) = (own(outputs, MIC_CABLE), own(inputs, MIC_SOURCE)) {
        return Some(Cable { into, out });
    }
    pair(&|d| driver(&d.name).contains("VB-Audio") && !d.name.contains("16"))
        .or_else(|| pair(&|d| d.is_sonar() && d.name.contains("Sonar - Microphone")))
}

/// The chosen mic if it is connected, then the Windows default, then any real one.
pub fn real_mic(inputs: &[Device], chosen: &str, default_id: &str, cable: &Device) -> Option<Device> {
    let usable = |d: &&Device| d.id != cable.id;
    let real = |d: &&Device| usable(d) && !d.is_virtual();
    (inputs.iter().filter(usable).find(|d| d.name == chosen))
        .or_else(|| inputs.iter().filter(real).find(|d| d.id == default_id))
        .or_else(|| inputs.iter().find(real))
        .cloned()
}

impl App {
    pub(super) fn start_voice(&mut self) {
        self.refresh_devices();
        self.set.mic_on = true;
        if let Err(e) = self.try_voice() {
            self.say(e, true);
        }
    }

    fn try_voice(&mut self) -> Result<(), String> {
        let cable = find_cable(&self.outputs, &self.inputs).ok_or("RustleMix needs a virtual cable to act as a microphone.")?;
        if self.live.as_ref().is_some_and(|l| l.route.carrier == cable.into.id) {
            return Err("That virtual cable already carries your whole-computer sound. Turn that off first.".into());
        }
        let held = self.set.strips[&Strip::Mic].clone();
        let mic = real_mic(&self.inputs, &held.source, &self.now_in, &cable.out).ok_or("No microphone is connected.")?;
        let mixer = self.mixer.as_ref().ok_or("The sound system is not available.")?;
        let lab = Lab::start(&mic.name, false, &cable.into.name, held.tone)?;
        if !cable.out.is_sonar() {
            // Show up as RustleMix in Discord and Windows. Not vital if refused.
            let _ = mixer.rename(&cable.out.id, "RustleMix");
            for end in [&cable.into, &cable.out] {
                let _ = mixer.set_device_level(&end.id, Fader::default());
            }
        }
        let back = |calls| mixer.default_id(true, calls).filter(|id| *id != cable.out.id).unwrap_or(mic.id.clone());
        let route = Route { carrier: cable.out.id.clone(), main: back(false), calls: back(true) };
        self.set.mic_route = Some(route.clone());
        self.set.save(&self.file).map_err(|e| format!("Not started, because settings could not be saved: {e}"))?;
        let _ = system::repair_after_restart(true);
        system::start_guard();
        let switched = mixer.set_default(&cable.out.id, false).and_then(|()| mixer.set_default(&cable.out.id, true));
        if let Err(e) = switched {
            mixer.undo(true, &route);
            self.set.mic_route = None;
            return Err(e.shown());
        }
        self.labs.insert(Strip::Mic, lab);
        self.refresh_devices();
        let shown = self.inputs.iter().find(|d| d.id == cable.out.id).cloned().unwrap_or(cable.out);
        self.voice = Some(Voice { route, mic, shown, bypass: vec![], heard_by: vec![] });
        self.say("Your microphone now goes through RustleMix.", false);
        Ok(())
    }

    pub(super) fn stop_voice(&mut self) {
        if let Some(voice) = self.voice.take() {
            if let Some(m) = &self.mixer {
                m.undo(true, &voice.route);
            }
            self.labs.remove(&Strip::Mic);
            self.set.mic_route = None;
            let _ = system::repair_after_restart(self.set.route.is_some());
            let _ = self.set.save(&self.file);
            self.refresh_devices();
        }
    }

    pub(super) fn check_listeners(&mut self) {
        if let (Some(v), Some(m)) = (&mut self.voice, &self.mixer) {
            v.bypass = m.listeners(&v.mic.id);
            v.heard_by = m.listeners(&v.shown.id);
        }
    }

    /// Say plainly which apps hear the processed voice and which do not. Away
    /// from the mic card, only problems are worth repeating.
    pub(super) fn listeners_note(&self, ui: &mut Ui, all: bool) {
        let Some(v) = &self.voice else {
            hint(ui, "Your mic is off, so other apps cannot hear these changes yet.");
            return;
        };
        for app in &v.bypass {
            ui.label(RichText::new(format!("{app} is using your plain mic, so people there hear no change.")).color(berry()).strong());
        }
        for app in v.heard_by.iter().filter(|_| all) {
            ui.label(RichText::new(format!("{app} is hearing your RustleMix voice.")).color(leaf()).strong());
        }
    }

    /// The microphone to record a check from: never RustleMix's own output.
    pub(super) fn check_source(&self) -> String {
        match &self.voice {
            Some(v) => v.mic.name.clone(),
            None => self.set.strips[&Strip::Mic].source.clone(),
        }
    }

    pub(super) fn voice_route_card(&mut self, ui: &mut Ui) {
        card(ui, "RustleMix microphone", |ui| {
            let cable = find_cable(&self.outputs, &self.inputs);
            let live = self.voice.is_some();
            let mut restart = false;
            cells(ui, &[1.0, 1.0], 128.0, |ui, i| {
                recess(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(104.0);
                    if i == 1 {
                        ui.label(RichText::new("2  Choose this in Discord").font(strong(14.0)));
                        match &self.voice {
                            Some(v) => {
                                ui.label(RichText::new(&v.shown.name).color(strip_color(Strip::Mic)));
                                hint(ui, "Settings, Voice & Video, Input Device.");
                            }
                            None => hint(ui, "Turn on your mic first. Its RustleMix name then shows here."),
                        }
                        return;
                    }
                    ui.label(RichText::new("1  Your real microphone").font(strong(14.0)));
                    let real: Vec<String> = (self.inputs.iter())
                        .filter(|d| !d.is_sonar() && cable.as_ref().is_none_or(|c| c.out.id != d.id))
                        .map(|d| d.name.clone())
                        .collect();
                    let held = &mut self.set.strips.entry(Strip::Mic).or_default().source;
                    let before = held.clone();
                    combo(ui, "mic-source", ui.available_width(), held, "Choose for me", &real);
                    restart = live && *held != before;
                    ui.horizontal(|ui| {
                        let button = if live { Key::new("Turn off") } else { primary("Turn on my mic") };
                        if ui.add_enabled(live || cable.is_some(), button).clicked() {
                            if live {
                                self.stop_voice();
                                self.set.mic_on = false;
                            } else {
                                self.start_voice();
                            }
                        }
                        if let Some(lab) = self.labs.get(&Strip::Mic) {
                            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                            let level = ((lab.level_db() + 60.0) / 60.0).clamp(0.0, 1.0);
                            meter(ui.painter(), rect, level, strip_color(Strip::Mic));
                        }
                    });
                });
            });
            if restart {
                self.stop_voice();
                self.start_voice();
            }
            if self.voice.is_some() {
                self.listeners_note(ui, true);
                let late = self.labs.get(&Strip::Mic).map_or(0, Lab::dropouts);
                if late > 0 {
                    hint(ui, format!("This computer was briefly too busy {late} time(s), so RustleMix now keeps more sound in reserve."));
                }
                if self.set.strips[&Strip::Mic].preset == "Flat" {
                    hint(ui, "The Flat preset changes nothing. Pick Clear speech below for noise removal.");
                }
            }
            match cable {
                None if !cfg!(windows) => {
                    ui.label(RichText::new(super::whole::NO_CABLES).color(berry()));
                }
                None => {
                    ui.label(RichText::new("No virtual microphone is installed, so other apps cannot hear RustleMix yet.").color(berry()));
                    get_cable(ui);
                }
                Some(c) if c.out.is_sonar() => {
                    ui.label(RichText::new("Borrowing SteelSeries Sonar's microphone. Sonar may add your unprocessed voice, and this ends when you remove it.").color(berry()));
                    get_cable(ui);
                }
                Some(c) if !live => hint(ui, format!("Sends your cleaned-up voice to {}, which any app can use as its microphone.", c.out.name)),
                Some(_) => {}
            }
        });
    }
}

fn get_cable(ui: &mut Ui) {
    ui.horizontal(|ui| {
        if ui.key("Get VB-CABLE").on_hover_text(CABLE_PAGE).clicked() {
            open(std::path::Path::new(CABLE_PAGE));
        }
        hint(ui, "Free virtual cable by VB-Audio. RustleMix finds it by itself and names it RustleMix.");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(names: &[&str]) -> Vec<Device> {
        names.iter().enumerate().map(|(i, n)| Device { id: format!("{i}{n}"), name: (*n).into() }).collect()
    }

    const SONAR: &str = "SteelSeries Sonar - Microphone (SteelSeries Sonar Virtual Audio Device)";

    #[test]
    fn finds_the_cable_before_and_after_it_is_renamed() {
        let outs = all(&["Speakers (Realtek(R) Audio)", SONAR, "CABLE In 16 Ch (VB-Audio Virtual Cable)", "CABLE Input (VB-Audio Virtual Cable)"]);
        for name in ["CABLE Output (VB-Audio Virtual Cable)", "RustleMix (VB-Audio Virtual Cable)"] {
            let c = find_cable(&outs, &all(&[SONAR, "Microphone (5- USB PnP Audio Device)", name])).unwrap();
            assert_eq!((c.into.name.as_str(), c.out.name.as_str()), ("CABLE Input (VB-Audio Virtual Cable)", name));
        }
        assert_eq!(find_cable(&outs, &all(&[SONAR])).unwrap().out.name, SONAR);
        assert_eq!(find_cable(&outs[..1], &all(&["Microphone (5- USB PnP Audio Device)"])), None);
    }

    #[test]
    fn finds_the_newer_package_names() {
        let outs = all(&["CABLE In 16 Ch (2- VB-Audio Virtual Cable)", "Speakers (Realtek(R) Audio)", "Speakers (2- VB-Audio Virtual Cable)"]);
        let c = find_cable(&outs, &all(&["CABLE Output (2- VB-Audio Virtual Cable)"])).unwrap();
        assert_eq!(c.into, outs[2]);
    }

    #[test]
    fn never_feeds_the_cable_back_into_itself() {
        let mics = all(&["RustleMix (VB-Audio Virtual Cable)", "Microphone (DroidCam Virtual Audio)", "Microphone (5- USB PnP Audio Device)"]);
        let cable = mics[0].clone();
        assert_eq!(real_mic(&mics, &cable.name, &cable.id, &cable), Some(mics[2].clone()));
        assert_eq!(real_mic(&mics, &mics[1].name, "", &cable), Some(mics[1].clone()));
        assert_eq!(real_mic(&mics[..1], "", "", &cable), None);
    }
}
