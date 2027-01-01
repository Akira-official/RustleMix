//! Controls drawn for RustleMix: keys, knobs, faders, rack modules and icons.

use super::look::*;
use super::skin::{display, edge, glide, plate, strong};
use crate::mixer::Fader;
use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, DragValue, FontId, Id, Key as Press, Layout, Painter, Pos2, Rect, Response, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, Widget, WidgetInfo, pos2, vec2,
};
use std::ops::RangeInclusive;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Main,
    Danger,
}

/// A push button that lifts under the mouse and sinks when pressed.
pub struct Key {
    text: String,
    kind: Kind,
}

impl Key {
    pub fn new(text: impl Into<String>) -> Self {
        Key { text: text.into(), kind: Kind::Plain }
    }

    pub fn width(&self, ui: &Ui) -> f32 {
        let font = if self.kind == Kind::Main { strong(14.0) } else { FontId::proportional(14.0) };
        ui.painter().layout_no_wrap(self.text.clone(), font, ink()).size().x + 28.0
    }

    pub fn danger(text: impl Into<String>) -> Self {
        Key { text: text.into(), kind: Kind::Danger }
    }
}

/// The one action a group is about.
pub fn primary(text: impl Into<String>) -> Key {
    Key { text: text.into(), kind: Kind::Main }
}

impl Widget for Key {
    fn ui(self, ui: &mut Ui) -> Response {
        let main = self.kind == Kind::Main;
        let color = match self.kind {
            Kind::Plain => ink(),
            Kind::Main => paper(),
            Kind::Danger => berry(),
        };
        let font = if main { strong(14.0) } else { FontId::proportional(14.0) };
        let galley = ui.painter().layout_no_wrap(self.text.clone(), font, color);
        let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 30.0), Sense::click());
        let enabled = ui.is_enabled();
        r.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, &self.text));
        key_face(ui, &r, rect, main, 0.0);
        let sink = glide(ui.ctx(), r.id.with("sink"), if r.is_pointer_button_down_on() { 1.0 } else { 0.0 }, 0.06);
        ui.painter().galley(rect.center() - galley.size() / 2.0 + vec2(0.0, sink), galley, color);
        r.on_hover_cursor(CursorIcon::PointingHand)
    }
}

/// Draws a key's body. `on` blends towards the bright, chosen look.
fn key_face(ui: &Ui, r: &Response, rect: Rect, bright: bool, on: f32) {
    let hover = glide(ui.ctx(), r.id.with("hover"), if r.hovered() { 1.0 } else { 0.0 }, 0.12);
    let down = r.is_pointer_button_down_on();
    let base = key_fill().lerp_to_gamma(ink(), if bright { 1.0 } else { on });
    let fill = if bright { base.lerp_to_gamma(shine(), hover) } else { base.lerp_to_gamma(ink(), hover * 0.09 * (1.0 - on)) };
    let rect = if down { rect.translate(vec2(0.0, 1.0)) } else { rect };
    let p = ui.painter();
    p.rect_filled(rect.translate(vec2(0.0, 1.5)), 7, shade(if down { 0 } else { 110 }));
    p.rect_filled(rect, 7, fill);
    let top = [pos2(rect.left() + 7.0, rect.top() + 0.5), pos2(rect.right() - 7.0, rect.top() + 0.5)];
    p.line_segment(top, Stroke::new(1.0, shine().gamma_multiply(if down { 0.0 } else { 0.16 })));
    p.add(edge(rect.shrink(0.5), 7.0, 0.5));
    if r.has_focus() {
        p.rect_stroke(rect.expand(2.0), 9, Stroke::new(1.5, ink()), StrokeKind::Outside);
    }
}

pub trait Keys {
    fn key(&mut self, text: impl Into<String>) -> Response;
}

impl Keys for Ui {
    fn key(&mut self, text: impl Into<String>) -> Response {
        self.add(Key::new(text))
    }
}

