//! Pure-Rust Native Windows WinRT GSMTC Media Engine (ZERO Python, ZERO PowerShell).
//!
//! Fetches real-time:
//! - Song title, artist, album, playback status (Playing / Paused)
//! - Exact live timeline (position & duration) with smooth 144Hz client interpolation
//! - Real Album Cover Art PNG/JPEG bytes straight from Windows Media Transport Controls
//! - Native hardware playback seek (`TryChangePlaybackPositionAsync`)

#![allow(dead_code)]

use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{Buffer, InputStreamOptions};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

#[derive(Clone, Debug)]
pub struct GsmtcSnapshot {
    pub active: bool,
    pub playing: bool,
    pub song: String,
    pub artist: String,
    pub album: String,
    pub source_app: String,
    pub pos_sec: f32,
    pub dur_sec: f32,
    pub sampled_at: Instant,
    pub cover_seq: u64,
}

impl Default for GsmtcSnapshot {
    fn default() -> Self {
        Self {
            active: false,
            playing: false,
            song: String::new(),
            artist: String::new(),
            album: String::new(),
            source_app: String::new(),
            pos_sec: 0.0,
            dur_sec: 0.0,
            sampled_at: Instant::now(),
            cover_seq: 0,
        }
    }
}

impl GsmtcSnapshot {
    /// Smoothly interpolate playback position at 120–240Hz without stalling when Spotify caches Position().
    pub fn live_pos_sec(&self) -> f32 {
        if self.playing {
            let p = self.pos_sec + self.sampled_at.elapsed().as_secs_f32().max(0.0);
            if self.dur_sec > 0.5 {
                p.min(self.dur_sec)
            } else {
                p
            }
        } else {
            self.pos_sec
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

pub struct NativeMediaWatcher {
    state: Arc<Mutex<GsmtcSnapshot>>,
    pending_cover: Arc<Mutex<Option<(u64, Vec<u8>)>>>,
    seek_tx: mpsc::Sender<f32>,
}

impl NativeMediaWatcher {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(GsmtcSnapshot::default()));
        let pending_cover = Arc::new(Mutex::new(None));
        let (seek_tx, seek_rx) = mpsc::channel::<f32>();

        let st_bg = Arc::clone(&state);
        let cov_bg = Arc::clone(&pending_cover);

        thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut last_track_key = String::new();
            let mut cover_seq: u64 = 0;
            let mut last_raw_pos: f32 = -1.0;
            let mut anchor_pos: f32 = 0.0;
            let mut anchor_time: Instant = Instant::now();
            let mut was_playing = false;

            let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;

            loop {
                if manager.is_none() {
                    manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                        .ok()
                        .and_then(|op| op.get().ok());
                }

                if let Some(mgr) = &manager {
                    // Pick best active session (prefer playing music session over paused/browser tab)
                    let session = pick_best_session(mgr);

                    // Drain any pending seek request first (keep only latest target so rapid scrubbing stays snappy)
                    let mut latest_seek: Option<f32> = None;
                    while let Ok(target_sec) = seek_rx.try_recv() {
                        latest_seek = Some(target_sec);
                    }
                    if let Some(target_sec) = latest_seek {
                        if let Some(s) = &session {
                            let ticks = (target_sec.max(0.0) as f64 * 10_000_000.0) as i64;
                            if let Ok(op) = s.TryChangePlaybackPositionAsync(ticks) {
                                let _ = op.get();
                            }
                            anchor_pos = target_sec.max(0.0);
                            anchor_time = Instant::now();
                            last_raw_pos = target_sec;
                        }
                    }

                    if let Some(sess) = session {
                        let app_id = sess.SourceAppUserModelId().map(|s| s.to_string()).unwrap_or_default();
                        let pb_playing = sess
                            .GetPlaybackInfo()
                            .and_then(|pi| pi.PlaybackStatus())
                            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                            .unwrap_or(false);

                        let (mut raw_pos_sec, mut dur_sec) = (0.0f32, 0.0f32);
                        let mut last_updated_ticks: i64 = 0;
                        if let Ok(tl) = sess.GetTimelineProperties() {
                            if let (Ok(pos), Ok(end)) = (tl.Position(), tl.EndTime()) {
                                raw_pos_sec = (pos.Duration as f64 / 10_000_000.0).max(0.0) as f32;
                                dur_sec = (end.Duration as f64 / 10_000_000.0).max(0.0) as f32;
                            }
                            if let Ok(lu) = tl.LastUpdatedTime() {
                                last_updated_ticks = lu.UniversalTime;
                            }
                        }
                        let mut adjusted_pos_sec = raw_pos_sec;
                        if pb_playing && last_updated_ticks > 0 {
                            let now_ticks = utc_filetime_ticks();
                            let age_sec = (now_ticks - last_updated_ticks) as f64 / 10_000_000.0;
                            if age_sec > 0.0 && age_sec < 3600.0 {
                                adjusted_pos_sec = raw_pos_sec + age_sec as f32;
                                if dur_sec > 0.5 {
                                    adjusted_pos_sec = adjusted_pos_sec.min(dur_sec);
                                }
                            }
                        }

                        if let Ok(props_op) = sess.TryGetMediaPropertiesAsync() {
                            if let Ok(props) = props_op.get() {
                                let title = props.Title().map(|s| s.to_string()).unwrap_or_default().trim().to_string();
                                let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default().trim().to_string();
                                let album = props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default().trim().to_string();

                                if !title.is_empty() {
                                    let track_key = format!("{artist}::{title}::{app_id}");
                                    let track_changed = track_key != last_track_key;
                                    if track_changed {
                                        last_track_key = track_key;
                                        anchor_pos = adjusted_pos_sec;
                                        anchor_time = Instant::now();
                                        last_raw_pos = raw_pos_sec;
                                        if let Some(img_bytes) = read_thumbnail_bytes(&props) {
                                            cover_seq += 1;
                                            if let Ok(mut cg) = cov_bg.lock() {
                                                *cg = Some((cover_seq, img_bytes));
                                            }
                                        }
                                    } else if was_playing && !pb_playing {
                                        // Just paused: freeze smoothly at exact interpolated timestamp
                                        let frozen = anchor_pos + anchor_time.elapsed().as_secs_f32();
                                        anchor_pos = if dur_sec > 0.5 { frozen.min(dur_sec) } else { frozen };
                                        anchor_time = Instant::now();
                                        last_raw_pos = raw_pos_sec;
                                    } else if !was_playing && pb_playing {
                                        // Just resumed: snap if OS position diverged >50ms, else resume smoothly
                                        let drift = (adjusted_pos_sec - anchor_pos).abs();
                                        if drift > 0.050 {
                                            anchor_pos = adjusted_pos_sec;
                                        }
                                        anchor_time = Instant::now();
                                        last_raw_pos = raw_pos_sec;
                                    } else if pb_playing {
                                        // Tight 50ms drift guard: ignore sub-50ms jitter, smoothly converge
                                        // 50ms..450ms drift, and snap instantly on seeks (>450ms).
                                        let predicted = anchor_pos + anchor_time.elapsed().as_secs_f32();
                                        let drift = adjusted_pos_sec - predicted;
                                        if drift.abs() > 0.450 {
                                            anchor_pos = adjusted_pos_sec;
                                            anchor_time = Instant::now();
                                            last_raw_pos = raw_pos_sec;
                                        } else if drift.abs() > 0.050 && (raw_pos_sec - last_raw_pos).abs() > 0.040 {
                                            anchor_pos = (predicted + drift * 0.45).max(0.0);
                                            anchor_time = Instant::now();
                                            last_raw_pos = raw_pos_sec;
                                        }
                                    } else if (raw_pos_sec - last_raw_pos).abs() > 0.050 {
                                        // Seek while paused
                                        anchor_pos = adjusted_pos_sec;
                                        anchor_time = Instant::now();
                                        last_raw_pos = raw_pos_sec;
                                    }
                                    was_playing = pb_playing;

                                    let snap = GsmtcSnapshot {
                                        active: true,
                                        playing: pb_playing,
                                        song: title,
                                        artist,
                                        album,
                                        source_app: friendly_source(&app_id),
                                        pos_sec: anchor_pos,
                                        dur_sec,
                                        sampled_at: anchor_time,
                                        cover_seq,
                                    };
                                    if let Ok(mut g) = st_bg.lock() {
                                        *g = snap;
                                    }
                                    thread::sleep(Duration::from_millis(150));
                                    continue;
                                }
                            }
                        }
                    }

                    // No active session
                    if let Ok(mut g) = st_bg.lock() {
                        g.playing = false;
                        if g.sampled_at.elapsed() > Duration::from_secs(12) {
                            g.active = false;
                        }
                    }
                }

                thread::sleep(Duration::from_millis(750));
            }
            #[allow(unreachable_code)]
            unsafe {
                CoUninitialize();
            }
        });

