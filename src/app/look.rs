//! Colours and shared widgets.

use super::skin::{display, glide, plate, strong};
use crate::dsp::Tone;
use crate::presets::Strip;
use eframe::egui::{
    self, Align, Align2, Color32, ComboBox, FontId, Layout, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use std::sync::atomic::{AtomicBool, Ordering};

static NIGHT: AtomicBool = AtomicBool::new(true);

fn pick(night: [u8; 3], day: [u8; 3]) -> Color32 {
    let [r, g, b] = if NIGHT.load(Ordering::Relaxed) { night } else { day };
    Color32::from_rgb(r, g, b)
}

pub fn paper() -> Color32 {
    pick([10, 10, 11], [226, 225, 222])
}
pub fn card_fill() -> Color32 {
    pick([21, 21, 22], [244, 243, 240])
}
pub fn well() -> Color32 {
    pick([12, 12, 13], [232, 231, 227])
}
/// Keys and knobs, one step lighter than the plate they sit on.
pub fn key_fill() -> Color32 {
    pick([38, 38, 39], [255, 255, 253])
}
pub fn ink() -> Color32 {
    pick([236, 235, 231], [24, 24, 25])
}
/// The brightest highlight.
pub fn shine() -> Color32 {
    pick([255, 255, 255], [70, 70, 72])
}
pub fn soft() -> Color32 {
    pick([158, 157, 153], [92, 91, 88])
}
pub fn line() -> Color32 {
    pick([48, 48, 49], [200, 198, 193])
}
/// A shadow, much lighter on the light theme.
pub fn shade(alpha: u8) -> Color32 {
    Color32::from_black_alpha(if NIGHT.load(Ordering::Relaxed) { alpha } else { alpha / 4 })
}
/// Something that is on or good.
pub fn leaf() -> Color32 {
    ink()
}
pub fn mint() -> Color32 {
    pick([82, 82, 82], [196, 195, 190])
}
pub fn berry() -> Color32 {
    pick([255, 112, 100], [178, 38, 30])
}
pub fn on_leaf() -> Color32 {
    paper()
}

/// Three quiet tints, just enough to tell the channels apart.
pub fn strip_color(strip: Strip) -> Color32 {
    match strip {
        Strip::Play => pick([226, 231, 236], [44, 52, 60]),
        Strip::Talk => pick([226, 205, 165], [118, 84, 24]),
        Strip::Mic => pick([232, 178, 152], [142, 66, 36]),
    }
}

pub fn style(ctx: &egui::Context, night: bool) {
    NIGHT.store(night, Ordering::Relaxed);
    ctx.set_theme(if night { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(10.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.slider_width = 170.0;
        // As tall as a button, so mixed rows share one centre line.
        s.spacing.interact_size.y = 30.0;
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        let v = &mut s.visuals;
        v.override_text_color = Some(ink());
        v.panel_fill = paper();
        v.window_fill = card_fill();
        v.window_stroke = Stroke::new(1.0, mint());
        v.menu_corner_radius = 9.into();
        v.extreme_bg_color = well();
        v.faint_bg_color = well();
        v.selection.bg_fill = mint();
        v.selection.stroke = Stroke::new(1.0, ink());
        v.hyperlink_color = ink();
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.55 };
        for (w, fill, edge) in [
            (&mut v.widgets.inactive, key_fill(), line()),
            (&mut v.widgets.hovered, line(), soft()),
            (&mut v.widgets.active, mint(), ink()),
            (&mut v.widgets.open, line(), soft()),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, edge);
            w.fg_stroke = Stroke::new(1.5, ink());
            w.corner_radius = 7.into();
            w.expansion = 0.0;
        }
    });
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(strong(16.0)));
}

/// The name of a page, with one line on what it is for.
pub fn head(ui: &mut Ui, name: &str, about: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(name).font(display(28.0)));
        hint(ui, about);
    });
}

pub fn card(ui: &mut Ui, name: &str, body: impl FnOnce(&mut Ui)) {
    let slot = ui.painter().add(egui::Shape::Noop);
    let out = egui::Frame::new().inner_margin(16).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if !name.is_empty() {
            title(ui, name);
            ui.add_space(2.0);
        }
        ui.push_id(name, body);
    });
    ui.painter().set(slot, plate(out.response.rect, 12, card_fill(), false));
    ui.add_space(6.0);
}

pub fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).color(soft()));
}

/// A fixed-width, left-aligned name, so rows line up.
pub fn name_cell(ui: &mut Ui, width: f32, text: &str) {
    ui.allocate_ui_with_layout(vec2(width, 28.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(width);
        ui.add(egui::Label::new(text).truncate());
    });
}

