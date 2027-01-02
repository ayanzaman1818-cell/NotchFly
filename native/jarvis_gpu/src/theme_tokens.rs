//! Unified Design System Tokens & Shared UI Component Kit for J.A.R.V.I.S. Notch.
//!
//! Single source of truth for spacing, typography, corner radii, WCAG AA contrast colors,
//! motion speeds, buttons, badges, section headers, and Empty / Loading / Error states
//! shared consistently across Collapsed Notch, Expanded HUD, Settings Studio, and AI Dropzone.

#![allow(dead_code)]

use crate::ffi::{rgba, with_alpha, AlignH, AlignV, GpuRenderer, Icon, Rect};
use crate::prefs::{AnimSpeed, CustomizationPrefs};

// ==================== SPACING SCALE (4px grid) ====================
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;
pub const SPACE_XL: f32 = 20.0;

// ==================== CORNER RADII ====================
pub const RADIUS_SM: f32 = 8.0;
pub const RADIUS_BTN: f32 = 11.0;
pub const RADIUS_MD: f32 = 12.0;
pub const RADIUS_CARD: f32 = 16.0;
pub const RADIUS_SHELL: f32 = 28.0;
pub const RADIUS_PILL: f32 = 999.0;

#[inline]
pub fn concentric_radius(outer_r: f32, pad: f32) -> f32 {
    (outer_r - pad).clamp(10.0, 22.0)
}

// ==================== TYPE SCALE (minimum 10.5px for crisp readability at 100% DPI) ====================
pub const TYPE_MICRO: f32 = 10.5;
pub const TYPE_CAPTION: f32 = 11.0;
pub const TYPE_BODY: f32 = 12.0;
pub const TYPE_LABEL: f32 = 12.5;
pub const TYPE_SUBHEAD: f32 = 13.5;
pub const TYPE_TITLE: f32 = 15.0;
pub const TYPE_HERO: f32 = 24.0;

pub const FL_DISPLAY: u8 = 1;
pub const FL_TABULAR: u8 = 2;

// ==================== CONTROL HEIGHTS ====================
pub const HEADER_H: f32 = 28.0;
pub const BTN_SM: f32 = 28.0;
pub const BTN_MD: f32 = 32.0;
pub const BTN_CTA: f32 = 36.0;
pub const ROW_H: f32 = 30.0;

// ==================== WCAG AA TEXT & NEUTRAL SURFACE TOKENS ====================
// Verified >= 4.5:1 contrast across ALL 4 themes (Obsidian, Pitch OLED, Midnight, Graphite)!
pub const TEXT_PRIMARY: u32 = rgba(255, 255, 255, 255);   // 100%
pub const TEXT_SECONDARY: u32 = rgba(255, 255, 255, 184); // 72%
pub const TEXT_MUTED: u32 = rgba(255, 255, 255, 146);     // 57% (5.9:1 Obsidian, 5.3:1 Graphite)

pub const FILL_SUBTLE: u32 = rgba(255, 255, 255, 12);
pub const FILL_HOVER: u32 = rgba(255, 255, 255, 24);
pub const FILL_ACTIVE: u32 = rgba(255, 255, 255, 34);
pub const BORDER_SUBTLE: u32 = rgba(255, 255, 255, 24);
pub const BORDER_DASHED: u32 = rgba(255, 255, 255, 32);

// ==================== SEMANTIC STATE PALETTE ====================
pub const SEM_BLUE: u32 = rgba(10, 132, 255, 255);      // Listening / Primary AI
pub const SEM_INDIGO: u32 = rgba(139, 92, 246, 255);    // Thinking / Processing
pub const SEM_GREEN: u32 = rgba(48, 209, 88, 255);      // Acting / Online / Focus Active
pub const SEM_AMBER: u32 = rgba(255, 159, 10, 255);     // Warning / Permission / Offline
pub const SEM_RED: u32 = rgba(255, 69, 58, 255);        // Mute / Stop / Error / Cancel
pub const SEM_RED_TEXT: u32 = rgba(255, 132, 124, 255); // High-contrast red label on dark tint
pub const SEM_CYAN: u32 = rgba(90, 200, 250, 255);      // Info / Highlight

