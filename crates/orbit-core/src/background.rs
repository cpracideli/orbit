use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{HexColor, WCAG_AA_MIN_CONTRAST};

/// Default background image opacity (`1.0` = 100%).
pub const DEFAULT_BACKGROUND_OPACITY: f32 = 1.0;
/// Default theme-colored scrim overlay (`0.72` = 72%) so terminal text remains legible.
pub const DEFAULT_BACKGROUND_OVERLAY: f32 = 0.72;
/// Default Gaussian blur radius in pixels (`0.0` = disabled).
pub const DEFAULT_BACKGROUND_BLUR: f32 = 0.0;
/// Maximum supported Gaussian blur radius in pixels.
pub const MAX_BACKGROUND_BLUR: f32 = 20.0;
/// Hard safety cap per axis when tiling tiny images to prevent pathological draw counts.
pub const MAX_BACKGROUND_TILES_PER_AXIS: usize = 64;
/// Relative viewport size change required before re-decoding cached Cover/Contain images.
pub const RESIZE_REDECODE_RATIO_THRESHOLD: f32 = 0.15;
/// Minimum absolute pixel delta before re-decoding cached Cover/Contain images.
pub const RESIZE_REDECODE_MIN_DELTA_PX: u32 = 120;
/// Upper dimension cap for decoded background textures to bound RAM/VRAM usage.
pub const MAX_BACKGROUND_DECODE_DIM: u32 = 3840;
/// Supported background image extensions (lowercase).
pub const SUPPORTED_BACKGROUND_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// How the background image is fitted inside its target surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundFitMode {
    /// Scale proportionally to completely cover the container, cropping overflow.
    #[default]
    Cover,
    /// Scale proportionally to fit entirely inside the container (letterboxed).
    Contain,
    /// Render at natural size centered inside the container.
    Center,
    /// Repeat at natural size across the container from the top-left corner.
    Tile,
}

pub const ALL_BACKGROUND_FIT_MODES: &[BackgroundFitMode] = &[
    BackgroundFitMode::Cover,
    BackgroundFitMode::Contain,
    BackgroundFitMode::Center,
    BackgroundFitMode::Tile,
];

impl BackgroundFitMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cover => "Preencher",
            Self::Contain => "Ajustar",
            Self::Center => "Centralizar",
            Self::Tile => "Repetir",
        }
    }
}

/// Which region of Orbit receives the background image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundScope {
    /// Only behind terminal panes.
    #[default]
    Terminal,
    /// Behind the entire window with translucent chrome panels.
    Window,
}

pub const ALL_BACKGROUND_SCOPES: &[BackgroundScope] =
    &[BackgroundScope::Terminal, BackgroundScope::Window];

impl BackgroundScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Só terminal",
            Self::Window => "Janela inteira",
        }
    }
}

/// Persisted background image settings stored under `[background]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundImageConfig {
    /// Absolute or user-chosen path to the background image file (`None` = solid theme color).
    pub path: Option<PathBuf>,
    /// Fit mode (`cover`, `contain`, `center`, `tile`).
    pub mode: BackgroundFitMode,
    /// Image opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// Scrim/overlay strength using the active theme's background color in `0.0..=1.0`.
    pub overlay: f32,
    /// Optional blur sigma in pixels (`0.0..=MAX_BACKGROUND_BLUR`), pre-processed once on decode.
    pub blur: f32,
    /// Target surface scope (`terminal` or `window`).
    pub scope: BackgroundScope,
}

impl Default for BackgroundImageConfig {
    fn default() -> Self {
        Self {
            path: None,
            mode: BackgroundFitMode::Cover,
            opacity: DEFAULT_BACKGROUND_OPACITY,
            overlay: DEFAULT_BACKGROUND_OVERLAY,
            blur: DEFAULT_BACKGROUND_BLUR,
            scope: BackgroundScope::Terminal,
        }
    }
}

