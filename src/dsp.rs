//! Audio DSP: everything that turns decoded PCM into what you hear.
//!
//! Signal path (mirrors the original Riff Web-Audio graph):
//!
//! ```text
//! source -> Resampler (rate = vinyl speed * pitch) -> Wsola (tempo correction)
//!        -> 3-band EQ -> 10-band EQ -> bus
//! bus -> dry ----------------------------\
//! bus -> waveshaper (distortion) ---------+-> * preset volume -> limiter -> out
//! bus -> 300 ms feedback delay (echo) ----|
//! bus -> convolution reverb -------------/
//! ```

use crate::presets::{AudioSettings, EQ_BAND_FREQS};
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::f32::consts::PI;
use std::sync::Arc;

pub type Frame = [f32; 2];

// ---------------------------------------------------------------- biquad

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BqKind {
    LowShelf,
    HighShelf,
    Peaking,
    LowPass,
    HighPass,
}

#[derive(Clone, Debug)]
pub struct Biquad {
    kind: BqKind,
    freq: f32,
    q: f32,
    gain_db: f32,
    sr: f32,
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z: [[f32; 2]; 2],
}

impl Biquad {
    pub fn new(kind: BqKind, freq: f32, q: f32, sr: f32) -> Self {
        let mut b = Self { kind, freq, q, gain_db: 0.0, sr, b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z: [[0.0; 2]; 2] };
        b.update();
        b
    }

    pub fn set_gain(&mut self, g: f32) {
        if (g - self.gain_db).abs() > 1e-4 {
            self.gain_db = g;
            self.update();
        }
    }

    pub fn is_flat(&self) -> bool {
        self.gain_db.abs() < 0.01
    }

    /// RBJ cookbook coefficients, with Web-Audio semantics (shelves use slope S = 1).
    fn update(&mut self) {
        let a = 10f32.powf(self.gain_db / 40.0);
        let f = self.freq.min(self.sr * 0.45);
        let w0 = 2.0 * PI * f / self.sr;
        let (sn, cs) = w0.sin_cos();
        let (b0, b1, b2, a0, a1, a2);
        match self.kind {
            BqKind::Peaking => {
                let alpha = sn / (2.0 * self.q);
                b0 = 1.0 + alpha * a;
                b1 = -2.0 * cs;
                b2 = 1.0 - alpha * a;
                a0 = 1.0 + alpha / a;
                a1 = -2.0 * cs;
                a2 = 1.0 - alpha / a;
            }
            BqKind::LowPass | BqKind::HighPass => {
                let alpha = sn / (2.0 * self.q);
                let (k0, k1) = if self.kind == BqKind::LowPass { ((1.0 - cs) / 2.0, 1.0 - cs) } else { ((1.0 + cs) / 2.0, -(1.0 + cs)) };
                b0 = k0;
                b1 = k1;
                b2 = k0;
                a0 = 1.0 + alpha;
                a1 = -2.0 * cs;
                a2 = 1.0 - alpha;
            }
            BqKind::LowShelf => {
                let alpha = sn / 2.0 * 2f32.sqrt();
                let sa = 2.0 * a.sqrt() * alpha;
                b0 = a * ((a + 1.0) - (a - 1.0) * cs + sa);
                b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cs);
                b2 = a * ((a + 1.0) - (a - 1.0) * cs - sa);
                a0 = (a + 1.0) + (a - 1.0) * cs + sa;
                a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cs);
                a2 = (a + 1.0) + (a - 1.0) * cs - sa;
            }
            BqKind::HighShelf => {
                let alpha = sn / 2.0 * 2f32.sqrt();
                let sa = 2.0 * a.sqrt() * alpha;
                b0 = a * ((a + 1.0) + (a - 1.0) * cs + sa);
                b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cs);
                b2 = a * ((a + 1.0) + (a - 1.0) * cs - sa);
                a0 = (a + 1.0) - (a - 1.0) * cs + sa;
                a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cs);
                a2 = (a + 1.0) - (a - 1.0) * cs - sa;
            }
        }
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    #[inline]
    pub fn process(&mut self, ch: usize, x: f32) -> f32 {
        let z = &mut self.z[ch];
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }

    /// Magnitude response in dB at `f`.
    #[cfg(test)]
    pub fn response_db(&self, f: f32) -> f32 {
        let w = 2.0 * PI * f / self.sr;
        let z1 = Complex32::from_polar(1.0, -w);
        let z2 = z1 * z1;
        let num = Complex32::new(self.b0, 0.0) + z1 * self.b1 + z2 * self.b2;
        let den = Complex32::new(1.0, 0.0) + z1 * self.a1 + z2 * self.a2;
        20.0 * (num.norm() / den.norm()).log10()
    }
}

