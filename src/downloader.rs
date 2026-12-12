//! Download manager.
//!
//! What it does better than the original (one background job at a time,
//! no progress, no retries, silent failures, hard 10-minute kill):
//!
//! * a real queue with configurable parallelism (default 3)
//! * live progress: percent, bytes, speed, ETA, playlist item i/n, phase
//! * resumable `.part` files and automatic retries with exponential backoff
//! * whole playlists / albums / SoundCloud sets in one job
//! * format choice (MP3, M4A, Opus, FLAC, original) at best quality
//! * embedded tags + square-cropped cover art
//! * download archive so the same track is never fetched twice
//! * the exact error from yt-dlp, plus cancel / retry / open-folder
//! * finished files are added to the library automatically

use crate::library::Track;
use crate::util::{data_dir, quiet_command};
use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Mp3,
    M4a,
    Opus,
    Flac,
    Original,
}

impl Format {
    pub const ALL: [Format; 5] = [Format::Mp3, Format::M4a, Format::Opus, Format::Flac, Format::Original];
    pub fn label(self) -> &'static str {
        match self {
            Format::Mp3 => "MP3 (best VBR)",
            Format::M4a => "M4A / AAC",
            Format::Opus => "Opus",
            Format::Flac => "FLAC",
            Format::Original => "Original (no re-encode)",
        }
    }
    fn arg(self) -> &'static str {
        match self {
            Format::Mp3 => "mp3",
            Format::M4a => "m4a",
            Format::Opus => "opus",
            Format::Flac => "flac",
            Format::Original => "best",
        }
    }
}

