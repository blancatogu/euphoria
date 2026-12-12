//! Custom-painted widgets: knobs, gradient sliders, EQ curve, seek bar,
//! nav items, glowing buttons and the animated background.

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Mesh, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};
use std::f32::consts::PI;

/// The active theme's base colours (set by `set_ink`, read by every widget).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub bg: Color32,
    pub panel: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    /// Colour of glass overlays and hairlines: white on dark themes, black on light ones.
    pub overlay: Color32,
    pub dark: bool,
    /// Background glow strength.
    pub glow: f32,
}

impl Ink {
    pub const DEFAULT: Ink = Ink {
        bg: Color32::from_rgb(0x09, 0x08, 0x0F),
        panel: Color32::from_rgb(0x08, 0x07, 0x0E),
        text: Color32::from_rgb(0xF2, 0xF0, 0xFA),
        muted: Color32::from_rgb(0x9C, 0x98, 0xB0),
        faint: Color32::from_rgb(0x5E, 0x5A, 0x70),
        overlay: Color32::WHITE,
        dark: true,
        glow: 1.0,
    };
}

static INK: std::sync::RwLock<Ink> = std::sync::RwLock::new(Ink::DEFAULT);

pub fn set_ink(i: Ink) {
    *INK.write().unwrap() = i;
}
pub fn current_ink() -> Ink {
    *INK.read().unwrap()
}
pub fn text() -> Color32 {
    current_ink().text
}
pub fn muted() -> Color32 {
    current_ink().muted
}
pub fn faint() -> Color32 {
    current_ink().faint
}
pub fn ink() -> Color32 {
    current_ink().overlay
}
pub fn bg() -> Color32 {
    current_ink().bg
}
pub fn panel(a: u8) -> Color32 {
    alpha(current_ink().panel, a)
}
/// Readable text colour on top of a fill: near-black on bright fills, white on deep ones.
pub fn on(fill: Color32) -> Color32 {
    let l = 0.2126 * fill.r() as f32 + 0.7152 * fill.g() as f32 + 0.0722 * fill.b() as f32;
    if l > 140.0 {
        Color32::from_rgb(0x12, 0x10, 0x1A)
    } else {
        Color32::WHITE
    }
}

/// Recessed surface (knob bodies, slider tracks): a step from the background.
pub fn well() -> Color32 {
    let i = current_ink();
    mix(i.bg, i.overlay, if i.dark { 0.10 } else { 0.08 })
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn alpha(c: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let (a, b) = (a.to_srgba_unmultiplied(), b.to_srgba_unmultiplied());
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a[0], b[0]), l(a[1], b[1]), l(a[2], b[2]), l(a[3], b[3]))
}

