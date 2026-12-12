//! Clips ("best part"): you pick the part in the clip editor; this module
//! decodes the song for the editor's waveform, offers a starting selection
//! based only on the song's own audio (loudness + hits, snapped onto a beat),
//! and cuts the final clip with ffmpeg.

use anyhow::{anyhow, bail, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

const SR: usize = 8000;
const HOP: f64 = 0.25;

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub start: f64,
    pub end: f64,
    /// Length of the whole song.
    pub total: f64,
    /// Loudness of the whole song, 0..1, ~160 points (for the preview waveform).
    pub envelope: Vec<f32>,
    /// "suggested", "whole song" or "picked by you".
    pub method: &'static str,
}

fn decode_mono(ffmpeg: &Path, file: &Path) -> Result<Vec<f32>> {
    let mut child = crate::util::quiet_command(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(file)
        .args(["-vn", "-ac", "1", "-ar", &SR.to_string(), "-f", "f32le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("could not start ffmpeg")?;
    let mut bytes = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut bytes)?;
    let _ = child.wait();
    Ok(bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

/// RMS per HOP-second frame.
fn frame_rms(samples: &[f32]) -> Vec<f32> {
    let n = (SR as f64 * HOP) as usize;
    samples.chunks(n).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len().max(1) as f32).sqrt()).collect()
}

/// Pick the best `clip_secs` window. Pure, so it's testable.
/// Returns (start seconds, method).
pub fn best_window(rms: &[f32], heat: &[(f64, f64, f64)], clip_secs: f64) -> (f64, &'static str) {
    let frames = rms.len();
    let total = frames as f64 * HOP;
    let w = ((clip_secs / HOP) as usize).max(1);
    if frames <= w + 4 {
        return (0.0, "whole song");
    }
    // Loudness in dB, normalised between the 10th percentile and the max.
    let db: Vec<f32> = rms.iter().map(|r| 20.0 * r.max(1e-5).log10()).collect();
    let mut sorted = db.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let (lo, hi) = (sorted[frames / 10], sorted[frames - 1].max(sorted[frames / 10] + 1.0));
    let e: Vec<f32> = db.iter().map(|d| ((d - lo) / (hi - lo)).clamp(0.0, 1.0)).collect();
    let flux: Vec<f32> = (0..frames).map(|i| if i == 0 { 0.0 } else { (e[i] - e[i - 1]).max(0.0) }).collect();
    let heat_at = |t: f64| heat.iter().find(|(s, en, _)| t >= *s && t < *en).map(|h| h.2 as f32).unwrap_or(0.0);
    let use_heat = heat.iter().any(|h| h.2 > 0.0);

    let (mut best, mut best_score) = (0usize, f32::MIN);
    let mut sum_e: f32 = e[..w].iter().sum();
    let mut sum_f: f32 = flux[..w].iter().sum();
    for start in 0..=frames - w {
        if start > 0 {
            sum_e += e[start + w - 1] - e[start - 1];
            sum_f += flux[start + w - 1] - flux[start - 1];
        }
        let t0 = start as f64 * HOP;
        let mut score = sum_e / w as f32 + 2.0 * sum_f / w as f32;
        if use_heat {
            let mut h: f32 = 0.0;
            let mut k: f32 = 0.0;
            let mut t = t0;
            while t < t0 + clip_secs {
                h += heat_at(t);
                k += 1.0;
                t += 1.0;
            }
            score += 1.6 * h / k.max(1.0);
        }
        // Intros and fade-outs are rarely the part you want.
        if t0 < total * 0.08 || t0 + clip_secs > total * 0.97 {
            score -= 0.15;
        }
        if score > best_score {
            best_score = score;
            best = start;
        }
    }
    // Snap onto the strongest hit within ±1.5 s so the clip starts on the drop.
    let r = (1.5 / HOP) as usize;
    let lo_i = best.saturating_sub(r);
    let hi_i = (best + r).min(frames - w);
    let hit = (lo_i..=hi_i).max_by(|a, b| flux[*a].total_cmp(&flux[*b])).unwrap_or(best);
    let start = (hit as f64 * HOP - 0.1).max(0.0);
    (start, if use_heat { "weighted" } else { "suggested" })
}

fn envelope(rms: &[f32], points: usize) -> Vec<f32> {
    if rms.is_empty() {
        return Vec::new();
    }
    let per = (rms.len() as f32 / points as f32).max(1.0);
    let mut out: Vec<f32> = (0..points.min(rms.len()))
        .map(|i| {
            let a = (i as f32 * per) as usize;
            let b = (((i + 1) as f32 * per) as usize).min(rms.len()).max(a + 1);
            rms[a..b].iter().cloned().fold(0.0, f32::max)
        })
        .collect();
    let max = out.iter().cloned().fold(1e-6, f32::max);
    out.iter_mut().for_each(|v| *v = (*v / max).sqrt());
    out
}

/// Decode a song for the clip editor: a detailed waveform (`points` columns)
/// plus a starting selection of `clip_secs` from the song's own audio.
pub fn analyze(ffmpeg: &Path, file: &Path, clip_secs: f64, points: usize) -> Result<Clip> {
    let samples = decode_mono(ffmpeg, file)?;
    if samples.len() < SR {
        bail!("couldn't read the audio of this file");
    }
    let rms = frame_rms_fine(&samples, points);
    let total = samples.len() as f64 / SR as f64;
    let (start, method) = best_window(&frame_rms(&samples), &[], clip_secs);
    let end = (start + clip_secs).min(total);
    Ok(Clip { start, end, total, envelope: envelope(&rms, points), method })
}

/// RMS at roughly `points` columns across the whole song (for drawing).
fn frame_rms_fine(samples: &[f32], points: usize) -> Vec<f32> {
    let n = (samples.len() / points.max(1)).max(64);
    samples.chunks(n).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).collect()
}

/// Cut `clip` out of `src` (with short fades, keeping tags and cover art) into
/// "<name> (best part).<ext>". Deletes the full-length file unless `keep_full`.
pub fn cut(ffmpeg: &Path, src: &Path, clip: &Clip, keep_full: bool) -> Result<PathBuf> {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("m4a").to_lowercase();
    let (codec, out_ext): (&[&str], &str) = match ext.as_str() {
        "mp3" => (&["-c:a", "libmp3lame", "-q:a", "0", "-id3v2_version", "3"], "mp3"),
        "flac" => (&["-c:a", "flac"], "flac"),
        "opus" | "ogg" | "webm" => (&["-c:a", "libopus", "-b:a", "160k"], "opus"),
        _ => (&["-c:a", "aac", "-b:a", "256k"], "m4a"),
    };
    let stem = src.file_stem().and_then(|s| s.to_str()).ok_or_else(|| anyhow!("bad file name"))?;
    let dst = src.with_file_name(format!("{stem} (best part).{out_ext}"));
    let len = clip.end - clip.start;
    let fade_out = 1.5f64.min(len / 4.0);
    let keeps_art = matches!(out_ext, "mp3" | "m4a");
    let mut cmd = crate::util::quiet_command(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-ss", &format!("{:.3}", clip.start), "-t", &format!("{len:.3}"), "-i"])
        .arg(src)
        .args(["-map", "0:a:0", "-map_metadata", "0"]);
    if keeps_art {
        cmd.args(["-map", "0:v?", "-c:v", "copy", "-disposition:v", "attached_pic"]);
    }
    cmd.args(["-af", &format!("afade=t=in:d=0.25,afade=t=out:st={:.3}:d={fade_out:.3}", len - fade_out)])
        .args(codec)
        .arg(&dst)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let out = cmd.output().context("could not start ffmpeg")?;
    if !out.status.success() || !dst.exists() {
        bail!("ffmpeg couldn't cut the clip: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("").trim());
    }
    if !keep_full {
        let _ = std::fs::remove_file(src);
    }
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3 minutes: quiet intro, verse, a loud "chorus" at 100-130 s, quiet outro.
    fn song() -> Vec<f32> {
        (0..(180.0 / HOP) as usize)
            .map(|i| {
                let t = i as f64 * HOP;
                match t {
                    t if t < 20.0 => 0.02,
                    t if (100.0..130.0).contains(&t) => 0.6,
                    t if t > 165.0 => 0.03,
                    _ => 0.15,
                }
            })
            .collect()
    }

    #[test]
    fn finds_the_loud_chorus_and_starts_on_the_hit() {
        let (start, method) = best_window(&song(), &[], 30.0);
        assert_eq!(method, "suggested");
        assert!((start - 100.0).abs() <= 0.5, "start {start}");
    }

    #[test]
    fn most_replayed_wins_when_available() {
        // Listeners replay 40-70 s even though the chorus is louder.
        let heat: Vec<(f64, f64, f64)> = (0..90).map(|i| (i as f64 * 2.0, i as f64 * 2.0 + 2.0, if (40..70).contains(&(i * 2)) { 1.0 } else { 0.05 })).collect();
        let (start, method) = best_window(&song(), &heat, 30.0);
        assert_eq!(method, "weighted");
        assert!((38.0..=46.0).contains(&start), "start {start}");
    }

    #[test]
    fn short_songs_are_kept_whole() {
        let short: Vec<f32> = vec![0.3; (25.0 / HOP) as usize];
        assert_eq!(best_window(&short, &[], 30.0), (0.0, "whole song"));
    }

}
