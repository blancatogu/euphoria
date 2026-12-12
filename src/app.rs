//! App state and behaviour. The look lives in `app/ui.rs`.

mod ui;

use crate::downloader::{DownloadConfig, DownloadManager, Format, JobState};
use crate::library::{scan_folder, Library, Playlist, Track};
use crate::lyrics::Lyrics;
use crate::player::{PlaySource, Player, Status};
use crate::palette;
use crate::presets::{builtin_presets, AudioSettings, Preset, EQ_BAND_FREQS};
use crate::tools::Platform;
use crate::util::{fmt_bytes, fmt_time, load_json, now_millis, save_json};
use crate::visualizer::Visualizer;
use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui::{self, Color32, RichText, Vec2};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};


#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub audio: AudioSettings,
    pub active_preset: Option<String>,
    pub custom_presets: Vec<Preset>,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub platform: Platform,
    pub download: DownloadConfig,
    pub online_lyrics: bool,
    pub lyrics_offset: f64,
    pub show_side: bool,
    pub resume: Option<(Track, f64)>,
    pub dynamic_color: bool,
    pub animated_bg: bool,
    pub vinyl: bool,
    /// Theme id (see themes.rs).
    pub theme: String,
    /// Output device name; None follows the system default.
    pub output_device: Option<String>,
    pub discord_rpc: bool,
    pub discord_client_id: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            audio: AudioSettings::default(),
            active_preset: Some("p_default".into()),
            custom_presets: Vec::new(),
            volume: 0.8,
            muted: false,
            shuffle: false,
            repeat: Repeat::Off,
            platform: Platform::YouTubeMusic,
            download: DownloadConfig::default(),
            online_lyrics: true,
            lyrics_offset: 0.0,
            show_side: true,
            resume: None,
            dynamic_color: true,
            animated_bg: true,
            vinyl: false,
            theme: "euphoria".into(),
            output_device: None,
            discord_rpc: false,
            discord_client_id: String::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    NowPlaying,
    Search,
    Library,
    Favorites,
    Playlist(usize),
    History,
    Queue,
    Downloads,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SideTab {
    Effects,
    Lyrics,
}

/// What a track row asked for; applied after drawing to keep borrows simple.
enum RowAction {
    Play(usize),
    Enqueue(Track),
    PlayNext(Track),
    Download(Track),
    Favorite(Track),
    AddToPlaylist(usize, Track),
    RemoveFromList(usize),
    ShowInFolder(Track),
    CutPart(Track),
}

#[derive(Clone, Copy, PartialEq)]
enum ListKind {
    Search,
    Library,
    Favorites,
    Playlist(usize),
    History,
    Queue,
}

enum Bg {
    Search(u64, Result<Vec<Track>, String>),
    Import(Result<Imported, String>),
    ImportProgress(usize, usize),
    Synced(usize, Result<Imported, String>),
    DownloadList(Result<Imported, String>),
    Scan(Vec<Track>, bool),
    Lyrics(String, Option<Lyrics>),
    Tools(String),
    Toast(String),
    Palette(String, Option<(Color32, Color32)>),
    Cover(String, Option<String>),
    EditorLoaded(std::path::PathBuf, Result<crate::highlight::Clip, String>),
    ClipSaved(Result<SavedClip, String>),
}

/// What the clip editor produced.
pub struct SavedClip {
    job: Option<u64>,
    original: std::path::PathBuf,
    clip_file: std::path::PathBuf,
    clip: crate::highlight::Clip,
    kept_full: bool,
    source: Track,
}

#[derive(Clone, Copy, PartialEq)]
pub enum EdDrag {
    Start,
    End,
    /// Moving the whole selection; offset from its start to the grab point.
    Band(f64),
}

/// The clip editor ("pick your part").
pub struct ClipEditor {
    pub path: std::path::PathBuf,
    pub track: Track,
    pub job: Option<u64>,
    pub envelope: Vec<f32>,
    pub total: f64,
    pub start: f64,
    pub end: f64,
    pub keep_full: bool,
    pub loading: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub drag: Option<EdDrag>,
}

pub struct App {
    player: Player,
    settings: Settings,
    library: Library,
    downloads: DownloadManager,
    viz: Visualizer,

    view: View,
    side_tab: SideTab,
    query: String,
    results: Vec<Track>,
    searching: bool,
    search_gen: u64,
    filter: String,

