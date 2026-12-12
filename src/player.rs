//! Playback engine.
//!
//! A producer thread pulls decoded audio from the current [`Source`], runs it
//! through the DSP [`Pipeline`] and keeps a ~120 ms ring buffer topped up.
//! The real-time cpal callback only copies from that ring, so effects changes
//! are heard almost immediately and decoding can never stall the audio device.

use crate::dsp::{Frame, Pipeline};
use crate::presets::AudioSettings;
use crate::source::{open_file, FfmpegSource, Source};
use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum PlaySource {
    File(PathBuf),
    Remote { page_url: String, id: String },
}

pub enum Cmd {
    Load { src: PlaySource, duration: f64, start: f64, autoplay: bool, token: u64 },
    Play,
    Pause,
    Seek(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Loading,
    Playing,
    Paused,
    Ended,
    Error,
}

pub const SCOPE_LEN: usize = 2048;

pub struct Shared {
    pub status: Mutex<Status>,
    pub position: Mutex<f64>,
    pub duration: Mutex<f64>,
    pub error: Mutex<Option<String>>,
    pub settings: Mutex<AudioSettings>,
    volume: AtomicU32,
    pub muted: AtomicBool,
    paused: AtomicBool,
    ring: Mutex<VecDeque<Frame>>,
    pub scope: Mutex<VecDeque<f32>>,
    /// Token of the load the status refers to (so the UI ignores stale "Ended").
    pub token: AtomicU64,
    pub out_sr: u32,
    /// Set when the device disappears (unplugged headphones, etc.).
    pub device_lost: AtomicBool,
}

impl Shared {
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }
}

pub struct Player {
    tx: Sender<Cmd>,
    pub shared: Arc<Shared>,
    next_token: u64,
    _stream: Option<cpal::Stream>,
    pub device_name: String,
}

/// Names of the available output devices (for the Settings picker).
pub fn output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut names: Vec<String> = host.output_devices().map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default();
    names.dedup();
    names
}

pub fn default_output_name() -> Option<String> {
    cpal::default_host().default_output_device().and_then(|d| d.name().ok())
}

impl Player {
    /// Open `device` by name, or the system default when None (or not found).
    pub fn new(ctx: eframe::egui::Context, device: Option<&str>) -> Self {
        let host = cpal::default_host();
        let wanted = device.and_then(|name| host.output_devices().ok()?.find(|d| d.name().ok().as_deref() == Some(name)));
        let missing = device.is_some() && wanted.is_none();
        let device = wanted.or_else(|| host.default_output_device());
        let config = device.as_ref().and_then(|d| d.default_output_config().ok());
        let out_sr = config.as_ref().map(|c| c.sample_rate().0).unwrap_or(48000);
        let device_name = device.as_ref().and_then(|d| d.name().ok()).unwrap_or_else(|| "no output device".into());

        let shared = Arc::new(Shared {
            status: Mutex::new(Status::Idle),
            position: Mutex::new(0.0),
            duration: Mutex::new(0.0),
            error: Mutex::new(None),
            settings: Mutex::new(AudioSettings::default()),
            volume: AtomicU32::new(0.8f32.to_bits()),
            muted: AtomicBool::new(false),
            paused: AtomicBool::new(true),
            ring: Mutex::new(VecDeque::with_capacity(out_sr as usize)),
            scope: Mutex::new(VecDeque::from(vec![0.0; SCOPE_LEN])),
            token: AtomicU64::new(0),
            out_sr,
            device_lost: AtomicBool::new(false),
        });
        if missing {
            *shared.error.lock() = Some("Saved output device isn't available; using the system default".into());
        }

        let stream = match (device, config) {
            (Some(dev), Some(cfg)) => {
                let res = match cfg.sample_format() {
                    cpal::SampleFormat::F32 => build_stream::<f32>(&dev, &cfg.into(), shared.clone()),
                    cpal::SampleFormat::I16 => build_stream::<i16>(&dev, &cfg.into(), shared.clone()),
                    cpal::SampleFormat::U16 => build_stream::<u16>(&dev, &cfg.into(), shared.clone()),
                    cpal::SampleFormat::I32 => build_stream::<i32>(&dev, &cfg.into(), shared.clone()),
                    other => Err(anyhow!("unsupported sample format {other:?}")),
                };
                match res {
                    Ok(s) => {
                        let _ = s.play();
                        Some(s)
                    }
                    Err(e) => {
                        *shared.error.lock() = Some(format!("Audio output failed: {e}"));
                        None
                    }
                }
            }
            _ => {
                *shared.error.lock() = Some("No audio output device found".into());
                None
            }
        };

        let (tx, rx) = unbounded();
        let sh = shared.clone();
        std::thread::Builder::new()
            .name("euphoria-producer".into())
            .spawn(move || producer(sh, rx, ctx))
            .expect("spawn producer");

        Self { tx, shared, next_token: 0, _stream: stream, device_name }
    }

