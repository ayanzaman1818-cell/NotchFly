<#
.SYNOPSIS
    One-command native installer & updater for NotchFly (Windows 10/11).
    Pure Rust + C++20 Direct2D/DirectComposition — ZERO Python or WebView2 required!
.DESCRIPTION
    Run from anywhere in PowerShell:
      irm https://raw.githubusercontent.com/ayanzaman1818-cell/NotchFly/main/install.ps1 | iex
#>

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$RepoOwner   = "ayanzaman1818-cell"
$RepoName    = "NotchFly"
$RepoUrl     = "https://github.com/$RepoOwner/$RepoName"
$SetupUrl    = "$RepoUrl/releases/latest/download/NotchFly-Setup.exe"
$ExeUrl      = "$RepoUrl/releases/latest/download/notchfly.exe"
$InstallDir  = Join-Path $env:LOCALAPPDATA "NotchFly"
$FontsDir    = Join-Path $InstallDir "fonts"

Write-Host ""
Write-Host "  =======================================================" -ForegroundColor Cyan
Write-Host "                NotchFly - Native Installer" -ForegroundColor White
Write-Host "     Pure Rust + C++20 Direct2D/DirectComposition HUD" -ForegroundColor DarkCyan
Write-Host "  =======================================================" -ForegroundColor Cyan
Write-Host ""

# Cleanly stop any running NotchFly or legacy JARVIS Notch processes
Stop-Process -Name notchfly, jarvis-gpu, jarvis-notch, jarvis-notch-live -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 350
New-Item -ItemType Directory -Force -Path $FontsDir | Out-Null

# Remove legacy startup keys so old jarvis-gpu.exe never relaunches on reboot
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
Remove-ItemProperty -Path $RunKey -Name "JARVISGpuNotch" -ErrorAction SilentlyContinue
Remove-ItemProperty -Path $RunKey -Name "JARVISNotch" -ErrorAction SilentlyContinue

# 1. Try 1-click NotchFly-Setup.exe from GitHub Releases first (if published)
$TmpSetup = Join-Path $env:TEMP "NotchFly-Setup.exe"
try {
    Invoke-WebRequest -Uri $SetupUrl -OutFile $TmpSetup -UseBasicParsing -TimeoutSec 20
    if ((Test-Path $TmpSetup) -and ((Get-Item $TmpSetup).Length -gt 200000)) {
        Write-Host "    + Running NotchFly-Setup.exe..." -ForegroundColor Green
        Start-Process -FilePath $TmpSetup -Wait
        Remove-Item $TmpSetup -Force -ErrorAction SilentlyContinue
        Write-Host "    + Installed & launched NotchFly!" -ForegroundColor Green
        exit 0
    }
} catch {}

# 2. Download standalone notchfly.exe directly (or copy local release build)
$TargetExe = Join-Path $InstallDir "notchfly.exe"
$LocalBuilt = if ($PSScriptRoot) { Join-Path $PSScriptRoot "native\target\release\notchfly.exe" } else { "" }
if ($LocalBuilt -and (Test-Path $LocalBuilt)) {
    Copy-Item $LocalBuilt $TargetExe -Force
    Copy-Item (Join-Path $PSScriptRoot "assets\fonts\SF-Pro-*.otf") $FontsDir -Force -ErrorAction SilentlyContinue
    Write-Host "    + Installed from local Rust+C++ release build!" -ForegroundColor Green
} else {
    Write-Host "  [NotchFly] Downloading latest notchfly.exe..." -ForegroundColor Cyan
    Invoke-WebRequest -Uri $ExeUrl -OutFile $TargetExe -UseBasicParsing -TimeoutSec 60
    Write-Host "    + Downloaded notchfly.exe!" -ForegroundColor Green
}

Set-ItemProperty -Path $RunKey -Name "NotchFly" -Value "`"$TargetExe`""
Start-Process -FilePath $TargetExe -WorkingDirectory $InstallDir
Write-Host ""
Write-Host "  NotchFly is live! Your previous settings auto-migrate cleanly." -ForegroundColor Green
Write-Host "  Press Ctrl+/ anytime to open the HUD, or Ctrl+, for Settings." -ForegroundColor DarkCyan