// ---------------------------------------------------------- convolution

/// Uniformly-partitioned overlap-save FFT convolver (stereo, channel-wise).
pub struct Convolver {
    b: usize,
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    parts: [Vec<Vec<Complex32>>; 2],
    fdl: [Vec<Vec<Complex32>>; 2],
    fdl_pos: usize,
    inbuf: [Vec<f32>; 2],
    outbuf: [Vec<f32>; 2],
    fill: usize,
    scratch: Vec<Complex32>,
    acc: Vec<Complex32>,
}

impl Convolver {
    pub fn new(impulse: [Vec<f32>; 2], b: usize) -> Self {
        let n = 2 * b;
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(n);
        let nparts = impulse[0].len().div_ceil(b).max(1);
        let mut parts: [Vec<Vec<Complex32>>; 2] = [Vec::new(), Vec::new()];
        for ch in 0..2 {
            for k in 0..nparts {
                let mut buf = vec![Complex32::new(0.0, 0.0); n];
                for i in 0..b {
                    if let Some(&v) = impulse[ch].get(k * b + i) {
                        buf[i].re = v;
                    }
                }
                fft.process(&mut buf);
                parts[ch].push(buf);
            }
        }
        let zeros = || vec![vec![Complex32::new(0.0, 0.0); n]; nparts];
        Self {
            b,
            fft,
            ifft,
            parts,
            fdl: [zeros(), zeros()],
            fdl_pos: 0,
            inbuf: [vec![0.0; n], vec![0.0; n]],
            outbuf: [vec![0.0; b], vec![0.0; b]],
            fill: 0,
            scratch: vec![Complex32::new(0.0, 0.0); n],
            acc: vec![Complex32::new(0.0, 0.0); n],
        }
    }

    pub fn reset(&mut self) {
        for ch in 0..2 {
            self.inbuf[ch].iter_mut().for_each(|v| *v = 0.0);
            self.outbuf[ch].iter_mut().for_each(|v| *v = 0.0);
            for p in &mut self.fdl[ch] {
                p.iter_mut().for_each(|v| *v = Complex32::new(0.0, 0.0));
            }
        }
        self.fill = 0;
    }

    #[inline]
    pub fn process(&mut self, x: Frame) -> Frame {
        let i = self.fill;
        self.inbuf[0][self.b + i] = x[0];
        self.inbuf[1][self.b + i] = x[1];
        let out = [self.outbuf[0][i], self.outbuf[1][i]];
        self.fill += 1;
        if self.fill == self.b {
            self.compute();
            self.fill = 0;
        }
        out
    }

    fn compute(&mut self) {
        let n = 2 * self.b;
        let nparts = self.parts[0].len();
        let scale = 1.0 / n as f32;
        for ch in 0..2 {
            for (s, &v) in self.scratch.iter_mut().zip(self.inbuf[ch].iter()) {
                *s = Complex32::new(v, 0.0);
            }
            self.fft.process(&mut self.scratch);
            self.fdl[ch][self.fdl_pos].copy_from_slice(&self.scratch);
            self.acc.iter_mut().for_each(|v| *v = Complex32::new(0.0, 0.0));
            for k in 0..nparts {
                let x = &self.fdl[ch][(self.fdl_pos + nparts - k) % nparts];
                let h = &self.parts[ch][k];
                for j in 0..n {
                    self.acc[j] += x[j] * h[j];
                }
            }
            self.ifft.process(&mut self.acc);
            for j in 0..self.b {
                self.outbuf[ch][j] = self.acc[self.b + j].re * scale;
            }
            self.inbuf[ch].copy_within(self.b..n, 0);
        }
        self.fdl_pos = (self.fdl_pos + 1) % nparts;
    }
}

/// The same impulse the original builds: 0.6 s of stereo noise with a 150 ms
/// exponential decay, normalized the way a Web-Audio ConvolverNode does it.
pub fn classic_reverb_impulse(sr: f32) -> [Vec<f32>; 2] {
    let len = (sr * 0.6) as usize;
    let mut rng = 0x2545_F491_4F6C_DD1Du64;
    let mut noise = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
    };
    let mut l = Vec::with_capacity(len);
    let mut r = Vec::with_capacity(len);
    for i in 0..len {
        let decay = (-(i as f32) / (sr * 0.15)).exp();
        l.push(noise() * decay);
        r.push(noise() * decay);
    }
    // Web Audio normalization: 1/rms * -58 dB calibration * (44.1k / sr).
    let energy: f64 = l.iter().chain(r.iter()).map(|v| (*v as f64) * (*v as f64)).sum();
    let power = ((energy / (2 * len) as f64).sqrt() as f32).max(1e-5);
    let scale = (1.0 / power) * 10f32.powf(-58.0 * 0.05) * (44100.0 / sr);
    l.iter_mut().for_each(|v| *v *= scale);
    r.iter_mut().for_each(|v| *v *= scale);
    [l, r]
}