    pub fn load(&mut self, src: PlaySource, duration: f64, start: f64, autoplay: bool) -> u64 {
        self.next_token += 1;
        let token = self.next_token;
        *self.shared.status.lock() = Status::Loading;
        *self.shared.position.lock() = start;
        *self.shared.duration.lock() = duration;
        self.shared.token.store(token, Ordering::SeqCst);
        let _ = self.tx.send(Cmd::Load { src, duration, start, autoplay, token });
        token
    }
    pub fn play(&self) {
        let _ = self.tx.send(Cmd::Play);
    }
    pub fn pause(&self) {
        let _ = self.tx.send(Cmd::Pause);
    }
    pub fn seek(&self, t: f64) {
        *self.shared.position.lock() = t;
        let _ = self.tx.send(Cmd::Seek(t));
    }
    pub fn set_volume(&self, v: f32) {
        self.shared.volume.store(v.clamp(0.0, crate::dsp::MAX_VOLUME).to_bits(), Ordering::Relaxed);
    }
    pub fn set_settings(&self, s: &AudioSettings) {
        *self.shared.settings.lock() = s.clone();
    }
    pub fn status(&self) -> Status {
        *self.shared.status.lock()
    }
    pub fn position(&self) -> f64 {
        *self.shared.position.lock()
    }
    pub fn duration(&self) -> f64 {
        *self.shared.duration.lock()
    }
    pub fn take_error(&self) -> Option<String> {
        self.shared.error.lock().take()
    }
}

fn build_stream<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, shared: Arc<Shared>) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = cfg.channels as usize;
    let lost = shared.clone();
    let mut gain = 0.0f32;
    let mut safety = crate::dsp::SafetyLimiter::new(cfg.sample_rate.0 as f32);
    let stream = dev.build_output_stream(
        cfg,
        move |data: &mut [T], _| {
            let paused = shared.paused.load(Ordering::Relaxed);
            let v = if shared.muted.load(Ordering::Relaxed) { 0.0 } else { shared.volume() };
            let target = crate::dsp::volume_gain(v);
            let mut ring = if paused { None } else { shared.ring.try_lock() };
            let mut scope = shared.scope.try_lock();
            for frame in data.chunks_mut(channels) {
                gain += (target - gain) * 0.002; // ~10 ms smoothing
                let f = ring.as_mut().and_then(|r| r.pop_front()).unwrap_or([0.0, 0.0]);
                let [l, r] = safety.process([f[0] * gain, f[1] * gain]);
                if let Some(sc) = scope.as_mut() {
                    sc.pop_front();
                    sc.push_back((f[0] + f[1]) * 0.5);
                }
                match channels {
                    1 => frame[0] = T::from_sample((l + r) * 0.5),
                    _ => {
                        frame[0] = T::from_sample(l);
                        frame[1] = T::from_sample(r);
                        for s in frame.iter_mut().skip(2) {
                            *s = T::from_sample(0.0);
                        }
                    }
                }
            }
        },
        move |e| {
            eprintln!("[euphoria] audio stream error: {e}");
            if matches!(e, cpal::StreamError::DeviceNotAvailable) {
                lost.device_lost.store(true, Ordering::SeqCst);
            }
        },
        None,
    )?;
    Ok(stream)
}

