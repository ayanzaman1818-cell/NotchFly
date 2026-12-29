//! Word- and syllable-synced lyrics parser + async LRCLIB fetcher.
//!
//! Supports:
//! - Enhanced LRC (`.lrc`) with inline `<mm:ss.xx>` syllable/word timestamps, multi-timestamps, `[offset:ms]`
//! - TTML (`.ttml` / Apple Music timed text) `<p begin="..." end="..."><span begin="..." end="...">...</span></p>`
//! - Standard line-level LRC with automatic proportional word-span synthesis so every track animates smoothly
//! - Zero-dependency native Windows WinHTTP fetcher for `lrclib.net`

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Clone, Debug, PartialEq)]
pub struct SyllableSpan {
    pub start_sec: f32,
    pub end_sec: f32,
    /// Exact UTF-8 byte range inside `LyricLine::text`.
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub start_sec: f32,
    pub end_sec: f32,
    pub text: String,
    pub syllables: Vec<SyllableSpan>,
}

#[derive(Clone, Debug, Default)]
pub struct LyricTrack {
    pub key: String,
    pub loading: bool,
    pub lines: Vec<LyricLine>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveLyricSnapshot {
    pub line_text: String,
    pub active_byte_start: usize,
    pub active_byte_end: usize,
    pub progress: f32,
    pub is_active: bool,
}

impl LyricTrack {
    /// Resolve the active lyric line + syllable byte range + sweep progress [0..1] at `pos_sec`.
    pub fn sample_at(&self, pos_sec: f32) -> Option<ActiveLyricSnapshot> {
        if self.lines.is_empty() {
            return None;
        }

        // Slight +0.06s visual lead so syllable sweep feels locked to vocal onset.
        let t = (pos_sec + 0.06).max(0.0);

        // Find the last line whose start_sec <= t
        let mut active_idx: Option<usize> = None;
        for (i, line) in self.lines.iter().enumerate() {
            if line.start_sec <= t {
                active_idx = Some(i);
            } else {
                break;
            }
        }

        let idx = active_idx?;
        let line = &self.lines[idx];

        // If we've passed the line's explicit end + small tail (instrumental gap), treat as inactive
        if line.end_sec > line.start_sec && t > line.end_sec + 0.45 {
            return None;
        }

        if line.syllables.is_empty() {
            let dur = (line.end_sec - line.start_sec).max(0.5);
            let progress = ((t - line.start_sec) / dur).clamp(0.0, 1.0);
            return Some(ActiveLyricSnapshot {
                line_text: line.text.clone(),
                active_byte_start: 0,
                active_byte_end: line.text.len(),
                progress,
                is_active: true,
            });
        }

        // Locate active syllable span inside the line
        let mut syl_idx = 0usize;
        for (i, syl) in line.syllables.iter().enumerate() {
            if syl.start_sec <= t {
                syl_idx = i;
            } else {
                break;
            }
        }
        let syl = &line.syllables[syl_idx];
        let dur = (syl.end_sec - syl.start_sec).max(0.08);
        let progress = ((t - syl.start_sec) / dur).clamp(0.0, 1.0);

        // Guarantee UTF-8 char boundary safety
        let b_start = clamp_utf8_boundary(&line.text, syl.byte_start);
        let b_end = clamp_utf8_boundary(&line.text, syl.byte_end).max(b_start);

        Some(ActiveLyricSnapshot {
            line_text: line.text.clone(),
            active_byte_start: b_start,
            active_byte_end: b_end,
            progress,
            is_active: true,
        })
    }
}

fn clamp_utf8_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Auto-detect and parse either TTML (`<tt` / `<p begin=`) or Enhanced/Standard LRC.
pub fn parse_lyrics_auto(raw: &str) -> Vec<LyricLine> {
    let trimmed = raw.trim_start();
    if trimmed.starts_with('<') && (trimmed.contains("<tt") || trimmed.contains("<p ")) {
        let ttml = parse_ttml(trimmed);
        if !ttml.is_empty() {
            return ttml;
        }
    }
    parse_enhanced_lrc(raw)
}

/// Parse Enhanced LRC (`[00:12.00]<00:12.00>Hel<00:12.30>lo <00:12.60>world`) and Standard LRC.
pub fn parse_enhanced_lrc(raw: &str) -> Vec<LyricLine> {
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
    for (ts, _) in &mut raw_entries {
        *ts = (*ts - shift).max(0.0);
    }
    raw_entries.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut lines: Vec<LyricLine> = Vec::with_capacity(raw_entries.len());
    for i in 0..raw_entries.len() {
        let (line_start, ref body) = raw_entries[i];
        let next_start = raw_entries
            .get(i + 1)
            .map(|(t, _)| *t)
            .unwrap_or(line_start + 4.5);
        // Cap synthetic line end so long instrumental breaks still trigger auto-collapse
        let default_end = next_start.min(line_start + 7.5).max(line_start + 0.6);

        let (text, mut syllables) = parse_inline_lrc_syllables(body, line_start, shift);
        if text.is_empty() {
            continue;
        }

        let line_end = if !syllables.is_empty() {
            // Fill each syllable's end_sec from the next syllable's start_sec
            for s_idx in 0..syllables.len() {
                let s_start = syllables[s_idx].start_sec;
                let s_end = if s_idx + 1 < syllables.len() {
                    syllables[s_idx + 1].start_sec.max(s_start + 0.06)
                } else {
                    // Last syllable: cap cleanly based on character length (or next line)
                    let chars = text[syllables[s_idx].byte_start..syllables[s_idx].byte_end]
                        .chars()
                        .count()
                        .max(1) as f32;
                    let est = (0.28 + chars * 0.085).clamp(0.28, 1.8);
                    next_start.min(s_start + est).max(s_start + 0.14)
                };
                syllables[s_idx].end_sec = s_end;
            }
            syllables.last().map(|s| s.end_sec).unwrap_or(default_end)
        } else {
            // Standard line-level LRC: synthesize proportional word spans across the active phrase
            let phrase_dur = estimate_spoken_line_duration(&text, (next_start - line_start).max(0.6));
            let end_sec = line_start + phrase_dur;
            syllables = synthesize_word_spans(&text, line_start, end_sec);
            end_sec
        };

        lines.push(LyricLine {
            start_sec: line_start,
            end_sec: line_end,
            text,
            syllables,
        });
    }

    lines
}

fn parse_inline_lrc_syllables(
    body: &str,
    line_start: f32,
    offset_shift_sec: f32,
) -> (String, Vec<SyllableSpan>) {
    let mut clean = String::with_capacity(body.len());
    let mut spans: Vec<SyllableSpan> = Vec::new();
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
                        spans.push(SyllableSpan {
                            start_sec: cur_ts,
                            end_sec: ts.max(cur_ts + 0.06),
                            byte_start: b0,
                            byte_end: b1,
                        });
                    }
                } else if !found_inline_ts && !clean.trim().is_empty() {
                    let (b0, b1) = trim_span_bounds(&clean, 0, clean.len());
                    if b1 > b0 {
                        spans.push(SyllableSpan {
                            start_sec: line_start,
                            end_sec: ts.max(line_start + 0.06),
                            byte_start: b0,
                            byte_end: b1,
                        });
                    }
                }
                found_inline_ts = true;
                cur_ts = ts;
                cur_start_byte = clean.len();
                has_pending = true;
            } else {
                // Not a timestamp tag — preserve literal text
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
            spans.push(SyllableSpan {
                start_sec: cur_ts,
                end_sec: cur_ts + 0.45,
                byte_start: b0,
                byte_end: b1,
            });
        }
    }

    // Trim leading/trailing whitespace on clean text and adjust byte offsets accordingly
    let lead_trim = clean.len() - clean.trim_start().len();
    let trimmed = clean.trim().to_string();
    if lead_trim > 0 {
        for sp in &mut spans {
            sp.byte_start = sp.byte_start.saturating_sub(lead_trim).min(trimmed.len());
            sp.byte_end = sp.byte_end.saturating_sub(lead_trim).min(trimmed.len());
        }
    } else {
        for sp in &mut spans {
            sp.byte_end = sp.byte_end.min(trimmed.len());
            sp.byte_start = sp.byte_start.min(sp.byte_end);
        }
    }
    spans.retain(|s| s.byte_end > s.byte_start);

    (trimmed, if found_inline_ts { spans } else { Vec::new() })
}

