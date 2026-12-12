use serde::{de::DeserializeOwned, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn fmt_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".into();
    }
    let s = secs as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn fmt_bytes(b: f64) -> String {
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{b:.0} B")
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Short stable hash for cache file names.
pub fn hash_str(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// A command that never flashes a console window on Windows and talks UTF-8.
pub fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1");
    c
}

// ------------------------------------------------------------------ paths

fn ensure(p: PathBuf) -> PathBuf {
    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn data_dir() -> PathBuf {
    // Tests never touch the real data folder.
    if cfg!(test) {
        return ensure(std::env::temp_dir().join("euphoria-test-data"));
    }
    if let Ok(d) = std::env::var("EUPHORIA_DATA_DIR").or_else(|_| std::env::var("RIFF_DATA_DIR")) {
        return ensure(PathBuf::from(d));
    }
    ensure(dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("Euphoria"))
}

/// Called once at startup: carry data over from the pre-rebrand folder (Riff-rs).
pub fn migrate_data_dir() {
    if std::env::var_os("EUPHORIA_DATA_DIR").is_some() || std::env::var_os("RIFF_DATA_DIR").is_some() {
        return;
    }
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    migrate_from_old_name(&base.join("Riff-rs"), &base.join("Euphoria"));
}

/// Move the old data folder to the new name (or merge it into a new folder that
/// has no library yet), then rewrite the cover-art paths stored in the JSON files.
fn migrate_from_old_name(old: &Path, new: &Path) {
    if !old.is_dir() || new.join("library.json").exists() {
        return;
    }
    if !new.exists() {
        if std::fs::rename(old, new).is_err() {
            return;
        }
    } else {
        let Ok(entries) = std::fs::read_dir(old) else { return };
        for e in entries.flatten() {
            let dest = new.join(e.file_name());
            if !dest.exists() {
                let _ = std::fs::rename(e.path(), dest);
            }
        }
        let _ = std::fs::remove_dir(old); // only succeeds if everything moved
    }
    let esc = |p: &Path| serde_json::to_string(&p.display().to_string()).unwrap_or_default().trim_matches('"').to_string();
    let (from, to) = (esc(old), esc(new));
    for f in ["library.json", "settings.json"] {
        let path = new.join(f);
        if let Ok(s) = std::fs::read_to_string(&path) {
            let _ = std::fs::write(&path, s.replace(&from, &to));
        }
    }
}

pub fn bin_dir() -> PathBuf {
    ensure(data_dir().join("bin"))
}

pub fn cache_dir() -> PathBuf {
    ensure(data_dir().join("cache"))
}

pub fn covers_dir() -> PathBuf {
    ensure(data_dir().join("covers"))
}

pub fn lyrics_dir() -> PathBuf {
    ensure(data_dir().join("lyrics"))
}

pub fn default_download_dir() -> PathBuf {
    dirs::audio_dir()
        .or_else(dirs::download_dir)
        .unwrap_or_else(data_dir)
        .join("Euphoria")
}

pub fn load_json<T: DeserializeOwned + Default>(name: &str) -> T {
    let path = data_dir().join(name);
    match std::fs::read_to_string(&path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
            eprintln!("[euphoria] {name} is unreadable ({e}); keeping a backup and starting fresh");
            let _ = std::fs::copy(&path, path.with_extension("json.bak"));
            T::default()
        }),
        Err(_) => T::default(),
    }
}

pub fn save_json<T: Serialize>(name: &str, value: &T) {
    let path = data_dir().join(name);
    let tmp = path.with_extension("json.tmp");
    if let Ok(s) = serde_json::to_string_pretty(value) {
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub fn open_in_file_manager(path: &Path) {
    #[cfg(windows)]
    let _ = Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(path).spawn();
}

pub const AUDIO_EXTS: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac", "opus", "webm", "aiff", "aif", "alac", "wv", "mka"];

pub fn is_audio_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrates_old_data_folder_and_cover_paths() {
        let root = std::env::temp_dir().join(format!("euphoria-mig-{}", now_millis()));
        let (old, new) = (root.join("Riff-rs"), root.join("Euphoria"));
        std::fs::create_dir_all(old.join("covers")).unwrap();
        let cover = old.join("covers").join("abc.jpg");
        let lib = serde_json::json!({ "tracks": [{ "thumbnail": format!("file://{}", cover.display()) }] });
        std::fs::write(old.join("library.json"), lib.to_string()).unwrap();
        migrate_from_old_name(&old, &new);
        assert!(!old.exists() && new.join("covers").is_dir());
        let s = std::fs::read_to_string(new.join("library.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        let thumb = v["tracks"][0]["thumbnail"].as_str().unwrap();
        assert_eq!(thumb, format!("file://{}", new.join("covers").join("abc.jpg").display()));
        // Never clobbers a new folder that already has a library.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("library.json"), "{}").unwrap();
        migrate_from_old_name(&old, &new);
        assert!(old.exists());
        assert_ne!(std::fs::read_to_string(new.join("library.json")).unwrap(), "{}");

        // But merges into a new folder that exists without a library (e.g. created empty).
        let (old2, new2) = (root.join("Riff-rs-2"), root.join("Euphoria-2"));
        std::fs::create_dir_all(new2.join("cache")).unwrap();
        std::fs::create_dir_all(old2.join("lyrics")).unwrap();
        std::fs::write(old2.join("library.json"), lib.to_string()).unwrap();
        migrate_from_old_name(&old2, &new2);
        assert!(new2.join("library.json").exists() && new2.join("lyrics").is_dir());
        assert!(!old2.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_time(65.4), "1:05");
        assert_eq!(fmt_time(3725.0), "1:02:05");
        assert_eq!(url_encode("a b&c"), "a%20b%26c");
    }
}
