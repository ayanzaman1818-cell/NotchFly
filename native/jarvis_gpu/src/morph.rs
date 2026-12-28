//! Workstream A2 — Choreographed Morph Cross-Fades, Interruptible Tab Slides & Tactile Press Physics.
//!
//! - Shape-synchronized morph choreography: outgoing content fades/scales gently in the first ~40%
//!   of the shape spring (`p in [0.0, 0.40]`), incoming content fades/scales in during the last ~60%
//!   (`p in [0.40, 1.0]`). Always clipped to the current notch silhouette every frame.
//! - Interruptible directional tab transitions: critically damped spring retargets smoothly from
//!   current position & velocity if the user switches tabs mid-flight.
//! - Tactile press physics (`0.975` scale + subtle darken) and subtle hover brightness lift
//!   (never scale jumps on hover!).

#![allow(dead_code)]

use std::collections::HashMap;

use crate::ffi::Rect;
use crate::spring::Spring;

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[derive(Clone, Copy, Debug)]
pub struct MorphWeights {
    pub outgoing_alpha: f32,
    pub outgoing_scale: f32,
    pub incoming_alpha: f32,
    pub incoming_scale: f32,
    pub active: bool,
}

/// Tracks panel mode transitions synchronized to the live `(cur_w, cur_h)` shape spring.
#[derive(Clone, Debug)]
pub struct MorphCoordinator<M: Copy + PartialEq> {
    pub prev_mode: Option<M>,
    pub cur_mode: M,
    start_w: f32,
    start_h: f32,
    target_w: f32,
    target_h: f32,
    /// Fallback progress spring when switching between two identically sized panels.
    fallback_p: Spring,
    use_fallback: bool,
    active: bool,
}

impl<M: Copy + PartialEq> MorphCoordinator<M> {
    pub fn new(initial: M) -> Self {
        Self {
            prev_mode: None,
            cur_mode: initial,
            start_w: 0.0,
            start_h: 0.0,
            target_w: 0.0,
            target_h: 0.0,
            fallback_p: Spring::new(1.0, 14.5),
            use_fallback: false,
            active: false,
        }
    }

    /// Notify coordinator whenever `cur_mode` changes.
    pub fn sync_mode(
        &mut self,
        next_mode: M,
        cur_w: f32,
        cur_h: f32,
        target_w: f32,
        target_h: f32,
    ) {
        if next_mode != self.cur_mode {
            self.prev_mode = Some(self.cur_mode);
            self.cur_mode = next_mode;
            self.start_w = cur_w;
            self.start_h = cur_h;
            self.target_w = target_w;
            self.target_h = target_h;
            let dist = (target_w - cur_w).abs().max((target_h - cur_h).abs());
            self.use_fallback = dist < 14.0;
            self.fallback_p = Spring::new(0.0, 14.5);
            self.fallback_p.set_target(1.0, 14.5);
            self.active = true;
        } else if self.active {
            self.target_w = target_w;
            self.target_h = target_h;
        }
    }

