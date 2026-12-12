//! External tools: yt-dlp (search, stream resolution, downloads) and ffmpeg
//! (stream decoding, conversion, tagging).

use crate::library::Track;
use crate::util::{bin_dir, quiet_command, url_encode};
use anyhow::{anyhow, bail, Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    YouTubeMusic,
    YouTube,
    SoundCloud,
}

impl Platform {
    pub const ALL: [Platform; 3] = [Platform::YouTubeMusic, Platform::YouTube, Platform::SoundCloud];
    pub fn label(self) -> &'static str {
        match self {
            Platform::YouTubeMusic => "YouTube Music",
            Platform::YouTube => "YouTube",
            Platform::SoundCloud => "SoundCloud",
        }
    }
}

fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn tool_cache() -> &'static Mutex<HashMap<String, Option<PathBuf>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Find a tool: $RIFF_<NAME>, Riff's own bin dir, next to the exe, winget links, PATH.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    if let Some(hit) = tool_cache().lock().get(name) {
        return hit.clone();
    }
    let file = exe(name);
    let mut candidates: Vec<PathBuf> = Vec::new();
    let key = name.to_uppercase().replace('-', "");
    for var in [format!("EUPHORIA_{key}"), format!("RIFF_{key}")] {
        if let Ok(p) = std::env::var(var) {
            candidates.push(PathBuf::from(p));
        }
    }
    candidates.push(bin_dir().join(&file));
    if let Ok(me) = std::env::current_exe() {
        if let Some(d) = me.parent() {
            candidates.push(d.join(&file));
            candidates.push(d.join("bin").join(&file));
        }
    }
    if let Some(local) = dirs::data_local_dir() {
        let winget = local.join("Microsoft").join("WinGet");
        candidates.push(winget.join("Links").join(&file));
        // winget falls back to editing PATH when it can't create links; search its packages too.
        if let Ok(rd) = std::fs::read_dir(winget.join("Packages")) {
            for pkg in rd.flatten() {
                if pkg.file_name().to_string_lossy().to_lowercase().contains(&name.to_lowercase()) {
                    candidates.extend(find_below(&pkg.path(), &file, 3));
                }
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|d| d.join(&file)));
    }
    // PATH edits made after we started (e.g. a fresh install) live only in the registry.
    candidates.extend(registry_path_dirs().into_iter().map(|d| d.join(&file)));
    let found = candidates.into_iter().find(|p| p.is_file());
    tool_cache().lock().insert(name.to_string(), found.clone());
    found
}

fn find_below(dir: &std::path::Path, file: &str, depth: u32) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let direct = dir.join(file);
    if direct.is_file() {
        out.push(direct);
    }
    if depth > 0 {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    out.extend(find_below(&e.path(), file, depth - 1));
                }
            }
        }
    }
    out
}

/// The current user + machine PATH from the registry (Windows only).
fn registry_path_dirs() -> Vec<PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut dirs = Vec::new();
    for key in [r"HKCU\Environment", r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment"] {
        let Ok(out) = quiet_command("reg").args(["query", key, "/v", "Path"]).output() else { continue };
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let Some(idx) = line.find("REG_") else { continue };
            let value = line[idx..].split_once(char::is_whitespace).map(|(_, v)| v.trim()).unwrap_or("");
            for part in value.split(';').filter(|p| !p.trim().is_empty()) {
                dirs.push(PathBuf::from(expand_env(part.trim())));
            }
        }
    }
    dirs
}

fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let var = &after[..end];
                out.push_str(&std::env::var(var).unwrap_or_else(|_| format!("%{var}%")));
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn forget_tools() {
    tool_cache().lock().clear();
}

pub fn ytdlp() -> Result<PathBuf> {
    find_tool("yt-dlp").ok_or_else(|| anyhow!("yt-dlp not found. Install it from Downloads → Options & tools."))
}

pub fn ffmpeg() -> Option<PathBuf> {
    find_tool("ffmpeg")
}

pub fn tool_version(path: &PathBuf, arg: &str) -> Option<String> {
    let out = quiet_command(path).arg(arg).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.lines().next().map(|l| l.trim().to_string())
}

/// Run yt-dlp and return stdout, with stderr's ERROR line on failure.
/// YouTube now needs a JavaScript runtime to solve its stream signatures.
/// yt-dlp uses Deno by default; point it at Node.js when that's what's installed.
pub fn js_runtime_args() -> Vec<String> {
    if find_tool("deno").is_none() && find_tool("node").is_some() {
        vec!["--js-runtimes".into(), "node".into()]
    } else {
        Vec::new()
    }
}

