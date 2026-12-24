# J.A.R.V.I.S. — Update Log & Release Notes

## v3.12.0-dev — Moderate Design Overhaul: Unified Token System, Single-Focus Collapsed Priority, Reorganised HUD & Consistent Screens (2026-12-24)

### Design Refresh (`native/jarvis_gpu/src/theme_tokens.rs`, `ui.rs`, `ui_settings.rs`, `prefs.rs`)
- **Unified Design System Tokens (`theme_tokens.rs`):** Single source of truth for spacing (`4/8/12/16/20 px`), typography (`10.5–24 px`), concentric corner radii, control heights (`28/32/36 px`), motion speeds (`MotionTokens`), shared buttons (`draw_button`), badges (`draw_badge`), section headers (`draw_section_header`), and unified Empty / Loading / Error states (`draw_state_panel`).
- **WCAG AA Contrast Verified Across All 4 Themes:** Upgraded muted text token (`57%` white) and added unit tests proving `TEXT_PRIMARY`, `TEXT_SECONDARY`, and `TEXT_MUTED` all pass `>= 4.5:1` contrast on Obsidian, Pitch OLED, Midnight, and Graphite.
- **In-App Reduced Motion Setting:** Added `customization.reduced_motion` toggle in **Settings → Customize**, honoured across shape springs, morph cross-fades, tab slides, orb physics, and collapsed state glows alongside Windows OS `SPI_GETCLIENTAREAANIMATION`.
- **Collapsed Notch Refresh:** Enforced a clean single-focus priority stack (`Call > Listening > Acting > Thinking > Timer > Music > Live Activity > Calm Idle`) with subtle semantic rim glows + icons/labels for **Listening** (Blue), **Thinking** (Indigo), and **Acting** (Emerald), replacing the crowded multi-column strip.
- **Expanded HUD Hierarchy:** Calmer header (Title + Status | Weather · Clock | `More`, `Settings`, `Pin`), tucked **More Tools** drawer (`Quick Chat`, `AI Dropzone`, `File Shelf`, `Synced Lyrics`), generous `16 px` outer padding & `12 px` card gaps (`636 × 288`), and solid primary **Ask J.A.R.V.I.S.** CTA leading secondary tonal pills + quiet **Tuck**.
- **Settings & AI Dropzone Consistency:** Fixed the Settings → General toggle row overflow with a smooth scrollable viewport (`30 px` rows with centered switches + scroll fades), extended Customize scroll range, and aligned Settings and AI Dropzone onto shared cards, buttons, badges, and Empty / Loading / Error states.

---

## v3.11.0-dev (Workstream G) — Two-Way Mobile Companion v2 (mDNS + Pinned HTTPS QR + Resumable 100 MB PWA) (2026-12-24)

### Secure LAN Mobile Companion (`native/jarvis_gpu/src/native_airdrop.rs`, `activities.rs`, `main.rs`, `prefs.rs`, `ui_settings.rs`)
- **Feature Flag:** Gated behind **Settings → General → Mobile Companion v2 (HTTPS)** (`general.mobile_companion_v2`, default `false`, configurable `general.companion_max_mb` = `256` MB).
- **Discovery & Pinned HTTPS Pairing:** Advertises `_jarvis._tcp.local.` over LAN via `mdns-sd` (Apache-2.0/MIT) and generates a self-signed ECDSA P-256 TLS certificate (`rcgen` + `rustls`, Apache-2.0/MIT) whose SHA-256 fingerprint is pinned in the pairing QR alongside a one-time 32-hex pairing token (`https://<lan-ip>:<port>/?t=<token>&fp=<fp16>`). Pairing exchanges the one-time token for an `HttpOnly; Secure; SameSite=Strict` session cookie; unpaired devices receive `401 Unauthorized` on every route.
- **Lightweight PC-Served PWA (Zero App Store):** Serves a sleek dark-glass mobile PWA (`/`, `/manifest.webmanifest` with Android Chrome Web Share Target `/api/share-target`, `/sw.js`) featuring multi-file/photo uploads (explicit button for iOS Safari), text/link sending, PC Dropzone shelf pull, and **manual-only** Push/Pull Shared Clipboard.
- **Resumable 100 MB+ Streaming & Idle Auto-Stop:** Streams uploads directly to disk in 64 KB chunks (`POST /api/upload?id=&offset=&total=&name=`) and downloads with full HTTP `Range` (`206 Partial Content`), auto-stopping both the HTTPS listener and mDNS advertisement after 10 minutes of idle inactivity.
- **PC Live Activity Cards:** Incoming phone files, links, text, and clipboard pushes appear as actionable Live Activity cards on the notch with **Open / Copy / Save to…** buttons.
- **Tests:** Added 3 Rust tests in `native_airdrop.rs` proving unpaired `401` rejection, one-time pairing token consumption/replay rejection, configurable size-cap `413` enforcement, self-signed TLS generation, and a real **100 MB** chunked upload + `206 Partial Content` Range download round-trip.