    pub fn step_and_evaluate(
        &mut self,
        dt: f32,
        cur_w: f32,
        cur_h: f32,
        animations_enabled: bool,
    ) -> MorphWeights {
        if !self.active || self.prev_mode.is_none() {
            return MorphWeights {
                outgoing_alpha: 0.0,
                outgoing_scale: 1.0,
                incoming_alpha: 1.0,
                incoming_scale: 1.0,
                active: false,
            };
        }

        let p = if self.use_fallback {
            self.fallback_p.step_eps(dt, 0.002);
            self.fallback_p.value.clamp(0.0, 1.0)
        } else {
            let dw = (self.target_w - self.start_w).abs();
            let dh = (self.target_h - self.start_h).abs();
            // Track whichever axis has larger travel (or weighted average when both move)
            let pw = if dw >= 10.0 {
                ((cur_w - self.start_w) / (self.target_w - self.start_w)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let ph = if dh >= 10.0 {
                ((cur_h - self.start_h) / (self.target_h - self.start_h)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            if dw >= 10.0 && dh >= 10.0 {
                (pw * dw + ph * dh) / (dw + dh)
            } else if dw >= 10.0 {
                pw
            } else {
                ph
            }
        };

        // First 40%: outgoing fades out (1 -> 0) and scales gently down (1.00 -> 0.96)
        let out_t = smoothstep((p / 0.40).clamp(0.0, 1.0));
        let outgoing_alpha = 1.0 - out_t;
        let outgoing_scale = if animations_enabled {
            1.0 - 0.04 * out_t
        } else {
            1.0
        };

        // Last 60%: incoming fades in (0 -> 1) and eases up (0.965 -> 1.00)
        let in_t = smoothstep(((p - 0.40) / 0.60).clamp(0.0, 1.0));
        let incoming_alpha = in_t;
        let incoming_scale = if animations_enabled {
            0.965 + 0.035 * in_t
        } else {
            1.0
        };

        if p >= 0.99
            || (!self.use_fallback
                && (cur_w - self.target_w).abs() < 0.25
                && (cur_h - self.target_h).abs() < 0.25)
        {
            self.active = false;
            self.prev_mode = None;
        }

        MorphWeights {
            outgoing_alpha,
            outgoing_scale,
            incoming_alpha,
            incoming_scale,
            active: self.active,
        }
    }

    pub fn is_animating(&self) -> bool {
        self.active && (self.use_fallback && self.fallback_p.is_animating_eps(0.002) || self.active)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TabRenderState {
    pub outgoing_tab: Option<usize>,
    pub outgoing_dx: f32,
    pub outgoing_alpha: f32,
    pub incoming_dx: f32,
    pub incoming_alpha: f32,
    pub animating: bool,
}

/// Interruptible directional tab transition powered by a critically damped spring.
#[derive(Clone, Debug)]
pub struct TabTransition {
    cur_tab: usize,
    prev_tab: Option<usize>,
    /// Slide offset in DIPs for the incoming tab (settles smoothly to 0.0).
    offset_x: Spring,
    slide_span: f32,
    direction: f32, // +1.0 when moving right (new > old), -1.0 when moving left
}

impl TabTransition {
    pub fn new(initial_tab: usize) -> Self {
        Self {
            cur_tab: initial_tab,
            prev_tab: None,
            offset_x: Spring::new(0.0, 17.5),
            slide_span: 56.0,
            direction: 1.0,
        }
    }

    pub fn jump_to(&mut self, tab: usize) {
        self.cur_tab = tab;
        self.prev_tab = None;
        self.offset_x = Spring::new(0.0, 17.5);
    }

    /// Switch to `next_tab`. Interruptible mid-flight: preserves current spring velocity
    /// and offsets smoothly from the live position so rapid tab clicks never snap!
    pub fn switch_to(&mut self, next_tab: usize, slide_span: f32) {
        if next_tab == self.cur_tab {
            return;
        }
        let dir = if next_tab > self.cur_tab { 1.0 } else { -1.0 };
        let span = slide_span.clamp(28.0, 96.0);
        self.prev_tab = Some(self.cur_tab);
        self.cur_tab = next_tab;
        self.direction = dir;
        self.slide_span = span;
        // Shift incoming origin while preserving existing velocity (true interruptible retarget)
        self.offset_x.value = (self.offset_x.value + dir * span).clamp(-span * 1.35, span * 1.35);
        self.offset_x.set_target(0.0, 17.5);
    }

    pub fn step(&mut self, dt: f32, animations_enabled: bool) -> TabRenderState {
        if self.prev_tab.is_none() {
            return TabRenderState {
                outgoing_tab: None,
                outgoing_dx: 0.0,
                outgoing_alpha: 0.0,
                incoming_dx: 0.0,
                incoming_alpha: 1.0,
                animating: false,
            };
        }

        let moving = self.offset_x.step_eps(dt, 0.12);
        let frac_rem = (self.offset_x.value.abs() / self.slide_span.max(1.0)).clamp(0.0, 1.0);
        let progress = 1.0 - frac_rem;

        // Outgoing fades cleanly during the first 45% of slide; incoming fades in over last 75%
        let out_a = (1.0 - smoothstep((progress / 0.45).clamp(0.0, 1.0))).clamp(0.0, 1.0);
        let in_a = smoothstep(((progress - 0.15) / 0.85).clamp(0.0, 1.0)).clamp(0.0, 1.0);

        let (out_dx, in_dx) = if animations_enabled {
            (
                self.offset_x.value - self.direction * self.slide_span * 0.55,
                self.offset_x.value,
            )
        } else {
            (0.0, 0.0)
        };

        let out_tab = if out_a > 0.02 { self.prev_tab } else { None };
        if !moving {
            self.prev_tab = None;
        }

        TabRenderState {
            outgoing_tab: out_tab,
            outgoing_dx: out_dx,
            outgoing_alpha: out_a,
            incoming_dx: in_dx,
            incoming_alpha: if moving { in_a } else { 1.0 },
            animating: moving,
        }
    }

    pub fn is_animating(&self) -> bool {
        self.prev_tab.is_some() && self.offset_x.is_animating_eps(0.12)
    }
}

/// Per-switch critically damped spring animator (`0.0` = off, `1.0` = on).
/// Initializes each switch at its current state so opening Settings never causes a spurious slide.
#[derive(Clone, Debug, Default)]
pub struct SwitchAnimator {
    springs: HashMap<u32, Spring>,
}

impl SwitchAnimator {
    pub fn new() -> Self {
        Self {
            springs: HashMap::new(),
        }
    }

    /// Returns the animated `0.0..=1.0` value for switch `id`, updating its target to `on`.
    pub fn value(&mut self, id: u32, on: bool, animations_enabled: bool) -> f32 {
        let target = if on { 1.0 } else { 0.0 };
        let entry = self
            .springs
            .entry(id)
            .or_insert_with(|| Spring::new(target, 24.0));
        if animations_enabled {
            entry.set_target(target, 24.0);
        } else {
            *entry = Spring::new(target, 24.0);
        }
        entry.value.clamp(0.0, 1.0)
    }

    pub fn step(&mut self, dt: f32, animations_enabled: bool) {
        for spr in self.springs.values_mut() {
            if animations_enabled {
                spr.step_eps(dt, 0.002);
            } else {
                spr.value = spr.target;
                spr.velocity = 0.0;
            }
        }
    }

    pub fn is_animating(&self) -> bool {
        self.springs.values().any(|s| s.is_animating_eps(0.002))
    }
}

/// Tactile press scale (`0.975`) + smooth gliding hover elevation tracker for interactive controls.
#[derive(Clone, Debug)]
pub struct PressTracker {
    pub pressed_rect: Option<Rect>,
    pub hovered_rect: Option<Rect>,
    last_hover_rect: Option<Rect>,
    press_scale: Spring,
    hover_alpha: Spring,
    hover_x: Spring,
    hover_y: Spring,
    hover_w: Spring,
    hover_h: Spring,
}

impl PressTracker {
    pub fn new() -> Self {
        Self {
            pressed_rect: None,
            hovered_rect: None,
            last_hover_rect: None,
            press_scale: Spring::new(1.0, 32.0),
            hover_alpha: Spring::new(0.0, 22.0),
            hover_x: Spring::new(0.0, 26.0),
            hover_y: Spring::new(0.0, 26.0),
            hover_w: Spring::new(0.0, 26.0),
            hover_h: Spring::new(0.0, 26.0),
        }
    }

    pub fn step(
        &mut self,
        dt: f32,
        hovered: Option<Rect>,
        lbtn: bool,
        just_clicked: bool,
        animations_enabled: bool,
    ) {
        if just_clicked {
            self.pressed_rect = hovered;
        } else if !lbtn {
            self.pressed_rect = None;
        }
        let was_visible = self.hover_alpha.value > 0.03 && self.last_hover_rect.is_some();
        self.hovered_rect = hovered;
        if let Some(r) = hovered {
            // Only glide between adjacent controls of similar height (never fly a ghost box across unrelated cards/gaps!)
            let can_glide = was_visible
                && animations_enabled
                && self.last_hover_rect.map(|prev| {
                    let dx = (r.x + r.w * 0.5) - (prev.x + prev.w * 0.5);
                    let dy = (r.y + r.h * 0.5) - (prev.y + prev.h * 0.5);
                    (dx * dx + dy * dy).sqrt() <= 110.0 && (r.h - prev.h).abs() <= 12.0
                }).unwrap_or(false);
            if !can_glide {
                self.hover_x = Spring::new(r.x, 26.0);
                self.hover_y = Spring::new(r.y, 26.0);
                self.hover_w = Spring::new(r.w, 26.0);
                self.hover_h = Spring::new(r.h, 26.0);
            } else {
                self.hover_x.set_target(r.x, 26.0);
                self.hover_y.set_target(r.y, 26.0);
                self.hover_w.set_target(r.w, 26.0);
                self.hover_h.set_target(r.h, 26.0);
                self.hover_x.step_eps(dt, 0.25);
                self.hover_y.step_eps(dt, 0.25);
                self.hover_w.step_eps(dt, 0.25);
                self.hover_h.step_eps(dt, 0.25);
            }
            self.last_hover_rect = Some(r);
        } else {
            self.last_hover_rect = None;
        }

        let target_scale = if self.pressed_rect.is_some() && animations_enabled {
            0.975
        } else {
            1.0
        };
        self.press_scale.set_target(target_scale, 32.0);
        self.press_scale.step_eps(dt, 0.0005);

        let target_hv = if hovered.is_some() && self.pressed_rect.is_none() {
            1.0
        } else {
            0.0
        };
        self.hover_alpha.set_target(target_hv, 22.0);
        self.hover_alpha.step_eps(dt, 0.002);
    }

    /// Active `(rect, scale)` while a control is visibly pressed (`scale < 0.999`).
    pub fn active_press(&self) -> Option<(Rect, f32)> {
        let r = self.pressed_rect?;
        let s = self.press_scale.value.clamp(0.97, 1.0);
        if s < 0.9995 {
            Some((r, s))
        } else {
            None
        }
    }

    /// Active `(rect, alpha)` for subtle gliding hover brightness lift (no scale jump!).
    pub fn active_hover(&self) -> Option<(Rect, f32)> {
        self.last_hover_rect?;
        let a = self.hover_alpha.value.clamp(0.0, 1.0);
        if a > 0.02 && self.pressed_rect.is_none() {
            Some((
                Rect::new(
                    self.hover_x.value,
                    self.hover_y.value,
                    self.hover_w.value.max(1.0),
                    self.hover_h.value.max(1.0),
                ),
                a,
            ))
        } else {
            None
        }
    }

    pub fn is_animating(&self) -> bool {
        self.press_scale.is_animating_eps(0.0005)
            || self.hover_alpha.is_animating_eps(0.002)
            || self.hover_x.is_animating_eps(0.25)
            || self.hover_y.is_animating_eps(0.25)
            || self.hover_w.is_animating_eps(0.25)
            || self.hover_h.is_animating_eps(0.25)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choreographed_morph_fades_outgoing_in_first_40_and_incoming_in_last_60() {
        let mut mc = MorphCoordinator::new(0u8);
        mc.sync_mode(1u8, 220.0, 30.0, 620.0, 270.0);

        // At 20% of shape spring: outgoing still visible (~0.5), incoming strictly 0.0
        let w20 = mc.step_and_evaluate(1.0 / 144.0, 300.0, 78.0, true);
        assert!(w20.outgoing_alpha > 0.3 && w20.outgoing_alpha < 0.7, "w20={w20:?}");
        assert_eq!(w20.incoming_alpha, 0.0);
        assert!(w20.outgoing_scale < 1.0 && w20.outgoing_scale >= 0.96);

        // At 40% of shape spring: outgoing fully faded, incoming just starting
        let w40 = mc.step_and_evaluate(1.0 / 144.0, 380.0, 126.0, true);
        assert!(w40.outgoing_alpha <= 0.01);
        assert!(w40.incoming_alpha <= 0.01);

        // At 75% of shape spring: outgoing 0, incoming mid fade-in
        let w75 = mc.step_and_evaluate(1.0 / 144.0, 520.0, 210.0, true);
        assert_eq!(w75.outgoing_alpha, 0.0);
        assert!(w75.incoming_alpha > 0.4 && w75.incoming_alpha < 0.85, "w75={w75:?}");
        assert!(w75.incoming_scale > 0.965 && w75.incoming_scale < 1.0);

        // At 100%: morph completes cleanly
        let w100 = mc.step_and_evaluate(1.0 / 144.0, 620.0, 270.0, true);
        assert_eq!(w100.incoming_alpha, 1.0);
        assert!(!w100.active);
    }

    #[test]
    fn equal_size_morph_uses_smooth_fallback_spring() {
        let mut mc = MorphCoordinator::new(0u8);
        mc.sync_mode(1u8, 540.0, 300.0, 540.0, 300.0);
        let first = mc.step_and_evaluate(1.0 / 60.0, 540.0, 300.0, true);
        assert!(first.active);
        assert!(first.outgoing_alpha > 0.7);
        let mut last = first;
        for _ in 0..80 {
            last = mc.step_and_evaluate(1.0 / 60.0, 540.0, 300.0, true);
        }
        assert!(!last.active);
        assert_eq!(last.incoming_alpha, 1.0);
    }

    #[test]
    fn tab_transition_is_directional_and_interruptible_mid_flight() {
        let mut tt = TabTransition::new(0);
        tt.switch_to(1, 60.0);
        let s1 = tt.step(1.0 / 60.0, true);
        assert!(s1.animating);
        assert!(s1.incoming_dx > 0.0, "moving right starts from positive dx");
        assert!(s1.outgoing_dx < s1.incoming_dx);

        // Interrupt mid-flight back to tab 0 — must keep continuous motion without snapping to 0
        let before_dx = s1.incoming_dx;
        tt.switch_to(0, 60.0);
        let s2 = tt.step(1.0 / 60.0, true);
        assert!(s2.animating);
        assert!(s2.incoming_dx < before_dx, "retargeted cleanly toward left: before={before_dx}, now={}", s2.incoming_dx);

        let mut end = s2;
        for _ in 0..120 {
            end = tt.step(1.0 / 60.0, true);
        }
        assert!(!end.animating);
        assert_eq!(end.incoming_dx, 0.0);
    }

    #[test]
    fn press_tracker_scales_to_0975_without_overshoot_and_hover_has_no_scale() {
        let mut pt = PressTracker::new();
        let btn = Rect::new(10.0, 10.0, 100.0, 30.0);
        // Hover only -> no press scale
        for _ in 0..20 {
            pt.step(1.0 / 60.0, Some(btn), false, false, true);
        }
        assert!(pt.active_press().is_none());
        assert!(pt.active_hover().unwrap().1 > 0.85);

        // Press -> approaches 0.975 strictly without overshooting below 0.975
        pt.step(1.0 / 60.0, Some(btn), true, true, true);
        for _ in 0..30 {
            pt.step(1.0 / 60.0, Some(btn), true, false, true);
            if let Some((_, sc)) = pt.active_press() {
                assert!(sc >= 0.9749 && sc <= 1.0, "zero overshoot: {sc}");
            }
        }
        let (_, sc) = pt.active_press().unwrap();
        assert!((sc - 0.975).abs() < 0.002, "expected ~0.975, got {sc}");
    }

    #[test]
    fn tab_transition_jump_to_resets_without_animating() {
        let mut tt = TabTransition::new(0);
        tt.switch_to(2, 60.0);
        let s1 = tt.step(1.0 / 60.0, true);
        assert!(s1.animating);

        tt.jump_to(1);
        assert!(!tt.is_animating());
        let s2 = tt.step(1.0 / 60.0, true);
        assert!(!s2.animating);
        assert_eq!(s2.incoming_dx, 0.0);
        assert_eq!(s2.outgoing_tab, None);
        assert_eq!(s2.incoming_alpha, 1.0);
    }

    #[test]
    fn reduced_motion_keeps_scale_and_slide_at_identity() {
        let mut mc = MorphCoordinator::new(0u8);
        mc.sync_mode(1u8, 200.0, 30.0, 600.0, 260.0);
        let w = mc.step_and_evaluate(1.0 / 60.0, 300.0, 80.0, false);
        assert_eq!(w.outgoing_scale, 1.0);
        assert_eq!(w.incoming_scale, 1.0);

        let mut tt = TabTransition::new(0);
        tt.switch_to(2, 60.0);
        let ts = tt.step(1.0 / 60.0, false);
        assert_eq!(ts.incoming_dx, 0.0);
        assert_eq!(ts.outgoing_dx, 0.0);
    }

    #[test]
    fn switch_animator_springs_smoothly_and_respects_reduced_motion() {
        let mut sa = SwitchAnimator::new();
        // First read initializes immediately without spurious animation
        assert_eq!(sa.value(100, false, true), 0.0);
        assert!(!sa.is_animating());

        // Toggle on: glides smoothly toward 1.0
        let _ = sa.value(100, true, true);
        assert!(sa.is_animating());
        sa.step(1.0 / 60.0, true);
        let mid = sa.value(100, true, true);
        assert!(mid > 0.01 && mid < 0.99, "mid={mid}");

        // Settles to 1.0 cleanly (0 FPS idle)
        for _ in 0..120 {
            sa.step(1.0 / 60.0, true);
        }
        assert!(!sa.is_animating());
        assert!((sa.value(100, true, true) - 1.0).abs() < 0.01);

        // Reduced motion snaps immediately
        assert_eq!(sa.value(100, false, false), 0.0);
        assert!(!sa.is_animating());
    }

    #[test]
    fn press_tracker_glides_hover_rect_between_controls() {
        let mut pt = PressTracker::new();
        let r1 = Rect::new(10.0, 10.0, 80.0, 28.0);
        let r2 = Rect::new(110.0, 10.0, 100.0, 28.0);
        for _ in 0..20 {
            pt.step(1.0 / 60.0, Some(r1), false, false, true);
        }
        let (h1, a1) = pt.active_hover().expect("hover active on r1");
        assert!((h1.x - 10.0).abs() < 1.0 && a1 > 0.5);

        // Move cursor to adjacent r2 (distance 100px, same height): hover highlight glides smoothly
        pt.step(1.0 / 60.0, Some(r2), false, false, true);
        let (h_mid, _) = pt.active_hover().expect("hover gliding to r2");
        assert!(h_mid.x > 10.0 && h_mid.x < 110.0, "h_mid.x={}", h_mid.x);

        // Move cursor to distant unrelated card r3 (distance > 110px): snaps immediately, no ghost box
        let r3 = Rect::new(420.0, 200.0, 120.0, 40.0);
        pt.step(1.0 / 60.0, Some(r3), false, false, true);
        let (h_far, _) = pt.active_hover().expect("hover snapped to r3");
        assert!((h_far.x - 420.0).abs() < 0.5 && (h_far.y - 200.0).abs() < 0.5);
    }
}