/// A small key that stays down.
pub fn latch(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let t_font = FontId::proportional(13.0);
    let width = ui.painter().layout_no_wrap(text.to_owned(), t_font.clone(), ink()).size().x;
    let (rect, mut r) = ui.allocate_exact_size(vec2(width + 22.0, 26.0), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let enabled = ui.is_enabled();
    r.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, enabled, *on, text));
    let t = glide(ui.ctx(), r.id, if *on { 1.0 } else { 0.0 }, 0.12);
    key_face(ui, &r, rect, false, t);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, t_font, ink().lerp_to_gamma(paper(), t));
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// A row of choices with a marker that slides to the chosen one.
pub fn choose<T: PartialEq + Clone>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, String)], width: f32, height: f32) -> Response {
    let (rect, mut whole) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let each = (width - 6.0) / options.len() as f32;
    let cell = |i: f32| Rect::from_min_size(rect.min + vec2(3.0 + each * i, 3.0), vec2(each, height - 6.0));
    ui.painter().add(plate(rect, 9, well(), true));
    let at = options.iter().position(|(v, _)| v == value);
    if let Some(at) = at {
        let at = glide(ui.ctx(), ui.scope_id().with((id, "slide")), at as f32, 0.16);
        let mark = cell(at);
        ui.painter().rect_filled(mark, 7, ink());
        ui.painter().add(edge(mark, 7.0, 0.5));
    }
    for (i, (v, text)) in options.iter().enumerate() {
        let spot = cell(i as f32);
        let r = ui.interact(spot, ui.scope_id().with((id, i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let on = at == Some(i);
        r.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, on, text));
        if r.clicked() && !on {
            *value = v.clone();
            whole.mark_changed();
        }
        let t = glide(ui.ctx(), r.id.with("t"), if on { 1.0 } else { 0.0 }, 0.16);
        let hover = glide(ui.ctx(), r.id.with("h"), if r.hovered() { 1.0 } else { 0.0 }, 0.12);
        let color = soft().lerp_to_gamma(ink(), hover).lerp_to_gamma(paper(), t);
        let font = if height > 32.0 { strong(15.0) } else { FontId::proportional(13.0) };
        ui.painter().text(spot.center(), Align2::CENTER_CENTER, text, font, color);
        if r.has_focus() {
            ui.painter().rect_stroke(spot, 7, Stroke::new(1.5, if on { soft() } else { ink() }), StrokeKind::Inside);
        }
    }
    whole
}

/// How a knob moves and shows its value.
pub struct Dial {
    pub range: RangeInclusive<f32>,
    pub unit: &'static str,
    pub digits: usize,
    /// Equal turns multiply instead of add, for frequencies and times.
    pub log: bool,
    /// Where a double-click goes back to.
    pub home: f32,
}

pub fn dial(range: RangeInclusive<f32>, unit: &'static str, digits: usize, home: f32) -> Dial {
    Dial { range, unit, digits, log: false, home }
}

impl Dial {
    pub fn log(self) -> Self {
        Dial { log: true, ..self }
    }

    fn turn(&self, v: f32) -> f32 {
        let (a, b) = (*self.range.start(), *self.range.end());
        let t = if self.log { (v / a).ln() / (b / a).ln() } else { (v - a) / (b - a) };
        t.clamp(0.0, 1.0)
    }

    fn value(&self, t: f32) -> f32 {
        let (a, b) = (*self.range.start(), *self.range.end());
        let t = t.clamp(0.0, 1.0);
        if self.log { a * (b / a).powf(t) } else { a + (b - a) * t }
    }
}

pub const KNOB: f32 = 74.0;

/// A rotary knob. Drag up or down, use the arrow keys, double-click for the
/// usual value, or click the number to type one.
pub fn knob(ui: &mut Ui, name: &str, value: &mut f32, d: Dial, color: Color32) -> Response {
    ui.push_id(name, |ui| {
        ui.allocate_ui_with_layout(vec2(KNOB, 100.0), Layout::top_down(Align::Center), |ui| {
            ui.set_width(KNOB);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(name).size(12.5).color(soft()));
            let (rect, mut r) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::click_and_drag());
            let old = *value;
            if r.dragged() {
                let fine = if ui.input(|i| i.modifiers.shift) { 0.2 } else { 1.0 };
                // Kept apart from the value, which may be rounded.
                let t = ui.data(|m| m.get_temp(r.id)).filter(|_| !r.drag_started()).unwrap_or(d.turn(*value));
                let t: f32 = (t - r.drag_delta().y / 170.0 * fine).clamp(0.0, 1.0);
                ui.data_mut(|m| m.insert_temp(r.id, t));
                *value = d.value(t);
            }
            if r.drag_started() || r.clicked() {
                r.request_focus();
            }
            if r.double_clicked() {
                *value = d.home;
            }
            if r.has_focus() {
                let lock = egui::EventFilter { vertical_arrows: true, horizontal_arrows: true, ..Default::default() };
                ui.memory_mut(|m| m.set_focus_lock_filter(r.id, lock));
                let count = |key| ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, key)) as f32;
                let steps = count(Press::ArrowUp) + count(Press::ArrowRight) - count(Press::ArrowDown) - count(Press::ArrowLeft);
                if steps != 0.0 {
                    *value = d.value(d.turn(*value) + steps * 0.02);
                }
            }
            let (enabled, shown) = (ui.is_enabled(), *value);
            r.widget_info(|| WidgetInfo::slider(enabled, f64::from(shown), name));
            draw_knob(ui, &r, rect, &d, *value, color);
            ui.scope(|ui| {
                let v = ui.visuals_mut();
                for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
                    w.weak_bg_fill = Color32::TRANSPARENT;
                    w.bg_stroke = Stroke::NONE;
                }
                v.widgets.hovered.weak_bg_fill = key_fill();
                ui.spacing_mut().button_padding = vec2(4.0, 1.0);
                ui.spacing_mut().interact_size = vec2(KNOB - 8.0, 20.0);
                ui.style_mut().override_font_id = Some(display(14.0));
                let speed = f64::from((d.range.end() - d.range.start()) / 300.0);
                ui.add(DragValue::new(value).range(d.range.clone()).speed(speed).fixed_decimals(d.digits).suffix(d.unit)).on_hover_text("Click to type a value");
            });
            if *value != old {
                r.mark_changed();
            }
            r.on_hover_cursor(CursorIcon::ResizeVertical)
        })
        .inner
    })
    .inner
}

