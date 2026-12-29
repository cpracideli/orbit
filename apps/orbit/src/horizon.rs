//! The planet behind the home screen: a dark globe seen from orbit, with the accent color as the
//! light that skims its edge, and a few stars above.
//!
//! It is one picture painted once per theme and size, outside the interface thread, so the home
//! screen costs nothing per frame. Everything is math on the theme colors: no file, and every
//! theme, light ones included, gets its own.

use iced::widget::image::Handle;
use iced::Size;

use crate::theme::ThemeTokens;

/// Widest picture painted. Larger windows stretch it: it has no fine detail but the stars.
const MAX_WIDTH: u32 = 1600;
/// Painting in steps keeps a window being resized from asking for a new picture at every pixel.
const STEP: u32 = 160;

/// Height the home screen needs with a few recent projects.
const HOME_CONTENT: f32 = 560.0;

/// Everything the picture depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    canvas: [u8; 4],
    accent: [u8; 4],
    light: bool,
    width: u32,
    height: u32,
    /// Where the globe starts, in percent of the height.
    edge: u8,
}

impl Key {
    pub fn new(tokens: &ThemeTokens, area: Size) -> Self {
        let width = snap(area.width).clamp(STEP * 4, MAX_WIDTH);
        let scale = width as f32 / area.width.max(1.0);
        let height = snap(area.height * scale).clamp(STEP * 2, MAX_WIDTH);
        Self {
            canvas: tokens.bg_root.into_rgba8(),
            accent: tokens.accent.into_rgba8(),
            light: tokens.is_light,
            width,
            height,
            // Under the list of recents in a low window, so the light never crosses the text.
            edge: ((HOME_CONTENT / area.height.max(1.0)).clamp(0.80, 1.05) * 20.0).round() as u8
                * 5,
        }
    }
}

fn snap(value: f32) -> u32 {
    ((value / STEP as f32).round() as u32) * STEP
}

/// The picture on screen and the one being painted.
#[derive(Debug, Default)]
pub struct Horizon {
    ready: Option<(Key, Handle)>,
    painting: Option<Key>,
}

impl Horizon {
    /// The key to paint now, if the picture on screen doesn't fit anymore.
    pub fn wants(&mut self, key: Key) -> Option<Key> {
        let current = self
            .painting
            .or_else(|| self.ready.as_ref().map(|(k, _)| *k));
        if current == Some(key) {
            return None;
        }
        self.painting = Some(key);
        Some(key)
    }

    pub fn painted(&mut self, key: Key, handle: Handle) {
        if self.painting == Some(key) {
            self.painting = None;
            self.ready = Some((key, handle));
        }
    }

    pub fn handle(&self) -> Option<Handle> {
        self.ready.as_ref().map(|(_, handle)| handle.clone())
    }
}

pub fn paint(key: Key) -> Handle {
    Handle::from_rgba(key.width, key.height, pixels(key))
}