impl BackgroundImageConfig {
    pub fn clamp_opacity(value: f32) -> f32 {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            DEFAULT_BACKGROUND_OPACITY
        }
    }

    pub fn clamp_overlay(value: f32) -> f32 {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            DEFAULT_BACKGROUND_OVERLAY
        }
    }

    pub fn clamp_blur(value: f32) -> f32 {
        if value.is_finite() {
            value.clamp(0.0, MAX_BACKGROUND_BLUR)
        } else {
            DEFAULT_BACKGROUND_BLUR
        }
    }

    /// Normalize path and clamp all numeric values into safe finite ranges.
    pub fn sanitized(mut self) -> Self {
        self.path = self.path.and_then(|p| {
            let trimmed = p.to_string_lossy().trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed))
            }
        });
        self.opacity = Self::clamp_opacity(self.opacity);
        self.overlay = Self::clamp_overlay(self.overlay);
        self.blur = Self::clamp_blur(self.blur);
        self
    }

    /// Return the configured image path if non-empty.
    pub fn normalized_path(&self) -> Option<&Path> {
        self.path
            .as_deref()
            .filter(|p| !p.to_string_lossy().trim().is_empty())
    }

    pub fn is_enabled(&self) -> bool {
        self.normalized_path().is_some()
    }

    pub fn has_blur(&self) -> bool {
        self.blur.is_finite() && self.blur >= 0.5
    }

    /// Panel alpha to apply to chrome surfaces when whole-window scope is active.
    pub fn panel_surface_alpha(&self) -> f32 {
        window_panel_alpha_for_overlay(self.overlay)
    }
}

/// Draw rectangle in local container coordinates (`(0, 0)` = top-left of container).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackgroundRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Compute draw rectangle(s) for placing an image of `(image_w, image_h)` inside
/// `(container_w, container_h)` according to `mode`.
///
/// The renderer is expected to clip to `(0, 0, container_w, container_h)`.
pub fn compute_background_rects(
    container_w: f32,
    container_h: f32,
    image_w: f32,
    image_h: f32,
    mode: BackgroundFitMode,
) -> Vec<BackgroundRect> {
    if !container_w.is_finite()
        || !container_h.is_finite()
        || !image_w.is_finite()
        || !image_h.is_finite()
        || container_w <= 0.0
        || container_h <= 0.0
        || image_w <= 0.0
        || image_h <= 0.0
    {
        return Vec::new();
    }

    match mode {
        BackgroundFitMode::Cover => {
            let scale = (container_w / image_w).max(container_h / image_h);
            let width = image_w * scale;
            let height = image_h * scale;
            vec![BackgroundRect {
                x: (container_w - width) * 0.5,
                y: (container_h - height) * 0.5,
                width,
                height,
            }]
        }
        BackgroundFitMode::Contain => {
            let scale = (container_w / image_w).min(container_h / image_h);
            let width = image_w * scale;
            let height = image_h * scale;
            vec![BackgroundRect {
                x: (container_w - width) * 0.5,
                y: (container_h - height) * 0.5,
                width,
                height,
            }]
        }
        BackgroundFitMode::Center => vec![BackgroundRect {
            x: (container_w - image_w) * 0.5,
            y: (container_h - image_h) * 0.5,
            width: image_w,
            height: image_h,
        }],
        BackgroundFitMode::Tile => {
            let cols = (container_w / image_w)
                .ceil()
                .clamp(1.0, MAX_BACKGROUND_TILES_PER_AXIS as f32) as usize;
            let rows = (container_h / image_h)
                .ceil()
                .clamp(1.0, MAX_BACKGROUND_TILES_PER_AXIS as f32) as usize;
            let mut rects = Vec::with_capacity(cols * rows);
            for r in 0..rows {
                let y = r as f32 * image_h;
                for c in 0..cols {
                    let x = c as f32 * image_w;
                    rects.push(BackgroundRect {
                        x,
                        y,
                        width: image_w,
                        height: image_h,
                    });
                }
            }
            rects
        }
    }
}