    queue: Vec<Track>,
    queue_idx: usize,
    current: Option<Track>,
    token: u64,
    ended_handled: bool,
    seek_drag: Option<f64>,
    rng: u64,

    lyrics: Option<Lyrics>,
    lyrics_for: String,
    lyrics_loading: bool,
    last_lyric_line: Option<usize>,

    preset_name: String,
    new_playlist: String,
    import_url: String,
    importing: bool,
    dl_url: String,
    scanning: bool,
    tools_info: String,

    toasts: Vec<(String, Instant)>,
    tx: Sender<Bg>,
    rx: Receiver<Bg>,
    ctx: egui::Context,
    last_save: Instant,

    accent: Color32,
    accent2: Color32,
    target_accent: (Color32, Color32),
    styled_accent: Color32,
    palette_for: String,
    bass: f32,
    last_bass: f32,
    vinyl_angle: f32,
    devices: Vec<String>,
    import_progress: Option<(usize, usize)>,
    editor: Option<ClipEditor>,
    /// Songs waiting for the clip editor (several best-part downloads finishing).
    pick_queue: std::collections::VecDeque<(std::path::PathBuf, Track, Option<u64>)>,
    /// While previewing a selection: stop playback here.
    preview_end: Option<f64>,
    discord: crate::discord::Discord,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        ui::setup_fonts(&cc.egui_ctx);

        let mut settings: Settings = load_json("settings.json");
        settings.audio.sanitize();
        let library = Library::load();
        let player = Player::new(cc.egui_ctx.clone(), settings.output_device.as_deref());
        player.set_settings(&settings.audio);
        player.set_volume(settings.volume);
        player.shared.muted.store(settings.muted, std::sync::atomic::Ordering::Relaxed);
        let downloads = DownloadManager::new(settings.download.clone(), cc.egui_ctx.clone());
        let (tx, rx) = unbounded();