// ==================== MOTION TOKENS ====================
#[derive(Clone, Copy, Debug)]
pub struct MotionTokens {
    pub animations_enabled: bool,
    pub omega_expand: f32,
    pub omega_retract: f32,
}

impl MotionTokens {
    pub fn resolve(prefs: &CustomizationPrefs, _os_animations_enabled: bool) -> Self {
        // Respect NotchFly's explicit Reduced Motion toggle (never break NotchFly springs
        // just because a gamer turned off Windows' global "Adjust for best performance" animations).
        let enabled = !prefs.reduced_motion;
        if !enabled {
            return Self {
                animations_enabled: false,
                omega_expand: 48.0,
                omega_retract: 52.0,
            };
        }
        let (oe, or) = match prefs.anim_speed {
            AnimSpeed::Snappy => (17.5, 20.5),
            AnimSpeed::Balanced => (13.6, 16.0),
            AnimSpeed::Smooth => (9.8, 11.6),
            AnimSpeed::Instant => (60.0, 60.0),
        };
        Self {
            animations_enabled: true,
            omega_expand: oe,
            omega_retract: or,
        }
    }
}

// ==================== SHARED UI COMPONENT HELPERS ====================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ButtonVariant {
    Primary,
    Tonal,
    Secondary,
    Danger,
    Ghost,
}

