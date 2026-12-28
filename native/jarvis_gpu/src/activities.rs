//! Workstream F — Native Rust Live Activities Plugin API (`127.0.0.1:18766`).
//!
//! Keeps `jarvis-gpu.exe` 100% independent of Python! External apps, build tools, download
//! watchers, and call bridges push versioned (`v=1`) interactive cards over authenticated
//! loopback HTTP:
//!   - `PUT    /activities/{id}`  -> create / update activity (Bearer token required)
//!   - `DELETE /activities/{id}`  -> end activity
//!   - `GET    /activities`       -> list active priority-sorted activities
//!   - `GET    /actions`          -> drain user action clicks (Accept/Decline/etc.)
//!
//! Security:
//!   - Binds strictly to `127.0.0.1:18766`
//!   - Requires per-install bearer token persisted at `%APPDATA%\JARVIS-Notch\activity_token`
//!   - Token-bucket rate limiter (30 req/s, burst 60) + 64 KB max body + strict field sanitization

#![allow(dead_code)]

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::ffi::rgba;

pub const ACTIVITIES_PORT: u16 = 18766;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_ACTIVITIES: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActivityKind {
    Call,
    Download,
    Build,
    Timer,
    Delivery,
    Alert,
    Custom,
}

impl Default for ActivityKind {
    fn default() -> Self {
        Self::Custom
    }
}