        let mut app = Self {
            player,
            settings,
            library,
            downloads,
            viz: Visualizer::new(),
            view: View::Search,
            side_tab: SideTab::Effects,
            query: String::new(),
            results: Vec::new(),
            searching: false,
            search_gen: 0,
            filter: String::new(),
            queue: Vec::new(),
            queue_idx: 0,
            current: None,
            token: 0,
            ended_handled: true,
            seek_drag: None,
            rng: now_millis() | 1,
            lyrics: None,
            lyrics_for: String::new(),
            lyrics_loading: false,
            last_lyric_line: None,
            preset_name: String::new(),
            new_playlist: String::new(),
            import_url: String::new(),
            importing: false,
            dl_url: String::new(),
            scanning: false,
            tools_info: "Checking tools…".into(),
            toasts: Vec::new(),
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            last_save: Instant::now(),
            accent: palette::DEFAULT_ACCENT.0,
            accent2: palette::DEFAULT_ACCENT.1,
            target_accent: palette::DEFAULT_ACCENT,
            styled_accent: Color32::TRANSPARENT,
            palette_for: String::new(),
            bass: 0.0,
            last_bass: 0.0,
            vinyl_angle: 0.0,
            devices: Vec::new(),
            import_progress: None,
            editor: None,
            pick_queue: Default::default(),
            preview_end: None,
            discord: crate::discord::Discord::new(),
        };
        app.discord.configure(app.settings.discord_rpc, &app.settings.discord_client_id);
        let theme = app.settings.theme.clone();
        app.apply_theme(&theme);
        app.refresh_tools();
        if let Some((t, pos)) = app.settings.resume.clone() {
            app.queue = vec![t];
            app.queue_idx = 0;
            app.start_current(pos, false);
        }
        if app.library.tracks.is_empty() && app.library.favorites.is_empty() {
            app.view = View::Search;
        } else {
            app.view = View::Library;
        }
        app
    }

    // ------------------------------------------------------------ helpers

    fn toast(&mut self, msg: impl Into<String>) {
        self.toasts.push((msg.into(), Instant::now()));
    }

    fn spawn(&self, f: impl FnOnce() -> Bg + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    fn refresh_tools(&self) {
        self.spawn(|| {
            crate::tools::forget_tools();
            let yt = match crate::tools::find_tool("yt-dlp") {
                Some(p) => format!("yt-dlp {} ✔", crate::tools::tool_version(&p, "--version").unwrap_or_default()),
                None => "yt-dlp missing ✖".into(),
            };
            let ff = match crate::tools::ffmpeg() {
                Some(p) => {
                    let v = crate::tools::tool_version(&p, "-version").unwrap_or_default();
                    let v = v.split_whitespace().nth(2).unwrap_or("").to_string();
                    format!("ffmpeg {v} ✔")
                }
                None => "ffmpeg missing ✖ (needed for streaming, conversion and cover art)".into(),
            };
            Bg::Tools(format!("{yt}   ·   {ff}"))
        });
    }

    fn save_now(&mut self) {
        self.settings.download = self.downloads.config.lock().clone();
        self.settings.resume = self.current.clone().map(|t| (t, self.player.position()));
        save_json("settings.json", &self.settings);
        self.library.save();
        self.last_save = Instant::now();
    }

    fn all_presets(&self) -> Vec<Preset> {
        let mut v = builtin_presets();
        v.extend(self.settings.custom_presets.iter().cloned());
        v
    }

    fn apply_audio(&mut self) {
        self.settings.audio.sanitize();
        self.player.set_settings(&self.settings.audio);
    }

    fn rand(&mut self, n: usize) -> usize {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % n.max(1) as u64) as usize
    }

    // ----------------------------------------------------------- playback

    fn play_list(&mut self, list: Vec<Track>, idx: usize) {
        if list.is_empty() {
            return;
        }
        self.queue = list;
        self.queue_idx = idx.min(self.queue.len() - 1);
        self.start_current(0.0, true);
    }

    fn start_current(&mut self, start: f64, autoplay: bool) {
        let Some(t) = self.queue.get(self.queue_idx).cloned() else { return };
        let src = if let Some(p) = self.library.local_file_for(&t) {
            PlaySource::File(p)
        } else if let Some(url) = t.url.clone() {
            PlaySource::Remote { page_url: url, id: t.id.clone() }
        } else {
            self.toast(format!("“{}” is missing on disk", t.title));
            return;
        };
        self.token = self.player.load(src, t.duration, start, autoplay);
        self.ended_handled = false;
        if autoplay {
            self.library.push_history(&t);
        }
        self.current = Some(t.clone());
        self.load_lyrics(&t);
        self.update_palette(&t);
        if t.thumbnail.is_none() {
            if let Some(p) = self.library.local_file_for(&t) {
                let id = t.id.clone();
                self.spawn(move || Bg::Cover(id, crate::library::read_tags(&p).cover.map(|c| format!("file://{}", c.display()))));
            }
        }
    }

    /// Import any link (Spotify, YouTube, YouTube Music, SoundCloud…) in the background.
    /// `make` turns the result into the message to deliver.
    fn start_import(&mut self, url: String, make: impl FnOnce(Result<Imported, String>) -> Bg + Send + 'static) {
        self.import_progress = Some((0, 0));
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let ptx = tx.clone();
            let pctx = ctx.clone();
            let res = import_any(&url, move |d, n| {
                let _ = ptx.send(Bg::ImportProgress(d, n));
                pctx.request_repaint();
            });
            let _ = tx.send(make(res.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    /// Keep Discord's "Listening to" status in step with playback.
    fn update_presence(&mut self) {
        if !self.settings.discord_rpc {
            return;
        }
        let st = self.player.status();
        let p = self.current.as_ref().filter(|_| matches!(st, Status::Playing | Status::Paused | Status::Loading)).map(|t| {
            let tempo = self.settings.audio.tempo().max(0.1);
            let now = crate::util::now_millis() as i64;
            let start = now - (self.player.position() / tempo * 1000.0) as i64;
            let url = t.url.clone().or_else(|| self.library.downloaded.iter().find(|(_, p)| Some(*p) == t.path.as_ref()).map(|(id, _)| id.clone()).and_then(|id| id.strip_prefix("yt:").map(|v| format!("https://music.youtube.com/watch?v={v}"))));
            let source = match t.platform.as_str() {
                "soundcloud" => "SoundCloud",
                "local" => "Local file",
                _ if url.as_deref().is_some_and(|u| u.contains("music.youtube")) => "YouTube Music",
                _ => "YouTube",
            };
            crate::discord::Presence {
                title: t.title.clone(),
                artist: t.artist.clone(),
                album: t.album.clone(),
                url,
                image: t.thumbnail.clone(),
                playing: st != Status::Paused,
                start_ms: start,
                end_ms: (t.duration > 0.0).then(|| start + (t.duration / tempo * 1000.0) as i64),
                source: source.into(),
            }
        });
        self.discord.set(p);
    }

    /// Open the clip editor on a local file (or queue it if one is open).
    fn open_editor(&mut self, path: std::path::PathBuf, track: Track, job: Option<u64>) {
        if self.editor.is_some() {
            if !self.pick_queue.iter().any(|(p, _, _)| *p == path) {
                self.pick_queue.push_back((path, track, job));
            }
            return;
        }
        let Some(ff) = crate::tools::ffmpeg() else {
            self.toast("The clip editor needs ffmpeg (winget install Gyan.FFmpeg)");
            return;
        };
        let secs = self.downloads.config.lock().clip_secs as f64;
        self.editor = Some(ClipEditor {
            path: path.clone(),
            track,
            job,
            envelope: Vec::new(),
            total: 0.0,
            start: 0.0,
            end: secs,
            keep_full: false,
            loading: true,
            saving: false,
            error: None,
            drag: None,
        });
        self.spawn(move || {
            let r = crate::highlight::analyze(&ff, &path, secs, 900).map_err(|e| format!("{e:#}"));
            Bg::EditorLoaded(path, r)
        });
    }

    fn close_editor(&mut self) {
        if self.preview_end.take().is_some() {
            self.player.pause();
        }
        self.editor = None;
        if let Some((p, t, j)) = self.pick_queue.pop_front() {
            self.open_editor(p, t, j);
        }
    }

    /// Play `start..end` of the editor's file, stopping at `end`.
    fn preview_selection(&mut self, from: f64) {
        let Some(ed) = self.editor.as_ref() else { return };
        let (path, total, end) = (ed.path.clone(), ed.total, ed.end);
        let mut t = ed.track.clone();
        t.path = Some(path.clone());
        self.token = self.player.load(PlaySource::File(path), total, from.max(0.0), true);
        self.ended_handled = false;
        self.current = Some(t);
        self.preview_end = Some(end);
    }

    fn save_clip(&mut self) {
        let Some(ed) = self.editor.as_mut() else { return };
        let Some(ff) = crate::tools::ffmpeg() else { return };
        ed.saving = true;
        ed.error = None;
        let clip = crate::highlight::Clip { start: ed.start, end: ed.end, total: ed.total, envelope: ed.envelope.iter().step_by(5).copied().collect(), method: "picked by you" };
        let (path, keep, job, source) = (ed.path.clone(), ed.keep_full, ed.job, ed.track.clone());
        // Release the file before cutting (it may be the one previewing).
        if self.preview_end.take().is_some() || self.current.as_ref().and_then(|c| c.path.as_ref()) == Some(&path) {
            self.player.pause();
        }
        self.spawn(move || {
            Bg::ClipSaved(
                crate::highlight::cut(&ff, &path, &clip, keep)
                    .map(|clip_file| SavedClip { job, original: path, clip_file, clip, kept_full: keep, source })
                    .map_err(|e| format!("{e:#}")),
            )
        });
    }

    fn finish_clip(&mut self, s: SavedClip) {
        let mut t = Track::from_file(&s.clip_file);
        t.title = format!("{} (best part)", s.source.title.trim_end_matches(" (best part)"));
        t.artist = s.source.artist.clone();
        t.album = s.source.album.clone();
        t.duration = s.clip.end - s.clip.start;
        if t.thumbnail.is_none() {
            t.thumbnail = s.source.thumbnail.clone();
        }
        if !s.kept_full {
            let gone = Some(&s.original);
            self.library.tracks.retain(|x| x.path.as_ref() != gone);
            self.library.downloaded.retain(|_, p| *p != s.original);
        }
        if let Some(j) = s.job {
            self.downloads.attach_clip(j, s.clip.clone(), s.clip_file.clone(), s.kept_full);
        }
        self.library.add_local(t.clone());
        self.library.save();
        self.toast(format!("Saved “{}” ({:.1}s)", t.title, t.duration));
        self.close_editor();
    }

    /// Reopen audio on another device and carry on where we were.
    fn switch_output(&mut self, device: Option<String>) {
        let was_playing = self.player.status() == Status::Playing;
        let pos = self.player.position();
        self.settings.output_device = device.clone();
        let player = Player::new(self.ctx.clone(), device.as_deref());
        player.set_settings(&self.settings.audio);
        player.set_volume(self.settings.volume);
        player.shared.muted.store(self.settings.muted, std::sync::atomic::Ordering::Relaxed);
        let name = player.device_name.clone();
        let sr = player.shared.out_sr;
        self.player = player; // drops the old stream and stops its producer thread
        if self.current.is_some() {
            self.start_current(pos, was_playing);
        }
        self.toast(format!("Output: {name} @ {} kHz", sr as f32 / 1000.0));
    }

    fn theme(&self) -> crate::themes::Theme {
        crate::themes::get(&self.settings.theme)
    }

    /// Switch theme live: base colours, egui's light/dark style, and the accent.
    fn apply_theme(&mut self, id: &str) {
        let t = crate::themes::get(id);
        self.settings.theme = t.id.to_string();
        crate::widgets::set_ink(t.ink);
        ui::apply_visuals(&self.ctx, &t.ink);
        self.styled_accent = Color32::TRANSPARENT; // force selection colours to refresh
        self.palette_for.clear();
        match self.current.clone() {
            Some(c) => self.update_palette(&c),
            None => self.target_accent = t.accent,
        }
    }

    /// Re-derive the accent colours for `t` (from its cover when possible).
    fn update_palette(&mut self, t: &Track) {
        if !self.settings.dynamic_color {
            self.target_accent = self.theme().accent;
            self.palette_for.clear();
            return;
        }
        let key = t.thumbnail.clone().unwrap_or_else(|| format!("seed:{}", t.artist));
        if self.palette_for == key {
            return;
        }
        self.palette_for = key.clone();
        match t.thumbnail.clone() {
            Some(uri) => self.spawn(move || Bg::Palette(key, palette::for_uri(&uri))),
            None => self.target_accent = crate::themes::fit_accent(palette::from_seed(&t.artist), &self.theme().ink),
        }
    }

    fn load_lyrics(&mut self, t: &Track) {
        if self.lyrics_for == t.id {
            return;
        }
        self.lyrics_for = t.id.clone();
        self.lyrics = None;
        self.lyrics_loading = true;
        self.last_lyric_line = None;
        let (t, online) = (t.clone(), self.settings.online_lyrics);
        self.spawn(move || Bg::Lyrics(t.id.clone(), crate::lyrics::find(&t, online)));
    }

    fn next(&mut self, auto: bool) {
        if self.queue.is_empty() {
            return;
        }
        if auto && self.settings.repeat == Repeat::One {
            self.start_current(0.0, true);
            return;
        }
        if self.settings.shuffle && self.queue.len() > 1 {
            let mut i = self.rand(self.queue.len());
            if i == self.queue_idx {
                i = (i + 1) % self.queue.len();
            }
            self.queue_idx = i;
        } else if self.queue_idx + 1 < self.queue.len() {
            self.queue_idx += 1;
        } else if self.settings.repeat == Repeat::All || !auto {
            self.queue_idx = 0;
        } else {
            return;
        }
        self.start_current(0.0, true);
    }

    fn prev(&mut self) {
        if self.player.position() > 3.0 || self.queue_idx == 0 {
            self.player.seek(0.0);
        } else {
            self.queue_idx -= 1;
            self.start_current(0.0, true);
        }
    }

    fn toggle_play(&mut self) {
        match self.player.status() {
            Status::Playing => self.player.pause(),
            Status::Paused | Status::Ended => self.player.play(),
            Status::Idle | Status::Error => {
                if self.current.is_some() {
                    self.start_current(0.0, true);
                }
            }
            Status::Loading => {}
        }
    }

    fn download_track(&mut self, t: &Track) {
        if self.library.local_file_for(t).is_some() && t.url.is_none() {
            self.toast("That track is already a local file");
            return;
        }
        if self.library.downloaded.contains_key(&t.id) {
            self.toast(format!("Already downloaded: {}", t.title));
            return;
        }
        match &t.url {
            Some(u) => {
                if self.downloads.enqueue(u, Some(t.clone())) {
                    self.toast(format!("Downloading “{}”", t.title));
                }
            }
            None => self.toast("Nothing to download"),
        }
    }

    // ------------------------------------------------------- background

    fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Bg::Search(gen, res) if gen == self.search_gen => {
                    self.searching = false;
                    match res {
                        Ok(r) => {
                            if r.is_empty() {
                                self.toast("No results");
                            }
                            self.results = r;
                        }
                        Err(e) => self.toast(format!("Search failed: {e}")),
                    }
                }
                Bg::Search(..) => {}
                Bg::ImportProgress(d, n) => self.import_progress = Some((d, n)),
                Bg::Synced(i, res) => {
                    self.importing = false;
                    self.import_progress = None;
                    match res {
                        Ok(imp) => {
                            if let Some(p) = self.library.playlists.get_mut(i) {
                                let mut added = 0;
                                for t in imp.tracks {
                                    if !p.tracks.iter().any(|x| x.id == t.id) {
                                        p.tracks.push(t);
                                        added += 1;
                                    }
                                }
                                let name = p.name.clone();
                                self.library.save();
                                self.toast(format!("Synced “{name}”: {added} new track(s)"));
                            }
                        }
                        Err(e) => self.toast(format!("Sync failed: {e}")),
                    }
                }
                Bg::DownloadList(res) => {
                    self.import_progress = None;
                    match res {
                        Ok(imp) => {
                            let n = imp.tracks.len();
                            for t in &imp.tracks {
                                self.download_track(t);
                            }
                            self.toasts.retain(|(m, _)| !m.starts_with("Downloading “"));
                            self.toast(format!("Queued {n} tracks from “{}”{}", imp.name, if imp.missing.is_empty() { String::new() } else { format!(" ({} not found on YouTube)", imp.missing.len()) }));
                        }
                        Err(e) => self.toast(format!("Couldn't read that link: {e}")),
                    }
                }
                Bg::Import(res) => {
                    self.importing = false;
                    self.import_progress = None;
                    match res {
                        Ok(Imported { name: title, tracks, missing }) => {
                            let n = tracks.len();
                            if !missing.is_empty() {
                                let preview: Vec<&str> = missing.iter().take(3).map(|s| s.as_str()).collect();
                                self.toast(format!("{} song(s) had no match on YouTube Music: {}{}", missing.len(), preview.join("; "), if missing.len() > 3 { "…" } else { "" }));
                            }
                            let name = if title.is_empty() { "Imported playlist".to_string() } else { title };
                            self.library.playlists.push(Playlist {
                                id: format!("pl_{}", now_millis()),
                                name: name.clone(),
                                tracks,
                                source: Some(self.import_url.trim().to_string()),
                            });
                            self.library.save();
                            self.view = View::Playlist(self.library.playlists.len() - 1);
                            self.import_url.clear();
                            self.toast(format!("Imported “{name}” ({n} tracks)"));
                        }
                        Err(e) => self.toast(format!("Import failed: {e}")),
                    }
                }
                Bg::Scan(tracks, done) => {
                    let mut added = 0;
                    for t in tracks {
                        if self.library.add_local(t) {
                            added += 1;
                        }
                    }
                    if done {
                        self.scanning = false;
                        self.library.save();
                        self.toast(format!("Library scan finished (+{added})"));
                    }
                }
                Bg::Lyrics(id, l) => {
                    if id == self.lyrics_for {
                        self.lyrics = l;
                        self.lyrics_loading = false;
                    }
                }
                Bg::Tools(s) => self.tools_info = s,
                Bg::Toast(s) => self.toast(s),
                Bg::Palette(key, pal) => {
                    if key == self.palette_for {
                        let th = self.theme();
                        self.target_accent = pal.map(|p| crate::themes::fit_accent(p, &th.ink)).unwrap_or(th.accent);
                    }
                }
                Bg::Cover(id, Some(uri)) => {
                    let set = |t: &mut Track| {
                        if t.id == id {
                            t.thumbnail = Some(uri.clone());
                        }
                    };
                    self.queue.iter_mut().for_each(set);
                    self.library.tracks.iter_mut().for_each(set);
                    self.library.favorites.iter_mut().for_each(set);
                    self.library.history.iter_mut().for_each(set);
                    self.library.playlists.iter_mut().for_each(|p| p.tracks.iter_mut().for_each(set));
                    if let Some(c) = self.current.as_mut() {
                        set(c);
                    }
                    if let Some(c) = self.current.clone() {
                        self.update_palette(&c);
                    }
                    self.library.save();
                }
                Bg::Cover(..) => {}
                Bg::EditorLoaded(path, res) => {
                    if let Some(ed) = self.editor.as_mut().filter(|e| e.path == path) {
                        ed.loading = false;
                        match res {
                            Ok(c) => {
                                ed.envelope = c.envelope;
                                ed.total = c.total;
                                ed.start = c.start;
                                ed.end = c.end;
                            }
                            Err(e) => ed.error = Some(e),
                        }
                    }
                }
                Bg::ClipSaved(res) => match res {
                    Ok(saved) => self.finish_clip(saved),
                    Err(e) => {
                        if let Some(ed) = self.editor.as_mut() {
                            ed.saving = false;
                            ed.error = Some(e);
                        }
                    }
                },
            }
        }

        let mut changed = false;
        while let Ok(fin) = self.downloads.finished.try_recv() {
            if let (Some(r), Some(p)) = (&fin.remote, &fin.local.path) {
                self.library.downloaded.insert(r.id.clone(), p.clone());
            }
            if fin.pick_part {
                if let Some(p) = fin.local.path.clone() {
                    self.open_editor(p, fin.local.clone(), Some(fin.job));
                }
            }
            self.library.add_local(fin.local);
            changed = true;
        }
        if changed {
            self.library.save();
        }

        if let Some(e) = self.player.take_error() {
            self.toast(e);
        }
        if let Some(end) = self.preview_end {
            // Follow the editor's end handle if it moves while previewing.
            let end = self.editor.as_ref().map(|e| e.end).unwrap_or(end);
            self.preview_end = Some(end);
            let st = self.player.status();
            if st == Status::Playing && self.player.position() >= end {
                self.player.pause();
                self.preview_end = None;
            } else if matches!(st, Status::Paused | Status::Ended | Status::Error) {
                self.preview_end = None;
            }
        }
        if self.player.shared.device_lost.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.toast("Output device disconnected, switching to the system default");
            let preferred = self.settings.output_device.clone();
            self.switch_output(None);
            self.settings.output_device = preferred; // try it again next launch
        }
        let st = self.player.status();
        if st == Status::Ended && !self.ended_handled && self.player.shared.token.load(std::sync::atomic::Ordering::SeqCst) == self.token {
            self.ended_handled = true;
            self.next(true);
        }
        if self.last_save.elapsed() > Duration::from_secs(20) {
            self.save_now();
        }
    }

    fn start_search(&mut self) {
        let q = self.query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.searching = true;
        self.search_gen += 1;
        let gen = self.search_gen;
        let platform = self.settings.platform;
        self.spawn(move || {
            let r = if q.starts_with("http://") || q.starts_with("https://") {
                import_any(&q, |_, _| {}).map(|i| i.tracks)
            } else {
                crate::tools::search(&q, platform, 25)
            };
            Bg::Search(gen, r.map_err(|e| format!("{e:#}")))
        });
    }

    fn scan(&mut self, dir: std::path::PathBuf) {
        if !self.library.folders.contains(&dir) {
            self.library.folders.push(dir.clone());
        }
        self.scanning = true;
        let known: std::collections::HashSet<String> = self.library.tracks.iter().map(|t| t.id.clone()).collect();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let files = scan_folder(&dir);
            let mut batch = Vec::new();
            for f in files {
                if known.contains(&format!("file:{}", f.display())) {
                    continue;
                }
                batch.push(Track::from_file(&f));
                if batch.len() >= 50 {
                    let _ = tx.send(Bg::Scan(std::mem::take(&mut batch), false));
                    ctx.request_repaint();
                }
            }
            let _ = tx.send(Bg::Scan(batch, true));
            ctx.request_repaint();
        });
    }
}

/// Result of importing a link.
pub struct Imported {
    pub name: String,
    pub tracks: Vec<Track>,
    /// Songs that couldn't be matched to something playable (Spotify imports).
    pub missing: Vec<String>,
}

/// Spotify links are matched to YouTube Music; everything else goes through yt-dlp.
pub fn import_any(url: &str, progress: impl Fn(usize, usize) + Sync) -> anyhow::Result<Imported> {
    if crate::spotify::is_spotify(url) {
        let (name, tracks, missing) = crate::spotify::import(url, progress)?;
        Ok(Imported { name, tracks, missing })
    } else {
        let (name, tracks) = crate::tools::resolve_url(url)?;
        Ok(Imported { name, tracks, missing: Vec::new() })
    }
}
