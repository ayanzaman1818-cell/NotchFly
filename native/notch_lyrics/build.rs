fn main() {
    println!("cargo:rerun-if-changed=src/bridge.rs");
    println!("cargo:rerun-if-changed=cpp/notch_renderer.hpp");
    println!("cargo:rerun-if-changed=cpp/notch_renderer.cpp");

    cxx_build::bridge("src/bridge.rs")
        .file("cpp/notch_renderer.cpp")
        .include("cpp")
        .flag_if_supported("/std:c++20")
        .flag_if_supported("/EHsc")
        .flag_if_supported("/utf-8")
        .define("UNICODE", None)
        .define("_UNICODE", None)
        .define("WIN32_LEAN_AND_MEAN", None)
        .define("NOMINMAX", None)
        .compile("notch_lyrics_renderer");

    for lib in [
        "d3d11",
        "dxgi",
        "d2d1",
        "dwrite",
        "dcomp",
        "ole32",
        "user32",
        "gdi32",
        "dwmapi",
        "winmm",
        "winhttp",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