fn cache_path_for(id: &str) -> PathBuf {
    crate::util::cache_dir().join(format!("{}.m4a", crate::util::hash_str(id)))
}

/// Fallback when ffmpeg is unavailable: fetch an AAC copy into the cache.
fn cache_download(page_url: &str, id: &str) -> Result<PathBuf> {
    let dest = cache_path_for(id);
    if dest.exists() {
        return Ok(dest);
    }
    let tmpl = dest.with_extension("%(ext)s");
    crate::tools::run_ytdlp(&[
        "-f",
        "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]",
        "--no-playlist",
        "-o",
        &tmpl.display().to_string(),
        page_url,
    ])?;
    if dest.exists() {
        Ok(dest)
    } else {
        Err(anyhow!("this track has no AAC stream; install ffmpeg to play it"))
    }
}

pub fn open_source(src: &PlaySource, duration: f64) -> Result<Box<dyn Source>> {
    match src {
        PlaySource::File(p) => open_file(p),
        PlaySource::Remote { page_url, id } => {
            let cached = cache_path_for(id);
            if cached.exists() {
                return open_file(&cached);
            }
            match crate::tools::ffmpeg() {
                Some(ff) => {
                    let dur = (duration > 0.0).then_some(duration);
                    let url = crate::tools::resolve_stream(page_url)?;
                    let mut s = FfmpegSource::open(ff.clone(), url, dur)?;
                    // Expired or rejected signed URLs give no audio; re-resolve and retry.
                    let mut attempt = 0;
                    while !s.prime() {
                        attempt += 1;
                        if attempt > 2 {
                            return Err(anyhow!("the stream returned no audio (try again, or download the track)"));
                        }
                        crate::tools::forget_stream(page_url);
                        std::thread::sleep(Duration::from_millis(300 * attempt));
                        // Try a different YouTube player client; its links come from elsewhere.
                        let url = crate::tools::resolve_stream_with(page_url, attempt as usize)?;
                        s = FfmpegSource::open(ff.clone(), url, dur)?;
                    }
                    Ok(Box::new(s))
                }
                None => open_file(&cache_download(page_url, id)?),
            }
        }
    }
}

