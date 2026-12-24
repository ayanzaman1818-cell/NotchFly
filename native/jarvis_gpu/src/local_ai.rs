//! Phase 3: Native Rust Local AI Engine (llama.cpp `llama-server` / LM Studio `JARVIS-Qwen3-4B`).
//! Runs zero-dependency HTTP/1.1 completions over `TcpStream` so Quick Chat & AI Dropzone work
//! even in pure standalone mode without Python!

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const LOCAL_ENDPOINTS: &[(&str, &str)] = &[
    ("127.0.0.1:1234", "LM Studio"),
    ("127.0.0.1:8080", "llama.cpp"),
];

#[derive(Clone, Debug, Default)]
pub struct LocalAiStatus {
    pub online: bool,
    pub provider: String,
    pub model_name: String,
    pub addr: String,
}

pub struct LocalAiProbe {
    pub status: Arc<Mutex<LocalAiStatus>>,
}

impl LocalAiProbe {
    pub fn start() -> Self {
        let status = Arc::new(Mutex::new(LocalAiStatus::default()));
        let bg = Arc::clone(&status);
        thread::spawn(move || loop {
            let found = detect_local_endpoint();
            if let Ok(mut g) = bg.lock() {
                *g = found.unwrap_or_default();
            }
            thread::sleep(Duration::from_secs(6));
        });
        Self { status }
    }

    pub fn snapshot(&self) -> LocalAiStatus {
        self.status.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

pub fn detect_local_endpoint() -> Option<LocalAiStatus> {
    for &(addr, provider) in LOCAL_ENDPOINTS {
        if let Some(body) = raw_http(addr, "GET", "/v1/models", None, 400) {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&body) {
                let model = val
                    .get("data")
                    .and_then(|d| d.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|m| m.get("id"))
                    .and_then(|id| id.as_str())
                    .unwrap_or("local-model")
                    .to_string();
                return Some(LocalAiStatus {
                    online: true,
                    provider: provider.to_string(),
                    model_name: model,
                    addr: addr.to_string(),
                });
            }
        }
    }
    None
}

/// Run a full autonomous multi-step JARVIS agent turn (all 99 tools: desktop computer-use,
/// screen vision, browser automation, Gmail/Calendar/Composio, Spotify, web search, memory).
/// 1) Warm localhost Agent Bridge (`127.0.0.1:18765/agent`, 0ms cold start when `main.py` runs)
/// 2) Direct Python `brain.agent.respond(...)` subprocess fallback (standalone mode)
/// 3) Direct LM Studio / llama.cpp chat completion fallback
pub fn agent_turn_sync(user_prompt: &str, speak: bool) -> Option<String> {
    let body = serde_json::json!({
        "prompt": user_prompt,
        "with_screen": false,
        "speak": speak,
    })
    .to_string();

    if let Some(resp) = raw_http("127.0.0.1:18765", "POST", "/agent", Some(body.as_bytes()), 115000) {
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&resp) {
            if let Some(reply) = val.get("reply").and_then(|v| v.as_str()) {
                let clean = reply.trim();
                if !clean.is_empty() {
                    return Some(clean.to_string());
                }
            }
        }
    }

