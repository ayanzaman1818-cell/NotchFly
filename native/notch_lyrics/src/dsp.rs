//! Real-time 20ms-frame vocal inflection DSP:
//! - 4th-order (cascaded 2nd-order Butterworth) 300 Hz – 3.4 kHz bandpass filter via `biquad`
//!   so bass kicks and cymbals never inflate vocal RMS or pitch tracking.
//! - McLeod Pitch Method (`pitch-detection`) for vocal pitch contour extraction.
//! - Adaptive vocal RMS loudness envelope (`amplitude_scale` in 1.0..=1.35).
//! - Rapid pitch modulation (4.5–8.5 Hz) vibrato detector (`vibrato_phase`).

use biquad::{Biquad, Coefficients, DirectForm2Transposed, ToHertz, Type, Q_BUTTERWORTH_F32};
use pitch_detection::detector::mcleod::McLeodDetector;
use pitch_detection::detector::PitchDetector;

/// High-pass and low-pass cutoffs isolating the human vocal presence band (300 Hz – 3.4 kHz).
pub const VOCAL_LOW_HZ: f32 = 300.0;
pub const VOCAL_HIGH_HZ: f32 = 3400.0;

/// 20ms analysis window duration.
pub const FRAME_DURATION_SEC: f32 = 0.020;

/// Snapshot of real-time vocal acoustics computed on each 20ms frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct VocalFeatures {
    /// Normalized vocal pitch contour in [-1.0, 1.0] relative to recent phrase baseline.
    pub pitch_offset_y: f32,
    /// Vocal loudness/belting scale in [1.0, 1.35].
    pub amplitude_scale: f32,
    /// Continuous vibrato oscillator phase (radians) that advances during rapid pitch modulation.
    pub vibrato_phase: f32,
    /// Vibrato strength [0.0, 1.0] (useful for telemetry/testing).
    pub vibrato_depth: f32,
    /// Filtered vocal-band RMS [0.0, 1.0].
    pub vocal_rms: f32,
    /// Detected vocal fundamental in Hz (0.0 if unvoiced).
    pub pitch_hz: f32,
    /// True when human-range vocal energy is actively present.
    pub vocal_active: bool,
}

/// 4th-order Butterworth bandpass (300 Hz – 3.4 kHz) implemented with `biquad`.
pub struct VocalBandpass {
    hp1: DirectForm2Transposed<f32>,
    hp2: DirectForm2Transposed<f32>,
    lp1: DirectForm2Transposed<f32>,
    lp2: DirectForm2Transposed<f32>,
}

impl VocalBandpass {
    pub fn new(sample_rate_hz: f32) -> Self {
        let sr = sample_rate_hz.max(8000.0);
        let lo = VOCAL_LOW_HZ.min(sr * 0.20);
        let hi = VOCAL_HIGH_HZ.min(sr * 0.45);

        let hp_c = Coefficients::<f32>::from_params(
            Type::HighPass,
            sr.hz(),
            lo.hz(),
            Q_BUTTERWORTH_F32,
        )
        .expect("valid vocal HPF biquad coefficients");
        let lp_c = Coefficients::<f32>::from_params(
            Type::LowPass,
            sr.hz(),
            hi.hz(),
            Q_BUTTERWORTH_F32,
        )
        .expect("valid vocal LPF biquad coefficients");

        Self {
            hp1: DirectForm2Transposed::<f32>::new(hp_c),
            hp2: DirectForm2Transposed::<f32>::new(hp_c),
            lp1: DirectForm2Transposed::<f32>::new(lp_c),
            lp2: DirectForm2Transposed::<f32>::new(lp_c),
        }
    }

    #[inline]
    pub fn process_sample(&mut self, x: f32) -> f32 {
        let y = self.hp1.run(x);
        let y = self.hp2.run(y);
        let y = self.lp1.run(y);
        self.lp2.run(y)
    }

    pub fn process_block(&mut self, input: &[f32], output: &mut Vec<f32>) {
        output.clear();
        output.reserve(input.len());
        for &s in input {
            output.push(self.process_sample(s));
        }
    }
}

/// Real-time vocal inflection analyzer operating on 20ms mono PCM frames.
pub struct VocalAnalyzer {
    sample_rate_hz: f32,
    frame_size: usize,
    bandpass: VocalBandpass,
    detector: McLeodDetector<f32>,
    filtered_buf: Vec<f32>,

    // Adaptive tracking state
    baseline_midi: f32,
    has_baseline: bool,
    smooth_pitch_y: f32,
    rms_ceiling: f32,
    smooth_amp_scale: f32,

