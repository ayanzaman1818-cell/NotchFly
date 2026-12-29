//! Safe Rust bindings to our C++20 Direct2D / DirectWrite 3 / DirectComposition renderer.

#![allow(dead_code)]

use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;

#[repr(C)]
struct JarvisGpuRenderer {
    _private: [u8; 0],
}

pub type JgpuDragHoverCb = extern "C" fn(hovering: i32);
pub type JgpuDropFileCb = extern "C" fn(path_utf16: *const u16, len: u32);

extern "C" {
    fn jgpu_create(hwnd: *mut c_void, width_dip: u32, height_dip: u32, dpi_scale: f32) -> *mut JarvisGpuRenderer;
    fn jgpu_register_drop_target(
        ctx: *mut JarvisGpuRenderer,
        on_hover: JgpuDragHoverCb,
        on_drop_file: JgpuDropFileCb,
    ) -> i32;
    fn jgpu_destroy(ctx: *mut JarvisGpuRenderer);
    fn jgpu_load_fonts_dir(ctx: *mut JarvisGpuRenderer, dir_utf16: *const u16, len: u32) -> i32;
    fn jgpu_resize(ctx: *mut JarvisGpuRenderer, width_dip: u32, height_dip: u32, dpi_scale: f32) -> i32;
    fn jgpu_begin_frame(ctx: *mut JarvisGpuRenderer) -> i32;
    fn jgpu_end_frame(ctx: *mut JarvisGpuRenderer, vsync: i32) -> i32;
    fn jgpu_set_improved_glass(ctx: *mut JarvisGpuRenderer, enabled: i32);
    fn jgpu_draw_notch_shell(
        ctx: *mut JarvisGpuRenderer,
        cx: f32,
        w: f32,
        h: f32,
        corner_r: f32,
        ear_r: f32,
        fill_rgba: u32,
        rim_rgba: u32,
        tint_rgba: u32,
        tint_strength: f32,
    );
    fn jgpu_push_notch_clip(ctx: *mut JarvisGpuRenderer, cx: f32, w: f32, h: f32, corner_r: f32, ear_r: f32);
    fn jgpu_push_rounded_clip(ctx: *mut JarvisGpuRenderer, x: f32, y: f32, w: f32, h: f32, r: f32);
    fn jgpu_pop_clip(ctx: *mut JarvisGpuRenderer);
    fn jgpu_push_transform(
        ctx: *mut JarvisGpuRenderer,
        tx: f32,
        ty: f32,
        sx: f32,
        sy: f32,
        pivot_x: f32,
        pivot_y: f32,
    );
    fn jgpu_pop_transform(ctx: *mut JarvisGpuRenderer);
    fn jgpu_draw_rounded_rect(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        fill_rgba: u32,
        stroke_rgba: u32,
        stroke_w: f32,
    );
    fn jgpu_draw_elevated_card(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        fill_rgba: u32,
        top_highlight_rgba: u32,
    );
    fn jgpu_draw_v_fade(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        top_rgba: u32,
        bottom_rgba: u32,
    );
    fn jgpu_draw_dashed_rounded_rect(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        fill_rgba: u32,
        stroke_rgba: u32,
        stroke_w: f32,
    );
    fn jgpu_draw_notch_mesh_glow(
        ctx: *mut JarvisGpuRenderer,
        cx: f32,
        w: f32,
        h: f32,
        corner_r: f32,
        ear_r: f32,
        color_a: u32,
        color_b: u32,
        strength: f32,
        time_sec: f32,
    );
    fn jgpu_draw_circle(
        ctx: *mut JarvisGpuRenderer,
        cx: f32,
        cy: f32,
        r: f32,
        fill_rgba: u32,
        stroke_rgba: u32,
        stroke_w: f32,
    );
    fn jgpu_draw_ring(
        ctx: *mut JarvisGpuRenderer,
        cx: f32,
        cy: f32,
        r: f32,
        thickness: f32,
        pct: f32,
        track_rgba: u32,
        fill_rgba: u32,
    );
    fn jgpu_draw_capsule_bar(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        pct: f32,
        track_rgba: u32,
        fill_rgba: u32,
        vertical: i32,
    );
    fn jgpu_draw_line(
        ctx: *mut JarvisGpuRenderer,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        thickness: f32,
        rgba: u32,
    );
    fn jgpu_draw_sparkline(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        norm_pts: *const f32,
        count: u32,
        line_rgba: u32,
        fill_rgba: u32,
        alpha: f32,
    );
    fn jgpu_draw_qr_matrix(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        size: f32,
        modules: *const u8,
        dim: u32,
        alpha: f32,
    );
    fn jgpu_draw_text(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        utf16: *const u16,
        len: u32,
        font_size: f32,
        weight: i32,
        rgba: u32,
        align_h: i32,
        align_v: i32,
        display_font: i32,
        tabular_nums: i32,
        tracking_em: f32,
    );
    fn jgpu_draw_inflection_lyric_line(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        utf16: *const u16,
        len: u32,
        font_size: f32,
        weight: i32,
        base_rgba: u32,
        active_rgba: u32,
        glow_rgba: u32,
        tracking_em: f32,
        syl_u16_start: u32,
        syl_u16_end: u32,
        progress: f32,
        pitch_float_y: f32,
        syl_scale: f32,
        bloom_strength: f32,
    );
    fn jgpu_upload_album_art(ctx: *mut JarvisGpuRenderer, bytes: *const u8, len: u32) -> i32;
    fn jgpu_get_album_palette(ctx: *mut JarvisGpuRenderer, out_primary: *mut u32, out_secondary: *mut u32) -> i32;
    fn jgpu_draw_album_art(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        alpha: f32,
    ) -> i32;
    fn jgpu_draw_ambient_glow(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        gx: f32,
        gy: f32,
        gr: f32,
        rgba: u32,
        strength: f32,
    );
    fn jgpu_draw_voice_orb(
        ctx: *mut JarvisGpuRenderer,
        cx: f32,
        cy: f32,
        radius: f32,
        time_sec: f32,
        energy: f32,
        color_a: u32,
        color_b: u32,
        alpha: f32,
    );
    fn jgpu_draw_voice_orb_v2(
        ctx: *mut JarvisGpuRenderer,
        cx: f32,
        cy: f32,
        radius: f32,
        phase: f32,
        radius_scale: f32,
        glow: f32,
        turbulence: f32,
        hue_shift_deg: f32,
        orbital_pulse: f32,
        color_a: u32,
        color_b: u32,
        alpha: f32,
        reduced_motion: i32,
    );
    fn jgpu_draw_waveform(
        ctx: *mut JarvisGpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bars: *const f32,
        count: u32,
        color_a: u32,
        color_b: u32,
    );
    fn jgpu_draw_checkmark(
        ctx: *mut JarvisGpuRenderer,
        cx: f32,
        cy: f32,
        r: f32,
        progress: f32,
        circle_rgba: u32,
        tick_rgba: u32,
    );
    fn jgpu_draw_icon(ctx: *mut JarvisGpuRenderer, icon_id: i32, cx: f32, cy: f32, size: f32, rgba: u32);
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn contains_rect(&self, inner: Rect, tol: f32) -> bool {
        inner.x >= self.x - tol
            && inner.y >= self.y - tol
            && inner.x + inner.w <= self.x + self.w + tol
            && inner.y + inner.h <= self.y + self.h + tol
    }
}

