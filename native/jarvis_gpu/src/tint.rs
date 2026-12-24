//! Workstream A3 — Adaptive Ambient Tint (OKLCH Chroma/Lightness Clamping + WCAG 4.5:1 Guard + 500 ms Easing).
//!
//! Converts extracted album-art sRGB colors into Björn Ottosson's OKLab/OKLCH perceptual color
//! space, caps chroma (`C <= 0.085`) and pins lightness low (`L <= 0.25`) so ambient mesh/card
//! background layers remain refined inside the dark-glass obsidian aesthetic.
//!
//! Verifies WCAG 2.1 contrast (`>= 4.5:1`) for both primary (`#FFFFFF`) and secondary (`65% white`)
//! text over the composited tinted surface, automatically falling back to neutral obsidian if
//! violated, and eases tint changes smoothly over ~500 ms when tracks switch.

#![allow(dead_code)]

use crate::ffi::rgba;

const MAX_CHROMA: f32 = 0.085;
const TARGET_LIGHTNESS: f32 = 0.25;
const MIN_WCAG_RATIO: f32 = 4.5;
const MAX_TINT_ALPHA: f32 = 0.28;
/// 98% settling time ≈ 520 ms (exact Brief v2 target: 400–600 ms).
const EASE_TAU_SEC: f32 = 0.145;
const CHANNEL_SNAP_EPS: f32 = 0.0025;

