fn main() {
    println!("cargo:rerun-if-changed=cpp/renderer.h");
    println!("cargo:rerun-if-changed=cpp/renderer.cpp");

    cc::Build::new()
        .cpp(true)
        .file("cpp/renderer.cpp")
        .include("cpp")
        .flag_if_supported("/std:c++20")
        .flag_if_supported("/EHsc")
        .define("UNICODE", None)
        .define("_UNICODE", None)
        .define("WIN32_LEAN_AND_MEAN", None)
        .define("NOMINMAX", None)
        .compile("jarvis_d2d_renderer");

    // Native Windows Direct2D / Direct3D 11 / DirectComposition / DirectWrite / WIC libs
    for lib in [
        "d3d11",
        "dxgi",
        "d2d1",
        "dwrite",
        "dcomp",
        "windowscodecs",
        "ole32",
        "user32",
        "gdi32",
        "shell32",
        "winmm",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
