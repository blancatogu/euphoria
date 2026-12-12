//! Offline render: apply a preset to a file and write a WAV
//! (`riff render <input> <preset-id-or-name> <output.wav>`).

use crate::dsp::{Frame, Pipeline};
use crate::presets::{builtin_presets, AudioSettings, Preset};
use anyhow::{anyhow, Result};
use std::io::Write;
use std::path::Path;

pub fn find_preset(name: &str, custom: &[Preset]) -> Option<AudioSettings> {
    let n = name.to_lowercase();
    builtin_presets()
        .into_iter()
        .chain(custom.iter().cloned())
        .find(|p| p.id.to_lowercase() == n || p.name.to_lowercase() == n)
        .map(|p| p.settings)
}

pub fn render_file(input: &Path, settings: &AudioSettings, output: &Path, out_sr: u32) -> Result<(usize, f64)> {
    let mut src = crate::source::open_file(input)?;
    let mut pipe = Pipeline::new(out_sr as f32);
    let mut out: Vec<Frame> = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let more = src.read(&mut buf)?;
        if !more {
            buf.extend(std::iter::repeat([0.0; 2]).take(src.sample_rate() as usize / 2));
        }
        pipe.process(&buf, src.sample_rate() as f32, settings, &mut out);
        if !more {
            break;
        }
    }
    write_wav(output, &out, out_sr)?;
    Ok((out.len(), out.len() as f64 / out_sr as f64))
}

pub fn write_wav(path: &Path, frames: &[Frame], sr: u32) -> Result<()> {
    let data_len = (frames.len() * 4) as u32;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&2u16.to_le_bytes())?;
    f.write_all(&sr.to_le_bytes())?;
    f.write_all(&(sr * 4).to_le_bytes())?;
    f.write_all(&4u16.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for fr in frames {
        for s in fr {
            f.write_all(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())?;
        }
    }
    f.flush()?;
    Ok(())
}

/// Handle CLI usage. Returns Some(exit code) if a command ran.
pub fn cli() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("render") => {
            if args.len() < 5 {
                eprintln!("usage: euphoria render <input> <preset> <output.wav>");
                eprintln!("presets: {}", builtin_presets().iter().map(|p| format!("\"{}\"", p.name)).collect::<Vec<_>>().join(", "));
                return Some(2);
            }
            let settings: crate::app::Settings = crate::util::load_json("settings.json");
            let res = find_preset(&args[3], &settings.custom_presets)
                .ok_or_else(|| anyhow!("unknown preset {:?}", args[3]))
                .and_then(|s| render_file(Path::new(&args[2]), &s, Path::new(&args[4]), 44100));
            match res {
                Ok((_, secs)) => {
                    println!("wrote {} ({:.1}s)", args[4], secs);
                    Some(0)
                }
                Err(e) => {
                    eprintln!("render failed: {e:#}");
                    Some(1)
                }
            }
        }
        Some("doctor") => Some(crate::doctor::run(&args)),
        Some("--help") | Some("-h") => {
            println!("euphoria            start the player\neuphoria render <input> <preset> <output.wav>\neuphoria doctor [--download <dir>] [--playlist <url>] [--spotify <url>] [--discord <app id>]");
            Some(0)
        }
        _ => None,
    }
}