// ---------------------------------------------------------------- echo

pub struct Delay {
    buf: Vec<Frame>,
    pos: usize,
    delay: usize,
}

impl Delay {
    pub fn new(sr: f32, seconds: f32) -> Self {
        let delay = (sr * seconds) as usize;
        Self { buf: vec![[0.0; 2]; delay.max(1)], pos: 0, delay: delay.max(1) }
    }
    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|v| *v = [0.0; 2]);
    }
    /// Returns the delayed signal and feeds `input + delayed * feedback` back in.
    #[inline]
    pub fn process(&mut self, input: Frame, feedback: f32) -> Frame {
        let out = self.buf[self.pos];
        self.buf[self.pos] = [input[0] + out[0] * feedback, input[1] + out[1] * feedback];
        self.pos = (self.pos + 1) % self.delay;
        out
    }
}

// ---------------------------------------------------------- distortion

/// The original's waveshaper curve: ((3+k)·x·20°) / (π + k·|x|), k = amount·2.5.
#[inline]
pub fn distort(x: f32, amount: f32) -> f32 {
    let x = x.clamp(-1.0, 1.0);
    let k = amount * 2.5;
    if k <= 0.0 {
        return x;
    }
    ((3.0 + k) * x * 20.0 * (PI / 180.0)) / (PI + k * x.abs())
}

// ------------------------------------------------------------- limiter

/// Peak compressor matching the original's output limiter (-2 dB, 20:1, 3 ms / 100 ms).
pub struct Limiter {
    env: f32,
    att: f32,
    rel: f32,
    thr_db: f32,
    ratio: f32,
}

impl Limiter {
    pub fn new(sr: f32) -> Self {
        Self {
            env: 0.0,
            att: (-1.0 / (0.003 * sr)).exp(),
            rel: (-1.0 / (0.100 * sr)).exp(),
            thr_db: -2.0,
            ratio: 20.0,
        }
    }
    #[inline]
    pub fn process(&mut self, x: Frame) -> Frame {
        let peak = x[0].abs().max(x[1].abs());
        let c = if peak > self.env { self.att } else { self.rel };
        self.env = c * self.env + (1.0 - c) * peak;
        let mut g = 1.0;
        if self.env > 1e-6 {
            let db = 20.0 * self.env.log10();
            if db > self.thr_db {
                let out_db = self.thr_db + (db - self.thr_db) / self.ratio;
                g = 10f32.powf((out_db - db) / 20.0);
            }
        }
        [(x[0] * g).clamp(-1.0, 1.0), (x[1] * g).clamp(-1.0, 1.0)]
    }
}

// ------------------------------------------------------ output volume

/// Highest volume setting (4.0 = 400% = +12 dB).
pub const MAX_VOLUME: f32 = 4.0;

/// Volume slider value -> linear gain. Perceptual (squared) up to 100%,
/// then straight amplitude gain up to 4x.
pub fn volume_gain(v: f32) -> f32 {
    let v = v.clamp(0.0, MAX_VOLUME);
    if v <= 1.0 {
        v * v
    } else {
        v
    }
}

/// Brick-wall limiter for the final output so volume above 100% gets louder
/// instead of clipping: instant attack, smooth ~80 ms release.
pub struct SafetyLimiter {
    g: f32,
    rel: f32,
    ceiling: f32,
}

impl SafetyLimiter {
    pub fn new(sr: f32) -> Self {
        Self { g: 1.0, rel: 1.0 - (-1.0 / (0.08 * sr)).exp(), ceiling: 0.98 }
    }

    #[inline]
    pub fn process(&mut self, x: Frame) -> Frame {
        let peak = x[0].abs().max(x[1].abs());
        let want = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };
        if want < self.g {
            self.g = want;
        } else {
            self.g += (want - self.g) * self.rel;
        }
        [(x[0] * self.g).clamp(-self.ceiling, self.ceiling), (x[1] * self.g).clamp(-self.ceiling, self.ceiling)]
    }
}

// ----------------------------------------------------------- resampler