/// Pill switch with a name. Screen readers see it as a checkbox.
pub fn switch(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(14.5), ink());
    let size = vec2(44.0 + galley.size().x, galley.size().y.max(22.0));
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, *on, text));
    let t = glide(ui.ctx(), r.id, if *on { 1.0 } else { 0.0 }, 0.16);
    let hover = glide(ui.ctx(), r.id.with("hover"), if r.hovered() { 1.0 } else { 0.0 }, 0.12);
    let pill = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(34.0, 18.0));
    let p = ui.painter();
    p.rect_filled(pill, 9, well().lerp_to_gamma(ink(), t));
    p.rect_stroke(pill, 9, Stroke::new(1.0, line().lerp_to_gamma(ink(), t.max(hover * 0.6))), StrokeKind::Inside);
    if r.has_focus() {
        p.rect_stroke(pill.expand(2.0), 11, Stroke::new(1.5, ink()), StrokeKind::Outside);
    }
    p.circle_filled(pos2(pill.left() + 9.0 + 16.0 * t, pill.center().y), 5.5 + hover, soft().lerp_to_gamma(paper(), t));
    p.galley(pos2(rect.left() + 44.0, rect.center().y - galley.size().y / 2.0), galley, ink());
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A five-pointed star, drawn because the built-in font has none.
pub fn star(p: &egui::Painter, centre: Pos2, radius: f32, color: Color32, filled: bool) {
    let points: Vec<Pos2> = (0..10)
        .map(|i| centre + egui::Vec2::angled(std::f32::consts::PI * (i as f32 / 5.0 - 0.5)) * if i % 2 == 0 { radius } else { radius * 0.45 })
        .collect();
    if filled {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(centre, color);
        for (i, at) in points.iter().enumerate() {
            mesh.colored_vertex(*at, color);
            mesh.add_triangle(0, i as u32 + 1, (i as u32 + 1) % 10 + 1);
        }
        p.add(mesh);
    }
    p.add(egui::Shape::closed_line(points, Stroke::new(1.2, color)));
}

/// A list where an empty value means the first, "blank" choice.
pub fn combo(ui: &mut Ui, id: &str, width: f32, value: &mut String, blank: &str, options: &[String]) {
    let shown = if value.is_empty() { blank } else { value.as_str() }.to_owned();
    // Truncated text otherwise takes all the room that is left.
    ui.scope(|ui| {
        ui.set_max_width(width);
        ComboBox::from_id_salt(id).width(width).truncate().selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(value, String::new(), blank);
            for o in options {
                ui.selectable_value(value, o.clone(), o);
            }
        });
    });
}

/// Frequencies used for both the curve and the live spectrum.
pub fn curve_points() -> Vec<f32> {
    (0..=180).map(|i| 20.0 * 10f32.powf(i as f32 / 60.0)).collect()
}