/// YouTube player clients to rotate through when YouTube refuses a stream (HTTP 403).
/// `None` = yt-dlp's default set. Order verified against live YouTube.
pub const CLIENT_LADDER: [Option<&str>; 4] = [None, Some("visionos"), None, Some("visionos,mweb")];

pub fn client_args(url: &str, attempt: usize) -> Vec<String> {
    let is_yt = url.contains("youtube.com") || url.contains("youtu.be");
    match CLIENT_LADDER[attempt % CLIENT_LADDER.len()] {
        Some(c) if is_yt => vec!["--extractor-args".into(), format!("youtube:player_client={c}")],
        _ => Vec::new(),
    }
}

pub fn run_ytdlp(args: &[&str]) -> Result<String> {
    let bin = ytdlp()?;
    let out = quiet_command(&bin)
        .args(["--no-config", "--no-warnings", "--encoding", "utf-8"])
        .args(js_runtime_args())
        .args(args)
        .output()
        .context("could not start yt-dlp")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().rev().find(|l| l.contains("ERROR")).unwrap_or(err.trim());
        bail!("{}", line.trim().trim_start_matches("ERROR:").trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn str_field(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            if !s.is_empty() {
                return s.to_string();
            }
        }
        if let Some(arr) = v.get(*k).and_then(|x| x.as_array()) {
            let names: Vec<&str> = arr.iter().filter_map(|a| a.as_str().or_else(|| a.get("name").and_then(|n| n.as_str()))).collect();
            if !names.is_empty() {
                return names.join(", ");
            }
        }
    }
    String::new()
}

fn best_thumb(v: &Value) -> Option<String> {
    if let Some(t) = v.get("thumbnail").and_then(|t| t.as_str()) {
        return Some(t.to_string());
    }
    let arr = v.get("thumbnails")?.as_array()?;
    arr.iter()
        .filter_map(|t| {
            let url = t.get("url")?.as_str()?;
            let w = t.get("width").and_then(|w| w.as_u64()).unwrap_or(0);
            Some((w, url))
        })
        .filter(|(w, _)| *w <= 600)
        .max_by_key(|(w, _)| *w)
        .or_else(|| arr.last().and_then(|t| Some((0, t.get("url")?.as_str()?))))
        .map(|(_, u)| u.to_string())
}

/// Turn a yt-dlp info dict (flat or full) into a Track.
pub fn track_from_info(v: &Value, platform_hint: Option<Platform>) -> Option<Track> {
    let id = v.get("id").and_then(|x| x.as_str())?.to_string();
    let ie = v.get("ie_key").or_else(|| v.get("extractor_key")).and_then(|x| x.as_str()).unwrap_or("");
    let is_sc = ie.to_lowercase().contains("soundcloud") || platform_hint == Some(Platform::SoundCloud);
    let mut url = v.get("webpage_url").or_else(|| v.get("url")).and_then(|x| x.as_str()).unwrap_or("").to_string();
    if !is_sc && (url.is_empty() || !url.starts_with("http")) {
        url = format!("https://www.youtube.com/watch?v={id}");
    }
    let mut title = str_field(v, &["track", "title"]);
    let mut artist = str_field(v, &["artists", "artist", "creator", "uploader", "channel"]);
    artist = artist.trim_end_matches(" - Topic").to_string();
    if title.is_empty() {
        title = url.rsplit('/').next().unwrap_or(&id).replace('-', " ");
    }
    // YouTube uploads are usually titled "Artist - Song"; prefer that over the channel name.
    if !is_sc && v.get("track").is_none() {
        if let Some((a, t)) = title.clone().split_once(" - ") {
            if !a.trim().is_empty() && !t.trim().is_empty() {
                artist = a.trim().to_string();
                title = t.trim().to_string();
            }
        }
    }
    let thumb = best_thumb(v).or_else(|| (!is_sc).then(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")));
    Some(Track {
        id: if is_sc { format!("sc:{id}") } else { format!("yt:{id}") },
        title,
        artist,
        album: str_field(v, &["album"]),
        duration: v.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0),
        path: None,
        url: Some(url),
        thumbnail: thumb,
        platform: if is_sc { "soundcloud".into() } else { "youtube".into() },
        added: crate::util::now_millis(),
        explicit: false,
    })
}

pub fn search(query: &str, platform: Platform, limit: usize) -> Result<Vec<Track>> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let out = match platform {
        Platform::YouTubeMusic => {
            match ytmusic_search(q, limit) {
                Ok(r) if !r.is_empty() => return Ok(r),
                Ok(_) => {}
                Err(e) => eprintln!("[euphoria] YouTube Music API search failed ({e:#}); falling back to yt-dlp"),
            }
            let url = format!("https://music.youtube.com/search?q={}#songs", url_encode(q));
            run_ytdlp(&["--flat-playlist", "-J", "--playlist-end", &limit.to_string(), &url])?
        }
        Platform::YouTube => {
            let target = format!("ytsearch{limit}:{q}");
            run_ytdlp(&["--flat-playlist", "-J", &target])?
        }
        Platform::SoundCloud => {
            // Ask for extra results: Go+ previews get filtered out below.
            let target = format!("scsearch{}:{q}", limit + 10);
            run_ytdlp(&["--flat-playlist", "-J", &target])?
        }
    };
    let v: Value = serde_json::from_str(&out).context("yt-dlp returned unexpected output")?;
    let entries = v.get("entries").and_then(|e| e.as_array()).cloned().unwrap_or_default();
    Ok(entries
        .iter()
        .filter(|e| e.get("_type").and_then(|t| t.as_str()) != Some("playlist"))
        .filter_map(|e| track_from_info(e, Some(platform)))
        // SoundCloud Go+ tracks only expose a 30 s preview to non-subscribers.
        .filter(|t| !(platform == Platform::SoundCloud && (t.duration - 30.0).abs() < 0.01))
        .take(limit)
        .collect())
}