pub fn hsv(h: f32, s: f32, v: f32) -> Color32 {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    Color32::from_rgb(((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8)
}

pub fn to_hsv(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, if max > 0.0 { d / max } else { 0.0 }, max)
}

/// A soft radial glow (bright center fading to transparent).
pub fn glow(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    let n = 48;
    for i in 0..=n {
        let a = i as f32 / n as f32 * 2.0 * PI;
        mesh.colored_vertex(center + vec2(a.cos(), a.sin()) * radius, Color32::TRANSPARENT);
    }
    for i in 1..=n as u32 {
        mesh.add_triangle(0, i, i + 1);
    }
    painter.add(Shape::mesh(mesh));
}

/// Four-corner gradient rectangle.
pub fn gradient_rect(painter: &egui::Painter, r: Rect, tl: Color32, tr: Color32, bl: Color32, br: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(r.left_top(), tl);
    mesh.colored_vertex(r.right_top(), tr);
    mesh.colored_vertex(r.left_bottom(), bl);
    mesh.colored_vertex(r.right_bottom(), br);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(Shape::mesh(mesh));
}

/// Horizontal gradient pill (rounded ends).
pub fn gradient_pill(painter: &egui::Painter, r: Rect, left: Color32, right: Color32) {
    if r.width() <= 0.0 {
        return;
    }
    let rad = r.height() / 2.0;
    painter.circle_filled(pos2(r.left() + rad, r.center().y), rad, left);
    painter.circle_filled(pos2((r.right() - rad).max(r.left() + rad), r.center().y), rad, right);
    let inner = Rect::from_min_max(pos2(r.left() + rad, r.top()), pos2((r.right() - rad).max(r.left() + rad), r.bottom()));
    gradient_rect(painter, inner, left, right, left, right);
}

fn arc_points(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    let n = ((a1 - a0).abs() * r / 3.0).ceil().max(2.0) as usize;
    (0..=n).map(|i| {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        c + vec2(a.cos(), a.sin()) * r
    }).collect()
}

/// Rotary knob. Drag vertically (Shift = fine), double-click to reset.
pub fn knob(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, label: &str, fmt: impl Fn(f32) -> String, accent: Color32) -> bool {
    let size = vec2(64.0, 86.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let mut changed = false;
    if resp.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let d = -resp.drag_delta().y + resp.drag_delta().x * 0.5;
        let nv = (*value + d * (hi - lo) / if fine { 900.0 } else { 180.0 }).clamp(lo, hi);
        if nv != *value {
            *value = nv;
            changed = true;
        }
    }
    if resp.double_clicked() && *value != default {
        *value = default;
        changed = true;
    }
    let hover = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered() || resp.dragged());
    let p = ui.painter();
    let c = pos2(rect.center().x, rect.top() + 30.0);
    let r = 22.0;
    let t = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let (a0, a1) = (0.75 * PI, 2.25 * PI);
    if t > 0.01 {
        glow(p, c, r * 1.9, alpha(accent, (30.0 + 50.0 * t + 40.0 * hover) as u8));
    }
    p.circle_filled(c, r - 5.0, well());
    p.circle_stroke(c, r - 5.0, Stroke::new(1.0_f32, alpha(ink(), (18.0 + 30.0 * hover) as u8)));
    p.add(Shape::line(arc_points(c, r, a0, a1), Stroke::new(4.0_f32, mix(well(), ink(), 0.08))));
    // Bipolar knobs (range around zero) fill from the middle.
    let start = if lo < 0.0 && hi > 0.0 { a0 + (a1 - a0) * (-lo / (hi - lo)) } else { a0 };
    let end = a0 + (a1 - a0) * t;
    if (end - start).abs() > 0.01 {
        p.add(Shape::line(arc_points(c, r, start.min(end), start.max(end)), Stroke::new(4.0_f32, accent)));
    }
    let dot = c + vec2(end.cos(), end.sin()) * (r - 10.0);
    p.circle_filled(dot, 2.6, text());
    p.text(pos2(c.x, rect.top() + 63.0), Align2::CENTER_CENTER, fmt(*value), FontId::proportional(12.0), if t > 0.0 || hover > 0.0 { text() } else { muted() });
    p.text(pos2(c.x, rect.top() + 78.0), Align2::CENTER_CENTER, label, FontId::proportional(11.0), muted());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    changed
}

/// Wide gradient slider with a glowing thumb. Returns true when changed.
pub fn fancy_slider(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32, height: f32, a: Color32, b: Color32) -> bool {
    fancy_slider_marked(ui, value, range, width, height, a, b, None)
}

/// `fancy_slider` with an optional tick mark (e.g. at 100% on a boost slider).
/// The mouse wheel also adjusts it while hovered.
#[allow(clippy::too_many_arguments)]
pub fn fancy_slider_marked(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32, height: f32, a: Color32, b: Color32, mark: Option<f32>) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height.max(18.0)), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let mut changed = false;
    if resp.hovered() {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll != 0.0 {
            *value = (*value + scroll.signum() * (hi - lo) / 80.0).clamp(lo, hi);
            changed = true;
            ui.input_mut(|i| {
                i.smooth_scroll_delta = Vec2::ZERO;
                i.raw_scroll_delta = Vec2::ZERO;
            });
        }
    }
    if let Some(pos) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() {
            let t = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let nv = lo + t * (hi - lo);
            if (nv - *value).abs() > f32::EPSILON {
                *value = nv;
                changed = true;
            }
        }
    }
    let hover = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered() || resp.dragged());
    let p = ui.painter();
    let t = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let track_h = height.min(rect.height()) * (0.75 + 0.25 * hover);
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), track_h));
    p.rect_filled(track, track_h / 2.0, mix(well(), ink(), 0.06));
    let fill = Rect::from_min_max(track.min, pos2(track.left() + (track.width() * t).max(track_h), track.bottom()));
    if t > 0.0 {
        gradient_pill(p, fill, a, mix(a, b, t));
    }
    if let Some(m) = mark {
        let mx = track.left() + track.width() * ((m - lo) / (hi - lo)).clamp(0.0, 1.0);
        p.line_segment([pos2(mx, track.top() - 4.0), pos2(mx, track.bottom() + 4.0)], Stroke::new(1.5_f32, alpha(text(), 150)));
    }
    let x = track.left() + track.width() * t;
    let knob_r = track_h * 0.5 + 3.0 + 2.0 * hover;
    glow(p, pos2(x, track.center().y), knob_r * 3.5, alpha(mix(a, b, t), (60.0 + 80.0 * hover) as u8));
    p.circle_filled(pos2(x.clamp(track.left() + knob_r, track.right() - knob_r), track.center().y), knob_r, text());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    changed
}

