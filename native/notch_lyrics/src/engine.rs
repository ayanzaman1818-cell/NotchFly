//! Core `LyricEngine` orchestrator uniting:
//! - Windows SMTC + drift-compensated `PlaybackClock`
//! - Enhanced LRC / TTML `LyricsStore`
//! - Real-time 20ms-frame WASAPI loopback `VocalAnalyzer`
//! - >2.5s instrumental-break Auto-Collapse state machine
//! - Built-in deterministic `--demo` showcase for instant visual verification

use std::time::Instant;

use crate::audio_loopback::LoopbackVocalCapture;
use crate::bridge::ffi::{NotchFrame, SyllableRenderState};
use crate::dsp::VocalFeatures;
use crate::lyrics::{ActiveLyricSnapshot, LyricsStore};
use crate::media::{MediaSnapshot, PlaybackClock, SmtcWatcher};

/// Auto-collapse delay when no vocals are detected (instrumental break).
pub const AUTO_COLLAPSE_SILENCE_SEC: f32 = 2.5;

enum EngineMode {
    Live {
        media: SmtcWatcher,
        audio: LoopbackVocalCapture,
        clock: PlaybackClock,
        last_track_seq: u64,
        last_media_updated: Instant,
    },
    Demo {
        elapsed_sec: f32,
        loop_duration_sec: f32,
    },
}

pub struct LyricEngine {
    mode: EngineMode,
    lyrics: LyricsStore,
    expand_ratio: f32,
    no_vocal_sec: f32,
    last_line_text: String,
    last_byte_start: usize,
    last_byte_end: usize,
    ever_heard_vocals: bool,
}

impl LyricEngine {
    /// Live engine hooked into Windows SMTC + WASAPI loopback + LRCLIB.
    pub fn new_live() -> Self {
        Self {
            mode: EngineMode::Live {
                media: SmtcWatcher::start(),
                audio: LoopbackVocalCapture::start(),
                clock: PlaybackClock::new(),
                last_track_seq: 0,
                last_media_updated: Instant::now(),
            },
            lyrics: LyricsStore::new(),
            expand_ratio: 0.0,
            no_vocal_sec: AUTO_COLLAPSE_SILENCE_SEC,
            last_line_text: String::new(),
            last_byte_start: 0,
            last_byte_end: 0,
            ever_heard_vocals: false,
        }
    }

    /// Live engine with an explicitly loaded `.lrc` or `.ttml` file (still syncs to SMTC + loopback).
    pub fn new_with_lyrics_file(path: &str) -> Self {
        let mut eng = Self::new_live();
        if !path.trim().is_empty() {
            if let Ok(raw) = std::fs::read_to_string(path) {
                eng.lyrics.set_manual_lyrics(path, &raw);
            }
        }
        eng
    }

    /// Standalone choreographed demo engine (Enhanced LRC + pitch runs + belting + vibrato +
    /// 3.8s instrumental break to showcase >2.5s auto-collapse).
    pub fn new_demo() -> Self {
        let mut lyrics = LyricsStore::new();
        lyrics.set_manual_lyrics("NotchFly Demo — Inflection Showcase", DEMO_ENHANCED_LRC);
        Self {
            mode: EngineMode::Demo {
                elapsed_sec: 0.0,
                loop_duration_sec: 19.5,
            },
            lyrics,
            expand_ratio: 0.0,
            no_vocal_sec: 0.0,
            last_line_text: String::new(),
            last_byte_start: 0,
            last_byte_end: 0,
            ever_heard_vocals: true,
        }
    }

