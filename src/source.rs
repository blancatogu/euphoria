//! Decoded audio sources: local files via symphonia, anything else via an
//! ffmpeg pipe (network streams, Opus/WebM files, exotic formats).

use crate::dsp::Frame;
use anyhow::{anyhow, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};

pub trait Source: Send {
    fn sample_rate(&self) -> u32;
    fn duration(&self) -> Option<f64>;
    /// Append decoded stereo frames. Returns Ok(false) at end of stream.
    fn read(&mut self, out: &mut Vec<Frame>) -> Result<bool>;
    fn seek(&mut self, secs: f64) -> Result<()>;
}

// ------------------------------------------------------------- symphonia

pub struct FileSource {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    sr: u32,
    duration: Option<f64>,
    sample_buf: Option<symphonia::core::audio::SampleBuffer<f32>>,
}

impl FileSource {
    pub fn open(path: &Path) -> Result<Self> {
        use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
        use symphonia::core::formats::FormatOptions;
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::meta::MetadataOptions;
        use symphonia::core::probe::Hint;

        let file = std::fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let probed = symphonia::default::get_probe().format(
            &hint,
            mss,
            &FormatOptions { enable_gapless: true, ..Default::default() },
            &MetadataOptions::default(),
        )?;
        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| anyhow!("no audio track"))?;
        let decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;
        let sr = track.codec_params.sample_rate.unwrap_or(44100);
        let duration = track.codec_params.n_frames.map(|n| n as f64 / sr as f64);
        Ok(Self { track_id: track.id, format, decoder, sr, duration, sample_buf: None })
    }
}

impl Source for FileSource {
    fn sample_rate(&self) -> u32 {
        self.sr
    }
    fn duration(&self) -> Option<f64> {
        self.duration
    }
    fn read(&mut self, out: &mut Vec<Frame>) -> Result<bool> {
        use symphonia::core::audio::SampleBuffer;
        use symphonia::core::errors::Error;
        for _ in 0..64 {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(Error::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(buf) => {
                    let spec = *buf.spec();
                    self.sr = spec.rate;
                    let ch = spec.channels.count().max(1);
                    let need = buf.capacity();
                    let sb = match &mut self.sample_buf {
                        Some(sb) if sb.capacity() >= need => sb,
                        _ => self.sample_buf.insert(SampleBuffer::<f32>::new(need as u64, spec)),
                    };
                    sb.copy_interleaved_ref(buf);
                    let s = sb.samples();
                    if ch == 1 {
                        out.extend(s.iter().map(|&v| [v, v]));
                    } else {
                        out.extend(s.chunks_exact(ch).map(|c| [c[0], c[1]]));
                    }
                    return Ok(true);
                }
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(true)
    }
    fn seek(&mut self, secs: f64) -> Result<()> {
        use symphonia::core::formats::{SeekMode, SeekTo};
        use symphonia::core::units::Time;
        let secs = secs.max(0.0);
        self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time { time: Time::new(secs.trunc() as u64, secs.fract()), track_id: Some(self.track_id) },
        )?;
        self.decoder.reset();
        Ok(())
    }
}

// ---------------------------------------------------------------- ffmpeg

pub struct FfmpegSource {
    ffmpeg: PathBuf,
    input: String,
    is_url: bool,
    duration: Option<f64>,
    child: Option<Child>,
    stdout: Option<ChildStdout>,
    pending: Vec<u8>,
    buf: Vec<u8>,
    prefill: Vec<Frame>,
}

pub const FFMPEG_SR: u32 = 48000;

impl FfmpegSource {
    pub fn open(ffmpeg: PathBuf, input: String, duration: Option<f64>) -> Result<Self> {
        let is_url = input.starts_with("http://") || input.starts_with("https://");
        let mut s = Self { ffmpeg, input, is_url, duration, child: None, stdout: None, pending: Vec::new(), buf: vec![0; 64 * 1024], prefill: Vec::new() };
        s.spawn(0.0)?;
        Ok(s)
    }

    fn spawn(&mut self, start: f64) -> Result<()> {
        self.kill();
        let mut cmd = crate::util::quiet_command(&self.ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if self.is_url {
            cmd.args(["-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_on_network_error", "1", "-reconnect_delay_max", "5"]);
        }
        if start > 0.0 {
            cmd.args(["-ss", &format!("{start:.3}")]);
        }
        cmd.args(["-i", &self.input, "-vn", "-f", "f32le", "-ac", "2", "-ar", &FFMPEG_SR.to_string(), "pipe:1"]);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn().context("could not start ffmpeg")?;
        self.stdout = child.stdout.take();
        self.child = Some(child);
        self.pending.clear();
        self.prefill.clear();
        Ok(())
    }

    /// Read until audio arrives (kept for playback). False if the stream produced nothing.
    pub fn prime(&mut self) -> bool {
        let mut frames = Vec::new();
        while frames.is_empty() {
            match self.read(&mut frames) {
                Ok(true) => {}
                _ => return false,
            }
        }
        self.prefill = frames;
        true
    }

    fn kill(&mut self) {
        self.stdout = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for FfmpegSource {
    fn drop(&mut self) {
        self.kill();
    }
}

impl Source for FfmpegSource {
    fn sample_rate(&self) -> u32 {
        FFMPEG_SR
    }
    fn duration(&self) -> Option<f64> {
        self.duration
    }
    fn read(&mut self, out: &mut Vec<Frame>) -> Result<bool> {
        if !self.prefill.is_empty() {
            out.append(&mut self.prefill);
            return Ok(true);
        }
        let Some(stdout) = self.stdout.as_mut() else { return Ok(false) };
        let n = stdout.read(&mut self.buf)?;
        if n == 0 {
            if let Some(c) = self.child.as_mut() {
                if let Ok(st) = c.wait() {
                    if !st.success() && out.is_empty() && self.pending.is_empty() {
                        return Err(anyhow!("ffmpeg could not decode this stream"));
                    }
                }
            }
            return Ok(false);
        }
        self.pending.extend_from_slice(&self.buf[..n]);
        let whole = self.pending.len() / 8 * 8;
        for c in self.pending[..whole].chunks_exact(8) {
            let l = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            let r = f32::from_le_bytes([c[4], c[5], c[6], c[7]]);
            out.push([l, r]);
        }
        self.pending.drain(..whole);
        Ok(true)
    }
    fn seek(&mut self, secs: f64) -> Result<()> {
        self.spawn(secs)
    }
}

/// Open a local file, preferring the native decoder and falling back to ffmpeg.
pub fn open_file(path: &Path) -> Result<Box<dyn Source>> {
    match FileSource::open(path) {
        Ok(s) => Ok(Box::new(s)),
        Err(e) => match crate::tools::ffmpeg() {
            Some(ff) => {
                let dur = crate::library::read_tags(path).duration;
                Ok(Box::new(FfmpegSource::open(ff, path.display().to_string(), dur)?))
            }
            None => Err(e.context("unsupported format (install ffmpeg for Opus/WebM and other formats)")),
        },
    }
}
