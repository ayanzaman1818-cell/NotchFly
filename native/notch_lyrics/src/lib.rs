//! Isolated Inflection Lyrics Core Engine (`notch_lyrics`).
//!
//! Architecture:
//! - `media`: Windows SMTC session hook + drift-compensated `PlaybackClock` (>50ms snap)
//! - `lyrics`: Enhanced LRC (`<mm:ss.xx>`) + TTML word-synced parser + LRCLIB async fetcher
//! - `dsp`: 4th-order `biquad` 300 Hz – 3.4 kHz vocal bandpass + `pitch-detection` McLeod + RMS + vibrato
//! - `audio_loopback`: Dedicated WASAPI loopback capture thread feeding 20ms mono frames
//! - `engine`: `LyricEngine` with >2.5s instrumental auto-collapse + built-in `--demo` showcase
//! - `bridge`: `cxx::bridge(namespace = "notch_lyrics")` zero-copy-friendly FFI into C++20 Direct2D

pub mod audio_loopback;
pub mod bridge;
pub mod dsp;
pub mod engine;
pub mod lyrics;
pub mod media;