/// Variable-rate cubic (Hermite) resampler. `step` = input frames per output frame.
pub struct Resampler {
    buf: Vec<Frame>,
    pos: f64,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Resampler {
    pub fn new() -> Self {
        Self { buf: vec![[0.0; 2]], pos: 1.0 }
    }
    pub fn reset(&mut self) {
        self.buf.clear();
        self.buf.push([0.0; 2]);
        self.pos = 1.0;
    }
    pub fn push(&mut self, frames: &[Frame]) {
        self.buf.extend_from_slice(frames);
    }
    /// Input frames held but not yet consumed.
    pub fn backlog(&self) -> f64 {
        (self.buf.len() as f64 - self.pos).max(0.0)
    }
    pub fn produce(&mut self, step: f64, out: &mut Vec<Frame>) {
        let step = step.max(1e-3);
        loop {
            let i = self.pos.floor() as usize;
            if i + 2 >= self.buf.len() {
                break;
            }
            let t = (self.pos - i as f64) as f32;
            let (xm, x0, x1, x2) = (self.buf[i - 1], self.buf[i], self.buf[i + 1], self.buf[i + 2]);
            let mut f = [0.0; 2];
            for c in 0..2 {
                let c0 = x0[c];
                let c1 = 0.5 * (x1[c] - xm[c]);
                let c2 = xm[c] - 2.5 * x0[c] + 2.0 * x1[c] - 0.5 * x2[c];
                let c3 = 0.5 * (x2[c] - xm[c]) + 1.5 * (x0[c] - x1[c]);
                f[c] = ((c3 * t + c2) * t + c1) * t + c0;
            }
            out.push(f);
            self.pos += step;
        }
        let drop = (self.pos.floor() as usize).saturating_sub(1).min(self.buf.len());
        if drop > 0 {
            self.buf.drain(..drop);
            self.pos -= drop as f64;
        }
    }
}

// ---------------------------------------------------------------- WSOLA

/// Waveform-similarity overlap-add time stretcher. `ratio` = input frames
/// consumed per output frame (2.0 = twice as fast, same pitch).
pub struct Wsola {
    n: usize,
    hs: usize,
    search: usize,
    window: Vec<f32>,
    input: Vec<Frame>,
    pos: f64,
    ola: Vec<Frame>,
    template: Vec<f32>,
    has_template: bool,
}

impl Wsola {
    pub fn new(sr: f32) -> Self {
        // ~43 ms frames, ~10 ms search radius.
        let n = if sr > 64000.0 { 4096 } else { 2048 };
        let hs = n / 2;
        let window = (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos()).collect();
        Self {
            n,
            hs,
            search: (sr * 0.010) as usize,
            window,
            input: Vec::new(),
            pos: 0.0,
            ola: vec![[0.0; 2]; hs],
            template: vec![0.0; hs],
            has_template: false,
        }
    }

    pub fn reset(&mut self) {
        self.input.clear();
        self.pos = 0.0;
        self.ola.iter_mut().for_each(|v| *v = [0.0; 2]);
        self.has_template = false;
    }

    /// Input frames held but not yet consumed.
    pub fn backlog(&self) -> f64 {
        (self.input.len() as f64 - self.pos).max(0.0)
    }

    pub fn process(&mut self, input: &[Frame], ratio: f64, out: &mut Vec<Frame>) {
        self.input.extend_from_slice(input);
        let ha = self.hs as f64 * ratio.clamp(0.1, 8.0);
        loop {
            let nominal = self.pos.round() as usize;
            if nominal + self.search + self.n > self.input.len() {
                break;
            }
            let best = if self.has_template { self.best_offset(nominal) } else { nominal };
            for i in 0..self.hs {
                let w = self.window[i];
                let x = self.input[best + i];
                out.push([self.ola[i][0] + x[0] * w, self.ola[i][1] + x[1] * w]);
            }
            for i in 0..self.hs {
                let w = self.window[self.hs + i];
                let x = self.input[best + self.hs + i];
                self.ola[i] = [x[0] * w, x[1] * w];
                self.template[i] = x[0] + x[1];
            }
            self.has_template = true;
            self.pos += ha;
            let drop = (self.pos as usize).saturating_sub(self.search + 1);
            if drop > 8192 {
                self.input.drain(..drop);
                self.pos -= drop as f64;
            }
        }
    }

