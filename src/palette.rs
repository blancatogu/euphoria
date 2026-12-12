//! Dynamic colours: pull a vibrant accent pair out of the current cover art.

use crate::widgets::{hsv, to_hsv};
use eframe::egui::Color32;
use std::time::Duration;

pub const DEFAULT_ACCENT: (Color32, Color32) = (Color32::from_rgb(0x8B, 0x7B, 0xFF), Color32::from_rgb(0xFF, 0x6F, 0xD8));

/// Most vibrant hue cluster of an image, brightened for use on a dark UI.
pub fn from_image_bytes(bytes: &[u8]) -> Option<(Color32, Color32)> {
    let img = image::load_from_memory(bytes).ok()?.thumbnail(48, 48).to_rgb8();
    let mut buckets = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 18];
    for px in img.pixels() {
        let c = Color32::from_rgb(px[0], px[1], px[2]);
        let (h, s, v) = to_hsv(c);
        if v < 0.18 || s < 0.15 {
            continue;
        }
        let w = s * s * v;
        let b = &mut buckets[((h * 18.0) as usize).min(17)];
        b.0 += w;
        b.1 += h * w;
        b.2 += s * w;
        b.3 += v * w;
    }
    let (i, best) = buckets.iter().enumerate().max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))?;
    if best.0 < 0.5 {
        return None; // greyscale art: keep the default palette
    }
    let h = best.1 / best.0;
    let s = (best.2 / best.0).clamp(0.55, 0.85);
    // Second colour: next strongest bucket at least 3 buckets away, else a hue shift.
    let second = buckets
        .iter()
        .enumerate()
        .filter(|(j, b)| (*j as i32 - i as i32).rem_euclid(18).min((i as i32 - *j as i32).rem_euclid(18)) >= 3 && b.0 > best.0 * 0.25)
        .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))
        .map(|(_, b)| b.1 / b.0)
        .unwrap_or(h + 0.11);
    Some((hsv(h, s, 1.0), hsv(second, (s + 0.05).min(0.9), 1.0)))
}

/// Accent pair for a cover URI (http(s) or file://), blocking.
pub fn for_uri(uri: &str) -> Option<(Color32, Color32)> {
    let bytes = if let Some(path) = uri.strip_prefix("file://") {
        std::fs::read(path).ok()?
    } else {
        let resp = ureq::get(uri).timeout(Duration::from_secs(8)).call().ok()?;
        let mut v = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), 8 << 20), &mut v).ok()?;
        v
    };
    from_image_bytes(&bytes)
}

/// Stable, pleasant fallback palette from any string (artist name).
pub fn from_seed(seed: &str) -> (Color32, Color32) {
    let h = u64::from_str_radix(&crate::util::hash_str(seed)[..8], 16).unwrap_or(0) as f32 / u32::MAX as f32;
    (hsv(h, 0.6, 1.0), hsv(h + 0.12, 0.65, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_dominant_vibrant_hue() {
        let mut img = image::RgbImage::new(20, 20);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 14 { image::Rgb([220, 30, 40]) } else { image::Rgb([20, 20, 20]) };
        }
        let mut bytes = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        let (a, _) = from_image_bytes(&bytes).unwrap();
        let (h, _, _) = to_hsv(a);
        assert!(h < 0.05 || h > 0.95, "expected red, got hue {h}");
    }
}
