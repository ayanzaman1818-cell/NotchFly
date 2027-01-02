$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$RepoOwner   = "ayanzaman1818-cell"
$RepoName    = "NotchFly"
$RepoUrl     = "https://github.com/$RepoOwner/$RepoName"
$RawBase     = "https://raw.githubusercontent.com/$RepoOwner/$RepoName/main"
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
Start-Sleep -Milliseconds 600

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

# 3. Install bundled SF Pro Display & SF Pro Text fonts so typography matches identically
$FontFiles = @(
    "SF-Pro-Display-Regular.otf",
    "SF-Pro-Display-Medium.otf",
    "SF-Pro-Display-Semibold.otf",
    "SF-Pro-Display-Bold.otf",
    "SF-Pro-Text-Regular.otf",
    "SF-Pro-Text-Semibold.otf",
    "SF-Pro-Text-Bold.otf"
)
$LocalFonts = if ($PSScriptRoot) { Join-Path $PSScriptRoot "assets\fonts" } else { "" }
$DownloadedFonts = 0
foreach ($f in $FontFiles) {
    $dst = Join-Path $FontsDir $f
    if (-not (Test-Path $dst) -or ((Get-Item $dst).Length -lt 100000)) {
        $srcLocal = if ($LocalFonts) { Join-Path $LocalFonts $f } else { "" }
        if ($srcLocal -and (Test-Path $srcLocal)) {
            Copy-Item $srcLocal $dst -Force
        } else {
            if ($DownloadedFonts -eq 0) {
                Write-Host "  [NotchFly] Downloading SF Pro typography pack..." -ForegroundColor Cyan
            }
            Invoke-WebRequest -Uri "$RawBase/assets/fonts/$f" -OutFile $dst -UseBasicParsing -TimeoutSec 45
        }
        $DownloadedFonts++
    }
}
if ($DownloadedFonts -gt 0) {
    Write-Host "    + Installed $DownloadedFonts SF Pro font files!" -ForegroundColor Green
}

# 4. Download latest notchfly.exe (or copy local release build)
$TargetExe = Join-Path $InstallDir "notchfly.exe"
$LocalBuilt = if ($PSScriptRoot) { Join-Path $PSScriptRoot "native\target\release\notchfly.exe" } else { "" }
if ($LocalBuilt -and (Test-Path $LocalBuilt)) {
    Copy-Item $LocalBuilt $TargetExe -Force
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
    Write-Host "  NotchFly is live (PID $($running.Id)) with SF Pro fonts!" -ForegroundColor Green
} else {
    Write-Host "  NotchFly installed to $TargetExe. Launch it anytime from there." -ForegroundColor Yellow
}
Write-Host "  Press Ctrl+/ anytime to open the HUD, or Ctrl+, for Settings." -ForegroundColor DarkCyan
