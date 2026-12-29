//! Shared `cxx` FFI contract between Rust `core-engine` and C++20 `notch-renderer`.

use crate::engine::LyricEngine;

#[cxx::bridge(namespace = "notch_lyrics")]
pub mod ffi {
    #[derive(Clone, Copy)]
    struct SyllableRenderState {
        pitch_offset_y: f32,   // Normalized -1.0 to 1.0 (maps to vertical bounce)
        amplitude_scale: f32,  // 1.0 to 1.35 (maps to font scale / glow)
        vibrato_phase: f32,    // Oscillates during rapid pitch modulation
        progress: f32,         // 0.0 to 1.0 fill sweep across the syllable
        is_active: bool,
    }

    struct NotchFrame {
        expand_ratio: f32,     // 0.0 (idle notch) -> 1.0 (expanded lyric pill)
        current_syllable: SyllableRenderState,
        line_text: String,
        active_byte_start: usize,
        active_byte_end: usize,
    }

    extern "Rust" {
        type LyricEngine;
        fn new_engine() -> Box<LyricEngine>;
        fn new_demo_engine() -> Box<LyricEngine>;
        fn new_engine_with_lyrics_file(path: &str) -> Box<LyricEngine>;
        fn tick(self: &mut LyricEngine, dt_sec: f32) -> NotchFrame;
    }

    unsafe extern "C++" {
        include!("notch_renderer.hpp");
        fn run_notch_window(demo_mode: bool, lyrics_path: &str) -> i32;
    }
}

pub fn new_engine() -> Box<LyricEngine> {
    Box::new(LyricEngine::new_live())
}

pub fn new_demo_engine() -> Box<LyricEngine> {
    Box::new(LyricEngine::new_demo())
}

pub fn new_engine_with_lyrics_file(path: &str) -> Box<LyricEngine> {
    Box::new(LyricEngine::new_with_lyrics_file(path))
}