fn draw_knob(ui: &Ui, r: &Response, rect: Rect, d: &Dial, value: f32, color: Color32) {
    const START: f32 = 0.75 * std::f32::consts::PI;
    const SWEEP: f32 = 1.5 * std::f32::consts::PI;
    let target = d.turn(value);
    let t = if r.dragged() { target } else { glide(ui.ctx(), r.id.with("turn"), target, 0.16) };
    let hover = glide(ui.ctx(), r.id.with("hover"), if r.hovered() || r.dragged() { 1.0 } else { 0.0 }, 0.12);
    let (p, c) = (ui.painter(), rect.center());
    let arc = |from: f32, to: f32, radius: f32| -> Vec<Pos2> {
        let n = ((to - from).abs() * 40.0).ceil().max(2.0) as usize;
        (0..=n).map(|i| c + Vec2::angled(START + SWEEP * (from + (to - from) * i as f32 / n as f32)) * radius).collect()
    };
    p.line(arc(0.0, 1.0, 21.0), Stroke::new(2.5, line()));
    // Ranges through zero light up from the middle.
    let zero = if *d.range.start() < 0.0 && *d.range.end() > 0.0 { d.turn(0.0) } else { 0.0 };
    if (t - zero).abs() > 0.004 {
        p.line(arc(zero, t, 21.0), Stroke::new(2.5, color));
    }
    p.circle_filled(c + vec2(0.0, 2.5), 15.5, shade(120));
    p.circle_filled(c, 15.5, key_fill().lerp_to_gamma(ink(), 0.06 + hover * 0.08));
    p.circle_filled(c + vec2(0.0, 0.8), 14.3, key_fill().lerp_to_gamma(ink(), hover * 0.05));
    let way = Vec2::angled(START + SWEEP * t);
    p.line_segment([c + way * 6.0, c + way * 13.0], Stroke::new(2.5, ink()));
    if r.has_focus() {
        p.circle_stroke(c, 18.0, Stroke::new(1.0, ink()));
    }
}

