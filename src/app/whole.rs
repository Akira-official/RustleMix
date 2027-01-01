//! Devices for the whole computer, and sending all of its sound through Play.
//!
//! Windows sends everything to a spare virtual output (the carrier). RustleMix
//! listens to that, shapes it and plays it on the real headphones. The original
//! output is saved first, so it can be put back even after a crash or restart.

use super::App;
use super::look::*;
use super::parts::*;
use crate::lab::{self, Lab};
use crate::mixer::{Device, Fader, Mixer, PLAY_CABLE, Route};
use crate::system::{self, Shown};
use crate::presets::Strip;
use crate::settings::{self, Settings};
use eframe::egui::{ComboBox, RichText, Ui};
use std::time::{Duration, Instant};

/// A whole-computer route that is running.
pub(super) struct Live {
    pub route: Route,
    pub target: Device,
    level: Fader,
}

/// Put back whatever defaults an earlier run left changed.
/// What to add so a turned-down carrier does not reach the sound tools quietly.
fn boost(mixer: &Mixer, carrier: &str) -> f32 {
    if mixer.carrier_fades() { -mixer.device_db(carrier).unwrap_or(0.0) } else { 0.0 }
}

pub(super) const NO_CABLES: &str = "RustleMix could not make its virtual devices. Install pulseaudio-utils, which provides pactl, then reopen RustleMix.";

pub(super) fn undo_all(set: &mut Settings, mixer: &Mixer) {
    for (input, route) in [(false, set.route.take()), (true, set.mic_route.take())] {
        if let Some(route) = route {
            mixer.undo(input, &route);
        }
    }
}

/// Put the outputs back if an earlier run could not. Used at start-up, by the
/// guard process, and once after Windows restarts.
pub fn repair(closed: Option<u32>) {
    let file = settings::settings_file();
    let (mut set, warning) = Settings::load(&file);
    let moved = warning.is_none() && (set.route.is_some() || set.mic_route.is_some());
    // On Linux there are always RustleMix's own devices to take away.
    if (moved || cfg!(target_os = "linux"))
        && let Ok(mixer) = Mixer::new()
    {
        // Reopened already? Then the sound belongs to the new copy.
        if closed.is_some_and(|pid| !mixer.drop_cables_of(pid)) {
            return;
        }
        if moved {
            undo_all(&mut set, &mixer);
            let _ = set.save(&file);
        }
        mixer.drop_cables();
    }
    let _ = system::repair_after_restart(false);
}

impl App {
    pub(super) fn refresh_devices(&mut self) {
        let Some(m) = &self.mixer else { return };
        self.outputs = m.list(false);
        self.inputs = m.list(true);
        self.now_out = m.default_id(false, false).unwrap_or_default();
        self.now_in = m.default_id(true, false).unwrap_or_default();
    }

    pub(super) fn name_of(&self, input: bool) -> String {
        let (list, id) = if input { (&self.inputs, &self.now_in) } else { (&self.outputs, &self.now_out) };
        list.iter().find(|d| d.id == *id).map_or("none".into(), |d| d.name.clone())
    }

    /// Input and output pickers that change the default for all of Windows.
    pub(super) fn devices_card(&mut self, ui: &mut Ui) {
        card(ui, "Devices", |ui| {
            let live = self.live.as_ref().map(|l| l.target.id.clone());
            let mic = self.voice.as_ref().map(|v| v.mic.id.clone());
            cells(ui, &[1.0, 1.0], 62.0, |ui, i| {
                let input = i == 0;
                hint(ui, if input { "Input device" } else { "Output device" });
                let list = if input { self.inputs.clone() } else { self.outputs.clone() };
                let now = match (&live, input) {
                    (Some(target), false) => target.clone(),
                    (_, true) => mic.clone().unwrap_or(self.now_in.clone()),
                    _ => self.now_out.clone(),
                };
                let shown = list.iter().find(|d| d.id == now).map_or("None connected", |d| d.name.as_str());
                let mut picked = None;
                ComboBox::from_id_salt(input).width(ui.available_width()).truncate().selected_text(shown).show_ui(ui, |ui| {
                    for d in &list {
                        if ui.selectable_label(d.id == now, &d.name).clicked() && d.id != now {
                            picked = Some(d.clone());
                        }
                    }
                });
                if let Some(d) = picked {
                    self.pick_device(input, d);
                }
            });
            let sonar = |list: &[Device], id: &str| list.iter().any(|d| d.id == id && d.is_sonar());
            if (self.voice.is_none() && sonar(&self.inputs, &self.now_in)) || (live.is_none() && sonar(&self.outputs, &self.now_out)) {
                let text = "Windows still uses SteelSeries Sonar. Pick your real microphone and headphones above before you remove it.";
                ui.label(RichText::new(text).color(berry()));
            } else if live.is_none() && self.outputs.iter().any(|d| d.id == self.now_out && d.is_virtual()) {
                ui.label(RichText::new("This output is virtual, so you will hear nothing. Pick your real headphones or speakers.").color(berry()));
            } else {
                hint(ui, format!("These set the {} default, so every app that follows it changes too.", system::NAME));
            }
        });
    }

