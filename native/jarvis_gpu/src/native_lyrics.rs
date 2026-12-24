//! Pure-Rust Apple Music Live Synced Lyrics Engine via LRCLIB (`https://lrclib.net/api/get`).
//! Runs on a dedicated background thread using native `winhttp.dll` (zero API key, zero Python).

#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::thread;

use crate::winhttp::{https_get, url_encode};

#[derive(Clone, Debug, Default)]
pub struct SyncedLyrics {
    pub key: String,
    pub loading: bool,
    pub lines: Vec<(f32, String)>, // (timestamp_sec, lyric_text)
    pub plain: Vec<String>,
}

impl SyncedLyrics {
    /// Returns the index of the active synced lyric line at `pos_sec`, if synced lyrics exist.
    pub fn active_index(&self, pos_sec: f32) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let mut idx = 0usize;
        for (i, (t, _)) in self.lines.iter().enumerate() {
            if *t <= pos_sec + 0.12 {
                idx = i;
            } else {
                break;
            }
        }
        Some(idx)
    }
}

pub struct LyricsWatcher {
    state: Arc<Mutex<SyncedLyrics>>,
    last_requested: String,
}

impl LyricsWatcher {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(SyncedLyrics::default())),
            last_requested: String::new(),
        }
    }

    /// Trigger an async fetch whenever the active GSMTC track changes.
    pub fn update_track(&mut self, song: &str, artist: &str) {
        let s = song.trim();
        let a = artist.trim();
        if s.is_empty() {
            return;
        }
        let key = format!("{s} — {a}");
        if key == self.last_requested {
            return;
        }
        self.last_requested = key.clone();

        if let Ok(mut g) = self.state.lock() {
            *g = SyncedLyrics {
                key: key.clone(),
                loading: true,
                lines: Vec::new(),
                plain: Vec::new(),
            };
        }

        let bg = Arc::clone(&self.state);
        let song_owned = clean_track_title(s);
        let artist_owned = a.to_string();
        thread::spawn(move || {
            let fetched = fetch_lrclib(&song_owned, &artist_owned);
            if let Ok(mut g) = bg.lock() {
                if g.key == key {
                    g.loading = false;
                    if let Some((synced, plain)) = fetched {
                        g.lines = synced;
                        g.plain = plain;
                    }
                }
            }
        });
    }

    pub fn snapshot(&self) -> SyncedLyrics {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

fn clean_track_title(s: &str) -> String {
    // Strip "(feat. ...)" or " - Remastered" suffixes so LRCLIB matches accurately
    let mut out = s.to_string();
    for sep in [" (feat.", " (ft.", " [feat.", " - Remaster", " (Remaster"] {
        if let Some(pos) = out.to_lowercase().find(&sep.to_lowercase()) {
            out.truncate(pos);
        }
    }
    out.trim().to_string()
}

fn fetch_lrclib(song: &str, artist: &str) -> Option<(Vec<(f32, String)>, Vec<String>)> {
    let path = if artist.is_empty() {
        format!("/api/search?track_name={}", url_encode(song))
    } else {
        format!(
            "/api/get?track_name={}&artist_name={}",
            url_encode(song),
            url_encode(artist)
        )
    };
    let bytes = https_get("lrclib.net", &path, 5000)?;
    let val: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let entry = if val.is_array() {
        val.as_array()?.first()?.clone()
    } else {
        val
    };
    let synced_raw = entry
        .get("syncedLyrics")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let plain_raw = entry
        .get("plainLyrics")
        .and_then(|x| x.as_str())
        .unwrap_or("");

    let synced = parse_lrc(synced_raw);
    let plain: Vec<String> = plain_raw
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    if synced.is_empty() && plain.is_empty() {
        // Fallback search endpoint if exact /api/get missed
        let spath = format!("/api/search?q={}", url_encode(&format!("{song} {artist}")));
        let sb = https_get("lrclib.net", &spath, 5000)?;
        let sv: serde_json::Value = serde_json::from_slice(&sb).ok()?;
        let arr = sv.as_array()?;
        let best = arr
            .iter()
            .find(|e| e.get("syncedLyrics").and_then(|x| x.as_str()).is_some())
            .or_else(|| arr.first())?;
        let s2 = parse_lrc(best.get("syncedLyrics").and_then(|x| x.as_str()).unwrap_or(""));
        let p2: Vec<String> = best
            .get("plainLyrics")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        return Some((s2, p2));
    }

    Some((synced, plain))
}

fn parse_lrc(raw: &str) -> Vec<(f32, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let l = line.trim();
        if !l.starts_with('[') {
            continue;
        }
        if let Some(close) = l.find(']') {
            let ts = &l[1..close];
            let text = l[close + 1..].trim();
            if text.is_empty() {
                continue;
            }
            if let Some((mm, ss)) = ts.split_once(':') {
                if let (Ok(m), Ok(s)) = (mm.parse::<f32>(), ss.parse::<f32>()) {
                    out.push((m * 60.0 + s, text.to_string()));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    out
}
