//! Pure Rust native Windows core engine for The J.A.R.V.I.S Notch.
//!
//! Shared by both:
//! - Phase 1: `jarvis_ffi` (`jarvis_native.dll`) called from Python via ctypes (eliminates PowerShell spawns & reduces RAM)
//! - Phase 2: Standalone native Rust Dynamic Island UI binary (`jarvis-notch.exe`)

#![cfg(windows)]

pub mod audio;
pub mod sysinfo;

use std::ffi::OsString;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::ptr::null_mut;

use windows_sys::Win32::Devices::Bluetooth::{
    BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindNextDevice,
    BLUETOOTH_DEVICE_INFO, BLUETOOTH_DEVICE_SEARCH_PARAMS,
};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{GetIfTable, MIB_IFROW, MIB_IFTABLE};
use windows_sys::Win32::Networking::WinInet::InternetGetConnectedState;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CAPITAL, VK_NUMLOCK};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SystemParametersInfoW, GWL_EXSTYLE,
    GWL_STYLE, SPI_GETCLIENTAREAANIMATION, WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_MAXIMIZE, WS_THICKFRAME,
};

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct BatteryInfo {
    pub present: u8,
    pub percent: u8,
    pub charging: u8,
    pub ac_online: u8,
    pub secs_left: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct NetworkInfo {
    pub online: u8,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// Read Windows battery level & charging status in < 0.05ms.
pub fn get_battery_info() -> BatteryInfo {
    unsafe {
        let mut sps: SYSTEM_POWER_STATUS = zeroed();
        if GetSystemPowerStatus(&mut sps) == 0 {
            return BatteryInfo {
                present: 0,
                percent: 100,
                charging: 0,
                ac_online: 1,
                secs_left: -1,
            };
        }
        let no_batt = (sps.BatteryFlag & 128) != 0 || sps.BatteryLifePercent == 255;
        let ac_online = sps.ACLineStatus == 1;
        let charging =
            (sps.BatteryFlag & 8) != 0 || (ac_online && !no_batt && sps.BatteryLifePercent < 100);
        let pct = if no_batt {
            100
        } else {
            sps.BatteryLifePercent.min(100)
        };
        let secs = if sps.BatteryLifeTime == u32::MAX {
            -1
        } else {
            sps.BatteryLifeTime as i32
        };
        BatteryInfo {
            present: u8::from(!no_batt),
            percent: pct,
            charging: u8::from(charging),
            ac_online: u8::from(ac_online),
            secs_left: secs,
        }
    }
}

/// Read Caps Lock and Num Lock toggle states in < 0.01ms.
/// Bit 0 = Caps Lock, Bit 1 = Num Lock.
pub fn get_lock_keys_mask() -> u32 {
    unsafe {
        let caps = (GetKeyState(VK_CAPITAL as i32) & 0x0001) != 0;
        let num = (GetKeyState(VK_NUMLOCK as i32) & 0x0001) != 0;
        (u32::from(caps)) | (u32::from(num) << 1)
    }
}

/// Pure data snapshot of the foreground window for testable fullscreen classification (Workstream H).
#[derive(Debug, Clone, Default)]
pub struct WindowProbe {
    pub is_self: bool,
    pub visible: bool,
    pub minimized: bool,
    pub style: u32,
    pub ex_style: u32,
    pub class_name: String,
    pub process_name: String,
    pub win_rect: [i32; 4], // [left, top, right, bottom]
    pub mon_rect: [i32; 4], // [left, top, right, bottom]
    pub mon_is_primary: bool,
    pub quns: i32,
}

/// Configurable fullscreen classification policy (Workstream H).
#[derive(Debug, Clone)]
pub struct FullscreenPolicy {
    pub allow_apps: Vec<String>,
    pub deny_apps: Vec<String>,
    pub respect_quns_busy: bool,
    pub primary_only: bool,
}

impl Default for FullscreenPolicy {
    fn default() -> Self {
        Self {
            allow_apps: Vec::new(),
            deny_apps: Vec::new(),
            respect_quns_busy: false,
            primary_only: true,
        }
    }
}

fn matches_app_list(list: &[String], proc_name: &str, class_name: &str) -> bool {
    if list.is_empty() {
        return false;
    }
    let p_low = proc_name.to_ascii_lowercase();
    let c_low = class_name.to_ascii_lowercase();
    list.iter().any(|entry| {
        let e = entry.trim().to_ascii_lowercase();
        !e.is_empty() && (p_low.contains(&e) || c_low.contains(&e))
    })
}

/// Pure, unit-testable fullscreen window classifier (Workstream H).
pub fn classify_fullscreen_probe(p: &WindowProbe, policy: &FullscreenPolicy) -> bool {
    // True exclusive D3D fullscreen always classifies as fullscreen
    if p.quns == QUNS_RUNNING_D3D_FULL_SCREEN {
        return true;
    }
    if policy.respect_quns_busy
        && (p.quns == QUNS_BUSY || p.quns == QUNS_PRESENTATION_MODE)
    {
        return true;
    }

    if p.is_self || !p.visible || p.minimized {
        return false;
    }
    if (p.ex_style & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE)) != 0 {
        return false;
    }

    // Never treat Windows shell / desktop background / tray as fullscreen
    if matches!(
        p.class_name.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "NotifyIconOverflowWindow"
    ) || p.class_name.starts_with("Shell")
        || p.class_name.starts_with("Sequoia")
        || p.class_name.starts_with("WacOS")
        || p.class_name.starts_with("MacJanela")
    {
        return false;
    }

    // Per-app allow list overrides fullscreen hiding; deny list forces fullscreen classification
    if matches_app_list(&policy.allow_apps, &p.process_name, &p.class_name) {
        return false;
    }
    if matches_app_list(&policy.deny_apps, &p.process_name, &p.class_name) {
        return true;
    }

    if policy.primary_only && !p.mon_is_primary {
        return false;
    }

    // Normal maximized desktop apps keep WS_CAPTION / WS_THICKFRAME
    if (p.style & WS_CAPTION) == WS_CAPTION {
        return false;
    }
    if (p.style & WS_MAXIMIZE) != 0 && (p.style & WS_THICKFRAME) != 0 {
        return false;
    }

    // True fullscreen / borderless fullscreen covers the entire monitor rect
    p.win_rect[0] <= p.mon_rect[0] + 1
        && p.win_rect[1] <= p.mon_rect[1] + 1
        && p.win_rect[2] >= p.mon_rect[2] - 1
        && p.win_rect[3] >= p.mon_rect[3] - 1
}

/// Probe the live Win32 foreground window (class, exe name, styles, monitor rect, QUNS).
pub fn probe_foreground_window(exclude_hwnd: isize) -> WindowProbe {
    unsafe {
        let mut quns: i32 = 0;
        let _ = SHQueryUserNotificationState(&mut quns);

        let fg: HWND = GetForegroundWindow();
        if fg.is_null() {
            return WindowProbe { quns, ..Default::default() };
        }
        if (fg as isize) == exclude_hwnd {
            return WindowProbe { is_self: true, quns, ..Default::default() };
        }

        let visible = IsWindowVisible(fg) != 0;
        let minimized = IsIconic(fg) != 0;
        let style = GetWindowLongPtrW(fg, GWL_STYLE) as u32;
        let ex_style = GetWindowLongPtrW(fg, GWL_EXSTYLE) as u32;

        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(fg, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
        let class_name = if cls_len > 0 {
            OsString::from_wide(&cls_buf[..cls_len as usize])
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
                    process_name = full
                        .rsplit(['\\', '/'])
                        .next()
                        .unwrap_or("")
                        .to_string();
                }
                CloseHandle(hproc);
            }
        }

        let mut wr: RECT = zeroed();
        let got_wr = GetWindowRect(fg, &mut wr) != 0;
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        let got_mi = !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0;

        WindowProbe {
            is_self: false,
            visible,
            minimized,
            style,
            ex_style,
            class_name,
            process_name,
            win_rect: if got_wr {
                [wr.left, wr.top, wr.right, wr.bottom]
            } else {
                [0, 0, 0, 0]
            },
            mon_rect: if got_mi {
                [mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom]
            } else {
                [0, 0, 1920, 1080]
            },
            mon_is_primary: got_mi && (mi.dwFlags & 1) != 0,
            quns,
        }
    }
}

