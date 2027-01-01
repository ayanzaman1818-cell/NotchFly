//! Event-driven Per-App Context-Morphing detector for NotchFly.
//!
//! Classifies the user's active foreground window into semantic OS contexts
//! (`Code`, `Media`, `Browser`, `Comms`, `Game`, `Desktop`) without ever
//! hijacking focus or blocking the 144 Hz GPU render thread.
//!
//! - Triggered immediately by Win32 `EVENT_SYSTEM_FOREGROUND` (`notify()`)
//! - Gentle 2.2s background check catches in-browser tab switches (e.g. GitHub -> YouTube)
//! - Ignores NotchFly's own HWND/process so expanding the notch preserves the active app context
//! - Resolves live Git branch + dirty count asynchronously when in a Code context

#![allow(dead_code)]

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AppContextKind {
    #[default]
    Desktop,
    Code,
    Media,
    Browser,
    Comms,
    Game,
}

impl AppContextKind {
    pub fn pill_label(self) -> &'static str {
        match self {
            Self::Desktop => "Ready",
            Self::Code => "Code",
            Self::Media => "Media",
            Self::Browser => "Browser",
            Self::Comms => "Comms",
            Self::Game => "Gaming",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppContextSnapshot {
    pub kind: AppContextKind,
    pub app_label: String,
    pub detail: String,
    pub process_name: String,
}

pub struct AppContextWatcher {
    state: Arc<Mutex<AppContextSnapshot>>,
    dirty: Arc<AtomicBool>,
}

impl AppContextWatcher {
    pub fn start(self_hwnd: isize) -> Self {
        let state = Arc::new(Mutex::new(AppContextSnapshot::default()));
        let dirty = Arc::new(AtomicBool::new(true));
        let st_bg = Arc::clone(&state);
        let dr_bg = Arc::clone(&dirty);

        thread::spawn(move || {
            let mut last_git_check = Instant::now() - Duration::from_secs(60);
            let mut cached_git = String::new();
            let mut last_poll = Instant::now() - Duration::from_secs(10);

            loop {
                let forced = dr_bg.swap(false, Ordering::AcqRel);
                let due = last_poll.elapsed() >= Duration::from_millis(2200);
                if forced || due {
                    last_poll = Instant::now();
                    if let Some((proc_name, title)) = query_foreground_app(self_hwnd) {
                        let mut snap = classify_window(&proc_name, &title);
                        if snap.kind == AppContextKind::Code {
                            if forced || last_git_check.elapsed() >= Duration::from_secs(5) {
                                last_git_check = Instant::now();
                                if let Some(repo) = find_git_repo_hint(&title) {
                                    cached_git = read_git_summary(&repo).unwrap_or_default();
                                } else {
                                    cached_git.clear();
                                }
                            }
                            if !cached_git.is_empty() {
                                snap.detail = cached_git.clone();
                            }
                        }
                        if let Ok(mut g) = st_bg.lock() {
                            *g = snap;
                        }
                    }
                }
                thread::sleep(Duration::from_millis(160));
            }
        });

        Self { state, dirty }
    }

    pub fn notify(&self) {
        self.dirty.store(true, Ordering::Release);
    }

    pub fn snapshot(&self) -> AppContextSnapshot {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

fn query_foreground_app(exclude_hwnd: isize) -> Option<(String, String)> {
    unsafe {
        let fg: HWND = GetForegroundWindow();
        if fg.is_null() || (fg as isize) == exclude_hwnd {
            return None;
        }
        let mut tbuf = [0u16; 256];
        let tlen = GetWindowTextW(fg, tbuf.as_mut_ptr(), tbuf.len() as i32);
        let title = if tlen > 0 {
            OsString::from_wide(&tbuf[..tlen as usize])
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        };

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, &mut pid);
        let mut process_name = String::new();
        if pid != 0 {
            let hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !hproc.is_null() {
                let mut pbuf = [0u16; 512];
                let mut sz = pbuf.len() as u32;
                if QueryFullProcessImageNameW(hproc, 0, pbuf.as_mut_ptr(), &mut sz) != 0 && sz > 0 {
                    let full = OsString::from_wide(&pbuf[..sz as usize])
                        .to_string_lossy()
                        .into_owned();
                    process_name = full.rsplit(['\\', '/']).next().unwrap_or("").to_string();
                }
                CloseHandle(hproc);
            }
        }
        let low = process_name.to_ascii_lowercase();
        if low.is_empty()
            || low == "notchfly.exe"
            || low == "jarvis-gpu.exe"
            || low == "shellhost.exe"
            || low == "searchhost.exe"
        {
            return None;
        }
        Some((process_name, title))
    }
}

/// Pure, unit-testable classifier mapping `(process_name, window_title)` to an `AppContextSnapshot`.
pub fn classify_window(process_name: &str, window_title: &str) -> AppContextSnapshot {
    let p = process_name.trim().to_ascii_lowercase();
    let t = window_title.trim();
    let t_low = t.to_ascii_lowercase();

    // 1. Desktop / Shell
    if p.is_empty() || p == "explorer.exe" || p == "applicationframehost.exe" && t_low.is_empty() {
        return AppContextSnapshot {
            kind: AppContextKind::Desktop,
            app_label: String::new(),
            detail: String::new(),
            process_name: process_name.to_string(),
        };
    }

    // 2. Code / IDE / Terminal / AI Coding Agents
    let code_app = match p.as_str() {
        "code.exe" | "code - insiders.exe" => Some("VS Code"),
        "cursor.exe" => Some("Cursor"),
        "windsurf.exe" => Some("Windsurf"),
        "antigravity.exe" => Some("Antigravity"),
        "zed.exe" => Some("Zed"),
        "devenv.exe" => Some("Visual Studio"),
        "idea64.exe" => Some("IntelliJ"),
        "pycharm64.exe" => Some("PyCharm"),
        "clion64.exe" => Some("CLion"),
        "rustrover64.exe" => Some("RustRover"),
        "webstorm64.exe" => Some("WebStorm"),
        "windowsterminal.exe" | "wt.exe" => Some("Terminal"),
        "powershell.exe" | "pwsh.exe" => Some("PowerShell"),
        "cmd.exe" => Some("CMD"),
        "wezterm-gui.exe" | "alacritty.exe" | "warp.exe" => Some("Terminal"),
        "t3.exe" | "t3code.exe" => Some("T3 Code"),
        _ => None,
    };
    if let Some(app) = code_app {
        let proj = extract_project_hint(t).unwrap_or_default();
        return AppContextSnapshot {
            kind: AppContextKind::Code,
            app_label: app.to_string(),
            detail: proj,
            process_name: process_name.to_string(),
        };
    }

    // 3. Games (Unreal Shipping binaries + top PC titles)
    let is_game = p.ends_with("-win64-shipping.exe")
        || matches!(
            p.as_str(),
            "cs2.exe"
                | "dota2.exe"
                | "eldenring.exe"
                | "minecraft.windows.exe"
                | "fortniteclient-win64-shipping.exe"
                | "rocketleague.exe"
                | "gta5.exe"
                | "cyberpunk2077.exe"
                | "league of legends.exe"
                | "overwatch.exe"
                | "r5apex.exe"
                | "hl2.exe"
                | "witcher3.exe"
                | "baldursgate3.exe"
                | "bg3.exe"
                | "bg3_dx11.exe"
                | "starfield.exe"
                | "steam.exe"
        );
    if is_game {
        let game_lbl = clean_game_label(&p, t);
        return AppContextSnapshot {
            kind: AppContextKind::Game,
            app_label: game_lbl,
            detail: "Gaming".into(),
            process_name: process_name.to_string(),
        };
    }

    // 4. Comms (Discord, Slack, Teams, Telegram, WhatsApp, Zoom)
    let comms_app = match p.as_str() {
        "discord.exe" | "discordptb.exe" | "discordcanary.exe" => Some("Discord"),
        "slack.exe" => Some("Slack"),
        "teams.exe" | "ms-teams.exe" => Some("Teams"),
        "telegram.exe" => Some("Telegram"),
        "whatsapp.exe" => Some("WhatsApp"),
        "zoom.exe" => Some("Zoom"),
        "signal.exe" => Some("Signal"),
        _ => None,
    };
    if let Some(app) = comms_app {
        return AppContextSnapshot {
            kind: AppContextKind::Comms,
            app_label: app.to_string(),
            detail: String::new(),
            process_name: process_name.to_string(),
        };
    }

    // 5. Dedicated Media Players
    let media_player = match p.as_str() {
        "vlc.exe" => Some("VLC"),
        "mpv.exe" => Some("mpv"),
        "plex.exe" => Some("Plex"),
        "netflix.exe" => Some("Netflix"),
        _ => None,
    };
    if let Some(app) = media_player {
        return AppContextSnapshot {
            kind: AppContextKind::Media,
            app_label: app.to_string(),
            detail: "Watching".into(),
            process_name: process_name.to_string(),
        };
    }

    // 6. Browsers (split dynamically into Media vs Research/Reading based on active tab title!)
    let browser_name = match p.as_str() {
        "chrome.exe" => Some("Chrome"),
        "msedge.exe" => Some("Edge"),
        "brave.exe" => Some("Brave"),
        "firefox.exe" => Some("Firefox"),
        "arc.exe" => Some("Arc"),
        "opera.exe" | "opera_gx.exe" => Some("Opera"),
        "vivaldi.exe" => Some("Vivaldi"),
        "zen.exe" => Some("Zen"),
        _ => None,
    };
    if let Some(bname) = browser_name {
        if let Some((site, kind)) = classify_browser_title(&t_low) {
            return AppContextSnapshot {
                kind,
                app_label: site.to_string(),
                detail: if kind == AppContextKind::Media {
                    "Watching".into()
                } else {
                    "Reading".into()
                },
                process_name: process_name.to_string(),
            };
        }
        return AppContextSnapshot {
            kind: AppContextKind::Browser,
            app_label: bname.to_string(),
            detail: "Browsing".into(),
            process_name: process_name.to_string(),
        };
    }

    // 7. Knowledge / Reading Apps
    let reader_app = match p.as_str() {
        "obsidian.exe" => Some("Obsidian"),
        "notion.exe" => Some("Notion"),
        "acrobat.exe" | "acrord32.exe" | "sumatrapdf.exe" => Some("PDF"),
        _ => None,
    };
    if let Some(app) = reader_app {
        return AppContextSnapshot {
            kind: AppContextKind::Browser,
            app_label: app.to_string(),
            detail: "Reading".into(),
            process_name: process_name.to_string(),
        };
    }

    AppContextSnapshot {
        kind: AppContextKind::Desktop,
        app_label: String::new(),
        detail: String::new(),
        process_name: process_name.to_string(),
    }
}

fn classify_browser_title(t_low: &str) -> Option<(&'static str, AppContextKind)> {
    if t_low.contains("youtube") {
        return Some(("YouTube", AppContextKind::Media));
    }
    if t_low.contains("twitch") {
        return Some(("Twitch", AppContextKind::Media));
    }
    if t_low.contains("netflix") {
        return Some(("Netflix", AppContextKind::Media));
    }
    if t_low.contains("prime video") {
        return Some(("Prime Video", AppContextKind::Media));
    }
    if t_low.contains("disney+") {
        return Some(("Disney+", AppContextKind::Media));
    }
    if t_low.contains("crunchyroll") {
        return Some(("Crunchyroll", AppContextKind::Media));
    }
    if t_low.contains("github") {
        return Some(("GitHub", AppContextKind::Browser));
    }
    if t_low.contains("stack overflow") || t_low.contains("mdn") || t_low.contains("docs.rs") {
        return Some(("Docs", AppContextKind::Browser));
    }
    if t_low.contains("gmail") || t_low.contains("outlook") {
        return Some(("Mail", AppContextKind::Browser));
    }
    if t_low.contains("figma") {
        return Some(("Figma", AppContextKind::Browser));
    }
    if t_low.contains("x.com") || t_low.ends_with("/ x") || t_low.contains("twitter") {
        return Some(("X", AppContextKind::Browser));
    }
    None
}

fn extract_project_hint(title: &str) -> Option<String> {
    // VS Code / Cursor format: "ui.rs - jarvis - Visual Studio Code"
    let parts: Vec<&str> = title.split(" - ").map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    if parts.len() >= 3 {
        let candidate = parts[parts.len() - 2];
        if candidate.len() <= 22 && !candidate.contains(':') {
            return Some(candidate.to_string());
        }
    }
    // Antigravity format: "g:/jarvis / Conversation"
    if let Some(first) = title.split(" / ").next() {
        let clean = first.trim().rsplit(['\\', '/']).next().unwrap_or("").trim();
        if !clean.is_empty() && clean.len() <= 20 && !clean.contains(' ') {
            return Some(clean.to_string());
        }
    }
    None
}

fn clean_game_label(proc_low: &str, title: &str) -> String {
    if proc_low.contains("valorant") {
        return "VALORANT".into();
    }
    if proc_low == "cs2.exe" {
        return "CS2".into();
    }
    if proc_low.contains("minecraft") {
        return "Minecraft".into();
    }
    if proc_low.contains("fortnite") {
        return "Fortnite".into();
    }
    if proc_low.contains("eldenring") {
        return "Elden Ring".into();
    }
    if proc_low == "steam.exe" {
        return "Steam".into();
    }
    let clean = title.trim();
    if !clean.is_empty() && clean.len() <= 16 {
        return clean.to_string();
    }
    "Gaming".into()
}

fn find_git_repo_hint(title: &str) -> Option<PathBuf> {
    // Check explicit drive path in window title (e.g. "g:/jarvis" or "C:\Users\...")
    for tok in title.split_whitespace() {
        let trimmed = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '"' | '\''));
        if trimmed.len() >= 3 && trimmed.as_bytes()[1] == b':' {
            let p = PathBuf::from(trimmed);
            if p.join(".git").exists() {
                return Some(p);
            }
        }
    }
    // Check current working directory (e.g., when launched from repo root)
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join(".git").exists() {
            return Some(cwd);
        }
    }
    None
}

