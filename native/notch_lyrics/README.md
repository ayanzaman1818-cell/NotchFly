# `notch_lyrics` — Isolated Inflection Lyrics Engine

Completely standalone Rust + `cxx` + C++20 Direct2D/DirectComposition prototype for vocal-inflection-reactive lyrics. Lives in its own isolated Cargo workspace (`native/notch_lyrics/`) with zero modifications to `NotchFly` (`jarvis_gpu` / `jarvis_core`).

## Architecture
- **Rust Core (`src/`)**
  - `media.rs`: Windows WinRT SMTC watcher + `PlaybackClock` (`Instant::now()` interpolation with >50ms drift snap/correction).
  - `lyrics.rs`: Enhanced LRC (`<mm:ss.xx>`), TTML (`<p>/<span begin/end>`), standard LRC word-span synthesis, and native WinHTTP `lrclib.net` fetcher.
  - `dsp.rs`: 4th-order `biquad` 300 Hz – 3.4 kHz vocal bandpass + `pitch-detection` (`McLeodDetector`) + adaptive RMS loudness (`1.0..1.35`) + 4.5–8.5 Hz vibrato detector on 20ms frames.
  - `audio_loopback.rs`: Native Windows WASAPI loopback capture thread (`AUDCLNT_STREAMFLAGS_LOOPBACK`).
  - `engine.rs`: `LyricEngine` with >2.5s instrumental auto-collapse and built-in `--demo` showcase.
  - `bridge.rs`: `#[cxx::bridge(namespace = "notch_lyrics")]` zero-copy-friendly FFI (`SyllableRenderState`, `NotchFrame`, `LyricEngine::tick`).
- **C++20 Notch Renderer (`cpp/`)**
  - `notch_renderer.cpp`: Borderless, transparent, topmost, click-through Win32 + Direct3D 11 + Direct2D 1.1 + DirectComposition + DirectWrite 3 top-center notch overlay.
  - Critically damped spring (`stiffness = 280`, `damping = 22`) mapping `pitch_offset_y` to `±4.0px` vertical micro-float, `amplitude_scale` to opacity (`0.75 → 1.0`), scale (`1.0x → 1.12x`), and soft belting bloom, plus feathered linear-gradient syllable sweep fill and smooth bezel auto-collapse.

## Build, Test & Run
```powershell
# Unit tests (DSP bandpass/pitch/vibrato, Enhanced LRC/TTML, >50ms clock drift, >2.5s auto-collapse)
cargo +stable-x86_64-pc-windows-msvc test --manifest-path native/notch_lyrics/Cargo.toml

# Release build
cargo +stable-x86_64-pc-windows-msvc build --release --manifest-path native/notch_lyrics/Cargo.toml

# Run choreographed demo (pitch runs, belting bloom, vibrato & >2.5s auto-collapse)
.\native\notch_lyrics\target\release\notch-lyrics.exe --demo

# Run live against Windows SMTC + system loopback audio + LRCLIB
.\native\notch_lyrics\target\release\notch-lyrics.exe

# Run live with a local .lrc or .ttml file
.\native\notch_lyrics\target\release\notch-lyrics.exe --lyrics path\to\song.lrc
```
