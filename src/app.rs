//! The RustleMix window.

mod look;
mod parts;
mod skin;
mod sound;
mod updates;
mod voice;
mod whole;

pub use whole::repair;

use crate::aim::{self, Drill, Phase, Range, Reaction};
use crate::clips::{self, Clip, Recorder};
use crate::dsp::Tone;
use crate::events::{EventServer, PORT};
use crate::games::{self, Game};
use crate::lab::{self, Lab, MicCheck};
use crate::mixer::{AppSession, Device, Fader, Mixer};
use crate::presets::{self, Strip};
use crate::settings::{self, Action, HotkeyListener, Settings};
use crate::system;
use crate::tune;
use crate::update::Release;
use eframe::egui::{self, Align, Align2, ComboBox, FontId, Layout, RichText, ScrollArea, Sense, Slider, Ui, vec2};
use look::*;
use parts::*;
use skin::{display, glide, plate};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Mixer,
    Lab,
    Clips,
    Aim,
    Games,
    Gear,
    Settings,
}

const TABS: [(Tab, &str); 7] = [
    (Tab::Mixer, "Mixer"),
    (Tab::Lab, "Sound"),
    (Tab::Clips, "Clips"),
    (Tab::Aim, "Aim"),
    (Tab::Games, "Games"),
    (Tab::Gear, "Gear"),
    (Tab::Settings, "Settings"),
];

/// Results from slow work done off the UI thread.
enum Done {
    Recorder(Result<Recorder, String>),
    Clip(Result<PathBuf, String>),
    Games(Vec<Game>),
    Running(Option<Game>),
    /// The answer, and whether the user asked for it.
    Checked(Result<Option<Release>, String>, bool),
    Downloaded(Result<PathBuf, String>),
}

/// Where RustleMix is with its own updates.
enum Update {
    Unknown,
    Checking,
    Newest,
    Ready(Release),
    Loading(Release, Arc<AtomicU32>),
}

struct Trim {
    path: PathBuf,
    from: f32,
    to: f32,
}

struct Converter {
    from: usize,
    to: usize,
    sens: f64,
    from_dpi: f64,
    to_dpi: f64,
}

pub struct App {
    tab: Tab,
    file: PathBuf,
    set: Settings,
    saved: Settings,
    changed: Instant,
    notice: Option<(String, bool, Instant)>,
    update: Update,
    /// When to look for a new version next.
    look_again: Instant,
    done: Receiver<Done>,
    tell: Sender<Done>,
    ctx: egui::Context,

    mixer: Option<Mixer>,
    master: Fader,
    sessions: Vec<AppSession>,
    before_mix: HashMap<u32, Fader>,
    polled: Instant,
    applied: Instant,

    devices: (Vec<String>, Vec<String>),
    outputs: Vec<Device>,
    inputs: Vec<Device>,
    now_out: String,
    now_in: String,
    now_name: String,
    looked_devices: Instant,
    live: Option<whole::Live>,
    voice: Option<voice::Voice>,
    reclaimed: Instant,
    open_apps: Vec<String>,
    looked_apps: Instant,
    reaction: Option<Reaction>,
    mic: Option<Fader>,
    labs: BTreeMap<Strip, Lab>,
    test: Option<(Strip, Lab)>,
    mic_check: Option<MicCheck>,
    mic_take: Option<Vec<[f32; 2]>>,
    strip: Strip,
    band: usize,
    history: BTreeMap<Strip, tune::History>,
    /// The test sound is playing without any changes.
    plain: bool,
    all_presets: bool,
    /// Preset tile curves, with the saved preset each was made from.
    curves: BTreeMap<(Strip, String), (Option<Tone>, Vec<f32>)>,
    /// How far the page still has to scroll.
    glide: f32,
    /// Whether the save and share row is open.
    sharing: bool,
    /// When the sound channel and the page last changed, for the fade in.
    turned: Instant,
    opened: Instant,
    /// Spectrum on show, before and after processing.
    seen: [Vec<f32>; 2],
    /// Fit the equaliser to the recording being made.
    tune_next: bool,
    find: String,
    new_name: String,
    code: String,

    recorder: Option<Recorder>,
    starting: bool,
    saving: bool,
    gallery: Vec<Clip>,
    trim: Option<Trim>,
    confirm_delete: Option<PathBuf>,
    last_auto: Option<Instant>,
    folder_text: String,

    range: Option<Range>,
    dot_size: f32,
    convert: Converter,

    running: Option<Game>,
    looked: Instant,
    scanning: bool,
    game_folder: String,

