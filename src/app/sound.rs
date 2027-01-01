//! The mixer and sound screens.

use super::look::*;
use super::parts::*;
use super::skin::{display, glide, plate, strong};
use super::{App, arrive, open};
use crate::dsp::{Shape, Tone};
use crate::lab::{Lab, MicCheck, TestSound};
use crate::mixer::{self, AppSession, Fader, Group, Mixer};
use crate::system::{self, Shown};
use crate::presets::{self, Strip};
use crate::tune;
use eframe::egui::{self, Align, Align2, Color32, ComboBox, FontId, Layout, RichText, Sense, Slider, Stroke, StrokeKind, Ui, pos2, vec2};
use std::time::{Duration, Instant};

impl App {
    pub(super) fn mixer_tab(&mut self, ui: &mut Ui) {
        if self.polled.elapsed() > Duration::from_millis(60) {
            self.polled = Instant::now();
            if let Some(m) = &self.mixer {
                self.master = m.master().unwrap_or(self.master);
                self.mic = m.mic().ok();
                self.sessions = m.sessions().unwrap_or_default();
            }
        }
        if self.looked_apps.elapsed() > Duration::from_secs(3) {
            self.looked_apps = Instant::now();
            self.open_apps = mixer::open_apps();
        }
        ui.ctx().request_repaint_after(Duration::from_millis(60));

        head(ui, "Mixer", "Volumes for the whole computer and for each app");
        ui.add_space(6.0);
        self.devices_card(ui);
        card(ui, "", |ui| {
            ui.horizontal(|ui| {
                title(ui, "Levels");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let r = switch(ui, &mut self.set.mix.on, "Mix by group");
                    if r.on_hover_text("Group levels apply to every app in the group. Switch off to put each app back where it was.").changed() {
                        if self.set.mix.on { self.remember_levels() } else { self.restore_levels() }
                    }
                });
            });
            let loudest = |apps: &mut dyn Iterator<Item = f32>| apps.fold(0.0, f32::max);
            ui.horizontal_top(|ui| {
                // Share out what is left, so the row always ends at the card's edge.
                let count = if self.mic.is_some() { 6.0 } else { 5.0 };
                ui.spacing_mut().item_spacing.x = ((ui.available_width() - 108.0 * count) / (count - 1.0)).clamp(6.0, 40.0);
                let peak = loudest(&mut self.sessions.iter().map(|s| s.peak));
                if channel(ui, "Main", ink(), &mut self.master, Some(peak))
                    && let Some(Err(e)) = self.mixer.as_ref().map(|m| m.set_master(self.master))
                {
                    self.say(e.shown(), true);
                }
                if let Some(mut mic) = self.mic
                    && channel(ui, "Mic", strip_color(Strip::Mic), &mut mic, None)
                {
                    self.mic = Some(mic);
                    if let Some(Err(e)) = self.mixer.as_ref().map(|m| m.set_mic(mic)) {
                        self.say(e.shown(), true);
                    }
                }
                ui.add_enabled_ui(self.set.mix.on, |ui| {
                    ui.horizontal_top(|ui| {
                        for group in Group::ALL {
                            let color = match group {
                                Group::Play => strip_color(Strip::Play),
                                Group::Talk => strip_color(Strip::Talk),
                                _ => soft(),
                            };
                            let mine = self.sessions.iter().filter(|s| self.set.mix.group_of(&s.exe) == group);
                            let peak = loudest(&mut mine.map(|s| s.peak));
                            let fader = self.set.mix.groups.entry(group).or_default();
                            let name = if group.label().len() > 8 { "Other" } else { group.label() };
                            channel(ui, name, color, fader, Some(peak));
                        }
                    });
                });
            });
            if self.set.mix.on {
                ui.horizontal(|ui| {
                    ui.spacing_mut().slider_width = 220.0;
                    ui.label(RichText::new("Play").color(strip_color(Strip::Play)));
                    let r = ui.add(Slider::new(&mut self.set.mix.balance, -1.0..=1.0).show_value(false)).on_hover_text("Balance Play against Talk. Double-click to centre.");
                    if r.double_clicked() {
                        self.set.mix.balance = 0.0;
                    }
                    ui.label(RichText::new("Talk").color(strip_color(Strip::Talk)));
                    if ui.key("Centre").clicked() {
                        self.set.mix.balance = 0.0;
                    }
                });
            }
        });
        card(ui, "Apps on this computer", |ui| {
            // One row per app, however many sounds it has open.
            let mut rows: Vec<AppSession> = vec![];
            for s in &self.sessions {
                match rows.iter_mut().find(|r| r.exe.eq_ignore_ascii_case(&s.exe)) {
                    Some(r) => r.peak = r.peak.max(s.peak),
                    None => rows.push(s.clone()),
                }
            }
            let sounding = rows.len();
            for exe in &self.open_apps {
                if !rows.iter().any(|r| r.exe.eq_ignore_ascii_case(exe)) {
                    rows.push(AppSession { exe: exe.clone(), pid: 0, volume: 1.0, muted: false, peak: 0.0 });
                }
            }
            if rows.is_empty() {
                hint(ui, "No apps are open.");
            }
            for (i, s) in rows.into_iter().enumerate() {
                if i == sounding {
                    ui.add_space(4.0);
                    hint(ui, "Open, but silent so far. A level set here is used as soon as they make a sound.");
                }
                ui.push_id(&s.exe, |ui| self.app_row(ui, &s, i < sounding));
            }
        });
    }

    fn app_row(&mut self, ui: &mut Ui, s: &AppSession, sounding: bool) {
        let slot = ui.painter().add(egui::Shape::Noop);
        let row = ui.horizontal(|ui| {
            ui.set_min_height(38.0);
            ui.add_space(8.0);
            led(ui.painter(), pos2(ui.cursor().left() + 2.0, ui.max_rect().center().y), (sounding && s.peak > 0.001).then(ink));
            ui.add_space(18.0);
            let mut name = s.exe.trim_end_matches(".exe").to_owned();
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            name_cell(ui, 140.0, &name);
            // With the group mix on, Windows shows the combined level, so show the user's own part.
            let mut fader = if self.set.mix.on || !sounding {
                self.set.mix.app_level(&s.exe).unwrap_or_default()
            } else {
                Fader { volume: s.volume, muted: s.muted }
            };
            let mut percent = fader.volume * 100.0;
            ui.spacing_mut().slider_width = (ui.available_width() - 334.0).max(120.0);
            let mut moved = ui.add(Slider::new(&mut percent, 0.0..=100.0).show_value(false)).on_hover_text(format!("{name} volume")).changed();
            ui.allocate_ui_with_layout(vec2(34.0, 30.0), Layout::right_to_left(Align::Center), |ui| {
                ui.set_min_width(34.0);
                ui.label(RichText::new(format!("{percent:.0}")).font(display(15.0)));
            });
            moved |= latch(ui, &mut fader.muted, "Mute").changed();
            if moved {
                fader.volume = percent / 100.0;
                self.set.mix.levels.insert(s.exe.to_lowercase(), fader);
                if let Some(m) = self.mixer.as_ref().filter(|_| !self.set.mix.on) {
                    for one in self.sessions.iter().filter(|o| o.exe.eq_ignore_ascii_case(&s.exe)) {
                        let _ = m.set_app(one.pid, fader);
                    }
                }
            }
            let (rect, _) = ui.allocate_exact_size(vec2(56.0, 5.0), Sense::hover());
            meter(ui.painter(), rect, loud(s.peak), ink());
            let mut group = self.set.mix.group_of(&s.exe);
            ComboBox::from_id_salt("group").width(146.0).selected_text(group.label()).show_ui(ui, |ui| {
                for g in Group::ALL {
                    ui.selectable_value(&mut group, g, g.label());
                }
            });
            if group != self.set.mix.group_of(&s.exe) {
                self.set.mix.apps.insert(s.exe.to_lowercase(), group);
            }
        });
        let rect = row.response.rect.with_max_x(ui.max_rect().right());
        let over = glide(ui.ctx(), row.response.id.with("over"), if ui.rect_contains_pointer(rect) { 1.0 } else { 0.0 }, 0.12);
        ui.painter().set(slot, egui::Shape::rect_filled(rect, 8, ink().gamma_multiply(0.018 + over * 0.035)));
    }

    pub(super) fn sound_tab(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            head(ui, "Sound", match self.strip {
                Strip::Play => "Games, music and films",
                Strip::Talk => "The people you call",
                Strip::Mic => "Your own voice",
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let all = Strip::ALL.map(|s| (s, s.label().to_owned()));
                if choose(ui, "strip", &mut self.strip, &all, 300.0, 40.0).changed() {
                    self.turned = Instant::now();
                }
            });
        });
        ui.add_space(6.0);
        let strip = self.strip;
        arrive(ui, self.turned);
        if strip == Strip::Play {
            self.now_name = self.name_of(false);
            self.whole_card(ui);
        } else if strip == Strip::Mic {
            self.voice_route_card(ui);
        } else {
            self.route_card(ui, strip);
        }
        self.preset_card(ui, strip);
        self.eq_card(ui, strip);
        self.rack(ui, strip);
    }

    fn route_card(&mut self, ui: &mut Ui, strip: Strip) {
        let usual = format!("{} default ({})", system::NAME, self.name_of(false));
        card(ui, "Devices", |ui| {
            let live = self.labs.contains_key(&strip);
            ui.add_enabled_ui(!live, |ui| {
                cells(ui, &[1.0, 1.0], 62.0, |ui, i| {
                    let held = self.set.strips.entry(strip).or_default();
                    let (name, id, value) = if i == 0 { ("Listen to", "source", &mut held.source) } else { ("Play on", "output", &mut held.output) };
                    hint(ui, name);
                    combo(ui, id, ui.available_width(), value, &usual, &self.devices.0);
                });
            });
            ui.horizontal(|ui| {
                if ui.add(if live { Key::new("Stop") } else { primary("Go live") }).clicked() {
                    if live {
                        self.labs.remove(&strip);
                    } else {
                        let held = self.set.strips[&strip].clone();
                        match Lab::start(&held.source, true, &held.output, held.tone) {
                            Ok(l) => drop(self.labs.insert(strip, l)),
                            Err(e) => self.say(e, true),
                        }
                    }
                }
                if cfg!(windows) && ui.key("Choose where each app plays").on_hover_text("Opens Windows settings").clicked() {
                    open(std::path::Path::new("ms-settings:apps-volume"));
                }
                if ui.key("Refresh").clicked() {
                    self.devices = self.device_lists();
                }
            });
            hint(ui, if cfg!(windows) {
                "Send the app to a spare or virtual output in Windows, then listen to that here. For everything at once, use Whole computer under Play."
            } else {
                "In your sound settings or pavucontrol, send the app to RustleMix Talk, then listen to that here. For everything at once, use Whole computer under Play."
            });
        });
    }

    fn preset_card(&mut self, ui: &mut Ui, strip: Strip) {
        card(ui, "", |ui| {
            let held = self.set.strips[&strip].clone();
            let edited = self.set.find_preset(strip, &held.preset).is_none_or(|t| t != held.tone);
            let current = held.preset.clone();
            ui.horizontal(|ui| {
                title(ui, "Presets");
                ui.add_space(4.0);
                ui.label(RichText::new(&current).color(strip_color(strip)));
                if edited {
                    hint(ui, "edited");
                    if ui.key("Undo edits").clicked() && !self.set.use_preset(strip, &current) {
                        self.set.use_preset(strip, "Flat");
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("Search presets").desired_width(190.0).margin(vec2(10.0, 6.0)));
                });
            });
            let mut all: Vec<(String, String)> = presets::list(strip).iter().map(|p| (p.name.to_owned(), p.about.to_owned())).collect();
            all.extend(self.set.profiles.keys().map(|n| (n.clone(), "Saved by you".to_owned())));
            let wanted = self.find.trim().to_lowercase();
            all.retain(|(name, about)| format!("{name} {about}").to_lowercase().contains(&wanted));
            all.sort_by_key(|(name, _)| !held.starred.contains(name));
            if all.is_empty() {
                hint(ui, "No preset matches that search.");
            }
            // As many equal tiles as fit across the card.
            let across = (ui.available_width() / 240.0).floor().max(1.0);
            let width = ((ui.available_width() - 10.0 * (across - 1.0)) / across).floor() - 0.5;
            // Two rows are enough until someone goes looking, so the equaliser stays in view.
            let (total, few) = (all.len(), across as usize * 2);
            let short = !self.all_presets && wanted.is_empty() && total > few;
            if short {
                let spot = all.iter().position(|(n, _)| *n == current);
                if let Some(spot) = spot.filter(|s| *s >= few) {
                    all.swap(spot, few - 1);
                }
                all.truncate(few);
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for (name, about) in all {
                    let starred = self.set.strips[&strip].starred.contains(&name);
                    // Working a curve out takes far longer than drawing it, so keep each one.
                    let mine = self.set.profiles.get(&name);
                    let kept = self.curves.get(&(strip, name.clone())).filter(|(tone, _)| tone.as_ref() == mine);
                    let shape = match kept {
                        Some((_, shape)) => shape.clone(),
                        None => {
                            let shape = self.set.find_preset(strip, &name).map(|t| small_curve(&t)).unwrap_or_default();
                            self.curves.insert((strip, name.clone()), (mine.cloned(), shape.clone()));
                            shape
                        }
                    };
                    let (pick, star) = tile(ui, width, &name, &about, name == current, starred, strip_color(strip), &shape);
                    if pick {
                        self.set.use_preset(strip, &name);
                    }
                    if star {
                        let list = &mut self.set.strips.entry(strip).or_default().starred;
                        if starred { list.retain(|n| *n != name) } else { list.push(name) }
                    }
                }
            });
            ui.horizontal(|ui| {
                if wanted.is_empty() && total > few {
                    let text = if short { format!("Show all {total}") } else { "Show fewer".to_owned() };
                    if ui.key(text).clicked() {
                        self.all_presets = short;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| latch(ui, &mut self.sharing, "Save or share"));
            });
            if self.sharing {
                recess(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.share_row(ui, strip, &current);
                });
            }
        });
    }

    fn share_row(&mut self, ui: &mut Ui, strip: Strip, current: &str) {
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("Name your preset").desired_width(160.0));
            let name = self.new_name.trim().to_owned();
            let built_in = Strip::ALL.into_iter().flat_map(presets::list).any(|p| p.name.eq_ignore_ascii_case(&name));
            let mine = self.set.profiles.contains_key(&name);
            if ui.add_enabled(!name.is_empty() && !built_in, Key::new(if mine { "Replace" } else { "Save preset" })).clicked() {
                let held = self.set.strips.entry(strip).or_default();
                held.preset = name.clone();
                self.set.profiles.insert(name, held.tone.clone());
                self.new_name.clear();
            }
            if self.set.profiles.contains_key(current) && ui.add(Key::danger("Delete preset")).clicked() {
                self.set.profiles.remove(current);
                self.set.game_profiles.retain(|_, p| p != current);
                for held in self.set.strips.values_mut() {
                    held.starred.retain(|n| n != current);
                }
            }
            ui.add_space(10.0);
            if ui.key("Copy as code").clicked()
                && let Ok(code) = serde_json::to_string(&self.set.strips[&strip].tone)
            {
                ui.ctx().copy_text(code);
                self.say("Preset code copied.", false);
            }
            ui.add(egui::TextEdit::singleline(&mut self.code).hint_text("Paste a preset code").desired_width(150.0));
            if ui.add_enabled(!self.code.trim().is_empty(), Key::new("Load")).clicked() {
                match serde_json::from_str::<Tone>(self.code.trim()) {
                    Ok(tone) => {
                        self.set.strips.entry(strip).or_default().tone = tone.tidy();
                        self.code.clear();
                        self.say("Preset loaded. Give it a name to keep it.", false);
                    }
                    Err(_) => self.say("That is not a RustleMix preset code.", true),
                }
            }
        });
    }

    fn eq_card(&mut self, ui: &mut Ui, strip: Strip) {
        let playing = self.test.as_ref().filter(|(s, _)| *s == strip).map(|(_, l)| l).or(self.labs.get(&strip));
        let fresh = playing.map(|l| [false, true].map(|after| l.spectrum(after, &curve_points())));
        let live = fresh.is_some();
        if let Some(fresh) = fresh {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
            // Rise at once and fall gently, so the picture is readable.
            let fall = ui.input(|i| i.stable_dt).min(0.1) * 45.0;
            for (shown, new) in self.seen.iter_mut().zip(fresh) {
                shown.resize(new.len(), -120.0);
                shown.iter_mut().zip(new).for_each(|(s, n)| *s = n.max(*s - fall));
            }
        }
        let color = strip_color(strip);
        card(ui, "", |ui| {
            ui.horizontal(|ui| {
                switch(ui, &mut self.set.strips.entry(strip).or_default().tone.eq_on, "Equaliser");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.test_row(ui, strip));
            });
            if strip == Strip::Mic {
                self.listeners_note(ui, false);
            }
            let tone = &mut self.set.strips.entry(strip).or_default().tone;
            eq_graph(ui, tone, &mut self.band, color, live.then_some(&self.seen));
            hint(ui, if live {
                "Grey line: sound coming in. Filled: sound going out. Drag a dot, scroll over it for width, double-click to clear it."
            } else {
                "Drag a dot, scroll over it for width, double-click to clear it. Arrow keys make fine steps."
            });
            ui.horizontal_wrapped(|ui| {
                name_cell(ui, 74.0, "Quick fixes");
                for fix in if strip == Strip::Play { &tune::PLAY_FIXES } else { &tune::VOICE_FIXES } {
                    if ui.key(fix.0).on_hover_text(format!("{}. Click again for more.", fix.1)).clicked() {
                        fix.apply(tone);
                    }
                }
            });
            ui.horizontal(|ui| {
                name_cell(ui, 74.0, "Band");
                let names: Vec<(usize, String)> = (0..tone.bands.len()).map(|n| (n, (n + 1).to_string())).collect();
                choose(ui, "band", &mut self.band, &names, ui.available_width(), 32.0);
            });
            ui.add_space(2.0);
            let i = self.band.min(tone.bands.len().saturating_sub(1));
            cells(ui, &[3.3, 5.0], 166.0, |ui, side| {
                recess(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(142.0);
                    if side == 0 {
                        let Some(b) = tone.bands.get_mut(i) else { return };
                        ui.horizontal(|ui| {
                            let text = if b.on { "On" } else { "Off" };
                            latch(ui, &mut b.on, text).on_hover_text(format!("Use band {}", i + 1));
                            ComboBox::from_id_salt("shape").width(ui.available_width()).selected_text(b.shape.label()).show_ui(ui, |ui| {
                                for s in Shape::ALL {
                                    ui.selectable_value(&mut b.shape, s, s.label());
                                }
                            });
                        });
                        ui.horizontal_top(|ui| {
                            knob(ui, "Pitch", &mut b.hz, dial(20.0..=20_000.0, " Hz", 0, 1000.0).log(), color);
                            if b.shape.has_gain() {
                                knob(ui, "Level", &mut b.db, dial(-15.0..=15.0, " dB", 1, 0.0), color);
                            }
                            knob(ui, "Width Q", &mut b.q, dial(0.3..=10.0, "", 2, 1.41).log(), color);
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.set_min_height(30.0);
                            ui.label("Whole curve");
                        });
                        ui.horizontal_top(|ui| {
                            for (name, value) in
                                [("Bass", &mut tone.bass_db), ("Voice", &mut tone.voice_db), ("Treble", &mut tone.treble_db), ("Output", &mut tone.output_db)]
                            {
                                knob(ui, name, value, dial(-12.0..=12.0, " dB", 1, 0.0), color);
                            }
                            percent(ui, "Strength", &mut tone.eq_amount, 200.0, 100.0, color);
                        });
                    }
                });
            });
            let past = self.history.entry(strip).or_default();
            if !ui.input(|i| i.pointer.any_down()) {
                past.note(tone);
            }
            let mut tune_now = false;
            let idle = self.mic_check.is_none() && self.test.is_none();
            ui.horizontal(|ui| {
                switch(ui, &mut tone.eq_smart, "Smart bands").on_hover_text("Boosts ease off when that part is already loud, and cuts work harder there");
                switch(ui, &mut tone.eq_match, "Keep volume even").on_hover_text("Stops the equaliser making everything louder or quieter");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if strip == Strip::Mic && idle {
                        let r = ui.add(primary("Tune to my voice"));
                        tune_now = r.on_hover_text("Talk for a few seconds and the equaliser sets itself").clicked();
                    }
                    if ui.key("Reset").clicked() {
                        let flat = Tone::default();
                        (tone.bands, tone.eq_amount) = (flat.bands, flat.eq_amount);
                        (tone.bass_db, tone.voice_db, tone.treble_db, tone.output_db) = (0.0, 0.0, 0.0, 0.0);
                    }
                    if ui.add_enabled(past.can_redo(), Key::new("Redo")).clicked() {
                        past.redo(tone);
                    }
                    if ui.add_enabled(past.can_undo(), Key::new("Undo")).clicked() {
                        past.undo(tone);
                    }
                });
            });
            if tune_now {
                match MicCheck::start(&self.check_source()) {
                    Ok(c) => (self.mic_check, self.tune_next) = (Some(c), true),
                    Err(e) => self.say(e, true),
                }
            }
        });
    }

    /// Laid out from the right edge, so the first item added is the last one shown.
    fn test_row(&mut self, ui: &mut Ui, strip: Strip) {
        if let Some(check) = &self.mic_check {
            ui.label(RichText::new(format!("Speak now... {:.0}", check.left().as_secs_f32().ceil())).font(strong(15.0)).color(berry()));
            return;
        }
        if self.test.is_some() {
            if ui.key("Stop test").clicked() {
                self.test = None;
            }
            latch(ui, &mut self.plain, "Original").on_hover_text("Switch while it plays to hear it without RustleMix");
            return;
        }
        let mut sound = None;
        if strip == Strip::Mic {
            if let Some(take) = &self.mic_take
                && ui.key("Hear it again").clicked()
            {
                sound = Some(take.clone());
            }
            if ui.key("Record a mic check").clicked() {
                match MicCheck::start(&self.check_source()) {
                    Ok(c) => self.mic_check = Some(c),
                    Err(e) => self.say(e, true),
                }
            }
        } else {
            for (kind, name) in TestSound::ALL.into_iter().rev() {
                if ui.key(name).clicked() {
                    sound = Some(kind.make());
                }
            }
            hint(ui, "Try a sound");
        }
        if let Some(sound) = sound {
            self.play_test(strip, sound);
        }
    }

    pub(super) fn play_test(&mut self, strip: Strip, sound: Vec<[f32; 2]>) {
        self.plain = false;
        let held = self.set.strips[&strip].clone();
        // The Mic output may be a cable into a call, so checks use the normal speakers.
        let output = if strip == Strip::Mic { "" } else { &held.output };
        match Lab::play(sound, output, held.tone) {
            Ok(l) => self.test = Some((strip, l)),
            Err(e) => self.say(e, true),
        }
    }

    /// Everything besides the equaliser, as a rack of effects.
    fn rack(&mut self, ui: &mut Ui, strip: Strip) {
        let playing = self.test.as_ref().filter(|(s, _)| *s == strip).map(|(_, l)| l).or(self.labs.get(&strip));
        let meters = playing.map(Lab::meters);
        let color = strip_color(strip);
        let tone = &mut self.set.strips.entry(strip).or_default().tone;
        cells(ui, &[1.45, 1.0, 0.85], RACK, |ui, i| match i {
            0 => {
                let help = if tone.clean_voice {
                    "Keeps speech only. Removes fans, clicks and chatter, so not for music or games."
                } else {
                    "Turns down steady noise such as fans and hiss. Safe for music and games."
                };
                module(ui, RACK, &mut tone.clean_on, "Noise removal", help, |ui| {
                    percent(ui, "Strength", &mut tone.clean, 100.0, 80.0, color);
                    ui.vertical(|ui| {
                        ui.add_space(30.0);
                        let kinds = [(true, "Voice AI".to_owned()), (false, "Any sound".to_owned())];
                        choose(ui, "kind", &mut tone.clean_voice, &kinds, ui.available_width().min(190.0), 34.0);
                    });
                });
            }
            1 => module(ui, RACK, &mut tone.ess_on, "De-esser", "Softens sharp s sounds.", |ui| {
                knob(ui, "At most", &mut tone.ess_db, dial(0.0..=12.0, " dB", 0, 6.0), color);
                knob(ui, "From", &mut tone.ess_hz, dial(4000.0..=9000.0, " Hz", 0, 6000.0), color);
            }),
            _ => module(ui, RACK, &mut tone.gate_on, "Noise gate", "Silent until you are louder than this.", |ui| {
                knob(ui, "Opens at", &mut tone.gate_db, dial(-80.0..=-20.0, " dB", 0, -50.0), color);
            }),
        });
        ui.add_space(4.0);
        let now = match meters {
            Some((loud, squeeze)) if loud > -70.0 => (format!("Now {loud:.1} LUFS"), format!("Now turning down by {squeeze:.1} dB")),
            _ => ("Podcasts usually aim for -16".to_owned(), "Evens out loud and quiet moments. Peaks are always held at -1 dB.".to_owned()),
        };
        cells(ui, &[1.0, 2.1], RACK, |ui, i| match i {
            0 => module(ui, RACK, &mut tone.level_on, "Even loudness", &now.0, |ui| {
                knob(ui, "Target", &mut tone.level_target_db, dial(-36.0..=-12.0, " LUFS", 0, -16.0), color);
            }),
            _ => module(ui, RACK, &mut tone.comp_on, "Compressor", &now.1, |ui| {
                knob(ui, "Starts at", &mut tone.comp_threshold_db, dial(-50.0..=0.0, " dB", 0, -20.0), color);
                knob(ui, "Ratio", &mut tone.comp_ratio, dial(1.0..=10.0, ":1", 1, 3.0), color);
                knob(ui, "Attack", &mut tone.comp_attack_ms, dial(0.5..=100.0, " ms", 1, 10.0).log(), color);
                knob(ui, "Release", &mut tone.comp_release_ms, dial(20.0..=1000.0, " ms", 0, 150.0).log(), color);
                if !tone.level_on {
                    knob(ui, "Make-up", &mut tone.comp_makeup_db, dial(0.0..=18.0, " dB", 0, 0.0), color);
                }
            }),
        });
        if strip == Strip::Mic {
            return;
        }
        ui.add_space(4.0);
        cells(ui, &[1.0], RACK, |ui, _| {
            let help = "Widens the sound and adds a touch of room. Headphones mode also blends the ears the way speakers do.";
            module(ui, RACK, &mut tone.space_on, "Spatial sound", help, |ui| {
                percent(ui, "Width", &mut tone.width, 100.0, 50.0, color);
                percent(ui, "Room", &mut tone.room, 100.0, 20.0, color);
                ui.vertical(|ui| {
                    ui.add_space(30.0);
                    let kinds = [(true, "Headphones".to_owned()), (false, "Speakers".to_owned())];
                    choose(ui, "for", &mut tone.headphones, &kinds, 220.0, 34.0);
                });
            });
        });
    }

    pub(super) fn sound_logic(&mut self) {
        let broken: Vec<Strip> = self.labs.iter().filter(|(_, l)| l.failed()).map(|(s, _)| *s).collect();
        for s in broken {
            // Try once to carry on, for example after a sample rate change.
            let next = self.labs.remove(&s).map(|old| old.again());
            match next {
                Some(Ok(lab)) => drop(self.labs.insert(s, lab)),
                Some(Err(e)) => self.say(format!("{} stopped: {e}", s.label()), true),
                None => {}
            }
        }
        if self.test.as_ref().is_some_and(|(_, l)| l.finished() || l.failed()) {
            self.test = None;
        }
        for (s, l) in &self.labs {
            l.set_tone(&self.set.strips[s].tone);
        }
        if let Some((s, l)) = &self.test {
            l.set_tone(&if self.plain { Tone::default() } else { self.set.strips[s].tone.clone() });
        }
        if self.mic_check.as_ref().is_some_and(|c| c.left().is_zero())
            && let Some(check) = self.mic_check.take()
        {
            let take = check.finish();
            self.mic_take = Some(take.clone());
            if std::mem::take(&mut self.tune_next) {
                let tone = &mut self.set.strips.entry(Strip::Mic).or_default().tone;
                match tune::fit_voice(&take, crate::lab::TEST_RATE as f32, tone) {
                    Ok(t) => {
                        *tone = t;
                        self.say("Tuned to your voice. Press Original while it plays to compare.", false);
                    }
                    Err(e) => return self.say(e, true),
                }
            }
            self.play_test(Strip::Mic, take);
        }
    }

    pub(super) fn remember_levels(&mut self) {
        if let Some(Ok(list)) = self.mixer.as_ref().map(Mixer::sessions) {
            self.before_mix = list.iter().map(|s| (s.pid, Fader { volume: s.volume, muted: s.muted })).collect();
        }
    }

    /// Put every app back to the volume it had before the group mix was switched on.
    pub(super) fn restore_levels(&mut self) {
        if let Some(m) = &self.mixer {
            for (pid, fader) in self.before_mix.drain() {
                let own = self.sessions.iter().find(|s| s.pid == pid).and_then(|s| self.set.mix.app_level(&s.exe));
                let _ = m.set_app(pid, own.unwrap_or(fader));
            }
        }
    }
}