/// Compute the cached texture dimensions for decoding/resizing a background image.
///
/// - Never upscales beyond `(src_w, src_h)`.
/// - For `Cover`/`Contain`, scales down proportionally to fit the target viewport.
/// - For `Center`/`Tile`, preserves natural dimensions up to [`MAX_BACKGROUND_DECODE_DIM`].
pub fn compute_target_decode_size(
    src_w: u32,
    src_h: u32,
    viewport_w: u32,
    viewport_h: u32,
    mode: BackgroundFitMode,
) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (1, 1);
    }

    let vp_w = viewport_w.clamp(320, MAX_BACKGROUND_DECODE_DIM) as f32;
    let vp_h = viewport_h.clamp(240, MAX_BACKGROUND_DECODE_DIM) as f32;
    let sw = src_w as f32;
    let sh = src_h as f32;

    let scale = match mode {
        BackgroundFitMode::Cover => (vp_w / sw).max(vp_h / sh).min(1.0),
        BackgroundFitMode::Contain => (vp_w / sw).min(vp_h / sh).min(1.0),
        BackgroundFitMode::Center | BackgroundFitMode::Tile => {
            let max_dim = MAX_BACKGROUND_DECODE_DIM as f32;
            (max_dim / sw).min(max_dim / sh).min(1.0)
        }
    };

    let mut dst_w = (sw * scale).round().max(1.0) as u32;
    let mut dst_h = (sh * scale).round().max(1.0) as u32;

    // Also clamp extreme aspect ratios so neither axis exceeds MAX_BACKGROUND_DECODE_DIM.
    if dst_w > MAX_BACKGROUND_DECODE_DIM || dst_h > MAX_BACKGROUND_DECODE_DIM {
        let cap_scale = (MAX_BACKGROUND_DECODE_DIM as f32 / dst_w as f32)
            .min(MAX_BACKGROUND_DECODE_DIM as f32 / dst_h as f32);
        dst_w = (dst_w as f32 * cap_scale).round().max(1.0) as u32;
        dst_h = (dst_h as f32 * cap_scale).round().max(1.0) as u32;
    }

    (dst_w.min(src_w).max(1), dst_h.min(src_h).max(1))
}

/// Decide whether a window resize is significant enough to invalidate and re-decode the cached
/// background texture.
pub fn should_redecode_for_resize(
    cached_viewport: (u32, u32),
    new_viewport: (u32, u32),
    mode: BackgroundFitMode,
) -> bool {
    match mode {
        BackgroundFitMode::Center | BackgroundFitMode::Tile => false,
        BackgroundFitMode::Cover | BackgroundFitMode::Contain => {
            let (cw, ch) = cached_viewport;
            let (nw, nh) = new_viewport;
            if cw == 0 || ch == 0 || nw == 0 || nh == 0 {
                return false;
            }
            let dw = cw.abs_diff(nw);
            let dh = ch.abs_diff(nh);
            let ratio_w = dw as f32 / cw as f32;
            let ratio_h = dh as f32 / ch as f32;
            (dw >= RESIZE_REDECODE_MIN_DELTA_PX && ratio_w >= RESIZE_REDECODE_RATIO_THRESHOLD)
                || (dh >= RESIZE_REDECODE_MIN_DELTA_PX
                    && ratio_h >= RESIZE_REDECODE_RATIO_THRESHOLD)
        }
    }
}

/// Compute the average RGB color of an RGBA8 pixel buffer, compositing pixel alpha over
/// `fallback_bg` so transparent images produce accurate average luminance.
pub fn average_rgba_color(rgba: &[u8], fallback_bg: HexColor) -> HexColor {
    let pixel_count = rgba.len() / 4;
    if pixel_count == 0 {
        return HexColor::rgb(fallback_bg.r, fallback_bg.g, fallback_bg.b);
    }

    // Subsample large images cleanly so average calculation is always sub-millisecond.
    let stride = (pixel_count / 16_384).max(1);
    let mut sum_r: f64 = 0.0;
    let mut sum_g: f64 = 0.0;
    let mut sum_b: f64 = 0.0;
    let mut samples: u64 = 0;

    let bg_r = f64::from(fallback_bg.r);
    let bg_g = f64::from(fallback_bg.g);
    let bg_b = f64::from(fallback_bg.b);

    let mut idx = 0usize;
    while idx < pixel_count {
        let off = idx * 4;
        let a = f64::from(rgba[off + 3]) / 255.0;
        let inv = 1.0 - a;
        sum_r += f64::from(rgba[off]) * a + bg_r * inv;
        sum_g += f64::from(rgba[off + 1]) * a + bg_g * inv;
        sum_b += f64::from(rgba[off + 2]) * a + bg_b * inv;
        samples += 1;
        idx += stride;
    }

    if samples == 0 {
        return HexColor::rgb(fallback_bg.r, fallback_bg.g, fallback_bg.b);
    }

    let n = samples as f64;
    HexColor::rgb(
        (sum_r / n).round().clamp(0.0, 255.0) as u8,
        (sum_g / n).round().clamp(0.0, 255.0) as u8,
        (sum_b / n).round().clamp(0.0, 255.0) as u8,
    )
}

