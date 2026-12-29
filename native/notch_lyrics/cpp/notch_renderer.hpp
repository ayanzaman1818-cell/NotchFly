#pragma once

#include <cstdint>
#include "rust/cxx.h"

namespace notch_lyrics {

// Entry point called from Rust `main.rs` via `cxx` bridge.
// Creates the borderless, transparent, topmost, click-through notch window anchored at
// top-center of the primary display and runs the 60-120Hz Direct2D inflection render loop.
int32_t run_notch_window(bool demo_mode, rust::Str lyrics_path);

}  // namespace notch_lyrics
