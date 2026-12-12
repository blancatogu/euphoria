//! Discord Rich Presence over Discord's local IPC socket (no SDK needed).
//!
//! Frames are `[opcode u32 LE][length u32 LE][json]` on the named pipe
//! `\\.\pipe\discord-ipc-N` (Windows) or the `discord-ipc-N` unix socket.

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub url: Option<String>,
    pub image: Option<String>,
    pub playing: bool,
    /// Unix ms when the song (virtually) started, and when it ends.
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub source: String,
}

enum Msg {
    Config { enabled: bool, client_id: String },
    Set(Option<Presence>),
}

pub struct Discord {
    tx: Sender<Msg>,
    pub status: Arc<Mutex<String>>,
    last_sent: Option<Presence>,
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

fn open_pipe() -> Option<Box<dyn Pipe>> {
    for i in 0..10 {
        #[cfg(windows)]
        {
            let path = format!(r"\\.\pipe\discord-ipc-{i}");
            if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(&path) {
                return Some(Box::new(f));
            }
        }
        #[cfg(unix)]
        {
            let dirs = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().filter_map(|k| std::env::var(k).ok()).chain(std::iter::once("/tmp".to_string()));
            for d in dirs {
                for sub in ["", "app/com.discordapp.Discord/", "snap.discord/", ".flatpak/com.discordapp.Discord/xdg-run/"] {
                    if let Ok(s) = std::os::unix::net::UnixStream::connect(format!("{d}/{sub}discord-ipc-{i}")) {
                        return Some(Box::new(s));
                    }
                }
            }
        }
    }
    None
}

fn write_frame(p: &mut dyn Pipe, op: u32, payload: &Value) -> std::io::Result<()> {
    let body = payload.to_string().into_bytes();
    let mut buf = Vec::with_capacity(8 + body.len());
    buf.extend_from_slice(&op.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    p.write_all(&buf)?;
    p.flush()
}

fn read_frame(p: &mut dyn Pipe) -> std::io::Result<(u32, Value)> {
    let mut head = [0u8; 8];
    p.read_exact(&mut head)?;
    let op = u32::from_le_bytes(head[..4].try_into().unwrap());
    let len = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
    let mut body = vec![0u8; len.min(1 << 20)];
    p.read_exact(&mut body)?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// Discord requires 2..=128 characters for text fields.
fn field(s: &str) -> String {
    let mut s: String = s.trim().chars().take(128).collect();
    while s.chars().count() < 2 {
        s.push(' ');
    }
    s
}

pub fn activity_json(p: &Presence) -> Value {
    let mut act = json!({
        "type": 2, // "Listening to"
        "details": field(&p.title),
        "state": field(&if p.playing { format!("by {}", p.artist) } else { format!("Paused · {}", p.artist) }),
        "assets": {
            "large_text": field(if p.album.is_empty() { "euphoria" } else { &p.album }),
            "small_image": "logo",
            "small_text": field(&format!("euphoria · {}", p.source)),
        },
    });
    // Cover art when it's on the web; otherwise the euphoria logo (art asset "logo").
    match p.image.as_ref().filter(|u| u.starts_with("https://")) {
        Some(img) => act["assets"]["large_image"] = json!(img),
        None => {
            act["assets"]["large_image"] = json!("logo");
            act["assets"].as_object_mut().map(|m| m.remove("small_image"));
        }
    }
    if p.playing {
        let mut ts = json!({ "start": p.start_ms });
        if let Some(e) = p.end_ms {
            ts["end"] = json!(e);
        }
        act["timestamps"] = ts;
    }
    if let Some(u) = p.url.as_ref().filter(|u| u.starts_with("https://")) {
        act["buttons"] = json!([{ "label": "Listen along", "url": u }]);
    }
    act
}

impl Discord {
    pub fn new() -> Self {
        let (tx, rx) = unbounded();
        let status = Arc::new(Mutex::new("Off".to_string()));
        let st = status.clone();
        std::thread::Builder::new().name("euphoria-discord".into()).spawn(move || worker(rx, st)).expect("spawn discord");
        Self { tx, status, last_sent: None }
    }

    pub fn configure(&self, enabled: bool, client_id: &str) {
        let _ = self.tx.send(Msg::Config { enabled, client_id: client_id.trim().to_string() });
    }

    /// Update the presence; only sends when something meaningfully changed.
    pub fn set(&mut self, p: Option<Presence>) {
        let same = match (&self.last_sent, &p) {
            (None, None) => true,
            (Some(a), Some(b)) => a.title == b.title && a.artist == b.artist && a.playing == b.playing && (a.start_ms - b.start_ms).abs() < 2500 && a.image == b.image,
            _ => false,
        };
        if !same {
            self.last_sent = p.clone();
            let _ = self.tx.send(Msg::Set(p));
        }
    }

    pub fn reset(&mut self) {
        self.last_sent = None;
    }
}

fn worker(rx: Receiver<Msg>, status: Arc<Mutex<String>>) {
    let mut enabled = false;
    let mut client_id = String::new();
    let mut want: Option<Presence> = None;
    let mut dirty = false;
    let mut pipe: Option<Box<dyn Pipe>> = None;
    let mut last_try = Instant::now() - Duration::from_secs(60);
    let mut nonce = 0u64;
    let set_status = |s: &str| *status.lock() = s.to_string();

    loop {
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Msg::Config { enabled: e, client_id: id }) => {
                if id != client_id || e != enabled {
                    pipe = None; // reconnect with the new settings
                    last_try = Instant::now() - Duration::from_secs(60);
                }
                enabled = e;
                client_id = id;
                dirty = true;
            }
            Ok(Msg::Set(p)) => {
                want = p;
                dirty = true;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        if !enabled || client_id.is_empty() {
            if let Some(mut p) = pipe.take() {
                let _ = write_frame(p.as_mut(), 2, &json!({})); // close
            }
            set_status(if !enabled { "Off" } else { "Add your Discord application ID" });
            continue;
        }

        if pipe.is_none() && last_try.elapsed() > Duration::from_secs(10) {
            last_try = Instant::now();
            match open_pipe() {
                None => set_status("Discord isn't running"),
                Some(mut p) => {
                    let hello = json!({ "v": 1, "client_id": client_id });
                    match write_frame(p.as_mut(), 0, &hello).and_then(|_| read_frame(p.as_mut())) {
                        Ok((1, v)) if v.get("evt").and_then(|e| e.as_str()) == Some("READY") => {
                            let user = v.pointer("/data/user/username").and_then(|u| u.as_str()).unwrap_or("you");
                            set_status(&format!("Connected as {user}"));
                            pipe = Some(p);
                            dirty = true;
                        }
                        Ok((_, v)) => {
                            let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("handshake refused");
                            set_status(&format!("Discord said: {msg}"));
                        }
                        Err(e) => set_status(&format!("Couldn't talk to Discord: {e}")),
                    }
                }
            }
        }

        if dirty {
            if let Some(p) = pipe.as_mut() {
                nonce += 1;
                let activity = want.as_ref().map(activity_json).unwrap_or(Value::Null);
                let cmd = json!({ "cmd": "SET_ACTIVITY", "args": { "pid": std::process::id(), "activity": activity }, "nonce": nonce.to_string() });
                match write_frame(p.as_mut(), 1, &cmd).and_then(|_| read_frame(p.as_mut())) {
                    Ok((_, v)) if v.get("evt").and_then(|e| e.as_str()) == Some("ERROR") => {
                        let msg = v.pointer("/data/message").and_then(|m| m.as_str()).unwrap_or("rejected");
                        set_status(&format!("Discord rejected the status: {msg}"));
                        dirty = false;
                    }
                    Ok(_) => dirty = false,
                    Err(_) => {
                        pipe = None;
                        set_status("Lost connection to Discord, retrying…");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_shape() {
        let p = Presence {
            title: "X".into(),
            artist: "Daft Punk".into(),
            album: String::new(),
            url: Some("https://music.youtube.com/watch?v=abc".into()),
            image: Some("file://C:/a.jpg".into()),
            playing: true,
            start_ms: 1000,
            end_ms: Some(5000),
            source: "YouTube Music".into(),
        };
        let a = activity_json(&p);
        assert_eq!(a["type"], 2);
        assert_eq!(a["details"].as_str().unwrap().chars().count(), 2); // padded to Discord's minimum
        assert_eq!(a["timestamps"]["end"], 5000);
        assert_eq!(a["assets"]["large_image"], "logo"); // local covers can't be shown; use the logo
        assert_eq!(a["buttons"][0]["url"], "https://music.youtube.com/watch?v=abc");
        let paused = activity_json(&Presence { playing: false, ..p });
        assert!(paused.get("timestamps").is_none());
        assert!(paused["state"].as_str().unwrap().starts_with("Paused"));
    }
}
