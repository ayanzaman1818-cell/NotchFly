# Phase 4: One-Click Standalone Windows Installer Builder for The J.A.R.V.I.S GPU Notch
# Builds `jarvis-gpu.exe` (Rust + C++20 Direct2D/DirectComposition), bundles SF Pro fonts,
# and creates a portable distribution + self-extracting `JARVIS-Notch-Setup.exe` via Windows IExpress.

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path "$PSScriptRoot\..").Path
$DistDir = Join-Path $RepoRoot "dist\JARVIS-Notch-Native"
$SetupOut = Join-Path $RepoRoot "dist\JARVIS-Notch-Setup.exe"

Write-Host "[1/4] Building jarvis-gpu.exe (MSVC Rust + C++20 Direct2D/DirectComposition)..." -ForegroundColor Cyan
& cargo +stable-x86_64-pc-windows-msvc build --release --manifest-path (Join-Path $RepoRoot "native\Cargo.toml") -p jarvis_gpu
if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed." }

Write-Host "[2/4] Assembling standalone portable package -> $DistDir" -ForegroundColor Cyan
if (Test-Path $DistDir) { Remove-Item $DistDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $DistDir "fonts") | Out-Null

Copy-Item (Join-Path $RepoRoot "native\target\release\jarvis-gpu.exe") (Join-Path $DistDir "jarvis-gpu.exe")
Copy-Item (Join-Path $RepoRoot "assets\fonts\SF-Pro-*.otf") (Join-Path $DistDir "fonts\") -ErrorAction SilentlyContinue

# Tiny zero-prompt installer helper bundled inside the SFX
$InstallCmd = @'
@echo off
setlocal
set "TARGET=%LOCALAPPDATA%\JARVIS-Notch-Native"
mkdir "%TARGET%\fonts" 2>nul
copy /Y "%~dp0jarvis-gpu.exe" "%TARGET%\jarvis-gpu.exe" >nul
copy /Y "%~dp0fonts\*.otf" "%TARGET%\fonts\" >nul 2>nul
copy /Y "%~dp0*.otf" "%TARGET%\fonts\" >nul 2>nul
reg add "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v "JARVISGpuNotch" /t REG_SZ /d "\"%TARGET%\jarvis-gpu.exe\"" /f >nul
start "" "%TARGET%\jarvis-gpu.exe"
echo Installed The J.A.R.V.I.S GPU Notch to %TARGET%!
'@
Set-Content -Path (Join-Path $DistDir "install_native.cmd") -Value $InstallCmd -Encoding ASCII

Write-Host "[3/4] Creating portable ZIP..." -ForegroundColor Cyan
$ZipOut = Join-Path $RepoRoot "dist\JARVIS-Notch-Native-win64.zip"
if (Test-Path $ZipOut) { Remove-Item $ZipOut -Force }
Compress-Archive -Path "$DistDir\*" -DestinationPath $ZipOut -CompressionLevel Optimal

Write-Host "[4/4] Building 1-click JARVIS-Notch-Setup.exe via Windows IExpress..." -ForegroundColor Cyan
$iexpress = Join-Path $env:WINDIR "System32\iexpress.exe"
if (Test-Path $iexpress) {
    $SedPath = Join-Path $RepoRoot "dist\jarvis_setup.sed"
    $FilesList = Get-ChildItem $DistDir -File
    $FontFiles = Get-ChildItem (Join-Path $DistDir "fonts") -File -ErrorAction SilentlyContinue
    $Lines = @(
        "[Version]",
        "Class=IEXPRESS",
        "SEDVersion=3",
        "[Options]",
        "PackagePurpose=InstallApp",
        "ShowInstallProgramWindow=0",
        "HideExtractAnimation=1",
        "UseLongFileName=1",
        "InsideCompressed=0",
        "CAB_FixedSize=0",
        "CAB_ResvCodeSigning=0",
        "RebootMode=N",
        "InstallPrompt=",
        "DisplayLicense=",
        "FinishMessage=",
        "TargetName=$SetupOut",
        "FriendlyName=The J.A.R.V.I.S GPU Notch",
        "AppLaunched=cmd /c install_native.cmd",
        "PostInstallCmd=<None>",
        "AdminQuietInstCmd=",
        "UserQuietInstCmd=",
        "SourceFiles=SourceFiles",
        "[Strings]"
    )
    $idx = 0
    foreach ($f in $FilesList) { $Lines += "FILE$idx=$($f.Name)"; $idx++ }
    foreach ($f in $FontFiles) { $Lines += "FILE$idx=$($f.Name)"; $idx++ }
    $Lines += "[SourceFiles]"
    $Lines += "SourceFiles0=$DistDir\"
    if ($FontFiles) { $Lines += "SourceFiles1=$DistDir\fonts\" }
    $Lines += "[SourceFiles0]"
    $idx = 0
    foreach ($f in $FilesList) { $Lines += "%FILE$idx%="; $idx++ }
    if ($FontFiles) {
        $Lines += "[SourceFiles1]"
        foreach ($f in $FontFiles) { $Lines += "%FILE$idx%="; $idx++ }
    }
    Set-Content -Path $SedPath -Value ($Lines -join "`r`n") -Encoding ASCII
    & $iexpress /N /Q $SedPath | Out-Null
    Remove-Item $SedPath -Force -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "Build complete!" -ForegroundColor Green
Get-ChildItem (Join-Path $RepoRoot "dist") -File | Select-Object Name, @{N='SizeMB';E={[math]::Round($_.Length/1MB,2)}}