    fn best_offset(&self, nominal: usize) -> usize {
        let lo = nominal.saturating_sub(self.search);
        let hi = nominal + self.search;
        let mut best = nominal;
        let mut best_score = f32::MIN;
        let mut start = lo;
        while start <= hi {
            let mut dot = 0.0f32;
            let mut energy = 1e-9f32;
            let mut i = 0;
            while i < self.hs {
                let x = self.input[start + i];
                let m = x[0] + x[1];
                dot += m * self.template[i];
                energy += m * m;
                i += 4;
            }
            let score = dot / energy.sqrt();
            if score > best_score {
                best_score = score;
                best = start;
            }
            start += 2;
        }
        best
    }
}

// --------------------------------------------------------------- effects

/// Everything after the rate/tempo stage.
/// Low-band gain at 100% bass boost.
pub const BASS_BOOST_MAX_DB: f32 = 24.0;

/// Low-band gain in dB for a 0..1 amount (front-loaded so small settings already hit).
pub fn bass_boost_db(amount: f32) -> f32 {
    BASS_BOOST_MAX_DB * amount.clamp(0.0, 1.0).powf(0.8)
}

/// Per-channel state of the sub-octave generator.
#[derive(Clone, Copy, Default)]
struct SubState {
    prev: f32,
    flip: f32,
    env: f32,
}

/// Massive bass: the band below ~150 Hz is split off, boosted up to +24 dB,
/// thickened with a sub-octave generator, then saturated into a dense wall that
/// is limited on its own (so vocals don't pump). Overtones of the bass line are
/// added on top so it stays huge on laptop speakers and earbuds.
pub struct BassBoost {
    split: [Biquad; 2],
    thump: Biquad,
    sub_in: [Biquad; 2],
    sub_out: [Biquad; 2],
    sub: [SubState; 2],
    hp: [Biquad; 2],
    band_lp: Biquad,
    gain: f32,
    sub_mix: f32,
    att: f32,
    rel: f32,
}

impl BassBoost {
    pub fn new(sr: f32) -> Self {
        let lp = |f| Biquad::new(BqKind::LowPass, f, 0.707, sr);
        Self {
            split: [lp(150.0), lp(150.0)],
            thump: Biquad::new(BqKind::Peaking, 55.0, 1.0, sr),
            sub_in: [lp(110.0), lp(110.0)],
            sub_out: [lp(75.0), lp(75.0)],
            sub: [SubState { flip: 1.0, ..Default::default() }; 2],
            hp: [Biquad::new(BqKind::HighPass, 140.0, 0.707, sr), Biquad::new(BqKind::HighPass, 140.0, 0.707, sr)],
            band_lp: lp(700.0),
            gain: 1.0,
            sub_mix: 0.0,
            att: (-1.0 / (0.004 * sr)).exp(),
            rel: (-1.0 / (0.060 * sr)).exp(),
        }
    }

    pub fn set_amount(&mut self, amount: f32) {
        self.gain = 10f32.powf(bass_boost_db(amount) / 20.0);
        self.thump.set_gain(6.0 * amount);
        // Sub-octave fades in over the top half of the range.
        self.sub_mix = ((amount - 0.4) / 0.6).clamp(0.0, 1.0);
    }

    #[inline]
    pub fn process(&mut self, ch: usize, x: f32, amount: f32) -> f32 {
        // Complementary split: low + rest == x exactly.
        let low = self.split[0].process(ch, x);
        let low = self.split[1].process(ch, low);
        let rest = x - low;

        // Sub-octave: flip polarity on every rising zero crossing of the bass,
        // which halves its frequency; shape it with the bass envelope.
        let mut sub = 0.0;
        if self.sub_mix > 0.0 {
            let s = self.sub_in[0].process(ch, low);
            let s = self.sub_in[1].process(ch, s);
            let st = &mut self.sub[ch];
            if st.prev <= 0.0 && s > 0.0 {
                st.flip = -st.flip;
            }
            st.prev = s;
            let a = s.abs();
            let c = if a > st.env { self.att } else { self.rel };
            st.env = c * st.env + (1.0 - c) * a;
            let raw = st.flip * st.env;
            let raw = self.sub_out[0].process(ch, raw);
            sub = self.sub_out[1].process(ch, raw) * 2.2 * self.sub_mix;
        }

        // Boost, add the sub, then saturate: a fat, dense, self-limited low end.
        let boosted = self.thump.process(ch, low) * self.gain + sub * self.gain.sqrt();
        let ceiling = 0.75;
        let fat = ceiling * (boosted / ceiling).tanh();

        // Overtones of the bass for small speakers.
        let h = self.hp[0].process(ch, (boosted * 2.0).tanh() * 0.3);
        let h = self.hp[1].process(ch, h);
        let h = self.band_lp.process(ch, h);

        rest + fat + h * amount * 0.9
    }
}

pub struct Effects {
    eq3: [Biquad; 3],
    bass: BassBoost,
    bands: Vec<Biquad>,
    reverb: Convolver,
    reverb_live: bool,
    delay: Delay,
    limiter: Limiter,
}

impl Effects {
    pub fn new(sr: f32) -> Self {
        Self {
            eq3: [
                Biquad::new(BqKind::LowShelf, 200.0, 0.707, sr),
                Biquad::new(BqKind::Peaking, 1000.0, 0.9, sr),
                Biquad::new(BqKind::HighShelf, 4000.0, 0.707, sr),
            ],
            bass: BassBoost::new(sr),
            bands: EQ_BAND_FREQS.iter().map(|&f| Biquad::new(BqKind::Peaking, f, 1.1, sr)).collect(),
            reverb: Convolver::new(classic_reverb_impulse(sr), 512),
            reverb_live: false,
            delay: Delay::new(sr, 0.3),
            limiter: Limiter::new(sr),
        }
    }