/// Search YouTube Music's own API (songs filter) for full song metadata.
pub fn ytmusic_search(q: &str, limit: usize) -> Result<Vec<Track>> {
    let body = serde_json::json!({
        "context": {"client": {"clientName": "WEB_REMIX", "clientVersion": "1.20241211.01.00", "hl": "en", "gl": "US"}},
        "query": q,
        "params": "EgWKAQIIAWoMEA4QChADEAQQCRAF"
    });
    let resp: Value = ureq::post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .timeout(Duration::from_secs(10))
        .set("Origin", "https://music.youtube.com")
        .set("Referer", "https://music.youtube.com/")
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36")
        .send_json(body)?
        .into_json()?;
    let mut items = Vec::new();
    collect_key(&resp, "musicResponsiveListItemRenderer", &mut items);
    let mut out = Vec::new();
    // Look at every row (not just `limit`) so explicit twins further down are found.
    for it in items {
        if let Some(t) = ytm_item(it) {
            if !out.iter().any(|x: &Track| x.id == t.id) {
                out.push(t);
            }
        }
    }
    let mut out = prefer_explicit(out);
    out.truncate(limit);
    Ok(out)
}

fn collect_key<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            for (k, child) in m {
                if k == key {
                    out.push(child);
                } else {
                    collect_key(child, key, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|c| collect_key(c, key, out)),
        _ => {}
    }
}

fn first_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    let mut found = Vec::new();
    collect_key(v, key, &mut found);
    found.into_iter().find_map(|x| x.as_str())
}

fn parse_clock(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    Some(parts.iter().fold(0.0, |acc, p| acc * 60.0 + p.parse::<f64>().unwrap_or(0.0)))
}

