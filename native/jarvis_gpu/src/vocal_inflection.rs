//! Real-time 20ms-frame vocal inflection engine for NotchFly's Lyrics tab.
//!
//! - 4th-order Butterworth `biquad` bandpass (300 Hz – 3.4 kHz) isolates human vocals and rejects
//!   bass kicks / cymbals before computing pitch and RMS.
//! - `pitch-detection` (`McLeodDetector`) extracts vocal pitch contour (`pitch_offset_y` in -1..1).
//! - Adaptive vocal RMS loudness envelope (`amplitude_scale` in 1.0..1.35) + 4.5–8.5 Hz vibrato phase.
//! - Zero-CPU idle gating: only captures WASAPI loopback when the Lyrics tab is open and playing.

#![allow(dead_code)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use biquad::{Biquad, Coefficients, DirectForm2Transposed, ToHertz, Type, Q_BUTTERWORTH_F32};
use pitch_detection::detector::mcleod::McLeodDetector;
use pitch_detection::detector::PitchDetector;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

const VOCAL_LOW_HZ: f32 = 300.0;
const VOCAL_HIGH_HZ: f32 = 3400.0;
const FRAME_DURATION_SEC: f32 = 0.020;

const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID {
    data1: 0xBCDE0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};
const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID {
    data1: 0xA95664D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
const IID_IAUDIO_CLIENT: GUID = GUID {
    data1: 0x1CB9AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};
const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID {
    data1: 0xC8ADBD64,
    data2: 0xE71E,
    data3: 0x48A0,
    data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
};

#[repr(C)]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct VocalInflection {
    /// Normalized vocal pitch contour in [-1.0, 1.0] relative to recent phrase center.
    pub pitch_offset_y: f32,
    /// Vocal loudness / belting scale in [1.0, 1.35].
    pub amplitude_scale: f32,
    /// Oscillating vibrato phase (radians) during rapid pitch modulation.
    pub vibrato_phase: f32,
    /// Vibrato intensity [0.0, 1.0].
    pub vibrato_depth: f32,
    /// True when vocal-band energy is actively present.
    pub vocal_active: bool,
    /// True once loopback has received any non-silent audio frames.
    pub has_audio: bool,
}

impl Default for VocalInflection {
    fn default() -> Self {
        Self {
            pitch_offset_y: 0.0,
            amplitude_scale: 1.0,
            vibrato_phase: 0.0,
            vibrato_depth: 0.0,
            vocal_active: false,
            has_audio: false,
        }
    }
}

struct VocalBandpass {
    hp1: DirectForm2Transposed<f32>,
    hp2: DirectForm2Transposed<f32>,
    lp1: DirectForm2Transposed<f32>,
    lp2: DirectForm2Transposed<f32>,
}

impl VocalBandpass {
    fn new(sample_rate_hz: f32) -> Self {
        let sr = sample_rate_hz.max(8000.0);
        let lo = VOCAL_LOW_HZ.min(sr * 0.20);
        let hi = VOCAL_HIGH_HZ.min(sr * 0.45);
        let hp_c = Coefficients::<f32>::from_params(
            Type::HighPass,
            sr.hz(),
            lo.hz(),
            Q_BUTTERWORTH_F32,
        )
        .expect("valid vocal HPF");
        let lp_c = Coefficients::<f32>::from_params(
            Type::LowPass,
            sr.hz(),
            hi.hz(),
            Q_BUTTERWORTH_F32,
        )
        .expect("valid vocal LPF");
        Self {
            hp1: DirectForm2Transposed::<f32>::new(hp_c),
            hp2: DirectForm2Transposed::<f32>::new(hp_c),
            lp1: DirectForm2Transposed::<f32>::new(lp_c),
            lp2: DirectForm2Transposed::<f32>::new(lp_c),
        }
    }