#[inline]
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | (a as u32)
}

#[inline]
pub fn with_alpha(col: u32, alpha: f32) -> u32 {
    let base_a = (col & 0xFF) as f32 / 255.0;
    let out_a = (base_a * alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    (col & 0xFFFF_FF00) | (out_a & 0xFF)
}

pub fn parse_hex_rgb(hex: &str, alpha: u8) -> Option<u32> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(rgba(r, g, b, alpha))
}

#[repr(i32)]
#[derive(Clone, Copy)]
pub enum AlignH {
    Left = 0,
    Center = 1,
    Right = 2,
}

#[repr(i32)]
#[derive(Clone, Copy)]
pub enum AlignV {
    Top = 0,
    Center = 1,
    Bottom = 2,
}

#[repr(i32)]
#[derive(Clone, Copy)]
pub enum Icon {
    Play = 0,
    Pause = 1,
    Prev = 2,
    Next = 3,
    Mic = 4,
    MicOff = 5,
    Timer = 6,
    Chat = 7,
    Speaker = 8,
    SpeakerMute = 9,
    Monitor = 10,
    Close = 11,
    Phone = 12,
    PhoneDecline = 13,
    Spark = 14,
    Wifi = 15,
    Memo = 16,
    Eye = 17,
    Minimize = 18,
    DropFile = 19,
    Shield = 20,
    MusicNote = 21,
    Cloud = 22,
    Rain = 23,
    Sun = 24,
    Calendar = 25,
    ArrowUp = 26,
    Document = 27,
    Image = 28,
    Code = 29,
    Return = 30,
    Bento = 31,
    Hub = 32,
    Pin = 33,
    Gear = 34,
    Lyrics = 35,
    Tasks = 36,
    Focus = 37,
    Back = 38,
    Send = 39,
    Qr = 40,
    Spotify = 41,
    Trash = 42,
    Search = 43,
    ChevronDown = 44,
    Check = 45,
    Spark4 = 46,
    Stop = 47,
}