fn ytm_item(it: &Value) -> Option<Track> {
    let id = it.pointer("/playlistItemData/videoId").and_then(|v| v.as_str()).or_else(|| first_str(it, "videoId"))?.to_string();
    let cols = it.get("flexColumns")?.as_array()?;
    let col_text = |i: usize| -> Vec<String> {
        cols.get(i)
            .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs"))
            .and_then(|r| r.as_array())
            .map(|runs| runs.iter().filter_map(|r| r.get("text").and_then(|t| t.as_str()).map(String::from)).collect())
            .unwrap_or_default()
    };
    let title = col_text(0).concat();
    let meta = col_text(1).concat();
    let mut parts: Vec<String> = meta.split(" • ").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if matches!(parts.first().map(|s| s.as_str()), Some("Song" | "Video")) {
        parts.remove(0);
    }
    let duration = parts.iter().rev().find_map(|p| parse_clock(p)).unwrap_or(0.0);
    parts.retain(|p| parse_clock(p).is_none() && !p.ends_with(" plays") && !p.ends_with(" views"));
    let artist = parts.first().cloned().unwrap_or_default();
    let album = parts.get(1).cloned().unwrap_or_default();
    let thumb = it
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(|t| t.as_array())
        .and_then(|a| a.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .map(String::from);
    if title.is_empty() {
        return None;
    }
    Some(Track {
        id: format!("yt:{id}"),
        title,
        artist,
        album,
        duration,
        path: None,
        url: Some(format!("https://music.youtube.com/watch?v={id}")),
        thumbnail: thumb.or_else(|| Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"))),
        platform: "youtube".into(),
        added: crate::util::now_millis(),
        explicit: is_explicit(it),
    })
}

/// YouTube Music marks explicit songs with an "E" badge.
fn is_explicit(it: &Value) -> bool {
    let mut icons = Vec::new();
    collect_key(it, "iconType", &mut icons);
    icons.iter().any(|v| v.as_str() == Some("MUSIC_EXPLICIT_BADGE"))
}

fn norm_key(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// YouTube Music often lists a clean edit next to the explicit original with
/// the same title, artist and length. Keep the explicit one, in the clean one's place.
pub fn prefer_explicit(mut tracks: Vec<Track>) -> Vec<Track> {
    let same = |a: &Track, b: &Track| norm_key(&a.title) == norm_key(&b.title) && norm_key(&a.artist) == norm_key(&b.artist) && (a.duration - b.duration).abs() <= 5.0;
    let mut i = 0;
    while i < tracks.len() {
        if !tracks[i].explicit {
            if let Some(j) = (0..tracks.len()).find(|&j| j != i && tracks[j].explicit && same(&tracks[i], &tracks[j])) {
                let e = tracks.remove(j);
                let i2 = if j < i { i - 1 } else { i };
                tracks[i2] = e;
                i = i2 + 1;
                continue;
            }
        }
        i += 1;
    }
    tracks
}

/// Look up any URL (track or playlist) as (title, tracks).
pub fn resolve_url(url: &str) -> Result<(String, Vec<Track>)> {
    let out = run_ytdlp(&["--flat-playlist", "-J", url])?;
    let v: Value = serde_json::from_str(&out)?;
    let title = str_field(&v, &["title", "playlist_title", "id"]);
    if let Some(entries) = v.get("entries").and_then(|e| e.as_array()) {
        Ok((title, entries.iter().filter_map(|e| track_from_info(e, None)).collect()))
    } else {
        Ok((title, track_from_info(&v, None).into_iter().collect()))
    }
}

fn stream_cache() -> &'static Mutex<HashMap<String, (String, Instant)>> {
    static C: OnceLock<Mutex<HashMap<String, (String, Instant)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Direct audio URL for a page URL (cached ~1 h; signed URLs expire).
pub fn resolve_stream(page_url: &str) -> Result<String> {
    resolve_stream_with(page_url, 0)
}

/// Resolve using the `attempt`-th player client of the ladder (fresh after a 403).
pub fn resolve_stream_with(page_url: &str, attempt: usize) -> Result<String> {
    if let Some((u, t)) = stream_cache().lock().get(page_url) {
        if t.elapsed() < Duration::from_secs(3600) {
            return Ok(u.clone());
        }
    }
    let mut args: Vec<String> = ["-f", "bestaudio/best", "--no-playlist", "-g"].iter().map(|s| s.to_string()).collect();
    args.extend(client_args(page_url, attempt));
    args.push(page_url.to_string());
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = run_ytdlp(&refs)?;
    let url = out.lines().find(|l| l.starts_with("http")).ok_or_else(|| anyhow!("no playable stream found"))?.to_string();
    stream_cache().lock().insert(page_url.to_string(), (url.clone(), Instant::now()));
    Ok(url)
}

pub fn forget_stream(page_url: &str) {
    stream_cache().lock().remove(page_url);
}

/// Fetch the official yt-dlp release binary into Riff's bin dir.
pub fn install_ytdlp() -> Result<PathBuf> {
    let asset = if cfg!(windows) {
        "yt-dlp.exe"
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else {
        "yt-dlp_linux"
    };
    let url = format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{asset}");
    let resp = ureq::get(&url).timeout(Duration::from_secs(120)).call().context("download failed")?;
    let mut bytes = Vec::new();
    std::io::copy(&mut resp.into_reader(), &mut bytes)?;
    if bytes.len() < 1_000_000 {
        bail!("downloaded file is too small ({} bytes)", bytes.len());
    }
    let dest = bin_dir().join(exe("yt-dlp"));
    let tmp = dest.with_extension("part");
    std::fs::write(&tmp, &bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&tmp, &dest)?;
    forget_tools();
    Ok(dest)
}

pub fn update_ytdlp() -> Result<String> {
    let bin = ytdlp()?;
    let out = quiet_command(&bin).arg("-U").output()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let last = text.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("done").trim().to_string();
    if out.status.success() {
        Ok(last)
    } else {
        Err(anyhow!(last))
    }
}