fn producer(sh: Arc<Shared>, rx: Receiver<Cmd>, ctx: eframe::egui::Context) {
    let out_sr = sh.out_sr as f32;
    let target_frames = (out_sr * 0.12) as usize;
    let mut pipe = Pipeline::new(out_sr);
    let mut source: Option<Box<dyn Source>> = None;
    let mut src_time = 0.0f64;
    let mut eof = false;
    let mut playing = false;
    let mut src_buf: Vec<Frame> = Vec::with_capacity(8192);
    let mut out_buf: Vec<Frame> = Vec::with_capacity(16384);
    let set_status = |s: Status| {
        *sh.status.lock() = s;
        ctx.request_repaint();
    };

    let mut pending: Option<Cmd> = None;
    loop {
        let busy = playing && source.is_some() && !eof;
        let cmd = if let Some(c) = pending.take() {
            Some(c)
        } else if busy {
            // Stop when the Player is dropped (e.g. switching output device).
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(crossbeam_channel::TryRecvError::Empty) => None,
                Err(crossbeam_channel::TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };

        if let Some(cmd) = cmd {
            match cmd {
                Cmd::Load { src, duration, start, autoplay, token } => {
                    sh.paused.store(true, Ordering::SeqCst);
                    sh.ring.lock().clear();
                    source = None;
                    playing = false;
                    let result = open_source(&src, duration);
                    // A newer load arrived while we were resolving: drop this one.
                    if sh.token.load(Ordering::SeqCst) != token {
                        continue;
                    }
                    match result {
                        Ok(mut s) => {
                            if start > 0.0 {
                                let _ = s.seek(start);
                            }
                            let d = s.duration().filter(|d| *d > 0.0).unwrap_or(duration);
                            *sh.duration.lock() = d;
                            source = Some(s);
                            src_time = start;
                            eof = false;
                            pipe.reset();
                            playing = autoplay;
                            sh.paused.store(!autoplay, Ordering::SeqCst);
                            set_status(if autoplay { Status::Playing } else { Status::Paused });
                        }
                        Err(e) => {
                            *sh.error.lock() = Some(format!("{e:#}"));
                            set_status(Status::Error);
                        }
                    }
                }
                Cmd::Play => {
                    if let Some(s) = source.as_mut() {
                        if *sh.status.lock() == Status::Ended {
                            let _ = s.seek(0.0);
                            src_time = 0.0;
                            eof = false;
                            pipe.reset();
                        }
                        playing = true;
                        sh.paused.store(false, Ordering::SeqCst);
                        set_status(Status::Playing);
                    }
                }
                Cmd::Pause => {
                    if source.is_some() {
                        playing = false;
                        sh.paused.store(true, Ordering::SeqCst);
                        set_status(Status::Paused);
                    }
                }
                Cmd::Seek(t) => {
                    // Coalesce a burst of seeks (dragging the bar) into the last one.
                    let mut t = t;
                    while let Ok(next) = rx.try_recv() {
                        match next {
                            Cmd::Seek(n) => t = n,
                            other => {
                                pending = Some(other);
                                break;
                            }
                        }
                    }
                    if let Some(s) = source.as_mut() {
                        match s.seek(t) {
                            Ok(()) => {
                                sh.ring.lock().clear();
                                pipe.reset();
                                src_time = t;
                                eof = false;
                                if *sh.status.lock() == Status::Ended {
                                    playing = true;
                                    sh.paused.store(false, Ordering::SeqCst);
                                    set_status(Status::Playing);
                                }
                            }
                            Err(e) => *sh.error.lock() = Some(format!("Seek failed: {e}")),
                        }
                    }
                }
            }
            continue;
        }

        let settings = sh.settings.lock().clone();
        let ring_len = sh.ring.lock().len();

        if let Some(src) = source.as_mut() {
            let src_sr = src.sample_rate() as f32;
            if playing && !eof && ring_len < target_frames {
                src_buf.clear();
                match src.read(&mut src_buf) {
                    Ok(more) => {
                        src_time += src_buf.len() as f64 / src_sr as f64;
                        if !more {
                            eof = true;
                            // Flush the resampler/stretcher tails.
                            src_buf.extend(std::iter::repeat([0.0; 2]).take(src_sr as usize / 5));
                        }
                    }
                    Err(e) => {
                        *sh.error.lock() = Some(format!("Playback error: {e:#}"));
                        eof = true;
                    }
                }
                out_buf.clear();
                pipe.process(&src_buf, src_sr, &settings, &mut out_buf);
                sh.ring.lock().extend(out_buf.iter().copied());
            } else if playing && !eof {
                std::thread::sleep(Duration::from_millis(4));
            }

            let buffered = ring_len as f64 / out_sr as f64 * settings.tempo() + pipe.latency_secs(src_sr, &settings);
            let pos = (src_time - buffered).max(0.0);
            let dur = *sh.duration.lock();
            *sh.position.lock() = if dur > 0.0 { pos.min(dur) } else { pos };

            if eof && playing && sh.ring.lock().is_empty() {
                playing = false;
                sh.paused.store(true, Ordering::SeqCst);
                set_status(Status::Ended);
            }
        }
    }
}
