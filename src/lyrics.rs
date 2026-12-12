//! Synced lyrics: `.lrc` next to the audio file, Riff's lyrics cache, then LRCLIB.

use crate::library::Track;
use crate::util::{hash_str, lyrics_dir};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub time: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Lyrics {
    pub synced: Vec<Line>,
    pub plain: String,
    pub source: String,
}

impl Lyrics {
    pub fn is_empty(&self) -> bool {
        self.synced.is_empty() && self.plain.trim().is_empty()
    }
    /// Index of the line being sung at `t`.
    pub fn current(&self, t: f64) -> Option<usize> {
        if self.synced.is_empty() || t < self.synced[0].time {
            return None;
        }
        Some(self.synced.partition_point(|l| l.time <= t).saturating_sub(1))
    }
}

/// Parse LRC, including multi-stamp lines (`[00:10.00][01:20.50]text`) and `[offset:+250]`.
pub fn parse_lrc(src: &str) -> Vec<Line> {
    let mut offset = 0.0;
    let mut lines = Vec::new();
    for raw in src.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else { break };
            let tag = &rest[1..end];
            rest = &rest[end + 1..];
            if let Some(v) = tag.strip_prefix("offset:") {
                offset = v.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
                continue;
            }
            if let Some((m, s)) = tag.split_once(':') {
                if let (Ok(m), Ok(s)) = (m.trim().parse::<f64>(), s.trim().replace(':', ".").parse::<f64>()) {
                    stamps.push(m * 60.0 + s);
                }
            }
        }
        // Strip enhanced-LRC word stamps like <00:12.34>.
        let mut text = String::new();
        let mut in_tag = false;
        for c in rest.chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => text.push(c),
                _ => {}
            }
        }
        for t in stamps {
            lines.push(Line { time: (t - offset).max(0.0), text: text.trim().to_string() });
        }
    }
    lines.sort_by(|a, b| a.time.total_cmp(&b.time));
    lines
}

/// Remove "(Official Video)", "[Lyrics]", "ft. X" etc. so lookups match.
pub fn clean_title(title: &str) -> String {
    let noise = [
        "official music video", "official video", "official audio", "official lyric video", "lyric video", "lyrics",
        "official visualizer", "visualizer", "audio", "hd", "hq", "4k", "remastered", "explicit", "clean", "mv",
    ];
    let mut out = String::new();
    let mut depth = 0;
    let mut group = String::new();
    for c in title.chars() {
        match c {
            '(' | '[' => {
                depth += 1;
                group.clear();
            }
            ')' | ']' if depth > 0 => {
                depth -= 1;
                let g = group.trim().to_lowercase();
                let drop = noise.iter().any(|n| g == *n || g.starts_with("official")) || g.starts_with("feat") || g.starts_with("ft.");
                if !drop {
                    out.push('(');
                    out.push_str(group.trim());
                    out.push(')');
                }
                group.clear();
            }
            _ if depth > 0 => group.push(c),
            _ => out.push(c),
        }
    }
    let lower = out.to_lowercase();
    let cut = [" feat.", " ft.", " featuring "].iter().filter_map(|p| lower.find(p)).min();
    if let Some(i) = cut {
        out.truncate(i);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn split_artist(track: &Track) -> (String, String) {
    let title = clean_title(&track.title);
    // YouTube uploads are often "Artist - Song" by some channel.
    if let Some((a, t)) = title.split_once(" - ") {
        if track.platform != "local" || track.artist.is_empty() || track.artist.starts_with("Unknown") {
            return (a.trim().into(), t.trim().into());
        }
    }
    (track.artist.trim_end_matches(" - Topic").to_string(), title)
}

#[derive(Deserialize)]
struct LrcLib {
    #[serde(rename = "syncedLyrics")]
    synced: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain: Option<String>,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).user_agent("euphoria/0.1 (desktop music player)").build()
}

fn from_lrclib(r: LrcLib) -> Option<Lyrics> {
    let synced = r.synced.as_deref().map(parse_lrc).unwrap_or_default();
    let l = Lyrics { synced, plain: r.plain.unwrap_or_default(), source: "LRCLIB".into() };
    (!l.is_empty()).then_some(l)
}

fn fetch_lrclib(artist: &str, title: &str, duration: f64) -> Option<Lyrics> {
    let a = agent();
    let mut req = a.get("https://lrclib.net/api/get").query("artist_name", artist).query("track_name", title);
    if duration > 0.0 {
        req = req.query("duration", &format!("{}", duration.round() as u64));
    }
    if let Ok(resp) = req.call() {
        if let Ok(r) = resp.into_json::<LrcLib>() {
            if let Some(l) = from_lrclib(r) {
                return Some(l);
            }
        }
    }
    let q = format!("{artist} {title}");
    let list: Vec<LrcLib> = a.get("https://lrclib.net/api/search").query("q", q.trim()).call().ok()?.into_json().ok()?;
    let mut list: Vec<Lyrics> = list.into_iter().filter_map(from_lrclib).collect();
    list.sort_by_key(|l| l.synced.is_empty());
    list.into_iter().next()
}

fn cache_file(track: &Track) -> std::path::PathBuf {
    lyrics_dir().join(format!("{}.json", hash_str(&track.id)))
}

pub fn save_cache(track: &Track, l: &Lyrics) {
    if let Ok(s) = serde_json::to_string(l) {
        let _ = std::fs::write(cache_file(track), s);
    }
}

/// Blocking lookup; call from a worker thread.
pub fn find(track: &Track, online: bool) -> Option<Lyrics> {
    if let Some(p) = &track.path {
        let lrc = p.with_extension("lrc");
        if let Ok(s) = std::fs::read_to_string(&lrc) {
            let synced = parse_lrc(&s);
            return Some(Lyrics { plain: if synced.is_empty() { s } else { String::new() }, synced, source: "Local .lrc".into() });
        }
    }
    if let Ok(s) = std::fs::read_to_string(cache_file(track)) {
        if let Ok(l) = serde_json::from_str::<Lyrics>(&s) {
            return Some(l);
        }
    }
    if !online {
        return None;
    }
    let (artist, title) = split_artist(track);
    let l = fetch_lrclib(&artist, &title, track.duration)?;
    save_cache(track, &l);
    Some(l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc() {
        let l = parse_lrc("[ar:x]\n[offset:500]\n[00:10.00][01:00.50]Hello <00:10.50>world\n[00:05.00]First");
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].text, "First");
        assert!((l[0].time - 4.5).abs() < 1e-9);
        assert_eq!(l[1].text, "Hello world");
        assert!((l[2].time - 60.0).abs() < 1e-9);
        let ly = Lyrics { synced: l, ..Default::default() };
        assert_eq!(ly.current(1.0), None);
        assert_eq!(ly.current(12.0), Some(1));
    }

    #[test]
    fn cleans_titles() {
        assert_eq!(clean_title("Song Name (Official Video) [HD]"), "Song Name");
        assert_eq!(clean_title("Song (Live) ft. Someone"), "Song (Live)");
    }
}