/// Download the whole song, or just its best part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DlMode {
    #[default]
    Full,
    BestPart,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadConfig {
    pub dir: PathBuf,
    pub format: Format,
    pub concurrency: usize,
    pub embed_art: bool,
    pub skip_archived: bool,
    pub max_retries: u32,
    /// Browser to borrow cookies from for age-restricted/members content ("" = none).
    pub cookies_browser: String,
    /// Put playlist downloads into their own sub-folder.
    pub playlist_folders: bool,
    pub mode: DlMode,
    /// Clip length for best-part downloads, seconds.
    pub clip_secs: u32,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            dir: crate::util::default_download_dir(),
            format: Format::Mp3,
            concurrency: 3,
            embed_art: true,
            skip_archived: true,
            max_retries: 3,
            cookies_browser: String::new(),
            playlist_folders: true,
            mode: DlMode::Full,
            clip_secs: 30,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum JobState {
    Queued,
    Waiting(Instant),
    Running,
    Processing,
    Done,
    AlreadyHave,
    Failed(String),
    Cancelled,
}

impl JobState {
    pub fn is_active(&self) -> bool {
        matches!(self, JobState::Queued | JobState::Waiting(_) | JobState::Running | JobState::Processing)
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub format: Format,
    pub state: JobState,
    pub progress: f32,
    pub downloaded: f64,
    pub total: f64,
    pub speed: f64,
    pub eta: Option<u64>,
    pub item: Option<(u32, u32)>,
    pub attempts: u32,
    pub files: Vec<PathBuf>,
    pub last_error: String,
    pub playlist: bool,
    /// Track metadata we already know (from search), used to tag library entries.
    pub hint: Option<Track>,
    /// Already switched to another upload once after "Video unavailable".
    pub rematched: bool,
    pub mode: DlMode,
    /// The part that was kept, for best-part downloads (drives the preview).
    pub clip: Option<crate::highlight::Clip>,
}

struct Inner {
    jobs: Vec<Job>,
    cancel: HashMap<u64, Arc<AtomicBool>>,
    children: HashMap<u64, Child>,
    next_id: u64,
}

/// A file that finished downloading.
pub struct Finished {
    /// The streaming track it came from (to remember it's available offline).
    pub remote: Option<Track>,
    pub local: Track,
    pub job: u64,
    /// The user wants to cut a part of it in the clip editor.
    pub pick_part: bool,
}

pub struct DownloadManager {
    inner: Arc<Mutex<Inner>>,
    pub config: Arc<Mutex<DownloadConfig>>,
    pub finished: Receiver<Finished>,
}

pub fn looks_like_playlist(url: &str) -> bool {
    let u = url.to_lowercase();
    (u.contains("list=") && !u.contains("list=rd")) || u.contains("/sets/") || u.contains("/playlist") || u.contains("/album/") || u.contains("browse/mpre")
}

impl DownloadManager {
    pub fn new(config: DownloadConfig, ctx: eframe::egui::Context) -> Self {
        let inner = Arc::new(Mutex::new(Inner { jobs: Vec::new(), cancel: HashMap::new(), children: HashMap::new(), next_id: 1 }));
        let config = Arc::new(Mutex::new(config));
        let (tx, rx) = unbounded();
        {
            let inner = inner.clone();
            let config = config.clone();
            std::thread::Builder::new()
                .name("euphoria-dl-dispatch".into())
                .spawn(move || dispatcher(inner, config, tx, ctx))
                .expect("spawn dispatcher");
        }
        Self { inner, config, finished: rx }
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.inner.lock().jobs.clone()
    }

    pub fn active_count(&self) -> usize {
        self.inner.lock().jobs.iter().filter(|j| j.state.is_active()).count()
    }

    /// Queue a URL. Returns false if the same URL is already queued/running.
    pub fn enqueue(&self, url: &str, hint: Option<Track>) -> bool {
        let url = url.trim().to_string();
        if url.is_empty() {
            return false;
        }
        let (format, mode) = {
            let c = self.config.lock();
            (c.format, c.mode)
        };
        let mut g = self.inner.lock();
        // Same link, or the same song from another link, already on its way: two jobs
        // writing one file is what causes "[WinError 5] Access is denied".
        let song = hint.as_ref().map(|t| t.display().to_lowercase());
        if g.jobs.iter().any(|j| j.state.is_active() && (j.url == url || (song.is_some() && j.hint.as_ref().map(|t| t.display().to_lowercase()) == song))) {
            return false;
        }
        let id = g.next_id;
        g.next_id += 1;
        let title = hint.as_ref().map(|t| t.display()).unwrap_or_else(|| url.clone());
        g.jobs.insert(
            0,
            Job {
                id,
                playlist: looks_like_playlist(&url),
                url,
                title,
                format,
                state: JobState::Queued,
                progress: 0.0,
                downloaded: 0.0,
                total: 0.0,
                speed: 0.0,
                eta: None,
                item: None,
                attempts: 0,
                files: Vec::new(),
                last_error: String::new(),
                hint,
                rematched: false,
                mode,
                clip: None,
            },
        );
        true
    }

    /// Record the clip cut from a job's song (shown in its card with a preview).
    pub fn attach_clip(&self, id: u64, clip: crate::highlight::Clip, clip_file: PathBuf, kept_full: bool) {
        if let Some(j) = self.inner.lock().jobs.iter_mut().find(|j| j.id == id) {
            if !kept_full {
                j.files.clear();
            }
            j.files.insert(0, clip_file);
            j.clip = Some(clip);
        }
    }

    pub fn cancel(&self, id: u64) {
        let mut g = self.inner.lock();
        if let Some(flag) = g.cancel.get(&id) {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(c) = g.children.get_mut(&id) {
            let _ = c.kill();
        }
        if let Some(j) = g.jobs.iter_mut().find(|j| j.id == id) {
            if matches!(j.state, JobState::Queued | JobState::Waiting(_)) {
                j.state = JobState::Cancelled;
            }
        }
    }

    pub fn retry(&self, id: u64) {
        let mut g = self.inner.lock();
        if let Some(j) = g.jobs.iter_mut().find(|j| j.id == id) {
            if !j.state.is_active() {
                j.state = JobState::Queued;
                j.attempts = 0;
                j.progress = 0.0;
                j.last_error.clear();
            }
        }
    }

    pub fn remove(&self, id: u64) {
        self.cancel(id);
        self.inner.lock().jobs.retain(|j| j.id != id);
    }

    pub fn clear_finished(&self) {
        self.inner.lock().jobs.retain(|j| j.state.is_active());
    }

    pub fn cancel_all(&self) {
        let ids: Vec<u64> = self.inner.lock().jobs.iter().filter(|j| j.state.is_active()).map(|j| j.id).collect();
        for id in ids {
            self.cancel(id);
        }
    }
}

fn dispatcher(inner: Arc<Mutex<Inner>>, config: Arc<Mutex<DownloadConfig>>, tx: Sender<Finished>, ctx: eframe::egui::Context) {
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let limit = config.lock().concurrency.clamp(1, 8);
        let mut g = inner.lock();
        let now = Instant::now();
        for j in g.jobs.iter_mut() {
            if let JobState::Waiting(at) = j.state {
                if at <= now {
                    j.state = JobState::Queued;
                }
            }
        }
        let mut running = g.jobs.iter().filter(|j| matches!(j.state, JobState::Running | JobState::Processing)).count();
        // Oldest first: jobs are stored newest-first.
        let ready: Vec<u64> = g.jobs.iter().rev().filter(|j| j.state == JobState::Queued).map(|j| j.id).collect();
        for id in ready {
            if running >= limit {
                break;
            }
            running += 1;
            let flag = Arc::new(AtomicBool::new(false));
            g.cancel.insert(id, flag.clone());
            let job = {
                let j = g.jobs.iter_mut().find(|j| j.id == id).unwrap();
                j.state = JobState::Running;
                j.attempts += 1;
                j.progress = 0.0;
                j.clone()
            };
            let (inner, cfg, tx, ctx) = (inner.clone(), config.lock().clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || run_job(job, cfg, inner, flag, tx, ctx));
        }
        drop(g);
    }
}

fn build_args(job: &Job, cfg: &DownloadConfig, ffmpeg: Option<&PathBuf>) -> Vec<String> {
    build_args_with(job, cfg, ffmpeg, crate::tools::js_runtime_args())
}

fn build_args_with(job: &Job, cfg: &DownloadConfig, ffmpeg: Option<&PathBuf>, js: Vec<String>) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut push = |s: &str| a.push(s.to_string());
    for s in [
        "--no-config",
        "--newline",
        "--progress",
        "--no-overwrites",
        "--continue",
        "--ignore-errors",
        "--windows-filenames",
        "--trim-filenames",
        "180",
        "--retries",
        "10",
        "--fragment-retries",
        "10",
        "--retry-sleep",
        "exp=1:30",
        "--concurrent-fragments",
        "4",
        "--socket-timeout",
        "20",
        // Titles with ë, ’, ® etc. must reach us as UTF-8, not the Windows code page.
        "--encoding",
        "utf-8",
    ] {
        push(s);
    }
    push(if job.playlist { "--yes-playlist" } else { "--no-playlist" });
    // "Artist - Song (Official Video)" uploads: split artist/title when the site
    // gave no real track metadata, then drop the video-ish noise.
    push("--parse-metadata");
    push("%(track&@@|)s%(title)s:^(?!@@)(?P<artist>.+?) - (?P<title>.+)$");
    push("--replace-in-metadata");
    push("title,track");
    push(r"(?i)\s*[\(\[](official[^\)\]]*|lyrics?|lyric video|audio|visuali[sz]er|hd|hq|4k|mv)[\)\]]");
    push("");

    match ffmpeg {
        Some(ff) => {
            push("-f");
            push("bestaudio/best");
            push("--ffmpeg-location");
            push(&ff.display().to_string());
            push("-x");
            push("--audio-format");
            push(job.format.arg());
            push("--audio-quality");
            push("0");
            push("--embed-metadata");
            // Use the uploader/channel as artist when the site has no artist tag.
            push("--parse-metadata");
            push("%(artist,uploader,channel)s:%(meta_artist)s");
            if cfg.embed_art && job.format != Format::Original {
                push("--embed-thumbnail");
                push("--convert-thumbnails");
                push("jpg");
                push("--ppa");
                push("ThumbnailsConvertor+FFmpeg_o:-c:v mjpeg -qmin 1 -qscale:v 2 -vf \"crop='min(iw,ih)':'min(iw,ih)'\"");
            }
        }
        // Without ffmpeg we can only take an AAC stream as-is.
        None => {
            push("-f");
            push("bestaudio[ext=m4a]/bestaudio");
        }
    }

    // Clips don't count as having the song, so they skip the archive.
    if cfg.skip_archived && job.mode == DlMode::Full {
        a.push("--download-archive".into());
        a.push(data_dir().join("download-archive.txt").display().to_string());
    }
    if !cfg.cookies_browser.trim().is_empty() {
        a.push("--cookies-from-browser".into());
        a.push(cfg.cookies_browser.trim().into());
    }

    let name = "%(artist,uploader,channel|Unknown)s - %(track,title)s.%(ext)s";
    let tmpl = if job.playlist && cfg.playlist_folders {
        format!("%(playlist_title,playlist_id|Playlist)s/%(playlist_index|0)03d - {name}")
    } else {
        name.to_string()
    };
    a.push("-P".into());
    a.push(cfg.dir.display().to_string());
    a.push("-P".into());
    a.push(format!("temp:{}", crate::util::cache_dir().join("partial").display()));
    a.push("-o".into());
    a.push(tmpl);

    a.push("--progress-template".into());
    a.push(
        "download:RIFFPROG\t%(progress.status)s\t%(progress.downloaded_bytes)s\t%(progress.total_bytes)s\t%(progress.total_bytes_estimate)s\t%(progress.speed)s\t%(progress.eta)s\t%(info.playlist_index)s\t%(info.playlist_count)s\t%(info.title)s"
            .into(),
    );
    a.push("--print".into());
    a.push("after_move:RIFFFILE\t%(id)s\t%(extractor_key)s\t%(duration|0)s\t%(thumbnail|)s\t%(webpage_url|)s\t%(album|)s\t%(artist,uploader,channel|Unknown)s\t%(track,title)s\t%(filepath)s".into());
    a.extend(js);
    // Each retry asks YouTube through a different player client (see tools::CLIENT_LADDER).
    a.extend(crate::tools::client_args(&job.url, job.attempts.saturating_sub(1) as usize));
    a.push("--".into());
    a.push(job.url.clone());
    a
}

/// Lines from a child's output, decoded lossily. Never stops early: if we stopped
/// reading, Windows would fail yt-dlp's next write with "[Errno 22] Invalid argument".
fn lossy_lines(r: impl std::io::Read) -> impl Iterator<Item = String> {
    let mut reader = BufReader::new(r);
    std::iter::from_fn(move || {
        let mut buf = Vec::new();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string()),
        }
    })
}