    fn process_block(&mut self, input: &[f32], out: &mut Vec<f32>) {
        out.clear();
        out.reserve(input.len());
        for &s in input {
            let y = self.hp1.run(s);
            let y = self.hp2.run(y);
            let y = self.lp1.run(y);
            out.push(self.lp2.run(y));
        }
    }
}

pub struct VocalAnalyzer {
    sample_rate_hz: f32,
    frame_size: usize,
    bandpass: VocalBandpass,
    detector: McLeodDetector<f32>,
    filtered_buf: Vec<f32>,

    baseline_midi: f32,
    has_baseline: bool,
    smooth_pitch_y: f32,
    rms_ceiling: f32,
    smooth_amp_scale: f32,

    midi_history: [f32; 16],
    voiced_history: [bool; 16],
    hist_pos: usize,
    vibrato_phase: f32,
    vibrato_depth: f32,

    voiced_hold_frames: u32,
    has_audio: bool,
    latest: VocalInflection,
}

impl VocalAnalyzer {
    pub fn new(sample_rate_hz: u32) -> Self {
        let sr = (sample_rate_hz.max(8000)) as f32;
        let frame_size = ((sr * FRAME_DURATION_SEC).round() as usize).clamp(256, 4096);
        Self {
            sample_rate_hz: sr,
            frame_size,
            bandpass: VocalBandpass::new(sr),
            detector: McLeodDetector::<f32>::new(frame_size, frame_size / 2),
            filtered_buf: Vec::with_capacity(frame_size),
            baseline_midi: 60.0,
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
            has_audio: false,
            latest: VocalInflection::default(),
        }
    }

    pub fn frame_size(&self) -> usize {
        self.frame_size
    }

    pub fn process_frame(&mut self, raw_pcm: &[f32]) -> VocalInflection {
        if raw_pcm.is_empty() {
            return self.latest;
        }
        self.bandpass.process_block(raw_pcm, &mut self.filtered_buf);
        if self.filtered_buf.len() < self.frame_size {
            self.filtered_buf.resize(self.frame_size, 0.0);
        }
        let frame = &self.filtered_buf[..self.frame_size];

        let sum_sq: f32 = frame.iter().map(|&s| s * s).sum();
        let rms = (sum_sq / (frame.len() as f32)).sqrt();
        if rms > 0.002 {
            self.has_audio = true;
        }

        if rms > self.rms_ceiling {
            self.rms_ceiling += (rms - self.rms_ceiling) * 0.25;
        } else {
            self.rms_ceiling = (self.rms_ceiling * 0.994).max(0.032);
        }

        const VOCAL_RMS_GATE: f32 = 0.0065;
        let norm_rms = if rms > VOCAL_RMS_GATE {
            ((rms - VOCAL_RMS_GATE) / (self.rms_ceiling * 0.95).max(0.025)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target_amp = 1.0 + norm_rms.powf(0.85) * 0.35;
        let alpha = if target_amp > self.smooth_amp_scale { 0.42 } else { 0.16 };
        self.smooth_amp_scale += (target_amp - self.smooth_amp_scale) * alpha;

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

        let mut is_voiced_pitch = false;
        if let Some(p) = detected {
            if p.frequency >= 85.0 && p.frequency <= 1400.0 && p.clarity >= clarity_threshold {
                is_voiced_pitch = true;
                let midi = 69.0 + 12.0 * (p.frequency / 440.0).log2();
                if !self.has_baseline {
                    self.baseline_midi = midi;
                    self.has_baseline = true;
                } else {
                    self.baseline_midi += (midi - self.baseline_midi) * 0.015;
                }
                let target_y = ((midi - self.baseline_midi) / 6.0).clamp(-1.0, 1.0);
                self.smooth_pitch_y += (target_y - self.smooth_pitch_y) * 0.36;
                self.midi_history[self.hist_pos] = midi;
                self.voiced_history[self.hist_pos] = true;
            }
        }

        if !is_voiced_pitch {
            self.smooth_pitch_y *= 0.86;
            if self.smooth_pitch_y.abs() < 0.002 {
                self.smooth_pitch_y = 0.0;
            }
            self.midi_history[self.hist_pos] = self.baseline_midi;
            self.voiced_history[self.hist_pos] = false;
        }
        self.hist_pos = (self.hist_pos + 1) % self.midi_history.len();

        let (vib_depth, vib_rate_hz) = self.estimate_vibrato();
        self.vibrato_depth += (vib_depth - self.vibrato_depth) * 0.25;
        if self.vibrato_depth > 0.05 {
            self.vibrato_phase = (self.vibrato_phase
                + std::f32::consts::TAU * vib_rate_hz * FRAME_DURATION_SEC)
                % std::f32::consts::TAU;
        } else {
            self.vibrato_phase *= 0.88;
        }

        let vocal_now = is_voiced_pitch || rms > (VOCAL_RMS_GATE * 2.4);
        if vocal_now {
            self.voiced_hold_frames = 6;
        } else {
            self.voiced_hold_frames = self.voiced_hold_frames.saturating_sub(1);
        }

        self.latest = VocalInflection {
            pitch_offset_y: self.smooth_pitch_y.clamp(-1.0, 1.0),
            amplitude_scale: self.smooth_amp_scale.clamp(1.0, 1.35),
            vibrato_phase: self.vibrato_phase,
            vibrato_depth: self.vibrato_depth,
            vocal_active: self.voiced_hold_frames > 0,
            has_audio: self.has_audio,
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
            min_d = min_d.min(d);
            max_d = max_d.max(d);
            if (prev < 0.0 && d >= 0.0) || (prev > 0.0 && d <= 0.0) {
                crossings += 1;
            }
            prev = d;
        }
        let extent = max_d - min_d;
        let rate = (crossings as f32) / (2.0 * (voiced_count as f32) * FRAME_DURATION_SEC);
        if (3.8..=9.5).contains(&rate) && (0.22..=2.8).contains(&extent) {
            (((extent - 0.20) / 1.10).clamp(0.0, 1.0), rate.clamp(4.5, 8.5))
        } else {
            (0.0, 5.8)
        }
    }
}

#[inline]
unsafe fn vtable(obj: *mut c_void) -> *const *const c_void {
    *(obj as *const *const *const c_void)
}

#[inline]
unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let vt = vtable(obj);
        let rel: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vt.add(2));
        rel(obj);
    }
}