/// One upright mixer channel. Returns true when the user moved something.
pub fn channel(ui: &mut Ui, name: &str, color: Color32, f: &mut Fader, peak: Option<f32>) -> bool {
    const HIGH: f32 = 190.0;
    let mut changed = false;
    ui.push_id(name, |ui| {
        recess(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(84.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(name).font(strong(14.0)).color(color));
                    let text = if f.muted { "Muted".to_owned() } else { format!("{:.0}", f.volume * 100.0) };
                    ui.label(RichText::new(text).font(display(24.0)).color(if f.muted { soft() } else { ink() }));
                });
                let (rect, mut r) = ui.allocate_exact_size(vec2(84.0, HIGH), Sense::click_and_drag());
                let track = Rect::from_center_size(rect.center() - vec2(6.0, 0.0), vec2(5.0, HIGH - 30.0));
                if let Some(at) = r.interact_pointer_pos().filter(|_| r.dragged() || r.clicked()) {
                    f.volume = ((track.bottom() - at.y) / track.height()).clamp(0.0, 1.0);
                    changed = true;
                    r.request_focus();
                }
                if r.has_focus() {
                    let lock = egui::EventFilter { vertical_arrows: true, ..Default::default() };
                    ui.memory_mut(|m| m.set_focus_lock_filter(r.id, lock));
                    let count = |key| ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, key)) as f32;
                    let steps = count(Press::ArrowUp) - count(Press::ArrowDown);
                    if steps != 0.0 {
                        f.volume = (f.volume + steps * 0.02).clamp(0.0, 1.0);
                        changed = true;
                    }
                }
                let (enabled, level) = (ui.is_enabled(), f.volume);
                r.widget_info(|| WidgetInfo::slider(enabled, f64::from(level * 100.0), format!("{name} volume")));
                draw_fader(ui, &r, track, color, f);
                if let Some(peak) = peak {
                    let bar = Rect::from_min_max(pos2(track.right() + 24.0, track.top()), pos2(track.right() + 29.0, track.bottom()));
                    meter(ui.painter(), bar, loud(peak), if f.muted { soft() } else { color });
                }
                if changed {
                    r.mark_changed();
                }
                r.on_hover_cursor(CursorIcon::ResizeVertical);
                ui.vertical_centered(|ui| {
                    if latch(ui, &mut f.muted, "Mute").clicked() {
                        changed = true;
                    }
                });
            });
        });
    });
    changed
}

fn draw_fader(ui: &Ui, r: &Response, track: Rect, color: Color32, f: &Fader) {
    let p = ui.painter();
    for i in 0..=10 {
        let y = track.bottom() - track.height() * i as f32 / 10.0;
        let long = if i % 5 == 0 { 9.0 } else { 5.0 };
        p.line_segment([pos2(track.left() - 13.0 - long, y), pos2(track.left() - 13.0, y)], Stroke::new(1.0, line()));
    }
    p.rect_filled(track, 3, line());
    let t = if r.dragged() { f.volume } else { glide(ui.ctx(), r.id.with("t"), f.volume, 0.12) };
    let y = track.bottom() - track.height() * t;
    p.rect_filled(Rect::from_min_max(pos2(track.left(), y), track.max), 3, if f.muted { soft() } else { color });
    let hover = glide(ui.ctx(), r.id.with("h"), if r.hovered() || r.dragged() { 1.0 } else { 0.0 }, 0.12);
    let cap = Rect::from_center_size(pos2(track.center().x, y), vec2(32.0, 18.0));
    p.rect_filled(cap.translate(vec2(0.0, 3.0)), 4, shade(130));
    p.rect_filled(cap, 4, ink().lerp_to_gamma(shine(), hover));
    for dy in [-3.0, 0.0, 3.0] {
        p.line_segment([pos2(cap.left() + 8.0, y + dy), pos2(cap.right() - 8.0, y + dy)], Stroke::new(1.0, paper().gamma_multiply(0.55)));
    }
    if r.has_focus() {
        p.rect_stroke(cap.expand(3.0), 6, Stroke::new(1.5, ink()), StrokeKind::Outside);
    }
}