    // Vibrato history ring buffer (~320ms = 16 frames @ 20ms)
    midi_history: [f32; 16],
    voiced_history: [bool; 16],
    hist_pos: usize,
    vibrato_phase: f32,
    vibrato_depth: f32,

    // Voice activity hysteresis
    voiced_hold_frames: u32,
    latest: VocalFeatures,
}

impl VocalAnalyzer {
    pub fn new(sample_rate_hz: u32) -> Self {
        let sr = (sample_rate_hz.max(8000)) as f32;
        // Exact 20ms frame length (e.g., 960 @ 48 kHz, 882 @ 44.1 kHz), clamped to >= 256 for McLeod.
        let frame_size = ((sr * FRAME_DURATION_SEC).round() as usize).clamp(256, 4096);
        let padding = frame_size / 2;

        Self {
            sample_rate_hz: sr,
            frame_size,
            bandpass: VocalBandpass::new(sr),
            detector: McLeodDetector::<f32>::new(frame_size, padding),
            filtered_buf: Vec::with_capacity(frame_size),
            baseline_midi: 60.0, // C4 initial prior
            has_baseline: false,
            smooth_pitch_y: 0.0,
            rms_ceiling: 0.05,
            smooth_amp_scale: 1.0,
            midi_history: [60.0; 16],
            voiced_history: [false; 16],
            hist_pos: 0,
            vibrato_phase: 0.0,
            vibrato_depth: 0.0,
            voiced_hold_frames: 0,
            latest: VocalFeatures {
                amplitude_scale: 1.0,
                ..Default::default()
            },
        }
    }

    pub fn frame_size(&self) -> usize {
        self.frame_size
    }

    pub fn sample_rate_hz(&self) -> f32 {
        self.sample_rate_hz
    }