unsafe fn activate_default_render_client() -> *mut c_void {
    let mut enum_p: *mut c_void = null_mut();
    if CoCreateInstance(
        &CLSID_MM_DEVICE_ENUMERATOR,
        null_mut(),
        CLSCTX_ALL,
        &IID_IMM_DEVICE_ENUMERATOR,
        &mut enum_p,
    ) != 0
        || enum_p.is_null()
    {
        return null_mut();
    }
    let evt = vtable(enum_p);
    let get_def: extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32 =
        std::mem::transmute(*evt.add(4));
    let mut dev_p: *mut c_void = null_mut();
    let hr = get_def(enum_p, 0, 1, &mut dev_p);
    com_release(enum_p);
    if hr != 0 || dev_p.is_null() {
        return null_mut();
    }
    let dvt = vtable(dev_p);
    let activate: extern "system" fn(
        *mut c_void,
        *const GUID,
        u32,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32 = std::mem::transmute(*dvt.add(3));
    let mut client: *mut c_void = null_mut();
    let hr2 = activate(dev_p, &IID_IAUDIO_CLIENT, CLSCTX_ALL, null_mut(), &mut client);
    com_release(dev_p);
    if hr2 != 0 {
        null_mut()
    } else {
        client
    }
}

/// Demand-gated WASAPI loopback watcher: sleeps at 0% CPU until `set_enabled(true)` is called.
pub struct VocalInflectionWatcher {
    latest: Arc<Mutex<VocalInflection>>,
    enabled: Arc<AtomicBool>,
}

impl VocalInflectionWatcher {
    pub fn start() -> Self {
        let latest = Arc::new(Mutex::new(VocalInflection::default()));
        let enabled = Arc::new(AtomicBool::new(false));

        let latest_bg = Arc::clone(&latest);
        let enabled_bg = Arc::clone(&enabled);

        let _ = thread::Builder::new()
            .name("notchfly-vocal-dsp".to_string())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(null(), COINIT_MULTITHREADED as u32);
                }
                loop {
                    if !enabled_bg.load(Ordering::Relaxed) {
                        thread::sleep(Duration::from_millis(80));
                        continue;
                    }
                    unsafe {
                        run_session(&latest_bg, &enabled_bg);
                    }
                    if let Ok(mut g) = latest_bg.lock() {
                        *g = VocalInflection::default();
                    }
                    thread::sleep(Duration::from_millis(120));
                }
                #[allow(unreachable_code)]
                unsafe {
                    CoUninitialize();
                }
            });

        Self { latest, enabled }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> VocalInflection {
        if !self.enabled.load(Ordering::Relaxed) {
            return VocalInflection::default();
        }
        self.latest.lock().map(|g| *g).unwrap_or_default()
    }
}

