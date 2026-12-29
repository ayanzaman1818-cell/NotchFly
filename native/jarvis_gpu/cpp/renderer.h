#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct JarvisGpuRenderer JarvisGpuRenderer;

// Create hardware Direct3D11 + Direct2D 1.1 + DirectComposition + DirectWrite 3 + WIC renderer.
JarvisGpuRenderer* jgpu_create(void* hwnd, uint32_t width_dip, uint32_t height_dip, float dpi_scale);

typedef void (*JgpuDragHoverCb)(int32_t hovering);
typedef void (*JgpuDropFileCb)(const uint16_t* path_utf16, uint32_t len);

// Register native OLE IDropTarget on the notch HWND for instant file drag-hover & multi-file drop.
int32_t jgpu_register_drop_target(
    JarvisGpuRenderer* ctx,
    JgpuDragHoverCb on_hover,
    JgpuDropFileCb on_drop_file
);

void jgpu_destroy(JarvisGpuRenderer* ctx);

// Load bundled Apple SF Pro .otf/.ttf font files from a UTF-16 directory path into a private
// DirectWrite font collection (zero OS font install required). Returns count loaded.
int32_t jgpu_load_fonts_dir(JarvisGpuRenderer* ctx, const uint16_t* dir_utf16, uint32_t len);

int32_t jgpu_resize(JarvisGpuRenderer* ctx, uint32_t width_dip, uint32_t height_dip, float dpi_scale);

int32_t jgpu_begin_frame(JarvisGpuRenderer* ctx);

int32_t jgpu_end_frame(JarvisGpuRenderer* ctx, int32_t vsync);

// Workstream A4 (Improved Fake Glass): subtle vertical obsidian gradient, 1px top-lit inner rim
// highlight (~8.5% white), and ultra-faint cached monochrome grain clipped to exact silhouette.
void jgpu_set_improved_glass(JarvisGpuRenderer* ctx, int32_t enabled);

// Draw Apple HIG top-flush concave Dynamic Island shell (#0B0B0D obsidian glass + crisp 1px rim).
void jgpu_draw_notch_shell(
    JarvisGpuRenderer* ctx,
    float cx,
    float w,
    float h,
    float corner_r,
    float ear_r,
    uint32_t fill_rgba,
    uint32_t rim_rgba,
    uint32_t tint_rgba,
    float tint_strength
);

void jgpu_push_notch_clip(
    JarvisGpuRenderer* ctx,
    float cx,
    float w,
    float h,
    float corner_r,
    float ear_r
);

void jgpu_push_rounded_clip(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float r
);

void jgpu_pop_clip(JarvisGpuRenderer* ctx);

// Workstream A2: Nested GPU 2D transform stack (translation + pivot scale for morphs, tab slides & press states).
void jgpu_push_transform(
    JarvisGpuRenderer* ctx,
    float tx,
    float ty,
    float sx,
    float sy,
    float pivot_x,
    float pivot_y
);

void jgpu_pop_transform(JarvisGpuRenderer* ctx);

void jgpu_draw_rounded_rect(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float r,
    uint32_t fill_rgba,
    uint32_t stroke_rgba,
    float stroke_w
);

// Draw a borderless tonally elevated card with a faint top inner specular highlight.
void jgpu_draw_elevated_card(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float r,
    uint32_t fill_rgba,
    uint32_t top_highlight_rgba
);

// Draw a vertical linear gradient fade rect (for smooth scroll-edge fades).
void jgpu_draw_v_fade(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    uint32_t top_rgba,
    uint32_t bottom_rgba
);

void jgpu_draw_dashed_rounded_rect(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float r,
    uint32_t fill_rgba,
    uint32_t stroke_rgba,
    float stroke_w
);

// Subtle 3-lobe ambient album mesh glow clipped strictly inside the notch shell silhouette.
void jgpu_draw_notch_mesh_glow(
    JarvisGpuRenderer* ctx,
    float cx,
    float w,
    float h,
    float corner_r,
    float ear_r,
    uint32_t color_a,
    uint32_t color_b,
    float strength,
    float time_sec
);

void jgpu_draw_circle(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float r,
    uint32_t fill_rgba,
    uint32_t stroke_rgba,
    float stroke_w
);

// Draw a circular progress ring with rounded caps (pct in 0..1, starts at 12 o'clock clockwise).
void jgpu_draw_ring(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float r,
    float thickness,
    float pct,
    uint32_t track_rgba,
    uint32_t fill_rgba
);

void jgpu_draw_capsule_bar(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float pct,
    uint32_t track_rgba,
    uint32_t fill_rgba,
    int32_t vertical
);

