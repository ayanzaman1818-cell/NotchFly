//! The J.A.R.V.I.S GPU Notch v3.0 — Native Rust + C++20 Direct2D / DirectWrite 3 / DirectComposition Engine.
//!
//! Architecture:
//! - Main UI Thread: PURE VSync (60/120/144/240Hz) zero-blocking GPU render + Win32 input/drag-drop/tray
//! - Hardware Thread: CoreAudio WASAPI spectrum/volume/mic, CPU/RAM/Disk, Battery, BT, Network, Fullscreen
//! - Backend Thread: Zero-dep localhost HTTP/1.1 bridge to Python sidecar (`127.0.0.1:18765`)
//! - Phase 2 Threads: Pure Rust 0ms Fast Commands, Native Focus Timer & Windows Notification/OTP Watcher
//! - Phase 3 Thread: Native Local AI Engine (`127.0.0.1:1234` LM Studio / `127.0.0.1:8080` llama.cpp)
//! - Phase 4: Native Win32 System Tray (`Shell_NotifyIconW`) + Silent GitHub Release Checker

#![cfg(windows)]
#![windows_subsystem = "windows"]

mod activities;
mod app_context;
mod backend;
mod ffi;
mod local_ai;
mod morph;
mod native_airdrop;
mod native_cmds;
mod native_lyrics;
mod native_media;
mod native_voice;
mod native_weather;
mod notifications;
mod orb;
mod vocal_inflection;
mod prefs;
mod spring;
mod theme_tokens;
mod tint;
mod tray;
mod ui;
mod ui_pages;
mod ui_settings;
mod updater;
mod winhttp;

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use jarvis_core::audio::{detect_active_call_from_mic, CoreAudioEngine, LoopbackSpectrum};
use jarvis_core::sysinfo::{detect_call_app, play_wav_async, SystemMetrics, SystemMonitor};
use jarvis_core::{
    get_battery_info, get_lock_keys_mask, get_network_info, is_fullscreen_with_policy,
    is_primary_monitor_fullscreen, is_windows_dnd_active, list_connected_bluetooth_devices,
    trim_process_working_set, windows_animations_enabled, BatteryInfo, FullscreenPolicy,
};
use windows_sys::Win32::Foundation::{BOOL, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMSBT_NONE, DWMWCP_DONOTROUND, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
    DWMWA_EXCLUDED_FROM_PEEK, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_BACK, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_MENU, VK_RETURN, VK_SHIFT,
    VK_V,
};
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetForegroundWindow,
    GetWindow, GetWindowLongPtrW, LoadCursorW, PeekMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, GWL_EXSTYLE, GWL_STYLE, GW_HWNDPREV,
    HWND_TOPMOST, IDC_ARROW, MSG, OBJID_WINDOW, PM_REMOVE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL,
    WDA_NONE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CHAR, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCPAINT, WM_QUIT, WM_RBUTTONUP, WNDCLASSW,
    WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_ACCEPTFILES, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    WS_VISIBLE,
};

use backend::BackendBridge;
use ffi::{rgba, GpuRenderer};
use local_ai::LocalAiProbe;
use notifications::NativeNotifWatcher;
use prefs::{format_vk_combo, parse_hotkey, FullscreenMode};
use tray::{
    TrayIcon, CMD_CHAT, CMD_EXPAND, CMD_MONITOR, CMD_QUIT, CMD_TUCK, CMD_UPDATE, WM_TRAY_ICON,
};
use ui::{HardwareSnapshot, NotchUi, UiAction, CANVAS_H, CANVAS_W};

const CF_UNICODETEXT_ID: u32 = 13;

#[derive(Clone, Copy, Debug)]
struct MonitorRect {
    x_px: i32,
    y_px: i32,
    w_px: i32,
    dpi_scale: f32,
    is_primary: bool,
}

#[derive(Default)]
struct WindowEvents {
    chars: Vec<char>,
    backspace: usize,
    enter: bool,
    paste: bool,
    escape: bool,
    scroll_delta: i32,
    right_click: bool,
    recorded_combo: Option<String>,
    dropped_files: Vec<String>,
    drag_hovering: Option<bool>,
    tray_menu_requested: bool,
    tray_toggle_requested: bool,
    dpi_changed: Option<(f32, RECT)>,
    display_changed: bool,
}

static WIN_EVENTS: OnceLock<Mutex<WindowEvents>> = OnceLock::new();
static FG_EVENT_DIRTY: AtomicBool = AtomicBool::new(true);
static ZORDER_DIRTY: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn win_event_cb(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread_id: u32,
    _event_time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND || event == EVENT_SYSTEM_MINIMIZEEND {
        FG_EVENT_DIRTY.store(true, Ordering::Release);
        ZORDER_DIRTY.store(true, Ordering::Release);
    } else if event == EVENT_OBJECT_LOCATIONCHANGE && id_object == OBJID_WINDOW {
        let fg = GetForegroundWindow();
        if !fg.is_null() && fg == hwnd {
            FG_EVENT_DIRTY.store(true, Ordering::Release);
        }
    }
}

/// Check if our topmost overlay actually lost top z-order before re-asserting HWND_TOPMOST.
fn is_topmost_zorder_lost(hwnd: HWND) -> bool {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOPMOST) == 0 {
            return true;
        }
        let prev = GetWindow(hwnd, GW_HWNDPREV);
        if prev.is_null() {
            return false;
        }
        // Only consider z-order lost if a non-topmost window somehow sits ahead of us
        // or a regular foreground app moved into the topmost band above us.
        let fg = GetForegroundWindow();
        if !fg.is_null() && fg == prev {
            return true;
        }
        let prev_ex = GetWindowLongPtrW(prev, GWL_EXSTYLE) as u32;
        (prev_ex & WS_EX_TOPMOST) == 0
    }
}

fn apply_dwm_borderless_attrs(h: HWND) {
    unsafe {
        let no_round = DWMWCP_DONOTROUND as u32;
        let no_border = DWMWA_COLOR_NONE;
        let no_backdrop = DWMSBT_NONE as u32;
        let excl_peek: i32 = 1;
        let no_trans: i32 = 1;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &no_round as *const _ as *const _,
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_BORDER_COLOR as u32,
            &no_border as *const _ as *const _,
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            &no_backdrop as *const _ as *const _,
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_EXCLUDED_FROM_PEEK as u32,
            &excl_peek as *const _ as *const _,
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            &no_trans as *const _ as *const _,
            size_of::<i32>() as u32,
        );
    }
}

fn events() -> &'static Mutex<WindowEvents> {
    WIN_EVENTS.get_or_init(|| Mutex::new(WindowEvents::default()))
}

extern "C" fn on_ole_drag_hover(hovering: i32) {
    if let Ok(mut q) = events().lock() {
        q.drag_hovering = Some(hovering != 0);
    }
}

extern "C" fn on_ole_drop_file(path_utf16: *const u16, len: u32) {
    if path_utf16.is_null() || len == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(path_utf16, len as usize) };
    let path = String::from_utf16_lossy(slice);
    if let Ok(mut q) = events().lock() {
        q.dropped_files.push(path);
    }
}

enum AudioCmd {
    SetVolume(f32),
    ToggleMicMute,
}

struct LiveHwState {
    metrics: SystemMetrics,
    battery: BatteryInfo,
    net_online: bool,
    spk_peak: f32,
    mic_peak: f32,
    bands: [f32; 6],
    master_vol: f32,
    master_muted: bool,
    call_active: bool,
    call_app: String,
    mic_muted: bool,
    primary_fullscreen: bool,
    lock_event: Option<(String, bool)>,
    toasts: Vec<(String, String, u32, u64)>,
}

impl Default for LiveHwState {
    fn default() -> Self {
        Self {
            metrics: SystemMetrics::default(),
            battery: BatteryInfo::default(),
            net_online: true,
            spk_peak: 0.0,
            mic_peak: 0.0,
            bands: [0.0; 6],
            master_vol: 0.5,
            master_muted: false,
            call_active: false,
            call_app: String::new(),
            mic_muted: false,
            primary_fullscreen: false,
            lock_event: None,
            toasts: Vec::new(),
        }
    }
}