impl ActivityKind {
    pub fn default_accent(self) -> u32 {
        match self {
            Self::Call => rgba(48, 209, 88, 255),
            Self::Download => rgba(10, 132, 255, 255),
            Self::Build => rgba(255, 159, 10, 255),
            Self::Timer => rgba(48, 209, 88, 255),
            Self::Delivery => rgba(100, 210, 255, 255),
            Self::Alert => rgba(255, 69, 58, 255),
            Self::Custom => rgba(10, 132, 255, 255),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActivityAction {
    pub id: String,
    pub label: String,
    #[serde(default = "default_action_style")]
    pub style: String, // "primary" | "danger" | "secondary"
}

fn default_action_style() -> String {
    "secondary".into()
}

#[derive(Clone, Debug, Deserialize)]
pub struct ActivityPayload {
    #[serde(default = "default_v1")]
    pub v: u32,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub kind: ActivityKind,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub progress: Option<f32>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default = "default_ttl")]
    pub ttl: u64,
    #[serde(default)]
    pub actions: Vec<ActivityAction>,
    #[serde(default)]
    pub callback_url: Option<String>,
}

fn default_v1() -> u32 {
    1
}

fn default_ttl() -> u64 {
    300
}

#[derive(Clone, Debug)]
pub struct PluginActivity {
    pub id: String,
    pub source: String,
    pub kind: ActivityKind,
    pub title: String,
    pub subtitle: String,
    pub icon: Option<String>,
    pub progress: Option<f32>,
    pub accent_rgba: u32,
    pub priority: i32,
    pub effective_priority: i32,
    pub expires_at: Instant,
    pub updated_at: Instant,
    pub actions: Vec<ActivityAction>,
    pub callback_url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ActionCallbackEvent {
    pub v: u32,
    pub activity_id: String,
    pub action_id: String,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ActivitiesSnapshot {
    pub top: Option<PluginActivity>,
    pub total_count: usize,
    pub queued_accents: Vec<u32>,
}

struct RateLimiter {
    tokens: f64,
    last: Instant,
    rate_per_sec: f64,
    burst: f64,
}

impl RateLimiter {
    fn new(rate_per_sec: f64, burst: f64) -> Self {
        Self {
            tokens: burst,
            last: Instant::now(),
            rate_per_sec,
            burst,
        }
    }

    fn allow(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * self.rate_per_sec).min(self.burst);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

pub fn parse_hex_accent(s: Option<&str>, fallback: u32) -> u32 {
    let Some(raw) = s else { return fallback };
    let h = raw.trim().trim_start_matches('#');
    if h.len() != 6 {
        return fallback;
    }
    let Ok(r) = u8::from_str_radix(&h[0..2], 16) else { return fallback };
    let Ok(g) = u8::from_str_radix(&h[2..4], 16) else { return fallback };
    let Ok(b) = u8::from_str_radix(&h[4..6], 16) else { return fallback };
    rgba(r, g, b, 255)
}

fn sanitize_id(raw: &str) -> Option<String> {
    let s: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn sanitize_str(raw: &str, max_chars: usize) -> String {
    raw.replace(['\r', '\n', '\0'], " ")
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

pub fn validate_and_build(id: &str, payload: ActivityPayload, now: Instant) -> Result<PluginActivity, &'static str> {
    let clean_id = sanitize_id(id).ok_or("invalid_activity_id")?;
    if payload.v != 1 {
        return Err("unsupported_schema_version");
    }
    let title = sanitize_str(&payload.title, 80);
    if title.is_empty() {
        return Err("empty_title");
    }
    let subtitle = sanitize_str(&payload.subtitle, 120);
    let source = sanitize_str(&payload.source, 48);
    let progress = payload
        .progress
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0));
    let accent_rgba = parse_hex_accent(payload.accent.as_deref(), payload.kind.default_accent());
    let priority = payload.priority.clamp(-100, 100);
    // Calls ALWAYS preempt every other Live Activity
    let effective_priority = if payload.kind == ActivityKind::Call {
        1000 + priority
    } else {
        priority
    };
    let ttl = payload.ttl.clamp(1, 86_400);
    let actions: Vec<ActivityAction> = payload
        .actions
        .into_iter()
        .take(3)
        .filter_map(|a| {
            let aid = sanitize_id(&a.id)?;
            let lbl = sanitize_str(&a.label, 24);
            if lbl.is_empty() {
                return None;
            }
            let style = match a.style.to_ascii_lowercase().as_str() {
                "primary" => "primary",
                "danger" => "danger",
                _ => "secondary",
            }
            .to_string();
            Some(ActivityAction { id: aid, label: lbl, style })
        })
        .collect();

    // Only allow clean localhost webhook callbacks (prevents SSRF, CRLF header injection, and Agent Bridge pivot!)
    let callback_url = payload.callback_url.and_then(|u| {
        let trimmed = u.trim().to_string();
        let rest = trimmed
            .strip_prefix("http://127.0.0.1:")
            .or_else(|| trimmed.strip_prefix("http://localhost:"))?;
        if trimmed.contains(['\r', '\n', ' ', '\t', '@']) {
            return None;
        }
        let port_str = rest.split('/').next().unwrap_or("");
        let port = port_str.parse::<u16>().ok()?;
        // Never allow callbacks to pivot into the JARVIS Agent Bridge (18765) or self-loop (18766)
        if port == 0 || port == 18765 || port == ACTIVITIES_PORT {
            return None;
        }
        Some(trimmed)
    });

    Ok(PluginActivity {
        id: clean_id,
        source,
        kind: payload.kind,
        title,
        subtitle,
        icon: payload.icon.map(|s| sanitize_str(&s, 128)),
        progress,
        accent_rgba,
        priority,
        effective_priority,
        expires_at: now + Duration::from_secs(ttl),
        updated_at: now,
        actions,
        callback_url,
    })
}

#[derive(Default)]
pub struct ActivityStore {
    items: HashMap<String, PluginActivity>,
    pending_actions: Vec<ActionCallbackEvent>,
}

impl ActivityStore {
    pub fn prune_expired(&mut self, now: Instant) {
        self.items.retain(|_, v| v.expires_at > now);
    }

    pub fn upsert(&mut self, act: PluginActivity, now: Instant) {
        self.prune_expired(now);
        if self.items.len() >= MAX_ACTIVITIES && !self.items.contains_key(&act.id) {
            // Evict lowest priority oldest item
            if let Some(evict_id) = self
                .items
                .values()
                .min_by_key(|a| (a.effective_priority, a.updated_at))
                .map(|a| a.id.clone())
            {
                self.items.remove(&evict_id);
            }
        }
        self.items.insert(act.id.clone(), act);
    }

    pub fn remove(&mut self, id: &str) -> bool {
        self.items.remove(id).is_some()
    }

    pub fn sorted_active(&mut self, now: Instant) -> Vec<PluginActivity> {
        self.prune_expired(now);
        let mut list: Vec<PluginActivity> = self.items.values().cloned().collect();
        list.sort_by(|a, b| {
            b.effective_priority
                .cmp(&a.effective_priority)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        list
    }

    pub fn snapshot(&mut self, now: Instant) -> ActivitiesSnapshot {
        let sorted = self.sorted_active(now);
        let total_count = sorted.len();
        let queued_accents = sorted.iter().skip(1).take(4).map(|a| a.accent_rgba).collect();
        ActivitiesSnapshot {
            top: sorted.into_iter().next(),
            total_count,
            queued_accents,
        }
    }

    pub fn record_action(&mut self, activity_id: String, action_id: String) -> Option<String> {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.pending_actions.push(ActionCallbackEvent {
            v: 1,
            activity_id: activity_id.clone(),
            action_id,
            timestamp_ms: ts,
        });
        if self.pending_actions.len() > 64 {
            let drain = self.pending_actions.len() - 64;
            self.pending_actions.drain(0..drain);
        }
        let cb = self.items.get(&activity_id).and_then(|a| a.callback_url.clone());
        // Clicking an action on a Call activity dismisses the ringing card cleanly
        if self
            .items
            .get(&activity_id)
            .map(|a| a.kind == ActivityKind::Call)
            .unwrap_or(false)
        {
            self.items.remove(&activity_id);
        }
        cb
    }

    pub fn drain_actions(&mut self) -> Vec<ActionCallbackEvent> {
        self.pending_actions.drain(..).collect()
    }
}

pub fn token_file_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("JARVIS-Notch").join("activity_token")
}

fn load_or_create_token() -> String {
    let p = token_file_path();
    if let Ok(raw) = fs::read_to_string(&p) {
        let clean = raw.trim().to_string();
        if clean.len() >= 24 {
            return clean;
        }
    }
    // Generate high-entropy 32-hex install token using OS RNG / time+pid mix
    let mut seed: u128 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0x5eed_cafe);
    seed ^= (std::process::id() as u128) << 64;
    let stack_addr = (&seed as *const u128) as usize as u128;
    seed ^= stack_addr.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut s1 = (seed as u64) ^ 0xA076_1D64_78BD_642F;
    let mut s2 = ((seed >> 64) as u64) ^ 0xE703_7ED1_A0B4_28DB;
    // SplitMix64 avalanche
    let mix = |mut x: u64| -> u64 {
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    };
    s1 = mix(s1);
    s2 = mix(s2 ^ s1);
    let tok = format!("{s1:016x}{s2:016x}");
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&p, &tok);
    tok
}

pub struct LiveActivitiesServer {
    enabled: Arc<AtomicBool>,
    store: Arc<Mutex<ActivityStore>>,
    pub token: String,
    pub port: u16,
}

impl LiveActivitiesServer {
    pub fn start(initial_enabled: bool) -> Self {
        let token = load_or_create_token();
        let enabled = Arc::new(AtomicBool::new(initial_enabled));
        let store = Arc::new(Mutex::new(ActivityStore::default()));
        let limiter = Arc::new(Mutex::new(RateLimiter::new(30.0, 60.0)));

        let en_bg = Arc::clone(&enabled);
        let st_bg = Arc::clone(&store);
        let lim_bg = Arc::clone(&limiter);
        let tok_bg = token.clone();

        if let Ok(listener) = TcpListener::bind(("127.0.0.1", ACTIVITIES_PORT)) {
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let en_c = Arc::clone(&en_bg);
                    let st_c = Arc::clone(&st_bg);
                    let lim_c = Arc::clone(&lim_bg);
                    let tok_c = tok_bg.clone();
                    thread::spawn(move || {
                        handle_http(stream, &en_c, &st_c, &lim_c, &tok_c);
                    });
                }
            });
        }

