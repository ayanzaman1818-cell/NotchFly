<div align="center">

# NotchFly

**A native Dynamic Island & bring-your-own-AI overlay for Windows 11.**
Pure **Rust + C++20 Direct2D/DirectComposition** — zero Electron, zero WebView2, `<1%` idle CPU, works with **any local LLM or cloud API**.

[![License: MIT](https://img.shields.io/badge/License-MIT-white.svg?style=flat-square)](LICENSE)
[![Windows 11](https://img.shields.io/badge/Windows-11-0A84FF?style=flat-square&logo=windows11&logoColor=white)](https://github.com/ayanzaman1818-cell/NotchFly/releases)
[![Rust + C++20](https://img.shields.io/badge/Overlay-Rust%20%2B%20C%2B%2B20%20Direct2D-18181B?style=flat-square)](native/jarvis_gpu)
[![Any LLM / BYOK](https://img.shields.io/badge/AI-Local%20%7C%20OpenAI%20%7C%20Claude%20%7C%20Gemini%20%7C%20OpenRouter-30D158?style=flat-square)](#bring-your-own-llm-local-or-any-cloud-api)

https://github.com/user-attachments/assets/e1e3ee45-f592-4e2a-81d6-e2898004a9ea

[Quick Install](#-quick-install-30-seconds) · [Why Native Rust + C++20](#-why-not-electron-or-webview2) · [Features](#-features) · [Live Activities API](#-live-activities-plugin-api) · [Build from Source](#-build-from-source)

</div>

---

## Why Not Electron or WebView2?

macOS has polished notch utilities like NotchNook and Boring Notch. On Windows, most desktop overlays and AI assistants wrap Chromium/Electron (~300–500 MB RAM) and steal focus or break fullscreen games.

**NotchFly** is built directly on **Rust + C++20 Direct2D, DirectWrite, and DirectComposition** (`notchfly.exe`):

| Metric | Typical Electron Overlay | Old PySide6 Prototype | **NotchFly (`v3.0`)** |
| :--- | :---: | :---: | :---: |
| **Rendering Engine** | Chromium / HTML | CPU `QPainter` | **Native C++20 Direct2D + DirectComposition** |
| **Idle CPU Usage** | 2–5% | 3–8% | **`< 1%` (0 FPS when settled)** |
| **Fullscreen Games / Video** | Polling / glitches | Polling | **Event-driven Win32 `SetWinEventHook` auto-hide** |
| **Motion & Click-Through** | CSS / box-hit | Manual regions | **144 Hz critically damped springs + per-pixel click-through** |
| **Works Offline / Standalone** | Rarely | Partial | **Yes — Music, Lyrics, Timers, File Shelf & Companion work with zero API keys** |

---

## Visual Showcase

### Collapsed Single-Focus Pill States
| Idle / Ambient | Focus Timer | Voice / Listening |
| :---: | :---: | :---: |
| ![Idle Ambient](assets/screenshots/notch-idle-ambient.png) | ![Focus Timer](assets/screenshots/notch-focus-timer.png) | ![Voice Listening](assets/screenshots/notch-voice-listening.png) |
| *Glanceable clock & status* | *Progress ring & tabular countdown* | *Blue rim glow + live waveform* |

### Interactive Overlays & Settings Studio (`Ctrl + ,`)
| AI Dropzone | Permission Gate | Settings Studio |
| :---: | :---: | :---: |
| ![AI Dropzone](assets/screenshots/notch-ai-dropzone.png) | ![Permission Gate](assets/screenshots/notch-permission-gate.png) | ![Settings Customize](assets/screenshots/notch-settings-customize.png) |
| *Drop files to Summarize, Extract Tasks, or QR Share* | *Fail-closed Approve / Cancel for sensitive actions* | *Themes, glass, geometry, keybinds & Reduced Motion* |

---

## Features

### Native Dynamic Island (`notchfly.exe` — Standalone)
- **Unified Multi-Live-Activity Notch**: Shows **Music**, **Active Calls**, and **Focus Timers** together inside one continuous notch separated by crisp vertical hairlines — click any inline activity or scroll the mouse wheel to swap which one is primary.
- **Apple HIG Obsidian Dark-Glass UI**: Concentric `9999px → 28px` corner morphing, WCAG AA contrast across 4 themes (`Obsidian`, `Pitch OLED`, `Midnight`, `Graphite`), bundled `SF Pro Display` / `SF Pro Text`, adaptive OKLCH album tinting, and a **Reduced Motion** toggle.
- **Real-Time Rust WASAPI Loopback Audio DSP**: 3-band (`Bass` / `Vocals` / `Treble`) 6-bar album-colored visualizer, smooth 144 Hz seek scrubbing, lossless Windows GSMTC cover art, and 1-click audio output device switching.
- **Synced Lyrics Stage**: Smooth scrolling LRC lyrics (`lrclib.net`) with click-to-seek and `-0.5s / +0.5s` sync offset controls.
- **Dual-Voice Active Call HUD**: Detects Discord, Zoom, Meet, Teams, and WhatsApp calls with live mic/remote audio bars and 1-click hardware mic mute.
- **Two-Way Mobile Companion v2**: Local mDNS (`_jarvis._tcp.local.`) + self-signed ECDSA TLS pinned in a QR code, one-time pairing cookie (`HttpOnly; Secure; SameSite=Strict`), Apple dark-glass PWA, streaming 100 MB+ resumable uploads/downloads (`HTTP Range`), and manual clipboard sync.

### Bring Your Own LLM (Local or Any Cloud API)
- **Universal Provider Picker in Settings (`Ctrl + ,`)**: Plug in **Local** (LM Studio, Ollama, llama.cpp), **OpenAI**, **Anthropic (Claude)**, **Google Gemini**, **Groq**, **OpenRouter**, or any **Custom OpenAI-compatible** `Base URL` + `Model ID` + `API Key`.
- **Hold `Right Alt` to Ask NotchFly**: Morphs smoothly through `Listening` (Blue) → `Thinking` (Indigo) → `Acting` (Emerald live tool steps) → an **inline morphed AI reply text box** right inside the notch (no notification toast spam).
- **Local `Qwen3-4B` + Auto Vision Bridge**: Runs locally via LM Studio or Modal ([`AyanZaman19/jarvis-qwen3-4b-gguf`](https://huggingface.co/AyanZaman19/jarvis-qwen3-4b-gguf)) with static KV-prefix caching, automatically handing screenshot/image turns to Google Gemini Vision.
- **Native Computer-Use (Click & Type on Screen)**: Uses 100% local Windows UI Automation (`desktop_ui_tree`) for exact button/input coordinates plus native Win32 `SendInput` (full Unicode, Per-Monitor v2 DPI aware) — works across Chrome, VS Code, Electron, Discord, Spotify, and Win11 apps.
- **Fail-Closed Permission Gate**: Every one of the 100+ tools is risk-classified (`safe`, `confirm`, `block`). Sensitive windows (banking, checkout, Gmail, Settings, password managers) escalate automatically, credential typing is hard-blocked, and timeouts default to **Deny** with SQLite audit logging.
- **Silent Continual Learning**: Runs a quiet nightly reflection cycle using SQLite FTS5 (BM25) + vector similarity to consolidate facts, behavioral rules from your corrections, and reusable PC playbooks.
- **VoiceOS & Kokoro Local TTS**: Hands-free `"Hey JARVIS"` wake word, `Ctrl+Shift+D` in-place dictation, and local Kokoro TTS with echo-aware barge-in.

---

## Live Activities Plugin API

Push custom progress bars, build trackers, download status, or interactive buttons straight to the notch from any script over `127.0.0.1:18766` (authenticated with your per-install Bearer token at `%APPDATA%\NotchFly\activity_token`):

```bash
curl -X PUT http://127.0.0.1:18766/activities/cargo-build \
  -H "Authorization: Bearer $(cat "$APPDATA/NotchFly/activity_token")" \
  -H "Content-Type: application/json" \
  -d '{"source":"cargo","kind":"build","title":"Building notchfly","progress":0.65}'
```

---

## Quick Install (30 Seconds)

**Standalone Desktop Mode** (Music, Lyrics, Focus Timer, Call HUD, File Shelf, Mobile Companion) works out of the box with **zero API keys**.

Open **PowerShell** on Windows 11:

```powershell
irm https://raw.githubusercontent.com/ayanzaman1818-cell/NotchFly/main/install.ps1 | iex
```

Or download the latest prebuilt binary directly from **[GitHub Releases](https://github.com/ayanzaman1818-cell/NotchFly/releases/latest)**.

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| **Hold `Right Alt`** | Push-to-talk **Ask NotchFly** (compact morphed notch) |
| `Ctrl + /` | Toggle Expanded HUD Dashboard |
| `Ctrl + Alt + Space` | Tap-to-ask NotchFly (auto-stop VAD) |
| `Alt + Space` | Spotlight Command Bar (apps, math, AI) |
| `Ctrl + Shift + D` | Toggle VoiceOS in-place dictation |
| `Ctrl + Shift + U` | Open AI Dropzone & Mobile QR Companion |
| `Ctrl + ,` | Open Settings Studio |
| `Esc` | Collapse / cancel active listening or run |

---

## Build from Source

Requires Rust (`stable-x86_64-pc-windows-msvc`), Visual Studio C++20 Build Tools, and Python 3.11+ (optional for the AI agent sidecar):

```powershell
git clone https://github.com/ayanzaman1818-cell/NotchFly.git
cd NotchFly

# 1. Build the pure Rust + C++20 Direct2D GPU Notch
cargo +stable-x86_64-pc-windows-msvc build --release --manifest-path native\Cargo.toml -p jarvis_gpu

# 2. Run standalone immediately
.\native\target\release\jarvis-gpu.exe

# 3. (Optional) Start the Python 100-tool AI agent sidecar
py -m venv .venv
.\.venv\Scripts\Activate.ps1
pip install -r requirements-notch.txt
Copy-Item .env.example .env
py main.py
```

---

## License

Licensed under the **[MIT License](LICENSE)** — free to use, fork, and build plugins on top of.