/// Small deterministic noise in 0..1 for the stars and the dithering.
fn noise(x: u32, y: u32, salt: u32) -> f32 {
    let mut h = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77))
        .wrapping_add(salt.wrapping_mul(0xC2B2_AE3D));
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn pixels(key: Key) -> Vec<u8> {
    let (w, h) = (key.width as f32, key.height as f32);
    let rgb = |c: [u8; 4]| [c[0], c[1], c[2]].map(|v| v as f32 / 255.0);
    let canvas = rgb(key.canvas);
    let accent = rgb(key.accent);
    // On dark themes the light goes toward white where it is strongest; on light ones it stays a
    // tint, so text over it keeps its contrast.
    let core = if key.light {
        accent
    } else {
        accent.map(|v| v + (1.0 - v) * 0.72)
    };
    let strength = if key.light { 0.34 } else { 1.0 };

    // A globe much wider than the window, so its edge crosses the screen as a long arc. The
    // light comes from the upper right.
    let radius = w * 0.98;
    let (cx, cy) = (w * 0.5, h * f32::from(key.edge) / 100.0 + radius);
    let sun = 0.30_f32;

    let mut out = Vec::with_capacity((w * h) as usize * 4);
    for y in 0..key.height {
        for x in 0..key.width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (dx, dy) = (px - cx, py - cy);
            // Above the edge is positive, inside the globe is negative; in units of the height.
            let above = (dx.hypot(dy) - radius) / h;
            let along = (dx / w - sun).abs();
            let lit = (1.0 - smooth(0.0, 0.80, along)).powf(1.35);

            // The bright line of the edge, the air around it and the far glow.
            let rim = (-(above * h / 1.15).powi(2)).exp() * (0.16 + 0.84 * lit);
            let air = if above >= 0.0 {
                (-above * 15.0).exp() * 0.42 + (-above * 4.6).exp() * 0.17
            } else {
                (above * 34.0).exp() * 0.50
            } * (0.10 + 0.90 * lit);

            let mut pixel = canvas;
            if above < 0.0 {
                // The night side: a shade darker than the canvas, deeper toward the bottom.
                let depth = smooth(0.0, 0.16, -above) * if key.light { 0.035 } else { 0.42 };
                pixel = pixel.map(|v| v * (1.0 - depth));
            } else {
                let star = noise(x / 2, y / 2, 7);
                if star > 0.99915 {
                    // Almost none behind the column of commands: a star there reads as dirt.
                    let clear = 0.1 + 0.9 * smooth(0.21, 0.30, (px / w - 0.5).abs());
                    let fade = smooth(0.02, 0.30, above) * (1.0 - lit * 0.5) * clear;
                    let glint = (star - 0.99915) / 0.00085;
                    let ink = if key.light { 0.0 } else { 1.0 };
                    let mix = fade * (0.10 + 0.42 * glint) * if key.light { 0.4 } else { 1.0 };
                    pixel = pixel.map(|v| v + (ink - v) * mix);
                }
            }
            let (air, rim) = (air * strength, rim * strength);
            for channel in 0..3 {
                let v = pixel[channel];
                let v = v + (accent[channel] - v) * air.min(1.0);
                pixel[channel] = v + (core[channel] - v) * rim.min(1.0);
            }

            // The picture ends in the canvas on every side, whatever the window does with it.
            let edge = smooth(0.0, 0.10, py / h);
            // One step of noise breaks the bands a long dark gradient would show.
            let grain = (noise(x, y, 3) - 0.5) / 255.0;
            for (value, base) in pixel.into_iter().zip(canvas) {
                let v = base + (value - base) * edge + grain;
                out.push((v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
            out.push(255);
        }
    }
    out
}

/// Text over the picture sits on the canvas color, so the contrast of the theme holds there.
#[cfg(test)]
fn luminance(pixel: &[u8]) -> f32 {
    let c = iced::Color::from_rgb8(pixel[0], pixel[1], pixel[2]);
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{DARK, LIGHT};

    #[test]
    fn a_resize_of_a_few_pixels_keeps_the_picture() {
        let mut horizon = Horizon::default();
        let key = Key::new(&DARK, Size::new(1380.0, 820.0));
        assert_eq!(horizon.wants(key), Some(key));
        assert_eq!(horizon.wants(key), None, "already being painted");
        horizon.painted(key, paint(key));
        assert!(horizon.handle().is_some());
        let near = Key::new(&DARK, Size::new(1384.0, 823.0));
        assert_eq!(horizon.wants(near), None);
        assert!(horizon
            .wants(Key::new(&LIGHT, Size::new(1380.0, 820.0)))
            .is_some());
    }

    #[test]
    fn a_low_window_keeps_the_globe_under_the_text() {
        let edge = |height: f32| Key::new(&DARK, Size::new(1000.0, height)).edge;
        assert_eq!(edge(820.0), 80);
        assert_eq!(edge(600.0), 95);
        assert_eq!(edge(450.0), 105);
    }

    #[test]
    fn the_light_is_on_the_edge_and_the_text_area_stays_calm() {
        for tokens in [DARK, LIGHT] {
            let key = Key::new(&tokens, Size::new(1280.0, 800.0));
            let picture = pixels(key);
            assert_eq!(picture.len() as u32, key.width * key.height * 4);
            let at = |x: f32, y: f32| {
                let (x, y) = (
                    (key.width as f32 * x) as usize,
                    (key.height as f32 * y) as usize,
                );
                let start = (y * key.width as usize + x) * 4;
                luminance(&picture[start..start + 3])
            };
            let canvas = {
                let c = tokens.bg_root;
                0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
            };
            // The upper half, where the title and the commands are, is the canvas.
            assert!((at(0.5, 0.25) - canvas).abs() < 0.05);
            let brightest = (700..950)
                .map(|y| (at(0.7, y as f32 / 1000.0) - canvas).abs())
                .fold(0.0, f32::max);
            assert!(brightest > 0.1, "{brightest}");
        }
    }
}
