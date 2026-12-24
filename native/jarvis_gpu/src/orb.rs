//! Workstream A1 — Continuous Spring-Driven Living Agent Orb.
//!
//! All four states (`Idle`, `Listening`, `Thinking`, `Speaking`) are driven strictly by
//! continuous physical parameters eased through the exact critically damped spring solver
//! (`Spring::step_eps`, zeta = 1.0, zero overshoot). Never hard-switches.
//!
//! Mic RMS and TTS speech envelopes pass through an asymmetric exponential envelope follower
//! (attack = 30 ms, release = 200 ms) into a damped spring so raw per-buffer spikes never hit
//! the GPU. When hidden, `step()` does zero work; when Windows "Animation effects" are turned
//! off (`SPI_GETCLIENTAREAANIMATION == 0`), motion reduces cleanly to gentle opacity/glow fades.

#![allow(dead_code)]

use crate::spring::Spring;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OrbState {
    Idle,
    Listening,
    Thinking,
    Speaking,
}

#[derive(Clone, Copy, Debug)]
pub struct OrbFrameParams {
    pub phase: f32,
    pub radius_scale: f32,
    pub glow: f32,
    pub turbulence: f32,
    pub hue_shift_deg: f32,
    pub orbital_pulse: f32,
    pub reduced_motion: bool,
}

/// Asymmetric audio envelope follower (attack ≈ 30 ms, release ≈ 200 ms) feeding a critically
/// damped spring so acoustic dynamics feel lush and organic with zero jitter at 144 Hz.
#[derive(Clone, Copy, Debug)]
pub struct AudioEnvelopeFollower {
    raw_env: f32,
    spring: Spring,
    attack_sec: f32,
    release_sec: f32,
}

impl AudioEnvelopeFollower {
    pub fn new(attack_sec: f32, release_sec: f32, spring_omega: f32) -> Self {
        Self {
            raw_env: 0.0,
            spring: Spring::new(0.0, spring_omega),
            attack_sec: attack_sec.clamp(0.010, 0.080),
            release_sec: release_sec.clamp(0.080, 0.400),
        }
    }

    pub fn step(&mut self, dt: f32, input_rms: f32) -> f32 {
        let dt = dt.clamp(0.0005, 0.05);
        let x = input_rms.clamp(0.0, 1.0);
        let tau = if x > self.raw_env {
            self.attack_sec
        } else {
            self.release_sec
        };
        let coeff = 1.0 - (-dt / tau).exp();
        self.raw_env += (x - self.raw_env) * coeff;
        self.spring.set_target(self.raw_env, self.spring.omega);
        self.spring.step_eps(dt, 0.0005);
        self.spring.value.clamp(0.0, 1.0)
    }

    pub fn value(&self) -> f32 {
        self.spring.value.clamp(0.0, 1.0)
    }

    pub fn is_animating(&self) -> bool {
        self.raw_env > 0.001 || self.spring.is_animating_eps(0.0005)
    }
}

/// Continuous multi-parameter orb animator.
#[derive(Clone, Debug)]
pub struct OrbAnimator {
    pub state: OrbState,
    pub phase: f32,
    mic_env: AudioEnvelopeFollower,
    tts_env: AudioEnvelopeFollower,
    radius_scale: Spring,
    glow: Spring,
    turbulence: Spring,
    hue_shift_deg: Spring,
    rot_speed: Spring,
    orbital_pulse: Spring,
    last_reduced: bool,
}

impl OrbAnimator {
    pub fn new() -> Self {
        Self {
            state: OrbState::Idle,
            phase: 0.0,
            // 30 ms attack, 200 ms release -> damped spring (omega = 28.0)
            mic_env: AudioEnvelopeFollower::new(0.030, 0.200, 28.0),
            tts_env: AudioEnvelopeFollower::new(0.028, 0.190, 28.0),
            radius_scale: Spring::new(1.0, 11.0),
            glow: Spring::new(0.24, 9.5),
            turbulence: Spring::new(0.10, 9.5),
            hue_shift_deg: Spring::new(0.0, 7.5),
            rot_speed: Spring::new(0.22, 8.5),
            orbital_pulse: Spring::new(0.0, 10.5),
            last_reduced: false,
        }
    }