pub struct GpuRenderer {
    ptr: NonNull<JarvisGpuRenderer>,
    utf16_scratch: Vec<u16>,
    press_scope: Option<(Rect, f32)>,
}

impl GpuRenderer {
    pub fn new(hwnd: *mut c_void, width_dip: u32, height_dip: u32, dpi_scale: f32) -> Option<Self> {
        let raw = unsafe { jgpu_create(hwnd, width_dip, height_dip, dpi_scale) };
        NonNull::new(raw).map(|ptr| Self {
            ptr,
            utf16_scratch: Vec::with_capacity(256),
            press_scope: None,
        })
    }

    /// Workstream A2: Active tactile press scope `(rect, scale)` applied transparently to any
    /// draw primitive contained inside the pressed interactive control.
    pub fn set_press_scope(&mut self, scope: Option<(Rect, f32)>) {
        self.press_scope = scope;
    }

    #[inline]
    fn maybe_push_press_rect(&mut self, r: Rect) -> bool {
        if let Some((pr, sc)) = self.press_scope {
            if pr.contains_rect(r, 2.5) {
                self.push_transform(0.0, 0.0, sc, sc, pr.x + pr.w * 0.5, pr.y + pr.h * 0.5);
                return true;
            }
        }
        false
    }

    #[inline]
    fn maybe_push_press_point(&mut self, cx: f32, cy: f32) -> bool {
        if let Some((pr, sc)) = self.press_scope {
            if pr.contains(cx, cy) {
                self.push_transform(0.0, 0.0, sc, sc, pr.x + pr.w * 0.5, pr.y + pr.h * 0.5);
                return true;
            }
        }
        false
    }

    pub fn register_drop_target(
        &mut self,
        on_hover: JgpuDragHoverCb,
        on_drop_file: JgpuDropFileCb,
    ) -> bool {
        unsafe { jgpu_register_drop_target(self.ptr.as_ptr(), on_hover, on_drop_file) != 0 }
    }

    pub fn load_fonts_dir(&mut self, dir: &Path) -> i32 {
        let s = dir.to_string_lossy();
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe { jgpu_load_fonts_dir(self.ptr.as_ptr(), wide.as_ptr(), wide.len() as u32) }
    }

    pub fn resize(&mut self, width_dip: u32, height_dip: u32, dpi_scale: f32) -> bool {
        unsafe { jgpu_resize(self.ptr.as_ptr(), width_dip, height_dip, dpi_scale) != 0 }
    }

    pub fn begin_frame(&mut self) -> bool {
        unsafe { jgpu_begin_frame(self.ptr.as_ptr()) != 0 }
    }

    pub fn end_frame(&mut self, vsync: bool) -> bool {
        unsafe { jgpu_end_frame(self.ptr.as_ptr(), i32::from(vsync)) != 0 }
    }