---

## v3.10.0-dev (Workstream A4) — Improved Obsidian Glass Fallback (HostBackdropBrush Evaluated & Rejected) (2026-12-24)

### A4 Evaluation & Zero-Overhead Obsidian Glass (`native/jarvis_gpu/cpp/renderer.cpp`, `prefs.rs`, `ui.rs`, `ui_settings.rs`)
- **HostBackdropBrush Experiment Result (Abandoned per Brief v2 Acceptance Rules):** Implemented and benchmarked `Windows.UI.Composition` `HostBackdropBrush` (`DWMWA_USE_HOSTBACKDROPBRUSH` + `GaussianBlur` + `Saturation` + `CompositionGeometricClip`). Loading the WinRT Composition runtime (`CoreMessaging.dll` + `DispatcherQueue` + `DesktopWindowTarget`) added **`+21.52 MB` Private RAM** (`68.51 MB → 90.04 MB`, exceeding the `< 5 MB` limit by >4×) and **`+0.521%` idle CPU** (`0.890% → 1.411%`). Cleanly reverted per Brief v2 Section 4 A4.
- **Improved Obsidian Fake Glass (`customization.improved_glass`, default `false`):** Implemented the Brief v2 fallback directly inside the zero-overhead Direct2D pipeline: subtle vertical obsidian depth gradient, top-lit `1 px` inner rim highlight (`~9.5%` white tapering cleanly along the ears), and a cached 64×64 deterministic monochrome micro-grain texture (`16 KB` VRAM, `+0.0 MB` RAM, `+0.0%` idle CPU). Toggleable in **Settings → Customize → Improved Obsidian Glass**.

---

## v3.9.0-dev (Workstream A3) — Adaptive OKLCH Ambient Tint with WCAG 4.5:1 Contrast Guard & 500 ms Easing (2026-12-24)

### Perceptual OKLCH Tinting & Contrast Safety (`native/jarvis_gpu/src/tint.rs`, `prefs.rs`, `ui.rs`, `ui_settings.rs`)
- **Feature Flag:** Gated behind **Settings → Customize → Adaptive OKLCH Tint (WCAG)** (`customization.oklch_tint`, default `false`).
- **OKLCH Chroma & Lightness Clamping:** Converts extracted album-art sRGB colors into Björn Ottosson's OKLCH perceptual space, capping chroma (`C <= 0.085`) and lightness (`L <= 0.25`) so ambient background mesh/card layers stay refined inside the dark-glass obsidian aesthetic even for neon covers.
- **WCAG 4.5:1 Verification + Neutral Fallback:** Computes exact WCAG 2.1 contrast ratios for both primary (`#FFFFFF`) and secondary (`65% white`) text over the composited tinted surface, automatically falling back to neutral obsidian if contrast drops below `4.5:1`.
- **500 ms Track-Change Easing:** `AdaptiveTintAnimator` eases tint transitions over ~500 ms (`tau = 0.165 s`) whenever tracks switch.
- **Tests:** Added 3 Rust unit tests in `tint.rs` verifying neon OKLCH clamping + WCAG 4.5:1 guarantees, bright-surface neutral fallback, and 500 ms track-change easing.

---

## v3.8.0-dev (Workstream A2) — Choreographed Morph Cross-Fades, Interruptible Tab Slides, Tactile Press Physics & Text Layout Cache (2026-12-24)

### Motion Choreography & GPU Text Cache (`native/jarvis_gpu/src/morph.rs`, `renderer.cpp`, `ffi.rs`, `ui.rs`, `ui_pages.rs`, `ui_settings.rs`)
- **Feature Flag:** Gated behind **Settings → Customize → Micro-Morphs & Press Physics** (`customization.micro_morphs`, default `false`).
- **Shape-Synchronized Morph Cross-Fades (`MorphCoordinator`):** Outgoing content fades & scales gently down (`1.00 → 0.96`) across the first 40% of the shape spring; incoming content fades & eases up (`0.965 → 1.00`) across the last 60%, strictly clipped to the live notch silhouette every frame so text never pokes outside the shell.
- **Interruptible Directional Tab Slides (`TabTransition`):** Voice Studio, Utility Hub, and Settings Studio tab switches slide + fade directionally via a critically damped spring that retargets seamlessly from current position and velocity when interrupted mid-flight.
- **Tactile Press Physics & Hover Lift (`PressTracker`):** All interactive controls receive a subtle hover elevation sheen (zero scale jumps) and a critically damped `0.975` press scale + slight darken centered on the pressed leaf control.
- **DirectWrite `IDWriteTextLayout` LRU Cache (`renderer.cpp`):** Added a bounded 256-entry DirectWrite layout cache (automatically invalidated on DPI changes) so morphing, sliding, and 144 Hz frames reuse cached `IDWriteTextLayout` instances instead of re-laying out text every frame.
- **Tests:** Added 5 Rust unit tests in `morph.rs` covering 40/60 morph choreography, equal-size fallback, mid-flight interruptible tab switches, `0.975` zero-overshoot press physics, and reduced-motion identity behavior.

