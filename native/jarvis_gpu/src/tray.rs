//! Phase 4: Native Win32 System Tray Icon & Context Menu (`Shell_NotifyIconW`).

#![allow(dead_code)]

use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, SetForegroundWindow,
    TrackPopupMenu, IDI_APPLICATION, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RETURNCMD, WM_APP,
};

pub const WM_TRAY_ICON: u32 = WM_APP + 42;

pub const CMD_EXPAND: u32 = 1001;
pub const CMD_CHAT: u32 = 1002;
pub const CMD_MONITOR: u32 = 1003;
pub const CMD_TUCK: u32 = 1004;
pub const CMD_UPDATE: u32 = 1005;
pub const CMD_QUIT: u32 = 1006;

pub struct TrayIcon {
    hwnd: HWND,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };

        let tip = "The J.A.R.V.I.S Notch (GPU Native)";
        for (i, ch) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() {
            nid.szTip[i] = ch;
        }

        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 };
        Self { hwnd, added: ok }
    }

    pub fn show_context_menu(&self) -> u32 {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return 0;
            }
            let add = |id: usize, text: &str| {
                let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                AppendMenuW(menu, MF_STRING, id, w.as_ptr());
            };
            add(CMD_EXPAND as usize, "Toggle J.A.R.V.I.S HUD (Ctrl+/)");
            add(CMD_CHAT as usize, "Open Quick Chat");
            AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
            add(CMD_MONITOR as usize, "Switch Monitor");
            add(CMD_TUCK as usize, "Cycle Auto-Tuck Mode");
            add(CMD_UPDATE as usize, "Check for Updates");
            AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
            add(CMD_QUIT as usize, "Quit J.A.R.V.I.S GPU Notch");

            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null_mut(),
            ) as u32;
            DestroyMenu(menu);
            cmd
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            unsafe {
                let mut nid: NOTIFYICONDATAW = zeroed();
                nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = self.hwnd;
                nid.uID = 1;
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
    }
}