    /// Advance orb physics for one frame. When `visible == false`, returns immediately with zero
    /// parameter updates so hidden states incur zero CPU/GPU work.
    pub fn step(
        &mut self,
        dt: f32,
        visible: bool,
        state: OrbState,
        mic_rms: f32,
        tts_envelope: f32,
        animations_enabled: bool,
    ) -> OrbFrameParams {
        if !visible {
            return self.current_params(!animations_enabled);
        }

        let dt = dt.clamp(0.0005, 0.05);
        self.state = state;
        let reduced = !animations_enabled;
        self.last_reduced = reduced;

        // Perceptually curved RMS scaling so quiet speech still registers cleanly without clipping
        let mic_norm = if state == OrbState::Listening {
            ((mic_rms - 0.006).max(0.0) * 4.2).powf(0.68).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tts_norm = if state == OrbState::Speaking {
            (tts_envelope * 1.35).powf(0.75).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let mic_smooth = self.mic_env.step(dt, mic_norm);
        let tts_smooth = self.tts_env.step(dt, tts_norm);

        let (t_rad, t_glow, t_turb, t_hue, t_rot, t_orb) = if reduced {
            // Respect Windows "Animation effects" OFF: pure subtle opacity/glow & hue transitions
            match state {
                OrbState::Idle => (1.0, 0.22, 0.0, 0.0, 0.0, 0.0),
                OrbState::Listening => (1.0, 0.56 + mic_smooth * 0.24, 0.0, 12.0, 0.0, 0.0),
                OrbState::Thinking => (1.0, 0.48, 0.0, 34.0, 0.0, 0.0),
                OrbState::Speaking => (1.0, 0.58 + tts_smooth * 0.24, 0.0, -16.0, 0.0, 0.0),
            }
        } else {
            match state {
                // Slow, serene breathing, near-static
                OrbState::Idle => (1.00, 0.24, 0.10, 0.0, 0.22, 0.0),
                // Live microphone RMS envelope follower
                OrbState::Listening => (
                    1.02 + mic_smooth * 0.11,
                    0.50 + mic_smooth * 0.46,
                    0.34 + mic_smooth * 0.62,
                    14.0,
                    0.85 + mic_smooth * 1.25,
                    0.0,
                ),
                // Steady orbital pulse while thinking / running tools
                OrbState::Thinking => (1.02, 0.54, 0.36, 36.0, 1.55, 1.0),
                // Driven by live Kokoro / streaming TTS output envelope
                OrbState::Speaking => (
                    1.02 + tts_smooth * 0.12,
                    0.54 + tts_smooth * 0.44,
                    0.38 + tts_smooth * 0.60,
                    -18.0,
                    0.95 + tts_smooth * 1.35,
                    0.0,
                ),
            }
        };

        self.radius_scale.set_target(t_rad, 11.5);
        self.glow.set_target(t_glow, 10.0);
        self.turbulence.set_target(t_turb, 10.0);
        self.hue_shift_deg.set_target(t_hue, 7.5);
        self.rot_speed.set_target(t_rot, 8.5);
        self.orbital_pulse.set_target(t_orb, 10.5);

        self.radius_scale.step_eps(dt, 0.0005);
        self.glow.step_eps(dt, 0.0005);
        self.turbulence.step_eps(dt, 0.0005);
        self.hue_shift_deg.step_eps(dt, 0.05);
        self.rot_speed.step_eps(dt, 0.001);
        self.orbital_pulse.step_eps(dt, 0.001);

        // Monotonic phase integration — NEVER jumps or reverses on audio spikes or state changes!
        self.phase += dt * self.rot_speed.value.max(0.0);
        if self.phase > 6283.185 {
            self.phase -= 6283.185;
        }

        self.current_params(reduced)
    }

    pub fn current_params(&self, reduced_motion: bool) -> OrbFrameParams {
        OrbFrameParams {
            phase: self.phase,
            radius_scale: self.radius_scale.value.clamp(0.92, 1.20),
            glow: self.glow.value.clamp(0.0, 1.0),
            turbulence: self.turbulence.value.clamp(0.0, 1.0),
            hue_shift_deg: self.hue_shift_deg.value.clamp(-60.0, 60.0),
            orbital_pulse: self.orbital_pulse.value.clamp(0.0, 1.0),
            reduced_motion,
        }
    }

    /// True only while the orb is actually visible and either moving continuously or settling.
    pub fn is_animating(&self, visible: bool, animations_enabled: bool) -> bool {
        if !visible {
            return false;
        }
        if animations_enabled {
            return true;
        }
        // In reduced-motion mode, sleep cleanly at 0 FPS once opacity/glow springs settle!
        self.glow.is_animating_eps(0.0005)
            || self.hue_shift_deg.is_animating_eps(0.05)
            || self.radius_scale.is_animating_eps(0.0005)
            || self.turbulence.is_animating_eps(0.0005)
            || self.rot_speed.is_animating_eps(0.001)
            || self.orbital_pulse.is_animating_eps(0.001)
            || self.mic_env.is_animating()
            || self.tts_env.is_animating()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_follower_smooths_spikes_with_fast_attack_and_slow_release() {
        let mut env = AudioEnvelopeFollower::new(0.030, 0.200, 28.0);
        // Single-frame 1.0 impulse at 144Hz (~6.9ms) must NOT jump straight to 1.0
        let after_one = env.step(1.0 / 144.0, 1.0);
        assert!(after_one < 0.20, "raw spike must be damped: got {after_one}");

        // Sustained 1.0 signal for ~240ms should climb cleanly near 0.9+
        let mut v = after_one;
        for _ in 0..35 {
            v = env.step(1.0 / 144.0, 1.0);
        }
        assert!(v > 0.85 && v <= 1.0, "attack should rise smoothly: got {v}");

        // Silence for ~200ms should decay gradually (not snap to 0 immediately)
        let peak = v;
        for _ in 0..29 {
            v = env.step(1.0 / 144.0, 0.0);
        }
        assert!(v < peak * 0.75 && v > peak * 0.25, "200ms release should decay smoothly: peak={peak}, now={v}");
    }

    #[test]
    fn state_transitions_are_continuous_with_monotonic_phase() {
        let mut orb = OrbAnimator::new();
        let dt = 1.0 / 144.0;
        let mut prev = orb.step(dt, true, OrbState::Idle, 0.0, 0.0, true);

        let sequence = [
            (OrbState::Listening, 0.25, 0.0),
            (OrbState::Thinking, 0.0, 0.0),
            (OrbState::Speaking, 0.0, 0.65),
            (OrbState::Idle, 0.0, 0.0),
        ];
        for (st, mic, tts) in sequence {
            for _ in 0..60 {
                let cur = orb.step(dt, true, st, mic, tts, true);
                assert!(cur.phase >= prev.phase, "phase must never reverse");
                assert!((cur.glow - prev.glow).abs() < 0.05, "glow must never hard-switch");
                assert!((cur.radius_scale - prev.radius_scale).abs() < 0.03, "radius must never hard-switch");
                assert!((cur.orbital_pulse - prev.orbital_pulse).abs() < 0.05, "orbital_pulse must never hard-switch");
                prev = cur;
            }
        }
    }

    #[test]
    fn hidden_orb_performs_zero_updates() {
        let mut orb = OrbAnimator::new();
        let p0 = orb.current_params(false);
        for _ in 0..120 {
            let _ = orb.step(1.0 / 60.0, false, OrbState::Thinking, 0.9, 0.9, true);
        }
        let p1 = orb.current_params(false);
        assert_eq!(p0.phase, p1.phase);
        assert_eq!(p0.glow, p1.glow);
        assert_eq!(p0.orbital_pulse, p1.orbital_pulse);
        assert!(!orb.is_animating(false, true));
    }

    #[test]
    fn reduced_motion_reduces_to_opacity_fade_and_settles_to_zero_fps() {
        let mut orb = OrbAnimator::new();
        let dt = 1.0 / 60.0;
        let mut last = orb.step(dt, true, OrbState::Thinking, 0.0, 0.0, false);
        for _ in 0..180 {
            last = orb.step(dt, true, OrbState::Thinking, 0.0, 0.0, false);
        }
        assert!(last.reduced_motion);
        assert!(last.turbulence < 0.002);
        assert!(last.orbital_pulse < 0.002);
        assert!(last.glow > 0.45 && last.glow < 0.52);
        assert!(!orb.is_animating(true, false), "reduced motion should settle to 0 FPS once glow/hue finish");
    }
}
