//! Phase 2: Pure Rust 0ms Fast Command Router + Native Standalone Focus Timer.
//! Executes common desktop commands immediately without Python or LLM latency.

#![allow(dead_code)]

use std::ptr::null_mut;
use std::time::{Duration, Instant};

use jarvis_core::audio::CoreAudioEngine;
use jarvis_core::sysinfo::{send_media_action, SystemMetrics};
use jarvis_core::BatteryInfo;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

extern "system" {
    fn LockWorkStation() -> i32;
}

#[derive(Clone, Debug)]
pub struct LocalFocusTimer {
    pub active: bool,
    pub label: String,
    pub total_secs: f32,
    pub ends_at: Option<Instant>,
}

impl Default for LocalFocusTimer {
    fn default() -> Self {
        Self {
            active: false,
            label: "Deep Focus".to_string(),
            total_secs: 1500.0,
            ends_at: None,
        }
    }
}

impl LocalFocusTimer {
    pub fn start(&mut self, secs: u32, label: impl Into<String>) {
        let s = secs.max(5) as f32;
        self.active = true;
        self.label = label.into();
        self.total_secs = s;
        self.ends_at = Some(Instant::now() + Duration::from_secs(secs.max(5) as u64));
    }

    pub fn stop(&mut self) {
        self.active = false;
        self.ends_at = None;
    }

    /// Returns (active, remaining_secs, progress_0_to_1, formatted_mmss, just_finished_label)
    pub fn tick(&mut self) -> (bool, f32, f32, String, Option<String>) {
        if !self.active {
            return (false, 0.0, 0.0, "25:00".to_string(), None);
        }
        let now = Instant::now();
        if let Some(end) = self.ends_at {
            if now >= end {
                let lbl = self.label.clone();
                self.active = false;
                self.ends_at = None;
                return (false, 0.0, 1.0, "00:00".to_string(), Some(lbl));
            }
            let rem = end.duration_since(now).as_secs_f32();
            let frac = (1.0 - (rem / self.total_secs.max(1.0))).clamp(0.0, 1.0);
            let r = rem.ceil() as u32;
            let fmt = if r >= 3600 {
                format!("{}:{:02}:{:02}", r / 3600, (r % 3600) / 60, r % 60)
            } else {
                format!("{:02}:{:02}", r / 60, r % 60)
            };
            return (true, rem, frac, fmt, None);
        }
        (false, 0.0, 0.0, "25:00".to_string(), None)
    }
}

pub enum FastCmdResult {
    NotMatched,
    Handled(String),
    StartTimer(u32, String),
    StopTimer,
}

/// Attempt to handle simple PC/media/timer/system commands natively in < 0.5 ms.
pub fn try_execute_fast(
    raw: &str,
    audio: &CoreAudioEngine,
    metrics: SystemMetrics,
    batt: BatteryInfo,
) -> FastCmdResult {
    let q = raw.trim();
    if q.is_empty() {
        return FastCmdResult::NotMatched;
    }
    let low = q.to_lowercase();
    // Multi-step queries go to AI brain
    if low.contains(" and ") || low.contains(" then ") {
        return FastCmdResult::NotMatched;
    }

    // Media commands
    if matches!(low.as_str(), "pause" | "play" | "resume" | "pause music" | "play music" | "toggle music") {
        send_media_action("play_pause");
        return FastCmdResult::Handled("Toggled playback, Sir.".to_string());
    }
    if matches!(low.as_str(), "next" | "skip" | "next song" | "next track" | "skip song") {
        send_media_action("next_track");
        return FastCmdResult::Handled("Skipped to next track, Sir.".to_string());
    }
    if matches!(low.as_str(), "prev" | "previous" | "previous song" | "previous track") {
        send_media_action("prev_track");
        return FastCmdResult::Handled("Went back a track, Sir.".to_string());
    }

    // Volume commands
    if matches!(low.as_str(), "mute" | "mute sound" | "mute volume") {
        audio.set_master_volume(0.0);
        return FastCmdResult::Handled("Audio muted, Sir.".to_string());
    }
    if matches!(low.as_str(), "unmute" | "unmute sound") {
        audio.set_master_volume(0.5);
        return FastCmdResult::Handled("Audio unmuted to 50%, Sir.".to_string());
    }
    if let Some(rest) = low.strip_prefix("volume ").or_else(|| low.strip_prefix("vol ")) {
        let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(pct) = num_str.parse::<u32>() {
            let clamped = pct.min(100);
            audio.set_master_volume(clamped as f32 / 100.0);
            return FastCmdResult::Handled(format!("Volume set to {clamped}%, Sir."));
        }
    }

    // Lock PC
    if matches!(low.as_str(), "lock" | "lock pc" | "lock screen") {
        unsafe { LockWorkStation() };
        return FastCmdResult::Handled("Locking workstation, Sir.".to_string());
    }

    // Instant system status
    if matches!(low.as_str(), "status" | "pc status" | "system status" | "cpu" | "ram" | "battery") {
        return FastCmdResult::Handled(format!(
            "CPU {}% · RAM {}% · Disk {}% · Battery {}%, Sir.",
            metrics.cpu_pct, metrics.ram_pct, metrics.disk_pct, batt.percent
        ));
    }

    // Timers
    if matches!(low.as_str(), "stop timer" | "cancel timer" | "stop focus") {
        return FastCmdResult::StopTimer;
    }
    for prefix in ["timer ", "focus ", "set timer ", "start timer "] {
        if let Some(rest) = low.strip_prefix(prefix) {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<u32>() {
                if n > 0 && n <= 360 {
                    let is_sec = rest.contains("sec") || rest.ends_with('s');
                    let secs = if is_sec { n } else { n * 60 };
                    let lbl = if prefix.starts_with("focus") { "Deep Focus" } else { "Timer" };
                    return FastCmdResult::StartTimer(secs, lbl.to_string());
                }
            }
        }
    }

    // Instant app launcher (`open <app>` / `launch <app>`)
    if let Some(app_raw) = low.strip_prefix("open ").or_else(|| low.strip_prefix("launch ")) {
        let app = app_raw.trim();
        let target: Option<(&str, &str)> = match app {
            "chrome" | "google chrome" => Some(("chrome.exe", "Chrome")),
            "edge" | "microsoft edge" => Some(("msedge.exe", "Edge")),
            "firefox" => Some(("firefox.exe", "Firefox")),
            "notepad" => Some(("notepad.exe", "Notepad")),
            "calc" | "calculator" => Some(("calc.exe", "Calculator")),
            "explorer" | "files" | "file explorer" => Some(("explorer.exe", "File Explorer")),
            "cmd" | "terminal" | "wt" | "powershell" => Some(("wt.exe", "Terminal")),
            "vscode" | "vs code" | "code" => Some(("code", "VS Code")),
            "spotify" => Some(("spotify:", "Spotify")),
            "discord" => Some(("discord:", "Discord")),
            "whatsapp" => Some(("whatsapp:", "WhatsApp")),
            "steam" => Some(("steam://open/main", "Steam")),
            "settings" | "windows settings" => Some(("ms-settings:", "Settings")),
            "task manager" | "taskmgr" => Some(("taskmgr.exe", "Task Manager")),
            _ => None,
        };
        if let Some((cmd, disp)) = target {
            if shell_open(cmd) {
                return FastCmdResult::Handled(format!("{disp} is open, Sir."));
            }
        }
    }

    FastCmdResult::NotMatched
}

pub fn shell_open(target: &str) -> bool {
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let file: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            null_mut(),
            null_mut(),
            SW_SHOWNORMAL,
        )
    };
    (res as isize) > 32
}
