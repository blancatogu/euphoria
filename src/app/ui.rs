//! Everything you see: background, sidebar, pages, player bar, effects & lyrics.

use super::*;
use crate::widgets::{self as w, alpha, bold, faint, ink, mix, muted, text, Seek};
use eframe::egui::{pos2, vec2, Align, Align2, FontId, Layout, Rect, Sense, Stroke, UiBuilder};

const SUGGESTIONS: &[&str] = &["lofi beats", "synthwave", "phonk", "city pop", "jazz piano", "drum and bass", "hyperpop", "ambient", "90s hip hop", "french house"];

/// Primary (gradient) or secondary (glass) pill button.
fn button(ui: &mut egui::Ui, label: &str, primary: bool, a: Color32, b: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.5), text());
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 30.0, 34.0), Sense::click());
    let hov = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    if primary {
        w::glow(p, rect.center(), rect.width() * (0.7 + 0.2 * hov), alpha(b, (50.0 + 60.0 * hov) as u8));
        w::gradient_pill(p, rect, a, b);
        p.text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.5), w::on(mix(a, b, 0.5)));
    } else {
        p.rect_filled(rect, 17.0, alpha(ink(), (12.0 + 12.0 * hov) as u8));
        p.rect_stroke(rect, 17.0, Stroke::new(1.0_f32, alpha(ink(), 20)), egui::StrokeKind::Inside);
        p.text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.5), text());
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Glass text field.
fn field(ui: &mut egui::Ui, value: &mut String, hint: &str, width: f32, size: f32) -> egui::Response {
    egui::Frame::default()
        .fill(alpha(ink(), 10))
        .stroke(Stroke::new(1.0_f32, alpha(ink(), 18)))
        .corner_radius(size * 1.2)
        .inner_margin(egui::Margin::symmetric(14, (size * 0.45) as i8))
        .show(ui, |ui| {
            // Subtract our own padding so the field never asks for more than it was given.
            ui.add(egui::TextEdit::singleline(value).hint_text(hint).frame(false).desired_width((width - 32.0).max(40.0)).font(FontId::proportional(size)))
        })
        .inner
}

fn crop_uv(uri: &str) -> Rect {
    // YouTube thumbnails: 4:3 hqdefault has letterbox bars; the 16:9 ones don't.
    if uri.contains("i.ytimg.com/vi/") {
        if uri.contains("hqdefault") || uri.contains("sddefault") || uri.contains("/0.jpg") {
            return Rect::from_min_max(pos2(0.21875, 0.125), pos2(0.78125, 0.875));
        }
        return Rect::from_min_max(pos2(0.21875, 0.0), pos2(0.78125, 1.0));
    }
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

pub(super) fn paint_cover(ui: &egui::Ui, t: &Track, rect: Rect, radius: f32) {
    match &t.thumbnail {
        Some(uri) => {
            egui::Image::from_uri(uri.clone()).uv(crop_uv(uri)).corner_radius(radius).maintain_aspect_ratio(false).paint_at(ui, rect);
        }
        None => {
            let (a, b) = crate::palette::from_seed(&t.artist);
            let p = ui.painter().with_clip_rect(rect);
            p.rect_filled(rect, radius, mix(a, Color32::BLACK, 0.55));
            w::glow(&p, rect.left_top(), rect.width() * 1.2, alpha(a, 200));
            w::glow(&p, rect.right_bottom(), rect.width(), alpha(b, 160));
            let initial = t.title.chars().find(|c| c.is_alphanumeric()).unwrap_or('♪').to_uppercase().to_string();
            p.text(rect.center(), Align2::CENTER_CENTER, initial, bold(rect.height() * 0.45), alpha(Color32::WHITE, 230));
        }
    }
}

/// Circular, rotating texture (the vinyl label).
fn textured_disc(ui: &egui::Ui, uri: &str, center: egui::Pos2, r: f32, angle: f32) -> bool {
    let tex = ui.ctx().try_load_texture(uri, egui::TextureOptions::LINEAR, egui::SizeHint::Scale(1.0.into()));
    let Ok(egui::load::TexturePoll::Ready { texture }) = tex else { return false };
    let uv = crop_uv(uri);
    let mut mesh = egui::Mesh::with_texture(texture.id);
    mesh.vertices.push(egui::epaint::Vertex { pos: center, uv: uv.center(), color: Color32::WHITE });
    let n = 64;
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let (s, c) = (a - angle).sin_cos();
        let u = pos2(uv.center().x + c * uv.width() / 2.0, uv.center().y + s * uv.height() / 2.0);
        mesh.vertices.push(egui::epaint::Vertex { pos: center + vec2(a.cos(), a.sin()) * r, uv: u, color: Color32::WHITE });
    }
    for i in 1..=n as u32 {
        mesh.add_triangle(0, i, i + 1);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    true
}

pub(super) fn list_id(k: ListKind) -> String {
    match k {
        ListKind::Search => "l_search".into(),
        ListKind::Library => "l_lib".into(),
        ListKind::Favorites => "l_fav".into(),
        ListKind::Playlist(i) => format!("l_pl{i}"),
        ListKind::History => "l_hist".into(),
        ListKind::Queue => "l_queue".into(),
    }
}

/// egui's own widgets (menus, text fields, checkboxes, popups) follow the theme too.
pub(super) fn apply_visuals(ctx: &egui::Context, th: &w::Ink) {
    let which = if th.dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(if th.dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
    let mut v = if th.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = mix(th.bg, th.overlay, if th.dark { 0.07 } else { 0.0 });
    v.window_stroke = Stroke::new(1.0_f32, alpha(ink(), 20));
    v.window_corner_radius = 14.0.into();
    v.menu_corner_radius = 12.0.into();
    v.extreme_bg_color = alpha(ink(), 10);
    v.faint_bg_color = alpha(ink(), 6);
    v.override_text_color = None;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, alpha(ink(), 12));
    v.widgets.noninteractive.fg_stroke.color = text();
    for (wv, fill) in [(&mut v.widgets.inactive, 14u8), (&mut v.widgets.hovered, 26), (&mut v.widgets.active, 34), (&mut v.widgets.open, 26)] {
        wv.corner_radius = 10.0.into();
        wv.weak_bg_fill = alpha(ink(), fill);
        wv.bg_fill = alpha(ink(), fill);
        wv.bg_stroke = Stroke::new(1.0_f32, alpha(ink(), fill + 6));
    }
    v.widgets.inactive.fg_stroke.color = text();
    v.slider_trailing_fill = true;
    v.widgets.hovered.fg_stroke.color = text();
    v.widgets.active.fg_stroke.color = text();
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 30, spread: 0, color: alpha(Color32::BLACK, if th.dark { 140 } else { 40 }) };
    ctx.set_visuals_of(which, v);
    ctx.style_mut_of(which, |s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Heading, bold(22.0));
    });
}

/// Segoe UI (+ Semibold for headings, + Segoe UI Symbol for icons) when available.
pub(super) fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    use std::sync::Arc;
    let mut fonts = FontDefinitions::default();
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let load = |f: &str| std::fs::read(dir.join(f)).ok();
    let mut prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(b) = load("segoeui.ttf") {
        fonts.font_data.insert("ui".into(), Arc::new(FontData::from_owned(b)));
        prop.insert(0, "ui".into());
    }
    let mut bold_family = prop.clone();
    if let Some(b) = load("seguisb.ttf").or_else(|| load("segoeuib.ttf")) {
        fonts.font_data.insert("ui-bold".into(), Arc::new(FontData::from_owned(b)));
        bold_family.insert(0, "ui-bold".into());
    }
    if let Some(b) = load("seguisym.ttf") {
        fonts.font_data.insert("sym".into(), Arc::new(FontData::from_owned(b)));
        prop.push("sym".into());
        bold_family.push("sym".into());
    }
    fonts.families.insert(FontFamily::Proportional, prop);
    fonts.families.insert(FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);
}

impl App {
    fn a(&self) -> Color32 {
        self.accent
    }
    fn b(&self) -> Color32 {
        self.accent2
    }
    fn time(&self) -> f32 {
        if self.settings.animated_bg {
            self.ctx.input(|i| i.time) as f32
        } else {
            0.0
        }
    }

    // ---------------------------------------------------------- frame setup

    fn animate_theme(&mut self, ctx: &egui::Context) {
        let (ta, tb) = self.target_accent;
        let (na, nb) = (mix(self.accent, ta, 0.08), mix(self.accent2, tb, 0.08));
        let moving = na != self.accent || nb != self.accent2;
        self.accent = if moving && na == mix(na, ta, 0.08) { ta } else { na };
        self.accent2 = if moving && nb == mix(nb, tb, 0.08) { tb } else { nb };
        if moving || self.styled_accent != self.accent {
            self.styled_accent = self.accent;
            let a = self.accent;
            ctx.style_mut(|s| {
                s.visuals.selection.bg_fill = alpha(a, 110);
                s.visuals.selection.stroke = Stroke::new(1.5_f32, a);
                s.visuals.hyperlink_color = a;
                s.visuals.text_cursor.stroke.color = a;
            });
            ctx.request_repaint();
        }
        // Bass level drives glows and the play button pulse.
        if self.player.status() == Status::Playing {
            let scope: Vec<f32> = self.player.shared.scope.lock().iter().copied().collect();
            self.viz.update(&scope, self.player.shared.out_sr as f32);
        } else {
            self.viz.decay();
        }
        self.bass = self.bass * 0.7 + self.viz.bass() * 0.3;
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        if self.player.status() == Status::Playing {
            self.vinyl_angle = (self.vinyl_angle + dt * 0.55 * self.settings.audio.tempo() as f32) % std::f32::consts::TAU;
        }
    }

    fn paint_background(&self, ctx: &egui::Context) {
        let p = ctx.layer_painter(egui::LayerId::background());
        let r = ctx.screen_rect();
        p.rect_filled(r, 0.0, w::bg());
        let t = self.time();
        let pulse = self.bass;
        let (a, b) = (self.a(), self.b());
        let k = w::current_ink().glow;
        let alpha = |c: Color32, v: f32| w::alpha(c, (v * k).min(255.0) as u8);
        w::glow(&p, r.lerp_inside(vec2(0.18 + 0.08 * (t * 0.05).sin(), 0.08 + 0.06 * (t * 0.07).cos())), r.width() * 0.55 * (1.0 + 0.10 * pulse), alpha(a, 52.0 + 50.0 * pulse));
        w::glow(&p, r.lerp_inside(vec2(0.88 + 0.05 * (t * 0.06).cos(), 0.22 + 0.08 * (t * 0.045).sin())), r.width() * 0.45, alpha(b, 40.0 + 40.0 * pulse));
        w::glow(&p, r.lerp_inside(vec2(0.5 + 0.2 * (t * 0.03).sin(), 1.05)), r.width() * 0.5, alpha(mix(a, b, 0.5), 34.0));
        // Subtle top fade so text stays readable.
        w::gradient_rect(&p, Rect::from_min_max(r.min, pos2(r.right(), r.top() + 120.0)), w::alpha(w::bg(), 120), w::alpha(w::bg(), 120), w::alpha(w::bg(), 0), w::alpha(w::bg(), 0));
    }