/// The EQ picture. Drag a dot to change it, scroll to narrow or widen it,
/// double-click to zero it.
pub fn eq_graph(ui: &mut Ui, tone: &mut Tone, chosen: &mut usize, color: Color32, spectrum: Option<&[Vec<f32>; 2]>) {
    const RANGE: f32 = 16.0;
    let (r, p) = ui.allocate_painter(vec2(ui.available_width(), 300.0), Sense::click_and_drag());
    let rect = r.rect;
    let plot = Rect::from_min_max(rect.min + vec2(44.0, 26.0), rect.max - vec2(10.0, 22.0));
    p.add(plate(rect, 10, well(), true));
    let y = |db: f32| plot.center().y - db.clamp(-RANGE, RANGE) / RANGE * plot.height() / 2.0;
    let x = |hz: f32| plot.left() + (hz / 20.0).log10() / 3.0 * plot.width();
    let small = FontId::proportional(11.0);

    for (i, (low, high, name)) in
        [(20.0, 60.0, "Rumble"), (60.0, 200.0, "Punch"), (200.0, 600.0, "Body"), (600.0, 2000.0, "Speech"), (2000.0, 6000.0, "Detail"), (6000.0, 20_000.0, "Air")]
            .into_iter()
            .enumerate()
    {
        let zone = Rect::from_min_max(pos2(x(low), plot.top()), pos2(x(high), plot.bottom()));
        if i % 2 == 0 {
            p.rect_filled(zone, 0, ink().gamma_multiply(0.022));
        }
        p.text(pos2(zone.center().x, rect.top() + 13.0), Align2::CENTER_CENTER, name, small.clone(), soft());
    }
    for db in [-12.0, -6.0, 0.0, 6.0, 12.0] {
        p.hline(plot.x_range(), y(db), Stroke::new(if db == 0.0 { 1.5 } else { 0.7 }, line()));
        p.text(pos2(plot.left() - 7.0, y(db)), Align2::RIGHT_CENTER, if db == 0.0 { "0".into() } else { format!("{db:+}") }, small.clone(), soft());
    }
    for (hz, name) in [(50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"), (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10_000.0, "10k")] {
        p.text(pos2(x(hz), rect.bottom() - 11.0), Align2::CENTER_CENTER, name, small.clone(), soft());
    }

    let points = curve_points();
    if let Some([before, after]) = spectrum {
        let height = |db: f32| plot.bottom() - ((db + 84.0) / 84.0).clamp(0.0, 1.0) * plot.height();
        let outline = points.iter().zip(before).map(|(hz, db)| pos2(x(*hz), height(*db))).collect();
        p.line(outline, Stroke::new(1.2, soft().gamma_multiply(0.7)));
        let tops: Vec<Pos2> = points.iter().zip(after).map(|(hz, db)| pos2(x(*hz), height(*db))).collect();
        p.add(fade(&tops, plot.bottom(), color.gamma_multiply(0.5), color.gamma_multiply(0.03)));
    }

    // Dots ride on the curve as it is heard, so the strength moves them too.
    let amount = tone.eq_amount;
    let place = |tone: &Tone, i: usize| pos2(x(tone.bands[i].hz), y(if tone.bands[i].shape.has_gain() { tone.bands[i].db * amount } else { 0.0 }));
    if let Some(pointer) = r.interact_pointer_pos() {
        if r.drag_started() || r.clicked() || r.double_clicked() {
            let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(pointer);
            let near = (0..tone.bands.len()).min_by(|a, b| place(tone, *a).distance(start).total_cmp(&place(tone, *b).distance(start)));
            let grabbed = near.filter(|i| place(tone, *i).distance(start) < 24.0);
            ui.data_mut(|d| d.insert_temp(r.id, grabbed));
            if let Some(i) = grabbed {
                *chosen = i;
                r.request_focus();
                if r.double_clicked() {
                    let b = &mut tone.bands[i];
                    // A cut has nothing to zero, so switch it off and on instead.
                    if b.shape.has_gain() { b.db = 0.0 } else { b.on = !b.on }
                }
            }
        }
        let held = ui.data(|d| d.get_temp::<Option<usize>>(r.id)).flatten();
        if let Some(b) = held.filter(|_| r.dragged()).and_then(|i| tone.bands.get_mut(i)) {
            b.on = true;
            b.hz = (20.0 * 10f32.powf((pointer.x - plot.left()) / plot.width() * 3.0)).clamp(20.0, 20_000.0);
            if b.shape.has_gain() {
                b.db = ((plot.center().y - pointer.y) / (plot.height() / 2.0) * RANGE / amount.max(0.1)).clamp(-15.0, 15.0);
            }
        }
    }
    // Arrow keys move the chosen dot in fine steps.
    if r.has_focus() {
        let lock = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(r.id, lock));
        let count = |key| ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, key)) as f32;
        let up = count(egui::Key::ArrowUp) - count(egui::Key::ArrowDown);
        let right = count(egui::Key::ArrowRight) - count(egui::Key::ArrowLeft);
        let b = &mut tone.bands[*chosen];
        if b.shape.has_gain() {
            b.db = (b.db + up * 0.5).clamp(-15.0, 15.0);
        }
        b.hz = (b.hz * 1.03f32.powf(right)).clamp(20.0, 20_000.0);
    }
    if r.hovered() {
        let near = ui.input(|i| i.pointer.hover_pos()).is_some_and(|h| place(tone, *chosen).distance(h) < 24.0);
        if near {
            ui.data_mut(|d| d.insert_temp(super::skin::wheel_id(), true));
            let wheel = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta).y);
            let q = &mut tone.bands[*chosen].q;
            *q = (*q * (wheel * 0.005).exp()).clamp(0.3, 10.0);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
    }

    let active = if tone.eq_on { color } else { soft() };
    let curve: Vec<Pos2> = points.iter().map(|&hz| pos2(x(hz), y(tone.response_db(hz, 48_000.0) - tone.output_db))).collect();
    p.add(fade(&curve, y(0.0), active.gamma_multiply(0.45), active.gamma_multiply(0.04)));
    let mouse = ui.input(|i| i.pointer.hover_pos()).filter(|_| r.hovered());
    p.line(curve, Stroke::new(2.5, active));
    for (i, b) in tone.bands.iter().enumerate() {
        let at = place(tone, i);
        let picked = i == *chosen;
        let near = picked || mouse.is_some_and(|m| m.distance(at) < 24.0);
        let big = glide(ui.ctx(), r.id.with(("dot", i)), if near { 1.0 } else { 0.0 }, 0.12);
        if picked && r.has_focus() {
            p.circle_stroke(at, 14.0, Stroke::new(1.5, ink()));
        }
        p.circle(at, 8.0 + 2.5 * big, if picked { active } else { key_fill() }, Stroke::new(1.5, if b.on { active } else { line() }));
        let text = if picked { on_leaf() } else { ink() };
        p.text(at, Align2::CENTER_CENTER, i + 1, FontId::proportional(10.5), text);
    }
    if let Some(h) = ui.input(|i| i.pointer.hover_pos()).filter(|h| r.hovered() && plot.contains(*h)) {
        let hz = 20.0 * 10f32.powf((h.x - plot.left()) / plot.width() * 3.0);
        let text = if r.dragged() {
            let b = tone.bands[*chosen];
            let height = if b.shape.has_gain() { format!("  {:+.1} dB", b.db) } else { String::new() };
            format!("Band {}:  {:.0} Hz{height}", *chosen + 1, b.hz)
        } else {
            p.vline(h.x, plot.y_range(), Stroke::new(0.7, soft()));
            format!("{hz:.0} Hz  {:+.1} dB", tone.response_db(hz, 48_000.0) - tone.output_db)
        };
        p.text(plot.right_top() + vec2(-8.0, 8.0), Align2::RIGHT_TOP, text, FontId::proportional(13.0), ink());
    }
}

