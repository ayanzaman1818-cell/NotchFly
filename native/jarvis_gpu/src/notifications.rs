//! Phase 2: Native Pure-Rust Windows Notification & 6-Digit OTP Scanner.
//! Watches `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db-wal` for fresh
//! toast XML payloads on a low-priority background thread (zero SQLite DLL, zero Python!).

#![allow(dead_code)]

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug)]
pub struct NativeNotifEvent {
    pub title: String,
    pub body: String,
    pub otp: Option<String>,
}

pub struct NativeNotifWatcher {
    pending: Arc<Mutex<Option<NativeNotifEvent>>>,
}

impl NativeNotifWatcher {
    pub fn start() -> Self {
        let pending = Arc::new(Mutex::new(None));
        let bg = Arc::clone(&pending);

        thread::spawn(move || {
            let Some(local_app) = std::env::var_os("LOCALAPPDATA") else {
                return;
            };
            let base = PathBuf::from(local_app)
                .join("Microsoft")
                .join("Windows")
                .join("Notifications");
            let wal_path = base.join("wpndatabase.db-wal");
            let db_path = base.join("wpndatabase.db");

            let mut seen: HashSet<String> = HashSet::new();
            let mut last_mtime: Option<SystemTime> = None;

            // Seed existing toast strings so old notifications never fire on boot
            for p in [&wal_path, &db_path] {
                if let Ok(bytes) = read_tail(p, 262_144) {
                    for (t, b) in extract_toast_texts(&bytes) {
                        seen.insert(format!("{t}|{b}"));
                    }
                }
            }
            if let Ok(meta) = fs::metadata(&wal_path) {
                last_mtime = meta.modified().ok();
            }

            loop {
                thread::sleep(Duration::from_millis(1600));
                let target = if wal_path.exists() { &wal_path } else { &db_path };
                let cur_mt = fs::metadata(target).ok().and_then(|m| m.modified().ok());
                if cur_mt.is_none() || cur_mt == last_mtime {
                    continue;
                }
                last_mtime = cur_mt;

                if let Ok(bytes) = read_tail(target, 196_608) {
                    let items = extract_toast_texts(&bytes);
                    for (title, body) in items {
                        let key = format!("{title}|{body}");
                        if seen.contains(&key) {
                            continue;
                        }
                        seen.insert(key);
                        if seen.len() > 256 {
                            seen.clear();
                        }
                        let combined = format!("{title} {body}");
                        let otp = extract_otp_code(&combined);
                        if let Ok(mut g) = bg.lock() {
                            *g = Some(NativeNotifEvent { title, body, otp });
                        }
                    }
                }
            }
        });

        Self { pending }
    }

    pub fn pop_event(&self) -> Option<NativeNotifEvent> {
        self.pending.lock().ok().and_then(|mut g| g.take())
    }
}

fn read_tail(path: &PathBuf, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len() as usize;
    if len > max_bytes {
        let _ = f.seek(SeekFrom::End(-(max_bytes as i64)));
    }
    let mut buf = Vec::with_capacity(len.min(max_bytes));
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

fn extract_toast_texts(raw: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(raw);
    let mut results = Vec::new();
    let mut idx = 0;
    while let Some(pos) = text[idx..].find("<toast") {
        let start = idx + pos;
        let end = text[start..]
            .find("</toast>")
            .map(|e| start + e + 8)
            .unwrap_or_else(|| (start + 2048).min(text.len()));
        let block = &text[start..end];
        let mut lines = Vec::new();
        let mut ti = 0;
        while let Some(tp) = block[ti..].find("<text") {
            let tstart = ti + tp;
            if let Some(gt) = block[tstart..].find('>') {
                let inner_start = tstart + gt + 1;
                if let Some(close) = block[inner_start..].find("</text>") {
                    let s = unescape_xml(block[inner_start..inner_start + close].trim());
                    if !s.is_empty() && s.len() <= 160 {
                        lines.push(s);
                    }
                    ti = inner_start + close + 7;
                    continue;
                }
            }
            break;
        }
        if !lines.is_empty() {
            let title = lines[0].clone();
            let body = if lines.len() > 1 { lines[1].clone() } else { String::new() };
            results.push((title, body));
        }
        idx = end;
    }
    results
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_otp_code(text: &str) -> Option<String> {
    let low = text.to_lowercase();
    let looks_like_otp = ["code", "otp", "verify", "verification", "passcode", "security", "login", "2fa", "pin"]
        .iter()
        .any(|k| low.contains(k));
    if !looks_like_otp {
        return None;
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let len = i - start;
            if (4..=8).contains(&len) {
                let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
                let right_ok = i == bytes.len() || !bytes[i].is_ascii_alphanumeric();
                if left_ok && right_ok {
                    return Some(text[start..i].to_string());
                }
            }
        } else {
            i += 1;
        }
    }
    None
}