---

## v3.7.0-dev (Workstream A1) — Spring-Driven Living Agent Orb States (2026-12-24)

### Continuous Layered Orb, Audio Envelope Follower & Reduced-Motion Support (`native/jarvis_gpu/src/orb.rs`, `renderer.cpp`)
- **Feature Flag:** Gated behind **Settings → Customize → Living Orb v2 (Spring States)** (`customization.orb_v2`, default `false` — preserves legacy orb until enabled).
- **Four Continuous Living States:** *Idle* (slow, near-static obsidian breathing), *Listening* (real 16 kHz multi-mic RMS → 30 ms attack / 200 ms release envelope follower → critically damped spring), *Thinking / Tool Running* (counter-rotating orbital telemetry pulse ring + indigo-violet hue shift), and *Speaking* (driven by live Kokoro/TTS output RMS envelope). All transitions ease continuously via critically damped springs with monotonic phase integration (zero hard switches, zero 144 Hz jitter).
- **Zero Hidden Cost & Accessibility:** Skips all orb physics and frame ticks when hidden; respects Windows "Animation effects" off (`SPI_GETCLIENTAREAANIMATION`), reducing motion to smooth opacity/glow fades that settle to 0 FPS.
- **Tests:** Added 4 Rust unit tests in `orb.rs` covering envelope attack/release smoothing, continuous monotonic transitions, zero hidden work, and reduced-motion settlement.

---

## v3.6.0-dev (Workstream F) — Native Rust Live Activities Plugin API (`127.0.0.1:18766`) & CLI (2026-12-24)