/// Return true if a fullscreen video, presentation, or game covers the primary monitor.
/// Backward-compatible wrapper around `probe_foreground_window` + `classify_fullscreen_probe`.
pub fn is_primary_monitor_fullscreen(exclude_hwnd: isize) -> bool {
    let probe = probe_foreground_window(exclude_hwnd);
    classify_fullscreen_probe(&probe, &FullscreenPolicy::default())
}

/// Evaluate fullscreen state against an explicit policy (allow/deny lists, QUNS, monitor scope).
pub fn is_fullscreen_with_policy(exclude_hwnd: isize, policy: &FullscreenPolicy) -> bool {
    let probe = probe_foreground_window(exclude_hwnd);
    classify_fullscreen_probe(&probe, policy)
}

/// Return true if Windows Focus Assist / Do Not Disturb or busy presentation mode is active
/// (`SHQueryUserNotificationState` != `QUNS_ACCEPTS_NOTIFICATIONS` (5)).
pub fn is_windows_dnd_active() -> bool {
    unsafe {
        let mut quns: i32 = 5;
        if SHQueryUserNotificationState(&mut quns) == 0 {
            // QUNS_ACCEPTS_NOTIFICATIONS == 5; QUNS_QUIET_TIME == 6, QUNS_BUSY == 2, QUNS_PRESENTATION_MODE == 4
            quns != 5
        } else {
            false
        }
    }
}

