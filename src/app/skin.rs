//! The material everything is made of: black woven cloth, and a soft light that
//! follows the mouse and brings the threads and edges out.

use super::look::{ink, line, paper, shade};
use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Id, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, TextureOptions, Ui,
    epaint::{RectShape, Shadow, Vertex},
    pos2, vec2,
};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A whole, even number of threads, so the tile repeats.
const TILE: usize = 240;
/// Thread width in pixels.
const THREAD: usize = 3;
const REACH: f32 = 300.0;

struct Skin {
    grain: TextureHandle,
    light: Pos2,
    power: f32,
    scale: f32,
}

thread_local!(static SKIN: RefCell<Option<Skin>> = const { RefCell::new(None) });
static MOTION: AtomicBool = AtomicBool::new(true);
static FONTS: AtomicBool = AtomicBool::new(false);

/// Windows has its own switch for animations, and it always wins.
fn windows_allows_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut on = windows::core::BOOL(1);
    let read = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    };
    read.is_err() || on.as_bool()
}

pub fn set_motion(ctx: &egui::Context, wanted: bool) {
    let on = wanted && windows_allows_motion();
    MOTION.store(on, Ordering::Relaxed);
    ctx.all_styles_mut(|s| s.animation_time = if on { 0.14 } else { 0.0 });
}

pub fn motion() -> bool {
    MOTION.load(Ordering::Relaxed)
}

/// Moves towards `to` and keeps the window drawing until it gets there.
pub fn glide(ctx: &egui::Context, id: Id, to: f32, seconds: f32) -> f32 {
    ctx.animate_value_with_time(id, to, if motion() { seconds } else { 0.0 })
}

/// Fonts that come with Windows, so none are shipped.
pub fn fonts(ctx: &egui::Context) {
    let folder = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut all = FontDefinitions::default();
    let spare = all.families[&FontFamily::Proportional].clone();
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (FontFamily::Name("strong".into()), "seguisb.ttf"),
        (FontFamily::Name("display".into()), "bahnschrift.ttf"),
    ] {
        let mut list = spare.clone();
        if let Ok(bytes) = std::fs::read(folder.join(file)) {
            let mut font = FontData::from_owned(bytes);
            if file == "bahnschrift.ttf" {
                // Its digits sit high next to the other fonts.
                font.tweak.y_offset_factor = 0.09;
            }
            all.font_data.insert(file.to_owned(), Arc::new(font));
            list.insert(0, file.to_owned());
        }
        all.families.insert(family, list);
    }
    ctx.set_fonts(all);
    FONTS.store(true, Ordering::Relaxed);
}

fn named(size: f32, name: &str) -> FontId {
    if FONTS.load(Ordering::Relaxed) { FontId::new(size, FontFamily::Name(name.into())) } else { FontId::proportional(size) }
}

/// For titles and numbers.
pub fn display(size: f32) -> FontId {
    named(size, "display")
}

pub fn strong(size: f32) -> FontId {
    named(size, "strong")
}

/// A tile of plain-woven cloth. Each thread has its own shade and thickens and
/// thins along its length, as linen does. Light parts are see-through white and
/// dark parts see-through black, so it works on any colour.
fn weave() -> egui::ColorImage {
    let mut seed = 0x51F1_5EEDu32;
    let mut dice = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 - 0.5
    };
    const KNOTS: usize = 8;
    let threads = TILE / THREAD;
    // For both directions: a shade per thread, then slow changes along it.
    let shades: Vec<f32> = (0..threads * 2).map(|_| dice()).collect();
    let slubs: Vec<f32> = (0..threads * 2 * KNOTS).map(|_| dice()).collect();
    let pixels = (0..TILE * TILE)
        .map(|i| {
            let (x, y) = (i % TILE, i / TILE);
            let (tx, ty) = (x / THREAD, y / THREAD);
            let upright = (tx + ty) % 2 == 0;
            let (thread, across, along) = if upright { (tx, x, y) } else { (threads + ty, y, x) };
            let at = along as f32 * KNOTS as f32 / TILE as f32;
            let (a, t) = (at as usize, at.fract());
            let knot = |k: usize| slubs[thread * KNOTS + k % KNOTS];
            let slub = knot(a) + (knot(a + 1) - knot(a)) * t * t * (3.0 - 2.0 * t);
            // Round across the thread, lit from the top left, and dipping where it goes under.
            let round = [0.25, 0.5, -0.55][across % THREAD];
            let dip = if along % THREAD == 1 { 0.12 } else { -0.12 };
            let side = if upright { 0.1 } else { -0.1 };
            let v = round + dip + side + shades[thread] * 0.55 + slub * 0.8 + dice() * 0.25;
            let shade = (v.abs() * 62.0).min(90.0) as u8;
            if v > 0.0 { Color32::from_white_alpha(shade) } else { Color32::from_black_alpha(shade) }
        })
        .collect();
    egui::ColorImage::new([TILE, TILE], pixels)
}

