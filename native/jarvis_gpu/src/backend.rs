//! Zero-dependency native localhost HTTP/1.1 bridge to the JARVIS Python backend (`127.0.0.1:18765`).
//! Runs on a dedicated background thread so the 144Hz GPU render loop NEVER blocks.
//! If Python is not running, the GPU Notch operates cleanly in pure standalone native mode!

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::Deserialize;

const BACKEND_ADDR: &str = "127.0.0.1:18765";

#[derive(Clone, Debug, Default, Deserialize)]
pub struct MediaState {
    #[serde(default)]
    pub playing: bool,
    #[serde(default)]
    pub paused_grace: bool,
    #[serde(default)]
    pub track: String,
    #[serde(default)]
    pub song: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub pos_sec: f32,
    #[serde(default)]
    pub dur_sec: f32,
    #[serde(default)]
    pub palette: Vec<String>,
    #[serde(default)]
    pub cover_seq: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ClockState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub formatted: String,
    #[serde(default)]
    pub seconds: f32,
    #[serde(default)]
    pub frac: f32,
    #[serde(default)]
    pub label: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct WeatherState {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub label: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct LyricLine {
    #[serde(default)]
    pub text: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct LyricsState {
    #[serde(default)]
    pub active_line: String,
    #[serde(default)]
    pub next_line: String,
    #[serde(default)]
    pub active_idx: i32,
    #[serde(default)]
    pub reel: Vec<LyricLine>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskItem {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub title: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VoiceState {
    #[serde(default)]
    pub recording: bool,
    #[serde(default)]
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DictateState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub preview: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OtpState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct LiveActivity {
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub left_text: String,
    #[serde(default)]
    pub right_text: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub progress: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct IncomingCallState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub caller: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub subtitle: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CustomizationPrefs {
    #[serde(default)]
    pub accent_color: String,
    #[serde(default)]
    pub clock_24h: bool,
    #[serde(default = "default_true")]
    pub show_weather: bool,
    #[serde(default = "default_true")]
    pub show_ambient_clock: bool,
    #[serde(default = "default_true")]
    pub show_album_glow: bool,
    #[serde(default = "default_true")]
    pub fullscreen_hide: bool,
    #[serde(default = "default_true")]
    pub auto_hide_idle: bool,
    #[serde(default = "default_true")]
    pub sound_effects: bool,
}

fn default_true() -> bool {
    true
}

impl Default for CustomizationPrefs {
    fn default() -> Self {
        Self {
            accent_color: "#0A84FF".to_string(),
            clock_24h: false,
            show_weather: true,
            show_ambient_clock: true,
            show_album_glow: true,
            fullscreen_hide: true,
            auto_hide_idle: true,
            sound_effects: true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PreferencesState {
    #[serde(default)]
    pub customization: CustomizationPrefs,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PermissionState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub details: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub expires_in: i32,
    #[serde(default)]
    pub seq: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct BackendSnapshot {
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub tts_speaking: bool,
    #[serde(default)]
    pub tts_envelope: f32,
    #[serde(default)]
    pub media: MediaState,
    #[serde(default)]
    pub clock: ClockState,
    #[serde(default)]
    pub weather: WeatherState,
    #[serde(default)]
    pub model_label: String,
    #[serde(default)]
    pub lyrics: LyricsState,
    #[serde(default)]
    pub tasks: Vec<TaskItem>,
    #[serde(default)]
    pub voice: VoiceState,
    #[serde(default)]
    pub dictate: DictateState,
    #[serde(default)]
    pub otp: OtpState,
    #[serde(default)]
    pub live_activities: Vec<LiveActivity>,
    #[serde(default)]
    pub incoming_call: Option<IncomingCallState>,
    #[serde(default)]
    pub brightness: Option<i32>,
    #[serde(default)]
    pub toast_title: String,
    #[serde(default)]
    pub toast_body: String,
    #[serde(default)]
    pub toast_seq: u64,
    #[serde(default)]
    pub permission: Option<PermissionState>,
    #[serde(default)]
    pub preferences: PreferencesState,
}

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub is_user: bool,
    pub text: String,
}

pub struct BackendBridge {
    pub state: Arc<Mutex<BackendSnapshot>>,
    pub pending_cover: Arc<Mutex<Option<(u64, Vec<u8>)>>>,
    pub chat_history: Arc<Mutex<Vec<ChatMessage>>>,
    pub chat_busy: Arc<Mutex<bool>>,
}

impl BackendBridge {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(BackendSnapshot::default()));
        let pending_cover = Arc::new(Mutex::new(None));
        let chat_history = Arc::new(Mutex::new(vec![ChatMessage {
            is_user: false,
            text: "J.A.R.V.I.S GPU Core online, Sir. How may I assist?".to_string(),
        }]));
        let chat_busy = Arc::new(Mutex::new(false));

        let st_bg = Arc::clone(&state);
        let cov_bg = Arc::clone(&pending_cover);

        thread::spawn(move || {
            let mut last_cover_seq: u64 = 0;
            loop {
                if let Some(body) = http_request("GET", "/state", None, 400) {
                    if let Ok(mut parsed) = serde_json::from_slice::<BackendSnapshot>(&body) {
                        parsed.online = true;
                        let cseq = parsed.media.cover_seq;
                        if let Ok(mut g) = st_bg.lock() {
                            *g = parsed;
                        }
                        if cseq > 0 && cseq != last_cover_seq {
                            if let Some(png) = http_request("GET", "/cover.png", None, 900) {
                                if !png.is_empty() {
                                    last_cover_seq = cseq;
                                    if let Ok(mut cg) = cov_bg.lock() {
                                        *cg = Some((cseq, png));
                                    }
                                }
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(400));
                } else {
                    if let Ok(mut g) = st_bg.lock() {
                        g.online = false;
                    }
                    thread::sleep(Duration::from_millis(1200));
                }
            }
        });

        Self {
            state,
            pending_cover,
            chat_history,
            chat_busy,
        }
    }

    pub fn snapshot(&self) -> BackendSnapshot {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn take_cover_update(&self) -> Option<(u64, Vec<u8>)> {
        self.pending_cover.lock().ok().and_then(|mut g| g.take())
    }

    pub fn post_async(&self, path: &'static str, json_body: String) {
        thread::spawn(move || {
            let _ = http_request("POST", path, Some(json_body.as_bytes()), 1500);
        });
    }

    pub fn chat_messages(&self) -> Vec<ChatMessage> {
        self.chat_history.lock().map(|h| h.clone()).unwrap_or_default()
    }

    pub fn is_chat_busy(&self) -> bool {
        self.chat_busy.lock().map(|b| *b).unwrap_or(false)
    }

    pub fn send_screen_ask(&self) {
        if let Ok(mut h) = self.chat_history.lock() {
            h.push(ChatMessage {
                is_user: true,
                text: "What's on my screen?".to_string(),
            });
        }
        if let Ok(mut b) = self.chat_busy.lock() {
            *b = true;
        }
        let hist = Arc::clone(&self.chat_history);
        let busy = Arc::clone(&self.chat_busy);
        thread::spawn(move || {
            let reply = if let Some(resp) = http_request("POST", "/screen-ask", Some(b"{}"), 45000) {
                serde_json::from_slice::<serde_json::Value>(&resp)
                    .ok()
                    .and_then(|v| v.get("reply").and_then(|r| r.as_str()).map(|s| s.to_string()))
                    .unwrap_or_else(|| "Could not inspect screen.".to_string())
            } else {
                "Local JARVIS Python brain is offline — launch `py main.py` to use Screen Ask.".to_string()
            };
            if let Ok(mut h) = hist.lock() {
                h.push(ChatMessage {
                    is_user: false,
                    text: reply,
                });
            }
            if let Ok(mut b) = busy.lock() {
                *b = false;
            }
        });
    }

    pub fn push_local_chat(&self, is_user: bool, text: String) {
        if let Ok(mut h) = self.chat_history.lock() {
            h.push(ChatMessage { is_user, text });
            if h.len() > 24 {
                let drop_n = h.len() - 24;
                h.drain(0..drop_n);
            }
        }
    }

    pub fn send_file_chat(&self, query: String, file_path: String) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.push_local_chat(true, q.clone());
        if let Ok(mut b) = self.chat_busy.lock() {
            *b = true;
        }
        let hist = Arc::clone(&self.chat_history);
        let busy = Arc::clone(&self.chat_busy);
        thread::spawn(move || {
            let payload = serde_json::json!({ "query": q, "file_path": file_path }).to_string();
            let reply = if let Some(resp) = http_request("POST", "/chat", Some(payload.as_bytes()), 45000) {
                serde_json::from_slice::<serde_json::Value>(&resp)
                    .ok()
                    .and_then(|v| v.get("reply").and_then(|r| r.as_str()).map(|s| s.to_string()))
                    .unwrap_or_else(|| "Done, Sir.".to_string())
            } else {
                // Fallback to Phase 3 native Local AI (LM Studio / llama.cpp) reading text excerpt
                let excerpt = std::fs::read_to_string(&file_path)
                    .map(|s| s.chars().take(6000).collect::<String>())
                    .unwrap_or_else(|_| format!("File path: {file_path}"));
                let full_prompt = format!("{q}\n\nFile contents:\n{excerpt}");
                crate::local_ai::chat_completion_sync(&full_prompt)
                    .unwrap_or_else(|| "Neither Python brain nor local llama.cpp/LM Studio is running.".to_string())
            };
            if let Ok(mut h) = hist.lock() {
                h.push(ChatMessage {
                    is_user: false,
                    text: reply,
                });
            }
            if let Ok(mut b) = busy.lock() {
                *b = false;
            }
        });
    }

    pub fn send_chat(&self, query: String) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.push_local_chat(true, q.clone());
        if let Ok(mut b) = self.chat_busy.lock() {
            *b = true;
        }

        let hist = Arc::clone(&self.chat_history);
        let busy = Arc::clone(&self.chat_busy);
        thread::spawn(move || {
            let payload = serde_json::json!({ "query": q }).to_string();
            let reply = if let Some(resp) = http_request("POST", "/chat", Some(payload.as_bytes()), 45000) {
                serde_json::from_slice::<serde_json::Value>(&resp)
                    .ok()
                    .and_then(|v| v.get("reply").and_then(|r| r.as_str()).map(|s| s.to_string()))
                    .unwrap_or_else(|| "Received empty response.".to_string())
            } else if let Some(local_reply) = crate::local_ai::chat_completion_sync(&q) {
                local_reply
            } else {
                "JARVIS Python sidecar & local AI (127.0.0.1:1234 / 8080) are offline — start LM Studio or `py main.py`.".to_string()
            };
            if let Ok(mut h) = hist.lock() {
                h.push(ChatMessage {
                    is_user: false,
                    text: reply,
                });
            }
            if let Ok(mut b) = busy.lock() {
                *b = false;
            }
        });
    }
}

fn read_bridge_token() -> Option<String> {
    let appdata = std::env::var("APPDATA").ok()?;
    let p = std::path::PathBuf::from(appdata).join("JARVIS-Notch").join("bridge_token");
    let tok = std::fs::read_to_string(p).ok()?.trim().to_string();
    if tok.len() >= 16 { Some(tok) } else { None }
}

fn http_request(method: &str, path: &str, body: Option<&[u8]>, timeout_ms: u64) -> Option<Vec<u8>> {
    let addr: SocketAddr = BACKEND_ADDR.parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(220)).ok()?;
    let dur = Duration::from_millis(timeout_ms);
    let _ = stream.set_read_timeout(Some(dur));
    let _ = stream.set_write_timeout(Some(dur));

    let body_bytes = body.unwrap_or(&[]);
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {BACKEND_ADDR}\r\nConnection: close\r\n"
    );
    if let Some(tok) = read_bridge_token() {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    if !body_bytes.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body_bytes.len()
        ));
    }
    req.push_str("\r\n");

    stream.write_all(req.as_bytes()).ok()?;
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).ok()?;
    }

    let mut raw = Vec::with_capacity(4096);
    stream.read_to_end(&mut raw).ok()?;

    // Parse HTTP/1.1 response header separator
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let header_str = std::str::from_utf8(&raw[..sep]).ok()?;
    let status_line = header_str.lines().next()?;
    let status_code: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
    if !(200..300).contains(&status_code) {
        return None;
    }

    let body_slice = &raw[sep + 4..];
    if header_str
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        decode_chunked(body_slice)
    } else {
        Some(body_slice.to_vec())
    }
}

fn decode_chunked(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let crlf = data.windows(2).position(|w| w == b"\r\n")?;
        let size_str = std::str::from_utf8(&data[..crlf]).ok()?.trim();
        let size_hex = size_str.split(';').next()?.trim();
        let chunk_len = usize::from_str_radix(size_hex, 16).ok()?;
        data = &data[crlf + 2..];
        if chunk_len == 0 {
            break;
        }
        if data.len() < chunk_len {
            break;
        }
        out.extend_from_slice(&data[..chunk_len]);
        data = &data[chunk_len..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    Some(out)
}