    // ----------------------------------------------------------- sidebar

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let (a, b) = (self.a(), self.b());
        let (logo, _) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0), Sense::hover());
        let mark = Rect::from_center_size(logo.left_center() + vec2(28.0, 0.0), Vec2::splat(42.0 * (1.0 + 0.04 * self.bass)));
        w::glow(ui.painter(), mark.center(), 64.0 * (1.0 + 0.25 * self.bass), alpha(mix(a, b, 0.5), 110));
        egui::Image::from_bytes("bytes://euphoria-icon.png", crate::ICON_PNG).paint_at(ui, mark);
        ui.painter().text(logo.left_center() + vec2(58.0, -3.0), Align2::LEFT_CENTER, "euphoria", bold(27.0), text());
        ui.add_space(4.0);

        let active_dl = self.downloads.active_count();
        let items: [(View, &str, &str); 8] = [
            (View::NowPlaying, "◉", "Now playing"),
            (View::Search, "🔍", "Search"),
            (View::Library, "♫", "Library"),
            (View::Favorites, "♥", "Favorites"),
            (View::Queue, "☰", "Queue"),
            (View::History, "⟲", "History"),
            (View::Downloads, "⬇", "Downloads"),
            (View::Settings, "⚙", "Settings"),
        ];
        for (v, icon, label) in items {
            let badge = match v {
                View::Downloads if active_dl > 0 => Some(active_dl.to_string()),
                View::Queue if !self.queue.is_empty() => Some(self.queue.len().min(99).to_string()),
                _ => None,
            };
            if w::nav_item(ui, self.view == v, icon, label, badge, a).clicked() {
                self.view = v;
            }
        }
        ui.add_space(16.0);
        w::section_label(ui, "PLAYLISTS", b);
        ui.add_space(2.0);
        egui::ScrollArea::vertical().id_salt("pl_side").show(ui, |ui| {
            let mut remove = None;
            for (i, pl) in self.library.playlists.iter().enumerate() {
                let r = w::nav_item(ui, self.view == View::Playlist(i), "♪", &pl.name, Some(pl.tracks.len().min(999).to_string()).filter(|_| self.view == View::Playlist(i)), b);
                if r.clicked() {
                    self.view = View::Playlist(i);
                }
                r.context_menu(|ui| {
                    if ui.button("Delete playlist").clicked() {
                        remove = Some(i);
                        ui.close_menu();
                    }
                });
            }
            if let Some(i) = remove {
                self.library.playlists.remove(i);
                self.library.save();
                self.view = View::Library;
            }
            ui.add_space(8.0);
            let fw = ui.available_width() - 70.0;
            ui.horizontal(|ui| {
                let r = field(ui, &mut self.new_playlist, "New playlist", fw, 13.0);
                let go = w::icon_button(ui, "+", 30.0, muted(), false, a).on_hover_text("Create playlist").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if go && !self.new_playlist.trim().is_empty() {
                    self.library.playlists.push(Playlist { id: format!("pl_{}", now_millis()), name: self.new_playlist.trim().into(), tracks: vec![], source: None });
                    self.new_playlist.clear();
                    self.library.save();
                    self.view = View::Playlist(self.library.playlists.len() - 1);
                }
            });
            ui.horizontal(|ui| {
                let r = field(ui, &mut self.import_url, "Import playlist (Spotify too)", fw, 13.0);
                let go = w::icon_button(ui, "⬇", 30.0, muted(), false, a).on_hover_text("Import a YouTube / YouTube Music / SoundCloud playlist or album").clicked()
                    || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if go && !self.importing && self.import_url.trim().starts_with("http") {
                    self.importing = true;
                    let url = self.import_url.trim().to_string();
                    self.start_import(url, Bg::Import);
                }
                if self.importing {
                    ui.spinner();
                }
            });
            if self.importing {
                if let Some((d, n)) = self.import_progress.filter(|(_, n)| *n > 0) {
                    ui.label(RichText::new(format!("Matching songs… {d}/{n}")).size(12.0).color(muted()));
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, alpha(ink(), 18));
                    w::gradient_pill(ui.painter(), Rect::from_min_max(r.min, pos2(r.left() + r.width() * d as f32 / n as f32, r.bottom())), a, b);
                } else {
                    ui.label(RichText::new("Reading playlist…").size(12.0).color(muted()));
                }
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Spotify, YouTube, YT Music and SoundCloud links").size(11.0).color(faint()));
            });
        });
    }

    // -------------------------------------------------------- track list

    fn track_list(&mut self, ui: &mut egui::Ui, tracks: &[Track], kind: ListKind) -> Vec<RowAction> {
        let mut actions = Vec::new();
        let filter = self.filter.to_lowercase();
        let rows: Vec<usize> = (0..tracks.len())
            .filter(|&i| filter.is_empty() || tracks[i].title.to_lowercase().contains(&filter) || tracks[i].artist.to_lowercase().contains(&filter) || tracks[i].album.to_lowercase().contains(&filter))
            .collect();
        let playing_id = self.current.as_ref().map(|t| t.id.clone());
        let is_playing = self.player.status() == Status::Playing;
        let playlists: Vec<String> = self.library.playlists.iter().map(|p| p.name.clone()).collect();
        let (a, b) = (self.a(), self.b());
        let t_now = self.ctx.input(|i| i.time) as f32;
        let wide = ui.available_width() > 760.0;

        // Column header.
        let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let hp = ui.painter();
        let f = FontId::proportional(11.5);
        hp.text(pos2(hr.left() + 24.0, hr.center().y), Align2::CENTER_CENTER, "#", f.clone(), faint());
        hp.text(pos2(hr.left() + 104.0, hr.center().y), Align2::LEFT_CENTER, "TITLE", f.clone(), faint());
        if wide {
            hp.text(pos2(hr.left() + hr.width() * 0.55, hr.center().y), Align2::LEFT_CENTER, "ALBUM", f.clone(), faint());
        }
        hp.text(pos2(hr.right() - 140.0, hr.center().y), Align2::RIGHT_CENTER, "◷", f, faint());
        hp.line_segment([pos2(hr.left(), hr.bottom()), pos2(hr.right(), hr.bottom())], Stroke::new(1.0_f32, alpha(ink(), 12)));
        ui.add_space(4.0);

        if rows.is_empty() {
            return actions;
        }
        egui::ScrollArea::vertical().id_salt(list_id(kind)).auto_shrink([false, false]).show_rows(ui, 56.0, rows.len(), |ui, range| {
            for &i in &rows[range] {
                let t = &tracks[i];
                let is_current = playing_id.as_deref() == Some(t.id.as_str()) && (kind != ListKind::Queue || i == self.queue_idx);
                let fav = self.library.is_favorite(&t.id);
                let have = self.library.local_file_for(t).is_some();
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
                let hov = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered());
                let p = ui.painter();
                if is_current {
                    w::gradient_rect(p, rect.shrink2(vec2(0.0, 2.0)), alpha(a, 50), alpha(b, 8), alpha(a, 50), alpha(b, 8));
                    p.rect_filled(Rect::from_min_size(rect.left_top() + vec2(0.0, 12.0), vec2(3.0, 32.0)), 1.5, a);
                } else if hov > 0.0 {
                    p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), 12.0, alpha(ink(), (12.0 * hov) as u8));
                }
                // Index / now-playing bars / play glyph on hover.
                let idx_rect = Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(16.0, 16.0));
                if is_current {
                    w::eq_bars(p, idx_rect, t_now, is_playing, a);
                } else if hov > 0.5 {
                    p.text(idx_rect.center(), Align2::CENTER_CENTER, "▶", FontId::proportional(13.0), text());
                } else {
                    p.text(idx_rect.center(), Align2::CENTER_CENTER, format!("{}", i + 1), FontId::proportional(13.0), faint());
                }
                let cov = Rect::from_min_size(pos2(rect.left() + 48.0, rect.top() + 7.0), Vec2::splat(42.0));
                paint_cover(ui, t, cov, 8.0);
                let p = ui.painter();
                let title_w = if wide { rect.width() * 0.55 - 118.0 } else { rect.width() - 300.0 };
                let tx = rect.left() + 104.0;
                let tclip = p.with_clip_rect(Rect::from_min_size(pos2(tx, rect.top()), vec2(title_w.max(60.0), rect.height())));
                tclip.text(pos2(tx, rect.top() + 19.0), Align2::LEFT_CENTER, &t.title, FontId::proportional(14.5), if is_current { a } else { text() });
                let sub = if wide || t.album.is_empty() { t.artist.clone() } else { format!("{} · {}", t.artist, t.album) };
                let src_badge = match t.platform.as_str() {
                    "soundcloud" => "  ☁",
                    "local" => "",
                    _ if have => "  ⬇",
                    _ => "",
                };
                let mut sx = tx;
                if t.explicit {
                    let e = Rect::from_min_size(pos2(tx, rect.top() + 31.0), vec2(14.0, 14.0));
                    tclip.rect_filled(e, 3.0, alpha(text(), 170));
                    tclip.text(e.center(), Align2::CENTER_CENTER, "E", bold(10.0), w::bg());
                    sx += 19.0;
                }
                tclip.text(pos2(sx, rect.top() + 38.0), Align2::LEFT_CENTER, format!("{sub}{src_badge}"), FontId::proportional(12.5), muted());
                if wide {
                    let ax = rect.left() + rect.width() * 0.55;
                    let aclip = p.with_clip_rect(Rect::from_min_size(pos2(ax, rect.top()), vec2(rect.width() * 0.45 - 170.0, rect.height())));
                    aclip.text(pos2(ax, rect.center().y), Align2::LEFT_CENTER, &t.album, FontId::proportional(13.0), muted());
                }
                p.text(pos2(rect.right() - 140.0, rect.center().y), Align2::RIGHT_CENTER, if t.duration > 0.0 { fmt_time(t.duration) } else { String::new() }, FontId::proportional(13.0), muted());

                // Action buttons in a child UI on the right.
                let actions_rect = Rect::from_min_max(pos2(rect.right() - 128.0, rect.top()), rect.right_bottom());
                let mut child = ui.new_child(UiBuilder::new().max_rect(actions_rect).layout(Layout::right_to_left(Align::Center)));
                child.add_space(6.0);
                child.menu_button(RichText::new("•••").size(13.0).color(muted()), |ui| {
                    if ui.button("▶  Play next").clicked() {
                        actions.push(RowAction::PlayNext(t.clone()));
                        ui.close_menu();
                    }
                    if ui.button("☰  Add to queue").clicked() {
                        actions.push(RowAction::Enqueue(t.clone()));
                        ui.close_menu();
                    }
                    ui.menu_button("♪  Add to playlist", |ui| {
                        if playlists.is_empty() {
                            ui.label("Create one in the sidebar first");
                        }
                        for (pi, name) in playlists.iter().enumerate() {
                            if ui.button(name).clicked() {
                                actions.push(RowAction::AddToPlaylist(pi, t.clone()));
                                ui.close_menu();
                            }
                        }
                    });
                    if have && ui.button("✂  Cut a part…").clicked() {
                        actions.push(RowAction::CutPart(t.clone()));
                        ui.close_menu();
                    }
                    if have && ui.button("📂  Show in folder").clicked() {
                        actions.push(RowAction::ShowInFolder(t.clone()));
                        ui.close_menu();
                    }
                    if matches!(kind, ListKind::Library | ListKind::Playlist(_) | ListKind::Queue | ListKind::History) && ui.button("✕  Remove from list").clicked() {
                        actions.push(RowAction::RemoveFromList(i));
                        ui.close_menu();
                    }
                });
                if t.url.is_some() {
                    let r = w::icon_button(&mut child, if have { "✔" } else { "⬇" }, 30.0, if have { a } else { muted() }, false, a).on_hover_text(if have { "Saved offline" } else { "Download" });
                    if r.clicked() && !have {
                        actions.push(RowAction::Download(t.clone()));
                    }
                }
                if w::icon_button(&mut child, if fav { "♥" } else { "♡" }, 30.0, if fav { a } else { muted() }, false, a).clicked() {
                    actions.push(RowAction::Favorite(t.clone()));
                }
                if resp.clicked() {
                    actions.push(RowAction::Play(i));
                }
            }
        });
        actions
    }

    fn apply_actions(&mut self, actions: Vec<RowAction>, list: &[Track], kind: ListKind) {
        for act in actions {
            match act {
                RowAction::Play(i) => {
                    if kind == ListKind::Queue {
                        self.queue_idx = i;
                        self.start_current(0.0, true);
                    } else {
                        self.play_list(list.to_vec(), i);
                    }
                }
                RowAction::Enqueue(t) => {
                    self.queue.push(t);
                    self.toast("Added to queue");
                }
                RowAction::PlayNext(t) => {
                    let at = if self.queue.is_empty() { 0 } else { self.queue_idx + 1 };
                    self.queue.insert(at.min(self.queue.len()), t);
                    self.toast("Playing next");
                }
                RowAction::Download(t) => self.download_track(&t),
                RowAction::Favorite(t) => self.library.toggle_favorite(&t),
                RowAction::AddToPlaylist(pi, t) => {
                    if let Some(p) = self.library.playlists.get_mut(pi) {
                        if !p.tracks.iter().any(|x| x.id == t.id) {
                            p.tracks.push(t);
                        }
                        let name = p.name.clone();
                        self.library.save();
                        self.toast(format!("Added to {name}"));
                    }
                }
                RowAction::RemoveFromList(i) => {
                    match kind {
                        ListKind::Library if i < self.library.tracks.len() => {
                            self.library.tracks.remove(i);
                        }
                        ListKind::Playlist(pi) => {
                            if let Some(p) = self.library.playlists.get_mut(pi) {
                                if i < p.tracks.len() {
                                    p.tracks.remove(i);
                                }
                            }
                        }
                        ListKind::History if i < self.library.history.len() => {
                            self.library.history.remove(i);
                        }
                        ListKind::Queue if i < self.queue.len() => {
                            self.queue.remove(i);
                            if i < self.queue_idx {
                                self.queue_idx -= 1;
                            }
                        }
                        _ => {}
                    }
                    self.library.save();
                }
                RowAction::CutPart(t) => {
                    if let Some(p) = self.library.local_file_for(&t) {
                        self.open_editor(p, t, None);
                    }
                }
                RowAction::ShowInFolder(t) => {
                    if let Some(p) = self.library.local_file_for(&t) {
                        crate::util::open_in_file_manager(p.parent().unwrap_or(&p));
                    }
                }
            }
        }
    }

    fn filter_box(&mut self, ui: &mut egui::Ui) {
        field(ui, &mut self.filter, "🔍  Filter", 180.0, 13.0);
    }

    // ------------------------------------------------------------- pages

    fn view_now_playing(&mut self, ui: &mut egui::Ui) {
        let (a, b) = (self.a(), self.b());
        let Some(t) = self.current.clone() else {
            w::hero(ui, "Now playing", "Nothing yet. Find something in Search or your Library.", a, b, self.time());
            ui.add_space(20.0);
            if button(ui, "🔍  Start searching", true, a, b).clicked() {
                self.view = View::Search;
            }
            return;
        };
        let avail = ui.available_size();
        let size = (avail.y * 0.46).min(avail.x * 0.5).clamp(170.0, 400.0);
        let pulse = self.bass;
        ui.vertical_centered(|ui| {
            ui.add_space(8.0);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size + 60.0), Sense::click());
            let c = rect.center();
            let p = ui.painter();
            w::glow(p, c, size * (0.95 + 0.18 * pulse), alpha(a, (120.0 + 80.0 * pulse) as u8));
            w::glow(p, c + vec2(size * 0.25, size * 0.15), size * 0.8, alpha(b, 90));
            if self.settings.vinyl {
                let r = size / 2.0 * (1.0 + 0.012 * pulse);
                p.circle_filled(c + vec2(0.0, 8.0), r, alpha(Color32::BLACK, 120));
                p.circle_filled(c, r, Color32::from_rgb(0x0C, 0x0B, 0x10));
                for k in 0..22 {
                    let rr = r * (0.44 + k as f32 * 0.025);
                    p.circle_stroke(c, rr, Stroke::new(1.0_f32, alpha(Color32::WHITE, 6 + (k % 3) as u8 * 4)));
                }
                // Light sheen that stays put while the record spins.
                w::glow(p, c + vec2(-r * 0.35, -r * 0.35), r * 0.6, alpha(Color32::WHITE, 16));
                let label_r = r * 0.40;
                let drawn = t.thumbnail.as_deref().map(|u| textured_disc(ui, u, c, label_r, self.vinyl_angle)).unwrap_or(false);
                let p = ui.painter();
                if !drawn {
                    p.circle_filled(c, label_r, a);
                }
                p.circle_stroke(c, label_r, Stroke::new(2.0_f32, alpha(Color32::BLACK, 120)));
                p.circle_filled(c, 6.0, w::bg());
            } else {
                let s = size * (1.0 + 0.015 * pulse);
                let cov = Rect::from_center_size(c, Vec2::splat(s));
                ui.painter().rect_filled(cov.translate(vec2(0.0, 12.0)), 22.0, alpha(Color32::BLACK, 90));
                paint_cover(ui, &t, cov, 22.0);
            }
            if resp.clicked() {
                self.settings.vinyl = !self.settings.vinyl;
            }
            resp.on_hover_text("Click to switch cover / vinyl").on_hover_cursor(egui::CursorIcon::PointingHand);

            ui.add_space(6.0);
            ui.label(RichText::new(&t.title).font(bold(30.0)).color(text()));
            ui.label(RichText::new(&t.artist).size(17.0).color(mix(a, text(), 0.35)));
            if !t.album.is_empty() {
                ui.label(RichText::new(&t.album).size(13.0).color(muted()));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let total = 4.0 * 110.0;
                ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                if w::chip(ui, "◎  Vinyl", self.settings.vinyl, a).clicked() {
                    self.settings.vinyl = !self.settings.vinyl;
                }
                let fav = self.library.is_favorite(&t.id);
                if w::chip(ui, if fav { "♥  Liked" } else { "♡  Like" }, fav, a).clicked() {
                    self.library.toggle_favorite(&t);
                }
                if w::chip(ui, "🎤  Lyrics", self.settings.show_side && self.side_tab == SideTab::Lyrics, a).clicked() {
                    self.settings.show_side = true;
                    self.side_tab = SideTab::Lyrics;
                }
                if w::chip(ui, "🎛  Sound", self.settings.show_side && self.side_tab == SideTab::Effects, a).clicked() {
                    self.settings.show_side = true;
                    self.side_tab = SideTab::Effects;
                }
            });
            ui.add_space(10.0);
            let vw = ui.available_width().min(680.0);
            ui.allocate_ui(vec2(vw, 90.0), |ui| self.viz.show(ui, 80.0, a, b, true));
            // Current lyric line, karaoke style.
            if let Some(l) = &self.lyrics {
                let tpos = self.player.position() + self.settings.lyrics_offset;
                if let Some(i) = l.current(tpos) {
                    let line = l.synced[i].text.clone();
                    ui.add_space(6.0);
                    ui.label(RichText::new(if line.is_empty() { "♪".into() } else { line }).font(bold(22.0)).color(text()));
                    if let Some(n) = l.synced.get(i + 1) {
                        ui.label(RichText::new(&n.text).size(15.0).color(faint()));
                    }
                }
            }
        });
    }

    fn view_search(&mut self, ui: &mut egui::Ui) {
        let (a, b) = (self.a(), self.b());
        w::hero(ui, "Search", "YouTube Music, YouTube and SoundCloud, or paste any link", a, b, self.time());
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 160.0).max(220.0);
            let r = field(ui, &mut self.query, "🔍   What do you want to hear?", width, 17.0);
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.start_search();
            }
            if button(ui, "Search", true, a, b).clicked() {
                self.start_search();
            }
            if self.searching {
                ui.spinner();
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for p in Platform::ALL {
                let glyph = match p {
                    Platform::YouTubeMusic => "♫  ",
                    Platform::YouTube => "▶  ",
                    Platform::SoundCloud => "☁  ",
                };
                if w::chip(ui, &format!("{glyph}{}", p.label()), self.settings.platform == p, a).clicked() && self.settings.platform != p {
                    self.settings.platform = p;
                    if !self.query.trim().is_empty() {
                        self.start_search();
                    }
                }
            }
        });
        ui.add_space(10.0);
        if self.results.is_empty() {
            if !self.searching {
                ui.add_space(16.0);
                w::section_label(ui, "TRY SOMETHING", b);
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for s in SUGGESTIONS {
                        if w::chip(ui, s, false, a).clicked() {
                            self.query = s.to_string();
                            self.start_search();
                        }
                    }
                });
            }
            return;
        }
        ui.horizontal(|ui| {
            if button(ui, "▶  Play all", true, a, b).clicked() {
                let r = self.results.clone();
                self.play_list(r, 0);
            }
            if button(ui, "⬇  Download all", false, a, b).clicked() {
                for t in self.results.clone() {
                    self.download_track(&t);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.filter_box(ui));
        });
        ui.add_space(6.0);
        let list = self.results.clone();
        let acts = self.track_list(ui, &list, ListKind::Search);
        self.apply_actions(acts, &list, ListKind::Search);
    }

    fn view_library(&mut self, ui: &mut egui::Ui) {
        let (a, b) = (self.a(), self.b());
        let mins: f64 = self.library.tracks.iter().map(|t| t.duration).sum::<f64>() / 60.0;
        w::hero(ui, "Library", &format!("{} tracks  ·  {:.0} h {:.0} min on this computer", self.library.tracks.len(), (mins / 60.0).floor(), mins % 60.0), a, b, self.time());
        ui.horizontal(|ui| {
            if button(ui, "▶  Play all", true, a, b).clicked() {
                let l = self.library.tracks.clone();
                self.play_list(l, 0);
            }
            if button(ui, "🔀  Shuffle", false, a, b).clicked() && !self.library.tracks.is_empty() {
                self.settings.shuffle = true;
                let i = self.rand(self.library.tracks.len());
                let l = self.library.tracks.clone();
                self.play_list(l, i);
            }
            if button(ui, "＋  Folder", false, a, b).clicked() {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    self.scan(dir);
                }
            }
            if button(ui, "＋  Files", false, a, b).clicked() {
                if let Some(files) = rfd::FileDialog::new().add_filter("Audio", crate::util::AUDIO_EXTS).pick_files() {
                    for f in files {
                        self.library.add_local(Track::from_file(&f));
                    }
                    self.library.save();
                }
            }
            if button(ui, "⟳  Rescan", false, a, b).clicked() && !self.scanning {
                let removed = self.library.remove_missing();
                for d in self.library.folders.clone() {
                    self.scan(d);
                }
                if self.library.folders.is_empty() {
                    let dir = self.downloads.config.lock().dir.clone();
                    self.scan(dir);
                }
                if removed > 0 {
                    self.toast(format!("Removed {removed} missing files"));
                }
            }
            if self.scanning {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.filter_box(ui));
        });
        ui.add_space(6.0);
        let list = self.library.tracks.clone();
        if list.is_empty() {
            ui.add_space(30.0);
            ui.label(RichText::new("Add a music folder, or download something from Search.").size(16.0).color(muted()));
        }
        let acts = self.track_list(ui, &list, ListKind::Library);
        self.apply_actions(acts, &list, ListKind::Library);
    }

    fn view_simple(&mut self, ui: &mut egui::Ui, kind: ListKind) {
        let (a, b) = (self.a(), self.b());
        let (title, sub, list): (String, &str, Vec<Track>) = match kind {
            ListKind::Favorites => ("Favorites".into(), "Everything you've liked", self.library.favorites.clone()),
            ListKind::History => ("History".into(), "Recently played", self.library.history.clone()),
            ListKind::Queue => ("Queue".into(), "Up next", self.queue.clone()),
            ListKind::Playlist(i) => match self.library.playlists.get(i) {
                Some(p) => (p.name.clone(), if p.source.is_some() { "Imported playlist · can be synced" } else { "Playlist" }, p.tracks.clone()),
                None => {
                    self.view = View::Library;
                    return;
                }
            },
            _ => return,
        };
        let total: f64 = list.iter().map(|t| t.duration).sum();
        let hero = w::hero(ui, &title, &format!("{sub}  ·  {} tracks  ·  {}", list.len(), fmt_time(total)), a, b, self.time());
        // Cover mosaic on the right of the banner.
        let covers: Vec<&Track> = list.iter().filter(|t| t.thumbnail.is_some()).take(4).collect();
        if !covers.is_empty() {
            let s = 44.0;
            for (k, t) in covers.iter().enumerate() {
                let r = Rect::from_min_size(pos2(hero.right() - 24.0 - (k as f32 + 1.0) * (s - 10.0) - 10.0, hero.center().y - s / 2.0), Vec2::splat(s));
                ui.painter().rect_filled(r.expand(2.0), 10.0, alpha(w::bg(), 200));
                paint_cover(ui, t, r, 9.0);
            }
        }
        ui.horizontal(|ui| {
            if button(ui, "▶  Play", true, a, b).clicked() {
                if kind == ListKind::Queue {
                    self.queue_idx = 0;
                    self.start_current(0.0, true);
                } else {
                    self.play_list(list.clone(), 0);
                }
            }
            if button(ui, "🔀  Shuffle", false, a, b).clicked() && !list.is_empty() {
                self.settings.shuffle = true;
                let i = self.rand(list.len());
                self.play_list(list.clone(), i);
            }
            if kind != ListKind::Queue && button(ui, "⬇  Download all", false, a, b).clicked() {
                if let ListKind::Playlist(i) = kind {
                    if let Some(src) = self.library.playlists[i].source.clone().filter(|s| !crate::spotify::is_spotify(s)) {
                        self.downloads.enqueue(&src, None);
                        self.toast("Playlist queued as one download");
                    } else {
                        list.iter().for_each(|t| self.download_track(t));
                    }
                } else {
                    list.iter().for_each(|t| self.download_track(t));
                }
            }
            if kind == ListKind::Queue && button(ui, "Clear", false, a, b).clicked() {
                self.queue.clear();
                self.queue_idx = 0;
            }
            if kind == ListKind::History && button(ui, "Clear", false, a, b).clicked() {
                self.library.history.clear();
                self.library.save();
            }
            if let ListKind::Playlist(i) = kind {
                if let Some(src) = self.library.playlists[i].source.clone() {
                    if button(ui, "⟳  Sync", false, a, b).on_hover_text("Pull new tracks from the source playlist").clicked() && !self.importing {
                        self.importing = true;
                        self.start_import(src, move |r| Bg::Synced(i, r));
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.filter_box(ui));
        });
        ui.add_space(6.0);
        let acts = self.track_list(ui, &list, kind);
        self.apply_actions(acts, &list, kind);
    }

    fn view_downloads(&mut self, ui: &mut egui::Ui) {
        let (a, b) = (self.a(), self.b());
        w::hero(ui, "Downloads", "Tracks, albums, playlists. Parallel, resumable, retried, tagged with cover art", a, b, self.time());
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 170.0).max(220.0);
            let r = field(ui, &mut self.dl_url, "Paste a link: YouTube, YT Music, SoundCloud, Spotify…", width, 16.0);
            let go = button(ui, "⬇  Download", true, a, b).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if go {
                let url = self.dl_url.trim().to_string();
                if crate::spotify::is_spotify(&url) {
                    // yt-dlp can't fetch Spotify; match each song on YouTube Music and queue those.
                    self.toast("Reading the Spotify link and matching songs…");
                    self.dl_url.clear();
                    self.start_import(url, Bg::DownloadList);
                } else if url.starts_with("http") {
                    if self.downloads.enqueue(&url, None) {
                        self.dl_url.clear();
                    } else {
                        self.toast("Already in the queue");
                    }
                } else {
                    self.toast("Paste a link that starts with http");
                }
            }
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let mut cfg = self.downloads.config.lock();
            for f in Format::ALL {
                if w::chip(ui, f.label(), cfg.format == f, a).clicked() {
                    cfg.format = f;
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            use crate::downloader::DlMode;
            let mut cfg = self.downloads.config.lock();
            if w::chip(ui, "♫  Whole song", cfg.mode == DlMode::Full, a).clicked() {
                cfg.mode = DlMode::Full;
            }
            if w::chip(ui, "✂  Best part", cfg.mode == DlMode::BestPart, b).on_hover_text("Downloads the song, then opens the clip editor so you choose exactly which part to keep").clicked() {
                cfg.mode = DlMode::BestPart;
            }
            if cfg.mode == DlMode::BestPart {
                ui.add_space(10.0);
                ui.label(RichText::new("Starting length").color(muted()));
                for s in [15u32, 30, 45, 60] {
                    if w::chip(ui, &format!("{s}s"), cfg.clip_secs == s, b).clicked() {
                        cfg.clip_secs = s;
                    }
                }
            }
        });
        ui.add_space(8.0);
        egui::CollapsingHeader::new(RichText::new("⚙  Options & tools").color(muted())).default_open(false).show(ui, |ui| {
            w::card(ui, |ui| {
                let mut cfg = self.downloads.config.lock();
                ui.horizontal(|ui| {
                    ui.label("Save to");
                    ui.label(RichText::new(cfg.dir.display().to_string()).monospace().color(muted()));
                    if button(ui, "Change…", false, a, b).clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_directory(&cfg.dir).pick_folder() {
                            cfg.dir = d;
                        }
                    }
                    if button(ui, "Open", false, a, b).clicked() {
                        let _ = std::fs::create_dir_all(&cfg.dir);
                        crate::util::open_in_file_manager(&cfg.dir);
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(format!("Parallel downloads: {}", cfg.concurrency));
                    let mut c = cfg.concurrency as f32;
                    if w::fancy_slider(ui, &mut c, 1.0..=8.0, 140.0, 8.0, a, b) {
                        cfg.concurrency = c.round() as usize;
                    }
                    ui.add_space(20.0);
                    ui.label(format!("Retries: {}", cfg.max_retries));
                    let mut r = cfg.max_retries as f32;
                    if w::fancy_slider(ui, &mut r, 0.0..=6.0, 120.0, 8.0, a, b) {
                        cfg.max_retries = r.round() as u32;
                    }
                });
                ui.add_space(4.0);
                ui.checkbox(&mut cfg.embed_art, "Embed tags and square cover art");
                ui.checkbox(&mut cfg.skip_archived, "Skip tracks I've already downloaded (download archive)");
                ui.checkbox(&mut cfg.playlist_folders, "Put playlists in their own folder");
                ui.horizontal(|ui| {
                    ui.label("Cookies from browser");
                    field(ui, &mut cfg.cookies_browser, "e.g. firefox (age-restricted)", 200.0, 13.0);
                });
                drop(cfg);
                ui.add_space(6.0);
                ui.separator();
                ui.label(RichText::new(&self.tools_info).color(muted()));
                ui.horizontal(|ui| {
                    if button(ui, "Install / repair yt-dlp", false, a, b).clicked() {
                        self.tools_info = "Installing yt-dlp…".into();
                        let tx = self.tx.clone();
                        let ctx = self.ctx.clone();
                        std::thread::spawn(move || {
                            let msg = match crate::tools::install_ytdlp() {
                                Ok(p) => format!("yt-dlp installed to {}", p.display()),
                                Err(e) => format!("yt-dlp install failed: {e:#}"),
                            };
                            let _ = tx.send(Bg::Toast(msg));
                            ctx.request_repaint();
                        });
                        self.refresh_tools_later();
                    }
                    if button(ui, "Update yt-dlp", false, a, b).clicked() {
                        self.tools_info = "Updating yt-dlp…".into();
                        self.spawn(|| Bg::Toast(match crate::tools::update_ytdlp() {
                            Ok(s) => s,
                            Err(e) => format!("Update failed: {e}"),
                        }));
                        self.refresh_tools_later();
                    }
                    if button(ui, "Re-check", false, a, b).clicked() {
                        self.refresh_tools();
                    }
                });
                if crate::tools::ffmpeg().is_none() {
                    ui.label(RichText::new("Install ffmpeg (winget install Gyan.FFmpeg) for streaming, conversion and cover art.").color(muted()));
                }
            });
        });

        ui.add_space(8.0);
        let jobs = self.downloads.jobs();
        ui.horizontal(|ui| {
            let active = jobs.iter().filter(|j| j.state.is_active()).count();
            w::section_label(ui, &format!("{} JOBS  ·  {} ACTIVE", jobs.len(), active), b);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Cancel all", false, a, b).clicked() {
                    self.downloads.cancel_all();
                }
                if button(ui, "Clear finished", false, a, b).clicked() {
                    self.downloads.clear_finished();
                }
            });
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if jobs.is_empty() {
                ui.add_space(20.0);
                ui.label(RichText::new("Nothing downloading. Hit ⬇ on any track, or paste a playlist link above.").color(muted()));
            }
            for j in jobs {
                w::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (icon, color) = match &j.state {
                            JobState::Done => ("✔", Color32::from_rgb(0x5B, 0xE3, 0x9C)),
                            JobState::AlreadyHave => ("✔", muted()),
                            JobState::Failed(_) => ("✖", Color32::from_rgb(0xFF, 0x6B, 0x7A)),
                            JobState::Cancelled => ("■", muted()),
                            JobState::Waiting(_) => ("⟳", Color32::from_rgb(0xFF, 0xC8, 0x57)),
                            _ => ("⬇", a),
                        };
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                        ui.painter().circle_filled(ir.center(), 17.0, alpha(color, 36));
                        ui.painter().text(ir.center(), Align2::CENTER_CENTER, icon, FontId::proportional(16.0), color);
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 250.0);
                            ui.add(egui::Label::new(RichText::new(&j.title).strong().size(14.5)).truncate());
                            let detail = match &j.state {
                                JobState::Queued => "Queued".to_string(),
                                JobState::Waiting(at) => format!("Retrying in {}s (attempt {}): {}", at.saturating_duration_since(Instant::now()).as_secs() + 1, j.attempts + 1, j.last_error),
                                JobState::Running => {
                                    let mut s = format!("{:.0}%", j.progress * 100.0);
                                    if j.total > 0.0 {
                                        s += &format!("  ·  {} / {}", fmt_bytes(j.downloaded), fmt_bytes(j.total));
                                    }
                                    if j.speed > 0.0 {
                                        s += &format!("  ·  {}/s", fmt_bytes(j.speed));
                                    }
                                    if let Some(e) = j.eta {
                                        s += &format!("  ·  {} left", fmt_time(e as f64));
                                    }
                                    if let Some((i, n)) = j.item {
                                        s += &format!("  ·  item {i} of {n}");
                                    }
                                    s
                                }
                                JobState::Processing => "Converting, tagging and adding cover art…".into(),
                                JobState::Done => {
                                    let mut s = format!("Saved {} file(s) as {}", j.files.len(), j.format.label());
                                    if !j.last_error.is_empty() {
                                        s += &format!("  ·  {}", j.last_error);
                                    }
                                    s
                                }
                                JobState::AlreadyHave => "Already downloaded (in archive). Turn off the archive option to fetch again".into(),
                                JobState::Failed(e) => format!("Failed: {e}"),
                                JobState::Cancelled => "Cancelled. Partial data kept, Retry resumes".into(),
                            };
                            ui.label(RichText::new(detail).size(12.5).color(muted()));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if j.state.is_active() {
                                if button(ui, "Cancel", false, a, b).clicked() {
                                    self.downloads.cancel(j.id);
                                }
                            } else {
                                if w::icon_button(ui, "✕", 30.0, muted(), false, a).on_hover_text("Remove from list").clicked() {
                                    self.downloads.remove(j.id);
                                }
                                if matches!(j.state, JobState::Failed(_) | JobState::Cancelled) && button(ui, "Retry", true, a, b).clicked() {
                                    self.downloads.retry(j.id);
                                }
                                if j.mode == crate::downloader::DlMode::BestPart && j.state == JobState::Done && j.clip.is_none() {
                                    if let Some(f) = j.files.first().filter(|f| f.exists()) {
                                        if button(ui, "✂  Pick your part", true, a, b).clicked() {
                                            let t = Track::from_file(f);
                                            let t = Track { title: j.hint.as_ref().map(|h| h.title.clone()).unwrap_or(t.title.clone()), artist: j.hint.as_ref().map(|h| h.artist.clone()).unwrap_or(t.artist.clone()), thumbnail: t.thumbnail.clone().or(j.hint.as_ref().and_then(|h| h.thumbnail.clone())), ..t };
                                            self.open_editor(f.clone(), t, Some(j.id));
                                        }
                                    }
                                }
                                if let Some(f) = j.files.first() {
                                    if button(ui, "📂", false, a, b).on_hover_text("Open folder").clicked() {
                                        crate::util::open_in_file_manager(f.parent().unwrap_or(f));
                                    }
                                    if button(ui, if j.clip.is_some() { "▶  Preview" } else { "▶  Play" }, true, a, b).clicked() {
                                        let ts: Vec<Track> = j.files.iter().filter(|p| p.exists()).map(|p| Track::from_file(p)).collect();
                                        self.play_list(ts, 0);
                                    }
                                }
                            }
                        });
                    });
                    if matches!(j.state, JobState::Running | JobState::Processing | JobState::Queued | JobState::Waiting(_)) {
                        ui.add_space(4.0);
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(r, 3.0, alpha(ink(), 18));
                        let prog = match j.state {
                            JobState::Processing => {
                                // Indeterminate shimmer while ffmpeg works.
                                let t = (self.ctx.input(|i| i.time) as f32 * 0.8).fract();
                                let x = r.left() + r.width() * t;
                                w::gradient_pill(p, Rect::from_min_max(pos2((x - 80.0).max(r.left()), r.top()), pos2((x + 80.0).min(r.right()), r.bottom())), alpha(a, 60), b);
                                self.ctx.request_repaint();
                                -1.0
                            }
                            _ => j.progress,
                        };
                        if prog > 0.0 {
                            let fill = Rect::from_min_max(r.min, pos2(r.left() + r.width() * prog, r.bottom()));
                            w::glow(p, fill.right_center(), 24.0, alpha(b, 120));
                            w::gradient_pill(p, fill, a, b);
                        }
                    }
                    if let Some(clip) = &j.clip {
                        ui.add_space(6.0);
                        if self.clip_preview(ui, clip, &j.files, a, b) {
                            let ts: Vec<Track> = j.files.iter().filter(|p| p.exists()).map(|p| Track::from_file(p)).collect();
                            self.play_list(ts, 0);
                        }
                    }
                });
                ui.add_space(8.0);
            }
        });
    }

    // --------------------------------------------------------- clip editor

    fn fmt_precise(t: f64) -> String {
        let t = t.max(0.0);
        format!("{}:{:04.1}", (t / 60.0) as u64, t % 60.0)
    }

    fn clip_editor_window(&mut self, ctx: &egui::Context) {
        let Some(mut ed) = self.editor.take() else { return };
        let (a, b) = (self.a(), self.b());
        let mut open = true;
        let mut action: Option<&str> = None;
        let previewing = self.preview_end.is_some() && self.current.as_ref().and_then(|c| c.path.as_ref()) == Some(&ed.path);
        let playhead = if previewing || (self.player.status() == Status::Playing && self.current.as_ref().and_then(|c| c.path.as_ref()) == Some(&ed.path)) {
            Some(self.player.position())
        } else {
            None
        };
        if playhead.is_some() {
            ctx.request_repaint();
        }
        let waiting = self.pick_queue.len();

        egui::Window::new(RichText::new("✂  Pick your part").font(bold(18.0)).color(text()))
            .id(egui::Id::new("clip_editor"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, -20.0))
            .default_width(820.0)
            .frame(egui::Frame::window(&ctx.style()).fill(mix(w::bg(), ink(), if w::current_ink().dark { 0.06 } else { 0.0 })).corner_radius(18.0).inner_margin(18.0))
            .show(ctx, |ui| {
                ui.set_width(820.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                    paint_cover(ui, &ed.track, r, 8.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&ed.track.title).font(bold(17.0)).color(text()));
                        ui.label(RichText::new(&ed.track.artist).color(muted()));
                    });
                    if waiting > 0 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{waiting} more waiting")).size(12.0).color(muted()));
                        });
                    }
                });
                ui.add_space(8.0);
                if ed.loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Reading the song…").color(muted()));
                    });
                    ui.add_space(120.0);
                    return;
                }
                if ed.total <= 0.0 {
                    ui.label(RichText::new(ed.error.clone().unwrap_or_else(|| "Couldn't read this file".into())).color(muted()));
                    return;
                }

                // ---- waveform with draggable selection
                let total = ed.total;
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::click_and_drag());
                let wave = Rect::from_min_max(rect.min + vec2(0.0, 22.0), rect.max - vec2(0.0, 18.0));
                let x_of = |t: f64| wave.left() + wave.width() * (t / total).clamp(0.0, 1.0) as f32;
                let t_of = |x: f32| (((x - wave.left()) / wave.width()).clamp(0.0, 1.0) as f64) * total;
                let min_len = 1.0;
                if let Some(pos) = resp.interact_pointer_pos() {
                    let t = t_of(pos.x);
                    if resp.drag_started() {
                        let (xs, xe) = (x_of(ed.start), x_of(ed.end));
                        ed.drag = Some(if (pos.x - xs).abs() <= 9.0 {
                            EdDrag::Start
                        } else if (pos.x - xe).abs() <= 9.0 {
                            EdDrag::End
                        } else if pos.x > xs && pos.x < xe {
                            EdDrag::Band(t - ed.start)
                        } else {
                            // Drag on empty waveform draws a new selection from here.
                            ed.start = t;
                            ed.end = (t + min_len).min(total);
                            EdDrag::End
                        });
                    }
                    if resp.dragged() {
                        match ed.drag {
                            Some(EdDrag::Start) => ed.start = t.min(ed.end - min_len).max(0.0),
                            Some(EdDrag::End) => ed.end = t.max(ed.start + min_len).min(total),
                            Some(EdDrag::Band(off)) => {
                                let len = ed.end - ed.start;
                                ed.start = (t - off).clamp(0.0, total - len);
                                ed.end = ed.start + len;
                            }
                            None => {}
                        }
                    }
                    if resp.clicked() {
                        // Click moves the selection to start there, same length.
                        let len = ed.end - ed.start;
                        ed.start = t.min(total - len).max(0.0);
                        ed.end = ed.start + len;
                    }
                }
                if resp.drag_stopped() {
                    ed.drag = None;
                }
                let hover_x = resp.hover_pos().map(|p| p.x);
                let near = |x: f32| hover_x.is_some_and(|h| (h - x).abs() <= 9.0);
                let (xs, xe) = (x_of(ed.start), x_of(ed.end));
                if near(xs) || near(xe) || matches!(ed.drag, Some(EdDrag::Start | EdDrag::End)) {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                } else if hover_x.is_some_and(|h| h > xs && h < xe) {
                    ctx.set_cursor_icon(if ed.drag.is_some() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
                } else if hover_x.is_some() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }

                let p = ui.painter();
                p.rect_filled(rect, 12.0, alpha(Color32::BLACK, if w::current_ink().dark { 60 } else { 10 }));
                // Time ruler.
                let step = if total > 360.0 { 60.0 } else if total > 120.0 { 30.0 } else { 15.0 };
                let mut tick = 0.0;
                while tick <= total {
                    let x = x_of(tick);
                    p.line_segment([pos2(x, rect.bottom() - 16.0), pos2(x, rect.bottom() - 10.0)], Stroke::new(1.0_f32, alpha(ink(), 50)));
                    p.text(pos2(x + 3.0, rect.bottom() - 8.0), Align2::LEFT_CENTER, fmt_time(tick), FontId::proportional(10.0), faint());
                    tick += step;
                }
                // Selection band.
                let band = Rect::from_min_max(pos2(xs, wave.top() - 4.0), pos2(xe, wave.bottom() + 4.0));
                w::glow(p, band.center(), band.width().max(60.0) * 0.8, alpha(mix(a, b, 0.5), 40));
                w::gradient_rect(p, band, alpha(a, 55), alpha(b, 55), alpha(a, 30), alpha(b, 30));
                // Waveform columns.
                let n = ed.envelope.len().max(1);
                let cw = wave.width() / n as f32;
                for (i, v) in ed.envelope.iter().enumerate() {
                    let x = wave.left() + (i as f32 + 0.5) * cw;
                    let h = (v * wave.height()).max(1.5);
                    let inside = x >= xs && x <= xe;
                    let played = playhead.is_some_and(|ph| inside && x <= x_of(ph));
                    let col = if inside { mix(a, b, (x - xs) / (xe - xs).max(1.0)) } else { alpha(text(), 55) };
                    let col = if played { mix(col, text(), 0.55) } else { col };
                    p.rect_filled(Rect::from_center_size(pos2(x, wave.center().y), vec2((cw * 0.7).max(1.0), h)), 0.5, col);
                }
                // Handles with grips and time bubbles.
                for (x, t, active) in [(xs, ed.start, near(xs) || ed.drag == Some(EdDrag::Start)), (xe, ed.end, near(xe) || ed.drag == Some(EdDrag::End))] {
                    let c = if active { text() } else { mix(a, text(), 0.4) };
                    p.line_segment([pos2(x, wave.top() - 4.0), pos2(x, wave.bottom() + 4.0)], Stroke::new(if active { 3.0_f32 } else { 2.0 }, c));
                    let grip = Rect::from_center_size(pos2(x, wave.center().y), vec2(10.0, 30.0));
                    p.rect_filled(grip, 4.0, c);
                    for dy in [-6.0f32, 0.0, 6.0] {
                        p.line_segment([pos2(x - 2.5, grip.center().y + dy), pos2(x + 2.5, grip.center().y + dy)], Stroke::new(1.0_f32, w::on(c)));
                    }
                    let bub = Rect::from_center_size(pos2(x.clamp(rect.left() + 30.0, rect.right() - 30.0), rect.top() + 9.0), vec2(56.0, 18.0));
                    p.rect_filled(bub, 6.0, if active { a } else { w::well() });
                    p.text(bub.center(), Align2::CENTER_CENTER, Self::fmt_precise(t), FontId::proportional(11.0), if active { w::on(a) } else { text() });
                }
                if let Some(ph) = playhead {
                    let x = x_of(ph);
                    p.line_segment([pos2(x, wave.top() - 6.0), pos2(x, wave.bottom() + 6.0)], Stroke::new(2.0_f32, text()));
                    p.circle_filled(pos2(x, wave.top() - 6.0), 3.5, text());
                }
                // Hover time.
                if let (Some(h), None) = (hover_x, ed.drag) {
                    if !(near(xs) || near(xe)) {
                        p.line_segment([pos2(h, wave.top()), pos2(h, wave.bottom())], Stroke::new(1.0_f32, alpha(text(), 60)));
                    }
                }

                // ---- precise controls
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let nudge = |ui: &mut egui::Ui, label: &str, which: u8, ed: &mut ClipEditor| {
                        ui.label(RichText::new(label).color(muted()));
                        for (g, d) in [("−1s", -1.0), ("−.1", -0.1)] {
                            if w::chip(ui, g, false, a).clicked() {
                                if which == 0 { ed.start = (ed.start + d).max(0.0) } else { ed.end = (ed.end + d).max(ed.start + min_len) }
                            }
                        }
                        let t = if which == 0 { ed.start } else { ed.end };
                        ui.label(RichText::new(Self::fmt_precise(t)).font(bold(15.0)).color(text()));
                        for (g, d) in [("+.1", 0.1), ("+1s", 1.0)] {
                            if w::chip(ui, g, false, a).clicked() {
                                if which == 0 { ed.start = (ed.start + d).min(ed.end - min_len) } else { ed.end = (ed.end + d).min(total) }
                            }
                        }
                    };
                    nudge(ui, "Start", 0, &mut ed);
                    ui.add_space(18.0);
                    nudge(ui, "End", 1, &mut ed);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.1}s", ed.end - ed.start)).font(bold(20.0)).color(a));
                        ui.label(RichText::new("Length").color(muted()));
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Set length").color(muted()));
                    for s in [10.0f64, 15.0, 20.0, 30.0, 45.0, 60.0] {
                        let on = ((ed.end - ed.start) - s).abs() < 0.05;
                        if w::chip(ui, &format!("{s:.0}s"), on, b).clicked() {
                            ed.end = (ed.start + s).min(total);
                            ed.start = (ed.end - s).max(0.0);
                        }
                    }
                });

                // ---- preview & save
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if previewing {
                        if button(ui, "⏸  Stop", true, a, b).clicked() {
                            action = Some("stop");
                        }
                    } else if button(ui, "▶  Play selection", true, a, b).clicked() {
                        action = Some("play");
                    }
                    if button(ui, "▶  With 3s lead-in", false, a, b).on_hover_text("Hear how it flows into your start point").clicked() {
                        action = Some("leadin");
                    }
                    if button(ui, "▶  Last 3s", false, a, b).on_hover_text("Check the ending").clicked() {
                        action = Some("tail");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ed.saving {
                            ui.spinner();
                        } else if button(ui, "✂  Save clip", true, a, b).clicked() {
                            action = Some("save");
                        }
                        if button(ui, "Cancel", false, a, b).clicked() {
                            action = Some("cancel");
                        }
                        ui.checkbox(&mut ed.keep_full, "Keep the full song too");
                    });
                });
                if let Some(e) = &ed.error {
                    ui.label(RichText::new(e).size(12.0).color(Color32::from_rgb(0xFF, 0x6B, 0x7A)));
                }
                ui.label(RichText::new("Drag the edges to trim · drag the middle to move · click the waveform to jump there · Space plays/stops").size(11.0).color(faint()));
            });

        // Space toggles the selection preview while the editor is open.
        if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Space)) && action.is_none() {
            action = Some(if previewing { "stop" } else { "play" });
        }
        let (start, end) = (ed.start, ed.end);
        self.editor = Some(ed);
        match action {
            Some("play") => self.preview_selection(start),
            Some("leadin") => self.preview_selection(start - 3.0),
            Some("tail") => self.preview_selection((end - 3.0).max(start)),
            Some("stop") => {
                self.preview_end = None;
                self.player.pause();
            }
            Some("save") => self.save_clip(),
            Some("cancel") => self.close_editor(),
            _ => {}
        }
        if !open {
            self.close_editor();
        }
    }

    /// Grid of live theme previews. Returns the id of a clicked theme.
    fn theme_picker(&self, ui: &mut egui::Ui) -> Option<String> {
        let mut picked = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
            for t in crate::themes::THEMES {
                let selected = self.settings.theme == t.id;
                let (rect, resp) = ui.allocate_exact_size(vec2(168.0, 118.0), Sense::click());
                let hov = ui.ctx().animate_bool(resp.id.with("h"), resp.hovered());
                let p = ui.painter();
                let i = t.ink;
                let (ta, tb) = t.accent;
                let card = Rect::from_min_size(rect.min, vec2(rect.width(), 84.0));
                if selected || hov > 0.0 {
                    w::glow(p, card.center(), 110.0, alpha(ta, (60.0 * hov.max(selected as u8 as f32)) as u8));
                }
                // Miniature of the app in that theme.
                p.rect_filled(card, 12.0, i.bg);
                let clip = p.with_clip_rect(card.shrink(1.0));
                w::glow(&clip, card.left_top() + vec2(40.0, 10.0), 70.0, alpha(ta, (70.0 * i.glow).min(200.0) as u8));
                w::glow(&clip, card.right_top() + vec2(-30.0, 30.0), 60.0, alpha(tb, (55.0 * i.glow).min(200.0) as u8));
                clip.rect_filled(Rect::from_min_size(card.min, vec2(38.0, card.height())), egui::CornerRadius { nw: 12, sw: 12, ne: 0, se: 0 }, alpha(i.panel, 190));
                for k in 0..3 {
                    let y = card.top() + 16.0 + k as f32 * 13.0;
                    clip.rect_filled(Rect::from_min_size(pos2(card.left() + 8.0, y), vec2(22.0, 5.0)), 2.5, if k == 0 { ta } else { alpha(i.muted, 140) });
                }
                clip.text(pos2(card.left() + 48.0, card.top() + 20.0), Align2::LEFT_CENTER, "Aa", bold(17.0), i.text);
                clip.rect_filled(Rect::from_min_size(pos2(card.left() + 48.0, card.top() + 36.0), vec2(70.0, 5.0)), 2.5, alpha(i.muted, 170));
                clip.rect_filled(Rect::from_min_size(pos2(card.left() + 48.0, card.top() + 46.0), vec2(48.0, 5.0)), 2.5, alpha(i.faint, 170));
                w::gradient_pill(&clip, Rect::from_min_size(pos2(card.left() + 48.0, card.bottom() - 22.0), vec2(card.width() - 62.0, 8.0)), ta, tb);
                clip.circle_filled(pos2(card.right() - 20.0, card.top() + 20.0), 9.0, ta);
                let border = if selected { Stroke::new(2.5_f32, ta) } else { Stroke::new(1.0_f32, alpha(ink(), (20.0 + 40.0 * hov) as u8)) };
                p.rect_stroke(card, 12.0, border, egui::StrokeKind::Outside);
                let name = if selected { format!("✔ {}", t.name) } else { t.name.to_string() };
                p.text(pos2(rect.left() + 2.0, card.bottom() + 12.0), Align2::LEFT_CENTER, name, bold(14.0), if selected { text() } else { mix(muted(), text(), hov) });
                p.text(pos2(rect.left() + 2.0, card.bottom() + 28.0), Align2::LEFT_CENTER, t.blurb, FontId::proportional(10.5), muted());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() && !selected {
                    picked = Some(t.id.to_string());
                }
            }
        });
        picked
    }

    /// Whole-song waveform with the kept part highlighted. Returns true when clicked (play it).
    fn clip_preview(&self, ui: &mut egui::Ui, clip: &crate::highlight::Clip, files: &[std::path::PathBuf], a: Color32, b: Color32) -> bool {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
        let p = ui.painter();
        p.rect_filled(rect, 10.0, alpha(Color32::BLACK, if w::current_ink().dark { 70 } else { 12 }));
        let inner = rect.shrink2(vec2(8.0, 6.0));
        let n = clip.envelope.len().max(1);
        let bw = inner.width() / n as f32;
        let total = clip.total.max(0.001);
        let (x0, x1) = (inner.left() + inner.width() * (clip.start / total) as f32, inner.left() + inner.width() * (clip.end / total) as f32);
        // Highlight band behind the kept part.
        let band = Rect::from_min_max(pos2(x0, rect.top() + 2.0), pos2(x1, rect.bottom() - 2.0));
        w::gradient_rect(p, band, alpha(a, 60), alpha(b, 60), alpha(a, 30), alpha(b, 30));
        let playing_this = self.current.as_ref().and_then(|t| t.path.as_ref()).is_some_and(|cp| files.iter().any(|f| f == cp)) && self.player.status() == Status::Playing;
        // Playhead inside the clip while it plays.
        let head = playing_this.then(|| x0 + (x1 - x0) * (self.player.position() / (clip.end - clip.start).max(0.001)).clamp(0.0, 1.0) as f32);
        for (i, v) in clip.envelope.iter().enumerate() {
            let x = inner.left() + i as f32 * bw + bw / 2.0;
            let h = (v * inner.height()).max(2.0);
            let kept = x >= x0 && x <= x1;
            let col = if kept { mix(a, b, (x - x0) / (x1 - x0).max(1.0)) } else { alpha(text(), 45) };
            let col = if head.is_some_and(|hx| kept && x <= hx) { mix(col, text(), 0.5) } else { col };
            p.rect_filled(Rect::from_center_size(pos2(x, inner.center().y), vec2((bw * 0.6).max(1.0), h)), 1.0, col);
        }
        if let Some(hx) = head {
            p.line_segment([pos2(hx, rect.top() + 3.0), pos2(hx, rect.bottom() - 3.0)], Stroke::new(2.0_f32, text()));
            ui.ctx().request_repaint();
        }
        let label = format!("✂ {} – {}  ·  {:.0}s of {}  ·  {}", fmt_time(clip.start), fmt_time(clip.end), clip.end - clip.start, fmt_time(clip.total), clip.method);
        p.text(pos2(rect.left() + 10.0, rect.bottom() + 9.0), Align2::LEFT_CENTER, label, FontId::proportional(11.5), muted());
        ui.add_space(14.0);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp.on_hover_text("Click to preview the clip").clicked()
    }

    fn view_settings(&mut self, ui: &mut egui::Ui) {
        let (a, b) = (self.a(), self.b());
        w::hero(ui, "Settings", "Make it yours", a, b, self.time());
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            w::card(ui, |ui| {
                w::section_label(ui, "THEME", a);
                if let Some(id) = self.theme_picker(ui) {
                    self.apply_theme(&id);
                }
                ui.add_space(8.0);
                w::section_label(ui, "LOOK & FEEL", a);
                if ui.checkbox(&mut self.settings.dynamic_color, "Accent colours follow the album art (off = theme colours)").changed() {
                    let id = self.settings.theme.clone();
                    self.apply_theme(&id);
                }
                ui.checkbox(&mut self.settings.animated_bg, "Animated background");
                ui.checkbox(&mut self.settings.vinyl, "Vinyl mode on the Now Playing page");
            });
            ui.add_space(10.0);
            w::card(ui, |ui| {
                w::section_label(ui, "PLAYBACK", a);
                if self.devices.is_empty() {
                    self.devices = crate::player::output_devices();
                }
                let mut pick: Option<Option<String>> = None;
                ui.horizontal(|ui| {
                    ui.label("Output device");
                    let current = match &self.settings.output_device {
                        Some(d) => d.clone(),
                        None => format!("System default ({})", crate::player::default_output_name().unwrap_or_else(|| "none".into())),
                    };
                    egui::ComboBox::from_id_salt("out_dev").width(320.0).selected_text(current).show_ui(ui, |ui| {
                        if ui.selectable_label(self.settings.output_device.is_none(), "System default").clicked() {
                            pick = Some(None);
                        }
                        for d in &self.devices {
                            if ui.selectable_label(self.settings.output_device.as_deref() == Some(d.as_str()), d).clicked() {
                                pick = Some(Some(d.clone()));
                            }
                        }
                    });
                    if w::icon_button(ui, "⟳", 30.0, muted(), false, a).on_hover_text("Refresh device list").clicked() {
                        self.devices = crate::player::output_devices();
                    }
                });
                if let Some(choice) = pick {
                    if choice != self.settings.output_device {
                        self.switch_output(choice);
                    }
                }
                ui.label(RichText::new(format!("Playing through {} at {} kHz", self.player.device_name, self.player.shared.out_sr as f32 / 1000.0)).size(12.5).color(muted()));
                ui.horizontal(|ui| {
                    ui.label("Default search source");
                    for p in Platform::ALL {
                        if w::chip(ui, p.label(), self.settings.platform == p, a).clicked() {
                            self.settings.platform = p;
                        }
                    }
                });
            });
            ui.add_space(10.0);
            w::card(ui, |ui| {
                w::section_label(ui, "DISCORD", a);
                let mut changed = ui.checkbox(&mut self.settings.discord_rpc, "Show what I'm listening to on Discord").changed();
                ui.horizontal(|ui| {
                    ui.label("Application ID");
                    changed |= field(ui, &mut self.settings.discord_client_id, "e.g. 1234567890123456789", 260.0, 13.0).changed();
                });
                if changed {
                    self.settings.discord_client_id.retain(|c| c.is_ascii_digit());
                    self.discord.configure(self.settings.discord_rpc, &self.settings.discord_client_id);
                    self.discord.reset();
                }
                let status = self.discord.status.lock().clone();
                let ok = status.starts_with("Connected");
                ui.label(RichText::new(format!("● {status}")).size(12.5).color(if ok { Color32::from_rgb(0x5B, 0xE3, 0x9C) } else { muted() }));
                ui.label(
                    RichText::new("Discord shows your status as \"Listening to <app name>\". Make a free app at discord.com/developers/applications, name it euphoria, and paste its Application ID here. For the logo, upload assets/discord-logo.png under Rich Presence → Art Assets with the name \"logo\".")
                        .size(12.0)
                        .color(faint()),
                );
            });
            ui.add_space(10.0);
            w::card(ui, |ui| {
                w::section_label(ui, "LYRICS", a);
                ui.checkbox(&mut self.settings.online_lyrics, "Look up synced lyrics online (LRCLIB)");
                ui.horizontal(|ui| {
                    ui.label(format!("Timing offset  {:+.2} s", self.settings.lyrics_offset));
                    let mut o = self.settings.lyrics_offset as f32;
                    if w::fancy_slider(ui, &mut o, -5.0..=5.0, 220.0, 8.0, a, b) {
                        self.settings.lyrics_offset = ((o * 20.0).round() / 20.0) as f64;
                    }
                });
            });
            ui.add_space(10.0);
            w::card(ui, |ui| {
                w::section_label(ui, "PRESETS", a);
                ui.horizontal(|ui| {
                    if button(ui, "Import presets…", false, a, b).on_hover_text("Also reads presets exported from the original Riff").clicked() {
                        if let Some(f) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                            match std::fs::read_to_string(&f).map_err(anyhow::Error::from).and_then(|s| crate::presets::import_presets(&s)) {
                                Ok(v) => {
                                    let n = v.len();
                                    for p in v {
                                        self.settings.custom_presets.retain(|x| x.id != p.id);
                                        self.settings.custom_presets.push(p);
                                    }
                                    self.toast(format!("Imported {n} preset(s)"));
                                }
                                Err(e) => self.toast(format!("Import failed: {e}")),
                            }
                        }
                    }
                    if button(ui, "Export my presets…", false, a, b).clicked() {
                        if let Some(f) = rfd::FileDialog::new().set_file_name("euphoria-presets.json").save_file() {
                            let s = serde_json::to_string_pretty(&self.settings.custom_presets).unwrap_or_default();
                            if let Err(e) = std::fs::write(f, s) {
                                self.toast(format!("Export failed: {e}"));
                            }
                        }
                    }
                });
            });
            ui.add_space(10.0);
            w::card(ui, |ui| {
                w::section_label(ui, "LIBRARY FOLDERS", a);
                let mut remove = None;
                for (i, d) in self.library.folders.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(d.display().to_string()).monospace().color(muted()));
                        if w::icon_button(ui, "✕", 26.0, muted(), false, a).clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if self.library.folders.is_empty() {
                    ui.label(RichText::new("No folders yet. Add one from Library.").color(muted()));
                }
                if let Some(i) = remove {
                    self.library.folders.remove(i);
                    self.library.save();
                }
            });
            ui.add_space(10.0);
            w::card(ui, |ui| {
                w::section_label(ui, "DATA", a);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(crate::util::data_dir().display().to_string()).monospace().color(muted()));
                    if button(ui, "Open", false, a, b).clicked() {
                        crate::util::open_in_file_manager(&crate::util::data_dir());
                    }
                    if button(ui, "Clear stream cache", false, a, b).clicked() {
                        let _ = std::fs::remove_dir_all(crate::util::cache_dir());
                        self.toast("Cache cleared");
                    }
                });
            });
            ui.add_space(10.0);
            ui.label(RichText::new("Space play/pause  ·  Ctrl+→ / Ctrl+← next / previous  ·  Ctrl+F search  ·  Ctrl+B bass boost  ·  Ctrl+↑/↓ volume (to 400%)  ·  Ctrl+T next theme").color(faint()));
        });
    }

    // ------------------------------------------------------- side panel

    fn effects_panel(&mut self, ui: &mut egui::Ui) {
        let (a, b) = (self.a(), self.b());
        let mut changed = false;
        let mut reset = false;

        w::section_label(ui, "PRESETS", a);
        ui.horizontal_wrapped(|ui| {
            let mut delete = None;
            for p in self.all_presets() {
                let active = self.settings.active_preset.as_deref() == Some(p.id.as_str());
                let r = w::chip(ui, &p.name, active, a);
                if r.clicked() {
                    self.settings.audio = p.settings.clone();
                    self.settings.active_preset = Some(p.id.clone());
                    self.apply_audio();
                }
                if !p.is_builtin() {
                    r.context_menu(|ui| {
                        if ui.button("Delete preset").clicked() {
                            delete = Some(p.id.clone());
                            ui.close_menu();
                        }
                    });
                }
            }
            if let Some(id) = delete {
                self.settings.custom_presets.retain(|p| p.id != id);
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let wdt = ui.available_width() - 90.0;
            field(ui, &mut self.preset_name, "Name this sound…", wdt, 13.0);
            if button(ui, "Save", true, a, b).clicked() && !self.preset_name.trim().is_empty() {
                let p = Preset { id: format!("p_custom_{}", now_millis()), name: self.preset_name.trim().into(), settings: self.settings.audio.clone() };
                self.settings.active_preset = Some(p.id.clone());
                self.settings.custom_presets.push(p);
                self.preset_name.clear();
                self.toast("Preset saved (right-click a custom preset to delete)");
            }
        });
        ui.add_space(12.0);

        let au = &mut self.settings.audio;
        // ---- Bass boost hero
        w::card(ui, |ui| {
            ui.horizontal(|ui| {
                w::section_label(ui, "BASS BOOST", a);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let db = crate::dsp::bass_boost_db(au.bass_boost / 100.0);
                    ui.label(RichText::new(if au.bass_boost > 0.0 { format!("+{db:.1} dB") } else { "off".into() }).font(bold(18.0)).color(if au.bass_boost > 0.0 { a } else { muted() }));
                });
            });
            ui.add_space(4.0);
            let width = ui.available_width();
            changed |= w::fancy_slider(ui, &mut au.bass_boost, 0.0..=100.0, width, 14.0, a, b);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (label, v) in [("Off", 0.0f32), ("Punchy", 25.0), ("Heavy", 50.0), ("MASSIVE", 75.0), ("Earthquake", 100.0)] {
                    if w::chip(ui, label, (au.bass_boost - v).abs() < 0.5, a).clicked() {
                        au.bass_boost = v;
                        changed = true;
                    }
                }
            });
        });
        ui.add_space(10.0);

        let pct = |v: f32| format!("{v:.0}%");
        let x2 = |v: f32| format!("{v:.2}×");
        let db = |v: f32| format!("{v:+.1}");
        w::card(ui, |ui| {
            w::section_label(ui, "SPEED & PITCH", a);
            ui.horizontal(|ui| {
                changed |= w::knob(ui, &mut au.speed_pitch, 0.5..=2.0, 1.0, "Rate", x2, a);
                changed |= w::knob(ui, &mut au.speed, 0.5..=2.0, 1.0, "Tempo", x2, a);
                changed |= w::knob(ui, &mut au.pitch, -12.0..=12.0, 0.0, "Pitch", |v| format!("{v:+.1} st"), b);
            });
            ui.horizontal_wrapped(|ui| {
                for v in [0.8f32, 0.9, 1.0, 1.1, 1.25, 1.5] {
                    if w::chip(ui, &format!("{v}×"), (au.speed_pitch - v).abs() < 0.005, a).clicked() {
                        au.speed_pitch = v;
                        changed = true;
                    }
                }
            });
        });
        ui.add_space(10.0);
        w::card(ui, |ui| {
            w::section_label(ui, "SPACE & GRIT", a);
            ui.horizontal(|ui| {
                changed |= w::knob(ui, &mut au.reverb, 0.0..=100.0, 0.0, "Reverb", pct, a);
                changed |= w::knob(ui, &mut au.echo, 0.0..=100.0, 0.0, "Echo", pct, a);
                changed |= w::knob(ui, &mut au.distortion, 0.0..=100.0, 0.0, "Drive", pct, b);
                changed |= w::knob(ui, &mut au.volume, 0.0..=2.0, 1.0, "Gain", x2, b);
            });
        });
        ui.add_space(10.0);
        w::card(ui, |ui| {
            w::section_label(ui, "TONE", a);
            ui.horizontal(|ui| {
                changed |= w::knob(ui, &mut au.eq.low, -12.0..=12.0, 0.0, "Low", db, a);
                changed |= w::knob(ui, &mut au.eq.mid, -12.0..=12.0, 0.0, "Mid", db, a);
                changed |= w::knob(ui, &mut au.eq.high, -12.0..=12.0, 0.0, "High", db, a);
            });
        });
        ui.add_space(10.0);
        w::card(ui, |ui| {
            w::section_label(ui, "EQUALIZER", a);
            let labels: Vec<String> = EQ_BAND_FREQS.iter().map(|&f| if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") }).collect();
            changed |= w::eq_curve(ui, &mut au.eq_bands, &labels, a, b);
            ui.horizontal(|ui| {
                if button(ui, "Flat", false, a, b).clicked() {
                    au.eq_bands = [0.0; 10];
                    au.eq = Default::default();
                    changed = true;
                }
                if button(ui, "Reset everything", false, a, b).clicked() {
                    *au = AudioSettings::default();
                    reset = true;
                }
            });
            ui.label(RichText::new("Drag knobs up/down (Shift = fine). Double-click to reset.").size(11.5).color(faint()));
        });
        if reset {
            self.settings.active_preset = Some("p_default".into());
            self.apply_audio();
        } else if changed {
            self.settings.active_preset = None;
            self.apply_audio();
        }
    }

    fn lyrics_panel(&mut self, ui: &mut egui::Ui) {
        let a = self.a();
        let Some(cur) = self.current.clone() else {
            ui.label(RichText::new("Nothing playing").color(muted()));
            return;
        };
        if self.lyrics_loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Finding lyrics…").color(muted()));
            });
            return;
        }
        let Some(l) = self.lyrics.clone() else {
            ui.label(RichText::new("No lyrics found").size(16.0).color(muted()));
            ui.add_space(6.0);
            if button(ui, "Load .lrc file…", false, a, self.b()).clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("LRC", &["lrc", "txt"]).pick_file() {
                    if let Ok(s) = std::fs::read_to_string(f) {
                        let synced = crate::lyrics::parse_lrc(&s);
                        let l = Lyrics { plain: if synced.is_empty() { s } else { String::new() }, synced, source: "Imported".into() };
                        crate::lyrics::save_cache(&cur, &l);
                        self.lyrics = Some(l);
                    }
                }
            }
            return;
        };
        ui.label(RichText::new(format!("via {}", l.source)).size(11.0).color(faint()));
        let t = self.player.position() + self.settings.lyrics_offset;
        let cur_line = l.current(t);
        let scroll_to = cur_line != self.last_lyric_line;
        self.last_lyric_line = cur_line;
        egui::ScrollArea::vertical().id_salt("lyrics").auto_shrink([false, false]).show(ui, |ui| {
            if l.synced.is_empty() {
                ui.label(RichText::new(&l.plain).size(16.0).color(text()));
                return;
            }
            ui.add_space(ui.available_height() * 0.3);
            for (i, line) in l.synced.iter().enumerate() {
                let dist = cur_line.map(|c| (i as i64 - c as i64).unsigned_abs() as f32).unwrap_or(4.0);
                let active = Some(i) == cur_line;
                let color = if active { text() } else { mix(muted(), faint(), (dist / 5.0).min(1.0)) };
                let text = if line.text.is_empty() { "♪".to_string() } else { line.text.clone() };
                let size = if active { 24.0 } else { 18.0 };
                let r = ui.add(egui::Label::new(RichText::new(text).font(bold(size)).color(color)).wrap().sense(Sense::click()));
                if active {
                    w::glow(ui.painter(), r.rect.left_center(), 40.0, alpha(a, 70));
                }
                if r.clicked() {
                    self.player.seek((line.time - self.settings.lyrics_offset).max(0.0));
                }
                if r.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if active && scroll_to {
                    r.scroll_to_me(Some(Align::Center));
                }
                ui.add_space(8.0);
            }
            ui.add_space(200.0);
        });
    }

    // ---------------------------------------------------------- player bar

    fn player_bar(&mut self, ui: &mut egui::Ui) {
        let (a, b) = (self.a(), self.b());
        let status = self.player.status();
        let pos = self.player.position();
        let dur = self.player.duration();
        let full = ui.available_rect_before_wrap();
        ui.painter().line_segment([full.left_top(), full.right_top()], Stroke::new(1.0_f32, alpha(ink(), 14)));
        ui.horizontal_centered(|ui| {
            // ---- Now playing (left)
            ui.allocate_ui_with_layout(vec2(330.0, 72.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(330.0);
                if let Some(t) = self.current.clone() {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(62.0), Sense::click());
                    w::glow(ui.painter(), rect.center(), 60.0 * (1.0 + 0.3 * self.bass), alpha(a, (60.0 + 90.0 * self.bass) as u8));
                    paint_cover(ui, &t, rect, 12.0);
                    if resp.on_hover_text("Open Now Playing").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.view = View::NowPlaying;
                    }
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.set_width(170.0);
                        ui.add_space(14.0);
                        ui.add(egui::Label::new(RichText::new(&t.title).font(bold(15.0)).color(text())).truncate());
                        ui.add(egui::Label::new(RichText::new(&t.artist).size(13.0).color(muted())).truncate());
                    });
                    let fav = self.library.is_favorite(&t.id);
                    if w::icon_button(ui, if fav { "♥" } else { "♡" }, 32.0, muted(), fav, a).clicked() {
                        self.library.toggle_favorite(&t);
                    }
                    if t.url.is_some() && self.library.local_file_for(&t).is_none() && w::icon_button(ui, "⬇", 32.0, muted(), false, a).on_hover_text("Download").clicked() {
                        self.download_track(&t);
                    }
                } else {
                    ui.label(RichText::new("Not playing").color(muted()));
                }
            });

            // ---- Transport (center)
            let right_w = 350.0;
            let center_w = (ui.available_width() - right_w).max(240.0);
            ui.allocate_ui_with_layout(vec2(center_w, 80.0), Layout::top_down(Align::Center), |ui| {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let bw = 4.0 * 40.0 + 50.0 + 4.0 * 8.0;
                    ui.add_space(((ui.available_width() - bw) / 2.0).max(0.0));
                    if w::icon_button(ui, "🔀", 36.0, muted(), self.settings.shuffle, a).on_hover_text("Shuffle").clicked() {
                        self.settings.shuffle = !self.settings.shuffle;
                    }
                    if w::icon_button(ui, "⏮", 40.0, text(), false, a).clicked() {
                        self.prev();
                    }
                    if w::play_button(ui, status == Status::Playing, status == Status::Loading, self.bass, a, b).clicked() {
                        self.toggle_play();
                    }
                    if w::icon_button(ui, "⏭", 40.0, text(), false, a).clicked() {
                        self.next(false);
                    }
                    let (rep_icon, rep_on) = match self.settings.repeat {
                        Repeat::Off => ("🔁", false),
                        Repeat::All => ("🔁", true),
                        Repeat::One => ("🔂", true),
                    };
                    if w::icon_button(ui, rep_icon, 36.0, muted(), rep_on, a).on_hover_text("Repeat").clicked() {
                        self.settings.repeat = match self.settings.repeat {
                            Repeat::Off => Repeat::All,
                            Repeat::All => Repeat::One,
                            Repeat::One => Repeat::Off,
                        };
                    }
                });
                ui.horizontal(|ui| {
                    let shown = self.seek_drag.unwrap_or(pos);
                    ui.label(RichText::new(fmt_time(shown)).size(12.0).color(muted()));
                    let max = if dur > 0.0 { dur } else { pos.max(1.0) };
                    let bw = (ui.available_width() - 48.0).max(80.0);
                    match w::seek_bar(ui, shown, max, bw, self.current.is_some() && status != Status::Loading, a, b) {
                        Seek::Preview(v) => self.seek_drag = Some(v),
                        Seek::Commit(v) => {
                            self.player.seek(v);
                            self.seek_drag = None;
                        }
                        Seek::None => {}
                    }
                    ui.label(RichText::new(fmt_time(dur)).size(12.0).color(muted()));
                });
            });

            // ---- Volume & panels (right)
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                let fx_on = self.settings.show_side && self.side_tab == SideTab::Effects;
                if w::icon_button(ui, "🎛", 36.0, muted(), fx_on, a).on_hover_text("Audio editor").clicked() {
                    self.settings.show_side = !fx_on;
                    self.side_tab = SideTab::Effects;
                }
                let ly_on = self.settings.show_side && self.side_tab == SideTab::Lyrics;
                if w::icon_button(ui, "🎤", 36.0, muted(), ly_on, a).on_hover_text("Lyrics").clicked() {
                    self.settings.show_side = !ly_on;
                    self.side_tab = SideTab::Lyrics;
                }
                let bass_on = self.settings.audio.bass_boost > 0.0;
                if w::icon_button(ui, "B", 36.0, muted(), bass_on, a).on_hover_text("Bass boost (Ctrl+B)").clicked() {
                    self.toggle_bass();
                }
                ui.add_space(6.0);
                let vol = self.settings.volume;
                let boosted = vol > 1.0;
                let pct_col = if boosted { mix(Color32::from_rgb(0xFF, 0xB0, 0x40), Color32::from_rgb(0xFF, 0x4D, 0x5E), (vol - 1.0) / 3.0) } else { muted() };
                ui.label(RichText::new(format!("{:.0}%", vol * 100.0)).size(12.5).color(pct_col).strong())
                    .on_hover_text("Volume up to 400%. Above 100% a limiter keeps it from clipping. Scroll to adjust, Ctrl+↑/↓.");
                let hot = if boosted { mix(b, Color32::from_rgb(0xFF, 0x4D, 0x5E), (vol - 1.0) / 3.0) } else { b };
                if w::fancy_slider_marked(ui, &mut self.settings.volume, 0.0..=crate::dsp::MAX_VOLUME, 150.0, 6.0, a, hot, Some(1.0)) {
                    // Snap to 100% when passing close to it.
                    if (self.settings.volume - 1.0).abs() < 0.04 {
                        self.settings.volume = 1.0;
                    }
                    self.player.set_volume(self.settings.volume);
                    if self.settings.muted {
                        self.settings.muted = false;
                        self.player.shared.muted.store(false, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                let vi = if self.settings.muted || self.settings.volume == 0.0 { "🔇" } else if self.settings.volume < 0.5 { "🔉" } else { "🔊" };
                if w::icon_button(ui, vi, 34.0, muted(), false, a).clicked() {
                    self.settings.muted = !self.settings.muted;
                    self.player.shared.muted.store(self.settings.muted, std::sync::atomic::Ordering::Relaxed);
                }
            });
        });
    }

    fn toggle_bass(&mut self) {
        let a = &mut self.settings.audio;
        if a.bass_boost > 0.0 {
            self.last_bass = a.bass_boost;
            a.bass_boost = 0.0;
        } else {
            a.bass_boost = if self.last_bass > 0.0 { self.last_bass } else { 50.0 };
        }
        let msg = if a.bass_boost > 0.0 { format!("Bass boost on ({:.0}%)", a.bass_boost) } else { "Bass boost off".into() };
        self.settings.active_preset = None;
        self.apply_audio();
        self.toast(msg);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        if self.editor.is_some() {
            return; // the clip editor owns the keyboard while open
        }
        let (vol_up, vol_down) = ctx.input(|i| (i.modifiers.command && i.key_pressed(egui::Key::ArrowUp), i.modifiers.command && i.key_pressed(egui::Key::ArrowDown)));
        if vol_up || vol_down {
            let v = (self.settings.volume + if vol_up { 0.1 } else { -0.1 }).clamp(0.0, crate::dsp::MAX_VOLUME);
            self.settings.volume = (v * 10.0).round() / 10.0;
            self.player.set_volume(self.settings.volume);
            self.toast(format!("Volume {:.0}%", self.settings.volume * 100.0));
        }
        let (space, next, prev, find, bass) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Space),
                i.modifiers.command && i.key_pressed(egui::Key::ArrowRight),
                i.modifiers.command && i.key_pressed(egui::Key::ArrowLeft),
                i.modifiers.command && i.key_pressed(egui::Key::F),
                i.modifiers.command && i.key_pressed(egui::Key::B),
            )
        });
        if space {
            self.toggle_play();
        }
        if next {
            self.next(false);
        }
        if prev {
            self.prev();
        }
        if find {
            self.view = View::Search;
        }
        if bass {
            self.toggle_bass();
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::T)) {
            let next = crate::themes::next(&self.settings.theme);
            self.apply_theme(next.id);
            self.toast(format!("Theme: {}", next.name));
        }
    }

    fn refresh_tools_later(&self) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(8));
            crate::tools::forget_tools();
            let _ = tx.send(Bg::Toast("Tool check refreshed".into()));
            ctx.request_repaint();
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.update_presence();
        self.shortcuts(ctx);
        self.animate_theme(ctx);
        self.paint_background(ctx);
        let (a, b) = (self.a(), self.b());

        egui::TopBottomPanel::bottom("player")
            .exact_height(96.0)
            .frame(egui::Frame::default().fill(w::panel(200)).inner_margin(egui::Margin::symmetric(14, 8)))
            .show(ctx, |ui| self.player_bar(ui));

        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(228.0)
            .frame(egui::Frame::default().fill(w::panel(150)).inner_margin(egui::Margin { left: 12, right: 12, top: 6, bottom: 10 }))
            .show(ctx, |ui| self.sidebar(ui));

        if self.settings.show_side {
            egui::SidePanel::right("side")
                .resizable(true)
                .default_width(380.0)
                .min_width(330.0)
                .max_width(560.0)
                .frame(egui::Frame::default().fill(w::panel(165)).inner_margin(14.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if w::chip(ui, "🎛  Audio editor", self.side_tab == SideTab::Effects, a).clicked() {
                            self.side_tab = SideTab::Effects;
                        }
                        if w::chip(ui, "🎤  Lyrics", self.side_tab == SideTab::Lyrics, a).clicked() {
                            self.side_tab = SideTab::Lyrics;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if w::icon_button(ui, "✕", 28.0, muted(), false, a).clicked() {
                                self.settings.show_side = false;
                            }
                        });
                    });
                    ui.add_space(8.0);
                    self.viz.show(ui, 54.0, a, b, false);
                    ui.add_space(8.0);
                    match self.side_tab {
                        SideTab::Effects => {
                            egui::ScrollArea::vertical().id_salt("fx").auto_shrink([false, false]).show(ui, |ui| self.effects_panel(ui));
                        }
                        SideTab::Lyrics => self.lyrics_panel(ui),
                    }
                });
        }

        egui::CentralPanel::default().frame(egui::Frame::default().inner_margin(egui::Margin { left: 26, right: 26, top: 18, bottom: 8 })).show(ctx, |ui| match self.view {
            View::NowPlaying => self.view_now_playing(ui),
            View::Search => self.view_search(ui),
            View::Library => self.view_library(ui),
            View::Favorites => self.view_simple(ui, ListKind::Favorites),
            View::History => self.view_simple(ui, ListKind::History),
            View::Queue => self.view_simple(ui, ListKind::Queue),
            View::Playlist(i) => self.view_simple(ui, ListKind::Playlist(i)),
            View::Downloads => self.view_downloads(ui),
            View::Settings => self.view_settings(ui),
        });

        self.clip_editor_window(ctx);

        // Toasts.
        self.toasts.retain(|(_, t)| t.elapsed() < Duration::from_secs(5));
        if !self.toasts.is_empty() {
            egui::Area::new(egui::Id::new("toasts")).anchor(Align2::RIGHT_BOTTOM, vec2(-18.0, -112.0)).show(ctx, |ui| {
                for (msg, at) in &self.toasts {
                    let fade = (1.0 - (at.elapsed().as_secs_f32() - 4.4).max(0.0) / 0.6).clamp(0.0, 1.0);
                    let slide = (at.elapsed().as_secs_f32() / 0.18).min(1.0);
                    ui.add_space((1.0 - slide) * 12.0);
                    egui::Frame::default()
                        .fill(alpha(mix(w::bg(), ink(), 0.07), (235.0 * fade) as u8))
                        .stroke(Stroke::new(1.0_f32, alpha(a, (90.0 * fade) as u8)))
                        .corner_radius(14.0)
                        .inner_margin(egui::Margin { left: 18, right: 16, top: 11, bottom: 11 })
                        .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: alpha(Color32::BLACK, (120.0 * fade) as u8) })
                        .show(ui, |ui| {
                            ui.set_max_width(380.0);
                            let r = ui.max_rect();
                            ui.painter().rect_filled(Rect::from_min_size(r.left_top() + vec2(-10.0, 0.0), vec2(3.0, r.height())), 1.5, alpha(a, (255.0 * fade) as u8));
                            ui.label(RichText::new(msg).color(alpha(text(), (255.0 * fade) as u8)));
                        });
                    ui.add_space(8.0);
                }
            });
        }

        let st = self.player.status();
        if st == Status::Playing || st == Status::Loading || self.downloads.active_count() > 0 || !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.settings.animated_bg {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.save_now();
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(30)
    }
}