pub enum Seek {
    None,
    Preview(f64),
    Commit(f64),
}

/// Thin seek bar that thickens on hover, with a time bubble.
pub fn seek_bar(ui: &mut Ui, value: f64, max: f64, width: f32, enabled: bool, a: Color32, b: Color32) -> Seek {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 16.0), if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let hover = ui.ctx().animate_bool(resp.id.with("h"), enabled && (resp.hovered() || resp.dragged()));
    let p = ui.painter();
    let h = 4.0 + 3.0 * hover;
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), h));
    p.rect_filled(track, h / 2.0, alpha(ink(), 28));
    let max = max.max(0.001);
    let mut out = Seek::None;
    let mut shown = value;
    if let Some(pos) = resp.interact_pointer_pos() {
        let v = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * max;
        if resp.dragged() {
            shown = v;
            out = Seek::Preview(v);
        }
        if resp.drag_stopped() || resp.clicked() {
            out = Seek::Commit(v);
            shown = v;
        }
    }
    let t = (shown / max).clamp(0.0, 1.0) as f32;
    let fill = Rect::from_min_max(track.min, pos2(track.left() + track.width() * t, track.bottom()));
    gradient_pill(p, fill, a, b);
    if hover > 0.01 {
        let x = track.left() + track.width() * t;
        glow(p, pos2(x, track.center().y), 18.0, alpha(b, (120.0 * hover) as u8));
        p.circle_filled(pos2(x, track.center().y), 6.0 * hover, text());
        if let Some(hp) = resp.hover_pos() {
            let ht = ((hp.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * max;
            let label = crate::util::fmt_time(ht);
            let bubble = Rect::from_center_size(pos2(hp.x, rect.top() - 14.0), vec2(46.0, 20.0));
            p.rect_filled(bubble, 6.0, well());
            p.text(bubble.center(), Align2::CENTER_CENTER, label, FontId::proportional(11.5), text());
        }
    }
    out
}

/// Interactive 10-band EQ drawn as a smooth curve with draggable handles.
pub fn eq_curve(ui: &mut Ui, bands: &mut [f32; 10], labels: &[String], accent: Color32, accent2: Color32) -> bool {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 150.0), Sense::hover());
    let plot = Rect::from_min_max(rect.min + vec2(8.0, 10.0), rect.max - vec2(8.0, 26.0));
    let p = ui.painter().clone();
    p.rect_filled(rect, 12.0, alpha(Color32::BLACK, if current_ink().dark { 60 } else { 14 }));
    for db in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
        let y = plot.center().y - db / 12.0 * plot.height() / 2.0;
        p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], Stroke::new(1.0_f32, alpha(ink(), if db == 0.0 { 30 } else { 10 })));
    }
    let n = bands.len();
    let xs: Vec<f32> = (0..n).map(|i| plot.left() + plot.width() * i as f32 / (n - 1) as f32).collect();
    let mut changed = false;
    for i in 0..n {
        let col = Rect::from_center_size(pos2(xs[i], plot.center().y), vec2(plot.width() / n as f32, plot.height() + 20.0));
        let resp = ui.interact(col, ui.id().with(("eqband", i)), Sense::click_and_drag());
        if let Some(pos) = resp.interact_pointer_pos() {
            if resp.dragged() || resp.clicked() {
                let v = (((plot.center().y - pos.y) / (plot.height() / 2.0)) * 12.0).clamp(-12.0, 12.0);
                let v = (v * 2.0).round() / 2.0;
                if v != bands[i] {
                    bands[i] = v;
                    changed = true;
                }
            }
        }
        if resp.double_clicked() {
            bands[i] = 0.0;
            changed = true;
        }
        if resp.hovered() || resp.dragged() {
            p.rect_filled(col.shrink2(vec2(4.0, 0.0)), 8.0, alpha(ink(), 8));
            p.text(pos2(xs[i], plot.top() + 2.0), Align2::CENTER_TOP, format!("{:+.1}", bands[i]), FontId::proportional(11.0), text());
        }
    }
    let pts: Vec<Pos2> = (0..n).map(|i| pos2(xs[i], plot.center().y - bands[i] / 12.0 * plot.height() / 2.0)).collect();
    // Catmull-Rom through the handles.
    let mut curve = Vec::new();
    for i in 0..n - 1 {
        let p0 = pts[i.saturating_sub(1)];
        let (p1, p2) = (pts[i], pts[i + 1]);
        let p3 = pts[(i + 2).min(n - 1)];
        for s in 0..12 {
            let t = s as f32 / 12.0;
            let t2 = t * t;
            let t3 = t2 * t;
            let f = |a: f32, b: f32, c: f32, d: f32| 0.5 * (2.0 * b + (-a + c) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (-a + 3.0 * b - 3.0 * c + d) * t3);
            curve.push(pos2(f(p0.x, p1.x, p2.x, p3.x), f(p0.y, p1.y, p2.y, p3.y)));
        }
    }
    curve.push(pts[n - 1]);
    let zero = plot.center().y;
    let mut mesh = Mesh::default();
    for (i, c) in curve.iter().enumerate() {
        let tcol = mix(accent, accent2, i as f32 / curve.len() as f32);
        mesh.colored_vertex(*c, alpha(tcol, 110));
        mesh.colored_vertex(pos2(c.x, zero), alpha(tcol, 0));
        if i > 0 {
            let k = (i * 2) as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(Shape::mesh(mesh));
    p.add(Shape::line(curve, Stroke::new(2.5_f32, accent)));
    for (i, pt) in pts.iter().enumerate() {
        let c = mix(accent, accent2, i as f32 / n as f32);
        p.circle_filled(*pt, 5.5, c);
        p.circle_stroke(*pt, 5.5, Stroke::new(1.5_f32, text()));
        p.text(pos2(xs[i], rect.bottom() - 10.0), Align2::CENTER_CENTER, &labels[i], FontId::proportional(10.0), muted());
    }
    changed
}

/// Sidebar navigation item with an animated accent pill.
pub fn nav_item(ui: &mut Ui, selected: bool, icon: &str, label: &str, badge: Option<String>, accent: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let sel = ui.ctx().animate_bool(resp.id.with("s"), selected);
    let hov = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    if sel > 0.0 || hov > 0.0 {
        let fill = mix(alpha(ink(), (10.0 * hov) as u8), alpha(accent, 46), sel);
        p.rect_filled(rect, 10.0, fill);
    }
    if sel > 0.0 {
        let bar = Rect::from_center_size(pos2(rect.left() + 3.0, rect.center().y), vec2(4.0, 20.0 * sel));
        p.rect_filled(bar, 2.0, accent);
        glow(p, bar.center(), 26.0, alpha(accent, (90.0 * sel) as u8));
    }
    let col = mix(mix(muted(), text(), hov), text(), sel);
    p.text(pos2(rect.left() + 22.0, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(16.0), mix(col, accent, sel));
    p.text(pos2(rect.left() + 42.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.5), col);
    if let Some(b) = badge {
        let br = Rect::from_center_size(pos2(rect.right() - 20.0, rect.center().y), vec2(24.0, 18.0));
        p.rect_filled(br, 9.0, accent);
        p.text(br.center(), Align2::CENTER_CENTER, b, FontId::proportional(11.0), Color32::BLACK);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Round icon button with a hover halo.
pub fn icon_button(ui: &mut Ui, glyph: &str, size: f32, color: Color32, active: bool, accent: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hov = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    if hov > 0.0 {
        p.circle_filled(rect.center(), size * 0.5, alpha(ink(), (16.0 * hov) as u8));
    }
    let c = if active { accent } else { mix(color, text(), hov) };
    p.text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(size * 0.5), c);
    if active {
        p.circle_filled(pos2(rect.center().x, rect.bottom() - 2.0), 2.0, accent);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// The big play/pause button: gradient disc that pulses with the bass.
pub fn play_button(ui: &mut Ui, playing: bool, loading: bool, pulse: f32, a: Color32, b: Color32) -> Response {
    let size = 50.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hov = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    let c = rect.center();
    let r = size * 0.44 * (1.0 + 0.05 * hov);
    glow(p, c, r * (2.0 + 0.8 * pulse), alpha(b, (70.0 + 120.0 * pulse + 40.0 * hov) as u8));
    // Gradient disc: fan mesh coloured by angle.
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, mix(a, b, 0.5));
    let n = 40;
    for i in 0..=n {
        let ang = i as f32 / n as f32 * 2.0 * PI;
        let t = (ang.cos() * 0.5 + 0.5) * 0.5 + (ang.sin() * 0.5 + 0.5) * 0.5;
        mesh.colored_vertex(c + vec2(ang.cos(), ang.sin()) * r, mix(a, b, t));
    }
    for i in 1..=n as u32 {
        mesh.add_triangle(0, i, i + 1);
    }
    p.add(Shape::mesh(mesh));
    let ink = on(mix(a, b, 0.5));
    if loading {
        let t = ui.input(|i| i.time) as f32;
        p.add(Shape::line(arc_points(c, r * 0.45, t * 6.0, t * 6.0 + 4.2), Stroke::new(3.0_f32, ink)));
        ui.ctx().request_repaint();
    } else if playing {
        for dx in [-5.5f32, 5.5] {
            p.rect_filled(Rect::from_center_size(c + vec2(dx, 0.0), vec2(5.0, 18.0)), 1.5, ink);
        }
    } else {
        let s = 10.0;
        let pts = vec![c + vec2(-s * 0.55, -s), c + vec2(-s * 0.55, s), c + vec2(s * 0.95, 0.0)];
        p.add(Shape::convex_polygon(pts, ink, Stroke::NONE));
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Three bouncing bars ("now playing" indicator).
pub fn eq_bars(painter: &egui::Painter, rect: Rect, t: f32, playing: bool, color: Color32) {
    let w = rect.width() / 5.0;
    for i in 0..3 {
        let phase = t * (5.0 + i as f32 * 1.7) + i as f32 * 1.3;
        let h = if playing { 0.3 + 0.7 * (phase.sin() * 0.5 + 0.5) } else { 0.3 };
        let x = rect.left() + w * (0.5 + i as f32 * 1.75);
        let bar = Rect::from_min_max(pos2(x, rect.bottom() - rect.height() * h), pos2(x + w, rect.bottom()));
        painter.rect_filled(bar, 1.5, color);
    }
}

/// Pill-shaped toggle chip.
pub fn chip(ui: &mut Ui, label: &str, selected: bool, accent: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), text());
    let size = vec2(galley.size().x + 26.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let sel = ui.ctx().animate_bool(resp.id.with("s"), selected);
    let hov = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    if sel > 0.0 {
        glow(p, rect.center(), rect.width() * 0.8, alpha(accent, (50.0 * sel) as u8));
    }
    let fill = mix(alpha(ink(), (10.0 + 12.0 * hov) as u8), accent, sel);
    p.rect_filled(rect, 15.0, fill);
    if sel < 1.0 {
        p.rect_stroke(rect, 15.0, Stroke::new(1.0_f32, alpha(ink(), (22.0 * (1.0 - sel)) as u8)), egui::StrokeKind::Inside);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.0), mix(text(), on(accent), sel));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Glassy card container.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::default()
        .fill(alpha(ink(), 7))
        .stroke(Stroke::new(1.0_f32, alpha(ink(), 14)))
        .corner_radius(16.0)
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Small uppercase section label with an accent dot.
pub fn section_label(ui: &mut Ui, label: &str, accent: Color32) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.0, accent);
        ui.label(egui::RichText::new(label).size(11.5).strong().color(muted()).extra_letter_spacing(1.2));
    });
}

/// Big gradient banner header used at the top of each page.
pub fn hero(ui: &mut Ui, title: &str, subtitle: &str, a: Color32, b: Color32, t: f32) -> Rect {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 118.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 22.0, alpha(ink(), 6));
    let clip = p.with_clip_rect(rect.shrink(1.0));
    gradient_rect(&clip, rect, alpha(a, 120), alpha(b, 60), alpha(a, 30), alpha(b, 0));
    glow(&clip, pos2(rect.right() - 90.0 + (t * 0.3).sin() * 30.0, rect.top() + 20.0), 160.0, alpha(b, 70));
    glow(&clip, pos2(rect.left() + 120.0 + (t * 0.23).cos() * 40.0, rect.bottom()), 140.0, alpha(a, 60));
    p.text(pos2(rect.left() + 28.0, rect.top() + 48.0), Align2::LEFT_CENTER, title, bold(38.0), text());
    p.text(pos2(rect.left() + 30.0, rect.top() + 86.0), Align2::LEFT_CENTER, subtitle, FontId::proportional(14.0), alpha(text(), 190));
    ui.add_space(10.0);
    rect
}