/// Blend the solid theme background, the image's average color (at `opacity`), and the
/// theme-colored overlay scrim (at `overlay`), matching the exact render layer order:
/// 1. Solid `theme_bg`
/// 2. Image at `opacity`
/// 3. `theme_bg` overlay scrim at `overlay`
pub fn blend_background_color(
    theme_bg: HexColor,
    image_avg: HexColor,
    opacity: f32,
    overlay: f32,
) -> HexColor {
    let op = BackgroundImageConfig::clamp_opacity(opacity);
    let ov = BackgroundImageConfig::clamp_overlay(overlay);
    let after_image = theme_bg.blend(image_avg, op);
    let blended = after_image.blend(theme_bg, ov);
    HexColor::rgb(blended.r, blended.g, blended.b)
}

/// Contrast assessment for terminal text over the composited background image + overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackgroundContrastAssessment {
    /// Average effective background color behind terminal text.
    pub effective_bg: HexColor,
    /// WCAG 2.1 contrast ratio between terminal foreground and `effective_bg`.
    pub contrast_ratio: f32,
    /// `true` when `contrast_ratio < WCAG_AA_MIN_CONTRAST` (`4.5:1`).
    pub is_low_contrast: bool,
    /// Minimum overlay in `0.0..=1.0` (1% granularity) that raises contrast to at least `4.5:1`,
    /// or `None` if contrast already passes or even 100% solid `theme_bg` cannot reach `4.5:1`.
    pub recommended_overlay: Option<f32>,
}

/// Evaluate terminal text legibility over a decoded background image and compute the minimum
/// overlay needed to restore WCAG AA (`4.5:1`) contrast when below threshold.
pub fn assess_background_contrast(
    term_fg: HexColor,
    theme_bg: HexColor,
    image_avg: HexColor,
    opacity: f32,
    overlay: f32,
) -> BackgroundContrastAssessment {
    let op = BackgroundImageConfig::clamp_opacity(opacity);
    let ov = BackgroundImageConfig::clamp_overlay(overlay);
    let effective_bg = blend_background_color(theme_bg, image_avg, op, ov);
    let contrast_ratio = term_fg.contrast_ratio(effective_bg);
    let is_low_contrast = contrast_ratio < WCAG_AA_MIN_CONTRAST;

    let recommended_overlay =
        if !is_low_contrast || term_fg.contrast_ratio(theme_bg) < WCAG_AA_MIN_CONTRAST {
            None
        } else {
            let start_pct = (ov * 100.0).ceil().clamp(0.0, 100.0) as u32;
            let mut found = None;
            for pct in start_pct..=100 {
                let candidate = pct as f32 / 100.0;
                let bg = blend_background_color(theme_bg, image_avg, op, candidate);
                if term_fg.contrast_ratio(bg) >= WCAG_AA_MIN_CONTRAST {
                    found = Some(candidate);
                    break;
                }
            }
            found.or(Some(1.0))
        };

    BackgroundContrastAssessment {
        effective_bg,
        contrast_ratio,
        is_low_contrast,
        recommended_overlay,
    }
}