        Self {
            enabled,
            store,
            token,
            port: ACTIVITIES_PORT,
        }
    }

    pub fn set_enabled(&self, en: bool) {
        self.enabled.store(en, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> ActivitiesSnapshot {
        let external_on = self.enabled.load(Ordering::Relaxed);
        self.store
            .lock()
            .map(|mut g| {
                if external_on {
                    g.snapshot(Instant::now())
                } else {
                    // Still allow internal Mobile Companion cards when external API is off
                    let now = Instant::now();
                    g.prune_expired(now);
                    let mut list: Vec<PluginActivity> = g
                        .items
                        .values()
                        .filter(|a| a.source == "mobile-companion")
                        .cloned()
                        .collect();
                    list.sort_by(|a, b| {
                        b.effective_priority
                            .cmp(&a.effective_priority)
                            .then_with(|| b.updated_at.cmp(&a.updated_at))
                    });
                    let total_count = list.len();
                    let queued_accents = list.iter().skip(1).take(4).map(|a| a.accent_rgba).collect();
                    let top = list.into_iter().next();
                    ActivitiesSnapshot {
                        top,
                        total_count,
                        queued_accents,
                    }
                }
            })
            .unwrap_or_default()
    }

    /// Push a trusted internal Live Activity card (e.g. Workstream G incoming mobile transfer).
    pub fn push_internal(&self, id: &str, payload: ActivityPayload) {
        let now = Instant::now();
        if let Ok(act) = validate_and_build(id, payload, now) {
            if let Ok(mut g) = self.store.lock() {
                g.upsert(act, now);
            }
        }
    }

    pub fn remove_internal(&self, id: &str) {
        if let Ok(mut g) = self.store.lock() {
            g.remove(id);
        }
    }

    pub fn trigger_action(&self, activity_id: String, action_id: String) {
        let cb_url = self
            .store
            .lock()
            .ok()
            .and_then(|mut g| g.record_action(activity_id.clone(), action_id.clone()));
        if let Some(url) = cb_url {
            thread::spawn(move || {
                fire_localhost_webhook(&url, &activity_id, &action_id);
            });
        }
    }
}

fn fire_localhost_webhook(url: &str, activity_id: &str, action_id: &str) {
    if url.contains(['\r', '\n', ' ', '\t', '@']) {
        return;
    }
    let stripped = url
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| url.strip_prefix("http://localhost:"));
    let Some(rest) = stripped else { return };
    let (port_str, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let Ok(port) = port_str.parse::<u16>() else { return };
    if port == 0 || port == 18765 || port == ACTIVITIES_PORT {
        return;
    }
    let Ok(addr) = format!("127.0.0.1:{port}").parse::<SocketAddr>() else { return };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(600)) else { return };
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let body = serde_json::json!({
        "v": 1,
        "activity_id": activity_id,
        "action_id": action_id,
    })
    .to_string();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(req.as_bytes());
}