    pub fn set_improved_glass(&mut self, enabled: bool) {
        unsafe { jgpu_set_improved_glass(self.ptr.as_ptr(), i32::from(enabled)) }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_notch_shell(
        &mut self,
        cx: f32,
        w: f32,
        h: f32,
        corner_r: f32,
        ear_r: f32,
        fill_rgba: u32,
        rim_rgba: u32,
        tint_rgba: u32,
        tint_strength: f32,
    ) {
        unsafe {
            jgpu_draw_notch_shell(
                self.ptr.as_ptr(),
                cx,
                w,
                h,
                corner_r,
                ear_r,
                fill_rgba,
                rim_rgba,
                tint_rgba,
                tint_strength,
            );
        }
    }

    pub fn push_notch_clip(&mut self, cx: f32, w: f32, h: f32, corner_r: f32, ear_r: f32) {
        unsafe {
            jgpu_push_notch_clip(self.ptr.as_ptr(), cx, w, h, corner_r, ear_r);
        }
    }

    pub fn pop_clip(&mut self) {
        unsafe {
            jgpu_pop_clip(self.ptr.as_ptr());
        }
    }

    pub fn push_transform(&mut self, tx: f32, ty: f32, sx: f32, sy: f32, pivot_x: f32, pivot_y: f32) {
        unsafe {
            jgpu_push_transform(self.ptr.as_ptr(), tx, ty, sx, sy, pivot_x, pivot_y);
        }
    }

    pub fn pop_transform(&mut self) {
        unsafe {
            jgpu_pop_transform(self.ptr.as_ptr());
        }
    }

    pub fn push_rounded_clip(&mut self, rect: Rect, r: f32) {
        unsafe {
            jgpu_push_rounded_clip(self.ptr.as_ptr(), rect.x, rect.y, rect.w, rect.h, r);
        }
    }

    pub fn draw_line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, thickness: f32, color: u32) {
        unsafe {
            jgpu_draw_line(self.ptr.as_ptr(), x1, y1, x2, y2, thickness, color);
        }
    }

    pub fn draw_sparkline(
        &mut self,
        rect: Rect,
        norm_pts: &[f32],
        line_rgba: u32,
        fill_rgba: u32,
        alpha: f32,
    ) {
        if norm_pts.len() < 2 {
            return;
        }
        unsafe {
            jgpu_draw_sparkline(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                norm_pts.as_ptr(),
                norm_pts.len() as u32,
                line_rgba,
                fill_rgba,
                alpha,
            );
        }
    }

    pub fn draw_qr_matrix(&mut self, x: f32, y: f32, size: f32, modules: &[u8], dim: usize, alpha: f32) {
        if dim == 0 || modules.len() < dim * dim {
            return;
        }
        unsafe {
            jgpu_draw_qr_matrix(
                self.ptr.as_ptr(),
                x,
                y,
                size,
                modules.as_ptr(),
                dim as u32,
                alpha,
            );
        }
    }

    pub fn draw_rounded_rect(
        &mut self,
        rect: Rect,
        r: f32,
        fill_rgba: u32,
        stroke_rgba: u32,
        stroke_w: f32,
    ) {
        let pushed = self.maybe_push_press_rect(rect);
        unsafe {
            jgpu_draw_rounded_rect(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                r,
                fill_rgba,
                stroke_rgba,
                stroke_w,
            );
            if pushed && (fill_rgba & 0xFF) > 0 {
                // Subtle tactile press darken (6% black veil)
                jgpu_draw_rounded_rect(
                    self.ptr.as_ptr(),
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    r,
                    rgba(0, 0, 0, 28),
                    0,
                    0.0,
                );
            }
        }
        if pushed {
            self.pop_transform();
        }
    }

    pub fn draw_elevated_card(&mut self, rect: Rect, r: f32, fill_rgba: u32, top_highlight_rgba: u32) {
        let pushed = self.maybe_push_press_rect(rect);
        unsafe {
            jgpu_draw_elevated_card(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                r,
                fill_rgba,
                top_highlight_rgba,
            );
            if pushed {
                jgpu_draw_rounded_rect(
                    self.ptr.as_ptr(),
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    r,
                    rgba(0, 0, 0, 26),
                    0,
                    0.0,
                );
            }
        }
        if pushed {
            self.pop_transform();
        }
    }

    pub fn draw_v_fade(&mut self, rect: Rect, top_rgba: u32, bottom_rgba: u32) {
        unsafe {
            jgpu_draw_v_fade(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                top_rgba,
                bottom_rgba,
            );
        }
    }

