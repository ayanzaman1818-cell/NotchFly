//! Windows SMTC Media Session Watcher + Drift-Compensated High-Resolution Playback Clock.
//!
//! OS media sessions often update `Position` only once per second. `PlaybackClock` interpolates
//! continuously via `std::time::Instant::now()` and snaps cleanly when a seek or drift > 50ms occurs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

/// Drift threshold (50ms) beyond which we correct/snap our interpolated playback clock.
pub const DRIFT_SNAP_THRESHOLD_SEC: f32 = 0.050;

/// High-resolution drift-compensated playback clock.
#[derive(Clone, Debug)]
pub struct PlaybackClock {
    anchor_pos_sec: f32,
    anchor_instant: Instant,
    duration_sec: f32,
    playing: bool,
    /// Residual smooth correction (applied exponentially over ~90ms for 50ms..400ms drifts).
    smooth_offset_sec: f32,
}

impl PlaybackClock {
    pub fn new() -> Self {
        Self {
            anchor_pos_sec: 0.0,
            anchor_instant: Instant::now(),
            duration_sec: 0.0,
            playing: false,
            smooth_offset_sec: 0.0,
        }
    }

    /// Interpolated playback position right now, advancing smoothly at 60–240Hz.
    pub fn position_at(&self, now: Instant) -> f32 {
        let base = if self.playing {
            let elapsed = now
                .saturating_duration_since(self.anchor_instant)
                .as_secs_f32()
                .max(0.0);
            self.anchor_pos_sec + elapsed
        } else {
            self.anchor_pos_sec
        };
        let pos = (base + self.smooth_offset_sec).max(0.0);
        if self.duration_sec > 0.5 {
            pos.min(self.duration_sec)
        } else {
            pos
        }
    }

    pub fn position_now(&self) -> f32 {
        self.position_at(Instant::now())
    }

    /// Decay any smooth drift offset during high-frequency `tick(dt_sec)` updates.
    pub fn advance_smoothing(&mut self, dt_sec: f32) {
        if self.smooth_offset_sec.abs() > 1e-4 {
            let decay = (-dt_sec.max(0.0) / 0.065).exp();
            self.smooth_offset_sec *= decay;
            if self.smooth_offset_sec.abs() < 1e-4 {
                self.smooth_offset_sec = 0.0;
            }
        }
    }

