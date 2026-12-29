//! Pure-Rust Apple Music Live Synced & Word-Inflection Lyrics Engine via LRCLIB (`https://lrclib.net/api/get`).
//! Supports Enhanced LRC (`<mm:ss.xx>` syllable/word timestamps), TTML (`<p>/<span begin/end>`),
//! and standard line-level LRC (with automatic proportional word-span synthesis).
//! Runs on a dedicated background thread using native `winhttp.dll` (zero API key, zero Python).

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::prefs;
use crate::winhttp::{https_get, url_encode};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyllableSpan {
    pub start_sec: f32,
    pub end_sec: f32,
    /// UTF-16 code-unit start/end indices into the line text (directly usable by DirectWrite HitTestTextRange).
    pub u16_start: u32,
    pub u16_end: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SyncedLyrics {
    pub key: String,
    pub loading: bool,
    pub lines: Vec<(f32, String)>,        // (timestamp_sec, lyric_text)
    pub syllables: Vec<Vec<SyllableSpan>>, // parallel to `lines`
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

    /// Returns `(u16_start, u16_end, progress)` for the active syllable/word on `line_idx` at `pos_sec`.
    pub fn active_syllable_at(&self, line_idx: usize, pos_sec: f32) -> Option<(u32, u32, f32)> {
        let spans = self.syllables.get(line_idx)?;
        if spans.is_empty() {
            return None;
        }
        let t = (pos_sec + 0.06).max(0.0);
        let mut syl_i = 0usize;
        for (i, sp) in spans.iter().enumerate() {
            if sp.start_sec <= t {
                syl_i = i;
            } else {
                break;
            }
        }
        let sp = &spans[syl_i];
        let dur = (sp.end_sec - sp.start_sec).max(0.08);
        let progress = ((t - sp.start_sec) / dur).clamp(0.0, 1.0);
        Some((sp.u16_start, sp.u16_end, progress))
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
    /// Passes `album` and `dur_sec` so LRCLIB matches the exact release (Radio Edit / Remaster / Video).
    pub fn update_track(&mut self, song: &str, artist: &str, album: &str, dur_sec: f32) {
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
                syllables: Vec::new(),
                plain: Vec::new(),
            };
        }

        let bg = Arc::clone(&self.state);
        let song_owned = clean_track_title(s);
        let artist_owned = a.to_string();
        let album_owned = album.trim().to_string();
        thread::spawn(move || {
            let fetched = fetch_lrclib(&song_owned, &artist_owned, &album_owned, dur_sec);
            if let Ok(mut g) = bg.lock() {
                if g.key == key {
                    g.loading = false;
                    if let Some((synced, syllables, plain)) = fetched {
                        g.lines = synced;
                        g.syllables = syllables;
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
    let mut out = s.to_string();
    for sep in [" (feat.", " (ft.", " [feat.", " - Remaster", " (Remaster"] {
        if let Some(pos) = out.to_lowercase().find(&sep.to_lowercase()) {
            out.truncate(pos);
        }
    }
    out.trim().to_string()
}

fn score_lrclib_candidate(
    entry: &serde_json::Value,
    target_dur: f32,
    artist_low: &str,
    album_low: &str,
) -> f32 {
    let has_synced = entry
        .get("syncedLyrics")
        .and_then(|x| x.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let mut score = if has_synced { 1000.0 } else { 0.0 };

    if target_dur > 5.0 {
        if let Some(d) = entry.get("duration").and_then(|x| x.as_f64()) {
            let diff = (d as f32 - target_dur).abs();
            // Strongly prefer duration within ±2s; penalize >5s release mismatches
            score -= diff * 25.0;
            if diff <= 2.5 {
                score += 120.0;
            }
        }
    }
    if !artist_low.is_empty() {
        let cand_a = entry
            .get("artistName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if cand_a == artist_low {
            score += 45.0;
        } else if cand_a.contains(artist_low) || artist_low.contains(&cand_a) {
            score += 20.0;
        }
    }
    if !album_low.is_empty() {
        let cand_al = entry
            .get("albumName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !cand_al.is_empty() && (cand_al == album_low || cand_al.contains(album_low)) {
            score += 35.0;
        }
    }
    score
}

fn fetch_lrclib(
    song: &str,
    artist: &str,
    album: &str,
    dur_sec: f32,
) -> Option<(Vec<(f32, String)>, Vec<Vec<SyllableSpan>>, Vec<String>)> {
    let artist_low = artist.to_ascii_lowercase();
    let album_low = album.to_ascii_lowercase();

    let mut path = if artist.is_empty() {
        format!("/api/search?track_name={}", url_encode(song))
    } else {
        format!(
            "/api/get?track_name={}&artist_name={}",
            url_encode(song),
            url_encode(artist)
        )
    };
    if !artist.is_empty() {
        if !album.is_empty() {
            path.push_str(&format!("&album_name={}", url_encode(album)));
        }
        if dur_sec > 5.0 && dur_sec < 3600.0 {
            path.push_str(&format!("&duration={}", dur_sec.round() as u32));
        }
    }

    let mut synced = Vec::new();
    let mut syls = Vec::new();
    let mut plain = Vec::new();
    let mut exact_dur_mismatch = false;

    if let Some(bytes) = https_get("lrclib.net", &path, 5000) {
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            let entry = if let Some(arr) = val.as_array() {
                arr.iter()
                    .max_by(|a, b| {
                        score_lrclib_candidate(a, dur_sec, &artist_low, &album_low)
                            .partial_cmp(&score_lrclib_candidate(b, dur_sec, &artist_low, &album_low))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .cloned()
            } else {
                Some(val)
            };
            if let Some(e) = entry {
                if dur_sec > 5.0 {
                    if let Some(d) = e.get("duration").and_then(|x| x.as_f64()) {
                        if (d as f32 - dur_sec).abs() > 6.0 {
                            exact_dur_mismatch = true;
                        }
                    }
                }
                let synced_raw = e.get("syncedLyrics").and_then(|x| x.as_str()).unwrap_or("");
                let plain_raw = e.get("plainLyrics").and_then(|x| x.as_str()).unwrap_or("");
                let (s, sy) = parse_synced_auto(synced_raw);
                synced = s;
                syls = sy;
                plain = plain_raw
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
        }
    }

    if synced.is_empty() || exact_dur_mismatch {
        let spath = format!("/api/search?q={}", url_encode(&format!("{song} {artist}")));
        if let Some(sb) = https_get("lrclib.net", &spath, 5000) {
            if let Ok(sv) = serde_json::from_slice::<serde_json::Value>(&sb) {
                if let Some(arr) = sv.as_array() {
                    if let Some(best) = arr.iter().max_by(|a, b| {
                        score_lrclib_candidate(a, dur_sec, &artist_low, &album_low)
                            .partial_cmp(&score_lrclib_candidate(b, dur_sec, &artist_low, &album_low))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    }) {
                        let (s2, sy2) = parse_synced_auto(
                            best.get("syncedLyrics").and_then(|x| x.as_str()).unwrap_or(""),
                        );
                        let p2: Vec<String> = best
                            .get("plainLyrics")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .lines()
                            .map(|l| l.trim().to_string())
                            .filter(|l| !l.is_empty())
                            .collect();
                        if !s2.is_empty() {
                            return Some((s2, sy2, if p2.is_empty() { plain } else { p2 }));
                        }
                        if plain.is_empty() && !p2.is_empty() {
                            return Some((synced, syls, p2));
                        }
                    }
                }
            }
        }
        if synced.is_empty() && plain.is_empty() {
            return None;
        }
    }

    Some((synced, syls, plain))
}

fn utf8_byte_to_u16_idx(s: &str, byte_idx: usize) -> u32 {
    let clamped = byte_idx.min(s.len());
    s[..clamped].encode_utf16().count() as u32
}

fn parse_mm_ss(tag: &str) -> Option<f32> {
    let (m_str, s_str) = tag.split_once(':')?;
    let m: f32 = m_str.trim().parse().ok()?;
    let s: f32 = s_str.trim().parse().ok()?;
    if m < 0.0 || s < 0.0 {
        return None;
    }
    Some(m * 60.0 + s)
}

fn trim_span_bounds(s: &str, start: usize, end: usize) -> (usize, usize) {
    let sub = &s[start..end];
    let lead = sub.len() - sub.trim_start().len();
    let trail = sub.len() - sub.trim_end().len();
    let b0 = (start + lead).min(end);
    let b1 = end.saturating_sub(trail).max(b0);
    (b0, b1)
}

/// Estimate spoken/sung syllable weight for a word (vowel-group count + punctuation pause).
fn estimate_word_syllable_weight(word: &str) -> f32 {
    let mut vowels = 0u32;
    let mut prev_vowel = false;
    let mut alpha_count = 0u32;
    for ch in word.chars() {
        let low = ch.to_ascii_lowercase();
        if ch.is_alphabetic() {
            alpha_count += 1;
            let is_v = matches!(
                low,
                'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'á' | 'é' | 'í' | 'ó' | 'ú' | 'à' | 'è' | 'ù'
            );
            if is_v && !prev_vowel {
                vowels += 1;
            }
            prev_vowel = is_v;
        } else {
            prev_vowel = false;
        }
    }
    // Silent trailing 'e' heuristic for English words > 3 letters
    let trim_punc = word.trim_end_matches(|c: char| !c.is_alphabetic());
    if vowels > 1 && alpha_count > 3 && trim_punc.ends_with(['e', 'E']) && !trim_punc.ends_with("le") {
        vowels -= 1;
    }
    let syl = vowels.max(1) as f32;
    let pause = if word.ends_with([',', ';', '—', '-']) {
        0.55
    } else if word.ends_with(['.', '!', '?']) {
        0.85
    } else {
        0.0
    };
    syl + 0.35 + pause
}

fn synthesize_word_spans(text: &str, start_sec: f32, end_sec: f32) -> Vec<SyllableSpan> {
    let mut words: Vec<(usize, usize, f32)> = Vec::new();
    let mut in_word = false;
    let mut w_start = 0usize;

    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                let weight = estimate_word_syllable_weight(&text[w_start..idx]);
                words.push((w_start, idx, weight));
                in_word = false;
            }
        } else if !in_word {
            w_start = idx;
            in_word = true;
        }
    }
    if in_word {
        let weight = estimate_word_syllable_weight(&text[w_start..]);
        words.push((w_start, text.len(), weight));
    }
    if words.is_empty() {
        return Vec::new();
    }

    let total_w: f32 = words.iter().map(|w| w.2).sum();
    let total_dur = (end_sec - start_sec).max(0.4);
    let mut cursor = start_sec;
    let mut out = Vec::with_capacity(words.len());
    for (b0, b1, weight) in words {
        let dur = total_dur * (weight / total_w);
        out.push(SyllableSpan {
            start_sec: cursor,
            end_sec: cursor + dur,
            u16_start: utf8_byte_to_u16_idx(text, b0),
            u16_end: utf8_byte_to_u16_idx(text, b1),
        });
        cursor += dur;
    }
    out
}

/// Persistent per-track sync offsets stored at `%APPDATA%\NotchFly\lyrics_offsets.json`.
#[derive(Default)]
pub struct LyricsOffsetStore {
    map: HashMap<String, f32>,
}

impl LyricsOffsetStore {
    fn path() -> PathBuf {
        prefs::data_dir().join("lyrics_offsets.json")
    }

    pub fn load() -> Self {
        let p = Self::path();
        let map = std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<HashMap<String, f32>>(&s).ok())
            .unwrap_or_default();
        Self { map }
    }

    pub fn get(&self, key: &str) -> Option<f32> {
        self.map.get(key).copied()
    }

    pub fn set(&mut self, key: &str, offset: f32) {
        if key.is_empty() {
            return;
        }
        let rounded = (offset * 10.0).round() / 10.0;
        if rounded.abs() < 0.02 {
            self.map.remove(key);
        } else {
            if self.map.len() >= 500 && !self.map.contains_key(key) {
                if let Some(first) = self.map.keys().next().cloned() {
                    self.map.remove(&first);
                }
            }
            self.map.insert(key.to_string(), rounded.clamp(-10.0, 10.0));
        }
        self.save();
    }

    pub fn remove(&mut self, key: &str) {
        if self.map.remove(key).is_some() {
            self.save();
        }
    }

    fn save(&self) {
        let p = Self::path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.map) {
            let _ = std::fs::write(&p, json);
        }
    }
}

fn parse_inline_lrc_syllables(
    body: &str,
    line_start: f32,
    offset_shift_sec: f32,
) -> (String, Vec<(f32, usize, usize)>) {
    let mut clean = String::with_capacity(body.len());
    let mut spans: Vec<(f32, usize, usize)> = Vec::new();
    let mut found_inline_ts = false;

    let mut rest = body;
    let mut cur_ts = line_start;
    let mut cur_start_byte = 0usize;
    let mut has_pending = false;

    while let Some(lt) = rest.find('<') {
        let before = &rest[..lt];
        if !before.is_empty() {
            if !has_pending && found_inline_ts {
                cur_start_byte = clean.len();
                has_pending = true;
            }
            clean.push_str(before);
        }

        if let Some(gt_rel) = rest[lt..].find('>') {
            let tag = rest[lt + 1..lt + gt_rel].trim();
            if let Some(ts_raw) = parse_mm_ss(tag) {
                let ts = (ts_raw - offset_shift_sec).max(0.0);
                if has_pending && clean.len() > cur_start_byte {
                    let (b0, b1) = trim_span_bounds(&clean, cur_start_byte, clean.len());
                    if b1 > b0 {
                        spans.push((cur_ts, b0, b1));
                    }
                } else if !found_inline_ts && !clean.trim().is_empty() {
                    let (b0, b1) = trim_span_bounds(&clean, 0, clean.len());
                    if b1 > b0 {
                        spans.push((line_start, b0, b1));
                    }
                }
                found_inline_ts = true;
                cur_ts = ts;
                cur_start_byte = clean.len();
                has_pending = true;
            } else {
                clean.push_str(&rest[lt..=lt + gt_rel]);
            }
            rest = &rest[lt + gt_rel + 1..];
        } else {
            clean.push_str(&rest[lt..]);
            rest = "";
        }
    }

    if !rest.is_empty() {
        clean.push_str(rest);
    }
    if found_inline_ts && has_pending && clean.len() > cur_start_byte {
        let (b0, b1) = trim_span_bounds(&clean, cur_start_byte, clean.len());
        if b1 > b0 {
            spans.push((cur_ts, b0, b1));
        }
    }

    let lead_trim = clean.len() - clean.trim_start().len();
    let trimmed = clean.trim().to_string();
    if lead_trim > 0 {
        for (_, b0, b1) in &mut spans {
            *b0 = b0.saturating_sub(lead_trim).min(trimmed.len());
            *b1 = b1.saturating_sub(lead_trim).min(trimmed.len());
        }
    } else {
        for (_, b0, b1) in &mut spans {
            *b1 = (*b1).min(trimmed.len());
            *b0 = (*b0).min(*b1);
        }
    }
    spans.retain(|(_, b0, b1)| b1 > b0);
    (trimmed, if found_inline_ts { spans } else { Vec::new() })
}

/// Auto-detect Enhanced LRC / Standard LRC (with optional TTML) and return `(lines, syllables)`.
pub fn parse_synced_auto(raw: &str) -> (Vec<(f32, String)>, Vec<Vec<SyllableSpan>>) {
    let mut raw_entries: Vec<(f32, String)> = Vec::new();
    let mut offset_ms: f32 = 0.0;

    for line in raw.lines() {
        let mut rest = line.trim();
        if !rest.starts_with('[') {
            continue;
        }

        let mut timestamps: Vec<f32> = Vec::new();
        let mut is_meta = false;

        while rest.starts_with('[') {
            if let Some(close) = rest.find(']') {
                let tag = rest[1..close].trim();
                let next = &rest[close + 1..];
                if let Some((k, v)) = tag.split_once(':') {
                    let key_low = k.trim().to_ascii_lowercase();
                    if key_low == "offset" {
                        if let Ok(ms) = v.trim().parse::<f32>() {
                            offset_ms = ms;
                        }
                        is_meta = true;
                        rest = next;
                        break;
                    }
                    if let Some(ts) = parse_mm_ss(tag) {
                        timestamps.push(ts);
                        rest = next;
                        continue;
                    }
                    if timestamps.is_empty() {
                        is_meta = true;
                        rest = next;
                        break;
                    }
                }
                break;
            } else {
                break;
            }
        }

        if is_meta || timestamps.is_empty() {
            continue;
        }
        let body = rest.trim();
        if body.is_empty() {
            continue;
        }
        for ts in timestamps {
            raw_entries.push((ts, body.to_string()));
        }
    }

    let shift = offset_ms / 1000.0;
    for (t, _) in &mut raw_entries {
        *t = (*t - shift).max(0.0);
    }
    raw_entries.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut lines = Vec::with_capacity(raw_entries.len());
    let mut all_syls = Vec::with_capacity(raw_entries.len());

    for i in 0..raw_entries.len() {
        let (line_start, ref body) = raw_entries[i];
        let next_start = raw_entries
            .get(i + 1)
            .map(|(t, _)| *t)
            .unwrap_or(line_start + 4.5);

        let (text, inline) = parse_inline_lrc_syllables(body, line_start, shift);
        if text.is_empty() {
            continue;
        }

        let spans = if !inline.is_empty() {
            let mut out = Vec::with_capacity(inline.len());
            for s_idx in 0..inline.len() {
                let (s_start, b0, b1) = inline[s_idx];
                let s_end = if s_idx + 1 < inline.len() {
                    inline[s_idx + 1].0.max(s_start + 0.06)
                } else {
                    let chars = text[b0..b1].chars().count().max(1) as f32;
                    let est = (0.28 + chars * 0.085).clamp(0.28, 1.8);
                    next_start.min(s_start + est).max(s_start + 0.14)
                };
                out.push(SyllableSpan {
                    start_sec: s_start,
                    end_sec: s_end,
                    u16_start: utf8_byte_to_u16_idx(&text, b0),
                    u16_end: utf8_byte_to_u16_idx(&text, b1),
                });
            }
            out
        } else {
            let words = text.split_whitespace().count().max(1) as f32;
            let gap = (next_start - line_start).max(0.6);
            let natural = (words * 0.42 + 0.35).clamp(1.0, 5.8).min((gap - 0.08).max(0.5));
            synthesize_word_spans(&text, line_start, line_start + natural)
        };

        lines.push((line_start, text));
        all_syls.push(spans);
    }

    (lines, all_syls)
}

fn parse_lrc(raw: &str) -> Vec<(f32, String)> {
    parse_synced_auto(raw).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lrc_supports_multi_timestamps_and_sorts() {
        let raw = "\
[ti:Test Song]
[ar:Test Artist]
[00:45.00][00:12.50]Chorus line
[00:20.00]Second line
[00:30.00]   
";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 3);
        assert!((lines[0].0 - 12.5).abs() < 0.001);
        assert_eq!(lines[0].1, "Chorus line");
        assert!((lines[1].0 - 20.0).abs() < 0.001);
        assert_eq!(lines[1].1, "Second line");
        assert!((lines[2].0 - 45.0).abs() < 0.001);
        assert_eq!(lines[2].1, "Chorus line");
    }

    #[test]
    fn parse_enhanced_lrc_extracts_syllable_spans_and_applies_offset() {
        let raw = "\
[al:Album Name]
[offset:500]
[00:10.00]<00:10.00>Hello <00:10.50>world <00:11.00>today
[00:15.25]Keep <not-a-tag> here
";
        let (lines, syls) = parse_synced_auto(raw);
        assert_eq!(lines.len(), 2);
        assert!((lines[0].0 - 9.5).abs() < 0.001);
        assert_eq!(lines[0].1, "Hello world today");
        assert_eq!(syls[0].len(), 3);
        assert_eq!((syls[0][1].u16_start, syls[0][1].u16_end), (6, 11)); // "world"
        assert!((lines[1].0 - 14.75).abs() < 0.001);
        assert_eq!(lines[1].1, "Keep <not-a-tag> here");
    }

    #[test]
    fn synced_lyrics_active_index_and_syllable_sweep_progress_cleanly() {
        let (lines, syllables) = parse_synced_auto(
            "[00:05.00]<00:05.00>Feel <00:05.60>the <00:06.00>rush\n[00:10.00]Line 1\n",
        );
        let s = SyncedLyrics {
            key: "a — b".into(),
            loading: false,
            lines,
            syllables,
            plain: vec![],
        };
        assert_eq!(s.active_index(5.2), Some(0));
        let (u0, u1, prog) = s.active_syllable_at(0, 5.25).expect("active syllable");
        assert_eq!((u0, u1), (0, 4)); // "Feel"
        assert!(prog > 0.4 && prog < 0.7);
        assert_eq!(s.active_index(9.95), Some(1));
        assert_eq!(SyncedLyrics::default().active_index(5.0), None);
    }
}