unsafe extern "system" fn gpu_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE if wparam != 0 => return 0,
        WM_NCPAINT => return 0,
        WM_ERASEBKGND => return 1,
        WM_NCACTIVATE => return 1,
        WM_CHAR => {
            let code = wparam as u32;
            if code >= 0x20 && code != 0x7F {
                if let Some(ch) = char::from_u32(code) {
                    if let Ok(mut q) = events().lock() {
                        q.chars.push(ch);
                    }
                }
            }
            return 0;
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if let Ok(mut q) = events().lock() {
                if vk == VK_BACK {
                    q.backspace += 1;
                } else if vk == VK_RETURN {
                    q.enter = true;
                } else if vk == VK_ESCAPE {
                    q.escape = true;
                } else if vk == VK_V && key_down(VK_CONTROL) {
                    q.paste = true;
                }
                if let Some(combo) = format_vk_combo(
                    key_down(VK_CONTROL),
                    key_down(VK_MENU),
                    key_down(VK_SHIFT),
                    vk,
                ) {
                    q.recorded_combo = Some(combo);
                }
            }
            return 0;
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            if let Ok(mut q) = events().lock() {
                q.scroll_delta += delta;
            }
            return 0;
        }
        WM_RBUTTONUP => {
            if let Ok(mut q) = events().lock() {
                q.right_click = true;
            }
            return 0;
        }
        WM_DROPFILES => {
            let hdrop = wparam as HDROP;
            let count = DragQueryFileW(hdrop, u32::MAX, null_mut(), 0);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, null_mut(), 0);
                if len > 0 && len < 4096 {
                    let mut buf = vec![0u16; (len + 1) as usize];
                    DragQueryFileW(hdrop, i, buf.as_mut_ptr(), len + 1);
                    let path = String::from_utf16_lossy(&buf[..len as usize]);
                    if let Ok(mut q) = events().lock() {
                        q.dropped_files.push(path);
                    }
                }
            }
            DragFinish(hdrop);
            return 0;
        }
        WM_TRAY_ICON => {
            let ev = (lparam & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP {
                if let Ok(mut q) = events().lock() {
                    q.tray_menu_requested = true;
                }
            } else if ev == WM_LBUTTONDBLCLK {
                if let Ok(mut q) = events().lock() {
                    q.tray_toggle_requested = true;
                }
            }
            return 0;
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam >> 16) & 0xFFFF) as f32;
            let scale = (new_dpi / 96.0).max(1.0);
            if lparam != 0 {
                let suggested = *(lparam as *const RECT);
                if let Ok(mut q) = events().lock() {
                    q.dpi_changed = Some((scale, suggested));
                }
            }
            return 0;
        }
        WM_DISPLAYCHANGE => {
            if let Ok(mut q) = events().lock() {
                q.display_changed = true;
            }
            return 0;
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn key_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn find_repo_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..6 {
            if let Some(dir) = cur {
                if dir.join("assets").join("fonts").is_dir() || dir.join("fonts").is_dir() {
                    return dir;
                }
                cur = dir.parent().map(|p| p.to_path_buf());
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn find_fonts_dir() -> Option<PathBuf> {
    let root = find_repo_root();
    let p1 = root.join("assets").join("fonts");
    if p1.is_dir() {
        return Some(p1);
    }
    let p2 = root.join("fonts");
    if p2.is_dir() {
        return Some(p2);
    }
    None
}

fn cache_wav(name: &str) -> String {
    let p = find_repo_root().join(".cache").join(name);
    if p.is_file() {
        p.to_string_lossy().to_string()
    } else {
        PathBuf::from(".cache").join(name).to_string_lossy().to_string()
    }
}

unsafe extern "system" fn enum_mon_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam as *mut Vec<MonitorRect>);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(hmon, &mut mi) != 0 {
        let mut dpix: u32 = 96;
        let mut dpiy: u32 = 96;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpix, &mut dpiy);
        let scale = (dpix as f32 / 96.0).max(1.0);
        list.push(MonitorRect {
            x_px: mi.rcMonitor.left,
            y_px: mi.rcMonitor.top,
            w_px: mi.rcMonitor.right - mi.rcMonitor.left,
            dpi_scale: scale,
            is_primary: (mi.dwFlags & 1) != 0,
        });
    }
    1
}

fn enumerate_monitors() -> Vec<MonitorRect> {
    let mut list: Vec<MonitorRect> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null_mut(),
            Some(enum_mon_cb),
            &mut list as *mut _ as LPARAM,
        );
    }
    if list.is_empty() {
        list.push(MonitorRect {
            x_px: 0,
            y_px: 0,
            w_px: 1920,
            dpi_scale: 1.0,
            is_primary: true,
        });
    }
    list.sort_by(|a, b| b.is_primary.cmp(&a.is_primary).then(a.x_px.cmp(&b.x_px)));
    list
}

fn apply_overlay_styles(hwnd: HWND, ignore_cursor: bool, allow_activate: bool) {
    unsafe {
        let cur_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let vis_bit = cur_style & (WS_VISIBLE as isize);
        let desired_style: isize =
            ((WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN) as isize) | vis_bit;

        let cur_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        // NOTE: On Windows, WS_EX_TRANSPARENT only passes clicks through to other processes
        // when paired with WS_EX_LAYERED! Omitting WS_EX_LAYERED causes the 920x540 canvas
        // to intercept clicks surrounding the notch.
        let click_through_bits = if ignore_cursor {
            WS_EX_TRANSPARENT | WS_EX_LAYERED
        } else {
            0
        };
        let desired_ex: isize = (WS_EX_TOOLWINDOW
            | WS_EX_TOPMOST
            | WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_ACCEPTFILES
            | if allow_activate { 0 } else { WS_EX_NOACTIVATE }
            | click_through_bits) as isize;

        let style_changed = cur_style != desired_style;
        if style_changed {
            SetWindowLongPtrW(hwnd, GWL_STYLE, desired_style);
        }
        if cur_ex != desired_ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired_ex);
        }
        if style_changed {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }
}

fn set_clipboard_text(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(null_mut()) != 0 {
            EmptyClipboard();
            let hmem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
            if !hmem.is_null() {
                let ptr = GlobalLock(hmem) as *mut u16;
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                    GlobalUnlock(hmem);
                    SetClipboardData(CF_UNICODETEXT_ID, hmem);
                }
            }
            CloseClipboard();
        }
    }
}