/// From a raw peak to how full a meter is. In dB, so quiet sound still shows.
pub fn loud(peak: f32) -> f32 {
    ((crate::dsp::gain_to_db(peak) + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// A level meter that fills along its longer side.
pub fn meter(p: &Painter, rect: Rect, t: f32, color: Color32) {
    p.rect_filled(rect, 3, line());
    let mut full = rect;
    if rect.height() > rect.width() { full.min.y = rect.bottom() - rect.height() * t } else { full.max.x = rect.left() + rect.width() * t }
    if t > 0.01 {
        p.rect_filled(full, 3, color);
    }
}

pub fn led(p: &Painter, at: Pos2, color: Option<Color32>) {
    if let Some(c) = color {
        p.circle_filled(at, 6.0, c.gamma_multiply(0.18));
    }
    p.circle_filled(at, 3.2, color.unwrap_or(line()));
}

/// An area milled into a card, for a group of controls.
pub fn recess<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let slot = ui.painter().add(Shape::Noop);
    let out = egui::Frame::new().inner_margin(12).show(ui, body);
    ui.painter().set(slot, plate(out.response.rect, 10, well(), true));
    out.inner
}

/// Side-by-side cells that share one height, sized by weight.
pub fn cells(ui: &mut Ui, weights: &[f32], height: f32, mut body: impl FnMut(&mut Ui, usize)) {
    let gap = 12.0;
    let room = ui.available_width() - gap * (weights.len() as f32 - 1.0);
    let sum: f32 = weights.iter().sum();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (i, w) in weights.iter().enumerate() {
            let size = vec2((room * w / sum).floor(), height);
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.set_width(size.x);
                ui.push_id(i, |ui| body(ui, i));
            });
        }
    });
}

/// One effect of the rack: a switch for a title, a few knobs, a line of help.
pub fn module(ui: &mut Ui, height: f32, on: &mut bool, title: &str, help: &str, body: impl FnOnce(&mut Ui)) {
    let slot = ui.painter().add(Shape::Noop);
    let out = egui::Frame::new().inner_margin(14).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(height - 28.0);
        switch(ui, on, title);
        ui.add_space(4.0);
        ui.add_enabled_ui(*on, |ui| ui.horizontal_top(body));
        ui.label(RichText::new(help).size(12.5).color(soft()));
    });
    ui.painter().set(slot, plate(out.response.rect, 12, card_fill(), false));
}

/// The app's mark: three faders.
pub fn mark(p: &Painter, rect: Rect) {
    for (x, y) in [(0.2, 0.68), (0.5, 0.3), (0.8, 0.5)] {
        let at = rect.lerp_inside(vec2(x, y));
        p.line_segment([pos2(at.x, rect.top() + 2.0), pos2(at.x, rect.bottom() - 2.0)], Stroke::new(1.5, soft()));
        p.circle_filled(at, rect.width() * 0.13, ink());
    }
}

/// Page icons, drawn on a 20 by 20 grid.
pub fn icon(p: &Painter, c: Pos2, which: usize, color: Color32) {
    let s = Stroke::new(1.6, color);
    let at = |x: f32, y: f32| c + vec2(x - 10.0, y - 10.0);
    let bar = |a: Pos2, b: Pos2| {
        p.line_segment([a, b], s);
    };
    match which {
        0 => {
            for (x, y) in [(4.0, 13.0), (10.0, 6.0), (16.0, 10.0)] {
                bar(at(x, 2.0), at(x, 18.0));
                bar(at(x - 2.5, y), at(x + 2.5, y));
            }
        }
        1 => {
            for (x, h) in [(2.0, 2.0), (6.0, 6.0), (10.0, 8.0), (14.0, 4.0), (18.0, 2.0)] {
                bar(at(x, 10.0 - h), at(x, 10.0 + h));
            }
        }
        2 => {
            p.rect_stroke(Rect::from_min_max(at(2.0, 4.0), at(18.0, 16.0)), 3, s, StrokeKind::Middle);
            p.add(Shape::convex_polygon(vec![at(8.0, 7.2), at(13.0, 10.0), at(8.0, 12.8)], color, Stroke::NONE));
        }
        3 => {
            p.circle_stroke(c, 6.5, s);
            for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                bar(c + vec2(dx, dy) * 4.0, c + vec2(dx, dy) * 9.0);
            }
        }
        4 => {
            p.rect_stroke(Rect::from_min_max(at(1.5, 5.0), at(18.5, 15.5)), 5, s, StrokeKind::Middle);
            bar(at(4.5, 10.2), at(8.5, 10.2));
            bar(at(6.5, 8.2), at(6.5, 12.2));
            p.circle_filled(at(12.5, 11.5), 1.2, color);
            p.circle_filled(at(15.0, 9.0), 1.2, color);
        }
        5 => {
            p.rect_stroke(Rect::from_min_max(at(5.0, 2.0), at(15.0, 18.0)), 5, s, StrokeKind::Middle);
            bar(at(10.0, 5.0), at(10.0, 8.5));
        }
        _ => {
            for (y, x) in [(5.0, 13.0), (10.0, 6.5), (15.0, 11.0)] {
                bar(at(2.0, y), at(18.0, y));
                p.circle_filled(at(x, y), 2.6, color);
            }
        }
    }
}