    gear: Vec<(String, String, String)>,
    events: Option<EventServer>,
    hotkeys: HotkeyListener,
    autorun: bool,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        let file = settings::settings_file();
        let (set, warning) = Settings::load(&file);
        skin::fonts(ctx);
        style(ctx, set.night);
        skin::set_motion(ctx, set.motion);
        let (tell, done) = channel();
        let past = Instant::now() - Duration::from_secs(60);
        let mut app = App {
            tab: Tab::Mixer,
            file,
            saved: set.clone(),
            changed: Instant::now(),
            notice: None,
            update: Update::Unknown,
            look_again: Instant::now() + Duration::from_secs(10),
            done,
            tell,
            ctx: ctx.clone(),
            mixer: Mixer::new().ok(),
            master: Fader::default(),
            sessions: vec![],
            before_mix: HashMap::new(),
            polled: past,
            applied: past,
            devices: lab::device_names(),
            outputs: vec![],
            inputs: vec![],
            now_out: String::new(),
            now_in: String::new(),
            now_name: String::new(),
            looked_devices: past,
            live: None,
            voice: None,
            reclaimed: past,
            open_apps: vec![],
            looked_apps: past,
            reaction: None,
            mic: None,
            labs: BTreeMap::new(),
            test: None,
            mic_check: None,
            mic_take: None,
            strip: Strip::Play,
            band: 5,
            history: BTreeMap::new(),
            plain: false,
            all_presets: false,
            sharing: false,
            curves: BTreeMap::new(),
            glide: 0.0,
            turned: past,
            opened: Instant::now(),
            seen: Default::default(),
            tune_next: false,
            find: String::new(),
            new_name: String::new(),
            code: String::new(),
            recorder: None,
            starting: false,
            saving: false,
            gallery: clips::gallery(&set.clips.folder),
            trim: None,
            confirm_delete: None,
            last_auto: None,
            folder_text: set.clips.folder.display().to_string(),
            range: None,
            dot_size: 0.03,
            convert: Converter { from: 0, to: 2, sens: 1.0, from_dpi: 800.0, to_dpi: 800.0 },
            running: None,
            looked: past,
            scanning: false,
            game_folder: String::new(),
            gear: list_gear(),
            events: None,
            hotkeys: listen(&set, ctx),
            autorun: system::starts_by_itself(),
            set,
        };
        if let Some(w) = warning {
            app.say(w, true);
        }
        app.sync_events();
        // An earlier run may have ended before it could put the output back.
        if let Some(m) = &app.mixer {
            whole::undo_all(&mut app.set, m);
            m.make_cables();
            if cfg!(target_os = "linux") {
                // Takes those devices away again if RustleMix crashes.
                system::start_guard();
            }
        }
        app.refresh_devices();
        if app.set.whole_on {
            app.start_whole();
        }
        if app.set.mic_on {
            app.start_voice();
        }
        if app.set.mix.on {
            app.remember_levels();
        }
        app
    }

    fn say(&mut self, text: impl Into<String>, bad: bool) {
        self.notice = Some((text.into(), bad, Instant::now()));
    }

    fn work(&self, job: impl FnOnce() -> Done + Send + 'static) {
        let (tell, ctx) = (self.tell.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tell.send(job());
            ctx.request_repaint();
        });
    }

    fn sync_events(&mut self) {
        if !self.set.clip_on_event {
            self.events = None;
        } else if self.events.is_none() {
            match EventServer::start(PORT) {
                Ok(s) => self.events = Some(s),
                Err(_) => {
                    self.set.clip_on_event = false;
                    self.say(format!("Port {PORT} is already in use, so game events stay off."), true);
                }
            }
        }
    }

    fn toggle_recording(&mut self) {
        if self.starting {
            return;
        }
        if self.recorder.take().is_some() {
            self.say("Replay buffer stopped.", false);
        } else {
            self.starting = true;
            let settings = self.set.clips.clone();
            self.work(move || Done::Recorder(Recorder::start(&settings)));
        }
    }

    fn save_clip(&mut self, label: &str) {
        let Some(job) = self.recorder.as_ref().filter(|_| !self.saving).map(|r| r.save_job(label)) else {
            if self.recorder.is_none() {
                self.say("Start the replay buffer first.", true);
            }
            return;
        };
        self.saving = true;
        self.work(move || Done::Clip(job()));
    }

    /// Automatic clips wait for a full buffer length so they do not overlap.
    fn auto_clip(&mut self, label: &str) {
        let gap = Duration::from_secs(u64::from(self.set.clips.seconds));
        if self.recorder.is_some() && self.last_auto.is_none_or(|t| t.elapsed() > gap) {
            self.last_auto = Some(Instant::now());
            self.save_clip(label);
        }
    }

    fn receive(&mut self) {
        while let Ok(done) = self.done.try_recv() {
            match done {
                Done::Recorder(result) => {
                    self.starting = false;
                    match result {
                        Ok(r) => {
                            self.recorder = Some(r);
                            self.say("Replay buffer is running.", false);
                        }
                        Err(e) => self.say(e, true),
                    }
                }
                Done::Clip(result) => {
                    self.saving = false;
                    match result {
                        Ok(p) => self.say(format!("Saved {}", p.file_name().unwrap_or_default().to_string_lossy()), false),
                        Err(e) => self.say(e, true),
                    }
                    self.gallery = clips::gallery(&self.set.clips.folder);
                }
                Done::Games(found) => {
                    self.scanning = false;
                    let by_hand = self.set.games.iter().filter(|g| g.store == "Added").cloned();
                    let mut all: Vec<Game> = by_hand.chain(found).collect();
                    all.sort_by_key(|g| g.name.to_lowercase());
                    let count = all.len();
                    self.say(format!("Found {count} game{}.", if count == 1 { "" } else { "s" }), false);
                    self.set.games = all;
                }
                Done::Running(game) => {
                    if game != self.running {
                        let linked = game.as_ref().and_then(|g| self.set.game_profiles.get(&g.name)).cloned();
                        if let Some(p) = linked.filter(|p| self.set.use_preset(Strip::Play, p)) {
                            self.say(format!("Switched Play to {p}."), false);
                        }
                        self.running = game;
                    }
                }
                Done::Checked(result, asked) => {
                    self.update = match result {
                        Ok(Some(r)) => {
                            self.say(format!("RustleMix {} is ready to install.", r.version), false);
                            Update::Ready(r)
                        }
                        Ok(None) => Update::Newest,
                        Err(e) => {
                            // Being offline is not worth interrupting a game for.
                            if asked {
                                self.say(e, true);
                            }
                            Update::Unknown
                        }
                    };
                }
                Done::Downloaded(result) => self.install(result),
            }
        }
        while let Ok(action) = self.hotkeys.pressed.try_recv() {
            match action {
                Action::SaveClip => self.save_clip("Clip"),
                Action::ToggleRecording => self.toggle_recording(),
                Action::ToggleMic => match self.mixer.as_ref().map(Mixer::toggle_mic) {
                    Some(Ok(true)) => self.say("Microphone muted.", false),
                    Some(Ok(false)) => self.say("Microphone on.", false),
                    _ => self.say("No microphone was found.", true),
                },
            }
        }
        while let Some(event) = self.events.as_ref().and_then(|e| e.inbox.try_recv().ok()) {
            if self.set.wants_event(&event.event) {
                self.auto_clip(&format!("{} {}", event.game, event.event));
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.receive();
        if self.set.look_for_updates && Instant::now() >= self.look_again {
            self.check_updates(false);
        }

        if self.applied.elapsed() > Duration::from_millis(500) {
            self.applied = Instant::now();
            if let Some(m) = &self.mixer {
                let _ = m.apply(&self.set.mix);
            }
        }
        if self.recorder.as_mut().is_some_and(|r| !r.alive()) {
            self.recorder = None;
            self.say("Recording stopped by itself. Check the monitor number and that ffmpeg is up to date.", true);
        }
        let mic = self.recorder.as_ref().map_or(0.0, Recorder::take_mic_peak);
        if self.set.clip_on_loud && mic >= self.set.loud_level {
            self.auto_clip("Loud moment");
        }
        self.sound_logic();
        self.whole_logic();
        if !self.set.games.is_empty() && self.looked.elapsed() > Duration::from_secs(5) {
            self.looked = Instant::now();
            let list = self.set.games.clone();
            self.work(move || Done::Running(games::running(&list)));
        }
        // Save shortly after the last change instead of on every slider step.
        if self.set == self.saved {
            self.changed = Instant::now();
        } else if self.changed.elapsed() > Duration::from_secs(1) {
            self.saved = self.set.clone();
            if let Err(e) = self.set.save(&self.file) {
                self.say(format!("Settings could not be saved: {e}"), true);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let whole = ui.max_rect();
        skin::backdrop(ui, whole);
        egui::Panel::left("rail").resizable(false).exact_size(188.0).show_separator_line(false).frame(egui::Frame::new().inner_margin(14)).show(ui, |ui| self.rail(ui));
        let space = egui::Margin { left: 6, right: 12, top: 18, bottom: 0 };
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(space)).show(ui, |ui| {
            if self.tab == Tab::Aim && (self.range.is_some() || self.reaction.is_some()) {
                if self.range.is_some() { self.play_range(ui) } else { self.play_reaction(ui) }
                return;
            }
            skin::glide_scroll(ui, &mut self.glide);
            ScrollArea::vertical().id_salt(self.tab as usize).auto_shrink([false, false]).show(ui, |ui| {
                // Room for the scroll bar, so it never covers a card.
                ui.set_max_width(ui.available_width() - 10.0);
                arrive(ui, self.opened);
                match self.tab {
                    Tab::Mixer => self.mixer_tab(ui),
                    Tab::Lab => self.sound_tab(ui),
                    Tab::Clips => self.clips_tab(ui),
                    Tab::Games => self.games_tab(ui),
                    Tab::Gear => self.gear_tab(ui),
                    Tab::Settings => self.settings_tab(ui),
                    Tab::Aim => self.aim_tab(ui),
                }
                ui.add_space(12.0);
            });
        });
        self.toast(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.stop_whole();
        self.stop_voice();
        self.restore_levels();
        if let Some(m) = &self.mixer {
            m.drop_cables();
        }
        let _ = self.set.save(&self.file);
    }
}

/// Fade a page in and let it settle upwards after `since`.
fn arrive(ui: &mut Ui, since: Instant) {
    let t = if skin::motion() { (since.elapsed().as_secs_f32() / 0.22).min(1.0) } else { 1.0 };
    if t < 1.0 {
        let rest = (1.0 - t).powi(3);
        ui.multiply_opacity(1.0 - rest);
        ui.add_space(rest * 14.0);
        ui.ctx().request_repaint();
    }
}

impl App {
    fn rail(&mut self, ui: &mut Ui) {
        let edge = ui.max_rect().expand(14.0);
        ui.painter().rect_filled(edge, 0, well().gamma_multiply(0.55));
        ui.painter().vline(edge.right() - 0.5, edge.y_range(), egui::Stroke::new(1.0, line()));
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            mark(ui.painter(), rect);
            ui.label(RichText::new("RustleMix").font(display(20.0)));
        });
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let slot = ui.painter().add(egui::Shape::Noop);
        let now = TABS.iter().position(|(tab, _)| *tab == self.tab).unwrap_or(0);
        let at = glide(ui.ctx(), rail_id(), now as f32, 0.18);
        let mut first = None;
        for (i, (tab, name)) in TABS.into_iter().enumerate() {
            let (r, rect) = rail_item(ui, i, name, self.tab == tab);
            first.get_or_insert(rect);
            if r.clicked() && self.tab != tab {
                self.tab = tab;
                self.opened = Instant::now();
                self.glide = 0.0;
                self.range = None;
                self.reaction = None;
            }
        }
        if let Some(first) = first {
            let here = first.translate(vec2(0.0, at * 42.0));
            let glow = skin::edge(here, 8.0, 0.5);
            ui.painter().set(slot, egui::Shape::Vec(vec![egui::Shape::rect_filled(here, 8, ink()), glow]));
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut light = |on: bool, text: &str| {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{text}: {}", if on { "on" } else { "off" })));
                let t = glide(ui.ctx(), r.id, if on { 1.0 } else { 0.0 }, 0.2);
                led(ui.painter(), rect.left_center() + vec2(12.0, 0.0), on.then(ink));
                let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                p.text(rect.left_center() + vec2(26.0, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(12.5), soft().lerp_to_gamma(ink(), t));
            };
            if let Some(g) = &self.running {
                light(true, &format!("Playing {}", g.name));
            }
            light(self.recorder.is_some(), "Replay buffer");
            for s in Strip::ALL.into_iter().rev() {
                light(self.labs.contains_key(&s), s.label());
            }
            light(self.set.mix.on, "Group mix");
            light(self.live.is_some(), "Whole computer");
            if let Update::Ready(r) = &self.update {
                let text = format!("Update to {}", r.version);
                ui.add_space(8.0);
                if ui.add(primary(text)).clicked() && self.tab != Tab::Settings {
                    self.tab = Tab::Settings;
                    self.opened = Instant::now();
                    self.glide = 0.0;
                    self.range = None;
                    self.reaction = None;
                }
            }
        });
    }

    /// A short message that slides in at the bottom and leaves by itself.
    fn toast(&self, ui: &Ui) {
        let Some((text, bad, at)) = &self.notice else { return };
        let (age, stay) = (at.elapsed().as_secs_f32(), if *bad { 15.0 } else { 6.0 });
        if age >= stay {
            return;
        }
        let t = if skin::motion() { (age / 0.2).min((stay - age) / 0.25).clamp(0.0, 1.0) } else { 1.0 };
        if t < 1.0 {
            ui.ctx().request_repaint();
        }
        let rise = (1.0 - t).powi(2) * 16.0;
        egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Foreground).interactable(false).anchor(Align2::RIGHT_BOTTOM, vec2(-24.0, rise - 20.0)).show(ui.ctx(), |ui| {
            ui.multiply_opacity(t);
            let slot = ui.painter().add(egui::Shape::Noop);
            let out = egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_max_width(460.0);
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    led(ui.painter(), dot.center(), Some(if *bad { berry() } else { ink() }));
                    ui.add(egui::Label::new(text).wrap());
                });
            });
            ui.painter().set(slot, plate(out.response.rect, 10, key_fill(), false));
        });
    }

    fn clips_tab(&mut self, ui: &mut Ui) {
        head(ui, "Clips", "Save the last moments of your screen");
        ui.add_space(6.0);
        card(ui, "Replay buffer", |ui| {
            let on = self.recorder.is_some();
            ui.horizontal(|ui| {
                let label = if self.starting { "Starting..." } else if on { "Stop buffer" } else { "Start buffer" };
                if ui.add_enabled(!self.starting, primary(label)).clicked() {
                    self.toggle_recording();
                }
                if ui.add_enabled(on && !self.saving, Key::new("Save clip")).clicked() {
                    self.save_clip("Clip");
                }
            });
            ui.add_enabled_ui(!on && !self.starting, |ui| {
                let c = &mut self.set.clips;
                let size = format!("About {} MB per clip", c.estimated_mb());
                cells(ui, &[1.0, 1.15, 1.35], 138.0, |ui, i| {
                    recess(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(114.0);
                        match i {
                            0 => {
                                ui.horizontal_top(|ui| {
                                    let mut seconds = c.seconds as f32;
                                    knob(ui, "Length", &mut seconds, dial(10.0..=300.0, " s", 0, 30.0), ink());
                                    c.seconds = seconds.round() as _;
                                    let mut mbps = c.mbps as f32;
                                    knob(ui, "Mbit/s", &mut mbps, dial(4.0..=50.0, "", 0, 16.0), ink());
                                    c.mbps = mbps.round() as _;
                                });
                            }
                            1 => {
                                for (id, name, value, options, unit) in [
                                    ("height", "Picture", &mut c.height, &[720, 1080, 1440, 2160][..], "p"),
                                    ("fps", "Speed", &mut c.fps, &[30, 60][..], " fps"),
                                    ("monitor", "Screen", &mut c.monitor, &[0, 1, 2, 3][..], ""),
                                ] {
                                    let show = |v: u32| if id == "monitor" { format!("Monitor {}", v + 1) } else { format!("{v}{unit}") };
                                    ui.horizontal(|ui| {
                                        name_cell(ui, 54.0, name);
                                        ComboBox::from_id_salt(id).width(ui.available_width()).selected_text(show(*value)).show_ui(ui, |ui| {
                                            for o in options {
                                                ui.selectable_value(value, *o, show(*o));
                                            }
                                        });
                                    });
                                }
                            }
                            _ => {
                                ui.add_space(4.0);
                                switch(ui, &mut c.sound, "Record PC sound");
                                ui.add_space(4.0);
                                switch(ui, &mut c.mic, "Record my microphone");
                                ui.add_space(4.0);
                                hint(ui, &size);
                            }
                        }
                    });
                });
            });
        });
        card(ui, "Save clips automatically", |ui| {
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.set.clips.mic, |ui| {
                    switch(ui, &mut self.set.clip_on_loud, "When I get loud");
                    ui.add(Slider::new(&mut self.set.loud_level, 0.1..=1.0).fixed_decimals(1).text("level"));
                });
                if !self.set.clips.mic {
                    ui.label(RichText::new("Needs microphone recording").color(soft()));
                }
            });
            ui.horizontal(|ui| {
                if switch(ui, &mut self.set.clip_on_event, "When a game sends").changed() {
                    self.sync_events();
                }
                ui.text_edit_singleline(&mut self.set.event_names);
            });
            ui.label(RichText::new(format!("Send events to http://127.0.0.1:{PORT}/event as {{\"game\": \"...\", \"event\": \"...\"}}")).color(soft()));
        });
        card(ui, "Saved clips", |ui| {
            ui.horizontal(|ui| {
                if ui.key("Refresh").clicked() {
                    self.gallery = clips::gallery(&self.set.clips.folder);
                }
                if ui.key("Open folder").clicked() {
                    open(&self.set.clips.folder);
                }
            });
            if self.gallery.is_empty() {
                ui.label(RichText::new("No clips yet.").color(soft()));
            }
            for clip in self.gallery.clone() {
                ui.push_id(&clip.path, |ui| {
                    ui.horizontal(|ui| {
                        name_cell(ui, 330.0, &clip.name);
                        ui.label(RichText::new(format!("{:.1} MB", clip.bytes as f64 / 1e6)).color(soft()));
                        ui.label(RichText::new(ago(clip.saved)).color(soft()));
                        if ui.key("Play").clicked() {
                            open(&clip.path);
                        }
                        if ui.key("Trim").clicked() {
                            self.trim = Some(Trim { path: clip.path.clone(), from: 0.0, to: 10.0 });
                        }
                        if self.confirm_delete.as_ref() == Some(&clip.path) {
                            if ui.add(Key::danger("Delete for good")).clicked() {
                                if let Err(e) = std::fs::remove_file(&clip.path) {
                                    self.say(e.to_string(), true);
                                }
                                self.confirm_delete = None;
                                self.gallery = clips::gallery(&self.set.clips.folder);
                            }
                            if ui.key("Keep").clicked() {
                                self.confirm_delete = None;
                            }
                        } else if ui.key("Delete").clicked() {
                            self.confirm_delete = Some(clip.path.clone());
                        }
                    });
                    if let Some(t) = self.trim.as_mut().filter(|t| t.path == clip.path) {
                        let (mut go, mut close) = (false, false);
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut t.from).range(0.0..=600.0).speed(0.1).prefix("from ").suffix(" s"));
                            ui.add(egui::DragValue::new(&mut t.to).range(0.0..=600.0).speed(0.1).prefix("to ").suffix(" s"));
                            go = ui.add_enabled(!self.saving, Key::new("Save trimmed copy")).clicked();
                            close = ui.key("Close").clicked();
                        });
                        if go {
                            let (path, from, to) = (t.path.clone(), t.from, t.to);
                            self.saving = true;
                            self.work(move || Done::Clip(clips::trim(&path, from, to)));
                        }
                        if go || close {
                            self.trim = None;
                        }
                    }
                });
            }
        });
    }

    fn aim_tab(&mut self, ui: &mut Ui) {
        head(ui, "Aim", "Practise, measure and match your sensitivity");
        ui.add_space(6.0);
        card(ui, "Reaction time", |ui| {
            hint(ui, format!("{} tries. Wait for the colour to change, then click or press Space as fast as you can.", aim::TRIES));
            ui.horizontal(|ui| {
                if ui.add(primary("Start test")).clicked() {
                    let seed = std::time::UNIX_EPOCH.elapsed().map_or(1, |d| d.subsec_nanos());
                    self.reaction = Some(Reaction::new(ui.input(|i| i.time), seed));
                }
                let best = self.set.reactions.iter().map(|r| r.average).fold(f32::MAX, f32::min);
                if let Some(last) = self.set.reactions.last() {
                    ui.label(RichText::new(format!("Last {:.0} ms", last.average)).font(display(26.0)));
                    ui.label(format!("fastest try {:.0} ms, best average {best:.0} ms", last.best));
                }
            });
            hint(ui, "Includes your screen, mouse and PC delay, often 20 to 60 ms, so compare with yourself on the same setup.");
        });
        card(ui, "Match your sensitivity", |ui| {
            let c = &mut self.convert;
            egui::Grid::new("sens").num_columns(4).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("From");
                game_yaw(ui, "from", &mut c.from);
                ui.add(egui::DragValue::new(&mut c.sens).range(0.001..=1000.0).speed(0.01).prefix("sensitivity "));
                ui.add(egui::DragValue::new(&mut c.from_dpi).range(50.0..=50_000.0).prefix("DPI "));
                ui.end_row();
                ui.label("To");
                game_yaw(ui, "to", &mut c.to);
                let result = aim::convert(aim::GAMES[c.from].1, c.sens, c.from_dpi, aim::GAMES[c.to].1, c.to_dpi);
                let text = result.map_or("-".into(), |v| format!("{v:.3}"));
                ui.label(RichText::new(&text).font(display(24.0)));
                ui.add(egui::DragValue::new(&mut c.to_dpi).range(50.0..=50_000.0).prefix("DPI "));
                if ui.key("Copy").clicked() {
                    ui.ctx().copy_text(text);
                }
                ui.end_row();
            });
            if let Some(cm) = aim::cm_per_turn(aim::GAMES[c.from].1, c.sens, c.from_dpi) {
                ui.label(RichText::new(format!("A full turn takes {cm:.1} cm of mouse movement.")).color(soft()));
            }
        });
        card(ui, "Dot range", |ui| {
            ui.label(RichText::new("Thirty seconds a round. Pop: click each dot. Follow: keep the pointer on the moving dot.").color(soft()));
            ui.add(Slider::new(&mut self.dot_size, 0.01..=0.06).text("dot size").show_value(false));
            ui.horizontal(|ui| {
                for (drill, name) in [(Drill::Pop, "Play Pop"), (Drill::Follow, "Play Follow")] {
                    if ui.add(primary(name)).clicked() {
                        let seed = std::time::UNIX_EPOCH.elapsed().map_or(1, |d| d.subsec_nanos());
                        self.range = Some(Range::new(drill, self.dot_size, seed));
                    }
                }
            });
        });
        card(ui, "Scores", |ui| {
            for (drill, name) in [(Drill::Pop, "Pop"), (Drill::Follow, "Follow")] {
                let mut all = self.set.scores.iter().filter(|s| s.drill == drill);
                match (all.clone().max_by_key(|s| s.points), all.next_back()) {
                    (Some(best), Some(last)) => ui.label(format!(
                        "{name}: best {} points, last {} points at {:.0}% accuracy",
                        best.points,
                        last.points,
                        last.accuracy * 100.0
                    )),
                    _ => ui.label(RichText::new(format!("{name}: not played yet")).color(soft())),
                };
            }
        });
    }

    fn play_reaction(&mut self, ui: &mut Ui) {
        let (area, paint) = ui.allocate_painter(ui.available_size(), Sense::click());
        let (now, pressed, quit) = ui.input(|i| {
            let click = i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| area.rect.contains(p));
            (i.time, click || i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::Escape))
        });
        let Some(test) = &mut self.reaction else { return };
        let finished = test.step(now, pressed);
        let (fill, text, main, sub) = match test.phase {
            Phase::Wait(_) => (card_fill(), ink(), "Wait...".to_owned(), "Click when the colour changes"),
            Phase::Go(_) => (leaf(), on_leaf(), "Click!".to_owned(), ""),
            Phase::Early(_) => (card_fill(), berry(), "Too soon".to_owned(), "That one does not count"),
            Phase::Shown(ms, _) => (card_fill(), leaf(), format!("{ms:.0} ms"), ""),
        };
        let centre = area.rect.center();
        paint.rect_filled(area.rect, 12, fill);
        paint.text(centre, Align2::CENTER_CENTER, main, display(64.0), text);
        paint.text(centre + vec2(0.0, 52.0), Align2::CENTER_CENTER, sub, FontId::proportional(17.0), soft());
        let progress = format!("{} of {}    Esc to stop", test.times.len(), aim::TRIES);
        paint.text(area.rect.center_top() + vec2(0.0, 16.0), Align2::CENTER_TOP, progress, FontId::proportional(16.0), text);
        ui.ctx().request_repaint();

        if let Some(score) = finished {
            self.say(format!("Average {:.0} ms, fastest {:.0} ms", score.average, score.best), false);
            self.set.reactions.push(score);
            let extra = self.set.reactions.len().saturating_sub(200);
            self.set.reactions.drain(..extra);
            self.reaction = None;
        } else if quit {
            self.reaction = None;
        }
    }

    fn play_range(&mut self, ui: &mut Ui) {
        let (area, paint) = ui.allocate_painter(ui.available_size(), Sense::click());
        let rect = area.rect;
        let (dt, pointer, clicked, quit) =
            ui.input(|i| (i.stable_dt.min(0.1), i.pointer.hover_pos(), i.pointer.primary_pressed(), i.key_pressed(egui::Key::Escape)));
        let Some(range) = &mut self.range else { return };
        let place = |d: [f32; 2]| rect.min + vec2(d[0] * rect.width(), d[1] * rect.height());
        let radius = range.radius * rect.height().min(rect.width());
        let on = pointer.is_some_and(|p| p.distance(place(range.dot)) <= radius);
        let clicked = clicked && pointer.is_some_and(|p| rect.contains(p));
        let finished = range.step(dt, on, clicked);

        paint.rect_filled(rect, 10, card_fill());
        let centre = place(range.dot);
        paint.circle_filled(centre, radius, if on && range.drill == Drill::Follow { leaf() } else { berry() });
        paint.circle_filled(centre, radius * 0.35, card_fill());
        let text = format!("{:.0} s left    {} points    Esc to stop", range.left.ceil(), range.score().points);
        paint.text(rect.center_top() + vec2(0.0, 14.0), Align2::CENTER_TOP, text, FontId::proportional(16.0), ink());
        ui.ctx().request_repaint();

        if let Some(score) = finished {
            self.say(format!("{} points at {:.0}% accuracy", score.points, score.accuracy * 100.0), false);
            self.set.scores.push(score);
            let extra = self.set.scores.len().saturating_sub(200);
            self.set.scores.drain(..extra);
            self.range = None;
        } else if quit {
            self.range = None;
        }
    }

    fn games_tab(&mut self, ui: &mut Ui) {
        head(ui, "Games", "Link a Play preset to a game and it switches on when the game starts");
        ui.add_space(6.0);
        card(ui, "Your games", |ui| {
            let label = if self.scanning { "Looking..." } else { "Look for Steam and Epic games" };
            if ui.add_enabled(!self.scanning, primary(label)).clicked() {
                self.scanning = true;
                self.work(|| Done::Games(games::find_all()));
            }
            ui.horizontal(|ui| {
                let hint = "Or paste a game's folder";
                ui.add(egui::TextEdit::singleline(&mut self.game_folder).hint_text(hint).desired_width(320.0));
                let folder = PathBuf::from(self.game_folder.trim().trim_matches('"'));
                // A drive root would match every program on it, so a named folder is needed.
                let name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
                let new = !self.set.games.iter().any(|g| g.folder == folder);
                let ready = name.filter(|_| new && folder.is_absolute() && folder.is_dir());
                if ui.add_enabled(ready.is_some(), Key::new("Add game")).clicked()
                    && let Some(name) = ready
                {
                    self.set.games.push(Game { name, folder, store: "Added".into() });
                    self.game_folder.clear();
                }
            });
            if self.set.games.is_empty() {
                ui.label(RichText::new("No games listed yet.").color(soft()));
            }
            for g in self.set.games.clone() {
                ui.push_id(&g.folder, |ui| {
                    ui.horizontal(|ui| {
                        name_cell(ui, 320.0, &g.name);
                        ui.label(RichText::new(&g.store).color(soft()));
                        let mut linked = self.set.game_profiles.get(&g.name).cloned();
                        let before = linked.clone();
                        ComboBox::from_id_salt("p").selected_text(linked.as_deref().unwrap_or("No preset")).show_ui(ui, |ui| {
                            ui.selectable_value(&mut linked, None, "No preset");
                            let built_in = presets::list(Strip::Play).into_iter().map(|p| p.name.to_owned());
                            for p in self.set.profiles.keys().cloned().chain(built_in) {
                                ui.selectable_value(&mut linked, Some(p.clone()), &p);
                            }
                        });
                        if linked != before {
                            match linked {
                                Some(p) => self.set.game_profiles.insert(g.name.clone(), p),
                                None => self.set.game_profiles.remove(&g.name),
                            };
                        }
                    });
                });
            }
        });
    }

    fn gear_tab(&mut self, ui: &mut Ui) {
        head(ui, "Gear", "What is plugged in. RustleMix only reads this list.");
        ui.add_space(6.0);
        card(ui, "Connected gear", |ui| {
            if ui.key("Refresh").clicked() {
                self.gear = list_gear();
            }
            // One row per device, with everything it can do side by side.
            let mut rows: Vec<(&str, &str, Vec<&str>)> = vec![];
            for (name, kind, id) in &self.gear {
                match rows.iter_mut().find(|r| r.1 == id && r.0 == name) {
                    Some(r) => r.2.push(kind),
                    None => rows.push((name, id, vec![kind])),
                }
            }
            for (name, id, kinds) in rows {
                recess(ui, |ui| {
                    ui.horizontal(|ui| {
                        name_cell(ui, 240.0, name);
                        hint(ui, kinds.join(", "));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(id).font(display(13.0)).color(soft()));
                        });
                    });
                });
            }
        });
    }

    fn settings_tab(&mut self, ui: &mut Ui) {
        head(ui, "Settings", "How RustleMix looks and behaves");
        ui.add_space(6.0);
        self.update_card(ui);
        card(ui, "Look", |ui| {
            if switch(ui, &mut self.set.night, "Night colours").changed() {
                style(ui.ctx(), self.set.night);
            }
            if switch(ui, &mut self.set.motion, "Motion and mouse light").changed() {
                skin::set_motion(ui.ctx(), self.set.motion);
            }
            hint(ui, format!("Motion also stays off when {} animations are switched off.", system::NAME));
        });
        card(ui, "Hotkeys", |ui| {
            let before = self.set.hotkeys.clone();
            let keys = &mut self.set.hotkeys;
            switch(ui, &mut keys.on, &format!("Use hotkeys everywhere in {}", system::NAME));
            egui::Grid::new("keys").num_columns(2).spacing([20.0, 8.0]).show(ui, |ui| {
                for (name, key) in [
                    ("Save clip", &mut keys.save_clip),
                    ("Start or stop the buffer", &mut keys.toggle_recording),
                    ("Mute the microphone", &mut keys.toggle_mic),
                ] {
                    ui.label(name);
                    ComboBox::from_id_salt(name).selected_text(format!("Ctrl + Alt + {key}")).show_ui(ui, |ui| {
                        for c in 'A'..='Z' {
                            ui.selectable_value(key, c, format!("Ctrl + Alt + {c}"));
                        }
                    });
                    ui.end_row();
                }
            });
            if *keys != before {
                self.hotkeys = listen(&self.set, ui.ctx());
            }
            if !self.hotkeys.refused.is_empty() {
                let list: Vec<String> = self.hotkeys.refused.iter().map(char::to_string).collect();
                let text = if cfg!(target_os = "linux") { "Hotkeys need an X11 session, and keys no other program uses: {}" } else { "Already taken by another program or used twice: {}" };
                let text = text.replace("{}", &list.join(", "));
                ui.label(RichText::new(text).color(berry()));
            }
        });
        card(ui, "Clip folder", |ui| {
            ui.add_enabled_ui(self.recorder.is_none() && !self.starting, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.folder_text).desired_width(420.0));
                    let wanted = PathBuf::from(self.folder_text.trim());
                    let usable = wanted.is_absolute() && wanted != self.set.clips.folder;
                    if ui.add_enabled(usable, Key::new("Use this folder")).clicked() {
                        match std::fs::create_dir_all(&wanted) {
                            Ok(()) => {
                                self.gallery = clips::gallery(&wanted);
                                self.set.clips.folder = wanted;
                            }
                            Err(e) => self.say(e.to_string(), true),
                        }
                    }
                });
            });
            if let Some(free) = clips::free_bytes(self.set.clips.folder.ancestors().last().unwrap_or(Path::new(""))) {
                ui.label(RichText::new(format!("{:.1} GB free on this drive", free as f64 / 1e9)).color(soft()));
            }
        });
        card(ui, "Startup", |ui| {
            if switch(ui, &mut self.autorun, &format!("Open RustleMix when {} starts", system::NAME)).changed()
                && let Err(e) = system::set_starts_by_itself(self.autorun)
            {
                self.autorun = !self.autorun;
                self.say(e, true);
            }
        });
    }
}

