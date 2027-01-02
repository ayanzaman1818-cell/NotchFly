$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$RepoOwner   = "ayanzaman1818-cell"
$RepoName    = "NotchFly"
$RepoUrl     = "https://github.com/$RepoOwner/$RepoName"
$ExeUrl      = "$RepoUrl/releases/latest/download/notchfly.exe"
$InstallDir  = Join-Path $env:LOCALAPPDATA "NotchFly"
$FontsDir    = Join-Path $InstallDir "fonts"

Write-Host ""
Write-Host "  =======================================================" -ForegroundColor Cyan
Write-Host "                NotchFly - Native Installer" -ForegroundColor White
Write-Host "     Pure Rust + C++20 Direct2D/DirectComposition HUD" -ForegroundColor DarkCyan
Write-Host "  =======================================================" -ForegroundColor Cyan
Write-Host ""

# 1. Stop EVERY running NotchFly or legacy JARVIS Notch process (by name or exe path)
Stop-Process -Name notchfly, jarvis-gpu, jarvis-notch, jarvis-notch-live, jarvis, JARVIS-Notch -Force -ErrorAction SilentlyContinue
Get-Process -ErrorAction SilentlyContinue | Where-Object {
    $_.ProcessName -notmatch 'powershell|pwsh|cmd|conhost|WindowsTerminal' -and
    (($_.Path -and $_.Path -match 'jarvis|notchfly') -or ($_.MainWindowTitle -and $_.MainWindowTitle -match 'J\.A\.R\.V\.I\.S|JARVIS Notch'))
} | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 500

# 2. Remove ALL legacy JARVIS Notch startup entries, shortcuts, and old binaries
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$runProps = (Get-ItemProperty -Path $RunKey -ErrorAction SilentlyContinue).PSObject.Properties
foreach ($p in $runProps) {
    if ($p.Name -match 'jarvis|notch' -and $p.Name -ne 'NotchFly') {
        Remove-ItemProperty -Path $RunKey -Name $p.Name -Force -ErrorAction SilentlyContinue
    }
}
$StartupFolder = [Environment]::GetFolderPath("Startup")
Get-ChildItem -Path $StartupFolder -ErrorAction SilentlyContinue | Where-Object {
    $_.Name -match 'jarvis|notch'
} | Remove-Item -Force -ErrorAction SilentlyContinue

# Remove old standalone JARVIS install folders so old binaries cannot be launched again
foreach ($oldDir in @(
    (Join-Path $env:LOCALAPPDATA "JARVIS-Notch-Native"),
    (Join-Path $env:LOCALAPPDATA "JARVIS-Notch"),
    (Join-Path $env:LOCALAPPDATA "Programs\JARVIS-Notch")
)) {
    if (Test-Path $oldDir) {
        Remove-Item -Path $oldDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

New-Item -ItemType Directory -Force -Path $FontsDir | Out-Null

# 3. Download latest notchfly.exe (or copy local release build)
$TargetExe = Join-Path $InstallDir "notchfly.exe"
$LocalBuilt = if ($PSScriptRoot) { Join-Path $PSScriptRoot "native\target\release\notchfly.exe" } else { "" }
if ($LocalBuilt -and (Test-Path $LocalBuilt)) {
    Copy-Item $LocalBuilt $TargetExe -Force
    Copy-Item (Join-Path $PSScriptRoot "assets\fonts\SF-Pro-*.otf") $FontsDir -Force -ErrorAction SilentlyContinue
    Write-Host "    + Installed from local Rust+C++ release build!" -ForegroundColor Green
} else {
    Write-Host "  [NotchFly] Downloading latest notchfly.exe (v3.2.0)..." -ForegroundColor Cyan
    Invoke-WebRequest -Uri $ExeUrl -OutFile $TargetExe -UseBasicParsing -TimeoutSec 60
    Write-Host "    + Downloaded notchfly.exe!" -ForegroundColor Green
}

Set-ItemProperty -Path $RunKey -Name "NotchFly" -Value "`"$TargetExe`""
Start-Process -FilePath $TargetExe -WorkingDirectory $InstallDir
Start-Sleep -Milliseconds 700
$running = Get-Process -Name notchfly -ErrorAction SilentlyContinue | Select-Object -First 1
Write-Host ""
if ($running) {
    Write-Host "  NotchFly is live (PID $($running.Id))! Old JARVIS versions removed." -ForegroundColor Green
} else {
    Write-Host "  NotchFly installed to $TargetExe. Launch it anytime from there." -ForegroundColor Yellow
}
Write-Host "  Press Ctrl+/ anytime to open the HUD, or Ctrl+, for Settings." -ForegroundColor DarkCyan