/// Read internet connectivity and summed non-loopback RX/TX byte counters (< 0.2ms).
pub fn get_network_info() -> NetworkInfo {
    unsafe {
        let mut flags: u32 = 0;
        let online = InternetGetConnectedState(&mut flags, 0) != 0;

        let mut size: u32 = 0;
        GetIfTable(null_mut(), &mut size, 0);
        if size == 0 || size > 2_000_000 {
            return NetworkInfo {
                online: u8::from(online),
                rx_bytes: 0,
                tx_bytes: 0,
            };
        }

        let mut buf = vec![0u8; size as usize];
        if GetIfTable(buf.as_mut_ptr() as *mut MIB_IFTABLE, &mut size, 0) != 0 {
            return NetworkInfo {
                online: u8::from(online),
                rx_bytes: 0,
                tx_bytes: 0,
            };
        }

        let table = &*(buf.as_ptr() as *const MIB_IFTABLE);
        let count = (table.dwNumEntries as usize).min(64);
        let rows_ptr = table.table.as_ptr();
        let mut rx: u64 = 0;
        let mut tx: u64 = 0;
        for i in 0..count {
            let row: &MIB_IFROW = &*rows_ptr.add(i);
            if row.dwType == 24 {
                // MIB_IF_TYPE_LOOPBACK
                continue;
            }
            if row.dwOperStatus >= 4 {
                rx = rx.saturating_add(row.dwInOctets as u64);
                tx = tx.saturating_add(row.dwOutOctets as u64);
            }
        }

        NetworkInfo {
            online: u8::from(online),
            rx_bytes: rx,
            tx_bytes: tx,
        }
    }
}

/// Enumerate currently connected Bluetooth devices natively via Win32 BluetoothAPIs (< 1ms, ZERO PowerShell!).
pub fn list_connected_bluetooth_devices() -> Vec<String> {
    let mut devices = Vec::new();
    unsafe {
        let mut params: BLUETOOTH_DEVICE_SEARCH_PARAMS = zeroed();
        params.dwSize = size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32;
        params.fReturnAuthenticated = 1;
        params.fReturnRemembered = 1;
        params.fReturnConnected = 1;
        params.fReturnUnknown = 0;
        params.fIssueInquiry = 0;
        params.cTimeoutMultiplier = 0;
        params.hRadio = null_mut();

        let mut info: BLUETOOTH_DEVICE_INFO = zeroed();
        info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;

        let handle = BluetoothFindFirstDevice(&params, &mut info);
        if handle.is_null() {
            return devices;
        }

        loop {
            if info.fConnected != 0 {
                let end = info
                    .szName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(info.szName.len());
                if end > 0 {
                    let name = OsString::from_wide(&info.szName[..end])
                        .to_string_lossy()
                        .trim()
                        .to_string();
                    if !name.is_empty() && !devices.contains(&name) {
                        devices.push(name);
                    }
                }
            }
            if BluetoothFindNextDevice(handle, &mut info) == 0 {
                break;
            }
        }
        BluetoothFindDeviceClose(handle);
    }
    devices
}

