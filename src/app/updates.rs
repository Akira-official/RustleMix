//! The Updates card, and the steps from finding a new version to opening it.

use super::*;
use crate::app::skin::strong;
use crate::update;
use eframe::egui::Rect;

const EVERY: Duration = Duration::from_secs(12 * 3600);

impl App {
    pub(super) fn check_updates(&mut self, asked: bool) {
        self.look_again = Instant::now() + EVERY;
        if matches!(self.update, Update::Checking | Update::Ready(_) | Update::Loading(..)) {
            return;
        }
        self.update = Update::Checking;
        self.work(move || Done::Checked(update::check(), asked));
    }

    fn get_update(&mut self, release: Release) {
        let Ok(exe) = std::env::current_exe() else { return self.say("RustleMix could not find its own file.", true) };
        let done = Arc::new(AtomicU32::new(0));
        self.update = Update::Loading(release.clone(), done.clone());
        self.work(move || Done::Downloaded(update::download(&release, &exe, &done)));
    }

    /// Swap the program and open the new one. Closing this one puts the
    /// devices and volumes back first, exactly as a normal exit does.
    pub(super) fn install(&mut self, fresh: Result<PathBuf, String>) {
        let result = fresh.and_then(|fresh| {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            self.set.save(&self.file).map_err(|e| format!("Not updated, because settings could not be saved: {e}"))?;
            update::swap(&exe, &fresh)?;
            update::reopen(&exe)
        });
        match result {
            Ok(()) => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => {
                self.say(e, true);
                if let Update::Loading(release, _) = std::mem::replace(&mut self.update, Update::Unknown) {
                    self.update = Update::Ready(release);
                }
            }
        }
    }

    pub(super) fn update_card(&mut self, ui: &mut Ui) {
        let (mut check, mut get) = (false, None);
        let busy = self.saving || self.recorder.is_some();
        card(ui, "Updates", |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("RustleMix {}", update::VERSION)).font(strong(14.0)));
                let state = match &self.update {
                    Update::Unknown => String::new(),
                    Update::Checking => "Checking...".into(),
                    Update::Newest => "You have the newest version.".into(),
                    Update::Ready(r) => format!("Version {} is ready, {:.0} MB.", r.version, r.size as f32 / 1e6),
                    Update::Loading(r, _) => format!("Downloading version {}...", r.version),
                };
                ui.label(RichText::new(state).color(soft()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Key::new("GitHub page")).clicked() {
                        open(Path::new(update::HOME));
                    }
                    let free = matches!(self.update, Update::Unknown | Update::Newest);
                    check = ui.add_enabled(free, Key::new("Check now")).clicked();
                });
            });
            match &self.update {
                Update::Ready(r) => {
                    ui.add_space(4.0);
                    if !r.notes.is_empty() {
                        recess(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(&r.notes);
                        });
                        ui.add_space(4.0);
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!busy, primary("Update and restart")).clicked() {
                            get = Some(r.clone());
                        }
                        let text = if busy { "Stop the replay buffer first." } else { "Sound and mic pause for a few seconds while RustleMix reopens." };
                        ui.label(RichText::new(text).color(soft()));
                    });
                }
                Update::Loading(_, done) => {
                    let t = done.load(Ordering::Relaxed) as f32 / 1000.0;
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, format!("{:.0}%", t * 100.0)));
                    ui.painter().rect_filled(rect, 4, well());
                    let full = Rect::from_min_size(rect.min, vec2(rect.width() * t, rect.height()));
                    ui.painter().rect_filled(full, 4, ink());
                    ui.ctx().request_repaint_after(Duration::from_millis(30));
                }
                _ => {}
            }
            switch(ui, &mut self.set.look_for_updates, "Look for updates twice a day");
            hint(ui, "RustleMix only asks GitHub for the newest version and never installs one without your click.");
        });
        if check {
            self.check_updates(true);
        }
        if let Some(release) = get {
            self.get_update(release);
        }
    }
}