fn listen(set: &Settings, ctx: &egui::Context) -> HotkeyListener {
    let ctx = ctx.clone();
    HotkeyListener::start(&set.hotkeys, move || ctx.request_repaint())
}

fn game_yaw(ui: &mut Ui, id: &str, pick: &mut usize) {
    ComboBox::from_id_salt(id).width(160.0).selected_text(aim::GAMES[*pick].0).show_ui(ui, |ui| {
        for (i, g) in aim::GAMES.iter().enumerate() {
            ui.selectable_value(pick, i, g.0);
        }
    });
}

fn ago(when: std::time::SystemTime) -> String {
    match when.elapsed().map_or(0, |d| d.as_secs()) {
        s @ 0..=59 => format!("{s} s ago"),
        s @ 60..=3599 => format!("{} min ago", s / 60),
        s @ 3600..=86_399 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86_400),
    }
}

use system::open;

fn list_gear() -> Vec<(String, String, String)> {
    let Ok(api) = hidapi::HidApi::new() else { return vec![] };
    let mut list: Vec<_> = api
        .device_list()
        .map(|d| {
            let kind = match (d.usage_page(), d.usage()) {
                (1, 2) => "Mouse",
                (1, 6) => "Keyboard",
                (1, 4 | 5) => "Game controller",
                (0x0B, _) => "Headset controls",
                (0x0C, _) => "Media controls",
                _ => "Other controls",
            };
            let name = d.product_string().filter(|s| !s.trim().is_empty()).unwrap_or("Unnamed device");
            (name.split_whitespace().collect::<Vec<_>>().join(" "), kind.to_owned(), format!("{:04X}:{:04X}", d.vendor_id(), d.product_id()))
        })
        .collect();
    list.sort();
    list.dedup();
    list
}