/// Trim unused cold pages from the current process working set.
pub fn trim_process_working_set() -> bool {
    unsafe {
        let h = GetCurrentProcess();
        K32EmptyWorkingSet(h) != 0
    }
}

/// Returns true if Windows "Animation effects" are enabled (`SPI_GETCLIENTAREAANIMATION`).
/// Defaults to `true` if the OS query fails.
pub fn windows_animations_enabled() -> bool {
    unsafe {
        let mut enabled: i32 = 1;
        let ok = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            &mut enabled as *mut i32 as *mut std::ffi::c_void,
            0,
        );
        if ok == 0 {
            true
        } else {
            enabled != 0
        }
    }
}

#[cfg(test)]
mod fullscreen_tests {
    use super::*;

    fn base_probe() -> WindowProbe {
        WindowProbe {
            is_self: false,
            visible: true,
            minimized: false,
            style: 0,
            ex_style: 0,
            class_name: "GameWindowClass".into(),
            process_name: "game.exe".into(),
            win_rect: [0, 0, 1920, 1080],
            mon_rect: [0, 0, 1920, 1080],
            mon_is_primary: true,
            quns: 5, // QUNS_ACCEPTS_NOTIFICATIONS
        }
    }

    #[test]
    fn borderless_fullscreen_game_detected() {
        let p = base_probe();
        assert!(classify_fullscreen_probe(&p, &FullscreenPolicy::default()));
    }

    #[test]
    fn maximized_chrome_with_caption_not_fullscreen() {
        let mut p = base_probe();
        p.class_name = "Chrome_WidgetWin_1".into();
        p.process_name = "chrome.exe".into();
        p.style = WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZE;
        assert!(!classify_fullscreen_probe(&p, &FullscreenPolicy::default()));
    }

    #[test]
    fn f11_browser_fullscreen_detected() {
        let mut p = base_probe();
        p.class_name = "Chrome_WidgetWin_1".into();
        p.process_name = "chrome.exe".into();
        p.style = 0; // F11 strips WS_CAPTION & WS_THICKFRAME
        assert!(classify_fullscreen_probe(&p, &FullscreenPolicy::default()));
    }

    #[test]
    fn shell_desktop_and_taskbar_never_fullscreen() {
        for cls in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            let mut p = base_probe();
            p.class_name = cls.into();
            assert!(!classify_fullscreen_probe(&p, &FullscreenPolicy::default()));
        }
    }

    #[test]
    fn allow_list_overrides_fullscreen_and_deny_list_forces_fullscreen() {
        let mut policy = FullscreenPolicy::default();
        policy.allow_apps = vec!["valorant".into()];
        policy.deny_apps = vec!["vlc".into()];

        let mut allowed = base_probe();
        allowed.process_name = "VALORANT-Win64-Shipping.exe".into();
        assert!(!classify_fullscreen_probe(&allowed, &policy));

        let mut denied = base_probe();
        denied.process_name = "vlc.exe".into();
        denied.style = WS_CAPTION | WS_THICKFRAME;
        denied.win_rect = [100, 100, 1200, 800];
        assert!(classify_fullscreen_probe(&denied, &policy));
    }

    #[test]
    fn quns_d3d_and_presentation_modes() {
        let mut p = base_probe();
        p.win_rect = [0, 0, 800, 600];
        p.quns = QUNS_RUNNING_D3D_FULL_SCREEN;
        assert!(classify_fullscreen_probe(&p, &FullscreenPolicy::default()));

        p.quns = QUNS_PRESENTATION_MODE;
        assert!(!classify_fullscreen_probe(&p, &FullscreenPolicy::default()));
        let mut pol = FullscreenPolicy::default();
        pol.respect_quns_busy = true;
        assert!(classify_fullscreen_probe(&p, &pol));
    }

    #[test]
    fn secondary_monitor_ignored_when_primary_only() {
        let mut p = base_probe();
        p.mon_is_primary = false;
        assert!(!classify_fullscreen_probe(&p, &FullscreenPolicy::default()));
        let mut pol = FullscreenPolicy::default();
        pol.primary_only = false;
        assert!(classify_fullscreen_probe(&p, &pol));
    }
}
