# Contributing to NotchFly

Thanks for your interest in contributing to **NotchFly**! Whether it's a new theme preset, a media player badge, a Live Activities integration, or a bug fix, PRs are very welcome.

## Prerequisites (Windows 11)

- **Rust (MSVC toolchain):** `rustup toolchain install stable-x86_64-pc-windows-msvc`
- **Visual Studio 2022 Build Tools** with the *Desktop development with C++* workload (for the C++20 Direct2D/DirectComposition renderer)
- **Python 3.11+** *(optional — only needed if working on the autonomous AI sidecar in `brain/`, `services/`, `tools/`)*

## Quick Dev Loop

```powershell
# Run all Rust unit tests (fast, <1s)
cargo +stable-x86_64-pc-windows-msvc test --manifest-path native/jarvis_gpu/Cargo.toml

# Build optimized release binary -> native/target/release/notchfly.exe
cargo +stable-x86_64-pc-windows-msvc build --release --manifest-path native/jarvis_gpu/Cargo.toml
```

## Where Things Live

- **Themes & Design Tokens:** `native/jarvis_gpu/src/prefs.rs` (`ThemePreset`) and `native/jarvis_gpu/src/theme_tokens.rs`
- **Notch UI & Multi-Live-Activities:** `native/jarvis_gpu/src/ui.rs`, `ui_pages.rs`, `ui_settings.rs`
- **Spring Physics & Morphing:** `native/jarvis_gpu/src/spring.rs`, `morph.rs`
- **Direct2D / DirectWrite C++20 Renderer:** `native/jarvis_gpu/cpp/renderer.cpp`, `native/jarvis_gpu/src/ffi.rs`
- **Universal BYOK LLM Providers:** `brain/providers.py`, `brain/gemini.py`, `native/jarvis_gpu/src/local_ai.rs`

## Guidelines

1. Keep idle CPU `< 1%` — every new spring/animation must respect `reduced_motion` and settle cleanly to `0 FPS` in `needs_animation()`.
2. Run `cargo +stable-x86_64-pc-windows-msvc test` before opening a PR and ensure all tests pass with zero warnings.
3. Check the **`good first issue`** label in [Issues](https://github.com/ayanzaman1818-cell/NotchFly/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) for beginner-friendly tasks!