    /// Reconcile an OS media session timeline update at `now`.
    /// - Drift <= 50ms: ignored so 1Hz SMTC ticks never introduce micro-jitter.
    /// - Drift in (50ms, 450ms]: re-anchor with brief smooth blend so sweep glides into lock.
    /// - Drift > 450ms or track change: instant snap (user seeked or switched songs).
    pub fn reconcile(
        &mut self,
        reported_pos_sec: f32,
        duration_sec: f32,
        playing: bool,
        track_changed: bool,
        now: Instant,
    ) {
        let clamped_reported = if duration_sec > 0.5 {
            reported_pos_sec.clamp(0.0, duration_sec)
        } else {
            reported_pos_sec.max(0.0)
        };
        self.duration_sec = duration_sec.max(0.0);

        if track_changed {
            self.anchor_pos_sec = clamped_reported;
            self.anchor_instant = now;
            self.playing = playing;
            self.smooth_offset_sec = 0.0;
            return;
        }

        let predicted = self.position_at(now);
        let drift = clamped_reported - predicted;

        if self.playing && !playing {
            // Transition Playing -> Paused: freeze cleanly
            self.anchor_pos_sec = if drift.abs() > DRIFT_SNAP_THRESHOLD_SEC {
                clamped_reported
            } else {
                predicted
            };
            self.anchor_instant = now;
            self.playing = false;
            self.smooth_offset_sec = 0.0;
            return;
        }

        if !self.playing && playing {
            // Transition Paused -> Playing
            self.anchor_pos_sec = if drift.abs() > DRIFT_SNAP_THRESHOLD_SEC {
                clamped_reported
            } else {
                predicted
            };
            self.anchor_instant = now;
            self.playing = true;
            self.smooth_offset_sec = 0.0;
            return;
        }

        if drift.abs() > 0.450 {
            // Seek / jump -> instant snap
            self.anchor_pos_sec = clamped_reported;
            self.anchor_instant = now;
            self.smooth_offset_sec = 0.0;
        } else if drift.abs() > DRIFT_SNAP_THRESHOLD_SEC {
            // Moderate OS clock drift (>50ms) -> re-anchor and smoothly absorb difference
            self.anchor_pos_sec = clamped_reported;
            self.anchor_instant = now;
            self.smooth_offset_sec = predicted - clamped_reported;
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }
}

#[derive(Clone, Debug)]
pub struct MediaSnapshot {
    pub active: bool,
    pub playing: bool,
    pub song: String,
    pub artist: String,
    pub reported_pos_sec: f32,
    pub duration_sec: f32,
    pub updated_at: Instant,
    pub track_seq: u64,
}

impl Default for MediaSnapshot {
    fn default() -> Self {
        Self {
            active: false,
            playing: false,
            song: String::new(),
            artist: String::new(),
            reported_pos_sec: 0.0,
            duration_sec: 0.0,
            updated_at: Instant::now(),
            track_seq: 0,
        }
    }
}

fn utc_filetime_ticks() -> i64 {
    unsafe {
        let mut ft = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        GetSystemTimeAsFileTime(&mut ft);
        (((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)) as i64
    }
}

pub struct SmtcWatcher {
    state: Arc<Mutex<MediaSnapshot>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl SmtcWatcher {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(MediaSnapshot::default()));
        let stop = Arc::new(AtomicBool::new(false));

        let st_bg = Arc::clone(&state);
        let stop_bg = Arc::clone(&stop);

        let worker = thread::Builder::new()
            .name("notch-lyrics-smtc".to_string())
            .spawn(move || {
                smtc_loop(st_bg, stop_bg);
            })
            .ok();

        Self {
            state,
            stop,
            worker,
        }
    }

    pub fn snapshot(&self) -> MediaSnapshot {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl Drop for SmtcWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn smtc_loop(state: Arc<Mutex<MediaSnapshot>>, stop: Arc<AtomicBool>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut last_track_key = String::new();
    let mut track_seq: u64 = 0;

    while !stop.load(Ordering::Relaxed) {
        if manager.is_none() {
            manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(|op| op.get().ok());
        }

        if let Some(mgr) = &manager {
            if let Some(sess) = pick_best_session(mgr) {
                let playing = sess
                    .GetPlaybackInfo()
                    .and_then(|pi| pi.PlaybackStatus())
                    .map(|st| {
                        st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
                    })
                    .unwrap_or(false);

                let (mut raw_pos, mut dur) = (0.0f32, 0.0f32);
                let mut last_updated_ticks: i64 = 0;
                if let Ok(tl) = sess.GetTimelineProperties() {
                    if let (Ok(pos), Ok(end)) = (tl.Position(), tl.EndTime()) {
                        raw_pos = (pos.Duration as f64 / 10_000_000.0).max(0.0) as f32;
                        dur = (end.Duration as f64 / 10_000_000.0).max(0.0) as f32;
                    }
                    if let Ok(lu) = tl.LastUpdatedTime() {
                        last_updated_ticks = lu.UniversalTime;
                    }
                }

                // Adjust stale OS Position by LastUpdatedTime age when actively playing
                let mut adjusted_pos = raw_pos;
                if playing && last_updated_ticks > 0 {
                    let now_ticks = utc_filetime_ticks();
                    let age_sec = (now_ticks - last_updated_ticks) as f64 / 10_000_000.0;
                    if age_sec > 0.0 && age_sec < 3600.0 {
                        adjusted_pos = raw_pos + age_sec as f32;
                        if dur > 0.5 {
                            adjusted_pos = adjusted_pos.min(dur);
                        }
                    }
                }

                if let Ok(op) = sess.TryGetMediaPropertiesAsync() {
                    if let Ok(props) = op.get() {
                        let title = props
                            .Title()
                            .map(|s| s.to_string())
                            .unwrap_or_default()
                            .trim()
                            .to_string();
                        let artist = props
                            .Artist()
                            .map(|s| s.to_string())
                            .unwrap_or_default()
                            .trim()
                            .to_string();

                        if !title.is_empty() {
                            let app_id = sess
                                .SourceAppUserModelId()
                                .map(|s| s.to_string())
                                .unwrap_or_default();
                            let key = format!("{artist}::{title}::{app_id}");
                            if key != last_track_key {
                                last_track_key = key;
                                track_seq = track_seq.wrapping_add(1);
                            }

                            if let Ok(mut g) = state.lock() {
                                *g = MediaSnapshot {
                                    active: true,
                                    playing,
                                    song: title,
                                    artist,
                                    reported_pos_sec: adjusted_pos,
                                    duration_sec: dur,
                                    updated_at: Instant::now(),
                                    track_seq,
                                };
                            }
                            thread::sleep(Duration::from_millis(200));
                            continue;
                        }
                    }
                }
            }

            if let Ok(mut g) = state.lock() {
                g.playing = false;
                if g.updated_at.elapsed() > Duration::from_secs(10) {
                    g.active = false;
                }
            }
        }

        thread::sleep(Duration::from_millis(500));
    }

    unsafe {
        CoUninitialize();
    }
}

fn pick_best_session(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    let mut best: Option<(i32, GlobalSystemMediaTransportControlsSession)> = None;
    if let Ok(sessions) = mgr.GetSessions() {
        if let Ok(n) = sessions.Size() {
            for i in 0..n {
                if let Ok(s) = sessions.GetAt(i) {
                    let is_playing = s
                        .GetPlaybackInfo()
                        .and_then(|pi| pi.PlaybackStatus())
                        .map(|st| {
                            st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
                        })
                        .unwrap_or(false);
                    let app = s
                        .SourceAppUserModelId()
                        .map(|x| x.to_string().to_ascii_lowercase())
                        .unwrap_or_default();
                    let mut score = if is_playing { 100 } else { 10 };
                    if app.contains("spotify")
                        || app.contains("applemusic")
                        || app.contains("tidal")
                        || app.contains("foobar")
                        || app.contains("musicbee")
                        || app.contains("youtube")
                    {
                        score += 30;
                    }
                    if best.as_ref().map_or(true, |(bs, _)| score > *bs) {
                        best = Some((score, s));
                    }
                }
            }
        }
    }
    best.map(|(_, s)| s).or_else(|| mgr.GetCurrentSession().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_interpolates_and_ignores_sub_50ms_drift_while_snapping_seeks() {
        let mut clock = PlaybackClock::new();
        let t0 = Instant::now();
        clock.reconcile(10.0, 200.0, true, true, t0);

        // 500ms later -> interpolated should be 10.500s
        let t1 = t0 + Duration::from_millis(500);
        assert!((clock.position_at(t1) - 10.50).abs() < 0.002);

        // OS reports 10.525s (+25ms drift <= 50ms) -> ignored, zero jitter
        clock.reconcile(10.525, 200.0, true, false, t1);
        assert!((clock.position_at(t1) - 10.50).abs() < 0.002);

        // OS reports 10.620s (+120ms drift > 50ms) -> re-anchors with smooth convergence
        clock.reconcile(10.620, 200.0, true, false, t1);
        let before_smooth = clock.position_at(t1);
        assert!((before_smooth - 10.50).abs() < 0.01);
        for _ in 0..30 {
            clock.advance_smoothing(0.016);
        }
        assert!((clock.position_at(t1) - 10.620).abs() < 0.01);

        // User seeks to 85.0s -> instant snap
        let t2 = t1 + Duration::from_millis(100);
        clock.reconcile(85.0, 200.0, true, false, t2);
        assert!((clock.position_at(t2) - 85.0).abs() < 0.005);
    }
}