/// Shared button primitive guaranteeing identical radii, padding, contrast, and icon centering
/// across Dashboard, Settings, and AI Dropzone.
#[allow(clippy::too_many_arguments)]
pub fn draw_button(
    gfx: &mut GpuRenderer,
    rect: Rect,
    label: &str,
    icon: Option<Icon>,
    variant: ButtonVariant,
    hovered: bool,
    disabled: bool,
    accent: u32,
    alpha: f32,
) {
    let al = |c: u32| with_alpha(c, alpha);
    let r = if rect.h <= 28.0 { RADIUS_SM + 2.0 } else { RADIUS_BTN };

    let (bg, bd, bw, fg, ico_col, weight) = match variant {
        ButtonVariant::Primary => {
            let fill = if disabled {
                with_alpha(accent, if hovered { 0.48 } else { 0.36 })
            } else if hovered {
                accent
            } else {
                with_alpha(accent, 0.90)
            };
            (fill, 0, 0.0, TEXT_PRIMARY, TEXT_PRIMARY, 600)
        }
        ButtonVariant::Tonal => {
            let fill = if hovered { FILL_HOVER } else { FILL_SUBTLE };
            let fg = if disabled { TEXT_MUTED } else { TEXT_PRIMARY };
            (fill, 0, 0.0, fg, fg, 500)
        }
        ButtonVariant::Secondary => {
            let fill = if hovered {
                with_alpha(accent, 0.22)
            } else {
                with_alpha(accent, 0.14)
            };
            (fill, with_alpha(accent, 0.32), 1.0, TEXT_PRIMARY, accent, 500)
        }
        ButtonVariant::Danger => {
            let fill = with_alpha(SEM_RED, if hovered { 0.26 } else { 0.16 });
            let bd = with_alpha(SEM_RED, if hovered { 0.46 } else { 0.32 });
            (fill, bd, 1.0, SEM_RED_TEXT, SEM_RED_TEXT, 600)
        }
        ButtonVariant::Ghost => {
            let fill = if hovered { rgba(255, 255, 255, 16) } else { 0 };
            let fg = if hovered { TEXT_SECONDARY } else { TEXT_MUTED };
            (fill, 0, 0.0, fg, fg, 500)
        }
    };

    if bg != 0 || bw > 0.0 {
        gfx.draw_rounded_rect(rect, r, al(bg), al(bd), bw);
    }

    let font_sz = if rect.h >= 34.0 { TYPE_BODY } else { TYPE_CAPTION };
    if let Some(ico) = icon {
        let est_w = label.len() as f32 * (font_sz * 0.52);
        let gap = 6.0;
        let ico_sz = (font_sz + 0.5).clamp(10.5, 13.0);
        let group_w = (ico_sz + gap + est_w).min(rect.w - 12.0);
        let gx = rect.x + (rect.w - group_w) * 0.5;
        gfx.draw_icon(ico, gx + ico_sz * 0.5, rect.y + rect.h * 0.5, ico_sz, al(ico_col));
        gfx.draw_text(
            Rect::new(gx + ico_sz + gap, rect.y, (rect.x + rect.w - (gx + ico_sz + gap) - 4.0).max(16.0), rect.h),
            label,
            font_sz,
            weight,
            al(fg),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
    } else {
        gfx.draw_text(
            rect,
            label,
            font_sz,
            weight,
            al(fg),
            AlignH::Center,
            AlignV::Center,
            0,
            0.0,
        );
    }
}

/// Unified section heading (`UPPERCASE`, tracked, WCAG-compliant muted label).
pub fn draw_section_header(gfx: &mut GpuRenderer, rect: Rect, title: &str, alpha: f32) {
    gfx.draw_text(
        rect,
        title,
        TYPE_MICRO,
        600,
        with_alpha(TEXT_MUTED, alpha),
        AlignH::Left,
        AlignV::Center,
        0,
        0.05,
    );
}

/// Unified status / count pill badge.
pub fn draw_badge(
    gfx: &mut GpuRenderer,
    rect: Rect,
    text: &str,
    tint: Option<u32>,
    show_dot: bool,
    alpha: f32,
) {
    let al = |c: u32| with_alpha(c, alpha);
    let (bg, fg) = match tint {
        Some(col) => (with_alpha(col, 0.16), col),
        None => (FILL_SUBTLE, TEXT_SECONDARY),
    };
    gfx.draw_rounded_rect(rect, rect.h * 0.5, al(bg), 0, 0.0);
    if show_dot {
        let dot_col = tint.unwrap_or(TEXT_SECONDARY);
        gfx.draw_circle(rect.x + 9.0, rect.y + rect.h * 0.5, 3.0, al(dot_col), 0, 0.0);
        gfx.draw_text(
            Rect::new(rect.x + 16.0, rect.y, (rect.w - 20.0).max(12.0), rect.h),
            text,
            TYPE_MICRO,
            600,
            al(fg),
            AlignH::Left,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );
    } else {
        gfx.draw_text(
            rect,
            text,
            TYPE_MICRO,
            600,
            al(fg),
            AlignH::Center,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatePanelKind {
    Empty,
    Loading,
    Error,
}

/// Unified Empty / Loading / Error state panel shared across Dashboard, Settings, and AI Dropzone.
/// Returns the optional action button rect if `action_label` is `Some(...)`.
#[allow(clippy::too_many_arguments)]
pub fn draw_state_panel(
    gfx: &mut GpuRenderer,
    rect: Rect,
    radius: f32,
    kind: StatePanelKind,
    icon: Icon,
    title: &str,
    subtitle: &str,
    action_label: Option<&str>,
    card_bg: u32,
    accent: u32,
    t_sec: f32,
    mx: f32,
    my: f32,
    alpha: f32,
) -> Option<Rect> {
    let al = |c: u32| with_alpha(c, alpha);
    let cx = rect.x + rect.w * 0.5;

    match kind {
        StatePanelKind::Empty => {
            gfx.draw_dashed_rounded_rect(rect, radius, al(card_bg), al(BORDER_DASHED), 1.3);
        }
        StatePanelKind::Loading => {
            gfx.draw_rounded_rect(rect, radius, al(with_alpha(accent, 0.08)), al(with_alpha(accent, 0.28)), 1.0);
        }
        StatePanelKind::Error => {
            gfx.draw_rounded_rect(rect, radius, al(with_alpha(SEM_RED, 0.09)), al(with_alpha(SEM_RED, 0.34)), 1.0);
        }
    }

    let badge_col = match kind {
        StatePanelKind::Empty => accent,
        StatePanelKind::Loading => accent,
        StatePanelKind::Error => SEM_RED,
    };
    let has_action = action_label.is_some();
    let content_h = if has_action { 114.0 } else { 78.0 };
    let top_y = rect.y + ((rect.h - content_h) * 0.5).max(10.0);

    let ico_box = Rect::new(cx - 17.0, top_y, 34.0, 34.0);
    gfx.draw_rounded_rect(ico_box, 11.0, al(with_alpha(badge_col, 0.16)), 0, 0.0);
    if kind == StatePanelKind::Loading {
        let pct = (t_sec * 0.65).fract();
        gfx.draw_ring(cx, ico_box.y + 17.0, 9.0, 2.0, 0.35 + 0.25 * (pct * std::f32::consts::TAU).sin().abs(), al(rgba(255, 255, 255, 28)), al(accent));
    } else {
        gfx.draw_icon(icon, cx, ico_box.y + 17.0, 15.0, al(badge_col));
    }

    gfx.draw_text(
        Rect::new(rect.x + SPACE_MD, top_y + 42.0, rect.w - SPACE_MD * 2.0, 18.0),
        title,
        TYPE_SUBHEAD,
        600,
        al(if kind == StatePanelKind::Error { SEM_RED_TEXT } else { TEXT_PRIMARY }),
        AlignH::Center,
        AlignV::Center,
        FL_DISPLAY,
        -0.02,
    );
    gfx.draw_text(
        Rect::new(rect.x + SPACE_MD, top_y + 62.0, rect.w - SPACE_MD * 2.0, 16.0),
        subtitle,
        TYPE_CAPTION,
        400,
        al(TEXT_SECONDARY),
        AlignH::Center,
        AlignV::Center,
        0,
        0.0,
    );

    if let Some(lbl) = action_label {
        let bw = (lbl.len() as f32 * 7.2 + 28.0).clamp(88.0, 168.0);
        let btn = Rect::new(cx - bw * 0.5, top_y + 84.0, bw, BTN_SM);
        let hv = btn.contains(mx, my);
        let var = match kind {
            StatePanelKind::Error => ButtonVariant::Danger,
            _ => ButtonVariant::Tonal,
        };
        draw_button(gfx, btn, lbl, None, var, hv, false, accent, alpha);
        Some(btn)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::ThemePreset;
    use crate::tint::wcag_contrast_ratio;

    fn blend_white_on(bg: [u8; 3], col_rgba: u32) -> [f32; 3] {
        let a = (col_rgba & 0xFF) as f32 / 255.0;
        let fr = ((col_rgba >> 24) & 0xFF) as f32 / 255.0;
        let fg = ((col_rgba >> 16) & 0xFF) as f32 / 255.0;
        let fb = ((col_rgba >> 8) & 0xFF) as f32 / 255.0;
        let br = bg[0] as f32 / 255.0;
        let bg_c = bg[1] as f32 / 255.0;
        let bb = bg[2] as f32 / 255.0;
        [
            fr * a + br * (1.0 - a),
            fg * a + bg_c * (1.0 - a),
            fb * a + bb * (1.0 - a),
        ]
    }

    #[test]
    fn all_text_tokens_meet_wcag_aa_45_across_all_four_themes() {
        for preset in ThemePreset::ALL {
            for bg in [preset.surface_rgb(), preset.card_rgb()] {
                let bg_f = [bg[0] as f32 / 255.0, bg[1] as f32 / 255.0, bg[2] as f32 / 255.0];
                for (name, tok) in [
                    ("TEXT_PRIMARY", TEXT_PRIMARY),
                    ("TEXT_SECONDARY", TEXT_SECONDARY),
                    ("TEXT_MUTED", TEXT_MUTED),
                ] {
                    let fg = blend_white_on(bg, tok);
                    let ratio = wcag_contrast_ratio(fg, bg_f);
                    assert!(
                        ratio >= 4.5,
                        "{name} on {:?} ({bg:?}) contrast={ratio:.2} < 4.5",
                        preset
                    );
                }
            }
        }
    }

    #[test]
    fn reduced_motion_flag_overrides_os_animation_setting() {
        let mut p = CustomizationPrefs::default();
        let m_on = MotionTokens::resolve(&p, true);
        assert!(m_on.animations_enabled);
        assert!((m_on.omega_expand - 13.6).abs() < 0.01);

        p.reduced_motion = true;
        let m_rm = MotionTokens::resolve(&p, true);
        assert!(!m_rm.animations_enabled);
        assert!(m_rm.omega_expand >= 40.0);

        p.reduced_motion = false;
        let m_os_off = MotionTokens::resolve(&p, false);
        assert!(m_os_off.animations_enabled);
    }

    #[test]
    fn concentric_radius_respects_padding_bounds() {
        assert_eq!(concentric_radius(28.0, 12.0), 16.0);
        assert_eq!(concentric_radius(28.0, 16.0), 12.0);
        assert_eq!(concentric_radius(16.0, 12.0), 10.0);
    }
}
