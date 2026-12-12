//! Tracks, playlists, favorites, history and local-folder scanning.

use crate::util::{is_audio_file, load_json, now_millis, save_json};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Track {
    /// `file:<path>`, `yt:<id>` or `sc:<id>`.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
    pub path: Option<PathBuf>,
    pub url: Option<String>,
    pub thumbnail: Option<String>,
    pub platform: String,
    pub added: u64,
    /// Marked explicit by the source (YouTube Music / Spotify).
    pub explicit: bool,
}

impl Track {
    pub fn from_file(path: &Path) -> Track {
        let meta = read_tags(path);
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Unknown").to_string();
        let (mut artist, mut title) = match stem.split_once(" - ") {
            Some((a, t)) => (a.trim().to_string(), t.trim().to_string()),
            None => (String::new(), stem.clone()),
        };
        // Strip "001 - " numbering from playlist downloads.
        if artist.chars().all(|c| c.is_ascii_digit()) && !artist.is_empty() {
            if let Some((a, t)) = title.clone().split_once(" - ") {
                artist = a.to_string();
                title = t.to_string();
            } else {
                artist.clear();
            }
        }
        Track {
            id: format!("file:{}", path.display()),
            title: meta.title.unwrap_or(title),
            artist: meta.artist.unwrap_or(if artist.is_empty() { "Unknown artist".into() } else { artist }),
            album: meta.album.unwrap_or_default(),
            duration: meta.duration.unwrap_or(0.0),
            path: Some(path.to_path_buf()),
            url: None,
            thumbnail: meta.cover.map(|p| format!("file://{}", p.display())),
            platform: "local".into(),
            added: now_millis(),
            explicit: false,
        }
    }

    pub fn display(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} — {}", self.artist, self.title)
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub tracks: Vec<Track>,
    /// Source URL when imported, so it can be re-synced.
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub folders: Vec<PathBuf>,
    pub favorites: Vec<Track>,
    pub playlists: Vec<Playlist>,
    pub history: Vec<Track>,
    /// Remote track id -> local downloaded file.
    pub downloaded: HashMap<String, PathBuf>,
}

impl Library {
    pub fn load() -> Self {
        let mut lib: Library = load_json("library.json");
        lib.downloaded.retain(|_, p| p.exists());
        lib
    }

    pub fn save(&self) {
        save_json("library.json", self);
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|t| t.id == id)
    }

    pub fn toggle_favorite(&mut self, t: &Track) {
        if let Some(i) = self.favorites.iter().position(|x| x.id == t.id) {
            self.favorites.remove(i);
        } else {
            self.favorites.insert(0, t.clone());
        }
        self.save();
    }

    pub fn push_history(&mut self, t: &Track) {
        self.history.retain(|x| x.id != t.id);
        self.history.insert(0, t.clone());
        self.history.truncate(200);
        self.save();
    }

    pub fn add_local(&mut self, t: Track) -> bool {
        if self.tracks.iter().any(|x| x.id == t.id) {
            return false;
        }
        self.tracks.insert(0, t);
        true
    }

    /// Local file to play for this track, if one exists.
    pub fn local_file_for(&self, t: &Track) -> Option<PathBuf> {
        if let Some(p) = &t.path {
            if p.exists() {
                return Some(p.clone());
            }
        }
        self.downloaded.get(&t.id).filter(|p| p.exists()).cloned()
    }

    pub fn remove_missing(&mut self) -> usize {
        let before = self.tracks.len();
        self.tracks.retain(|t| t.path.as_ref().map(|p| p.exists()).unwrap_or(true));
        before - self.tracks.len()
    }
}

/// Recursively collect audio files under `dir`.
pub fn scan_folder(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if is_audio_file(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[derive(Default)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<f64>,
    /// Embedded cover art, extracted to euphoria's covers folder.
    pub cover: Option<PathBuf>,
}

pub fn read_tags(path: &Path) -> Tags {
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::{MetadataOptions, StandardTagKey};
    use symphonia::core::probe::Hint;

    let mut tags = Tags::default();
    let Ok(file) = std::fs::File::open(path) else { return tags };
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let Ok(mut probed) = symphonia::default::get_probe().format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default()) else {
        return tags;
    };
    let cover_key = crate::util::hash_str(&path.display().to_string());
    let mut apply = |rev: &symphonia::core::meta::MetadataRevision| {
        if tags.cover.is_none() {
            if let Some(v) = rev.visuals().iter().max_by_key(|v| v.data.len()) {
                let ext = if v.media_type.contains("png") { "png" } else { "jpg" };
                let out = crate::util::covers_dir().join(format!("{cover_key}.{ext}"));
                if out.exists() || std::fs::write(&out, &v.data).is_ok() {
                    tags.cover = Some(out);
                }
            }
        }
        for tag in rev.tags() {
            let val = tag.value.to_string();
            if val.trim().is_empty() {
                continue;
            }
            match tag.std_key {
                Some(StandardTagKey::TrackTitle) => tags.title = Some(val),
                Some(StandardTagKey::Artist) => tags.artist = Some(val),
                Some(StandardTagKey::AlbumArtist) if tags.artist.is_none() => tags.artist = Some(val),
                Some(StandardTagKey::Album) => tags.album = Some(val),
                _ => {}
            }
        }
    };
    if let Some(m) = probed.metadata.get() {
        if let Some(rev) = m.current() {
            apply(rev);
        }
    }
    if let Some(rev) = probed.format.metadata().current() {
        apply(rev);
    }
    if let Some(t) = probed.format.default_track() {
        if let (Some(n), Some(sr)) = (t.codec_params.n_frames, t.codec_params.sample_rate) {
            tags.duration = Some(n as f64 / sr as f64);
        }
    }
    tags
}