/// Find another YouTube Music upload of the same song (when the matched one was taken down).
fn find_alternative(hint: &Track, bad_url: &str) -> Option<String> {
    let bad_id = bad_url.split("v=").nth(1).map(|s| s.split('&').next().unwrap_or(s)).unwrap_or("");
    let artists: Vec<String> = hint.artist.split(", ").map(String::from).collect();
    let sp = crate::spotify::SpTrack { title: hint.title.clone(), artists: artists.clone(), duration: hint.duration, cover: None, explicit: hint.explicit.then_some(true) };
    let q = format!("{} {}", artists.first().cloned().unwrap_or_default(), hint.title);
    let mut results = crate::tools::ytmusic_search(&q, 10).unwrap_or_default();
    results.extend(crate::tools::search(&q, crate::tools::Platform::YouTube, 8).unwrap_or_default());
    results
        .into_iter()
        .filter(|t| !t.id.ends_with(bad_id) || bad_id.is_empty())
        .map(|t| (crate::spotify::score(&sp, &t), t))
        .filter(|(s, _)| *s >= 1.0)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .and_then(|(_, t)| t.url)
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn update(inner: &Arc<Mutex<Inner>>, id: u64, f: impl FnOnce(&mut Job)) {
    if let Some(j) = inner.lock().jobs.iter_mut().find(|j| j.id == id) {
        f(j);
    }
}

fn run_job(job: Job, cfg: DownloadConfig, inner: Arc<Mutex<Inner>>, cancel: Arc<AtomicBool>, tx: Sender<Finished>, ctx: eframe::egui::Context) {
    let id = job.id;
    let fail = |msg: String| {
        update(&inner, id, |j| j.state = JobState::Failed(msg));
        ctx.request_repaint();
    };
    let Ok(bin) = crate::tools::ytdlp() else {
        return fail("yt-dlp is not installed (Downloads → Tools)".into());
    };
    if let Err(e) = std::fs::create_dir_all(&cfg.dir) {
        return fail(format!("cannot create {}: {e}", cfg.dir.display()));
    }
    let ffmpeg = crate::tools::ffmpeg();
    let args = build_args(&job, &cfg, ffmpeg.as_ref());

    let spawned = quiet_command(&bin).args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => return fail(format!("could not start yt-dlp: {e}")),
    };
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    inner.lock().children.insert(id, child);

    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let err_thread = {
        let errors = errors.clone();
        std::thread::spawn(move || {
            for line in lossy_lines(stderr) {
                if line.contains("ERROR") {
                    errors.lock().push(line.trim().trim_start_matches("ERROR:").trim().to_string());
                }
            }
        })
    };

    let mut last_paint = Instant::now();
    for line in lossy_lines(stdout) {
        let parts: Vec<&str> = line.split('\t').collect();
        match parts.first().copied() {
            Some("RIFFPROG") if parts.len() >= 10 => {
                let done = num(parts[2]).unwrap_or(0.0);
                let total = num(parts[3]).or_else(|| num(parts[4])).unwrap_or(0.0);
                let finished = parts[1] == "finished";
                let item = match (num(parts[7]), num(parts[8])) {
                    (Some(i), Some(n)) if n > 1.0 => Some((i as u32, n as u32)),
                    _ => None,
                };
                let title = parts[9..].join("\t");
                update(&inner, id, |j| {
                    j.downloaded = done;
                    j.total = total;
                    j.speed = num(parts[5]).unwrap_or(0.0);
                    j.eta = num(parts[6]).map(|v| v as u64);
                    j.progress = if total > 0.0 { (done / total).clamp(0.0, 1.0) as f32 } else { 0.0 };
                    if finished {
                        j.progress = 1.0;
                        j.state = JobState::Processing;
                    } else {
                        j.state = JobState::Running;
                    }
                    if item.is_some() {
                        j.item = item;
                    }
                    if j.hint.is_none() && !title.is_empty() && title != "NA" {
                        j.title = if let Some((i, n)) = j.item { format!("[{i}/{n}] {title}") } else { title.clone() };
                    }
                });
            }
            Some("RIFFFILE") if parts.len() >= 10 => {
                let path = PathBuf::from(parts[9..].join("\t"));
                let platform = if parts[2].to_lowercase().contains("soundcloud") { "soundcloud" } else { "youtube" };
                let remote_id = if platform == "soundcloud" { format!("sc:{}", parts[1]) } else { format!("yt:{}", parts[1]) };
                let mut local = Track::from_file(&path);
                local.title = parts[8].to_string();
                local.artist = parts[7].trim_end_matches(" - Topic").to_string();
                if parts[6] != "NA" {
                    local.album = parts[6].to_string();
                }
                if let Some(d) = num(parts[3]).filter(|d| *d > 0.0) {
                    local.duration = d;
                }
                // Prefer the embedded (square, offline) cover; fall back to the web thumbnail.
                if local.thumbnail.is_none() {
                    local.thumbnail = Some(parts[4].to_string()).filter(|s| s.starts_with("http"));
                }
                local.url = Some(parts[5].to_string()).filter(|s| s.starts_with("http"));
                let remote = Track { id: remote_id, path: None, ..local.clone() };
                update(&inner, id, |j| j.files.push(path.clone()));
                // Best-part jobs download the whole song; the app then opens the clip editor.
                let _ = tx.send(Finished { remote: Some(remote), local, job: id, pick_part: job.mode == DlMode::BestPart });
                ctx.request_repaint();
            }
            _ => {}
        }
        if last_paint.elapsed() > Duration::from_millis(150) {
            ctx.request_repaint();
            last_paint = Instant::now();
        }
    }

    let status = loop {
        let mut g = inner.lock();
        let Some(c) = g.children.get_mut(&id) else { break None };
        match c.try_wait() {
            Ok(Some(st)) => {
                g.children.remove(&id);
                break Some(st);
            }
            Ok(None) => {}
            Err(_) => {
                g.children.remove(&id);
                break None;
            }
        }
        drop(g);
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = err_thread.join();
    let errs = errors.lock().clone();
    let ok = status.map(|s| s.success()).unwrap_or(false);

    // Taken-down upload: look for another copy of the same song before giving up.
    let unavailable = !ok && errs.last().is_some_and(|m| ["Video unavailable", "not available", "Private video", "copyright", "has been removed", "members-only"].iter().any(|p| m.contains(p)));
    let alternative = if unavailable && !job.rematched && !cancel.load(Ordering::SeqCst) { job.hint.as_ref().and_then(|h| find_alternative(h, &job.url)) } else { None };

    update(&inner, id, |j| {
        if cancel.load(Ordering::SeqCst) {
            j.state = JobState::Cancelled;
        } else if ok || (!j.files.is_empty() && j.playlist) {
            // Playlists: some items may be unavailable; keep what we got.
            j.progress = 1.0;
            j.state = if j.files.is_empty() { JobState::AlreadyHave } else { JobState::Done };
            if !errs.is_empty() {
                j.last_error = format!("{} item(s) skipped: {}", errs.len(), errs.last().unwrap());
            }
        } else if let Some(alt) = alternative.clone().filter(|a| *a != j.url) {
            j.url = alt;
            j.rematched = true;
            j.attempts = 0;
            j.last_error = "That upload is unavailable; trying another copy of the song".into();
            j.state = JobState::Queued;
        } else {
            let msg = errs.last().cloned().unwrap_or_else(|| "yt-dlp exited with an error".into());
            j.last_error = msg.clone();
            let permanent = ["Private video", "Video unavailable", "not available", "Unsupported URL", "copyright", "members-only", "Sign in to confirm your age"]
                .iter()
                .any(|p| msg.contains(p));
            // YouTube refusals are fixed by switching player client, so retry those quickly.
            let refused = ["403", "Forbidden", "not a bot", "page needs to be reloaded", "Requested format is not available", "Only images are available"].iter().any(|p| msg.contains(p));
            // A file briefly locked (antivirus scanning it, Windows Search indexing it).
            let locked = ["WinError 5", "WinError 32", "Access is denied", "being used by another process", "Errno 22"].iter().any(|p| msg.contains(p));
            let refused = refused || locked;
            if !permanent && j.attempts <= cfg.max_retries.max(if refused { 3 } else { 0 }) {
                let wait = if locked {
                    Duration::from_secs(3)
                } else if refused {
                    Duration::from_secs(1)
                } else {
                    Duration::from_secs(2u64.pow(j.attempts.min(5)))
                };
                j.state = JobState::Waiting(Instant::now() + wait);
            } else {
                j.state = JobState::Failed(msg);
            }
        }
    });
    inner.lock().cancel.remove(&id);
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_survives_non_utf8_output() {
        // "Swërved" in Windows-1252 (0xEB) is not valid UTF-8; the reader must keep going.
        let data: &[u8] = b"RIFFPROG\tdownloading\tSw\xebrved\r\nsecond line\nthird";
        let lines: Vec<String> = lossy_lines(data).collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("RIFFPROG\tdownloading\tSw"));
        assert_eq!(lines[2], "third");
    }

    #[test]
    fn playlist_detection() {
        assert!(looks_like_playlist("https://www.youtube.com/playlist?list=PL123"));
        assert!(looks_like_playlist("https://soundcloud.com/a/sets/b"));
        assert!(!looks_like_playlist("https://www.youtube.com/watch?v=abc"));
        assert!(!looks_like_playlist("https://www.youtube.com/watch?v=abc&list=RDabc"));
    }

    #[test]
    fn args_include_quality_and_resume() {
        let job = Job {
            id: 1,
            url: "https://youtu.be/x".into(),
            title: String::new(),
            format: Format::Flac,
            state: JobState::Queued,
            progress: 0.0,
            downloaded: 0.0,
            total: 0.0,
            speed: 0.0,
            eta: None,
            item: None,
            attempts: 0,
            files: vec![],
            last_error: String::new(),
            playlist: false,
            hint: None,
            rematched: false,
            mode: DlMode::Full,
            clip: None,
        };
        let a = build_args(&job, &DownloadConfig::default(), Some(&PathBuf::from("ffmpeg")));
        assert!(a.windows(2).any(|w| w[0] == "--audio-format" && w[1] == "flac"));
        assert!(a.contains(&"--continue".to_string()));
        assert!(a.contains(&"--embed-thumbnail".to_string()));
        assert_eq!(a.last().unwrap(), "https://youtu.be/x");
        // Retries rotate YouTube player clients.
        let retry = Job { attempts: 2, url: "https://music.youtube.com/watch?v=x".into(), ..job.clone() };
        let r = build_args_with(&retry, &DownloadConfig::default(), None, vec![]);
        assert!(r.windows(2).any(|w| w[0] == "--extractor-args" && w[1] == "youtube:player_client=visionos"));
        let first = Job { attempts: 1, ..retry.clone() };
        assert!(!build_args_with(&first, &DownloadConfig::default(), None, vec![]).contains(&"--extractor-args".to_string()));
        let b = build_args(&job, &DownloadConfig::default(), None);
        assert!(!b.contains(&"-x".to_string()));
        assert!(b.windows(2).any(|w| w[0] == "-f" && w[1].contains("m4a")));
    }
}