void jgpu_draw_line(
    JarvisGpuRenderer* ctx,
    float x1,
    float y1,
    float x2,
    float y2,
    float thickness,
    uint32_t rgba
);

// Draw a smooth Apple Weather-style gradient-filled sparkline curve with glowing highlight dot.
void jgpu_draw_sparkline(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    const float* norm_pts,
    uint32_t count,
    uint32_t line_rgba,
    uint32_t fill_rgba,
    float alpha
);

// Draw a razor-sharp scannable QR code matrix on a white rounded Apple card.
void jgpu_draw_qr_matrix(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float size,
    const uint8_t* modules,
    uint32_t dim,
    float alpha
);

// Draw DirectWrite text using bundled SF Pro Display (display=1) or SF Pro Text (display=0),
// with optional tight tracking (-0.02em) and OpenType tabular figures (`tnum`).
void jgpu_draw_text(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    const uint16_t* utf16,
    uint32_t len,
    float font_size,
    int32_t weight,
    uint32_t rgba,
    int32_t align_h,
    int32_t align_v,
    int32_t display_font,
    int32_t tabular_nums,
    float tracking_em
);

// Draw a vocal-inflected lyric line with:
// - Completed prefix [0..syl_u16_start) in bright active_rgba
// - Upcoming suffix [syl_u16_end..len) in dimmed base_rgba
// - Active syllable [syl_u16_start..syl_u16_end) with pitch micro-float, belting scale & bloom,
//   and a feathered linear-gradient fill sweeping cleanly across `progress` [0..1].
void jgpu_draw_inflection_lyric_line(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    const uint16_t* utf16,
    uint32_t len,
    float font_size,
    int32_t weight,
    uint32_t base_rgba,
    uint32_t active_rgba,
    uint32_t glow_rgba,
    float tracking_em,
    uint32_t syl_u16_start,
    uint32_t syl_u16_end,
    float progress,
    float pitch_float_y,
    float syl_scale,
    float bloom_strength
);

// Decode PNG/JPEG bytes via WIC into a GPU ID2D1Bitmap and extract dominant album colors.
int32_t jgpu_upload_album_art(JarvisGpuRenderer* ctx, const uint8_t* bytes, uint32_t len);

// Read extracted vibrant (primary, secondary) 0xRRGGBBAA colors from the uploaded album art.
// Returns 1 if valid album colors exist, 0 otherwise.
int32_t jgpu_get_album_palette(JarvisGpuRenderer* ctx, uint32_t* out_primary, uint32_t* out_secondary);

int32_t jgpu_draw_album_art(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float r,
    float alpha
);

// Draw soft radial ambient glow clipped inside a rounded rect (e.g. album-art glow inside card).
void jgpu_draw_ambient_glow(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float r,
    float gx,
    float gy,
    float gr,
    uint32_t rgba,
    float strength
);

// Draw animated multi-layered GPU plasma Voice Orb (Siri/JARVIS fluid energy sphere).
// mode: 0=Idle/Ambient (blue/cyan), 1=Listening (bright cyan/blue/violet), 2=Music/Active (custom tint)
void jgpu_draw_voice_orb(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float radius,
    float time_sec,
    float energy,
    uint32_t color_a,
    uint32_t color_b,
    float alpha
);

// Workstream A1: Spring-driven continuous living Voice Orb v2 (Idle, Listening, Thinking, Speaking).
void jgpu_draw_voice_orb_v2(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float radius,
    float phase,
    float radius_scale,
    float glow,
    float turbulence,
    float hue_shift_deg,
    float orbital_pulse,
    uint32_t color_a,
    uint32_t color_b,
    float alpha,
    int32_t reduced_motion
);

void jgpu_draw_waveform(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    const float* bars,
    uint32_t count,
    uint32_t color_a,
    uint32_t color_b
);

void jgpu_draw_checkmark(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float r,
    float progress,
    uint32_t circle_rgba,
    uint32_t tick_rgba
);

// Crisp minimalist Apple SF-style vector icons:
//   0=Play, 1=Pause, 2=Prev, 3=Next, 4=Mic, 5=MicOff, 6=Timer, 7=Chat,
//   8=Speaker, 9=SpeakerMute, 10=Monitor, 11=Close, 12=Phone, 13=PhoneDecline,
//   14=Spark, 15=Wifi, 16=Memo, 17=Eye, 18=Minimize, 19=DropFile, 20=Shield, 21=MusicNote
void jgpu_draw_icon(
    JarvisGpuRenderer* ctx,
    int32_t icon_id,
    float cx,
    float cy,
    float size,
    uint32_t rgba
);

#ifdef __cplusplus
}
#endif