/// The height every rack module shares.
const RACK: f32 = 214.0;

/// A knob for a share stored as 0 to 1.
fn percent(ui: &mut Ui, name: &str, value: &mut f32, most: f32, home: f32, color: Color32) {
    let mut shown = *value * 100.0;
    if knob(ui, name, &mut shown, dial(0.0..=most, "%", 0, home), color).changed() || (shown - *value * 100.0).abs() > 0.01 {
        *value = shown / 100.0;
    }
}

/// A preset's curve in 32 steps, for its tile.
fn small_curve(tone: &Tone) -> Vec<f32> {
    (0..32).map(|i| tone.response_db(30.0 * 500f32.powf(i as f32 / 31.0), 48_000.0) - tone.output_db).collect()
}

/// A preset tile. Returns (picked, star clicked).
#[allow(clippy::too_many_arguments)]
fn tile(ui: &mut Ui, width: f32, name: &str, about: &str, current: bool, starred: bool, color: Color32, shape: &[f32]) -> (bool, bool) {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 84.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, current, format!("{name}: {about}")));
    let star_rect = egui::Rect::from_min_size(rect.right_top() + vec2(-32.0, 5.0), vec2(26.0, 26.0));
    let star_r = ui.interact(star_rect, r.id.with("star"), Sense::click());
    star_r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, starred, format!("Favourite {name}")));
    let over = r.hovered() || star_r.hovered();
    let on = glide(ui.ctx(), r.id.with("on"), if current { 1.0 } else { 0.0 }, 0.16);
    let hover = glide(ui.ctx(), r.id.with("hover"), if over { 1.0 } else { 0.0 }, 0.14);
    ui.painter().add(plate(rect, 10, well().lerp_to_gamma(key_fill(), (on * 0.7 + hover * 0.5).min(1.0)), true));
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let strokes = glide(ui.ctx(), r.id.with("line"), if over || current { 1.0 } else { 0.35 }, 0.14);
    let mid = rect.bottom() - 17.0;
    let points = shape.iter().enumerate().map(|(i, db)| {
        let x = rect.left() + 13.0 + (rect.width() - 26.0) * i as f32 / (shape.len() - 1) as f32;
        pos2(x, mid - db.clamp(-12.0, 12.0))
    });
    p.line(points.collect(), Stroke::new(1.5, color.gamma_multiply(strokes)));
    p.text(rect.left_top() + vec2(13.0, 9.0), Align2::LEFT_TOP, name, strong(14.0), ink());
    p.text(rect.left_top() + vec2(13.0, 29.0), Align2::LEFT_TOP, about, FontId::proportional(12.0), soft());
    if on > 0.0 {
        p.rect_stroke(rect, 10, Stroke::new(1.5, color.gamma_multiply(on)), StrokeKind::Inside);
    }
    if r.has_focus() {
        p.rect_stroke(rect.shrink(3.0), 8, Stroke::new(1.0, ink()), StrokeKind::Inside);
    }
    let shade = if starred || star_r.hovered() || star_r.has_focus() { color } else { soft().gamma_multiply(0.3 + hover * 0.7) };
    star(&p, star_rect.center(), 6.5, shade, starred);
    (r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked(), star_r.clicked())
}