fn srgb_to_linear(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

pub fn unpack_rgb_f32(col: u32) -> [f32; 3] {
    [
        ((col >> 24) & 0xFF) as f32 / 255.0,
        ((col >> 16) & 0xFF) as f32 / 255.0,
        ((col >> 8) & 0xFF) as f32 / 255.0,
    ]
}

pub fn pack_rgb_f32(rgb: [f32; 3], alpha: u8) -> u32 {
    rgba(
        (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        alpha,
    )
}

/// Convert sRGB `[0..1]^3` -> OKLCH `(L, C, h_rad)` via Björn Ottosson's exact OKLab matrices.
pub fn srgb_to_oklch(srgb: [f32; 3]) -> (f32, f32, f32) {
    let r = srgb_to_linear(srgb[0]);
    let g = srgb_to_linear(srgb[1]);
    let b = srgb_to_linear(srgb[2]);

    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;

    let l_ = l.max(0.0).cbrt();
    let m_ = m.max(0.0).cbrt();
    let s_ = s.max(0.0).cbrt();

    let ok_l = 0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_;
    let ok_a = 1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_;
    let ok_b = 0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_;

    let c = (ok_a * ok_a + ok_b * ok_b).sqrt();
    let h = ok_b.atan2(ok_a);
    (ok_l, c, h)
}

/// Convert OKLCH `(L, C, h_rad)` -> clamped sRGB `[0..1]^3`.
pub fn oklch_to_srgb(ok_l: f32, c: f32, h: f32) -> [f32; 3] {
    let ok_a = c * h.cos();
    let ok_b = c * h.sin();

    let l_ = ok_l + 0.3963377774 * ok_a + 0.2158037573 * ok_b;
    let m_ = ok_l - 0.1055613458 * ok_a - 0.0638541728 * ok_b;
    let s_ = ok_l - 0.0894841775 * ok_a - 1.2914855480 * ok_b;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let r = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let g = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let b = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;

    [linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b)]
}

/// WCAG 2.1 relative luminance of an sRGB color `[0..1]^3`.
pub fn relative_luminance(srgb: [f32; 3]) -> f32 {
    0.2126 * srgb_to_linear(srgb[0])
        + 0.7152 * srgb_to_linear(srgb[1])
        + 0.0722 * srgb_to_linear(srgb[2])
}

/// WCAG 2.1 contrast ratio `(L_light + 0.05) / (L_dark + 0.05)`.
pub fn wcag_contrast_ratio(fg: [f32; 3], bg: [f32; 3]) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

fn alpha_blend(fg: [f32; 3], bg: [f32; 3], alpha: f32) -> [f32; 3] {
    let a = alpha.clamp(0.0, 1.0);
    [
        fg[0] * a + bg[0] * (1.0 - a),
        fg[1] * a + bg[1] * (1.0 - a),
        fg[2] * a + bg[2] * (1.0 - a),
    ]
}

/// Clamp an album color into a restrained OKLCH ambient tint and guarantee WCAG >= 4.5:1
/// contrast for both primary (`#FFFFFF`) and secondary (`65% white`) text over `surface_rgb`.
/// Falls back cleanly to neutral `surface_rgb` if WCAG contrast cannot be satisfied.
pub fn derive_safe_oklch_tint(raw_rgba: u32, surface_rgb: [u8; 3]) -> [f32; 3] {
    let base = [
        surface_rgb[0] as f32 / 255.0,
        surface_rgb[1] as f32 / 255.0,
        surface_rgb[2] as f32 / 255.0,
    ];
    let raw = unpack_rgb_f32(raw_rgba);
    let (l_in, c_in, h) = srgb_to_oklch(raw);

    let mut target_l = l_in.min(TARGET_LIGHTNESS).max(0.14);
    let mut target_c = c_in.min(MAX_CHROMA);

    for _ in 0..5 {
        let candidate = oklch_to_srgb(target_l, target_c, h);
        // Simulate worst-case background compositing at peak ambient lobe opacity
        let bg = alpha_blend(candidate, base, MAX_TINT_ALPHA);
        let primary_fg = [1.0, 1.0, 1.0];
        let secondary_fg = alpha_blend([1.0, 1.0, 1.0], bg, 0.65);

        let cr_primary = wcag_contrast_ratio(primary_fg, bg);
        let cr_secondary = wcag_contrast_ratio(secondary_fg, bg);
        if cr_primary >= MIN_WCAG_RATIO && cr_secondary >= MIN_WCAG_RATIO {
            return candidate;
        }
        target_l *= 0.72;
        target_c *= 0.72;
    }

    // Neutral fallback when surface itself is too bright for safe tinted contrast
    base
}

/// Eases primary & secondary adaptive ambient tints over ~500 ms on track changes.
#[derive(Clone, Debug)]
pub struct AdaptiveTintAnimator {
    cur_c1: [f32; 3],
    cur_c2: [f32; 3],
    tgt_c1: [f32; 3],
    tgt_c2: [f32; 3],
    initialized: bool,
}

impl AdaptiveTintAnimator {
    pub fn new() -> Self {
        let neutral = [11.0 / 255.0, 11.0 / 255.0, 13.0 / 255.0];
        Self {
            cur_c1: neutral,
            cur_c2: neutral,
            tgt_c1: neutral,
            tgt_c2: neutral,
            initialized: false,
        }
    }

    pub fn set_targets(&mut self, raw_c1: u32, raw_c2: u32, surface_rgb: [u8; 3]) {
        let s1 = derive_safe_oklch_tint(raw_c1, surface_rgb);
        let s2 = derive_safe_oklch_tint(raw_c2, surface_rgb);
        if !self.initialized {
            self.cur_c1 = s1;
            self.cur_c2 = s2;
            self.initialized = true;
        }
        self.tgt_c1 = s1;
        self.tgt_c2 = s2;
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0005, 0.05);
        let k = 1.0 - (-dt / EASE_TAU_SEC).exp();
        let mut moving = false;
        for i in 0..3 {
            let d1 = self.tgt_c1[i] - self.cur_c1[i];
            if d1.abs() > CHANNEL_SNAP_EPS {
                self.cur_c1[i] += d1 * k;
                moving = true;
            } else {
                self.cur_c1[i] = self.tgt_c1[i];
            }
            let d2 = self.tgt_c2[i] - self.cur_c2[i];
            if d2.abs() > CHANNEL_SNAP_EPS {
                self.cur_c2[i] += d2 * k;
                moving = true;
            } else {
                self.cur_c2[i] = self.tgt_c2[i];
            }
        }
        moving
    }

    pub fn is_animating(&self) -> bool {
        (0..3).any(|i| {
            (self.tgt_c1[i] - self.cur_c1[i]).abs() > CHANNEL_SNAP_EPS
                || (self.tgt_c2[i] - self.cur_c2[i]).abs() > CHANNEL_SNAP_EPS
        })
    }

    pub fn colors_rgba(&self) -> (u32, u32) {
        (pack_rgb_f32(self.cur_c1, 255), pack_rgb_f32(self.cur_c2, 255))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neon_album_art_is_clamped_in_oklch_and_meets_wcag_45() {
        let neon_yellow = rgba(255, 250, 0, 255);
        let neon_magenta = rgba(255, 0, 220, 255);
        let obsidian = [11u8, 11, 13];

        for raw in [neon_yellow, neon_magenta, rgba(255, 255, 255, 255), rgba(0, 255, 180, 255)] {
            let tint = derive_safe_oklch_tint(raw, obsidian);
            let (l, c, _) = srgb_to_oklch(tint);
            assert!(l <= TARGET_LIGHTNESS + 0.02, "lightness must stay low: L={l}");
            assert!(c <= MAX_CHROMA + 0.01, "chroma must be capped: C={c}");

            let base = [11.0 / 255.0, 11.0 / 255.0, 13.0 / 255.0];
            let bg = alpha_blend(tint, base, MAX_TINT_ALPHA);
            let sec_fg = alpha_blend([1.0, 1.0, 1.0], bg, 0.65);
            assert!(wcag_contrast_ratio([1.0, 1.0, 1.0], bg) >= MIN_WCAG_RATIO);
            assert!(wcag_contrast_ratio(sec_fg, bg) >= MIN_WCAG_RATIO);
        }
    }

    #[test]
    fn falls_back_to_neutral_when_surface_violates_wcag() {
        // Artificially bright surface where white text cannot meet 4.5:1
        let bright_surface = [210u8, 210, 215];
        let tint = derive_safe_oklch_tint(rgba(255, 40, 80, 255), bright_surface);
        assert!((tint[0] - 210.0 / 255.0).abs() < 0.01);
        assert!((tint[1] - 210.0 / 255.0).abs() < 0.01);
        assert!((tint[2] - 215.0 / 255.0).abs() < 0.01);
    }

    #[test]
    fn track_change_eases_smoothly_over_500ms() {
        let mut anim = AdaptiveTintAnimator::new();
        let obs = [11u8, 11, 13];
        anim.set_targets(rgba(255, 40, 40, 255), rgba(200, 30, 80, 255), obs);
        let (start_c1, _) = anim.colors_rgba();

        // Switch track to deep blue
        anim.set_targets(rgba(20, 120, 255, 255), rgba(40, 200, 255, 255), obs);
        assert!(anim.is_animating());

        // After 100ms (6 frames @ 60Hz): still partway through transition
        for _ in 0..6 {
            anim.step(1.0 / 60.0);
        }
        let (mid_c1, _) = anim.colors_rgba();
        assert_ne!(mid_c1, start_c1);
        assert!(anim.is_animating(), "should still be easing at 100ms");

        // After ~700ms total: settled cleanly
        for _ in 0..42 {
            anim.step(1.0 / 60.0);
        }
        assert!(!anim.is_animating(), "should settle cleanly within ~700ms");
    }
}