fn get_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT_ID);
        let mut out = None;
        if !h.is_null() {
            let ptr = GlobalLock(h) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 4096 {
                    len += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

fn local_clock_strings(use_24h: bool) -> (String, String, String) {
    unsafe {
        let mut st = zeroed();
        GetLocalTime(&mut st);
        let (time_s, time_short) = if use_24h {
            let s = format!("{:02}:{:02}", st.wHour, st.wMinute);
            (s.clone(), s)
        } else {
            let ampm = if st.wHour >= 12 { "PM" } else { "AM" };
            let h12 = match st.wHour % 12 {
                0 => 12,
                v => v,
            };
            (format!("{h12}:{:02} {ampm}", st.wMinute), format!("{h12}:{:02}", st.wMinute))
        };
        let dow = match st.wDayOfWeek {
            0 => "Sunday",
            1 => "Monday",
            2 => "Tuesday",
            3 => "Wednesday",
            4 => "Thursday",
            5 => "Friday",
            _ => "Saturday",
        };
        let mon = match st.wMonth {
            1 => "January",
            2 => "February",
            3 => "March",
            4 => "April",
            5 => "May",
            6 => "June",
            7 => "July",
            8 => "August",
            9 => "September",
            10 => "October",
            11 => "November",
            _ => "December",
        };
        let ord = match (st.wDay % 10, st.wDay % 100) {
            (1, d) if d != 11 => "st",
            (2, d) if d != 12 => "nd",
            (3, d) if d != 13 => "rd",
            _ => "th",
        };
        (time_s, time_short, format!("{dow}, {}{ord} {mon} {}", st.wDay, st.wYear))
    }
}

fn open_url(url: &str) {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.contains(['\r', '\n', '\0']) {
        return;
    }
    let low = trimmed.to_ascii_lowercase();
    let is_web = low.starts_with("https://") || low.starts_with("http://");
    if !is_web {
        // Only allow opening existing non-executable local files (never ms-msdt:, .exe, .bat, .ps1, .lnk, etc.)
        let p = std::path::Path::new(trimmed);
        if !p.is_file() {
            return;
        }
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        const BLOCKED_EXTS: &[&str] = &[
            "exe", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "msi", "msp",
            "scr", "com", "hta", "lnk", "reg", "pif", "cpl", "wsf", "wsh", "jar",
        ];
        if BLOCKED_EXTS.contains(&ext.as_str()) {
            return;
        }
    }
    let wide: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    let op: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(null_mut(), op.as_ptr(), wide.as_ptr(), null_mut(), null_mut(), SW_SHOWNORMAL);
    }
}

fn apply_startup_boot(enable: bool) {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let exe_str = exe.to_string_lossy().to_string();
    let args: Vec<String> = if enable {
        vec![
            "add".into(),
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run".into(),
            "/v".into(),
            "NotchFly".into(),
            "/t".into(),
            "REG_SZ".into(),
            "/d".into(),
            format!("\"{exe_str}\""),
            "/f".into(),
        ]
    } else {
        vec![
            "delete".into(),
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run".into(),
            "/v".into(),
            "NotchFly".into(),
            "/f".into(),
        ]
    };
    let _ = std::process::Command::new("reg.exe")
        .creation_flags(0x0800_0000)
        .args(args)
        .spawn();
}

fn hotkey_pressed(spec: &str, ctrl: bool, alt: bool, shift: bool) -> bool {
    if let Some((rc, ra, rs, vk)) = parse_hotkey(spec) {
        ctrl == rc && alt == ra && shift == rs && key_down(vk)
    } else {
        false
    }
}

/// Dedicated background hardware telemetry thread so NOTHING blocks the 120–240Hz GPU render loop!
fn spawn_hardware_thread(
    hwnd_raw: isize,
    stop_flag: Arc<AtomicBool>,
    hw_shared: Arc<Mutex<LiveHwState>>,
    audio_rx: mpsc::Receiver<AudioCmd>,
) {
    thread::spawn(move || {
        let audio = CoreAudioEngine::new();
        let spectrum = LoopbackSpectrum::start();
        let mut sysmon = SystemMonitor::new();

        let mut last_slow = Instant::now() - Duration::from_secs(2);
        let mut last_bt = Instant::now() - Duration::from_secs(5);
        let mut last_fs = Instant::now();
        let mut last_trim = Instant::now();

        let mut prev_charging: Option<bool> = None;
        let mut prev_online: Option<bool> = None;
        let mut prev_bt: Option<Vec<String>> = None;
        let mut prev_lock_mask: Option<u32> = None;

        while !stop_flag.load(Ordering::Relaxed) {
            // Drain instant audio commands from UI
            while let Ok(cmd) = audio_rx.try_recv() {
                match cmd {
                    AudioCmd::SetVolume(v) => audio.set_master_volume(v),
                    AudioCmd::ToggleMicMute => {
                        let _ = audio.toggle_mic_mute();
                    }
                }
            }

            let spk_peak = audio.render_peak();
            let mic_peak = audio.capture_peak();
            let bands6 = spectrum.bands6();
            let (master_vol, master_muted) = audio.master_volume();
            let mic_muted = audio.mic_muted();

            let mut new_toasts: Vec<(String, String, u32, u64)> = Vec::new();

            // Lock keys -> compact 104x24 micro-pill (never a giant toast!)
            let mut lock_ev: Option<(String, bool)> = None;
            let lmask = get_lock_keys_mask();
            if let Some(pm) = prev_lock_mask {
                if (lmask & 1) != (pm & 1) {
                    let on = (lmask & 1) != 0;
                    lock_ev = Some((if on { "CAPS ON".into() } else { "CAPS OFF".into() }, on));
                } else if (lmask & 2) != (pm & 2) {
                    let on = (lmask & 2) != 0;
                    lock_ev = Some((if on { "NUM ON".into() } else { "NUM OFF".into() }, on));
                }
            }
            prev_lock_mask = Some(lmask);

            let now = Instant::now();

            // Update fast audio fields immediately
            if let Ok(mut g) = hw_shared.lock() {
                g.spk_peak = spk_peak;
                g.mic_peak = mic_peak;
                g.bands = bands6;
                g.master_vol = master_vol;
                g.master_muted = master_muted;
                g.mic_muted = mic_muted;
                if let Some(le) = lock_ev {
                    g.lock_event = Some(le);
                }
                if !new_toasts.is_empty() {
                    g.toasts.extend(new_toasts.drain(..));
                }
            }

            // Fullscreen check every 450ms (off UI thread!)
            if now.duration_since(last_fs) >= Duration::from_millis(450) {
                last_fs = now;
                let fs = is_primary_monitor_fullscreen(hwnd_raw);
                if let Ok(mut g) = hw_shared.lock() {
                    g.primary_fullscreen = fs;
                }
            }

            // Slow 1.1s telemetry (CPU/RAM/Disk, Battery, Network, Active Call)
            if now.duration_since(last_slow) >= Duration::from_millis(1100) {
                last_slow = now;
                let metrics = sysmon.sample();
                let batt = get_battery_info();
                if batt.present != 0 {
                    let chg = batt.charging != 0;
                    if let Some(pc) = prev_charging {
                        if chg && !pc {
                            new_toasts.push((
                                format!("Charging · {}%", batt.percent),
                                "Power adapter connected".into(),
                                rgba(48, 209, 88, 255),
                                3,
                            ));
                        }
                    }
                    if !chg && batt.percent <= 20 && batt.percent > 0 && prev_charging != Some(false) {
                        new_toasts.push((
                            format!("Low Battery · {}%", batt.percent),
                            "Connect charger soon".into(),
                            rgba(255, 69, 58, 255),
                            4,
                        ));
                    }
                    prev_charging = Some(chg);
                }

                let net = get_network_info();
                let online = net.online != 0;
                if let Some(po) = prev_online {
                    if online != po {
                        new_toasts.push((
                            if online { "Connected".into() } else { "Offline".into() },
                            "Network status".into(),
                            if online { rgba(48, 209, 88, 255) } else { rgba(255, 69, 58, 255) },
                            3,
                        ));
                    }
                }
                prev_online = Some(online);

                let app = detect_active_call_from_mic(detect_call_app).unwrap_or_default();
                let call_active = !app.is_empty();

                if let Ok(mut g) = hw_shared.lock() {
                    g.metrics = metrics;
                    g.battery = batt;
                    g.net_online = online;
                    g.call_active = call_active;
                    g.call_app = app;
                    if !new_toasts.is_empty() {
                        g.toasts.extend(new_toasts.drain(..));
                    }
                }
            }

            // Bluetooth scan every 4.5s (NEVER blocks render thread anymore!)
            if now.duration_since(last_bt) >= Duration::from_millis(4500) {
                last_bt = now;
                let cur_bt = list_connected_bluetooth_devices();
                if let Some(prev) = &prev_bt {
                    if let Some(added) = cur_bt.iter().find(|n| !prev.contains(n)) {
                        new_toasts.push((added.clone(), "Bluetooth connected".into(), rgba(10, 132, 255, 255), 3));
                    } else if let Some(rem) = prev.iter().find(|n| !cur_bt.contains(n)) {
                        new_toasts.push((rem.clone(), "Bluetooth disconnected".into(), rgba(255, 159, 10, 255), 3));
                    }
                }
                prev_bt = Some(cur_bt);
                if !new_toasts.is_empty() {
                    if let Ok(mut g) = hw_shared.lock() {
                        g.toasts.extend(new_toasts.drain(..));
                    }
                }
            }

            if now.duration_since(last_trim) >= Duration::from_secs(60) {
                last_trim = now;
                trim_process_working_set();
            }

            thread::sleep(Duration::from_millis(8));
        }
    });
}

fn main() {
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *mut c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> *mut c_void;
    }

    let _mutex = unsafe {
        let name: Vec<u16> = "Global\\JARVISGpuNotch_v3\0".encode_utf16().collect();
        let h = CreateMutexW(null_mut(), 0, name.as_ptr());
        if windows_sys::Win32::Foundation::GetLastError() == 183 {
            return;
        }
        h
    };

    unsafe {
        timeBeginPeriod(1);
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut monitors = enumerate_monitors();
    let mut mon_idx: usize = 0;
    let cur_mon = monitors[mon_idx];

    let win_w_px = (CANVAS_W * cur_mon.dpi_scale).round() as i32;
    let win_h_px = (CANVAS_H * cur_mon.dpi_scale).round() as i32;
    let win_x_px = cur_mon.x_px + (cur_mon.w_px - win_w_px) / 2;
    let win_y_px = cur_mon.y_px;

    let hwnd: HWND = unsafe {
        let hinst = GetModuleHandleW(null_mut());
        let cls_name: Vec<u16> = "JARVISGpuNotchWnd\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(gpu_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null_mut(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let title: Vec<u16> = "\0".encode_utf16().collect();
        let h = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE
                | WS_EX_TRANSPARENT
                | WS_EX_LAYERED,
            cls_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            win_x_px,
            win_y_px,
            win_w_px,
            win_h_px,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        );
        assert!(!h.is_null(), "Failed to create DirectComposition Notch HWND");

        apply_dwm_borderless_attrs(h);
        let _ = SetWindowDisplayAffinity(h, WDA_NONE);
        DragAcceptFiles(h, 1);
        ShowWindow(h, SW_SHOWNOACTIVATE);
        h
    };

    // Event-driven foreground/location WinEventHooks (zero polling for Workstream H!)
    let hook_fg: HWINEVENTHOOK = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(win_event_cb),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    let hook_min: HWINEVENTHOOK = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_MINIMIZEEND,
            EVENT_SYSTEM_MINIMIZEEND,
            null_mut(),
            Some(win_event_cb),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    let hook_loc: HWINEVENTHOOK = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            null_mut(),
            Some(win_event_cb),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };

    let mut gfx = GpuRenderer::new(
        hwnd as *mut c_void,
        CANVAS_W as u32,
        CANVAS_H as u32,
        cur_mon.dpi_scale,
    )
    .expect("Failed to initialize C++ Direct2D/DirectComposition GPU renderer");

    // Register native OLE IDropTarget for instant file drag-hover auto-open & multi-file drops!
    let _ = gfx.register_drop_target(on_ole_drag_hover, on_ole_drop_file);

    // Load bundled Apple SF Pro Display & SF Pro Text fonts privately into DirectWrite!
    if let Some(fdir) = find_fonts_dir() {
        let _loaded = gfx.load_fonts_dir(&fdir);
    }

    let tray = TrayIcon::new(hwnd);

    // Background threads (ZERO blocking on the render loop!)
    let stop_flag = Arc::new(AtomicBool::new(false));
    let hw_shared = Arc::new(Mutex::new(LiveHwState::default()));
    let (audio_tx, audio_rx) = mpsc::channel::<AudioCmd>();
    spawn_hardware_thread(hwnd as isize, Arc::clone(&stop_flag), Arc::clone(&hw_shared), audio_rx);

    let mut ui = NotchUi::new();
    let bridge = BackendBridge::start();
    let local_ai_probe = LocalAiProbe::start();
    let notif_watcher = NativeNotifWatcher::start();
    let ctx_watcher = app_context::AppContextWatcher::start(hwnd as isize);
    let weather_watcher = native_weather::WeatherWatcher::start(ui.prefs.general.city.clone());
    let media_watcher = native_media::NativeMediaWatcher::start();
    let mut lyrics_watcher = native_lyrics::LyricsWatcher::new();
    let vocal_watcher = vocal_inflection::VocalInflectionWatcher::start();
    let airdrop_server = native_airdrop::AirDropServer::start();
    let activities_server = activities::LiveActivitiesServer::start(ui.prefs.general.live_activities_api);
    let mut voice_engine = native_voice::NativeVoiceEngine::new();
    let wake_listener = native_voice::NativeWakeListener::start(
        ui.prefs.general.wake_word,
        ui.prefs.general.neural_wake_word,
        ui.prefs.general.wake_threshold,
        ui.prefs.general.wake_patience,
    );
    let fast_cmd_audio = CoreAudioEngine::new();
    let update_msg: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let mut last_cover_seq: u64 = 0;
    let mut last_gsmtc_cover_seq: u64 = 0;
    let mut prev_lbtn = false;
    let mut prev_hk: [bool; 9] = [false; 9];
    let mut prev_hold_ask = false;
    let mut prev_voice_rec = false;
    let mut pre_duck_vol: Option<f32> = None;
    let mut prev_hk_esc = false;
    let mut prev_fg: isize = 0;

    let mut fs_hidden = false;
    let mut fs_consec: u8 = 0;
    let mut fs_event_raw = false;
    let mut fs_enter_since: Option<Instant> = None;
    let mut passive_active = false;
    let mut passive_painted = false;
    let mut idle_clean_frames: u8 = 0;
    let mut last_ignore = true;
    let mut last_allow_act = false;
    let mut drag_started_outside = false;
    let mut barge_speech_since: Option<Instant> = None;
    let mut cached_win_anims = windows_animations_enabled();
    let mut last_win_anims_poll = Instant::now();
    let mut companion_items: std::collections::HashMap<String, native_airdrop::IncomingCompanionItem> =
        std::collections::HashMap::new();
    let mut last_shelf_count: usize = usize::MAX;

    let mut msg: MSG = unsafe { zeroed() };
    let mut running = true;

    while running {
        unsafe {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    running = false;
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !running {
            break;
        }

        // Snapshot latest hardware state in <0.005 ms (zero blocking!)
        let (hw_snap, primary_fs) = {
            let mut toasts_out = Vec::new();
            let mut lock_out = None;
            let mut snap = HardwareSnapshot::default();
            let mut pfs = false;
            if let Ok(mut g) = hw_shared.lock() {
                snap.metrics = g.metrics;
                snap.battery = g.battery;
                snap.net_online = g.net_online;
                snap.spk_peak = g.spk_peak;
                snap.mic_peak = g.mic_peak;
                snap.bands = g.bands;
                snap.master_vol = g.master_vol;
                snap.master_muted = g.master_muted;
                snap.call_active = g.call_active;
                snap.call_app = g.call_app.clone();
                snap.mic_muted = g.mic_muted;
                pfs = g.primary_fullscreen;
                lock_out = g.lock_event.take();
                toasts_out.append(&mut g.toasts);
            }
            if let Some((lbl, on)) = lock_out {
                ui.push_lock_key(lbl, on);
            }
            for (t, s, c, d) in toasts_out {
                ui.push_toast(t, s, c, d);
            }
            (snap, pfs)
        };

        // Drain Phase 2 native Windows Notification & OTP events
        if let Some(ev) = notif_watcher.pop_event() {
            if let Some(otp) = ev.otp {
                ui.push_native_otp(otp, ev.title);
            } else if !ev.title.is_empty() {
                ui.push_toast(ev.title, ev.body, rgba(10, 132, 255, 255), 4);
            }
        }

        // Drain Phase 4 release updater toast if ready
        if let Some(u_txt) = update_msg.lock().ok().and_then(|mut g| g.take()) {
            let avail = u_txt.contains("available");
            let tag = u_txt
                .split_whitespace()
                .find(|w| w.starts_with('v') || w.starts_with('V'))
                .map(|w| w.trim_matches(|c: char| c == '(' || c == ')').to_string())
                .unwrap_or_else(|| updater::CURRENT_VERSION.to_string());
            ui.on_update_result(tag, avail, u_txt.clone());
            ui.push_toast("NotchFly Updater", u_txt, rgba(48, 209, 88, 255), 4);
        }

        // Drain AirDrop legacy received file notifications + Workstream G Mobile Companion v2 items
        airdrop_server.set_v2_config(
            ui.prefs.general.mobile_companion_v2,
            ui.prefs.general.companion_max_mb,
        );
        if ui.drop_files.len() != last_shelf_count {
            last_shelf_count = ui.drop_files.len();
            let paths: Vec<String> = ui.drop_files.iter().map(|f| f.path.clone()).collect();
            airdrop_server.sync_dropzone_shelf(&paths);
        }
        if let Some(fname) = airdrop_server.pop_received() {
            ui.push_toast("AirDrop Received", format!("Saved {fname} to Downloads"), rgba(48, 209, 88, 255), 4);
            if ui.prefs.customization.sound_effects {
                play_wav_async(&cache_wav("ping.wav"));
            }
        }
        if let Some(clip_txt) = airdrop_server.pop_clipboard_push() {
            set_clipboard_text(&clip_txt);
        }
        while let Some(item) = airdrop_server.pop_incoming_item() {
            let actions = match item.kind {
                native_airdrop::CompanionItemKind::File => vec![
                    activities::ActivityAction { id: "open".into(), label: "Open".into(), style: "primary".into() },
                    activities::ActivityAction { id: "copy".into(), label: "Copy".into(), style: "secondary".into() },
                    activities::ActivityAction { id: "save_to".into(), label: "Save to...".into(), style: "secondary".into() },
                ],
                native_airdrop::CompanionItemKind::Link => vec![
                    activities::ActivityAction { id: "open".into(), label: "Open".into(), style: "primary".into() },
                    activities::ActivityAction { id: "copy".into(), label: "Copy".into(), style: "secondary".into() },
                ],
                _ => vec![
                    activities::ActivityAction { id: "copy".into(), label: "Copy".into(), style: "primary".into() },
                ],
            };
            activities_server.push_internal(
                &item.id,
                activities::ActivityPayload {
                    v: 1,
                    source: "mobile-companion".into(),
                    kind: activities::ActivityKind::Download,
                    title: item.title.clone(),
                    subtitle: item.subtitle.clone(),
                    icon: None,
                    progress: Some(1.0),
                    accent: Some("#30D158".into()),
                    priority: 65,
                    ttl: 45,
                    actions,
                    callback_url: None,
                },
            );
            companion_items.insert(item.id.clone(), item);
            if ui.prefs.customization.sound_effects {
                play_wav_async(&cache_wav("ping.wav"));
            }
        }

        // Sync hands-free "JARVIS" / "Hey JARVIS" wake-word listener (active even during voice chat!)
        // Suppress self-triggering while recording OR while JARVIS TTS is speaking (unless barge-in is enabled).
        let tts_now = bridge.snapshot().tts_speaking;
        wake_listener.set_enabled(ui.prefs.general.wake_word && !hw_snap.mic_muted);
        wake_listener.set_neural_mode(ui.prefs.general.neural_wake_word);
        wake_listener.set_paused(voice_engine.is_recording() || tts_now);

        // Echo-aware Barge-In (Workstream E): if user speaks clearly above WASAPI speaker reference
        // for > 200ms while TTS is speaking, immediately abort TTS and switch to Listening!
        if tts_now && ui.prefs.general.tts_barge_in && !voice_engine.is_recording() && !hw_snap.mic_muted {
            let echo_thresh = 0.048 + hw_snap.spk_peak * 0.65;
            if hw_snap.mic_peak > echo_thresh {
                let since = barge_speech_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_millis(200) {
                    barge_speech_since = None;
                    local_ai::stop_tts_async();
                    if ui.mode != ui::PanelMode::Voice {
                        ui.start_compact_wake_listening();
                    } else {
                        ui.voice_listening = true;
                        ui.voice_status_text = "Listening... (interrupted)".into();
                    }
                    ui.speak_next_reply = ui.prefs.general.speak_reply;
                    voice_engine.start_vad_recording(ui.prefs.general.groq_key.clone(), ui.voice_polish_style);
                }
            } else {
                barge_speech_since = None;
            }
        } else {
            barge_speech_since = None;
        }
        if wake_listener.take_wake() && !voice_engine.is_recording() {
            // Hands-free wake word opens compact music-sized Listening pill with blue icon!
            ui.start_compact_wake_listening();
            ui.speak_next_reply = ui.prefs.general.speak_reply;
            if ui.prefs.general.duck_audio && pre_duck_vol.is_none() {
                pre_duck_vol = Some(hw_snap.master_vol);
                let _ = audio_tx.send(AudioCmd::SetVolume((hw_snap.master_vol * 0.25).min(0.22)));
            }
            voice_engine.start_vad_recording(ui.prefs.general.groq_key.clone(), ui.voice_polish_style);
            if ui.prefs.customization.sound_effects {
                play_wav_async(&cache_wav("ping.wav"));
            }
        }

        // Drain Native VoiceOS Whisper outcomes
        if let Some(out) = voice_engine.pop_outcome() {
            ui.voice_listening = false;
            ui.voice_is_dictating = false;
            if let Some(vol) = pre_duck_vol.take() {
                let _ = audio_tx.send(AudioCmd::SetVolume(vol));
            }
            if let Some(err) = out.error {
                ui.voice_status_text = err.clone();
                ui.push_toast("VoiceOS", err, rgba(255, 159, 10, 255), 4);
            } else if !out.text.is_empty() {
                ui.voice_history.insert(0, out.text.clone());
                ui.voice_history.truncate(20);
                if out.is_dictate {
                    set_clipboard_text(&out.text);
                    native_voice::inject_ctrl_v();
                    ui.push_toast("Dictated", out.text, rgba(48, 209, 88, 255), 2);
                } else if ui.try_voice_permission_command(&out.text, &bridge) {
                    // Resolved pending Permission Gate via voice ("confirm" / "cancel")
                } else {
                    ui.voice_status_text = format!("“{}”", out.text);
                    ui.dispatch_chat_prompt(out.text, &bridge, &hw_snap, &fast_cmd_audio);
                }
            }
        }

        // Cursor in logical DIPs relative to active monitor canvas (computed before scroll handling)
        let m = monitors[mon_idx];
        let win_x_dip = (m.x_px as f32 / m.dpi_scale) + ((m.w_px as f32 / m.dpi_scale) - CANVAS_W) * 0.5;
        let win_y_dip = m.y_px as f32 / m.dpi_scale;
        let mut pt: POINT = unsafe { zeroed() };
        unsafe { GetCursorPos(&mut pt) };
        let mx = (pt.x as f32 / m.dpi_scale) - win_x_dip;
        let my = (pt.y as f32 / m.dpi_scale) - win_y_dip;

        // Drain window events (typing, keybind recording, scroll, right-click, drag-drop, tray menu)
        let mut tray_cmd: u32 = 0;
        let mut right_clicked = false;
        let mut enter_action = UiAction::None;
        let mut pending_dpi: Option<(f32, RECT)> = None;
        let mut pending_display_change = false;
        if let Ok(mut q) = events().lock() {
            pending_dpi = q.dpi_changed.take();
            if q.display_changed {
                q.display_changed = false;
                pending_display_change = true;
            }
            if let Some(hov) = q.drag_hovering.take() {
                ui.on_drag_hover(hov);
            }
            for fp in q.dropped_files.drain(..) {
                ui.on_file_dropped(fp);
            }
            if q.scroll_delta != 0 {
                let d = q.scroll_delta;
                q.scroll_delta = 0;
                ui.on_scroll(d, mx, my);
            }
            if q.right_click {
                q.right_click = false;
                right_clicked = true;
            }
            if let Some(combo) = q.recorded_combo.take() {
                if ui.recording_kb.is_some() {
                    let _ = ui.on_key_combo_recorded(combo);
                    q.chars.clear();
                }
            }
            for ch in q.chars.drain(..) {
                if ui.wants_keyboard() && ui.recording_kb.is_none() {
                    ui.on_char_input(ch);
                }
            }
            for _ in 0..q.backspace {
                if ui.wants_keyboard() {
                    ui.on_backspace();
                }
            }
            q.backspace = 0;
            if q.paste {
                q.paste = false;
                if ui.wants_keyboard() && ui.recording_kb.is_none() {
                    if let Some(clip) = get_clipboard_text() {
                        ui.on_paste(&clip);
                    }
                }
            }
            if q.enter {
                q.enter = false;
                if ui.wants_keyboard() && ui.recording_kb.is_none() {
                    enter_action = ui.on_enter(&bridge, &hw_snap, &fast_cmd_audio);
                }
            }
            if q.escape {
                q.escape = false;
                ui.handle_esc();
            }
            if q.tray_toggle_requested {
                q.tray_toggle_requested = false;
                ui.toggle_hud();
            }
            if q.tray_menu_requested {
                q.tray_menu_requested = false;
                tray_cmd = 1;
            }
        }
        match enter_action {
            UiAction::CopyText(t) => set_clipboard_text(&t),
            UiAction::UpdateCity(c) => weather_watcher.set_city(c),
            UiAction::NeedsWindowFocus(true) => {
                apply_overlay_styles(hwnd, false, true);
                unsafe { SetForegroundWindow(hwnd) };
            }
            _ => {}
        }

        if tray_cmd == 1 {
            match tray.show_context_menu() {
                CMD_EXPAND => ui.toggle_hud(),
                CMD_CHAT => {
                    ui.open_chat();
                    apply_overlay_styles(hwnd, false, true);
                    unsafe { SetForegroundWindow(hwnd) };
                }
                CMD_MONITOR => {
                    let mons = enumerate_monitors();
                    if !mons.is_empty() {
                        monitors = mons;
                        mon_idx = (mon_idx + 1) % monitors.len();
                        let nm = monitors[mon_idx];
                        let nw = (CANVAS_W * nm.dpi_scale).round() as i32;
                        let nh = (CANVAS_H * nm.dpi_scale).round() as i32;
                        let nx = nm.x_px + (nm.w_px - nw) / 2;
                        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, nx, nm.y_px, nw, nh, SWP_NOACTIVATE) };
                        gfx.resize(CANVAS_W as u32, CANVAS_H as u32, nm.dpi_scale);
                    }
                }
                CMD_TUCK => {
                    ui.prefs.customization.auto_hide_idle = !ui.prefs.customization.auto_hide_idle;
                    ui.prefs.save();
                }
                CMD_UPDATE => updater::check_latest_release_async(Arc::clone(&update_msg)),
                CMD_QUIT => {
                    break;
                }
                _ => {}
            }
        }

        // Album art upload from native WinRT GSMTC (highest priority, real album art!)
        if let Some((seq, bytes)) = media_watcher.take_cover_update() {
            if seq != last_gsmtc_cover_seq {
                last_gsmtc_cover_seq = seq;
                gfx.upload_album_art(&bytes);
            }
        }
        // Fallback album art upload from optional HTTP bridge
        if let Some((seq, bytes)) = bridge.take_cover_update() {
            if seq != last_cover_seq && last_gsmtc_cover_seq == 0 {
                last_cover_seq = seq;
                gfx.upload_album_art(&bytes);
            }
        }

        let be = bridge.snapshot();
        let local_ai = local_ai_probe.snapshot();

        // Global customizable hotkeys (paused while recording a new shortcut!)
        if ui.recording_kb.is_none() {
            let ctrl = key_down(VK_CONTROL);
            let alt = key_down(VK_MENU);
            let shift = key_down(VK_SHIFT);

            let kb = ui.prefs.keybinds.clone();
            let checks = [
                hotkey_pressed(&kb.dashboard, ctrl, alt, shift),
                hotkey_pressed(&kb.voice, ctrl, alt, shift),
                hotkey_pressed(&kb.spotlight, ctrl, alt, shift),
                hotkey_pressed(&kb.settings, ctrl, alt, shift),
                hotkey_pressed(&kb.dropzone, ctrl, alt, shift),
                hotkey_pressed(&kb.quick_memo, ctrl, alt, shift),
                hotkey_pressed(&kb.mute_voice, ctrl, alt, shift),
                hotkey_pressed(&kb.dictate_toggle, ctrl, alt, shift),
                hotkey_pressed(&kb.repaste, ctrl, alt, shift),
            ];
            if checks[0] && !prev_hk[0] { ui.toggle_hud(); }
            // Ask J.A.R.V.I.S. hotkey (default Ctrl+Alt+Space) -> same sleek compact Listening pill as Dictate / Wake Word!
            if checks[1] && !prev_hk[1] {
                if voice_engine.is_recording() {
                    ui.voice_listening = false;
                    ui.voice_is_dictating = false;
                    voice_engine.stop_recording();
                } else {
                    ui.start_compact_wake_listening();
                    ui.speak_next_reply = ui.prefs.general.speak_reply;
                    if ui.prefs.general.duck_audio && pre_duck_vol.is_none() {
                        pre_duck_vol = Some(hw_snap.master_vol);
                        let _ = audio_tx.send(AudioCmd::SetVolume((hw_snap.master_vol * 0.25).min(0.22)));
                    }
                    voice_engine.start_vad_recording(ui.prefs.general.groq_key.clone(), ui.voice_polish_style);
                    bridge.post_async("/voice-toggle", "{}".to_string());
                    if ui.prefs.customization.sound_effects {
                        play_wav_async(&cache_wav("ping.wav"));
                    }
                }
            }
            // Hold-to-Ask J.A.R.V.I.S. Key (default Right Alt / Right Ctrl / Caps Lock / F8) -> Compact Notch Pill!
            let hold_vk: Option<u16> = match ui.prefs.keybinds.dictate_hold {
                prefs::HoldKey::RightAlt => Some(0xA5),
                prefs::HoldKey::RightCtrl => Some(0xA3),
                prefs::HoldKey::CapsLock => Some(0x14),
                prefs::HoldKey::F8 => Some(0x77),
                prefs::HoldKey::Disabled => None,
            };
            let hold_now = hold_vk.map(key_down).unwrap_or(false);
            if hold_now && !prev_hold_ask && !voice_engine.is_recording() {
                ui.start_compact_wake_listening();
                ui.speak_next_reply = ui.prefs.general.speak_reply;
                if ui.prefs.general.duck_audio && pre_duck_vol.is_none() {
                    pre_duck_vol = Some(hw_snap.master_vol);
                    let _ = audio_tx.send(AudioCmd::SetVolume((hw_snap.master_vol * 0.25).min(0.22)));
                }
                voice_engine.start_recording(ui.prefs.general.groq_key.clone(), ui.voice_polish_style, false);
                if ui.prefs.customization.sound_effects {
                    play_wav_async(&cache_wav("ping.wav"));
                }
            } else if !hold_now && prev_hold_ask && voice_engine.is_recording() {
                ui.voice_listening = false;
                voice_engine.stop_recording();
            }
            prev_hold_ask = hold_now;
            if checks[2] && !prev_hk[2] {
                ui.open_spotlight();
                apply_overlay_styles(hwnd, false, true);
                unsafe { SetForegroundWindow(hwnd) };
            }
            if checks[3] && !prev_hk[3] { ui.open_settings(1); }
            if checks[4] && !prev_hk[4] { ui.open_dropzone(); }
            if checks[5] && !prev_hk[5] {
                ui.open_quick_memo();
                apply_overlay_styles(hwnd, false, true);
                unsafe { SetForegroundWindow(hwnd) };
            }
            if checks[6] && !prev_hk[6] {
                let _ = audio_tx.send(AudioCmd::ToggleMicMute);
            }
            // VoiceOS Dictation toggle (default Ctrl+Shift+D) -> compact dictation pill
            if checks[7] && !prev_hk[7] {
                if voice_engine.is_recording() {
                    ui.voice_listening = false;
                    ui.voice_is_dictating = false;
                    voice_engine.stop_recording();
                } else {
                    ui.start_compact_dictate();
                    if ui.prefs.general.duck_audio && pre_duck_vol.is_none() {
                        pre_duck_vol = Some(hw_snap.master_vol);
                        let _ = audio_tx.send(AudioCmd::SetVolume((hw_snap.master_vol * 0.25).min(0.22)));
                    }
                    voice_engine.start_recording(ui.prefs.general.groq_key.clone(), ui.voice_polish_style, true);
                    if ui.prefs.customization.sound_effects {
                        play_wav_async(&cache_wav("ping.wav"));
                    }
                }
            }
            // Re-Paste Last Transcript (default Alt+Shift+Z)
            if checks[8] && !prev_hk[8] {
                if let Some(last) = ui.voice_history.first().cloned() {
                    set_clipboard_text(&last);
                    native_voice::inject_ctrl_v();
                    ui.push_toast("Re-Pasted", last, rgba(48, 209, 88, 255), 2);
                }
            }
            prev_hk = checks;
        }

        let hk_esc = key_down(VK_ESCAPE)
            && (ui.is_expanded()
                || ui.recording_kb.is_some()
                || voice_engine.is_recording()
                || ui.compact_reply_until.is_some());
        if hk_esc && !prev_hk_esc {
            if voice_engine.is_recording() {
                voice_engine.cancel_recording();
                ui.voice_listening = false;
                ui.voice_is_dictating = false;
                if let Some(vol) = pre_duck_vol.take() {
                    let _ = audio_tx.send(AudioCmd::SetVolume(vol));
                }
            } else {
                ui.handle_esc();
            }
        }
        prev_hk_esc = hk_esc;

        // Handle Per-Monitor V2 WM_DPICHANGED & WM_DISPLAYCHANGE cleanly (Workstream H)
        if let Some((new_scale, _suggested)) = pending_dpi {
            let mons = enumerate_monitors();
            if !mons.is_empty() {
                monitors = mons;
                mon_idx = mon_idx.min(monitors.len() - 1);
                monitors[mon_idx].dpi_scale = new_scale;
                let nm = monitors[mon_idx];
                let nw = (CANVAS_W * new_scale).round() as i32;
                let nh = (CANVAS_H * new_scale).round() as i32;
                let nx = nm.x_px + (nm.w_px - nw) / 2;
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        nx,
                        nm.y_px,
                        nw,
                        nh,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
                apply_dwm_borderless_attrs(hwnd);
                gfx.resize(CANVAS_W as u32, CANVAS_H as u32, new_scale);
                idle_clean_frames = 0;
            }
        } else if pending_display_change {
            let mons = enumerate_monitors();
            if !mons.is_empty() {
                monitors = mons;
                mon_idx = mon_idx.min(monitors.len() - 1);
                let nm = monitors[mon_idx];
                let nw = (CANVAS_W * nm.dpi_scale).round() as i32;
                let nh = (CANVAS_H * nm.dpi_scale).round() as i32;
                let nx = nm.x_px + (nm.w_px - nw) / 2;
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        nx,
                        nm.y_px,
                        nw,
                        nh,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
                apply_dwm_borderless_attrs(hwnd);
                gfx.resize(CANVAS_W as u32, CANVAS_H as u32, nm.dpi_scale);
                idle_clean_frames = 0;
            }
        }

        // Re-assert topmost without flicker (Workstream H event-driven check vs legacy path)
        let use_event_fs = ui.prefs.customization.win_event_fullscreen;
        if use_event_fs {
            if ZORDER_DIRTY.swap(false, Ordering::AcqRel) && !fs_hidden && is_topmost_zorder_lost(hwnd) {
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
            }
        } else {
            let fg = unsafe { GetForegroundWindow() } as isize;
            if fg != 0 && fg != prev_fg && fg != (hwnd as isize) {
                prev_fg = fg;
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
            }
        }

        // Fullscreen classification & Hide / Passive / OnTop behaviour
        let fs_classified = if use_event_fs {
            if FG_EVENT_DIRTY.swap(false, Ordering::AcqRel) {
                ctx_watcher.notify();
                let policy = FullscreenPolicy {
                    allow_apps: ui.prefs.customization.fullscreen_allow_apps.clone(),
                    deny_apps: ui.prefs.customization.fullscreen_deny_apps.clone(),
                    respect_quns_busy: false,
                    primary_only: monitors[mon_idx].is_primary,
                };
                fs_event_raw = is_fullscreen_with_policy(hwnd as isize, &policy);
            }
            if fs_event_raw {
                let since = fs_enter_since.get_or_insert_with(Instant::now);
                since.elapsed() >= Duration::from_millis(250)
            } else {
                fs_enter_since = None; // Exit immediately (0ms debounce)
                false
            }
        } else {
            let want_fs = ui.prefs.customization.fullscreen_hide
                && monitors[mon_idx].is_primary
                && primary_fs;
            if want_fs {
                fs_consec = fs_consec.saturating_add(1).min(10);
            } else {
                fs_consec = 0;
            }
            want_fs && fs_consec >= 2
        };

        let fs_active = ui.prefs.customization.fullscreen_hide && fs_classified && !ui.is_expanded();
        let fs_mode = ui.prefs.customization.fullscreen_mode;
        let should_hide = fs_active && fs_mode == FullscreenMode::Hide;
        let should_passive = fs_active && fs_mode == FullscreenMode::Passive;

        if should_hide != fs_hidden {
            fs_hidden = should_hide;
            unsafe {
                ShowWindow(hwnd, if fs_hidden { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
            idle_clean_frames = 0;
        }
        if should_passive != passive_active {
            passive_active = should_passive;
            passive_painted = false;
            ui.passive_fullscreen = passive_active;
            unsafe {
                SetThreadPriority(
                    GetCurrentThread(),
                    if passive_active {
                        THREAD_PRIORITY_BELOW_NORMAL
                    } else {
                        THREAD_PRIORITY_NORMAL
                    },
                );
            }
            idle_clean_frames = 0;
        }

        let lbtn = key_down(VK_LBUTTON);
        let just_clicked = lbtn && !prev_lbtn;
        let just_released = !lbtn && prev_lbtn;
        prev_lbtn = lbtn;

        // Per-pixel Win32 click-through tracking horizontal offset + trailing live-activity bubbles!
        let cx = ui.center_x();
        let inside_notch = ui.hit_test_overlay(mx, my);
        // Only activate OLE file-drop capture if a drag started OUTSIDE the top bar (never hijack normal clicks on tabs/buttons near the notch!)
        let in_drag_zone = (mx - cx).abs() <= (ui.cur_w * 0.5 + 48.0).max(200.0)
            && my >= -4.0
            && my <= (ui.cur_h + 36.0).max(56.0);
        if just_clicked {
            drag_started_outside = !in_drag_zone;
        } else if !lbtn {
            drag_started_outside = false;
        }
        let drag_near_top = ui.file_drag_hover || (lbtn && drag_started_outside && in_drag_zone);
        // Only capture top-edge wake strip when tucked so normal browser tabs beside a visible pill stay 100% clickable!
        let top_strip = ui.cur_h <= 2.0
            && (mx - cx).abs() <= 96.0
            && my >= -2.0
            && my <= 2.0;
        let want_ignore = if passive_active {
            true
        } else {
            !(inside_notch || top_strip || drag_near_top)
        };
        let want_allow_act = !passive_active && ui.wants_keyboard();

        if want_ignore != last_ignore || want_allow_act != last_allow_act {
            last_ignore = want_ignore;
            last_allow_act = want_allow_act;
            apply_overlay_styles(hwnd, want_ignore, want_allow_act);
        }

        // Sync Live Activities Plugin API enable flag
        activities_server.set_enabled(ui.prefs.general.live_activities_api);

        let (time_str, time_short, date_str) = local_clock_strings(ui.prefs.customization.clock_24h);
        let mut hw_frame = hw_snap;
        hw_frame.monitor_index = mon_idx;
        hw_frame.monitor_count = monitors.len();
        hw_frame.time_str = time_str;
        hw_frame.time_short = time_short;
        hw_frame.date_str = date_str;
        hw_frame.weather = weather_watcher.snapshot();
        hw_frame.app_ctx = ctx_watcher.snapshot();
        hw_frame.media = media_watcher.snapshot();
        lyrics_watcher.update_track(
            &hw_frame.media.song,
            &hw_frame.media.artist,
            &hw_frame.media.album,
            hw_frame.media.dur_sec,
        );
        hw_frame.lyrics = lyrics_watcher.snapshot();
        vocal_watcher.set_enabled(ui.mode == ui::PanelMode::Lyrics && hw_frame.media.playing);
        hw_frame.vocal = vocal_watcher.snapshot();
        let voice_rec_now = voice_engine.is_recording();
        let voice_trans_now = voice_engine.is_transcribing();
        // If recording stopped without transcribing (e.g. <0.1s tap or Esc cancel), clean up pill & volume immediately
        if prev_voice_rec && !voice_rec_now && !voice_trans_now {
            ui.voice_listening = false;
            ui.voice_is_dictating = false;
            if let Some(vol) = pre_duck_vol.take() {
                let _ = audio_tx.send(AudioCmd::SetVolume(vol));
            }
        }
        prev_voice_rec = voice_rec_now;

        hw_frame.voice_recording = voice_rec_now;
        hw_frame.voice_transcribing = voice_trans_now;
        hw_frame.mic_rms = voice_engine.live_mic_rms();
        if last_win_anims_poll.elapsed() >= Duration::from_secs(5) {
            cached_win_anims = windows_animations_enabled();
            last_win_anims_poll = Instant::now();
            airdrop_server.tick_idle_shutdown();
            if ui.prefs.general.mobile_companion_v2 {
                if let Some(clip) = get_clipboard_text() {
                    airdrop_server.sync_pc_clipboard(clip);
                }
            }
        }
        hw_frame.windows_animations = cached_win_anims;
        hw_frame.dnd_active = is_windows_dnd_active();
        hw_frame.activities = activities_server.snapshot();

        // Passive fullscreen mode or settled tucked idle: zero render loop & zero GPU presents!
        let actively_anim = ui.is_actively_animating(&hw_frame, &be);
        let skip_render = if fs_hidden {
            true
        } else if passive_active && passive_painted {
            true
        } else if use_event_fs
            && !actively_anim
            && ui.cur_h <= 0.5
            && !inside_notch
            && !top_strip
            && !drag_near_top
            && !just_clicked
            && !right_clicked
            && idle_clean_frames >= 2
        {
            true
        } else {
            false
        };

        let act = if skip_render {
            UiAction::None
        } else {
            if passive_active {
                passive_painted = true;
            }
            if actively_anim || ui.cur_h > 0.5 || inside_notch || top_strip {
                idle_clean_frames = 0;
            } else {
                idle_clean_frames = idle_clean_frames.saturating_add(1).min(4);
            }
            // Render at locked VSync (Present(1, 0)) — ZERO extra sleep during animations!
            ui.step_and_render(
                &mut gfx,
                &hw_frame,
                &be,
                &local_ai,
                &bridge,
                &fast_cmd_audio,
                mx,
                my,
                lbtn,
                just_clicked,
                just_released,
                right_clicked,
            )
        };

        match act {
            UiAction::NeedsWindowFocus(true) => {
                apply_overlay_styles(hwnd, false, true);
                unsafe { SetForegroundWindow(hwnd) };
            }
            UiAction::CycleMonitor => {
                let mons = enumerate_monitors();
                if !mons.is_empty() {
                    monitors = mons;
                    mon_idx = (mon_idx + 1) % monitors.len();
                    let nm = monitors[mon_idx];
                    let nw = (CANVAS_W * nm.dpi_scale).round() as i32;
                    let nh = (CANVAS_H * nm.dpi_scale).round() as i32;
                    let nx = nm.x_px + (nm.w_px - nw) / 2;
                    unsafe { SetWindowPos(hwnd, HWND_TOPMOST, nx, nm.y_px, nw, nh, SWP_NOACTIVATE) };
                    gfx.resize(CANVAS_W as u32, CANVAS_H as u32, nm.dpi_scale);
                }
            }
            UiAction::PlayWav(name) => play_wav_async(&cache_wav(name)),
            UiAction::CopyText(txt) => set_clipboard_text(&txt),
            UiAction::SetVolume(v) => {
                let _ = audio_tx.send(AudioCmd::SetVolume(v));
            }
            UiAction::ToggleMicMute => {
                let _ = audio_tx.send(AudioCmd::ToggleMicMute);
            }
            UiAction::SeekMedia(sec) => {
                media_watcher.seek_to(sec);
            }
            UiAction::CheckUpdates => {
                updater::check_latest_release_async(Arc::clone(&update_msg));
            }
            UiAction::InstallUpdate => {
                if updater::install_update_in_background() {
                    ui.push_toast(
                        "Installing Update",
                        "Downloading NotchFly in background — will relaunch automatically.",
                        rgba(10, 132, 255, 255),
                        6,
                    );
                } else {
                    open_url("https://github.com/ayanzaman1818-cell/NotchFly/releases/latest");
                }
            }
            UiAction::OpenUrl(url) => open_url(url),
            UiAction::UpdateCity(c) => weather_watcher.set_city(c),
            UiAction::ApplyStartupBoot(en) => apply_startup_boot(en),
            UiAction::SetAudioOutput(dev_id) => {
                if jarvis_core::audio::set_default_audio_output(&dev_id) {
                    ui.push_toast("Audio Output", "Switched default audio device", rgba(10, 132, 255, 255), 2);
                }
            }
            UiAction::OpenSendQr(path) => {
                if let Some(card) = airdrop_server.make_send_qr(&path) {
                    ui.qr_card = card;
                    ui.open_dropzone();
                }
            }
            UiAction::OpenReceiveQr => {
                if let Some(card) = airdrop_server.make_receive_qr() {
                    ui.qr_card = card;
                    ui.open_dropzone();
                }
            }
            UiAction::StartVoiceRecord(is_dict) => {
                if ui.prefs.general.duck_audio && pre_duck_vol.is_none() {
                    pre_duck_vol = Some(hw_frame.master_vol);
                    let _ = audio_tx.send(AudioCmd::SetVolume((hw_frame.master_vol * 0.25).min(0.22)));
                }
                voice_engine.start_recording(ui.prefs.general.groq_key.clone(), ui.voice_polish_style, is_dict);
                if ui.prefs.customization.sound_effects {
                    play_wav_async(&cache_wav("ping.wav"));
                }
            }
            UiAction::StartVoiceVad => {
                if ui.prefs.general.duck_audio && pre_duck_vol.is_none() {
                    pre_duck_vol = Some(hw_frame.master_vol);
                    let _ = audio_tx.send(AudioCmd::SetVolume((hw_frame.master_vol * 0.25).min(0.22)));
                }
                voice_engine.start_vad_recording(ui.prefs.general.groq_key.clone(), ui.voice_polish_style);
                if ui.prefs.customization.sound_effects {
                    play_wav_async(&cache_wav("ping.wav"));
                }
            }
            UiAction::StopVoiceRecord => {
                voice_engine.stop_recording();
            }
            UiAction::ActivityActionClick(act_id, action_id) => {
                if let Some(item) = companion_items.remove(&act_id) {
                    activities_server.remove_internal(&act_id);
                    match action_id.as_str() {
                        "open" => {
                            if let Some(ref p) = item.file_path {
                                open_url(&p.to_string_lossy());
                            } else if let Some(ref txt) = item.text_payload {
                                open_url(txt);
                            }
                        }
                        "copy" => {
                            if let Some(ref txt) = item.text_payload {
                                set_clipboard_text(txt);
                                ui.push_toast("Copied", "Copied to PC clipboard", rgba(48, 209, 88, 255), 2);
                            } else if let Some(ref p) = item.file_path {
                                set_clipboard_text(&p.to_string_lossy());
                                ui.push_toast("Copied Path", "Saved file path copied", rgba(48, 209, 88, 255), 2);
                            }
                        }
                        "save_to" => {
                            if let Some(ref p) = item.file_path {
                                if let Some(parent) = p.parent() {
                                    open_url(&parent.to_string_lossy());
                                }
                            }
                        }
                        _ => {}
                    }
                } else {
                    activities_server.trigger_action(act_id, action_id);
                }
            }
            _ => {}
        }

        // Only throttle when completely static & idle so animations run at FULL display refresh rate!
        if skip_render {
            thread::sleep(Duration::from_millis(if passive_active || fs_hidden { 45 } else { 22 }));
        } else if !actively_anim && !inside_notch && !top_strip {
            thread::sleep(Duration::from_millis(12));
        }
    }

    stop_flag.store(true, Ordering::Relaxed);
    unsafe {
        if !hook_fg.is_null() { let _ = UnhookWinEvent(hook_fg); }
        if !hook_min.is_null() { let _ = UnhookWinEvent(hook_min); }
        if !hook_loc.is_null() { let _ = UnhookWinEvent(hook_loc); }
    }
    drop(tray);
    unsafe { timeEndPeriod(1) };
}
