//! Spotify playlist / album / track import without logging in.
//!
//! Reads Spotify's public embed page, uses its anonymous token to page
//! through the full playlist (falls back to the embed's first 100 tracks),
//! then matches every song to a playable YouTube Music track by title,
//! artist and duration.

use crate::library::Track;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const PATHFINDER: &str = "https://api-partner.spotify.com/pathfinder/v1/query";
const FETCH_PLAYLIST_HASH: &str = "8964e8eafb21aa992a7d951d256d83285c04be2105d209262901de70cb97584a";

#[derive(Clone, Debug, PartialEq)]
pub struct SpTrack {
    pub title: String,
    pub artists: Vec<String>,
    pub duration: f64,
    pub cover: Option<String>,
    /// Spotify's explicit flag, when the page provides it.
    pub explicit: Option<bool>,
}

pub fn is_spotify(url: &str) -> bool {
    let u = url.to_lowercase();
    u.contains("open.spotify.com/") || u.starts_with("spotify:") || u.contains("spotify.link/")
}

/// ("playlist" | "album" | "track", id)
pub fn parse_url(url: &str) -> Option<(String, String)> {
    let u = url.trim();
    if let Some(rest) = u.strip_prefix("spotify:") {
        let (kind, id) = rest.split_once(':')?;
        return Some((kind.to_string(), id.to_string()));
    }
    let after = u.split("open.spotify.com/").nth(1)?;
    let mut parts = after.split(['/', '?', '#']).filter(|p| !p.is_empty() && !p.starts_with("intl-") && *p != "embed");
    let kind = parts.next()?.to_string();
    let id = parts.next()?.to_string();
    (matches!(kind.as_str(), "playlist" | "album" | "track") && id.len() == 22).then_some((kind, id))
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).user_agent(UA).redirects(8).build()
}

fn next_data(html: &str) -> Option<Value> {
    let start = html.find("<script id=\"__NEXT_DATA__\"")?;
    let body = &html[start..];
    let open = body.find('>')? + 1;
    let close = body[open..].find("</script>")? + open;
    serde_json::from_str(&body[open..close]).ok()
}

fn sp_track_from_embed(t: &Value) -> Option<SpTrack> {
    let title = t.get("title").or_else(|| t.get("name"))?.as_str()?.trim().to_string();
    let artists: Vec<String> = match t.get("subtitle").and_then(|s| s.as_str()) {
        Some(s) => s.split(',').map(|a| a.trim().replace('\u{a0}', " ")).filter(|a| !a.is_empty()).collect(),
        None => t.get("artists").and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|x| x.get("name")?.as_str().map(String::from)).collect()).unwrap_or_default(),
    };
    let duration = t.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0) / 1000.0;
    let explicit = t.get("isExplicit").and_then(|e| e.as_bool());
    (!title.is_empty()).then_some(SpTrack { title, artists, duration, cover: None, explicit })
}

fn pathfinder_page(token: &str, id: &str, offset: usize) -> Result<Value> {
    let body = serde_json::json!({
        "variables": {"uri": format!("spotify:playlist:{id}"), "offset": offset, "limit": 100, "enableWatchFeedEntrypoint": true},
        "operationName": "fetchPlaylist",
        "extensions": {"persistedQuery": {"version": 1, "sha256Hash": FETCH_PLAYLIST_HASH}}
    });
    Ok(agent()
        .post(PATHFINDER)
        .set("Authorization", &format!("Bearer {token}"))
        .set("Referer", "https://open.spotify.com/")
        .send_json(body)?
        .into_json()?)
}