    // Fallback 1: direct Python autonomous agent subprocess (still has all 99 tools!)
    let root = find_jarvis_root();
    if root.join("brain").join("agent.py").is_file() {
        let py_script = r#"
import asyncio, json, sys
from services.agent_bridge import _run_agent_turn
prompt = sys.argv[1]
speak = sys.argv[2] == "1"
res = _run_agent_turn(prompt, with_screen=False, speak=speak)
print(json.dumps(res, ensure_ascii=False))
"#;
        if let Ok(out) = Command::new("py")
            .current_dir(&root)
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-c", py_script, user_prompt, if speak { "1" } else { "0" }])
            .output()
        {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                if let Some(last_line) = stdout.lines().rev().find(|l| l.trim_start().starts_with('{')) {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(last_line) {
                        if let Some(reply) = val.get("reply").and_then(|v| v.as_str()) {
                            let clean = reply.trim();
                            if !clean.is_empty() {
                                return Some(clean.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    // Fallback 2: direct LM Studio / llama.cpp
    chat_completion_sync(user_prompt)
}

/// Run a crisp non-thinking JARVIS completion directly against LM Studio or llama-server.
pub fn chat_completion_sync(user_prompt: &str) -> Option<String> {
    let ep = detect_local_endpoint()?;
    let payload = serde_json::json!({
        "model": ep.model_name,
        "temperature": 0.35,
        "max_tokens": 256,
        "chat_template_kwargs": { "enable_thinking": false },
        "messages": [
            {
                "role": "system",
                "content": "You are J.A.R.V.I.S, a sharp, concise British desktop AI assistant. Address the user as 'Sir' when natural and reply concisely without <think> blocks."
            },
            { "role": "user", "content": user_prompt }
        ]
    })
    .to_string();

    let resp = raw_http(&ep.addr, "POST", "/v1/chat/completions", Some(payload.as_bytes()), 30000)?;
    let val: serde_json::Value = serde_json::from_slice(&resp).ok()?;
    let msg = val.get("choices")?.as_array()?.first()?.get("message")?;

    // 1. Handle structured OpenAI `tool_calls` array if LM Studio parsed it
    if let Some(tc) = msg.get("tool_calls").and_then(|v| v.as_array()).and_then(|a| a.first()) {
        if let Some(func) = tc.get("function") {
            let name = func.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            let args_str = match func.get("arguments") {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => "{}".to_string(),
            };
            if !name.is_empty() {
                return Some(run_tool_and_summarize(&ep, user_prompt, name, &args_str));
            }
        }
    }

    let raw_text = msg.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();

    // Strip any accidental Qwen3 <think>...</think> block
    let cleaned = if let Some(end) = raw_text.find("</think>") {
        raw_text[end + 8..].trim().to_string()
    } else {
        raw_text.trim().to_string()
    };

    // 2. Handle raw Qwen3 `<tool_call>{"name": "...", "arguments": {...}}</tool_call>` output
    if let Some((name, args_str)) = extract_inline_tool_call(&cleaned) {
        return Some(run_tool_and_summarize(&ep, user_prompt, &name, &args_str));
    }

    Some(cleaned)
}

fn extract_inline_tool_call(text: &str) -> Option<(String, String)> {
    let body = if let Some(start) = text.find("<tool_call>") {
        let after = &text[start + "<tool_call>".len()..];
        if let Some(end) = after.find("</tool_call>") {
            after[..end].trim()
        } else {
            after.trim()
        }
    } else if text.trim_start().starts_with('{') && text.contains("\"name\"") && text.contains("\"arguments\"") {
        text.trim()
    } else {
        return None;
    };

    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    let name = parsed.get("name")?.as_str()?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let args = parsed
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    Some((name, args.to_string()))
}

fn find_jarvis_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..6 {
            if let Some(dir) = cur {
                if dir.join("tools").join("base.py").is_file() {
                    return dir;
                }
                cur = dir.parent().map(|p| p.to_path_buf());
            }
        }
    }
    PathBuf::from(r"g:\jarvis")
}

fn execute_jarvis_tool_sync(name: &str, args_json: &str) -> String {
    // Fast native path for media transport
    if name == "pc_media_control" {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(args_json) {
            if let Some(act) = v.get("action").and_then(|a| a.as_str()) {
                jarvis_core::sysinfo::send_media_action(act);
                return format!("Done ({act}), Sir.");
            }
        }
    }

    let root = find_jarvis_root();
    let py_script = r#"
import asyncio, json, sys, config, tools
from tools.base import ToolContext, run_tool
name = sys.argv[1]
args = json.loads(sys.argv[2])
ctx = ToolContext(chat_id=config.OWNER_ID, user_id=config.OWNER_ID)
out = asyncio.run(run_tool(ctx, name, args))
print(out or "")
"#;
    let out = Command::new("py")
        .current_dir(&root)
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-c", py_script, name, args_json])
        .output();

    match out {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !stdout.is_empty() {
                stdout
            } else {
                let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
                if stderr.is_empty() {
                    format!("Executed {name}, Sir.")
                } else {
                    format!("Tool {name} failed: {}", stderr.lines().last().unwrap_or("error"))
                }
            }
        }
        Err(e) => format!("Could not run tool {name}: {e}"),
    }
}

fn run_tool_and_summarize(ep: &LocalAiStatus, user_prompt: &str, name: &str, args_json: &str) -> String {
    let tool_out = execute_jarvis_tool_sync(name, args_json);
    let trimmed = tool_out.trim();
    // If the tool already returned a concise human-readable line (e.g. Spotify / Timer), show it directly!
    if trimmed.len() <= 160 && !trimmed.starts_with('{') && !trimmed.starts_with('[') && !trimmed.contains('\n') {
        return trimmed.to_string();
    }

    // Otherwise, ask the local model to summarize the tool output concisely in plain English (no tool_call tags)
    let snippet: String = trimmed.chars().take(1200).collect();
    let payload = serde_json::json!({
        "model": ep.model_name,
        "temperature": 0.3,
        "max_tokens": 160,
        "chat_template_kwargs": { "enable_thinking": false },
        "messages": [
            {
                "role": "system",
                "content": "You are J.A.R.V.I.S. Summarize the tool result concisely in 1-2 plain sentences for Sir. Never output <tool_call> or <think> tags."
            },
            {
                "role": "user",
                "content": format!("Request: {user_prompt}\nTool ({name}) result:\n{snippet}")
            }
        ]
    })
    .to_string();

    if let Some(resp) = raw_http(&ep.addr, "POST", "/v1/chat/completions", Some(payload.as_bytes()), 20000) {
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&resp) {
            if let Some(txt) = val
                .get("choices")
                .and_then(|c| c.as_array())
                .and_then(|a| a.first())
                .and_then(|m| m.get("message"))
                .and_then(|m| m.get("content"))
                .and_then(|s| s.as_str())
            {
                let clean = if let Some(end) = txt.find("</think>") {
                    txt[end + 8..].trim()
                } else {
                    txt.trim()
                };
                if !clean.is_empty() && !clean.contains("<tool_call>") {
                    return clean.to_string();
                }
            }
        }
    }
    trimmed.chars().take(240).collect()
}

fn raw_http(addr_str: &str, method: &str, path: &str, body: Option<&[u8]>, timeout_ms: u64) -> Option<Vec<u8>> {
    let addr: SocketAddr = addr_str.parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(200)).ok()?;
    let dur = Duration::from_millis(timeout_ms);
    let _ = stream.set_read_timeout(Some(dur));
    let _ = stream.set_write_timeout(Some(dur));

    let b = body.unwrap_or(&[]);
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr_str}\r\nConnection: close\r\n");
    if !b.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).ok()?;
    if !b.is_empty() {
        stream.write_all(b).ok()?;
    }

    let mut raw = Vec::with_capacity(4096);
    stream.read_to_end(&mut raw).ok()?;
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let header_str = std::str::from_utf8(&raw[..sep]).ok()?;
    let code: u16 = header_str.lines().next()?.split_whitespace().nth(1)?.parse().ok()?;
    if !(200..300).contains(&code) {
        return None;
    }
    Some(raw[sep + 4..].to_vec())
}