    /// Advance the engine by `dt_sec` (called at 60–120Hz from C++ renderer) and emit a `NotchFrame`.
    pub fn tick(&mut self, dt_sec: f32) -> NotchFrame {
        let dt = dt_sec.clamp(0.0, 0.1);
        let (playing, pos_sec, vocal) = match &mut self.mode {
            EngineMode::Live {
                media,
                audio,
                clock,
                last_track_seq,
                last_media_updated,
            } => {
                let snap: MediaSnapshot = media.snapshot();
                let now = Instant::now();
                let track_changed = snap.track_seq != *last_track_seq;
                if track_changed {
                    *last_track_seq = snap.track_seq;
                    if snap.active {
                        self.lyrics.update_track(&snap.song, &snap.artist);
                    }
                }
                if track_changed || snap.updated_at != *last_media_updated {
                    *last_media_updated = snap.updated_at;
                    let reported = if snap.playing {
                        snap.reported_pos_sec
                            + now
                                .saturating_duration_since(snap.updated_at)
                                .as_secs_f32()
                                .max(0.0)
                    } else {
                        snap.reported_pos_sec
                    };
                    clock.reconcile(reported, snap.duration_sec, snap.playing, track_changed, now);
                }
                clock.advance_smoothing(dt);
                let pos = clock.position_at(now);
                let feat = audio.snapshot();
                (snap.active && clock.is_playing(), pos, feat)
            }
            EngineMode::Demo {
                elapsed_sec,
                loop_duration_sec,
            } => {
                *elapsed_sec = (*elapsed_sec + dt) % *loop_duration_sec;
                let t = *elapsed_sec;
                let feat = synthesize_demo_vocals(t);
                (true, t, feat)
            }
        };

        let track = self.lyrics.snapshot();
        let active_lyric = if playing {
            track.sample_at(pos_sec)
        } else {
            None
        };

        self.step_state(dt, playing, active_lyric, vocal)
    }

    /// Pure deterministic state step (also unit-tested directly).
    pub(crate) fn step_state(
        &mut self,
        dt: f32,
        playing: bool,
        active_lyric: Option<ActiveLyricSnapshot>,
        vocal: VocalFeatures,
    ) -> NotchFrame {
        if vocal.vocal_active {
            self.ever_heard_vocals = true;
        }

        let has_lyric_now = active_lyric.as_ref().map_or(false, |l| l.is_active);
        // Vocals count as active when the bandpass DSP detects voice OR (before any system audio
        // has been observed, e.g. muted playback) while an active timed lyric phrase is running.
        let vocals_present = playing
            && has_lyric_now
            && (vocal.vocal_active || !self.ever_heard_vocals);

        if vocals_present {
            self.no_vocal_sec = 0.0;
        } else {
            self.no_vocal_sec = (self.no_vocal_sec + dt).min(60.0);
        }

        // Auto-collapse smoothly back to 0.0 when no vocals are detected for > 2.5s (instrumental break)
        // or when playback stops.
        let should_expand = playing && has_lyric_now && self.no_vocal_sec <= AUTO_COLLAPSE_SILENCE_SEC;
        let target_expand = if should_expand { 1.0 } else { 0.0 };
        let rate = if target_expand > self.expand_ratio {
            9.5 // snappy expansion when vocals enter
        } else {
            5.5 // calm graceful collapse into the bezel
        };
        let alpha = 1.0 - (-rate * dt).exp();
        self.expand_ratio += (target_expand - self.expand_ratio) * alpha;
        if (self.expand_ratio - target_expand).abs() < 0.0015 {
            self.expand_ratio = target_expand;
        }

        if let Some(ref l) = active_lyric {
            self.last_line_text = l.line_text.clone();
            self.last_byte_start = l.active_byte_start;
            self.last_byte_end = l.active_byte_end;
        } else if self.expand_ratio < 0.01 {
            self.last_line_text.clear();
            self.last_byte_start = 0;
            self.last_byte_end = 0;
        }

        let (progress, is_active) = match active_lyric {
            Some(l) if should_expand => (l.progress.clamp(0.0, 1.0), true),
            _ => (0.0, false),
        };

        let syllable = SyllableRenderState {
            pitch_offset_y: if is_active {
                vocal.pitch_offset_y.clamp(-1.0, 1.0)
            } else {
                0.0
            },
            amplitude_scale: if is_active {
                vocal.amplitude_scale.clamp(1.0, 1.35)
            } else {
                1.0
            },
            vibrato_phase: if is_active { vocal.vibrato_phase } else { 0.0 },
            progress,
            is_active,
        };

        NotchFrame {
            expand_ratio: self.expand_ratio.clamp(0.0, 1.0),
            current_syllable: syllable,
            line_text: self.last_line_text.clone(),
            active_byte_start: self.last_byte_start.min(self.last_line_text.len()),
            active_byte_end: self.last_byte_end.min(self.last_line_text.len()),
        }
    }
}

