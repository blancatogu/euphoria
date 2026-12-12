//! Audio settings and effect presets.
//!
//! The six built-in presets carry exactly the same values as the original Riff
//! (Default, Speed up (orig pitch), Speed up, Slowed + reverb, Nightcore, Distortion).
//! Field names serialize in camelCase so presets exported from the original
//! app (`speedPitch`, `eqBands`, ...) can be imported as-is.

use serde::{Deserialize, Serialize};

pub const EQ_BAND_FREQS: [f32; 10] = [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Eq3 {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AudioSettings {
    /// Tempo change that keeps the original pitch (time-stretch).
    pub speed: f32,
    /// Vinyl-style rate change: speed and pitch move together.
    pub speed_pitch: f32,
    /// Extra pitch shift in semitones, tempo unchanged.
    pub pitch: f32,
    /// Reverb wet level, 0-100.
    pub reverb: f32,
    /// Waveshaper distortion amount, 0-100.
    pub distortion: f32,
    /// Preset output gain (1.0 = unity).
    pub volume: f32,
    /// Echo (300 ms feedback delay) wet level, 0-100.
    pub echo: f32,
    pub eq: Eq3,
    pub eq_bands: [f32; 10],
    /// Bass boost amount, 0-100 (0 = off, 100 = +15 dB shelf at 100 Hz).
    pub bass_boost: f32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            speed: 1.0,
            speed_pitch: 1.0,
            pitch: 0.0,
            reverb: 0.0,
            distortion: 0.0,
            volume: 1.0,
            echo: 0.0,
            eq: Eq3::default(),
            eq_bands: [0.0; 10],
            bass_boost: 0.0,
        }
    }
}

impl AudioSettings {
    /// How fast the song plays relative to the original (input seconds per output second).
    pub fn tempo(&self) -> f64 {
        (self.speed.max(0.25) * self.speed_pitch.max(0.25)) as f64
    }

    /// Pitch multiplier relative to the original.
    pub fn pitch_ratio(&self) -> f64 {
        self.speed_pitch.max(0.25) as f64 * 2f64.powf(self.pitch as f64 / 12.0)
    }

    pub fn sanitize(&mut self) {
        self.speed = self.speed.clamp(0.25, 3.0);
        self.speed_pitch = self.speed_pitch.clamp(0.25, 3.0);
        self.pitch = self.pitch.clamp(-12.0, 12.0);
        self.reverb = self.reverb.clamp(0.0, 100.0);
        self.distortion = self.distortion.clamp(0.0, 100.0);
        self.echo = self.echo.clamp(0.0, 100.0);
        self.volume = self.volume.clamp(0.0, 2.0);
        self.bass_boost = self.bass_boost.clamp(0.0, 100.0);
        for g in [&mut self.eq.low, &mut self.eq.mid, &mut self.eq.high] {
            *g = g.clamp(-24.0, 24.0);
        }
        for g in &mut self.eq_bands {
            *g = g.clamp(-24.0, 24.0);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    #[serde(alias = "values")]
    pub settings: AudioSettings,
}

impl Preset {
    pub fn is_builtin(&self) -> bool {
        builtin_presets().iter().any(|p| p.id == self.id)
    }
}

fn preset(id: &str, name: &str, f: impl FnOnce(&mut AudioSettings)) -> Preset {
    let mut s = AudioSettings::default();
    f(&mut s);
    Preset { id: id.into(), name: name.into(), settings: s }
}

pub fn builtin_presets() -> Vec<Preset> {
    vec![
        preset("p_default", "Default", |_| {}),
        preset("p_speedup", "Speed up (orig pitch)", |s| s.speed = 1.35),
        preset("p_speedup_pitch", "Speed up", |s| s.speed_pitch = 1.30),
        preset("p_slowed", "Slowed + reverb", |s| {
            s.speed_pitch = 0.82;
            s.reverb = 65.0;
            s.echo = 15.0;
        }),
        preset("p_nightcore", "Nightcore", |s| {
            s.speed_pitch = 1.25;
            s.reverb = 20.0;
        }),
        preset("p_distortion", "Distortion", |s| {
            s.distortion = 75.0;
            s.volume = 1.25;
        }),
        preset("p_bassboost", "Bass boosted", |s| {
            s.bass_boost = 70.0;
            s.eq.high = 2.0;
        }),
        preset("p_earthquake", "Earthquake", |s| {
            s.bass_boost = 100.0;
            s.eq.high = 3.0;
        }),
    ]
}

/// Parse presets exported from the original Riff (`devsize_custom_presets`) or from this app.
pub fn import_presets(json: &str) -> anyhow::Result<Vec<Preset>> {
    let mut v: Vec<Preset> = match serde_json::from_str::<Vec<Preset>>(json) {
        Ok(v) => v,
        Err(_) => vec![serde_json::from_str::<Preset>(json)?],
    };
    for p in &mut v {
        p.settings.sanitize();
        if p.id.is_empty() {
            p.id = format!("p_custom_{}", crate::util::now_millis());
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_match_original_values() {
        let p = builtin_presets();
        assert_eq!(p.len(), 8);
        assert!(p.iter().take(6).all(|p| p.settings.bass_boost == 0.0));
        let slowed = p.iter().find(|p| p.id == "p_slowed").unwrap();
        assert_eq!(slowed.settings.speed_pitch, 0.82);
        assert_eq!(slowed.settings.reverb, 65.0);
        assert_eq!(slowed.settings.echo, 15.0);
        let nc = p.iter().find(|p| p.id == "p_nightcore").unwrap();
        assert_eq!(nc.settings.speed_pitch, 1.25);
        assert_eq!(nc.settings.reverb, 20.0);
    }

    #[test]
    fn imports_original_riff_preset_json() {
        let json = r#"[{"id":"p_1","name":"Mine","settings":{"speed":1,"speedPitch":0.9,"pitch":-2,"reverb":30,"distortion":0,"volume":1,"echo":5,"eq":{"low":3,"mid":0,"high":-1},"eqBands":[0,0,1,0,0,0,0,0,0,2]}}]"#;
        let v = import_presets(json).unwrap();
        assert_eq!(v[0].settings.speed_pitch, 0.9);
        assert_eq!(v[0].settings.eq.low, 3.0);
        assert_eq!(v[0].settings.eq_bands[9], 2.0);
    }
}