    pub fn reset(&mut self) {
        self.reverb.reset();
        self.delay.reset();
    }

    pub fn process(&mut self, frames: &mut [Frame], s: &AudioSettings) {
        self.eq3[0].set_gain(s.eq.low);
        self.eq3[1].set_gain(s.eq.mid);
        self.eq3[2].set_gain(s.eq.high);
        for (b, &g) in self.bands.iter_mut().zip(s.eq_bands.iter()) {
            b.set_gain(g);
        }
        let bass_amt = s.bass_boost / 100.0;
        self.bass.set_amount(bass_amt);
        let dist = s.distortion / 100.0;
        let (dry_g, dist_g) = if s.distortion > 0.0 { (1.0 - dist * 0.4, dist * 0.75) } else { (1.0, 0.0) };
        let echo_g = s.echo / 100.0;
        let rev_g = s.reverb / 100.0;
        if rev_g > 0.0 && !self.reverb_live {
            self.reverb.reset();
        }
        self.reverb_live = rev_g > 0.0;

        for f in frames.iter_mut() {
            let mut x = *f;
            for bq in self.eq3.iter_mut().chain(self.bands.iter_mut()) {
                if !bq.is_flat() {
                    x = [bq.process(0, x[0]), bq.process(1, x[1])];
                }
            }
            if bass_amt > 0.0 {
                x = [self.bass.process(0, x[0], bass_amt), self.bass.process(1, x[1], bass_amt)];
            }
            let mut y = [x[0] * dry_g, x[1] * dry_g];
            if dist_g > 0.0 {
                y[0] += distort(x[0], s.distortion) * dist_g;
                y[1] += distort(x[1], s.distortion) * dist_g;
            }
            let e = self.delay.process(x, 0.35);
            y[0] += e[0] * echo_g;
            y[1] += e[1] * echo_g;
            if self.reverb_live {
                let r = self.reverb.process(x);
                y[0] += r[0] * rev_g;
                y[1] += r[1] * rev_g;
            }
            y[0] *= s.volume;
            y[1] *= s.volume;
            *f = self.limiter.process(y);
        }
    }
}

// -------------------------------------------------------------- pipeline

/// Rate + tempo + effects, fed with source-rate stereo frames.
pub struct Pipeline {
    pub out_sr: f32,
    resampler: Resampler,
    wsola: Wsola,
    stretching: bool,
    fx: Effects,
    tmp: Vec<Frame>,
    tmp2: Vec<Frame>,
}

impl Pipeline {
    pub fn new(out_sr: f32) -> Self {
        Self {
            out_sr,
            resampler: Resampler::new(),
            wsola: Wsola::new(out_sr),
            stretching: false,
            fx: Effects::new(out_sr),
            tmp: Vec::new(),
            tmp2: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.resampler.reset();
        self.wsola.reset();
        self.fx.reset();
    }

    /// Source-time seconds still buffered inside the pipeline.
    pub fn latency_secs(&self, src_sr: f32, s: &AudioSettings) -> f64 {
        let rs = self.resampler.backlog() / src_sr as f64;
        let ws = if self.stretching { self.wsola.backlog() / self.out_sr as f64 * s.pitch_ratio() } else { 0.0 };
        rs + ws
    }

    pub fn process(&mut self, input: &[Frame], src_sr: f32, s: &AudioSettings, out: &mut Vec<Frame>) {
        let p = s.pitch_ratio();
        let stretch = s.tempo() / p;
        self.resampler.push(input);
        self.tmp.clear();
        self.resampler.produce(src_sr as f64 / self.out_sr as f64 * p, &mut self.tmp);

        let need_stretch = (stretch - 1.0).abs() > 1e-3;
        if need_stretch != self.stretching {
            self.wsola.reset();
            self.stretching = need_stretch;
        }
        let start = out.len();
        if need_stretch {
            self.tmp2.clear();
            self.wsola.process(&self.tmp, stretch, &mut self.tmp2);
            out.extend_from_slice(&self.tmp2);
        } else {
            out.extend_from_slice(&self.tmp);
        }
        self.fx.process(&mut out[start..], s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(sr: f32, f: f32, secs: f32) -> Vec<Frame> {
        (0..(sr * secs) as usize).map(|i| {
            let v = (2.0 * PI * f * i as f32 / sr).sin() * 0.5;
            [v, v]
        }).collect()
    }

    /// Zero-crossing frequency estimate.
    fn freq_of(x: &[Frame], sr: f32) -> f32 {
        let c = x.windows(2).filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0).count();
        c as f32 / (x.len() as f32 / sr)
    }

    #[test]
    fn peaking_eq_hits_target_gain() {
        let mut b = Biquad::new(BqKind::Peaking, 1000.0, 1.1, 48000.0);
        b.set_gain(6.0);
        assert!((b.response_db(1000.0) - 6.0).abs() < 0.05);
        assert!(b.response_db(50.0).abs() < 0.5);
    }

    #[test]
    fn shelves_behave() {
        let mut lo = Biquad::new(BqKind::LowShelf, 200.0, 0.707, 48000.0);
        lo.set_gain(-9.0);
        assert!((lo.response_db(20.0) + 9.0).abs() < 0.3);
        assert!(lo.response_db(10000.0).abs() < 0.2);
        let mut hi = Biquad::new(BqKind::HighShelf, 4000.0, 0.707, 48000.0);
        hi.set_gain(9.0);
        assert!((hi.response_db(20000.0) - 9.0).abs() < 0.5);
    }

    #[test]
    fn resampler_pitch_up() {
        let sr = 48000.0;
        let x = sine(sr, 440.0, 1.0);
        let mut r = Resampler::new();
        r.push(&x);
        let mut out = Vec::new();
        r.produce(1.25, &mut out);
        let f = freq_of(&out, sr);
        assert!((f - 550.0).abs() < 5.0, "got {f}");
        assert!((out.len() as f32 - 48000.0 / 1.25).abs() < 10.0);
    }

    #[test]
    fn wsola_keeps_pitch_and_changes_length() {
        let sr = 48000.0;
        let x = sine(sr, 440.0, 2.0);
        let mut w = Wsola::new(sr);
        let mut out = Vec::new();
        for chunk in x.chunks(1000) {
            w.process(chunk, 1.35, &mut out);
        }
        let expected = x.len() as f32 / 1.35;
        assert!((out.len() as f32 - expected).abs() / expected < 0.05, "len {} vs {}", out.len(), expected);
        let f = freq_of(&out[4000..out.len() - 4000], sr);
        assert!((f - 440.0).abs() < 6.0, "got {f}");
    }

    #[test]
    fn convolver_matches_direct_convolution() {
        let ir = [vec![1.0, 0.5, 0.25, 0.0, -0.5, 0.1, 0.0, 0.3, 0.2], vec![0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
        let b = 4;
        let mut c = Convolver::new(ir.clone(), b);
        let input: Vec<f32> = (0..40).map(|i| ((i * 7) % 5) as f32 - 2.0).collect();
        let out: Vec<Frame> = input.iter().map(|&v| c.process([v, v])).collect();
        for n in b..input.len() {
            let mut expect = [0.0f32; 2];
            for ch in 0..2 {
                for (k, h) in ir[ch].iter().enumerate() {
                    if n - b >= k {
                        expect[ch] += input[n - b - k] * h;
                    }
                }
            }
            assert!((out[n][0] - expect[0]).abs() < 1e-4, "n={n} {} vs {}", out[n][0], expect[0]);
            assert!((out[n][1] - expect[1]).abs() < 1e-4);
        }
    }

    #[test]
    fn every_builtin_preset_runs_clean() {
        let sr = 48000.0;
        let x = sine(sr, 220.0, 1.0);
        for p in crate::presets::builtin_presets() {
            let mut pipe = Pipeline::new(sr);
            let mut out = Vec::new();
            for chunk in x.chunks(1024) {
                pipe.process(chunk, 44100.0, &p.settings, &mut out);
            }
            assert!(!out.is_empty(), "{}", p.name);
            assert!(out.iter().all(|f| f[0].is_finite() && f[0].abs() <= 1.0), "{}", p.name);
        }
    }

    fn tone_level(x: &[Frame], sr: f32, f: f32) -> f32 {
        // Goertzel magnitude of the left channel at frequency f.
        let k = 2.0 * (2.0 * PI * f / sr).cos();
        let (mut s1, mut s2) = (0.0f32, 0.0f32);
        for fr in x {
            let s0 = fr[0] + k * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        (s1 * s1 + s2 * s2 - k * s1 * s2).sqrt() / x.len() as f32
    }

    fn sine_frames(sr: f32, f: f32, amp: f32, secs: f32) -> Vec<Frame> {
        (0..(sr * secs) as usize).map(|i| { let v = (2.0 * PI * f * i as f32 / sr).sin() * amp; [v, v] }).collect()
    }

    fn run_fx(x: &[Frame], bass: f32) -> Vec<Frame> {
        let mut y = x.to_vec();
        Effects::new(48000.0).process(&mut y, &AudioSettings { bass_boost: bass, ..Default::default() });
        y
    }

    #[test]
    fn bass_boost_is_massive_on_the_low_end() {
        let sr = 48000.0;
        let x = sine_frames(sr, 70.0, 0.05, 1.0);
        let (off, on) = (run_fx(&x, 0.0), run_fx(&x, 100.0));
        let gain = tone_level(&on[12000..], sr, 70.0) / tone_level(&off[12000..], sr, 70.0);
        assert!(gain > 8.0, "70 Hz gain only {:.1} dB", 20.0 * gain.log10());
        assert!(on.iter().all(|f| f[0].is_finite() && f[0].abs() <= 1.0));
    }

    #[test]
    fn bass_boost_leaves_vocals_alone() {
        let sr = 48000.0;
        let x = sine_frames(sr, 1500.0, 0.2, 0.5);
        let (off, on) = (run_fx(&x, 0.0), run_fx(&x, 100.0));
        let ratio = tone_level(&on[6000..], sr, 1500.0) / tone_level(&off[6000..], sr, 1500.0);
        assert!((20.0 * ratio.log10()).abs() < 1.0, "1.5 kHz moved {:.2} dB", 20.0 * ratio.log10());
    }

    #[test]
    fn bass_boost_adds_sub_octave_and_overtones() {
        let sr = 48000.0;
        let x = sine_frames(sr, 80.0, 0.2, 1.0);
        let (off, on) = (run_fx(&x, 0.0), run_fx(&x, 100.0));
        let sub = (tone_level(&off[12000..], sr, 40.0), tone_level(&on[12000..], sr, 40.0));
        let over = (tone_level(&off[12000..], sr, 240.0), tone_level(&on[12000..], sr, 240.0));
        assert!(sub.1 > sub.0 * 20.0 && sub.1 > 0.01, "sub-octave {sub:?}");
        assert!(over.1 > over.0 * 10.0, "overtones {over:?}");
    }

    #[test]
    fn volume_400_percent_is_loud_but_never_clips() {
        assert_eq!(volume_gain(1.0), 1.0);
        assert_eq!(volume_gain(4.0), 4.0);
        assert!((volume_gain(0.5) - 0.25).abs() < 1e-6);
        let sr = 48000.0;
        let mut lim = SafetyLimiter::new(sr);
        let x = sine_frames(sr, 200.0, 0.5, 1.0);
        let g = volume_gain(4.0);
        let y: Vec<Frame> = x.iter().map(|f| lim.process([f[0] * g, f[1] * g])).collect();
        assert!(y.iter().all(|f| f[0].abs() <= 0.98));
        let rms = |v: &[Frame]| (v.iter().map(|f| f[0] * f[0]).sum::<f32>() / v.len() as f32).sqrt();
        // Much louder than the input at 100%, without exceeding full scale.
        assert!(rms(&y[4800..]) > rms(&x[4800..]) * 1.35, "{} vs {}", rms(&y[4800..]), rms(&x[4800..]));
        // Quiet material passes 4x untouched.
        let q = sine_frames(sr, 200.0, 0.1, 0.5);
        let mut lim = SafetyLimiter::new(sr);
        let yq: Vec<Frame> = q.iter().map(|f| lim.process([f[0] * g, f[1] * g])).collect();
        assert!((rms(&yq[4800..]) / rms(&q[4800..]) - 4.0).abs() < 0.05);
    }

    #[test]
    fn distortion_curve_is_odd_and_bounded() {
        assert_eq!(distort(0.0, 75.0), 0.0);
        assert!((distort(0.5, 75.0) + distort(-0.5, 75.0)).abs() < 1e-6);
        assert!(distort(1.0, 75.0).abs() <= 1.0);
    }
}