unsafe fn run_session(latest: &Arc<Mutex<VocalInflection>>, enabled: &Arc<AtomicBool>) {
    let client = activate_default_render_client();
    if client.is_null() {
        return;
    }

    let cvt = vtable(client);
    let init_fn: extern "system" fn(
        *mut c_void,
        i32,
        u32,
        i64,
        i64,
        *const WaveFormatEx,
        *const GUID,
    ) -> i32 = std::mem::transmute(*cvt.add(3));
    let get_mix: extern "system" fn(*mut c_void, *mut *mut WaveFormatEx) -> i32 =
        std::mem::transmute(*cvt.add(8));
    let start_fn: extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(*cvt.add(10));
    let stop_fn: extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(*cvt.add(11));
    let get_svc: extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
        std::mem::transmute(*cvt.add(14));

    let mut wfx: *mut WaveFormatEx = null_mut();
    if get_mix(client, &mut wfx) != 0 || wfx.is_null() {
        com_release(client);
        return;
    }

    let fmt_tag = (*wfx).w_format_tag;
    let channels = ((*wfx).n_channels as usize).max(1);
    let sample_rate = (*wfx).n_samples_per_sec.max(8000);
    let bits = (*wfx).w_bits_per_sample;
    let is_f32 = bits == 32 && (fmt_tag == 3 || fmt_tag == 0xFFFE);
    let is_i16 = bits == 16 && (fmt_tag == 1 || fmt_tag == 0xFFFE);

    let ok = (is_f32 || is_i16) && init_fn(client, 0, 0x0002_0000, 400_000, 0, wfx, null()) == 0;
    CoTaskMemFree(wfx as *const c_void);
    if !ok {
        com_release(client);
        return;
    }

    let mut cap: *mut c_void = null_mut();
    if get_svc(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut cap) != 0 || cap.is_null() {
        com_release(client);
        return;
    }
    if start_fn(client) != 0 {
        com_release(cap);
        com_release(client);
        return;
    }

    let cap_vt = vtable(cap);
    let get_buf: extern "system" fn(
        *mut c_void,
        *mut *mut u8,
        *mut u32,
        *mut u32,
        *mut u64,
        *mut u64,
    ) -> i32 = std::mem::transmute(*cap_vt.add(3));
    let rel_buf: extern "system" fn(*mut c_void, u32) -> i32 = std::mem::transmute(*cap_vt.add(4));
    let next_pkt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
        std::mem::transmute(*cap_vt.add(5));

    let mut analyzer = VocalAnalyzer::new(sample_rate);
    let frame_size = analyzer.frame_size();
    let mut accum: Vec<f32> = Vec::with_capacity(frame_size * 2);
    let mut silent_polls = 0u32;

    while enabled.load(Ordering::Relaxed) {
        let mut pkt_frames = 0u32;
        let mut got_pkt = false;
        let mut invalidated = false;

        loop {
            if next_pkt(cap, &mut pkt_frames) != 0 {
                invalidated = true;
                break;
            }
            if pkt_frames == 0 {
                break;
            }
            let mut data_ptr: *mut u8 = null_mut();
            let mut num_frames = 0u32;
            let mut flags = 0u32;
            let mut dev_pos = 0u64;
            let mut qpc_pos = 0u64;
            if get_buf(cap, &mut data_ptr, &mut num_frames, &mut flags, &mut dev_pos, &mut qpc_pos)
                != 0
            {
                invalidated = true;
                break;
            }
            got_pkt = true;
            let silent = (flags & 0x2) != 0 || data_ptr.is_null();
            let n = num_frames as usize;
            if silent {
                accum.resize(accum.len() + n, 0.0);
            } else if is_f32 {
                let samples = std::slice::from_raw_parts(data_ptr as *const f32, n * channels);
                let inv = 1.0 / (channels as f32);
                for frame in samples.chunks_exact(channels) {
                    let mut mono = 0.0f32;
                    for &s in frame {
                        mono += s;
                    }
                    accum.push(mono * inv);
                }
            } else if is_i16 {
                let samples = std::slice::from_raw_parts(data_ptr as *const i16, n * channels);
                let inv = 1.0 / (32768.0 * channels as f32);
                for frame in samples.chunks_exact(channels) {
                    let mut mono = 0.0f32;
                    for &s in frame {
                        mono += s as f32;
                    }
                    accum.push(mono * inv);
                }
            }
            let _ = rel_buf(cap, num_frames);

            while accum.len() >= frame_size {
                let f = analyzer.process_frame(&accum[..frame_size]);
                accum.drain(..frame_size);
                if let Ok(mut g) = latest.lock() {
                    *g = f;
                }
            }
        }

        if invalidated {
            break;
        }
        if got_pkt {
            silent_polls = 0;
        } else {
            silent_polls = silent_polls.saturating_add(1);
            if silent_polls >= 3 {
                silent_polls = 0;
                let zeros = vec![0.0f32; frame_size];
                let f = analyzer.process_frame(&zeros);
                if let Ok(mut g) = latest.lock() {
                    *g = f;
                }
            }
        }
        thread::sleep(Duration::from_millis(8));
    }

    let _ = stop_fn(client);
    com_release(cap);
    com_release(client);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, amp: f32, sr: f32, n: usize, offset: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (std::f32::consts::TAU * freq * ((offset + i) as f32) / sr).sin())
            .collect()
    }

    #[test]
    fn vocal_bandpass_rejects_60hz_bass_kick_and_tracks_pitch_lift() {
        let sr = 48_000u32;
        let mut a = VocalAnalyzer::new(sr);
        let n = a.frame_size();
        assert_eq!(n, 960);

        let mut f = VocalInflection::default();
        for i in 0..18 {
            f = a.process_frame(&sine(60.0, 0.7, sr as f32, n, i * n));
        }
        assert!(!f.vocal_active, "60Hz bass kick must not trigger vocal_active");

        let mut idx = 0usize;
        for _ in 0..25 {
            f = a.process_frame(&sine(440.0, 0.16, sr as f32, n, idx));
            idx += n;
        }
        assert!(f.vocal_active);
        let base_amp = f.amplitude_scale;

        for _ in 0..10 {
            f = a.process_frame(&sine(659.25, 0.45, sr as f32, n, idx));
            idx += n;
        }
        assert!(f.pitch_offset_y > 0.45, "Expected high run lift, got {}", f.pitch_offset_y);
        assert!(f.amplitude_scale > base_amp, "Expected belting amplitude rise");
    }

    #[test]
    fn auto_sync_converges_on_consistent_vocal_onset_offset() {
        let mut sync = VocalAutoSync::default();
        let line_times = [10.0f32, 16.0, 22.0, 28.0];

        // Simulate lyrics arriving 0.35s too early (singer enters at 10.35, 16.35, 22.35)
        for &t_lrc in &line_times[..3] {
            // 0.8s quiet gap before each line
            for _ in 0..40 {
                sync.update(0.02, t_lrc - 0.3, false, true, &line_times);
            }
            // Vocal onset at t_lrc + 0.35 -> required offset is -0.35s
            sync.update(0.02, t_lrc + 0.35, true, true, &line_times);
        }
        // Let smooth offset converge
        for _ in 0..60 {
            sync.update(0.02, 24.0, true, true, &line_times);
        }
        assert!(sync.is_locked());
        assert!(
            (sync.offset_sec() - (-0.35)).abs() < 0.05,
            "Expected ~-0.35s auto-sync offset, got {}",
            sync.offset_sec()
        );
    }
}