    fn pick_device(&mut self, input: bool, device: Device) {
        if input && self.voice.is_some() {
            self.stop_voice();
            self.set.strips.entry(Strip::Mic).or_default().source = device.name;
            self.start_voice();
            return;
        }
        if !input && self.live.is_some() {
            self.stop_whole();
            self.set.strips.entry(Strip::Play).or_default().output = device.name;
            self.start_whole();
            return;
        }
        let result = self.mixer.as_ref().map(|m| m.set_default(&device.id, false).and_then(|()| m.set_default(&device.id, true)));
        match result {
            Some(Ok(())) => self.say(format!("{} now uses {}.", system::NAME, device.name), false),
            _ => self.say(format!("{} refused that device.", system::NAME), true),
        }
        self.refresh_devices();
        if !input && self.set.whole_on {
            self.set.strips.entry(Strip::Play).or_default().output = device.name;
            self.start_whole();
        }
    }

    /// The real output and the virtual one that would carry the sound to it.
    pub(super) fn plan_whole(&self) -> Result<(Device, Device), String> {
        let held = &self.set.strips[&Strip::Play];
        let target = if held.output.is_empty() {
            self.outputs.iter().find(|d| d.id == self.now_out && !d.is_virtual())
        } else {
            self.outputs.iter().find(|d| d.name == held.output)
        };
        let target = target.ok_or("Choose your real headphones or speakers under Output device first.")?;
        let free = |d: &&Device| d.is_virtual() && !d.is_sonar() && d.id != target.id;
        // Keep the microphone's cable free for it when there is another choice.
        let cable = |d: &&Device| d.is_cable();
        let carrier = (self.outputs.iter().find(|d| d.id == PLAY_CABLE))
            .or_else(|| self.outputs.iter().filter(free).find(|d| !cable(d)))
            .or_else(|| self.outputs.iter().filter(free).find(|d| cable(d) && !self.set.mic_on))
            .ok_or(
            if cfg!(windows) { "This needs a spare virtual output, such as Steam Streaming Speakers or the free VB-CABLE. None is installed." } else { NO_CABLES },
        )?;
        Ok((target.clone(), carrier.clone()))
    }

    pub(super) fn start_whole(&mut self) {
        self.refresh_devices();
        // It stays wanted, and starts as soon as a real output is chosen.
        if let Err(e) = self.try_whole() {
            self.say(e, true);
        }
    }

    fn try_whole(&mut self) -> Result<(), String> {
        let (target, carrier) = self.plan_whole()?;
        let mixer = self.mixer.as_ref().ok_or("The sound system is not available.")?;
        // Go back to the output being listened to. The earlier default may be a
        // virtual one or an empty socket, which would leave the user in silence.
        let route = Route { carrier: carrier.id.clone(), main: target.id.clone(), calls: target.id.clone() };
        let level = mixer.device_level(&target.id).map_err(|e| e.shown())?;
        mixer.set_device_level(&carrier.id, level).map_err(|e| e.shown())?;
        let lab = Lab::start(&carrier.name, true, &target.name, self.set.strips[&Strip::Play].tone.clone())?;
        lab.set_boost(boost(mixer, &carrier.id));

        // Save the way back before changing anything in Windows.
        self.set.route = Some(route.clone());
        self.set.whole_on = true;
        self.set.save(&self.file).map_err(|e| format!("Not started, because settings could not be saved: {e}"))?;
        let _ = system::repair_after_restart(true);
        system::start_guard();
        let switched = mixer.set_default(&carrier.id, false).and_then(|()| mixer.set_default(&carrier.id, true));
        if let Err(e) = switched {
            mixer.undo(false, &route);
            self.set.route = None;
            return Err(e.shown());
        }
        self.labs.insert(Strip::Play, lab);
        self.live = Some(Live { route, target, level });
        self.refresh_devices();
        self.say("Your whole computer now plays through RustleMix.", false);
        Ok(())
    }