    pub fn draw_dashed_rounded_rect(
        &mut self,
        rect: Rect,
        r: f32,
        fill_rgba: u32,
        stroke_rgba: u32,
        stroke_w: f32,
    ) {
        unsafe {
            jgpu_draw_dashed_rounded_rect(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                r,
                fill_rgba,
                stroke_rgba,
                stroke_w,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_notch_mesh_glow(
        &mut self,
        cx: f32,
        w: f32,
        h: f32,
        corner_r: f32,
        ear_r: f32,
        color_a: u32,
        color_b: u32,
        strength: f32,
        time_sec: f32,
    ) {
        unsafe {
            jgpu_draw_notch_mesh_glow(
                self.ptr.as_ptr(),
                cx,
                w,
                h,
                corner_r,
                ear_r,
                color_a,
                color_b,
                strength,
                time_sec,
            );
        }
    }

    pub fn draw_circle(&mut self, cx: f32, cy: f32, r: f32, fill_rgba: u32, stroke_rgba: u32, stroke_w: f32) {
        let pushed = self.maybe_push_press_rect(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0));
        unsafe {
            jgpu_draw_circle(self.ptr.as_ptr(), cx, cy, r, fill_rgba, stroke_rgba, stroke_w);
            if pushed && (fill_rgba & 0xFF) > 0 {
                jgpu_draw_circle(self.ptr.as_ptr(), cx, cy, r, rgba(0, 0, 0, 28), 0, 0.0);
            }
        }
        if pushed {
            self.pop_transform();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_ring(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        thickness: f32,
        pct: f32,
        track_rgba: u32,
        fill_rgba: u32,
    ) {
        unsafe {
            jgpu_draw_ring(
                self.ptr.as_ptr(),
                cx,
                cy,
                r,
                thickness,
                pct,
                track_rgba,
                fill_rgba,
            );
        }
    }

    pub fn draw_capsule_bar(
        &mut self,
        rect: Rect,
        pct: f32,
        track_rgba: u32,
        fill_rgba: u32,
        vertical: bool,
    ) {
        unsafe {
            jgpu_draw_capsule_bar(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                pct,
                track_rgba,
                fill_rgba,
                i32::from(vertical),
            );
        }
    }

    /// Draw Apple SF Pro Display / SF Pro Text (`flags`: bit 1 = display_font, bit 2 = tabular_nums).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        rect: Rect,
        text: &str,
        font_size: f32,
        weight: i32,
        color: u32,
        align_h: AlignH,
        align_v: AlignV,
        flags: u8,
        tracking_em: f32,
    ) {
        let font_flags = i32::from(flags & 5); // bit 0 = display font, bit 2 = word wrap
        let tabular_nums = (flags & 2) != 0;
        self.draw_text_tracked_flags(
            rect,
            text,
            font_size,
            weight,
            color,
            align_h,
            align_v,
            font_flags,
            tabular_nums,
            tracking_em,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_inflection_lyric_line(
        &mut self,
        rect: Rect,
        text: &str,
        font_size: f32,
        weight: i32,
        base_rgba: u32,
        active_rgba: u32,
        glow_rgba: u32,
        tracking_em: f32,
        syl_u16_start: u32,
        syl_u16_end: u32,
        progress: f32,
        pitch_float_y: f32,
        syl_scale: f32,
        bloom_strength: f32,
    ) {
        if text.is_empty() {
            return;
        }
        self.utf16_scratch.clear();
        self.utf16_scratch.extend(text.encode_utf16());
        unsafe {
            jgpu_draw_inflection_lyric_line(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                self.utf16_scratch.as_ptr(),
                self.utf16_scratch.len() as u32,
                font_size,
                weight,
                base_rgba,
                active_rgba,
                glow_rgba,
                tracking_em,
                syl_u16_start,
                syl_u16_end,
                progress,
                pitch_float_y,
                syl_scale,
                bloom_strength,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_tracked(
        &mut self,
        rect: Rect,
        text: &str,
        font_size: f32,
        weight: i32,
        color: u32,
        align_h: AlignH,
        align_v: AlignV,
        display_font: bool,
        tabular_nums: bool,
        tracking_em: f32,
    ) {
        self.draw_text_tracked_flags(
            rect,
            text,
            font_size,
            weight,
            color,
            align_h,
            align_v,
            i32::from(display_font),
            tabular_nums,
            tracking_em,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_tracked_flags(
        &mut self,
        rect: Rect,
        text: &str,
        font_size: f32,
        weight: i32,
        color: u32,
        align_h: AlignH,
        align_v: AlignV,
        font_flags: i32,
        tabular_nums: bool,
        tracking_em: f32,
    ) {
        if text.is_empty() || (color & 0xFF) == 0 {
            return;
        }
        self.utf16_scratch.clear();
        self.utf16_scratch.extend(text.encode_utf16());
        let pushed = self.maybe_push_press_rect(rect);
        unsafe {
            jgpu_draw_text(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                self.utf16_scratch.as_ptr(),
                self.utf16_scratch.len() as u32,
                font_size,
                weight,
                color,
                align_h as i32,
                align_v as i32,
                font_flags,
                i32::from(tabular_nums),
                tracking_em,
            );
        }
        if pushed {
            self.pop_transform();
        }
    }

    pub fn upload_album_art(&mut self, bytes: &[u8]) -> bool {
        unsafe {
            if bytes.is_empty() {
                jgpu_upload_album_art(self.ptr.as_ptr(), std::ptr::null(), 0) != 0
            } else {
                jgpu_upload_album_art(self.ptr.as_ptr(), bytes.as_ptr(), bytes.len() as u32) != 0
            }
        }
    }

    pub fn album_palette(&self) -> Option<(u32, u32)> {
        let mut p: u32 = 0;
        let mut s: u32 = 0;
        let ok = unsafe { jgpu_get_album_palette(self.ptr.as_ptr(), &mut p, &mut s) != 0 };
        if ok {
            Some((p, s))
        } else {
            None
        }
    }

    pub fn draw_album_art(&mut self, rect: Rect, r: f32, alpha: f32) -> bool {
        unsafe { jgpu_draw_album_art(self.ptr.as_ptr(), rect.x, rect.y, rect.w, rect.h, r, alpha) != 0 }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_ambient_glow(
        &mut self,
        rect: Rect,
        r: f32,
        gx: f32,
        gy: f32,
        gr: f32,
        color: u32,
        strength: f32,
    ) {
        unsafe {
            jgpu_draw_ambient_glow(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                r,
                gx,
                gy,
                gr,
                color,
                strength,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_voice_orb(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        time_sec: f32,
        energy: f32,
        color_a: u32,
        color_b: u32,
        alpha: f32,
    ) {
        unsafe {
            jgpu_draw_voice_orb(
                self.ptr.as_ptr(),
                cx,
                cy,
                radius,
                time_sec,
                energy,
                color_a,
                color_b,
                alpha,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_voice_orb_v2(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        p: crate::orb::OrbFrameParams,
        color_a: u32,
        color_b: u32,
        alpha: f32,
    ) {
        unsafe {
            jgpu_draw_voice_orb_v2(
                self.ptr.as_ptr(),
                cx,
                cy,
                radius,
                p.phase,
                p.radius_scale,
                p.glow,
                p.turbulence,
                p.hue_shift_deg,
                p.orbital_pulse,
                color_a,
                color_b,
                alpha,
                i32::from(p.reduced_motion),
            );
        }
    }

    pub fn draw_waveform(&mut self, rect: Rect, bars: &[f32], color_a: u32, color_b: u32) {
        if bars.is_empty() {
            return;
        }
        unsafe {
            jgpu_draw_waveform(
                self.ptr.as_ptr(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                bars.as_ptr(),
                bars.len() as u32,
                color_a,
                color_b,
            );
        }
    }

    pub fn draw_checkmark(&mut self, cx: f32, cy: f32, r: f32, progress: f32, circle_rgba: u32, tick_rgba: u32) {
        unsafe {
            jgpu_draw_checkmark(self.ptr.as_ptr(), cx, cy, r, progress, circle_rgba, tick_rgba);
        }
    }

    pub fn draw_icon(&mut self, icon: Icon, cx: f32, cy: f32, size: f32, color: u32) {
        let pushed = self.maybe_push_press_point(cx, cy);
        unsafe {
            jgpu_draw_icon(self.ptr.as_ptr(), icon as i32, cx, cy, size, color);
        }
        if pushed {
            self.pop_transform();
        }
    }
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        unsafe {
            jgpu_destroy(self.ptr.as_ptr());
        }
    }
}
