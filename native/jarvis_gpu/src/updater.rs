//! Phase 4: Silent Native Background Release Checker & 1-Click Background Self-Updater.

#![allow(dead_code)]

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
pub const CURRENT_VERSION: &str = "v3.2.2";

pub fn parse_semver(tag: &str) -> Option<(u32, u32, u32)> {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_tag(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => !latest.trim().is_empty() && latest.trim() != current.trim(),
    }
}

pub fn check_latest_release_async(out: Arc<Mutex<Option<String>>>) {
    thread::spawn(move || {
        let output = Command::new("powershell")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; (Invoke-RestMethod 'https://api.github.com/repos/ayanzaman1818-cell/NotchFly/releases/latest' -TimeoutSec 8).tag_name",
            ])
            .output();
        if let Ok(o) = output {
            let tag = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !tag.is_empty() && is_newer_tag(CURRENT_VERSION, &tag) {
                if let Ok(mut g) = out.lock() {
                    *g = Some(format!("Update {tag} available"));
                }
            } else if let Ok(mut g) = out.lock() {
                *g = Some(format!("Up to date ({CURRENT_VERSION})"));
            }
        }
    });
}

/// Spawns a hidden, detached background PowerShell script that:
/// 1. Downloads the latest `notchfly.exe` to a temp file first (never breaks the current exe on failure)
/// 2. Ensures bundled SF Pro fonts exist beside the executable
/// 3. Cleanly stops the running `notchfly` process, swaps the binary with retry, and relaunches it!
///
/// Passes executable path & PID via environment variables (zero string interpolation).
pub fn install_update_in_background() -> bool {
    let exe_path = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let pid = std::process::id().to_string();

    let ps_script = r#"
$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$target = $env:NOTCHFLY_TARGET_EXE
if (-not $target) { exit 1 }
$dir = Split-Path -Parent $target
$fontsDir = Join-Path $dir 'fonts'
$tmp = Join-Path $env:TEMP ('notchfly-update-' + [guid]::NewGuid().ToString('N') + '.exe')
$exeUrl = 'https://github.com/ayanzaman1818-cell/NotchFly/releases/latest/download/notchfly.exe'
$rawFonts = 'https://raw.githubusercontent.com/ayanzaman1818-cell/NotchFly/main/assets/fonts'
try {
    Invoke-WebRequest -Uri $exeUrl -OutFile $tmp -UseBasicParsing -TimeoutSec 90
    if (-not (Test-Path $tmp) -or ((Get-Item $tmp).Length -lt 500000)) {
        Remove-Item -Force -ErrorAction SilentlyContinue $tmp
        exit 1
    }
    New-Item -ItemType Directory -Force -Path $fontsDir | Out-Null
    foreach ($f in @('SF-Pro-Display-Regular.otf','SF-Pro-Display-Medium.otf','SF-Pro-Display-Semibold.otf','SF-Pro-Display-Bold.otf','SF-Pro-Text-Regular.otf','SF-Pro-Text-Semibold.otf','SF-Pro-Text-Bold.otf')) {
        $fdst = Join-Path $fontsDir $f
        if (-not (Test-Path $fdst) -or ((Get-Item $fdst).Length -lt 100000)) {
            try { Invoke-WebRequest -Uri "$rawFonts/$f" -OutFile $fdst -UseBasicParsing -TimeoutSec 45 } catch {}
        }
    }
    if ($env:NOTCHFLY_CURRENT_PID) {
        Stop-Process -Id ([int]$env:NOTCHFLY_CURRENT_PID) -Force -ErrorAction SilentlyContinue
    }
    Stop-Process -Name notchfly, jarvis-gpu -Force -ErrorAction SilentlyContinue
    $replaced = $false
    for ($i = 0; $i -lt 25; $i++) {
        Start-Sleep -Milliseconds 250
        try {
            Move-Item -Path $tmp -Destination $target -Force
            $replaced = $true
            break
        } catch {}
    }
    if ($replaced) {
        Start-Process -FilePath $target -WorkingDirectory $dir
    }
} finally {
    if (Test-Path $tmp) { Remove-Item -Force -ErrorAction SilentlyContinue $tmp }
}
"#;

    Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .env("NOTCHFLY_TARGET_EXE", &exe_path)
        .env("NOTCHFLY_CURRENT_PID", pid)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            ps_script,
        ])
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_detects_newer_releases_only() {
        assert!(is_newer_tag("v3.2.1", "v3.2.2"));
        assert!(is_newer_tag("v3.2.2", "v3.3.0"));
        assert!(is_newer_tag("v3.2.2", "v4.0.0"));
        assert!(!is_newer_tag("v3.2.2", "v3.2.2"));
        assert!(!is_newer_tag("v3.2.2", "v3.2.1"));
        assert!(!is_newer_tag("v3.2.2", "v3.1.0"));
    }
}