        Self {
            state,
            pending_cover,
            seek_tx,
        }
    }

    pub fn snapshot(&self) -> GsmtcSnapshot {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn take_cover_update(&self) -> Option<(u64, Vec<u8>)> {
        self.pending_cover.lock().ok().and_then(|mut g| g.take())
    }

    pub fn seek_to(&self, seconds: f32) {
        let _ = self.seek_tx.send(seconds);
    }
}

fn pick_best_session(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    if let Ok(list) = mgr.GetSessions() {
        let n = list.Size().unwrap_or(0);
        let mut best: Option<(i32, GlobalSystemMediaTransportControlsSession)> = None;
        for i in 0..n {
            if let Ok(s) = list.GetAt(i) {
                let playing = s
                    .GetPlaybackInfo()
                    .and_then(|pi| pi.PlaybackStatus())
                    .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                    .unwrap_or(false);
                let app = s
                    .SourceAppUserModelId()
                    .map(|a| a.to_string().to_lowercase())
                    .unwrap_or_default();
                let mut score = if playing { 100 } else { 10 };
                if app.contains("spotify") || app.contains("applemusic") || app.contains("tidal") {
                    score += 30;
                }
                if best.as_ref().map(|(bs, _)| score > *bs).unwrap_or(true) {
                    best = Some((score, s));
                }
            }
        }
        if let Some((_, s)) = best {
            return Some(s);
        }
    }
    mgr.GetCurrentSession().ok()
}

fn read_thumbnail_bytes(
    props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<Vec<u8>> {
    let thumb = props.Thumbnail().ok()?;
    let stream = thumb.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()? as usize;
    if size == 0 || size > 6_000_000 {
        return None;
    }
    let buf = Buffer::Create(size as u32).ok()?;
    let filled = stream.ReadAsync(&buf, size as u32, InputStreamOptions::None).ok()?.get().ok()?;
    let len = filled.Length().ok()? as usize;
    if len == 0 {
        return None;
    }
    let reader = windows::Storage::Streams::DataReader::FromBuffer(&filled).ok()?;
    let mut bytes = vec![0u8; len];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

fn friendly_source(app_id: &str) -> String {
    let low = app_id.to_lowercase();
    if low.contains("spotify") {
        "Spotify".to_string()
    } else if low.contains("apple") {
        "Apple Music".to_string()
    } else if low.contains("chrome") {
        "Chrome".to_string()
    } else if low.contains("msedge") || low.contains("edge") {
        "Edge".to_string()
    } else if low.contains("firefox") {
        "Firefox".to_string()
    } else if low.contains("vlc") {
        "VLC".to_string()
    } else {
        "Media".to_string()
    }
}