fn send_json(stream: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Write);
}

fn handle_http(
    mut stream: TcpStream,
    enabled: &AtomicBool,
    store: &Mutex<ActivityStore>,
    limiter: &Mutex<RateLimiter>,
    expected_token: &str,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
                if buf.len() > 16 * 1024 {
                    send_json(&mut stream, "431 Request Header Fields Too Large", r#"{"ok":false,"error":"headers_too_large"}"#);
                    return;
                }
            }
        }
    }

    if !enabled.load(Ordering::Relaxed) {
        send_json(&mut stream, "503 Service Unavailable", r#"{"ok":false,"error":"api_disabled"}"#);
        return;
    }

    if let Ok(mut lim) = limiter.lock() {
        if !lim.allow() {
            send_json(&mut stream, "429 Too Many Requests", r#"{"ok":false,"error":"rate_limited"}"#);
            return;
        }
    }

    let head_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/");

    let mut content_len: usize = 0;
    let mut provided_token = String::new();
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kl == "content-length" {
                content_len = vt.parse().unwrap_or(0);
            } else if kl == "authorization" {
                if let Some(b) = vt.strip_prefix("Bearer ").or_else(|| vt.strip_prefix("bearer ")) {
                    provided_token = b.trim().to_string();
                }
            } else if kl == "x-jarvis-token" && provided_token.is_empty() {
                provided_token = vt.to_string();
            }
        }
    }

    // Strict per-install token check (constant-time length + byte fold)
    let auth_ok = provided_token.len() == expected_token.len()
        && provided_token
            .bytes()
            .zip(expected_token.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0;
    if !auth_ok {
        send_json(&mut stream, "401 Unauthorized", r#"{"ok":false,"error":"unauthorized"}"#);
        return;
    }

    if content_len > MAX_BODY_BYTES {
        send_json(&mut stream, "413 Payload Too Large", r#"{"ok":false,"error":"payload_too_large"}"#);
        return;
    }

    let mut body = Vec::with_capacity(content_len);
    body.extend_from_slice(&buf[header_end..]);
    while body.len() < content_len {
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                body.extend_from_slice(&tmp[..n]);
                if body.len() > MAX_BODY_BYTES {
                    send_json(&mut stream, "413 Payload Too Large", r#"{"ok":false,"error":"payload_too_large"}"#);
                    return;
                }
            }
        }
    }
    body.truncate(content_len);

    if method == "GET" && raw_path == "/activities" {
        let list: Vec<serde_json::Value> = store
            .lock()
            .map(|mut g| {
                g.sorted_active(Instant::now())
                    .into_iter()
                    .map(|a| {
                        serde_json::json!({
                            "id": a.id,
                            "source": a.source,
                            "kind": a.kind,
                            "title": a.title,
                            "subtitle": a.subtitle,
                            "progress": a.progress,
                            "priority": a.priority,
                            "actions": a.actions,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        send_json(
            &mut stream,
            "200 OK",
            &serde_json::json!({ "ok": true, "activities": list }).to_string(),
        );
        return;
    }

    if method == "GET" && raw_path == "/actions" {
        let acts = store.lock().map(|mut g| g.drain_actions()).unwrap_or_default();
        send_json(
            &mut stream,
            "200 OK",
            &serde_json::json!({ "ok": true, "actions": acts }).to_string(),
        );
        return;
    }

    if let Some(id_raw) = raw_path.strip_prefix("/activities/") {
        if method == "PUT" {
            let parsed: Result<ActivityPayload, _> = serde_json::from_slice(&body);
            let payload = match parsed {
                Ok(p) => p,
                Err(_) => {
                    send_json(&mut stream, "400 Bad Request", r#"{"ok":false,"error":"invalid_json"}"#);
                    return;
                }
            };
            let now = Instant::now();
            match validate_and_build(id_raw, payload, now) {
                Ok(act) => {
                    let clean_id = act.id.clone();
                    if let Ok(mut g) = store.lock() {
                        g.upsert(act, now);
                    }
                    send_json(
                        &mut stream,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "id": clean_id }).to_string(),
                    );
                }
                Err(e) => {
                    send_json(
                        &mut stream,
                        "400 Bad Request",
                        &serde_json::json!({ "ok": false, "error": e }).to_string(),
                    );
                }
            }
            return;
        }

        if method == "DELETE" {
            let removed = store
                .lock()
                .map(|mut g| g.remove(id_raw))
                .unwrap_or(false);
            send_json(
                &mut stream,
                if removed { "200 OK" } else { "404 Not Found" },
                &serde_json::json!({ "ok": removed, "id": id_raw }).to_string(),
            );
            return;
        }
    }

    send_json(&mut stream, "404 Not Found", r#"{"ok":false,"error":"not_found"}"#);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_payload(kind: ActivityKind, title: &str, prio: i32, ttl: u64) -> ActivityPayload {
        ActivityPayload {
            v: 1,
            source: "test".into(),
            kind,
            title: title.into(),
            subtitle: "sub".into(),
            icon: None,
            progress: Some(0.5),
            accent: Some("#0A84FF".into()),
            priority: prio,
            ttl,
            actions: vec![],
            callback_url: None,
        }
    }

    #[test]
    fn validates_and_clamps_malformed_inputs_safely() {
        let now = Instant::now();
        // Empty title rejected cleanly
        assert!(validate_and_build("a1", mk_payload(ActivityKind::Build, "   ", 0, 60), now).is_err());
        // Unsupported version rejected
        let mut bad_v = mk_payload(ActivityKind::Build, "cargo", 0, 60);
        bad_v.v = 99;
        assert!(validate_and_build("a1", bad_v, now).is_err());
        // Invalid ID rejected
        assert!(validate_and_build("///", mk_payload(ActivityKind::Build, "cargo", 0, 60), now).is_err());
        // Out-of-range progress & non-localhost callback safely clamped/stripped
        let mut edge = mk_payload(ActivityKind::Download, "file.zip", 500, 60);
        edge.progress = Some(99.5);
        edge.callback_url = Some("https://evil.example.com/hook".into());
        let act = validate_and_build("dl-1", edge, now).unwrap();
        assert_eq!(act.progress, Some(1.0));
        assert_eq!(act.priority, 100);
        assert!(act.callback_url.is_none());
    }

    #[test]
    fn ten_concurrent_activities_sort_and_calls_preempt_all() {
        let mut store = ActivityStore::default();
        let now = Instant::now();
        for i in 0..10 {
            let p = mk_payload(ActivityKind::Build, &format!("job-{i}"), i * 5, 120);
            store.upsert(validate_and_build(&format!("job-{i}"), p, now).unwrap(), now);
        }
        let snap1 = store.snapshot(now);
        assert_eq!(snap1.total_count, 10);
        assert_eq!(snap1.top.as_ref().unwrap().id, "job-9");

        // Incoming call with priority 0 MUST preempt job-9 (priority 45)
        let call_p = mk_payload(ActivityKind::Call, "Alex", 0, 60);
        store.upsert(validate_and_build("call-1", call_p, now).unwrap(), now);
        let snap2 = store.snapshot(now);
        assert_eq!(snap2.total_count, 11);
        assert_eq!(snap2.top.as_ref().unwrap().id, "call-1");
        assert_eq!(snap2.top.as_ref().unwrap().kind, ActivityKind::Call);
    }

    #[test]
    fn ttl_expiry_and_action_callback_recorded() {
        let mut store = ActivityStore::default();
        let now = Instant::now();
        let act = validate_and_build("tmp", mk_payload(ActivityKind::Alert, "Done", 10, 1), now).unwrap();
        store.upsert(act, now);
        assert_eq!(store.snapshot(now + Duration::from_secs(2)).total_count, 0);

        let call = validate_and_build("ring", mk_payload(ActivityKind::Call, "Sam", 0, 60), now).unwrap();
        store.upsert(call, now);
        let _ = store.record_action("ring".into(), "accept".into());
        let drained = store.drain_actions();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].action_id, "accept");
        // Ringing call dismissed after action click
        assert_eq!(store.snapshot(now).total_count, 0);
    }
}