fn trim_span_bounds(s: &str, start: usize, end: usize) -> (usize, usize) {
    let sub = &s[start..end];
    let lead = sub.len() - sub.trim_start().len();
    let trail = sub.len() - sub.trim_end().len();
    let b0 = (start + lead).min(end);
    let b1 = end.saturating_sub(trail).max(b0);
    (b0, b1)
}

fn estimate_spoken_line_duration(text: &str, gap_to_next: f32) -> f32 {
    let words = text.split_whitespace().count().max(1) as f32;
    let natural = (words * 0.42 + 0.35).clamp(1.0, 5.8);
    // Leave a tiny breathing gap before the next line, never exceeding gap_to_next
    natural.min((gap_to_next - 0.08).max(0.5))
}

/// Synthesize smooth proportional word spans when only line-level timestamps are available.
fn synthesize_word_spans(text: &str, start_sec: f32, end_sec: f32) -> Vec<SyllableSpan> {
    let mut words: Vec<(usize, usize, f32)> = Vec::new();
    let mut in_word = false;
    let mut w_start = 0usize;

    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                let weight = (text[w_start..idx].chars().count() as f32).max(1.0) + 0.8;
                words.push((w_start, idx, weight));
                in_word = false;
            }
        } else if !in_word {
            w_start = idx;
            in_word = true;
        }
    }
    if in_word {
        let weight = (text[w_start..].chars().count() as f32).max(1.0) + 0.8;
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
            byte_start: b0,
            byte_end: b1,
        });
        cursor += dur;
    }
    out
}