    /// Analyze a single 20ms mono PCM frame (`raw_pcm.len() == frame_size()`).
    pub fn process_frame(&mut self, raw_pcm: &[f32]) -> VocalFeatures {
        if raw_pcm.is_empty() {
            return self.latest;
        }

        // 1. Apply 300 Hz – 3.4 kHz vocal bandpass filter BEFORE RMS and pitch extraction.
        self.bandpass.process_block(raw_pcm, &mut self.filtered_buf);
        if self.filtered_buf.len() < self.frame_size {
            self.filtered_buf.resize(self.frame_size, 0.0);
        }
        let frame = &self.filtered_buf[..self.frame_size];

        // 2. Compute vocal-band RMS amplitude.
        let sum_sq: f32 = frame.iter().map(|&s| s * s).sum();
        let rms = (sum_sq / (frame.len() as f32)).sqrt();

        // 3. Adaptive RMS ceiling for loudness / belting mapping -> [1.0, 1.35].
        if rms > self.rms_ceiling {
            self.rms_ceiling += (rms - self.rms_ceiling) * 0.25;
        } else {
            self.rms_ceiling = (self.rms_ceiling * 0.994).max(0.032);
        }

        const VOCAL_RMS_GATE: f32 = 0.0065;
        let normalized_rms = if rms > VOCAL_RMS_GATE {
            ((rms - VOCAL_RMS_GATE) / (self.rms_ceiling * 0.95).max(0.025)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target_amp_scale = 1.0 + normalized_rms.powf(0.85) * 0.35;
        let amp_alpha = if target_amp_scale > self.smooth_amp_scale {
            0.42
        } else {
            0.16
        };
        self.smooth_amp_scale += (target_amp_scale - self.smooth_amp_scale) * amp_alpha;

        // 4. Pitch extraction via McLeod Pitch Method on the vocal-bandpass signal.
        //    Power threshold scaled to frame length so quiet noise never yields false pitches.
        let power_threshold = (VOCAL_RMS_GATE * VOCAL_RMS_GATE) * (frame.len() as f32) * 0.85;
        let clarity_threshold = 0.45;
        let detected = if rms > VOCAL_RMS_GATE {
            self.detector.get_pitch(
                frame,
                self.sample_rate_hz as usize,
                power_threshold,
                clarity_threshold,
            )
        } else {
            None
        };

        let mut pitch_hz = 0.0f32;
        let mut is_voiced_pitch = false;

        if let Some(p) = detected {
            // Human singing voice range (including vocal harmonics / soprano runs)
            if p.frequency >= 85.0 && p.frequency <= 1400.0 && p.clarity >= clarity_threshold {
                pitch_hz = p.frequency;
                is_voiced_pitch = true;

                let midi = 69.0 + 12.0 * (pitch_hz / 440.0).log2();
                if !self.has_baseline {
                    self.baseline_midi = midi;
                    self.has_baseline = true;
                } else {
                    // Slow phrase baseline (~2.2s EMA) so melody runs stand out relative to singer register
                    self.baseline_midi += (midi - self.baseline_midi) * 0.015;
                }

                // Map ±6 semitones around phrase center -> [-1.0, 1.0]
                let target_y = ((midi - self.baseline_midi) / 6.0).clamp(-1.0, 1.0);
                self.smooth_pitch_y += (target_y - self.smooth_pitch_y) * 0.36;

                self.midi_history[self.hist_pos] = midi;
                self.voiced_history[self.hist_pos] = true;
            }
        }

        if !is_voiced_pitch {
            // Gently relax pitch offset back toward baseline during unvoiced consonants/silence
            self.smooth_pitch_y *= 0.86;
            if self.smooth_pitch_y.abs() < 0.002 {
                self.smooth_pitch_y = 0.0;
            }
            self.midi_history[self.hist_pos] = self.baseline_midi;
            self.voiced_history[self.hist_pos] = false;
        }
        self.hist_pos = (self.hist_pos + 1) % self.midi_history.len();

        // 5. Vibrato detection over last 320ms (16 frames @ 20ms).
        let (vib_depth, vib_rate_hz) = self.estimate_vibrato();
        self.vibrato_depth += (vib_depth - self.vibrato_depth) * 0.25;
        if self.vibrato_depth > 0.05 {
            self.vibrato_phase = (self.vibrato_phase
                + std::f32::consts::TAU * vib_rate_hz * FRAME_DURATION_SEC)
                % std::f32::consts::TAU;
        } else {
            // Decay gently toward 0 when pitch is flat
            self.vibrato_phase *= 0.88;
        }

        // 6. Vocal activity detection with short hang-time (~120ms = 6 frames)
        //    so brief plosives/breaths between syllables don't drop vocal_active.
        let vocal_now = is_voiced_pitch || rms > (VOCAL_RMS_GATE * 2.4);
        if vocal_now {
            self.voiced_hold_frames = 6;
        } else {
            self.voiced_hold_frames = self.voiced_hold_frames.saturating_sub(1);
        }

        self.latest = VocalFeatures {
            pitch_offset_y: self.smooth_pitch_y.clamp(-1.0, 1.0),
            amplitude_scale: self.smooth_amp_scale.clamp(1.0, 1.35),
            vibrato_phase: self.vibrato_phase,
            vibrato_depth: self.vibrato_depth,
            vocal_rms: rms.clamp(0.0, 1.0),
            pitch_hz,
            vocal_active: self.voiced_hold_frames > 0,
        };
        self.latest
    }

    fn estimate_vibrato(&self) -> (f32, f32) {
        let n = self.midi_history.len();
        let mut ordered = [0.0f32; 16];
        let mut voiced_count = 0usize;
        let mut sum = 0.0f32;

        for i in 0..n {
            let idx = (self.hist_pos + i) % n;
            if self.voiced_history[idx] {
                ordered[voiced_count] = self.midi_history[idx];
                sum += ordered[voiced_count];
                voiced_count += 1;
            }
        }
        if voiced_count < 8 {
            return (0.0, 5.8);
        }

        let mean = sum / (voiced_count as f32);
        let mut min_d = 0.0f32;
        let mut max_d = 0.0f32;
        let mut crossings = 0usize;
        let mut prev = ordered[0] - mean;
        for &m in &ordered[1..voiced_count] {
            let d = m - mean;
            if d < min_d {
                min_d = d;
            }
            if d > max_d {
                max_d = d;
            }
            if (prev < 0.0 && d >= 0.0) || (prev > 0.0 && d <= 0.0) {
                crossings += 1;
            }
            prev = d;
        }

        let extent_semitones = max_d - min_d;
        let window_sec = (voiced_count as f32) * FRAME_DURATION_SEC;
        let est_rate_hz = (crossings as f32) / (2.0 * window_sec);

        // Classic singing vibrato: 4.0–9.0 Hz modulation with 0.25–2.2 semitone peak-to-peak excursion
        if (3.8..=9.5).contains(&est_rate_hz) && (0.22..=2.8).contains(&extent_semitones) {
            let depth = ((extent_semitones - 0.20) / 1.10).clamp(0.0, 1.0);
            (depth, est_rate_hz.clamp(4.5, 8.5))
        } else {
            (0.0, 5.8)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(freq_hz: f32, amp: f32, sr: f32, len: usize, start_sample: usize) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let t = ((start_sample + i) as f32) / sr;
                amp * (std::f32::consts::TAU * freq_hz * t).sin()
            })
            .collect()
    }

    #[test]
    fn bandpass_rejects_bass_kick_and_passes_vocal_formant() {
        let sr = 48_000.0f32;
        let mut bp_bass = VocalBandpass::new(sr);
        let mut bp_vocal = VocalBandpass::new(sr);

        let bass = sine_wave(65.0, 0.8, sr, 4800, 0);
        let vocal = sine_wave(880.0, 0.8, sr, 4800, 0);

        let mut out_bass = Vec::new();
        let mut out_vocal = Vec::new();
        bp_bass.process_block(&bass, &mut out_bass);
        bp_vocal.process_block(&vocal, &mut out_vocal);

        // Skip initial filter transient (first 1000 samples)
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / (s.len() as f32)).sqrt();
        let bass_rms = rms(&out_bass[1000..]);
        let vocal_rms = rms(&out_vocal[1000..]);

        assert!(
            vocal_rms > bass_rms * 20.0,
            "300Hz–3.4kHz vocal bandpass must strongly reject 65Hz bass kicks (vocal={vocal_rms:.4}, bass={bass_rms:.4})"
        );
    }