/// Follow the mouse, and paint the back of the window.
pub fn backdrop(ui: &Ui, rect: Rect) {
    let ctx = ui.ctx();
    let (mouse, dt) = ctx.input(|i| (i.pointer.hover_pos(), i.stable_dt.min(0.05)));
    SKIN.with_borrow_mut(|skin| {
        let skin = skin.get_or_insert_with(|| Skin {
            grain: ctx.load_texture("weave", weave(), TextureOptions::LINEAR_REPEAT),
            light: rect.center(),
            power: 0.0,
            scale: 1.0,
        });
        skin.scale = ctx.pixels_per_point();
        let wanted = if mouse.is_some() && motion() { 1.0 } else { 0.0 };
        if skin.power < 0.02 {
            skin.light = mouse.unwrap_or(skin.light);
        }
        let to = mouse.unwrap_or(skin.light);
        skin.light += (to - skin.light) * (1.0 - (-dt * 16.0).exp());
        skin.power += (wanted - skin.power) * (1.0 - (-dt * 9.0).exp());
        if (skin.power - wanted).abs() < 0.01 {
            skin.power = wanted;
        }
        if skin.light.distance(to) > 0.5 || skin.power != wanted {
            ctx.request_repaint();
        }
    });
    let p = ui.painter();
    p.rect_filled(rect, 0, paper());
    p.add(grain(rect, 0, 0.26));
    p.add(lit(rect, 0.8, Pos2::ZERO));
}

/// Where a texture starts, in whole pixels, so threads stay crisp while the
/// shape they belong to moves.
fn start(at: Pos2, scale: f32) -> egui::Vec2 {
    (at.to_vec2() * scale).round()
}

/// The cloth over a shape. It belongs to the shape and moves with it.
fn grain(rect: Rect, radius: u8, strength: f32) -> Shape {
    SKIN.with_borrow(|skin| {
        let Some(s) = skin else { return Shape::Noop };
        let from = start(rect.min, s.scale);
        let uv = |at: Pos2| (((at.to_vec2() * s.scale).round() - from) / TILE as f32).to_pos2();
        let uv = Rect::from_min_max(uv(rect.min), uv(rect.max));
        RectShape::filled(rect, radius, Color32::WHITE.gamma_multiply(strength)).with_texture(s.grain.id(), uv).into()
    })
}

/// The pool of light around the mouse, inside `rect`, on cloth that starts at `from`.
fn lit(rect: Rect, strength: f32, from: Pos2) -> Shape {
    SKIN.with_borrow(|skin| {
        let Some(s) = skin.as_ref().filter(|s| s.power > 0.0) else { return Shape::Noop };
        let area = rect.intersect(Rect::from_center_size(s.light, vec2(REACH, REACH) * 2.0));
        if !area.is_positive() {
            return Shape::Noop;
        }
        let from = start(from, s.scale);
        const N: u32 = 14;
        let (mut rough, mut flat) = (Mesh::with_texture(s.grain.id()), Mesh::default());
        for y in 0..=N {
            for x in 0..=N {
                let pos = area.lerp_inside(vec2(x as f32, y as f32) / N as f32);
                let near = (1.0 - pos.distance(s.light) / REACH).max(0.0).powi(2) * s.power * strength;
                let uv = ((pos.to_vec2() * s.scale - from) / TILE as f32).to_pos2();
                rough.vertices.push(Vertex { pos, uv, color: Color32::WHITE.gamma_multiply(near) });
                flat.colored_vertex(pos, ink().gamma_multiply(near * 0.10));
                if x < N && y < N {
                    let i = y * (N + 1) + x;
                    for mesh in [&mut rough, &mut flat] {
                        mesh.add_triangle(i, i + 1, i + N + 1);
                        mesh.add_triangle(i + 1, i + N + 1, i + N + 2);
                    }
                }
            }
        }
        Shape::Vec(vec![Shape::mesh(flat), Shape::mesh(rough)])
    })
}

/// An edge that catches the light where the mouse is near.
pub fn edge(rect: Rect, radius: f32, strength: f32) -> Shape {
    SKIN.with_borrow(|skin| {
        let Some(s) = skin.as_ref().filter(|s| s.power > 0.0) else { return Shape::Noop };
        let reach = REACH * 0.75;
        if rect.expand(reach).contains(s.light) {
            let mut points = vec![];
            let side = |points: &mut Vec<Pos2>, from: Pos2, to: Pos2| {
                let n = (from.distance(to) / 14.0).ceil().max(1.0) as usize;
                points.extend((0..n).map(|i| from.lerp(to, i as f32 / n as f32)));
            };
            let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
            let (a, b) = (rect.min, rect.max);
            let bend = r * 0.3;
            for (from, to) in [
                (pos2(a.x + r, a.y), pos2(b.x - r, a.y)),
                (pos2(b.x - bend, a.y + bend), pos2(b.x - bend, a.y + bend)),
                (pos2(b.x, a.y + r), pos2(b.x, b.y - r)),
                (pos2(b.x - bend, b.y - bend), pos2(b.x - bend, b.y - bend)),
                (pos2(b.x - r, b.y), pos2(a.x + r, b.y)),
                (pos2(a.x + bend, b.y - bend), pos2(a.x + bend, b.y - bend)),
                (pos2(a.x, b.y - r), pos2(a.x, a.y + r)),
                (pos2(a.x + bend, a.y + bend), pos2(a.x + bend, a.y + bend)),
            ] {
                side(&mut points, from, to);
                points.push(to);
            }
            let first = points[0];
            points.push(first);
            let parts = points.windows(2).filter_map(|w| {
                let near = 1.0 - w[0].lerp(w[1], 0.5).distance(s.light) / reach;
                (near > 0.02).then(|| Shape::line_segment([w[0], w[1]], Stroke::new(1.0, ink().gamma_multiply(near * near * s.power * strength))))
            });
            Shape::Vec(parts.collect())
        } else {
            Shape::Noop
        }
    })
}