/// Built-in Enhanced LRC showcase featuring syllable-level timestamps + an instrumental break
/// between 9.4s and 14.2s (>2.5s) to visually prove auto-collapse and smooth re-expansion.
const DEMO_ENHANCED_LRC: &str = "\
[ti:Midnight Skyline (Inflection Demo)]
[ar:NotchFly Studio]
[00:00.40]<00:00.40>Mid<00:00.85>night <00:01.35>lights <00:01.95>a<00:02.25>cross <00:02.75>the <00:03.10>glass
[00:04.20]<00:04.20>Feel <00:04.70>the <00:05.05>mel<00:05.45>o<00:05.80>dy <00:06.25>rise <00:07.10>so <00:07.65>high
[00:14.20]<00:14.20>Hold <00:14.80>this <00:15.25>note <00:16.05>in<00:16.45>to <00:16.95>the <00:17.45>dawn
";

fn synthesize_demo_vocals(t: f32) -> VocalFeatures {
    // 9.4s .. 14.2s = 4.8s instrumental break (triggers >2.5s auto-collapse around ~12.0s!)
    if !(0.35..=9.40).contains(&t) && !(14.10..=18.90).contains(&t) {
        return VocalFeatures {
            pitch_offset_y: 0.0,
            amplitude_scale: 1.0,
            vibrato_phase: 0.0,
            vibrato_depth: 0.0,
            vocal_rms: 0.0,
            pitch_hz: 0.0,
            vocal_active: false,
        };
    }

    // Verse 1: gentle contour
    if t < 4.0 {
        let pitch = 0.35 * (t * 1.9).sin() + 0.15 * (t * 3.7).cos();
        let amp = 1.08 + 0.10 * (0.5 + 0.5 * (t * 2.4).sin());
        return VocalFeatures {
            pitch_offset_y: pitch.clamp(-1.0, 1.0),
            amplitude_scale: amp.clamp(1.0, 1.35),
            vibrato_phase: 0.0,
            vibrato_depth: 0.0,
            vocal_rms: 0.18,
            pitch_hz: 392.0,
            vocal_active: true,
        };
    }

    // Chorus belting & high vocal run on "rise so high" (6.2s..9.4s) with rich 6Hz vibrato
    if t <= 9.4 {
        let rise = ((t - 5.4) / 2.6).clamp(0.0, 1.0);
        let pitch = (-0.25 + 1.20 * rise + 0.12 * (t * 5.0).sin()).clamp(-1.0, 1.0);
        let amp = (1.10 + 0.24 * rise).clamp(1.0, 1.35);
        let vib_phase = if t > 6.6 {
            (std::f32::consts::TAU * 6.2 * (t - 6.6)) % std::f32::consts::TAU
        } else {
            0.0
        };
        return VocalFeatures {
            pitch_offset_y: pitch,
            amplitude_scale: amp,
            vibrato_phase: vib_phase,
            vibrato_depth: if t > 6.6 { 0.75 } else { 0.0 },
            vocal_rms: 0.35,
            pitch_hz: 587.3,
            vocal_active: true,
        };
    }

    // Finale after instrumental break re-expansion: soaring vibrato hold
    let local = t - 14.2;
    let pitch = (0.55 + 0.35 * (local * 1.6).sin()).clamp(-1.0, 1.0);
    let amp = (1.16 + 0.16 * (0.5 + 0.5 * (local * 2.1).sin())).clamp(1.0, 1.35);
    let vib_phase = (std::f32::consts::TAU * 5.8 * local) % std::f32::consts::TAU;
    VocalFeatures {
        pitch_offset_y: pitch,
        amplitude_scale: amp,
        vibrato_phase: vib_phase,
        vibrato_depth: 0.65,
        vocal_rms: 0.30,
        pitch_hz: 523.25,
        vocal_active: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_collapses_after_2_5s_instrumental_break_and_reexpands_on_vocals() {
        let mut eng = LyricEngine::new_demo();
        let active_snap = ActiveLyricSnapshot {
            line_text: "Feel the sky ignite".into(),
            active_byte_start: 9,
            active_byte_end: 12,
            progress: 0.5,
            is_active: true,
        };
        let voiced = VocalFeatures {
            pitch_offset_y: 0.6,
            amplitude_scale: 1.28,
            vibrato_phase: 1.5,
            vibrato_depth: 0.5,
            vocal_rms: 0.25,
            pitch_hz: 520.0,
            vocal_active: true,
        };
        let silent = VocalFeatures {
            amplitude_scale: 1.0,
            vocal_active: false,
            ..Default::default()
        };

        // 1. Vocals active -> expands cleanly toward 1.0
        let mut frame = eng.step_state(0.016, true, Some(active_snap.clone()), voiced);
        for _ in 0..40 {
            frame = eng.step_state(0.016, true, Some(active_snap.clone()), voiced);
        }
        assert!(frame.expand_ratio > 0.95);
        assert!(frame.current_syllable.is_active);
        assert!(frame.current_syllable.pitch_offset_y > 0.5);
        assert!(frame.current_syllable.amplitude_scale > 1.2);

        // 2. Instrumental break: first 2.0s stays expanded (<= 2.5s threshold)
        for _ in 0..125 {
            frame = eng.step_state(0.016, true, Some(active_snap.clone()), silent);
        }
        assert!(
            frame.expand_ratio > 0.9,
            "Must stay expanded during brief <2.5s pause, got {}",
            frame.expand_ratio
        );

        // 3. Instrumental break continues past 2.5s (another 2.0s) -> smoothly collapses to 0.0
        for _ in 0..150 {
            frame = eng.step_state(0.016, true, None, silent);
        }
        assert!(
            frame.expand_ratio < 0.05,
            "Must auto-collapse after >2.5s silence, got {}",
            frame.expand_ratio
        );
        assert!(!frame.current_syllable.is_active);
    }

    #[test]
    fn demo_engine_cycles_cleanly_at_120hz() {
        let mut eng = LyricEngine::new_demo();
        let mut saw_expanded = false;
        let mut saw_collapsed_after_break = false;

        // Simulate 16 seconds at 120Hz (dt = 1/120)
        for step in 0..(16 * 120) {
            let f = eng.tick(1.0 / 120.0);
            assert!((0.0..=1.0).contains(&f.expand_ratio));
            assert!((-1.0..=1.0).contains(&f.current_syllable.pitch_offset_y));
            assert!((1.0..=1.35).contains(&f.current_syllable.amplitude_scale));
            assert!((0.0..=1.0).contains(&f.current_syllable.progress));
            assert!(f.active_byte_start <= f.active_byte_end);
            assert!(f.active_byte_end <= f.line_text.len());
            assert!(f.line_text.is_char_boundary(f.active_byte_start));
            assert!(f.line_text.is_char_boundary(f.active_byte_end));

            if step > 120 && step < 8 * 120 && f.expand_ratio > 0.9 {
                saw_expanded = true;
            }
            if step > 13 * 120 && step < 14 * 120 && f.expand_ratio < 0.1 {
                saw_collapsed_after_break = true;
            }
        }
        assert!(saw_expanded, "Demo should expand during active vocals");
        assert!(
            saw_collapsed_after_break,
            "Demo should auto-collapse during the instrumental break"
        );
    }
}
