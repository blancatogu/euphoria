//! `riff doctor [--download <dir>] [--playlist <url>]`: exercises the same code
//! paths the UI uses (tool discovery, search, streaming, lyrics, downloads) and
//! reports what works.

use crate::downloader::{DownloadConfig, DownloadManager, Format, JobState};
use crate::tools::{self, Platform};
use std::time::{Duration, Instant};

fn step(name: &str, ok: bool, detail: impl AsRef<str>) -> bool {
    println!("[{}] {name}: {}", if ok { " OK " } else { "FAIL" }, detail.as_ref());
    ok
}

pub fn run(args: &[String]) -> i32 {
    let mut ok = true;
    let opt = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();

    if let Some(url) = opt("--spotify") {
        let t0 = Instant::now();
        let last = std::sync::Mutex::new(Instant::now());
        match crate::app::import_any(&url, |d, n| {
            let mut l = last.lock().unwrap();
            if l.elapsed() > Duration::from_secs(3) || d == n {
                println!("       matching {d}/{n}");
                *l = Instant::now();
            }
        }) {
            Ok(imp) => {
                let total = imp.tracks.len() + imp.missing.len();
                ok &= step("spotify import", !imp.tracks.is_empty(), format!("\"{}\": matched {}/{} in {:.1}s, {} explicit", imp.name, imp.tracks.len(), total, t0.elapsed().as_secs_f64(), imp.tracks.iter().filter(|t| t.explicit).count()));
                for t in imp.tracks.iter().take(5) {
                    println!("       ✓ {} — {}  [{}]  {}", t.artist, t.title, crate::util::fmt_time(t.duration), t.url.as_deref().unwrap_or(""));
                }
                for m in imp.missing.iter().take(5) {
                    println!("       ✗ {m}");
                }
            }
            Err(e) => ok &= step("spotify import", false, format!("{e:#}")),
        }
        return if ok { 0 } else { 1 };
    }
    // Batch: many separate jobs with default settings, like "Download all".
    // Exercise the clip editor's backend: waveform + an exact hand-picked cut.
    if let (Some(file), Some(from), Some(to)) = (opt("--clip"), opt("--from").and_then(|v| v.parse::<f64>().ok()), opt("--to").and_then(|v| v.parse::<f64>().ok())) {
        let keep = args.iter().any(|a| a == "--keep");
        let Some(ff) = tools::ffmpeg() else { return 1 };
        let src = std::path::PathBuf::from(&file);
        let t0 = Instant::now();
        let c = match crate::highlight::analyze(&ff, &src, 30.0, 900) {
            Ok(c) => c,
            Err(e) => {
                step("clip analyze", false, format!("{e:#}"));
                return 1;
            }
        };
        ok &= step("clip waveform", c.envelope.len() >= 800, format!("{} columns for {:.1}s of audio in {:.2}s; editor opens at {:.1}–{:.1}s", c.envelope.len(), c.total, t0.elapsed().as_secs_f64(), c.start, c.end));
        let pick = crate::highlight::Clip { start: from, end: to, method: "picked by you", ..c };
        match crate::highlight::cut(&ff, &src, &pick, keep) {
            Ok(out) => {
                let dur = crate::library::read_tags(&out).duration.unwrap_or(0.0);
                ok &= step("clip cut", (dur - (to - from)).abs() < 0.15, format!("{} = {dur:.2}s (asked {:.2}s), original {}", out.file_name().unwrap_or_default().to_string_lossy(), to - from, if src.exists() { "kept" } else { "removed" }));
            }
            Err(e) => ok &= step("clip cut", false, format!("{e:#}")),
        }
        return if ok { 0 } else { 1 };
    }
    let batch_src = opt("--batch").map(Ok).or_else(|| opt("--batch-search").map(Err));
    if let (Some(src), Some(dir)) = (batch_src, opt("--download")) {
        let imp = match src {
            Ok(url) => match crate::app::import_any(&url, |_, _| {}) {
                Ok(i) => i,
                Err(e) => {
                    step("batch import", false, format!("{e:#}"));
                    return 1;
                }
            },
            // "query; query; …": first YouTube Music hit for each.
            Err(qs) => crate::app::Imported {
                name: "search batch".into(),
                tracks: qs.split(';').filter_map(|q| tools::ytmusic_search(q.trim(), 3).ok()?.into_iter().next()).collect(),
                missing: Vec::new(),
            },
        };
        let mut cfg = DownloadConfig { dir: dir.into(), ..Default::default() };
        if let Some(secs) = opt("--best-part").and_then(|s| s.parse().ok()) {
            cfg.mode = crate::downloader::DlMode::BestPart;
            cfg.clip_secs = secs;
        }
        println!("[INFO] {} tracks, format {:?}, {} at once, archive {}", imp.tracks.len(), cfg.format, cfg.concurrency, cfg.skip_archived);
        let dm = DownloadManager::new(cfg, eframe::egui::Context::default());
        for t in &imp.tracks {
            dm.enqueue(t.url.as_deref().unwrap_or_default(), Some(t.clone()));
        }
        let t0 = Instant::now();
        while dm.active_count() > 0 && t0.elapsed() < Duration::from_secs(1500) {
            std::thread::sleep(Duration::from_millis(500));
        }
        let jobs = dm.jobs();
        let done = jobs.iter().filter(|j| j.state == JobState::Done).count();
        println!("[INFO] {done}/{} done in {:.0}s", jobs.len(), t0.elapsed().as_secs_f64());
        for j in &jobs {
            if let Some(c) = &j.clip {
                println!("       ✂ {}  {:.1}–{:.1}s of {:.0}s ({})  -> {}", j.title, c.start, c.end, c.total, c.method, j.files.first().map(|f| f.file_name().unwrap_or_default().to_string_lossy().into_owned()).unwrap_or_default());
            }
            if j.state != JobState::Done || j.attempts > 1 {
                println!("       {:?} after {} attempt(s): {} | {}", j.state, j.attempts, j.title, j.last_error);
            }
        }
        return if done == jobs.len() { 0 } else { 1 };
    }
    if let Some(id) = opt("--discord") {
        let mut d = crate::discord::Discord::new();
        d.configure(true, &id);
        d.set(None);
        let t0 = Instant::now();
        let mut status = String::new();
        while t0.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(300));
            status = d.status.lock().clone();
            if status != "Off" && status != "Add your Discord application ID" {
                break;
            }
        }
        println!("[INFO] discord: {status}");
        return 0;
    }

    let devs = crate::player::output_devices();
    ok &= step("audio outputs", !devs.is_empty(), format!("default: {} | all: {}", crate::player::default_output_name().unwrap_or_else(|| "none".into()), devs.join(" | ")));

    let yt = tools::find_tool("yt-dlp");
    let ff = tools::ffmpeg();
    ok &= step("yt-dlp", yt.is_some(), yt.as_ref().map(|p| format!("{} ({})", p.display(), tools::tool_version(p, "--version").unwrap_or_default())).unwrap_or("not found".into()));
    ok &= step("ffmpeg", ff.is_some(), ff.as_ref().map(|p| p.display().to_string()).unwrap_or("not found".into()));
    if yt.is_none() {
        return 1;
    }

    let mut first = None;
    for p in Platform::ALL {
        let t0 = Instant::now();
        match tools::search("daft punk one more time", p, 10) {
            Ok(r) => {
                let names: Vec<String> = r.iter().take(3).map(|t| format!("{} [{}]", t.display(), crate::util::fmt_time(t.duration))).collect();
                ok &= step(&format!("search {}", p.label()), !r.is_empty(), format!("{} results in {:.1}s: {}", r.len(), t0.elapsed().as_secs_f64(), names.join(" | ")));
                if first.is_none() && p == Platform::YouTubeMusic {
                    first = r.into_iter().next();
                }
            }
            Err(e) => ok &= step(&format!("search {}", p.label()), false, format!("{e:#}")),
        }
    }
    let Some(track) = first else { return 1 };

    // Streaming: resolve and decode two seconds, then seek.
    let t0 = Instant::now();
    let src = crate::player::PlaySource::Remote { page_url: track.url.clone().unwrap_or_default(), id: format!("doctor:{}", track.id) };
    match ff.clone() {
        Some(_) => {
            match crate::player::open_source(&src, track.duration) {
                Ok(mut s) => {
                    let mut buf = Vec::new();
                    while buf.len() < 2 * s.sample_rate() as usize {
                        if !s.read(&mut buf).unwrap_or(false) {
                            break;
                        }
                    }
                    let rms = (buf.iter().map(|f| f[0] * f[0]).sum::<f32>() / buf.len().max(1) as f32).sqrt();
                    ok &= step("stream decode", rms > 0.001, format!("first audio after {:.1}s, rms {rms:.3}", t0.elapsed().as_secs_f64()));
                    let t1 = Instant::now();
                    let _ = s.seek(60.0);
                    buf.clear();
                    let _ = s.read(&mut buf);
                    ok &= step("stream seek", !buf.is_empty(), format!("seek to 1:00 answered in {:.1}s", t1.elapsed().as_secs_f64()));
                }
                Err(e) => ok &= step("stream decode", false, format!("{e:#}")),
            }
        }
        None => ok &= step("stream", false, "ffmpeg missing"),
    }

    let t0 = Instant::now();
    match crate::lyrics::find(&track, true) {
        Some(l) => ok &= step("lyrics", true, format!("{} synced lines via {} in {:.1}s", l.synced.len(), l.source, t0.elapsed().as_secs_f64())),
        None => ok &= step("lyrics", false, "none found"),
    }

    if let Some(dir) = opt("--download") {
        let cfg = DownloadConfig { dir: dir.into(), format: Format::Mp3, skip_archived: false, ..Default::default() };
        let dm = DownloadManager::new(cfg, eframe::egui::Context::default());
        dm.enqueue(track.url.as_deref().unwrap_or_default(), Some(track.clone()));
        if let Some(pl) = opt("--playlist") {
            dm.config.lock().format = Format::M4a;
            dm.enqueue(&pl, None);
        }
        let t0 = Instant::now();
        let mut last = String::new();
        while dm.active_count() > 0 && t0.elapsed() < Duration::from_secs(600) {
            std::thread::sleep(Duration::from_millis(500));
            let line: Vec<String> = dm
                .jobs()
                .iter()
                .map(|j| match &j.state {
                    JobState::Running => format!("{:.0}% {}", j.progress * 100.0, j.item.map(|(i, n)| format!("({i}/{n})")).unwrap_or_default()),
                    s => format!("{s:?}"),
                })
                .collect();
            let line = line.join("  |  ");
            if line != last {
                println!("       {:>5.1}s  {line}", t0.elapsed().as_secs_f64());
                last = line;
            }
        }
        let mut finished = 0;
        while let Ok(crate::downloader::Finished { local, .. }) = dm.finished.try_recv() {
            finished += 1;
            println!("       + library: {} — {} [{}] {}", local.artist, local.title, crate::util::fmt_time(local.duration), local.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
        }
        for j in dm.jobs() {
            let good = j.state == JobState::Done && j.files.iter().all(|f| f.exists());
            let tags = j.files.first().map(|f| crate::library::read_tags(f)).map(|t| format!("tags: {:?} / {:?}", t.artist.unwrap_or_default(), t.title.unwrap_or_default())).unwrap_or_default();
            ok &= step(&format!("download {:?}", j.format), good, format!("{:?}, {} file(s), {tags} {}", j.state, j.files.len(), j.last_error));
        }
        ok &= step("library handoff", finished > 0, format!("{finished} track(s) reported"));
    }
    if ok {
        0
    } else {
        1
    }
}