/// Map the configured scrim overlay (`0.0..=1.0`) to a subtle translucent alpha for chrome panels
/// (sidebar, tab bar, status bar, explorer, notes, editor) when [`BackgroundScope::Window`] is active.
pub fn window_panel_alpha_for_overlay(overlay: f32) -> f32 {
    let ov = BackgroundImageConfig::clamp_overlay(overlay);
    if ov >= 0.995 {
        1.0
    } else {
        (0.38 + ov * 0.52).clamp(0.38, 0.92)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_cover_rects_filling_and_centering_container() {
        // Landscape 1600x900 image inside 1000x1000 square container => scale = 1000/900
        let rects =
            compute_background_rects(1000.0, 1000.0, 1600.0, 900.0, BackgroundFitMode::Cover);
        assert_eq!(rects.len(), 1);
        let r = rects[0];
        assert!((r.height - 1000.0).abs() < 0.01);
        assert!(r.width > 1000.0);
        assert!((r.y - 0.0).abs() < 0.01);
        assert!(r.x < 0.0);
        assert!((r.x + r.width * 0.5 - 500.0).abs() < 0.01);
    }

    #[test]
    fn computes_contain_rects_fitting_inside_container() {
        // 1600x800 (2:1) inside 1000x1000 => 1000x500 centered vertically
        let rects =
            compute_background_rects(1000.0, 1000.0, 1600.0, 800.0, BackgroundFitMode::Contain);
        assert_eq!(rects.len(), 1);
        let r = rects[0];
        assert!((r.width - 1000.0).abs() < 0.01);
        assert!((r.height - 500.0).abs() < 0.01);
        assert!((r.x - 0.0).abs() < 0.01);
        assert!((r.y - 250.0).abs() < 0.01);
    }

    #[test]
    fn computes_center_rects_preserving_natural_dimensions() {
        let rects =
            compute_background_rects(1280.0, 800.0, 400.0, 300.0, BackgroundFitMode::Center);
        assert_eq!(rects.len(), 1);
        let r = rects[0];
        assert_eq!(r.width, 400.0);
        assert_eq!(r.height, 300.0);
        assert!((r.x - 440.0).abs() < 0.01);
        assert!((r.y - 250.0).abs() < 0.01);
    }

    #[test]
    fn computes_tile_rects_and_caps_tiny_tiles() {
        let rects = compute_background_rects(500.0, 300.0, 200.0, 150.0, BackgroundFitMode::Tile);
        // ceil(500/200) = 3 cols, ceil(300/150) = 2 rows => 6 tiles
        assert_eq!(rects.len(), 6);
        assert_eq!(
            rects[0],
            BackgroundRect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 150.0
            }
        );
        assert_eq!(
            rects[5],
            BackgroundRect {
                x: 400.0,
                y: 150.0,
                width: 200.0,
                height: 150.0
            }
        );

        // Degenerate 1x1 tile must be capped cleanly
        let capped = compute_background_rects(1000.0, 1000.0, 1.0, 1.0, BackgroundFitMode::Tile);
        assert_eq!(
            capped.len(),
            MAX_BACKGROUND_TILES_PER_AXIS * MAX_BACKGROUND_TILES_PER_AXIS
        );

        // Zero or NaN sizes produce empty rects
        assert!(
            compute_background_rects(0.0, 800.0, 100.0, 100.0, BackgroundFitMode::Cover).is_empty()
        );
        assert!(
            compute_background_rects(800.0, f32::NAN, 100.0, 100.0, BackgroundFitMode::Cover)
                .is_empty()
        );
    }

    #[test]
    fn computes_decode_target_without_upscaling_and_detects_significant_resize() {
        // 4K image in 1280x800 Cover => downscaled so height = 800 (width ~1422)
        let (w, h) = compute_target_decode_size(3840, 2160, 1280, 800, BackgroundFitMode::Cover);
        assert_eq!(h, 800);
        assert!((w as i32 - 1422).abs() <= 2);

        // Small 640x480 image must never upscale in Cover/Contain
        assert_eq!(
            compute_target_decode_size(640, 480, 1920, 1080, BackgroundFitMode::Cover),
            (640, 480)
        );

        // Tile preserves natural tile size
        assert_eq!(
            compute_target_decode_size(256, 256, 1920, 1080, BackgroundFitMode::Tile),
            (256, 256)
        );

        // Small resize does not re-decode; large resize in Cover does; Tile/Center never do
        assert!(!should_redecode_for_resize(
            (1280, 800),
            (1340, 840),
            BackgroundFitMode::Cover
        ));
        assert!(should_redecode_for_resize(
            (1280, 800),
            (1600, 900),
            BackgroundFitMode::Cover
        ));
        assert!(!should_redecode_for_resize(
            (1280, 800),
            (2560, 1440),
            BackgroundFitMode::Tile
        ));
        assert!(!should_redecode_for_resize(
            (1280, 800),
            (2560, 1440),
            BackgroundFitMode::Center
        ));
    }

    #[test]
    fn averages_rgba_pixels_including_alpha_compositing() {
        let dark_bg = HexColor::rgb(0, 0, 0);
        // 2 opaque white pixels + 2 opaque black pixels => ~128 gray
        let pixels = [
            255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255,
        ];
        let avg = average_rgba_color(&pixels, dark_bg);
        assert!((i16::from(avg.r) - 128).abs() <= 1);
        assert!((i16::from(avg.g) - 128).abs() <= 1);
        assert!((i16::from(avg.b) - 128).abs() <= 1);

        // Fully transparent white pixels composited over dark_bg => dark_bg
        let transparent = [255, 255, 255, 0, 255, 255, 255, 0];
        assert_eq!(average_rgba_color(&transparent, dark_bg), dark_bg);
    }

    #[test]
    fn blends_overlay_and_recommends_minimum_overlay_for_wcag_aa_contrast() {
        let dark_bg = HexColor::rgb(13, 14, 19);
        let light_fg = HexColor::rgb(236, 238, 244);
        let bright_wallpaper = HexColor::rgb(250, 250, 250);

        // Bright white wallpaper with 20% overlay on dark theme fails WCAG AA
        let low = assess_background_contrast(light_fg, dark_bg, bright_wallpaper, 1.0, 0.20);
        assert!(low.is_low_contrast);
        assert!(low.contrast_ratio < WCAG_AA_MIN_CONTRAST);
        let rec = low
            .recommended_overlay
            .expect("should recommend minimum overlay");
        assert!(rec > 0.20 && rec <= 1.0);

        // Applying recommended_overlay must satisfy >= 4.5:1
        let fixed = assess_background_contrast(light_fg, dark_bg, bright_wallpaper, 1.0, rec);
        assert!(!fixed.is_low_contrast);
        assert!(fixed.contrast_ratio >= WCAG_AA_MIN_CONTRAST);
        assert_eq!(fixed.recommended_overlay, None);

        // Dark wallpaper on dark theme passes even at 0% overlay
        let dark_wallpaper = HexColor::rgb(20, 24, 34);
        let ok = assess_background_contrast(light_fg, dark_bg, dark_wallpaper, 1.0, 0.0);
        assert!(!ok.is_low_contrast);
        assert_eq!(ok.recommended_overlay, None);

        // If theme itself has impossible contrast (fg == bg) and wallpaper is also dark,
        // no overlay can raise contrast to WCAG AA so recommended_overlay is None.
        let impossible = assess_background_contrast(dark_bg, dark_bg, dark_wallpaper, 1.0, 0.0);
        assert!(impossible.is_low_contrast);
        assert_eq!(impossible.recommended_overlay, None);
    }

    #[test]
    fn sanitizes_background_config_and_migrates_legacy_toml() {
        let dirty = BackgroundImageConfig {
            path: Some(PathBuf::from("   ")),
            mode: BackgroundFitMode::Tile,
            opacity: f32::NAN,
            overlay: 2.5,
            blur: -4.0,
            scope: BackgroundScope::Window,
        }
        .sanitized();
        assert_eq!(dirty.path, None);
        assert_eq!(dirty.opacity, DEFAULT_BACKGROUND_OPACITY);
        assert_eq!(dirty.overlay, 1.0);
        assert_eq!(dirty.blur, 0.0);

        // Partial TOML table with only `path` uses serde defaults for all other fields
        let partial: BackgroundImageConfig =
            toml::from_str(r#"path = "/wallpapers/space.webp""#).expect("parse partial");
        assert_eq!(
            partial.path.as_deref(),
            Some(Path::new("/wallpapers/space.webp"))
        );
        assert_eq!(partial.mode, BackgroundFitMode::Cover);
        assert_eq!(partial.opacity, DEFAULT_BACKGROUND_OPACITY);
        assert_eq!(partial.overlay, DEFAULT_BACKGROUND_OVERLAY);
        assert_eq!(partial.blur, DEFAULT_BACKGROUND_BLUR);
        assert_eq!(partial.scope, BackgroundScope::Terminal);

        // Window panel alpha stays translucent below 100% overlay and reaches 1.0 at 100%
        assert!(window_panel_alpha_for_overlay(0.0) < 0.5);
        assert!(window_panel_alpha_for_overlay(0.72) < 0.90);
        assert_eq!(window_panel_alpha_for_overlay(1.0), 1.0);
    }
}
