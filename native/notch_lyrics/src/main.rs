//! Standalone `notch-lyrics` launcher.
//!
//! Usage:
//!   notch-lyrics.exe                  # Live Windows SMTC + WASAPI loopback + LRCLIB
//!   notch-lyrics.exe --demo           # Choreographed inflection + auto-collapse showcase
//!   notch-lyrics.exe --lyrics a.lrc   # Live playback synced with a local .lrc or .ttml file
//!   notch-lyrics.exe --headless-check # Run 2 seconds of demo frames through cxx engine & exit 0

use notch_lyrics::bridge::ffi;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut demo_mode = false;
    let mut headless_check = false;
    let mut lyrics_path = String::new();

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--demo" => demo_mode = true,
            "--headless-check" => headless_check = true,
            "--lyrics" => {
                if let Some(p) = args.get(i + 1) {
                    lyrics_path = p.clone();
                    i += 1;
                }
            }
            "--help" | "-h" => {
                println!(
                    "notch-lyrics — Isolated Inflection Lyrics Overlay (Rust + cxx + C++20 Direct2D)\n\
                     \n\
                     Options:\n\
                       --demo             Run built-in syllable inflection & auto-collapse showcase\n\
                       --lyrics <path>    Load local Enhanced LRC (.lrc) or TTML (.ttml) file\n\
                       --headless-check   Verify engine tick loop headlessly and exit"
                );
                return;
            }
            _ => {}
        }
        i += 1;
    }

    if headless_check {
        let mut eng = notch_lyrics::bridge::new_demo_engine();
        let mut max_expand = 0.0f32;
        for _ in 0..240 {
            let f = eng.tick(1.0 / 120.0);
            if f.expand_ratio > max_expand {
                max_expand = f.expand_ratio;
            }
        }
        println!("headless-check ok: max_expand={max_expand:.3}");
        return;
    }

    let exit_code = ffi::run_notch_window(demo_mode, &lyrics_path);
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
}