/// Fills between a line and a level, fading towards the level.
fn fade(line: &[Pos2], level: f32, near: Color32, far: Color32) -> egui::Shape {
    let mut mesh = egui::Mesh::default();
    for (i, at) in line.iter().enumerate() {
        // Brightness follows height, so steep peaks leave no streaks.
        mesh.colored_vertex(*at, near.gamma_multiply(((level - at.y).abs() / 110.0).min(1.0)));
        mesh.colored_vertex(pos2(at.x, level), far);
        if i > 0 {
            let n = i as u32 * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    egui::Shape::mesh(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    fn frame(ctx: &egui::Context, tone: &mut Tone, chosen: &mut usize, time: f64, events: Vec<Event>) -> Rect {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut used = Rect::NOTHING;
        let mut output = ctx.run_ui(input, |ui| {
            eq_graph(ui, tone, chosen, leaf(), None);
            used = ui.min_rect();
        });
        output.textures_delta.clear();
        used
    }

    #[test]
    fn dragging_a_dot_moves_only_that_band() {
        let ctx = egui::Context::default();
        let (mut tone, mut chosen) = (Tone::default(), 0);
        let before = tone.clone();
        let rect = frame(&ctx, &mut tone, &mut chosen, 0.0, vec![]);
        // The fourth dot starts at 250 Hz and 0 dB.
        let plot = Rect::from_min_max(rect.min + vec2(44.0, 26.0), rect.max - vec2(10.0, 22.0));
        let start = pos2(plot.left() + (tone.bands[3].hz / 20.0).log10() / 3.0 * plot.width(), plot.center().y);
        let end = start - vec2(0.0, plot.height() / 4.0);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(&ctx, &mut tone, &mut chosen, 0.1, vec![Event::PointerMoved(start)]);
        frame(&ctx, &mut tone, &mut chosen, 0.2, vec![button(start, true)]);
        frame(&ctx, &mut tone, &mut chosen, 0.3, vec![Event::PointerMoved(start - vec2(0.0, 20.0))]);
        frame(&ctx, &mut tone, &mut chosen, 0.4, vec![Event::PointerMoved(end)]);
        frame(&ctx, &mut tone, &mut chosen, 0.5, vec![button(end, false)]);
        assert_eq!(chosen, 3);
        let held = tone.bands[3];
        let key = Event::Key { key: egui::Key::ArrowUp, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        frame(&ctx, &mut tone, &mut chosen, 0.6, vec![key]);
        assert!((tone.bands[3].db - held.db - 0.5).abs() < 0.01, "the arrow key did not move the dot");
        tone.bands[3] = held;
        assert!((tone.bands[3].db - 8.0).abs() < 0.3, "moved to {} dB", tone.bands[3].db);
        assert!((tone.bands[3].hz / before.bands[3].hz - 1.0).abs() < 0.02);
        for i in (0..10).filter(|i| *i != 3) {
            assert_eq!(tone.bands[i], before.bands[i]);
        }
    }
}