/// A page name in the side rail.
pub fn rail_item(ui: &mut Ui, which: usize, name: &str, on: bool) -> (Response, Rect) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, name));
    let t = glide(ui.ctx(), r.id.with("on"), if on { 1.0 } else { 0.0 }, 0.16);
    let hover = glide(ui.ctx(), r.id.with("hover"), if r.hovered() { 1.0 } else { 0.0 }, 0.12);
    let p = ui.painter();
    p.rect_filled(rect, 8, ink().gamma_multiply(hover * 0.05 * (1.0 - t)));
    let color = soft().lerp_to_gamma(ink(), hover).lerp_to_gamma(paper(), t);
    let push = hover * 2.0 * (1.0 - t);
    icon(p, rect.left_center() + vec2(22.0 + push, 0.0), which, color);
    p.text(rect.left_center() + vec2(44.0 + push, 0.0), Align2::LEFT_CENTER, name, if on { strong(14.5) } else { FontId::proportional(14.5) }, color);
    if r.has_focus() {
        p.rect_stroke(rect, 8, Stroke::new(1.5, if on { soft() } else { ink() }), StrokeKind::Inside);
    }
    (r.on_hover_cursor(CursorIcon::PointingHand), rect)
}

pub fn rail_id() -> Id {
    Id::unique("rail marker")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dials_turn_both_ways_without_drift() {
        for d in [dial(-12.0..=12.0, " dB", 1, 0.0), dial(20.0..=20_000.0, " Hz", 0, 1000.0).log(), dial(0.3..=10.0, "", 2, 1.4).log()] {
            for i in 0..=20 {
                let t = i as f32 / 20.0;
                assert!((d.turn(d.value(t)) - t).abs() < 1e-3);
            }
            assert!(d.value(-1.0) >= *d.range.start() - 1e-3 && d.value(2.0) <= *d.range.end() * 1.0001);
        }
    }

    /// Press at `from`, pull to `to` and let go, drawing `body` on every frame.
    fn drag(ctx: &egui::Context, from: Pos2, to: Pos2, mut body: impl FnMut(&mut Ui)) {
        use egui::{Event, Modifiers, PointerButton::Primary, RawInput};
        let button = |pos, pressed| Event::PointerButton { pos, button: Primary, pressed, modifiers: Modifiers::NONE };
        let steps = [vec![], vec![Event::PointerMoved(from)], vec![button(from, true)], vec![Event::PointerMoved(from.lerp(to, 0.5))], vec![Event::PointerMoved(to)], vec![button(to, false)]];
        for (i, events) in steps.into_iter().enumerate() {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 500.0)));
            let mut out = ctx.run_ui(RawInput { screen_rect, time: Some(i as f64 * 0.1), events, ..Default::default() }, &mut body);
            out.textures_delta.clear();
        }
    }

    #[test]
    fn a_knob_nobody_touches_keeps_its_exact_value() {
        let (mut hz, away) = (1234.567, pos2(590.0, 490.0));
        drag(&egui::Context::default(), away, away, |ui| {
            knob(ui, "Pitch", &mut hz, dial(20.0..=20_000.0, " Hz", 0, 1000.0).log(), ink());
        });
        assert_eq!(hz, 1234.567);
    }

    #[test]
    fn dragging_moves_knobs_and_faders_the_right_way() {
        let (mut turned, mut spot) = (0.0, Pos2::ZERO);
        let ctx = egui::Context::default();
        drag(&ctx, pos2(37.0, 50.0), pos2(37.0, 20.0), |ui| {
            spot = knob(ui, "Bass", &mut turned, dial(-12.0..=12.0, " dB", 1, 0.0), ink()).rect.center();
        });
        assert!(turned > 2.0 && turned < 8.0, "knob at {spot:?} went to {turned}");

        let (mut fader, mut track) = (Fader { volume: 1.0, muted: false }, Rect::NOTHING);
        let ctx = egui::Context::default();
        drag(&ctx, pos2(48.0, 100.0), pos2(48.0, 170.0), |ui| {
            channel(ui, "Main", ink(), &mut fader, None);
            track = ui.min_rect();
        });
        assert!((0.1..0.9).contains(&fader.volume), "fader went to {} in {track:?}", fader.volume);
    }
}