    #[test]
    fn analyzer_tracks_pitch_rise_loudness_and_vibrato() {
        let sr = 48_000u32;
        let mut analyzer = VocalAnalyzer::new(sr);
        let n = analyzer.frame_size();
        assert_eq!(n, 960);

        // 1. Feed steady 440 Hz (A4) to establish baseline
        let mut sample_idx = 0usize;
        let mut f_base = VocalFeatures::default();
        for _ in 0..25 {
            let pcm = sine_wave(440.0, 0.15, sr as f32, n, sample_idx);
            sample_idx += n;
            f_base = analyzer.process_frame(&pcm);
        }
        assert!(f_base.vocal_active);
        assert!(
            (f_base.pitch_hz - 440.0).abs() < 12.0,
            "Expected ~440Hz, got {}",
            f_base.pitch_hz
        );

        // 2. Vocal run up to 659.25 Hz (E5, +7 semitones) + louder belting
        let mut f_high = VocalFeatures::default();
        for _ in 0..10 {
            let pcm = sine_wave(659.25, 0.45, sr as f32, n, sample_idx);
            sample_idx += n;
            f_high = analyzer.process_frame(&pcm);
        }
        assert!(
            f_high.pitch_offset_y > 0.45,
            "High vocal run should lift pitch_offset_y > 0.45, got {}",
            f_high.pitch_offset_y
        );
        assert!(
            f_high.amplitude_scale > f_base.amplitude_scale,
            "Belting should raise amplitude_scale ({} > {})",
            f_high.amplitude_scale,
            f_base.amplitude_scale
        );

        // 3. 6 Hz vibrato around 523.25 Hz (C5) ±0.6 semitones
        let mut phase_acc = 0.0f32;
        let mut f_vib = VocalFeatures::default();
        for _ in 0..20 {
            let mut pcm = Vec::with_capacity(n);
            for i in 0..n {
                let t = ((sample_idx + i) as f32) / (sr as f32);
                let semis = 0.65 * (std::f32::consts::TAU * 6.0 * t).sin();
                let freq = 523.25 * 2.0f32.powf(semis / 12.0);
                phase_acc += std::f32::consts::TAU * freq / (sr as f32);
                pcm.push(0.25 * phase_acc.sin());
            }
            sample_idx += n;
            f_vib = analyzer.process_frame(&pcm);
        }
        assert!(
            f_vib.vibrato_depth > 0.15,
            "Expected vibrato detection on 6Hz modulation, got depth={}",
            f_vib.vibrato_depth
        );
    }

    #[test]
    fn bass_kick_only_does_not_trigger_vocal_activity() {
        let sr = 48_000u32;
        let mut analyzer = VocalAnalyzer::new(sr);
        let n = analyzer.frame_size();
        let mut f = VocalFeatures::default();
        for i in 0..20 {
            let pcm = sine_wave(60.0, 0.65, sr as f32, n, i * n);
            f = analyzer.process_frame(&pcm);
        }
        assert!(
            !f.vocal_active,
            "Pure 60Hz bass kick must not trigger vocal_active (rms={})",
            f.vocal_rms
        );
    }
}
