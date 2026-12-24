//! Phase 4: Silent Native Background Release Checker (non-blocking).

#![allow(dead_code)]

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CURRENT_VERSION: &str = "v3.0.0";

pub fn check_latest_release_async(out: Arc<Mutex<Option<String>>>) {
    thread::spawn(move || {
        let output = Command::new("powershell")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-Command",
                "(Invoke-RestMethod 'https://api.github.com/repos/ayanzaman1818-cell/The-J.A.R.V.I.S-Notch/releases/latest' -TimeoutSec 6).tag_name",
            ])
            .output();
        if let Ok(o) = output {
            let tag = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !tag.is_empty() && tag != CURRENT_VERSION {
                if let Ok(mut g) = out.lock() {
                    *g = Some(format!("Update {tag} available"));
                }
            } else if let Ok(mut g) = out.lock() {
                *g = Some(format!("Up to date ({CURRENT_VERSION})"));
            }
        }
    });
}
