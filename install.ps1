<#
.SYNOPSIS
    One-command native installer for The J.A.R.V.I.S GPU Notch (Windows 10/11).
    Pure Rust + C++20 Direct2D/DirectComposition — ZERO Python or WebView2 required!
.DESCRIPTION
    Run from anywhere in PowerShell:
      irm https://raw.githubusercontent.com/ayanzaman1818-cell/The-J.A.R.V.I.S-Notch/main/install.ps1 | iex
#>

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$RepoOwner   = "ayanzaman1818-cell"
$RepoName    = "The-J.A.R.V.I.S-Notch"
$RepoUrl     = "https://github.com/$RepoOwner/$RepoName"
$SetupUrl    = "$RepoUrl/releases/latest/download/JARVIS-Notch-Setup.exe"
$ExeUrl      = "$RepoUrl/releases/latest/download/jarvis-gpu.exe"
$InstallDir  = Join-Path $env:LOCALAPPDATA "JARVIS-Notch-Native"
$FontsDir    = Join-Path $InstallDir "fonts"

Write-Host ""
Write-Host "  =======================================================" -ForegroundColor Cyan
Write-Host "       The J.A.R.V.I.S GPU Notch - Native Installer" -ForegroundColor White
Write-Host "     Pure Rust + C++20 Direct2D/DirectComposition HUD" -ForegroundColor DarkCyan
Write-Host "  =======================================================" -ForegroundColor Cyan
Write-Host ""

Stop-Process -Name jarvis-gpu, jarvis-notch, jarvis-notch-live -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $FontsDir | Out-Null

# 1. Try 1-click JARVIS-Notch-Setup.exe from GitHub Releases first
$TmpSetup = Join-Path $env:TEMP "JARVIS-Notch-Setup.exe"
try {
    Write-Host "  [J.A.R.V.I.S] Downloading native installer..." -ForegroundColor Cyan
    Invoke-WebRequest -Uri $SetupUrl -OutFile $TmpSetup -UseBasicParsing -TimeoutSec 45
    if ((Test-Path $TmpSetup) -and ((Get-Item $TmpSetup).Length -gt 200000)) {
        Write-Host "    + Running JARVIS-Notch-Setup.exe..." -ForegroundColor Green
        Start-Process -FilePath $TmpSetup -Wait
        Remove-Item $TmpSetup -Force -ErrorAction SilentlyContinue
        Write-Host "    + Installed & launched The J.A.R.V.I.S GPU Notch!" -ForegroundColor Green
        exit 0
    }
} catch {}

# 2. Fallback: download standalone jarvis-gpu.exe directly or copy local build
$TargetExe = Join-Path $InstallDir "jarvis-gpu.exe"
$LocalBuilt = Join-Path $PSScriptRoot "native\target\release\jarvis-gpu.exe"
if ($PSScriptRoot -and (Test-Path $LocalBuilt)) {
    Copy-Item $LocalBuilt $TargetExe -Force
    Copy-Item (Join-Path $PSScriptRoot "assets\fonts\SF-Pro-*.otf") $FontsDir -Force -ErrorAction SilentlyContinue
    Write-Host "    + Installed from local Rust+C++ release build!" -ForegroundColor Green
} else {
    Write-Host "  [J.A.R.V.I.S] Downloading jarvis-gpu.exe..." -ForegroundColor Cyan
    Invoke-WebRequest -Uri $ExeUrl -OutFile $TargetExe -UseBasicParsing -TimeoutSec 45
    Write-Host "    + Downloaded jarvis-gpu.exe!" -ForegroundColor Green
}

Set-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "JARVISGpuNotch" -Value "`"$TargetExe`""
Start-Process -FilePath $TargetExe
Write-Host ""
Write-Host "  J.A.R.V.I.S GPU Notch is live! Press Ctrl+/ anytime to open the HUD." -ForegroundColor Green
