//! Spectrum analyser drawn from the player's output scope.

use crate::widgets::{alpha, glow, mix};
use eframe::egui::{self, pos2, Color32, Rect, Sense, Vec2};
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

pub struct Visualizer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<Complex32>,
    bars: Vec<f32>,
    peaks: Vec<f32>,
}

const N: usize = 2048;
const BARS: usize = 56;

impl Visualizer {
    pub fn new() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let window = (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos()).collect();
        Self { fft, window, buf: vec![Complex32::new(0.0, 0.0); N], bars: vec![0.0; BARS], peaks: vec![0.0; BARS] }
    }

    pub fn update(&mut self, scope: &[f32], sr: f32) {
        for (i, b) in self.buf.iter_mut().enumerate() {
            *b = Complex32::new(scope.get(i).copied().unwrap_or(0.0) * self.window[i], 0.0);
        }
        self.fft.process(&mut self.buf);
        let (lo, hi) = (35.0f32, 16000.0f32.min(sr * 0.45));
        for k in 0..BARS {
            let f0 = lo * (hi / lo).powf(k as f32 / BARS as f32);
            let f1 = lo * (hi / lo).powf((k + 1) as f32 / BARS as f32);
            let b0 = ((f0 / sr * N as f32) as usize).max(1);
            let b1 = ((f1 / sr * N as f32) as usize).max(b0 + 1).min(N / 2);
            let mag = self.buf[b0..b1].iter().map(|c| c.norm()).fold(0.0, f32::max) / (N as f32 / 4.0);
            // Gentle tilt so highs aren't always tiny.
            let db = 20.0 * mag.max(1e-6).log10() + 6.0 * (k as f32 / BARS as f32);
            let v = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
            let cur = &mut self.bars[k];
            *cur = if v > *cur { *cur * 0.4 + v * 0.6 } else { *cur * 0.86 + v * 0.14 };
            self.peaks[k] = (self.peaks[k] - 0.012).max(*cur);
        }
    }

    pub fn decay(&mut self) {
        for (b, p) in self.bars.iter_mut().zip(self.peaks.iter_mut()) {
            *b *= 0.9;
            *p = (*p - 0.02).max(*b);
        }
    }

    /// Low-end energy, 0..1 (drives pulses and glows).
    pub fn bass(&self) -> f32 {
        let lows = &self.bars[..6];
        let v = lows.iter().sum::<f32>() / lows.len() as f32;
        ((v - 0.35) / 0.55).clamp(0.0, 1.0)
    }

    pub fn show(&self, ui: &mut egui::Ui, height: f32, a: Color32, b: Color32, mirrored: bool) {
        let (resp, painter) = ui.allocate_painter(Vec2::new(ui.available_width(), height), Sense::hover());
        let r = resp.rect;
        let w = r.width() / BARS as f32;
        let gap = (w * 0.28).max(1.0);
        let base = if mirrored { r.center().y } else { r.bottom() };
        let span = if mirrored { r.height() / 2.0 } else { r.height() };
        for (i, v) in self.bars.iter().enumerate() {
            let t = i as f32 / BARS as f32;
            let col = mix(a, b, t);
            let h = (v * span).max(2.0);
            let x = r.left() + i as f32 * w;
            let top = Rect::from_min_max(pos2(x + gap / 2.0, base - h), pos2(x + w - gap / 2.0, if mirrored { base + h * 0.55 } else { base }));
            if *v > 0.6 {
                glow(&painter, pos2(top.center().x, base - h * 0.5), w * 2.5, alpha(col, (60.0 * (v - 0.6) / 0.4) as u8));
            }
            painter.rect_filled(top, (w - gap) / 2.0, alpha(col, (110.0 + 145.0 * v) as u8));
            if !mirrored {
                let py = base - self.peaks[i] * span - 3.0;
                painter.rect_filled(Rect::from_min_max(pos2(x + gap / 2.0, py), pos2(x + w - gap / 2.0, py + 2.0)), 1.0, alpha(col, 200));
            }
        }
    }
}