/// Parse TTML (`<p begin="..." end="..."><span begin="..." end="...">word</span></p>`).
pub fn parse_ttml(xml: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let mut pos = 0usize;
    let bytes = xml.as_bytes();

    while pos < bytes.len() {
        let Some(p_rel) = xml[pos..].find("<p") else {
            break;
        };
        let p_start = pos + p_rel;
        // Verify tag boundary (`<p ` or `<p>`)
        let after_p = xml.as_bytes().get(p_start + 2).copied().unwrap_or(b' ');
        if !after_p.is_ascii_whitespace() && after_p != b'>' {
            pos = p_start + 2;
            continue;
        }
        let Some(open_end_rel) = xml[p_start..].find('>') else {
            break;
        };
        let open_end = p_start + open_end_rel;
        let p_tag = &xml[p_start..=open_end];

        let Some(close_rel) = xml[open_end + 1..].find("</p>") else {
            break;
        };
        let close_start = open_end + 1 + close_rel;
        let inner = &xml[open_end + 1..close_start];
        pos = close_start + 4;

        let p_begin = extract_xml_attr(p_tag, "begin").and_then(|v| parse_ttml_time(&v));
        let p_end = extract_xml_attr(p_tag, "end").and_then(|v| parse_ttml_time(&v));

        // Parse nested <span begin="..." end="...">syllable</span> elements
        let mut clean = String::new();
        let mut syllables: Vec<SyllableSpan> = Vec::new();
        let mut cur = 0usize;
        let mut has_spans = false;

        while cur < inner.len() {
            if let Some(sp_rel) = inner[cur..].find("<span") {
                let sp_start = cur + sp_rel;
                // Intervening whitespace/text between spans
                let between = unescape_xml(&inner[cur..sp_start]);
                if !between.is_empty() {
                    if !clean.is_empty() && between.chars().all(|c| c.is_whitespace()) {
                        if !clean.ends_with(' ') {
                            clean.push(' ');
                        }
                    } else {
                        clean.push_str(&between);
                    }
                }

                let Some(sp_gt_rel) = inner[sp_start..].find('>') else {
                    break;
                };
                let sp_gt = sp_start + sp_gt_rel;
                let sp_tag = &inner[sp_start..=sp_gt];

                let Some(sp_close_rel) = inner[sp_gt + 1..].find("</span>") else {
                    break;
                };
                let sp_close = sp_gt + 1 + sp_close_rel;
                let sp_text = unescape_xml(&inner[sp_gt + 1..sp_close]);

                if let Some(sb) = extract_xml_attr(sp_tag, "begin").and_then(|v| parse_ttml_time(&v))
                {
                    let se = extract_xml_attr(sp_tag, "end")
                        .and_then(|v| parse_ttml_time(&v))
                        .unwrap_or(sb + 0.35);
                    if !sp_text.is_empty() {
                        has_spans = true;
                        let b0 = clean.len();
                        clean.push_str(&sp_text);
                        let b1 = clean.len();
                        let (tb0, tb1) = trim_span_bounds(&clean, b0, b1);
                        if tb1 > tb0 {
                            syllables.push(SyllableSpan {
                                start_sec: sb,
                                end_sec: se.max(sb + 0.06),
                                byte_start: tb0,
                                byte_end: tb1,
                            });
                        }
                    }
                } else {
                    clean.push_str(&sp_text);
                }

                cur = sp_close + 7;
            } else {
                let tail = unescape_xml(&inner[cur..]);
                clean.push_str(&tail);
                break;
            }
        }

        let lead_trim = clean.len() - clean.trim_start().len();
        let text = clean.trim().to_string();
        if text.is_empty() {
            continue;
        }
        if lead_trim > 0 {
            for sp in &mut syllables {
                sp.byte_start = sp.byte_start.saturating_sub(lead_trim).min(text.len());
                sp.byte_end = sp.byte_end.saturating_sub(lead_trim).min(text.len());
            }
        } else {
            for sp in &mut syllables {
                sp.byte_end = sp.byte_end.min(text.len());
                sp.byte_start = sp.byte_start.min(sp.byte_end);
            }
        }
        syllables.retain(|s| s.byte_end > s.byte_start);

        let start_sec = p_begin
            .or_else(|| syllables.first().map(|s| s.start_sec))
            .unwrap_or(0.0);
        let end_sec = p_end
            .or_else(|| syllables.last().map(|s| s.end_sec))
            .unwrap_or(start_sec + 3.0);

        if !has_spans {
            syllables = synthesize_word_spans(&text, start_sec, end_sec);
        }

        lines.push(LyricLine {
            start_sec,
            end_sec: end_sec.max(start_sec + 0.2),
            text,
            syllables,
        });
    }

    lines.sort_by(|a, b| {
        a.start_sec
            .partial_cmp(&b.start_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    lines
}

fn extract_xml_attr(tag: &str, attr: &str) -> Option<String> {
    let needle_dq = format!("{attr}=\"");
    if let Some(i) = tag.find(&needle_dq) {
        let rest = &tag[i + needle_dq.len()..];
        if let Some(end) = rest.find('"') {
            return Some(rest[..end].to_string());
        }
    }
    let needle_sq = format!("{attr}='");
    if let Some(i) = tag.find(&needle_sq) {
        let rest = &tag[i + needle_sq.len()..];
        if let Some(end) = rest.find('\'') {
            return Some(rest[..end].to_string());
        }
    }
    None
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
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

/// Parse TTML timestamps: `HH:MM:SS.mmm`, `MM:SS.mmm`, `12.34s`, `1234ms`, or raw seconds.
pub fn parse_ttml_time(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if let Some(ms) = s.strip_suffix("ms") {
        return ms.trim().parse::<f32>().ok().map(|v| v / 1000.0);
    }
    if let Some(sec) = s.strip_suffix('s') {
        return sec.trim().parse::<f32>().ok();
    }
    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        3 => {
            let h: f32 = parts[0].parse().ok()?;
            let m: f32 = parts[1].parse().ok()?;
            let sec: f32 = parts[2].parse().ok()?;
            Some(h * 3600.0 + m * 60.0 + sec)
        }
        2 => {
            let m: f32 = parts[0].parse().ok()?;
            let sec: f32 = parts[1].parse().ok()?;
            Some(m * 60.0 + sec)
        }
        1 => parts[0].parse::<f32>().ok(),
        _ => None,
    }
}

/// Background lyrics store that fetches synced lyrics asynchronously from LRCLIB on track changes.
pub struct LyricsStore {
    state: Arc<Mutex<LyricTrack>>,
    last_requested: String,
    pinned_manual: bool,
}

impl LyricsStore {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(LyricTrack::default())),
            last_requested: String::new(),
            pinned_manual: false,
        }
    }

    /// Load lyrics directly from an `.lrc` or `.ttml` string (useful for local files & demo mode).
    pub fn set_manual_lyrics(&mut self, key: &str, raw: &str) {
        let lines = parse_lyrics_auto(raw);
        self.pinned_manual = true;
        self.last_requested = key.to_string();
        if let Ok(mut g) = self.state.lock() {
            *g = LyricTrack {
                key: key.to_string(),
                loading: false,
                lines,
            };
        }
    }

    pub fn update_track(&mut self, song: &str, artist: &str) {
        if self.pinned_manual {
            return;
        }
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
            *g = LyricTrack {
                key: key.clone(),
                loading: true,
                lines: Vec::new(),
            };
        }

        let bg = Arc::clone(&self.state);
        let song_clean = clean_track_title(s);
        let artist_owned = a.to_string();
        thread::Builder::new()
            .name("notch-lyrics-fetch".to_string())
            .spawn(move || {
                let lines = fetch_lrclib(&song_clean, &artist_owned).unwrap_or_default();
                if let Ok(mut g) = bg.lock() {
                    if g.key == key {
                        g.loading = false;
                        g.lines = lines;
                    }
                }
            })
            .ok();
    }

    pub fn snapshot(&self) -> LyricTrack {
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

fn fetch_lrclib(song: &str, artist: &str) -> Option<Vec<LyricLine>> {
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
    let parsed = parse_lyrics_auto(synced_raw);
    if !parsed.is_empty() {
        return Some(parsed);
    }

    // Fallback query search
    let spath = format!("/api/search?q={}", url_encode(&format!("{song} {artist}")));
    let sb = https_get("lrclib.net", &spath, 5000)?;
    let sv: serde_json::Value = serde_json::from_slice(&sb).ok()?;
    let best = sv.as_array()?.iter().find(|e| {
        e.get("syncedLyrics")
            .and_then(|x| x.as_str())
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    })?;
    let s2 = best
        .get("syncedLyrics")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let parsed2 = parse_lyrics_auto(s2);
    if parsed2.is_empty() {
        None
    } else {
        Some(parsed2)
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Minimal native WinHTTP HTTPS GET (zero OpenSSL / curl / reqwest bloat)
// ---------------------------------------------------------------------------

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        psz_agent: *const u16,
        dw_access_type: u32,
        psz_proxy: *const u16,
        psz_proxy_bypass: *const u16,
        dw_flags: u32,
    ) -> *mut c_void;
    fn WinHttpSetTimeouts(
        h_internet: *mut c_void,
        n_resolve: i32,
        n_connect: i32,
        n_send: i32,
        n_receive: i32,
    ) -> i32;
    fn WinHttpConnect(
        h_session: *mut c_void,
        pswz_server_name: *const u16,
        n_server_port: u16,
        dw_reserved: u32,
    ) -> *mut c_void;
    fn WinHttpOpenRequest(
        h_connect: *mut c_void,
        pwsz_verb: *const u16,
        pwsz_object_name: *const u16,
        pwsz_version: *const u16,
        pwsz_referrer: *const u16,
        ppwsz_accept_types: *const *const u16,
        dw_flags: u32,
    ) -> *mut c_void;
    fn WinHttpSendRequest(
        h_request: *mut c_void,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        lp_optional: *const c_void,
        dw_optional_length: u32,
        dw_total_length: u32,
        dw_context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(h_request: *mut c_void, lp_reserved: *mut c_void) -> i32;
    fn WinHttpQueryDataAvailable(h_request: *mut c_void, lpdw_number_of_bytes: *mut u32) -> i32;
    fn WinHttpReadData(
        h_request: *mut c_void,
        lp_buffer: *mut c_void,
        dw_number_of_bytes_to_read: u32,
        lpdw_number_of_bytes_read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(h_internet: *mut c_void) -> i32;
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn https_get(host: &str, path: &str, timeout_ms: i32) -> Option<Vec<u8>> {
    unsafe {
        let agent = to_wide("NotchFly-InflectionLyrics/0.1");
        let h_session = WinHttpOpen(agent.as_ptr(), 0, null(), null(), 0);
        if h_session.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(h_session, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let host_w = to_wide(host);
        let h_conn = WinHttpConnect(h_session, host_w.as_ptr(), 443, 0);
        if h_conn.is_null() {
            WinHttpCloseHandle(h_session);
            return None;
        }

        let verb_w = to_wide("GET");
        let path_w = to_wide(path);
        // WINHTTP_FLAG_SECURE = 0x00800000
        let h_req = WinHttpOpenRequest(
            h_conn,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            0x0080_0000,
        );
        if h_req.is_null() {
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_session);
            return None;
        }

        let ok_send = WinHttpSendRequest(h_req, null(), 0, null(), 0, 0, 0) != 0;
        let ok_recv = ok_send && WinHttpReceiveResponse(h_req, null_mut()) != 0;

        let mut out = Vec::new();
        if ok_recv {
            loop {
                let mut avail: u32 = 0;
                if WinHttpQueryDataAvailable(h_req, &mut avail) == 0 || avail == 0 {
                    break;
                }
                let to_read = avail.min(65536);
                let mut chunk = vec![0u8; to_read as usize];
                let mut read: u32 = 0;
                if WinHttpReadData(h_req, chunk.as_mut_ptr() as *mut c_void, to_read, &mut read)
                    == 0
                    || read == 0
                {
                    break;
                }
                out.extend_from_slice(&chunk[..read as usize]);
                if out.len() > 2 * 1024 * 1024 {
                    break;
                }
            }
        }

        WinHttpCloseHandle(h_req);
        WinHttpCloseHandle(h_conn);
        WinHttpCloseHandle(h_session);

        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_enhanced_lrc_syllable_byte_ranges_and_offset() {
        let raw = "\
[ti:Midnight Run]
[offset:200]
[00:10.20]<00:10.20>Feel <00:10.70>the <00:11.00>sky <00:11.60>ig<00:11.90>nite
";
        let lines = parse_enhanced_lrc(raw);
        assert_eq!(lines.len(), 1);
        let l = &lines[0];
        assert_eq!(l.text, "Feel the sky ignite");
        assert!((l.start_sec - 10.0).abs() < 0.01);
        assert_eq!(l.syllables.len(), 5);
        assert_eq!(&l.text[l.syllables[0].byte_start..l.syllables[0].byte_end], "Feel");
        assert_eq!(&l.text[l.syllables[3].byte_start..l.syllables[3].byte_end], "ig");
        assert_eq!(&l.text[l.syllables[4].byte_start..l.syllables[4].byte_end], "nite");

        let track = LyricTrack {
            key: "test".into(),
            loading: false,
            lines,
        };
        let snap = track.sample_at(11.45).expect("active syllable");
        assert_eq!(&snap.line_text[snap.active_byte_start..snap.active_byte_end], "ig");
        assert!(snap.progress > 0.0 && snap.progress <= 1.0);
    }

    #[test]
    fn parses_ttml_word_synced_spans() {
        let xml = r#"
<tt xmlns="http://www.w3.org/ns/ttml">
  <body>
    <div>
      <p begin="00:00:05.000" end="00:00:07.500">
        <span begin="00:00:05.000" end="00:00:05.600">Rise</span>
        <span begin="00:00:05.600" end="00:00:06.200">up</span>
        <span begin="00:00:06.200" end="00:00:07.500">high &amp; free</span>
      </p>
    </div>
  </body>
</tt>
"#;
        let lines = parse_lyrics_auto(xml);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Rise up high & free");
        assert_eq!(lines[0].syllables.len(), 3);
        let s2 = &lines[0].syllables[2];
        assert_eq!(&lines[0].text[s2.byte_start..s2.byte_end], "high & free");
    }

    #[test]
    fn standard_lrc_synthesizes_utf8_safe_word_spans() {
        let raw = "[00:01.00]Café lumière tonight\n[00:05.00]Next line\n";
        let lines = parse_enhanced_lrc(raw);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].syllables.len(), 3);
        for s in &lines[0].syllables {
            assert!(lines[0].text.is_char_boundary(s.byte_start));
            assert!(lines[0].text.is_char_boundary(s.byte_end));
        }
        assert_eq!(
            &lines[0].text[lines[0].syllables[0].byte_start..lines[0].syllables[0].byte_end],
            "Café"
        );
    }
}