pub fn parse_git_porcelain_summary(stdout: &str) -> Option<String> {
    let mut lines = stdout.lines();
    let header = lines.next()?.trim();
    let branch_raw = header.strip_prefix("## ")?;
    let branch = branch_raw
        .split("...")
        .next()
        .unwrap_or(branch_raw)
        .split(' ')
        .next()
        .unwrap_or(branch_raw)
        .trim();
    if branch.is_empty() || branch == "HEAD" {
        return None;
    }
    let dirty = lines.filter(|l| !l.trim().is_empty()).count();
    let short_branch = if branch.len() > 14 {
        format!("{}…", &branch[..13])
    } else {
        branch.to_string()
    };
    if dirty > 0 {
        Some(format!("{short_branch} · {dirty}M"))
    } else {
        Some(short_branch)
    }
}

fn read_git_summary(repo: &Path) -> Option<String> {
    let out = Command::new("git")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-C", repo.to_str()?, "status", "--porcelain=v1", "-b"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_git_porcelain_summary(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_code_media_browser_comms_game_and_desktop() {
        let code = classify_window("Code.exe", "ui.rs - NotchFly - Visual Studio Code");
        assert_eq!(code.kind, AppContextKind::Code);
        assert_eq!(code.app_label, "VS Code");
        assert_eq!(code.detail, "NotchFly");

        let yt = classify_window("chrome.exe", "Building a Rust OS - YouTube - Google Chrome");
        assert_eq!(yt.kind, AppContextKind::Media);
        assert_eq!(yt.app_label, "YouTube");

        let gh = classify_window("chrome.exe", "ayanzaman1818-cell/NotchFly - GitHub - Google Chrome");
        assert_eq!(gh.kind, AppContextKind::Browser);
        assert_eq!(gh.app_label, "GitHub");

        let disc = classify_window("Discord.exe", "#general - Discord");
        assert_eq!(disc.kind, AppContextKind::Comms);
        assert_eq!(disc.app_label, "Discord");

        let game = classify_window("VALORANT-Win64-Shipping.exe", "VALORANT");
        assert_eq!(game.kind, AppContextKind::Game);
        assert_eq!(game.app_label, "VALORANT");

        let desk = classify_window("explorer.exe", "Program Manager");
        assert_eq!(desk.kind, AppContextKind::Desktop);
    }

    #[test]
    fn parses_git_porcelain_branch_and_dirty_count() {
        let clean = "## main...origin/main\n";
        assert_eq!(parse_git_porcelain_summary(clean).as_deref(), Some("main"));

        let dirty = "## feat/context-morph...origin/feat/context-morph\n M ui.rs\n?? app_context.rs\n";
        assert_eq!(
            parse_git_porcelain_summary(dirty).as_deref(),
            Some("feat/context-… · 2M")
        );
    }
}