    /// Put Windows back first, then stop, so there is no silent gap.
    pub(super) fn stop_whole(&mut self) {
        if let Some(live) = self.live.take() {
            if let Some(m) = &self.mixer {
                m.undo(false, &live.route);
            }
            self.labs.remove(&Strip::Play);
            self.set.route = None;
            let _ = system::repair_after_restart(self.set.mic_route.is_some());
            let _ = self.set.save(&self.file);
            self.refresh_devices();
        }
    }

    pub(super) fn whole_logic(&mut self) {
        if self.looked_devices.elapsed() > Duration::from_secs(3) {
            self.looked_devices = Instant::now();
            let before = (self.outputs.clone(), self.inputs.clone());
            self.refresh_devices();
            self.check_listeners();
            // Something was plugged in or removed: start again what could not run.
            if before != (self.outputs.clone(), self.inputs.clone()) {
                if self.set.whole_on && self.live.is_none() && self.plan_whole().is_ok() {
                    self.start_whole();
                }
                if self.set.mic_on && self.voice.is_none() {
                    self.start_voice();
                }
            }
        }
        if self.voice.is_some() && !self.labs.contains_key(&Strip::Mic) {
            self.stop_voice();
        }
        let Some(live) = &mut self.live else { return };
        let Some(lab) = self.labs.get(&Strip::Play) else {
            // The path broke, for example because the headphones were unplugged.
            self.stop_whole();
            return;
        };
        if self.now_out != live.route.carrier {
            self.stop_whole();
            // Installing a virtual device makes it the default, with no speaker
            // behind it. Take that back, but do not fight over it.
            let to_virtual = self.outputs.iter().any(|d| d.id == self.now_out && d.is_virtual());
            if to_virtual && self.reclaimed.elapsed() > Duration::from_secs(30) {
                self.reclaimed = Instant::now();
                self.start_whole();
                return;
            }
            self.set.whole_on = false;
            self.say("Whole-computer sound is off, because another output was chosen outside RustleMix.", false);
            return;
        }
        // Volume keys act on the carrier. Copy them to the real output, and
        // undo the carrier's own drop so the sound tools see a steady level.
        if let Some(m) = &self.mixer
            && let Ok(level) = m.device_level(&live.route.carrier)
            && level != live.level
        {
            live.level = level;
            lab.set_boost(boost(m, &live.route.carrier));
            let _ = m.set_device_level(&live.target.id, level);
        }
    }

    pub(super) fn whole_card(&mut self, ui: &mut Ui) {
        card(ui, "Whole computer", |ui| {
            let live = self.live.is_some();
            ui.horizontal(|ui| {
                name_cell(ui, 92.0, "Output device");
                let real: Vec<String> = self.outputs.iter().filter(|d| !d.is_virtual()).map(|d| d.name.clone()).collect();
                let held = &mut self.set.strips.entry(Strip::Play).or_default().output;
                let before = held.clone();
                // Leave exactly the room the button needs, so the row ends at the card edge.
                let button = if live { Key::new("Turn off") } else { primary("Turn on for everything") };
                let room = button.width(ui) + ui.spacing().item_spacing.x;
                combo(ui, "whole-output", ui.available_width() - room, held, &format!("{} default ({})", system::NAME, self.now_name), &real);
                if *held != before && live {
                    self.stop_whole();
                    self.start_whole();
                }
                if ui.add(button).clicked() {
                    if live {
                        self.stop_whole();
                        self.set.whole_on = false;
                    } else {
                        self.start_whole();
                    }
                }
            });
            match (&self.live, self.plan_whole()) {
                (Some(l), _) => {
                    let text = format!("On. Every app plays through your Play preset to {}.", l.target.name);
                    ui.label(RichText::new(text).color(soft()));
                }
                (None, Ok((_, carrier))) => {
                    hint(ui, format!("Shapes games, music, calls and everything else at once. Uses {} behind the scenes and puts your output back when you turn it off.", carrier.name));
                }
                (None, Err(e)) => {
                    ui.label(RichText::new(e).color(berry()));
                }
            }
        });
    }

    pub(super) fn device_lists(&self) -> (Vec<String>, Vec<String>) {
        lab::device_names()
    }
}