### Authenticated Plugin API, Priority Queue, Call Preemption & CLI (`native/jarvis_gpu/src/activities.rs`, `scripts/jarvis_activity.py`, `scripts/example_*.py`)
- **Feature Flag:** Gated behind **Settings → General → Live Activities Plugin API** (`general.live_activities_api`, default `false` — returns `503` until enabled).
- **Native Rust Loopback Server (`127.0.0.1:18766`):** Zero Python dependency, zero new crates. Enforces a per-install 32-hex bearer token persisted at `%APPDATA%\JARVIS-Notch\activity_token` (`401 Unauthorized` if missing/invalid), token-bucket rate limiting (30 req/s, burst 60), 64 KB max body, strict `v=1` schema validation, and localhost-only action webhooks.
- **Notch Priority Queue & DND:** Highest-priority activity owns the collapsed pill with queued activity indicator dots + `+N` badge; `kind: "call"` preempts everything with Answer/Decline action callbacks; respects fullscreen/game mode and Windows Do Not Disturb (`SHQueryUserNotificationState`).
- **CLI & Examples:** Added [scripts/jarvis_activity.py](file:///g:/jarvis/scripts/jarvis_activity.py) (`push`, `end`, `list`, `actions`), [scripts/example_build_progress.py](file:///g:/jarvis/scripts/example_build_progress.py), and [scripts/example_download_watcher.py](file:///g:/jarvis/scripts/example_download_watcher.py).
- **Tests:** Added Rust unit tests in `activities.rs` + live HTTP integration tests verifying `401` on unauthenticated calls, malformed payload safety, 10 concurrent activities, call preemption, and TTL expiry.

---

## v3.5.0-dev (Workstream E) — Natural Streaming TTS (`Kokoro-82M` ONNX) with Echo-Aware Barge-In & Orb Envelope (2026-12-24)

### Pluggable Streaming TTS, Zero-Click Chunking & Barge-In (`services/tts_engine.py`, `services/agent_bridge.py`, `native/jarvis_gpu/src/*`)
- **Feature Flags:** Gated behind **Settings → General → TTS Engine** (`general.tts_backend`: `SAPI` default / `Kokoro-82M` local Apache-2.0 / `Edge` opt-in unofficial Microsoft endpoint) and **TTS Voice Barge-In** (`general.tts_barge_in`, default `false`).
- **Kokoro-82M Local Streaming (`services/tts_engine.py`):** Runs `kokoro-v1.0.int8.onnx` + `voices-v1.0.bin` (Apache-2.0, refined British male voice `bm_george`) in a warm persistent Python 3.12 worker, splitting streaming LLM tokens into clauses on the fly, applying 8 ms raised-cosine boundary fades (zero clicks between chunks), and streaming live RMS amplitude envelopes (`tts_envelope`) to `GET /state`.
- **Echo-Aware Barge-In (`main.rs` + `POST /tts/stop`):** When enabled and JARVIS is speaking, monitors CoreAudio mic RMS against the WASAPI loopback speaker reference (`0.048 + spk_peak * 0.65`); sustained user speech (`> 200 ms`) immediately aborts TTS playback (`POST /tts/stop`) and transitions smoothly into Listening mode.
- **Agent Orb Speaking Cadence:** Fed `be.tts_envelope` into the Agent Orb energy target so the orb pulses organically in sync with JARVIS's spoken voice while preserving existing audio ducking.
- **Tests (`tests/test_streaming_tts.py`):** Verified progressive clause splitting, click-free boundary continuity, Kokoro-82M warm TTFA, live RMS envelope, `< 250 ms` barge-in stop latency, and `POST /tts/stop` + `GET /state`.

---

## v3.4.0-dev (Workstream B) — Neural Wake-Word Engine (`openWakeWord` + Silero VAD ONNX) (2026-12-24)

### Low-CPU ONNX Wake Detector & TTS Self-Trigger Suppression (`services/neural_wake.py`, `services/agent_bridge.py`, `native/jarvis_gpu/src/*`)
- **Feature Flag:** Gated behind **Settings → General → Neural Wake Word (ONNX)** (`general.neural_wake_word`, default `false` — Windows SAPI stays active as default & automatic fallback). Configurable `wake_threshold` (`0.45`) and `wake_patience` (`2` consecutive 80 ms frames) in `prefs.json`.
- **Zero-Heavy-Dep ONNX Pipeline (`services/neural_wake.py`):** Runs the 4 official open-source ONNX models (`silero_vad.onnx` MIT + `melspectrogram.onnx`, `embedding_model.onnx`, `hey_jarvis_v0.1.onnx` Apache-2.0 — 5.3 MB total) directly via single-threaded `onnxruntime` + `numpy`. Silero VAD gates mel/embedding/wake inference so non-speech frames skip wake compute completely.
- **Shared Multi-Mic Capture & TTS Suppression:** Keeps Rust's existing shared multi-mic `waveIn` 16 kHz capture (no second exclusive capture; works during Discord/game voice chats) and pauses wake triggers while `voice_engine.is_recording()` or `agent_bridge` reports `tts_speaking: true`.
- **Benchmarks & Tests (`tests/test_neural_wake.py`):** Verified **20/20** `"Hey JARVIS"` attempts (**0** false rejects, `3.39 ms` avg / `4.33 ms` max frame inference, `~163 ms` total latency), **0** false accepts over 10 minutes (7,500 frames) of music + decoy speech, TTS suppression, and subprocess stdin/stdout protocol.

---

## v3.3.0-dev (Workstream H) — Fullscreen, Z-Order, Multi-Monitor Polish, Compact Hands-Free Pill & Local `pc_lock` Routing Fix (2026-12-24)

### Fullscreen Classifier, WinEventHook Z-Order & Mixed-DPI Polish (`native/jarvis_core/src/lib.rs`, `native/jarvis_gpu/src/main.rs`, `native/jarvis_gpu/cpp/renderer.cpp`, `native/jarvis_gpu/src/prefs.rs`, `native/jarvis_gpu/src/ui.rs`, `native/jarvis_gpu/src/ui_settings.rs`)
- **Feature Flags:** Gated behind **Settings → Customize → Event Fullscreen & Z-Order** (`customization.win_event_fullscreen`, default `false`) and **FS Mode** (`Hide` / `Passive Bar` / `Stay On Top`, default `Hide`), plus configurable `fullscreen_allow_apps` / `fullscreen_deny_apps` in `prefs.json`.
- **Event-Driven Foreground & Flicker-Free Z-Order:** Replaced per-frame polling with `SetWinEventHook` (`EVENT_SYSTEM_FOREGROUND`, `EVENT_SYSTEM_MINIMIZEEND`, `EVENT_OBJECT_LOCATIONCHANGE`). Re-asserts `HWND_TOPMOST` with `SWP_NOOWNERZORDER` only when z-order was actually lost, drops redundant `WS_EX_LAYERED` on pure DirectComposition overlays, and skips idle GPU presents when settled.
- **Fullscreen Debounce & Passive Mode:** 250 ms entry debounce, 0 ms immediate exit; Passive mode shows an unobtrusive `84×5` click-through bezel sliver with zero render loop and below-normal thread priority.
- **Mixed-DPI & Monitor Hot-Plug:** Added `WM_DPICHANGED` and `WM_DISPLAYCHANGE` handlers recreating swap chain/D2D targets and clearing DirectWrite format caches so text re-rasterizes razor-sharp at any DPI, while preserving `DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE` and `DWMWCP_DONOTROUND`.
- **Hands-Free Compact Wake Pill:** Saying `"Hey JARVIS"` / `"JARVIS"` now reveals a compact music-sized (`252×30`) Listening pill with a clean Apple Blue mic icon instead of expanding the full Agent Orb.
- **Local 4B Tool Router Fix (`brain/gemini.py`):** Split the overloaded 8-tool `"pc"` bucket so `"lock my pc"` routes directly to `pc_lock` (instead of slicing off at index 4 and calling `pc_status`).
- **Tests:** Added 7 Rust unit tests in `jarvis_core` (`fullscreen_tests`) covering mocked borderless games, maximized Chrome, F11 fullscreen, shell classes, allow/deny lists, QUNS states, and secondary monitors.

---

## v3.2.0-dev (Workstream D) — Interactive Permission Gate Wiring & Tool Risk Classification (2026-12-24)

### Tool Risk Tagging, Pause/Approve Gate & SQLite Audit Log (`tools/risk.py`, `services/permission_gate.py`, `brain/agent.py`, `services/agent_bridge.py`, `database/repository.py`, `native/jarvis_gpu/src/*`)
- **Feature Flag:** Gated behind **Settings → General → Permission Gate (Safety)** (`general.permission_gate`, default `false` until enabled).
- **99-Tool Risk Classification (`tools/risk.py`):** Tagged every registered tool as `safe`, `confirm`, or `block`. Mutating external actions (Gmail, Calendar, Drive, Composio mutations, file/note/expense deletions, PC kill/power/lock/download) default to `confirm`; `desktop_click` / `desktop_type` / `desktop_hotkey` dynamically escalate to `confirm` on configurable sensitive windows (checkout, email compose, banking, system settings) and `block` on password/credential prompts.
- **Pause/Approve Gate & Timeout=Deny (`services/permission_gate.py`):** Pauses `brain/agent.py` before executing `confirm` tools, emits `approval_required` over SSE AND exposes active prompts on `GET /state`, waits up to 60s (defaulting to **deny** on timeout or cancel), and logs every decision (`approved`, `approved_session`, `denied`, `timeout`, `cancelled`, `blocked`) to SQLite `permission_decisions`.
- **Notch Permission Gate UI & Voice Confirm:** Added expandable **Details** preview, optional **"Always allow this tool for this session"** toggle, keyboard shortcuts (`Enter`/`Y` approve, `Esc`/`N` cancel), and explicit voice confirmation (`"confirm"` / `"cancel"`, never auto-approved).
- **Tests:** Added `tests/test_permission_gate.py` verifying all 99 risk classifications, context escalation, 16 `confirm` tool categories leaving 0 side effects on Cancel, timeout=deny, Approve, session-allow, `block`, and SQLite audit persistence.

---

## v3.1.0-dev (Workstream C) — Real-Time Streaming Agent Feedback & Cooperative Stop/Cancel (2026-12-24)

### Streaming Agent SSE Protocol & Live Notch Tool Pills (`services/agent_bridge.py`, `services/tool_labels.py`, `brain/agent.py`, `native/jarvis_gpu/src/*`)
- **Feature Flag:** Gated behind **Settings → General → Streaming Agent & Stop** (`general.streaming_agent`, default `false` — existing `/agent` & `/chat` behavior stays unchanged until enabled).
- **Versioned SSE Event Stream (`v=1`):** Added `POST /runs`, `GET /runs/{id}/events` (`text/event-stream`), `POST /runs/{id}/cancel`, and `GET /runs` on `127.0.0.1:18765`, emitting `run_started`, `step_started`, `step_finished`, `token`, `run_finished`, `run_cancelled`, and `error`.
- **99-Tool Human-Friendly Labels (`services/tool_labels.py`):** Mapped all 99 registered tools to concise active status labels (e.g. `"Checking Gmail…"`, `"Opening Spotify…"`, `"Looking at screen…"`) with a clean fallback for unmapped tools.
- **Cooperative Cancellation:** Checks the run's `asyncio.Event` before every LLM call, tool call, and token burst, and cancels in-flight async tasks via `POST /runs/{id}/cancel` (triggered from the Notch **Stop** button or `Esc` when Voice/Chat is open).
- **Notch UI:** Displays an animated row of compact tool-step pills (up to 2 recent pills + `"+N steps"` overflow badge) with spinning progress rings, green check / red cross completion icons, progressive reply streaming, and a red **Stop** button in Agent Orb & Quick Chat.
- **Tests:** Added `tests/test_streaming_agent.py` verifying 99/99 tool label coverage, SSE v1 schema, `<500 ms` first-step visibility, and 10/10 cooperative cancellations halting before the next tool with 0 zombie runs.

---

## v2.6.0 — Dynamic Island PC Dashboard, Live Album Cover & Audio Visualizer, Local LM Studio (Qwen3 8B) & Live Hot-Reload (2026-11-22)

### 1. Dynamic Island PC Home Dashboard & Live Music Visualizer (`services/desktop_overlay.py`, `tools/pc_control.py`)
- **Idle Notch Live Album Cover & WASAPI Audio Visualizer (`212×23`):**
  - When a song plays on Spotify or YouTube Music, the pitch-black idle notch expands horizontally (`212×23px`) to show the track's **rounded Album Cover** on the left, **`JARVIS`** in the center, and a **6-bar 30fps Live Audio Visualizer** on the right.
  - **Real-Time Windows CoreAudio Sync (`_WindowsAudioPeakMeter`):** Reads live master audio output amplitude directly from Windows WASAPI (`IAudioMeterInformation::GetPeakValue`) via zero-dependency `ctypes` COM calls so the bars bounce to the actual beat of the song.
  - **Blurry Album-Cover Visualizer Palette:** Fetches the track's album cover in the background (via Deezer / iTunes API), applies a Gaussian blur + saturation boost (`ImageFilter.GaussianBlur(radius=4)`), and colors the dancing visualizer bars and their soft outer glow with the blurred background colors while keeping the notch body pure black (`#07080b`).
- **Full PC Home Dashboard (`🏠` Home Tab):**
  - Clicking the notch (or pressing `Ctrl + /`) now opens directly to the **PC Home Dashboard**, while **JARVIS AI Chat** is tucked into its own dedicated **`✨` Sparkle Icon** in the top navigation bar.
  - **Now Playing Media Card:** Live track title, album artwork thumbnail, and working **`⏮` (Rewind/Previous)**, **`⏯` (Play/Pause)**, and **`⏭` (Fast-Forward/Next)** transport buttons powered by `KEYEVENTF_EXTENDEDKEY` + direct `WM_APPCOMMAND` (`0x0319`) posting to background Spotify windows.
  - **CPU & RAM Health in Words with Icons:** Zero-overhead `<0.1ms` Win32 `GetSystemTimes` and `GlobalMemoryStatusEx` cards displaying **CPU Usage** and **RAM Usage** in plain words with color-coded icons (`🟢 Low`, `🔵 Normal`, `🟠/🔴 High`).
  - **Important Events & Schedule Card:** Combines today's Google Calendar events (refreshed in the background via Composio), upcoming reminders (`⏰`), and open/high-priority tasks (`🔥` / `📌`).

### 2. Local LM Studio Engine (Qwen3 8B) & Continuous Self-Refresh Learning (`brain/gemini.py`, `tools/student.py`, `services/scheduler.py`)
- **LM Studio (`http://127.0.0.1:1234/v1`) & Qwen3 8B Support (`lmstudio:qwen3-8b`):**
  - Added smart tool pruning (`_select_relevant_tools_for_local`, capping schemas to `<=8` relevant tools) so local models never overflow a 4,096-token context window with all 99 tool definitions.
  - Added automatic `/no_think` injection for Qwen3 models for instant ~25–35 tok/sec responses, automatic pure-chat retry on `400 Bad Request` tool-template errors (without retrying on timeouts), and persistent `.env` saving when switching models in the Desktop Notch or `/model`.
- **Automatic Live Web Grounding & Casual Reading Loop:**
  - **Pre-Flight Web Grounding (`_extract_auto_grounding_topic`):** Automatically runs a 1-second DuckDuckGo search before drafting emails or answering questions about real-world topics/games/events (such as *Grand Theft Auto VI*) so local models never rely on outdated training cutoffs.
  - **Zero-Token Background Casual Reading (`run_casual_reading_refresh`):** Every 3 hours in the background (using 0% local LLM CPU so it never contends with live chat slots), JARVIS casually browses current world events, games, tech releases, and topics the user recently discussed, saving compact `Casual Reading` cards into its Second Brain for automatic prompt recall.

### 3. Optional Voice Replies & Live Code Hot-Reload (`main.py`, `services/telegram.py`, `tools/comms.py`)
- **Text-Only Replies by Default (`VOICE_CHAT_DEFAULT=false`):**
  - Disabled unsolicited voice messages after every text reply; two-way voice chat is now purely optional via `/voicemode`.
- **Live Hot-Reload File Watcher (`_start_hot_reload_watcher` in `main.py`):**
  - Watches all project `.py` files and `.env` in a lightweight background thread, validates syntax with `py_compile`, and automatically hot-restarts JARVIS in-place whenever a feature or fix is saved (while suppressing duplicate `"Jarvis online."` Telegram startup notifications on hot-reload).

---

## v2.5.0 — Dynamic Island Desktop Notch, Native Telegram VoIP Calling, Universal Composio Bridge & Autonomous Agentic Suite (2026-11-22)

### 1. Dynamic Island / Top-Notch Desktop Companion Overlay (`services/desktop_overlay.py`)
- **Center-Locked Motionless Fixed-Canvas Architecture (`580×540`):**
  - Anchored permanently at `x = (screen_width - 580) // 2, y = 0` so the OS window never shifts horizontally or slides in from the right.
  - Sub-pixel `QSizeF` interpolation (`OutBack` hover spring, `OutQuint` expand, `InOutQuint` collapse) combined with vertical glide (`-10px → 0px`), `QGraphicsOpacityEffect` cross-fades, and dynamic click-through `QRegion` masking.
- **3 Core Modes & Dedicated Global Hotkeys:**
  - **Idle Micro-Notch (`96×7px`) → Hover Pill (`162×20px`):** Expands slightly on hover with an emerald status dot and `JARVIS` micro-label.
  - **Quick Chat Mode (`Ctrl + /` or Click):** Animated 3D green wizard mascot, styled Markdown/code output viewer (`QTextBrowser`), inline `✅ Approve Pending Action` button, and a stadium input pill with `+` / `👁` Auto-See Screen toggle and voice mic trigger.
  - **Voice Cloud Orb Mode (`Ctrl + Alt + Space`):** 60fps volumetric 3D blue/white plasma cloud sphere orb wired to native Windows microphone capture, Groq Whisper / Gemini STT, and spoken JARVIS TTS replies.
  - **Connections Tab (`🔗` Icon — Universal Composio Bridge):** Scrollable directory of 16+ external apps (**Notion, Slack, Discord, GitHub, Spotify, Linear, Trello, Microsoft Outlook, YouTube, Figma, Jira, Todoist, Dropbox, Gmail, Google Calendar, Google Drive**) with one-click **`Connect`** buttons that generate live `"Composio wants to connect <App Name>"` OAuth links (`POST /api/v3/connected_accounts/link`) without editing `.env`.
- **Smart Ergonomics:**
  - **Click-Outside Auto-Close:** Clicking anywhere outside the expanded notch automatically collapses it back to the top micro-strip (unless locked open with the rotating **`📌` Pin** button).
  - **Clean `Ctrl+C` Shutdown & Stale Instance Guard:** Automatically terminates orphaned background `main.py` instances on startup and exits cleanly back to the PowerShell prompt on `Ctrl+C`.

---

### 2. Real Native 1-on-1 Telegram VoIP Calling & Free Web Voice Line (`services/telegram_call.py`, `services/twilio_webhook.py`, `setup_telegram_call.py`)
- **Native 1-on-1 Telegram VoIP Calls (`py-tgcalls` / `ntgcalls` + `Telethon`):**
  - Ring your personal Telegram app directly (`/call` or `call_me`) or call JARVIS's Telegram account from your phone/PC for a real two-way native Telegram voice call.
  - **QR Code Login (`py setup_telegram_call.py`):** Instant QR code pairing via Telegram's `Settings → Devices → Link Desktop Device` using Telegram Desktop's official public API credentials (no `my.telegram.org` form or SMS wait required).
  - **1ms High-Precision WebRTC PCM Streamer:** Decodes TTS MP3s to 48kHz stereo 16-bit PCM in memory via `miniaudio` and streams exact 10ms (`1920`-byte) WebRTC frames paced with Windows Multimedia Timer (`winmm.timeBeginPeriod(1)`).
  - **300ms Pre-Roll VAD & `fast_voice` Routing:** Captures incoming call audio with a 300ms pre-roll buffer, triggers transcription after `0.62s` of silence, and routes call turns directly through `gemini-3.5-flash-lite` (`MINIMAL` thinking) for sub-second voice turnaround.
- **100% Free Cloudflare-Tunneled Web Voice Call UI & Two-Way Twilio Webhook (`services/twilio_webhook.py`):**
  - Auto-starts a background Cloudflare HTTPS Quick Tunnel (`cloudflared`) on port `8787`.
  - Provides both a full-screen mobile/desktop browser voice call UI (`/call`) and a two-way `<Gather input="speech">` + `<Play>` Twilio voice webhook (`/twilio/voice`).

---

### 3. Background Windows Computer-Use & Screen Vision (`tools/desktop.py`, `tools/pc_control.py`, `tools/registry.py`)
- **Off-Screen Background GUI Automation (Zero Focus Stealing):**
  - `see_screen`, `desktop_click`, `desktop_type`, `desktop_hotkey`, `desktop_scroll`, and `pc_launch_app` execute **in the background by default** (`background=True`) using Win32 `PrintWindow(..., PW_RENDERFULLCONTENT=2)`, `PostMessageW` (`WM_LBUTTONDOWN`/`UP`, `WM_CHAR`, `WM_KEYDOWN`, `WM_MOUSEWHEEL`), and `SW_SHOWNOACTIVATE` without moving the user's physical mouse cursor or stealing active window focus.
  - **Mid-Loop Multimodal Vision:** `see_screen` attaches resized JPEG bytes (`<=1600px`, `quality=80`) directly into Gemini's tool response history (`ToolContext.attach_media()`) so JARVIS can visually verify UI state mid-task.
  - **Strict Safety Guards:** Enforces `pyautogui.FAILSAFE = True` at `(0, 0)`, blocks password/credential typing (`_looks_like_credential`), and requires `pending_actions` confirmation tokens before form submissions (`press_enter=True`) or destructive hotkeys.
- **Workstation Automation Suite (`tools/pc_control.py`):**
  - Added smart window inspection (`pc_inspect_window`), window management (`pc_list_windows`, `pc_window_control`), top process manager with one-tap `🛑 Kill` buttons (`/top`, `pc_top_processes`, `pc_kill_process`), power/display/Caffeine controls (`pc_power_control`, `pc_stay_awake`), direct URL-to-PC downloader (`/download`, `pc_download_url`), Downloads auto-organizer (`pc_organize_downloads`), network/dev diagnostics (`pc_network_info`, `pc_run_diagnostic`), and physical PC notifications/speaker TTS (`pc_notify`, `pc_speak_aloud`).

---

### 4. Universal Composio Integration Bridge (`tools/integrations.py`)
- **Zero-`.env` Dynamic Account Discovery:**
  - `get_connected_toolkits_sync()` and `authorize_toolkit_sync()` query Composio v3 (`connected_accounts.list` and `connected_accounts.link`) live and cache active `ca_xxx` account IDs in SQLite preferences automatically.
  - Added `composio_list_connections`, `composio_connect_app`, and `composio_execute_action` so JARVIS can connect and run actions across 250+ external apps on demand.

---

### 5. Autonomous Student Engine & Agentic Workflows (`tools/student.py`, `tools/agentic.py`, `brain/agent.py`)
- **Autonomous Student / Self-Learning Engine (`/study`, `tools/student.py`):**
  - JARVIS studies topics on the web autonomously every 6 hours (`AUTO_STUDY_INTERVAL_HOURS=6`), running silently in the background (`AUTO_STUDY_NOTIFY=false` by default).
  - Auto-discovers new topics from user memories, open tasks, and live Hacker News stories when the syllabus is empty, progresses across 5 Mastery Levels, writes structured **Student Study Notes + Self-Test Flashcards** into the Second Brain vault, and queues its own next curiosity question (`NEXT_SUBTOPIC`).
- **Deep Research, Goal Planner & Scheduled Agent Jobs (`tools/agentic.py`):**
  - `deep_research` (`/research <topic>`): Parallel multi-angle web search and page reading with cited Second Brain report archiving.
  - `plan_goal` (`/plan <goal>`): Decomposes high-level goals into prioritized SQLite tasks and a master roadmap note.
  - `schedule_agent_job` (`/automate`): Standing background orders (`daily`, `weekdays`, `weekly`, `monthly`) that wake JARVIS up to execute live tools and deliver synthesized reports.
- **Parallel Multi-Tool ReAct & Proactive RAG Recall (`brain/agent.py`):**
  - Executes multiple independent tool calls concurrently via `asyncio.gather` and injects top-matching Second Brain notes into the system prompt on every turn.

---

### 6. Model Routing, Adaptive Thinking Mode & Reliability (`brain/gemini.py`, `brain/history.py`, `services/backup.py`)
- **Gemma 4 26B (`gemma-4-26b-a4b-it`) + Gemini 3.5 Flash-Lite (`gemini-3.5-flash-lite`) Routing:**
  - Configured `gemma-4-26b-a4b-it` as primary model with automatic `thought=True` reasoning-part filtering in `response_text()` (`brain/history.py`) so internal chain-of-thought is never spoken or printed aloud.
  - Automatic fallback to `gemini-3.5-flash-lite` on `503`/`504`, timeouts, and Gemma `429` free-tier TPM rate limits.
- **Adaptive Thinking Mode (`_thinking_config_for`):**
  - Uses `thinking_level="MINIMAL"` on `gemini-3.5-flash-lite` and `thinking_level="LOW"` on `gemini-3.8-flash` for routine turns, background health probes, and post-tool summarization steps, scaling up to `MEDIUM` only for complex reasoning queries.
- **Exponential Circuit Breaker, Secret Redaction & Online SQLite Backups:**
  - Exponential primary model cooldown (`3m → 60m`) with off-path background recovery probing (`_maybe_start_probe`), Fish Audio circuit breaker, full bot-token/API-key redaction in tracebacks, nightly online SQLite backups (`/backup`), and live `/health` diagnostics.