/// Zero-config vocal-onset auto-sync: compares fresh vocal onsets (after >= 0.55s silence)
/// against nearby LRC line timestamps and smoothly converges to the median offset (±1.5s).
#[derive(Clone, Debug, Default)]
pub struct VocalAutoSync {
    prev_vocal: bool,
    silence_sec: f32,
    samples: Vec<f32>,
    target_offset: f32,
    smooth_offset: f32,
    locked: bool,
    disabled_by_user: bool,
}

impl VocalAutoSync {
    pub fn reset(&mut self, disabled_by_user: bool) {
        self.prev_vocal = false;
        self.silence_sec = 0.0;
        self.samples.clear();
        self.target_offset = 0.0;
        self.smooth_offset = 0.0;
        self.locked = false;
        self.disabled_by_user = disabled_by_user;
    }

    pub fn disable_for_track(&mut self) {
        self.disabled_by_user = true;
        self.locked = false;
        self.target_offset = 0.0;
        self.smooth_offset = 0.0;
    }

    pub fn offset_sec(&self) -> f32 {
        if self.disabled_by_user {
            0.0
        } else {
            self.smooth_offset
        }
    }

    pub fn is_locked(&self) -> bool {
        !self.disabled_by_user && self.locked
    }

    pub fn update(
        &mut self,
        dt: f32,
        live_pos_sec: f32,
        vocal_active: bool,
        has_audio: bool,
        line_starts: &[f32],
    ) {
        if self.disabled_by_user || !has_audio || line_starts.is_empty() {
            self.prev_vocal = vocal_active;
            return;
        }

        if !vocal_active {
            self.silence_sec = (self.silence_sec + dt).min(15.0);
        } else if !self.prev_vocal && self.silence_sec >= 0.55 {
            // Fresh vocal onset after a clean pause -> find nearest LRC line start within ±1.5s
            let mut best_delta: Option<f32> = None;
            for &t_lrc in line_starts {
                let d = t_lrc - live_pos_sec;
                if d.abs() <= 1.50 && best_delta.map_or(true, |b| d.abs() < b.abs()) {
                    best_delta = Some(d);
                }
            }
            if let Some(delta) = best_delta {
                if self.samples.len() >= 9 {
                    self.samples.remove(0);
                }
                self.samples.push(delta);

                if self.samples.len() >= 3 {
                    let mut sorted = self.samples.clone();
                    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    let mid = sorted[sorted.len() / 2];
                    let q1 = sorted[sorted.len() / 4];
                    let q3 = sorted[(sorted.len() * 3) / 4];
                    // Lock only when onset measurements agree within 0.45s spread
                    if (q3 - q1) <= 0.45 {
                        self.target_offset = mid.clamp(-1.5, 1.5);
                        self.locked = self.target_offset.abs() >= 0.08;
                    }
                }
            }
            self.silence_sec = 0.0;
        } else {
            self.silence_sec = 0.0;
        }
        self.prev_vocal = vocal_active;

        let alpha = 1.0 - (-3.5 * dt.clamp(0.0, 0.1)).exp();
        self.smooth_offset += (self.target_offset - self.smooth_offset) * alpha;
    }
}