fn pathfinder_full(token: &str, id: &str) -> Result<Vec<SpTrack>> {
    let mut out = Vec::new();
    let mut total = usize::MAX;
    while out.len() < total {
        let page = pathfinder_page(token, id, out.len())?;
        let content = page.pointer("/data/playlistV2/content").ok_or_else(|| anyhow!("no playlist content"))?;
        total = content.get("totalCount").and_then(|t| t.as_u64()).unwrap_or(0) as usize;
        let items = content.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
        if items.is_empty() {
            break;
        }
        for it in &items {
            let Some(t) = it.pointer("/itemV2/data").or_else(|| it.pointer("/item/data")) else { continue };
            let Some(title) = t.get("name").and_then(|n| n.as_str()) else { continue };
            let artists = t
                .pointer("/artists/items")
                .or_else(|| t.pointer("/albumOfTrack/artists/items"))
                .and_then(|a| a.as_array())
                .map(|a| a.iter().filter_map(|x| x.pointer("/profile/name")?.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let ms = t.pointer("/trackDuration/totalMilliseconds").or_else(|| t.pointer("/duration/totalMilliseconds")).and_then(|d| d.as_f64()).unwrap_or(0.0);
            let cover = t
                .pointer("/albumOfTrack/coverArt/sources")
                .and_then(|s| s.as_array())
                .and_then(|s| s.iter().filter_map(|x| Some((x.get("width")?.as_u64().unwrap_or(0), x.get("url")?.as_str()?))).filter(|(w, _)| *w <= 640).max_by_key(|(w, _)| *w))
                .map(|(_, u)| u.to_string());
            let explicit = t.pointer("/contentRating/label").and_then(|l| l.as_str()).map(|l| l == "EXPLICIT");
            out.push(SpTrack { title: title.trim().to_string(), artists, duration: ms / 1000.0, cover, explicit });
        }
        if out.len() > 10_000 {
            break;
        }
    }
    Ok(out)
}

/// Fetch (name, tracks) for a Spotify playlist, album or track URL.
pub fn fetch(url: &str) -> Result<(String, Vec<SpTrack>)> {
    let mut url = url.trim().to_string();
    if url.contains("spotify.link/") {
        // Short links redirect to open.spotify.com.
        url = agent().get(&url).call().context("could not open the spotify.link short link")?.get_url().to_string();
    }
    let (kind, id) = parse_url(&url).ok_or_else(|| anyhow!("that doesn't look like a Spotify playlist, album or track link"))?;
    let embed = format!("https://open.spotify.com/embed/{kind}/{id}");
    let resp = match agent().get(&embed).set("Referer", "https://open.spotify.com/").call() {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => bail!("Spotify says this {kind} doesn't exist (or it's private)"),
        Err(ureq::Error::Status(code, _)) => bail!("Spotify refused the request (HTTP {code}); try again in a minute"),
        Err(e) => return Err(anyhow!(e).context("couldn't reach Spotify")),
    };
    let html = resp.into_string()?;
    let data = next_data(&html).ok_or_else(|| anyhow!("couldn't read the Spotify page (private playlist?)"))?;
    let entity = data.pointer("/props/pageProps/state/data/entity").ok_or_else(|| anyhow!("Spotify returned no {kind} data"))?;
    let name = entity.get("name").or_else(|| entity.get("title")).and_then(|n| n.as_str()).unwrap_or("Spotify import").to_string();
    let cover = entity
        .pointer("/coverArt/sources/0/url")
        .or_else(|| entity.pointer("/visualIdentity/image/0/url"))
        .and_then(|u| u.as_str())
        .map(String::from);

    if kind == "track" {
        let mut t = sp_track_from_embed(entity).ok_or_else(|| anyhow!("no track data"))?;
        t.cover = cover;
        return Ok((name, vec![t]));
    }

    let token = data.pointer("/props/pageProps/state/settings/session/accessToken").and_then(|t| t.as_str());
    let mut tracks = Vec::new();
    if kind == "playlist" {
        if let Some(tok) = token {
            match pathfinder_full(tok, &id) {
                Ok(t) => tracks = t,
                Err(e) => eprintln!("[euphoria] Spotify full playlist fetch failed ({e:#}); using the first 100 tracks"),
            }
        }
    }
    if tracks.is_empty() {
        tracks = entity.get("trackList").and_then(|t| t.as_array()).map(|a| a.iter().filter_map(sp_track_from_embed).collect()).unwrap_or_default();
        if kind == "album" {
            for t in &mut tracks {
                t.cover = cover.clone();
            }
        }
    }
    if tracks.is_empty() {
        bail!("this Spotify {kind} has no tracks I can read");
    }
    Ok((name, tracks))
}

fn norm(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        out.push(if c.is_alphanumeric() { c } else { ' ' });
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Title without "- Remastered 2011", "(feat. X)" and similar Spotify suffixes.
fn core_title(t: &str) -> String {
    let mut s = t.to_string();
    if let Some(i) = s.find(" - ") {
        let tail = s[i + 3..].to_lowercase();
        if ["remaster", "version", "edit", "mix", "mono", "stereo", "live", "from", "single", "bonus"].iter().any(|k| tail.contains(k)) {
            s.truncate(i);
        }
    }
    crate::lyrics::clean_title(&s)
}

fn words(s: &str) -> Vec<String> {
    norm(s).split(' ').filter(|w| !w.is_empty()).map(String::from).collect()
}

/// How well a YouTube Music result matches a Spotify track (higher is better).
pub fn score(sp: &SpTrack, yt: &Track) -> f32 {
    let want = words(&core_title(&sp.title));
    let got = words(&yt.title);
    let hit = want.iter().filter(|w| got.contains(w)).count() as f32;
    let mut s = if want.is_empty() { 0.0 } else { hit / want.len().max(got.len()).max(1) as f32 * 2.0 };
    let ya = norm(&yt.artist);
    if sp.artists.iter().any(|a| !a.is_empty() && ya.contains(&norm(a))) {
        s += 1.0;
    }
    if sp.duration > 0.0 && yt.duration > 0.0 {
        let d = (sp.duration - yt.duration).abs();
        s += if d <= 3.0 {
            1.0
        } else if d <= 10.0 {
            0.5
        } else if d > 30.0 {
            -1.0
        } else {
            0.0
        };
    }
    // Never swap an explicit original for its clean edit.
    match sp.explicit {
        Some(true) => s += if yt.explicit { 0.8 } else { -1.2 },
        Some(false) => {}
        None => s += if yt.explicit { 0.3 } else { 0.0 },
    }
    let spl = sp.title.to_lowercase();
    let ytl = yt.title.to_lowercase();
    for bad in ["remix", "live", "cover", "sped up", "slowed", "karaoke", "instrumental", "8d", "nightcore", "acoustic", "clean", "radio edit", "censored", "edited"] {
        if ytl.contains(bad) && !spl.contains(bad) {
            s -= 1.0;
        }
    }
    s
}

fn match_one(sp: &SpTrack) -> Option<Track> {
    let artist = sp.artists.first().cloned().unwrap_or_default();
    let q = format!("{artist} {}", core_title(&sp.title));
    let results = crate::tools::ytmusic_search(&q, 8).or_else(|_| crate::tools::search(&q, crate::tools::Platform::YouTube, 6)).ok()?;
    let best = results.into_iter().map(|t| (score(sp, &t), t)).max_by(|a, b| a.0.total_cmp(&b.0))?;
    if best.0 < 1.0 {
        return None;
    }
    let mut t = best.1;
    // Keep Spotify's clean metadata and square cover art; play the YouTube Music audio.
    t.title = sp.title.clone();
    t.artist = sp.artists.join(", ");
    if let Some(c) = &sp.cover {
        t.thumbnail = Some(c.clone());
    }
    Some(t)
}

/// Import a Spotify link: returns (name, matched tracks, titles that couldn't be matched).
pub fn import(url: &str, progress: impl Fn(usize, usize) + Sync) -> Result<(String, Vec<Track>, Vec<String>)> {
    let (name, sp) = fetch(url)?;
    let total = sp.len();
    progress(0, total);
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Track>>> = Mutex::new(vec![None; total]);
    std::thread::scope(|s| {
        for _ in 0..8.min(total) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= total {
                    break;
                }
                let m = match_one(&sp[i]);
                results.lock().unwrap()[i] = m;
                let d = done.fetch_add(1, Ordering::SeqCst) + 1;
                progress(d, total);
            });
        }
    });
    let results = results.into_inner().unwrap();
    let mut missing = Vec::new();
    let mut tracks = Vec::new();
    for (sp, r) in sp.iter().zip(results) {
        match r {
            Some(t) if !tracks.iter().any(|x: &Track| x.id == t.id) => tracks.push(t),
            Some(_) => {}
            None => missing.push(format!("{} — {}", sp.artists.join(", "), sp.title)),
        }
    }
    Ok((name, tracks, missing))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_links() {
        assert_eq!(parse_url("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abc"), Some(("playlist".into(), "37i9dQZF1DXcBWIGoYBM5M".into())));
        assert_eq!(parse_url("https://open.spotify.com/intl-de/album/4m2880jivSbbyEGAKfITCa"), Some(("album".into(), "4m2880jivSbbyEGAKfITCa".into())));
        assert_eq!(parse_url("spotify:track:0DiWol3AO6WpXZgp0goxAV"), Some(("track".into(), "0DiWol3AO6WpXZgp0goxAV".into())));
        assert!(parse_url("https://example.com/playlist/x").is_none());
    }

    #[test]
    fn prefers_the_real_song() {
        let sp = SpTrack { title: "One More Time - Remastered".into(), artists: vec!["Daft Punk".into()], duration: 320.0, cover: None, explicit: None };
        let mk = |t: &str, a: &str, d: f64| Track { title: t.into(), artist: a.into(), duration: d, ..Default::default() };
        let real = score(&sp, &mk("One More Time", "Daft Punk", 321.0));
        let remix = score(&sp, &mk("One More Time (Remix)", "Daft Punk", 410.0));
        let other = score(&sp, &mk("One More Time", "Someone Else", 200.0));
        assert!(real > remix && real > other, "{real} {remix} {other}");
        assert!(real >= 1.0);
    }

    #[test]
    fn explicit_original_beats_clean_edit() {
        let sp = SpTrack { title: "Money Trees".into(), artists: vec!["Kendrick Lamar".into()], duration: 386.0, cover: None, explicit: Some(true) };
        let mk = |e: bool| Track { title: "Money Trees (feat. Jay Rock)".into(), artist: "Kendrick Lamar".into(), duration: 387.0, explicit: e, ..Default::default() };
        assert!(score(&sp, &mk(true)) > score(&sp, &mk(false)) + 1.5);
        let radio = Track { title: "Money Trees (Radio Edit)".into(), ..mk(true) };
        assert!(score(&sp, &mk(true)) > score(&sp, &radio));
    }

    #[test]
    fn search_results_swap_clean_for_explicit_twin() {
        let mk = |id: &str, t: &str, e: bool| Track { id: id.into(), title: t.into(), artist: "Kendrick Lamar".into(), duration: 387.0, explicit: e, ..Default::default() };
        let r = crate::tools::prefer_explicit(vec![mk("clean", "Money Trees", false), mk("other", "HUMBLE.", true), mk("expl", "Money Trees", true)]);
        let ids: Vec<&str> = r.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["expl", "other"]);
    }
}