/// A raised plate, or with `deep` a recess milled into one.
pub fn plate(rect: Rect, radius: u8, fill: Color32, deep: bool) -> Shape {
    let inner = rect.shrink(0.5);
    let r = f32::from(radius);
    let across = |y: f32, color: Color32| Shape::line_segment([pos2(rect.left() + r, y), pos2(rect.right() - r, y)], Stroke::new(1.0, color));
    let mut all = vec![];
    if !deep {
        all.push(Shadow { offset: [0, 5], blur: 16, spread: 0, color: shade(90) }.as_shape(rect, radius).into());
    }
    all.push(RectShape::filled(rect, radius, fill).into());
    if !deep {
        all.push(grain(rect, radius, 0.2));
        all.push(lit(rect.shrink(3.0), 0.6, rect.min));
    }
    all.push(Shape::rect_stroke(inner, radius, Stroke::new(1.0, line()), egui::StrokeKind::Middle));
    // A recess is dark at its top edge and light at the bottom, a plate the other way round.
    if deep {
        all.push(across(rect.top() + 1.5, shade(120)));
        all.push(across(rect.bottom() - 0.5, ink().gamma_multiply(0.10)));
    } else {
        all.push(across(rect.top() + 0.5, ink().gamma_multiply(0.20)));
    }
    all.push(edge(inner, r, if deep { 0.55 } else { 0.95 }));
    Shape::Vec(all)
}

/// Turns wheel steps into one glide that eases out. `left` is what is still to go.
pub fn glide_scroll(ui: &Ui, left: &mut f32) {
    // Open lists and equaliser dots use the wheel themselves.
    let taken = egui::Popup::is_any_open(ui.ctx()) || ui.data_mut(|d| d.remove_temp::<bool>(wheel_id())).is_some();
    if !motion() || taken {
        *left = 0.0;
        return;
    }
    let going = ui.input_mut(|i| {
        *left = ease(*left + i.smooth_scroll_delta.y, i.stable_dt.min(0.05), &mut i.smooth_scroll_delta.y);
        *left != 0.0
    });
    if going {
        ui.ctx().request_repaint();
    }
}

/// Set while the mouse is on something that uses the wheel.
pub fn wheel_id() -> Id {
    Id::unique("wheel in use")
}

/// Takes this frame's share of `left` into `step` and returns the rest.
fn ease(left: f32, dt: f32, step: &mut f32) -> f32 {
    let share = (left.abs() * (1.0 - (-dt * 13.0).exp())).max(0.3);
    *step = share.min(left.abs()) * left.signum();
    left - *step
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scroll_glides_the_full_way_at_any_frame_rate() {
        for fps in [30.0, 60.0, 100.0, 144.0] {
            let (mut left, mut total, mut last, mut frames) = (200.0, 0.0, f32::MAX, 0);
            while left != 0.0 {
                let mut step = 0.0;
                left = ease(left, 1.0 / fps, &mut step);
                assert!(step > 0.0 && step <= last, "the glide must only slow down");
                (total, last, frames) = (total + step, step, frames + 1);
            }
            assert!((total - 200.0f32).abs() < 0.01 && frames as f32 / fps < 0.6);
        }
    }

    #[test]
    fn cloth_repeats_without_a_seam_and_stays_subtle() {
        let image = weave();
        let value = |x: usize, y: usize| {
            let c = image.pixels()[y * TILE + x];
            if c.r() > 0 { f32::from(c.a()) } else { -f32::from(c.a()) }
        };
        let step = |a: usize, b: usize| (0..TILE).map(|y| (value(a, y) - value(b, y)).abs()).sum::<f32>() / TILE as f32;
        // Crossing the edge is no rougher than crossing the middle.
        assert!(step(TILE - 1, 0) < step(TILE / 2 - 1, TILE / 2) * 1.5 + 4.0);
        let mean = image.pixels().iter().map(|c| f32::from(c.a())).sum::<f32>() / image.pixels().len() as f32;
        assert!((4.0..60.0).contains(&mean), "average strength {mean}");
    }
}
