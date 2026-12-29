#include "notch_renderer.hpp"
#include "notch_lyrics/src/bridge.rs.h"

#include <windows.h>
#include <dwmapi.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <d2d1_1.h>
#include <dcomp.h>
#include <dwrite_3.h>
#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace notch_lyrics {
namespace {

constexpr float kCanvasWidthDip = 680.0f;
constexpr float kCanvasHeightDip = 104.0f;

constexpr float kCollapsedWidthDip = 184.0f;
constexpr float kCollapsedHeightDip = 32.0f;
constexpr float kExpandedMinWidthDip = 290.0f;
constexpr float kExpandedMaxWidthDip = 610.0f;
constexpr float kExpandedHeightDip = 72.0f;

// Critically damped 1D spring solver with safe substepping.
struct Spring1D {
    float pos = 0.0f;
    float vel = 0.0f;
    float stiffness = 280.0f;
    float damping = 22.0f;

    void step(float target, float dt) {
        dt = std::clamp(dt, 0.0f, 0.05f);
        int substeps = dt > 0.010f ? 2 : 1;
        float h = dt / static_cast<float>(substeps);
        for (int i = 0; i < substeps; ++i) {
            float force = (target - pos) * stiffness - vel * damping;
            vel += force * h;
            pos += vel * h;
        }
        if (std::fabs(target - pos) < 0.0004f && std::fabs(vel) < 0.0004f) {
            pos = target;
            vel = 0.0f;
        }
    }
};

// Convert UTF-8 string and UTF-8 byte offsets into UTF-16 + exact UTF-16 code unit indices.
struct Utf16LineMapping {
    std::wstring text;
    uint32_t u16_start = 0;
    uint32_t u16_end = 0;
};

uint32_t utf8_prefix_to_utf16_len(const char* data, size_t byte_len) {
    if (byte_len == 0) return 0;
    int needed = MultiByteToWideChar(
        CP_UTF8, 0, data, static_cast<int>(byte_len), nullptr, 0);
    return needed > 0 ? static_cast<uint32_t>(needed) : 0;
}

Utf16LineMapping map_utf8_line(const rust::String& s, size_t b_start, size_t b_end) {
    Utf16LineMapping out;
    const char* ptr = s.data();
    const size_t len = s.size();
    if (len == 0) return out;

    b_start = std::min(b_start, len);
    b_end = std::clamp(b_end, b_start, len);

    int total_w = MultiByteToWideChar(CP_UTF8, 0, ptr, static_cast<int>(len), nullptr, 0);
    if (total_w <= 0) return out;

    out.text.resize(static_cast<size_t>(total_w));
    MultiByteToWideChar(CP_UTF8, 0, ptr, static_cast<int>(len), out.text.data(), total_w);

    out.u16_start = utf8_prefix_to_utf16_len(ptr, b_start);
    out.u16_end = utf8_prefix_to_utf16_len(ptr, b_end);
    if (out.u16_start > static_cast<uint32_t>(total_w)) out.u16_start = static_cast<uint32_t>(total_w);
    if (out.u16_end > static_cast<uint32_t>(total_w)) out.u16_end = static_cast<uint32_t>(total_w);
    if (out.u16_end < out.u16_start) out.u16_end = out.u16_start;
    return out;
}

inline D2D1_COLOR_F rgba(uint8_t r, uint8_t g, uint8_t b, float a) {
    return D2D1::ColorF(
        static_cast<float>(r) / 255.0f,
        static_cast<float>(g) / 255.0f,
        static_cast<float>(b) / 255.0f,
        std::clamp(a, 0.0f, 1.0f));
}

// Build top-flush Apple Dynamic Island / Notch concave ear silhouette.
ComPtr<ID2D1PathGeometry> build_notch_geometry(
    ID2D1Factory1* factory,
    float cx,
    float w,
    float h,
    float corner_r,
    float ear_r) {
    ComPtr<ID2D1PathGeometry> geo;
    if (FAILED(factory->CreatePathGeometry(&geo))) return nullptr;

    ComPtr<ID2D1GeometrySink> sink;
    if (FAILED(geo->Open(&sink))) return nullptr;

    float half_w = w * 0.5f;
    float left = cx - half_w;
    float right = cx + half_w;
    float cr = std::min({corner_r, half_w - 2.0f, h * 0.5f});
    float er = std::min({ear_r, h * 0.45f, 14.0f});
    cr = std::max(cr, 2.0f);
    er = std::max(er, 0.0f);

    sink->BeginFigure(D2D1::Point2F(left - er, 0.0f), D2D1_FIGURE_BEGIN_FILLED);
    // Top-left concave ear curving downward into left wall
    if (er > 0.5f) {
        sink->AddBezier(D2D1::BezierSegment(
            D2D1::Point2F(left - er * 0.32f, 0.0f),
            D2D1::Point2F(left, er * 0.32f),
            D2D1::Point2F(left, er)));
    } else {
        sink->AddLine(D2D1::Point2F(left, 0.0f));
    }
    // Left edge -> bottom-left rounded corner
    sink->AddLine(D2D1::Point2F(left, h - cr));
    sink->AddArc(D2D1::ArcSegment(
        D2D1::Point2F(left + cr, h),
        D2D1::SizeF(cr, cr),
        0.0f,
        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
        D2D1_ARC_SIZE_SMALL));
    // Bottom edge -> bottom-right rounded corner
    sink->AddLine(D2D1::Point2F(right - cr, h));
    sink->AddArc(D2D1::ArcSegment(
        D2D1::Point2F(right, h - cr),
        D2D1::SizeF(cr, cr),
        0.0f,
        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
        D2D1_ARC_SIZE_SMALL));
    // Right edge -> top-right concave ear
    if (er > 0.5f) {
        sink->AddLine(D2D1::Point2F(right, er));
        sink->AddBezier(D2D1::BezierSegment(
            D2D1::Point2F(right, er * 0.32f),
            D2D1::Point2F(right + er * 0.32f, 0.0f),
            D2D1::Point2F(right + er, 0.0f)));
    } else {
        sink->AddLine(D2D1::Point2F(right, 0.0f));
    }
    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
    sink->Close();
    return geo;
}

class Direct2DNotchRenderer {
public:
    bool init(HWND hwnd, uint32_t px_w, uint32_t px_h, float dpi) {
        hwnd_ = hwnd;
        dpi_ = dpi;
        px_w_ = std::max(px_w, 1u);
        px_h_ = std::max(px_h, 1u);

        D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0};
        UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        if (FAILED(D3D11CreateDevice(
                nullptr,
                D3D_DRIVER_TYPE_HARDWARE,
                nullptr,
                flags,
                levels,
                2,
                D3D11_SDK_VERSION,
                &d3d_device_,
                nullptr,
                nullptr))) {
            // WARP fallback for headless/RDP environments
            if (FAILED(D3D11CreateDevice(
                    nullptr,
                    D3D_DRIVER_TYPE_WARP,
                    nullptr,
                    flags,
                    levels,
                    2,
                    D3D11_SDK_VERSION,
                    &d3d_device_,
                    nullptr,
                    nullptr))) {
                return false;
            }
        }

        if (FAILED(d3d_device_.As(&dxgi_device_))) return false;

        D2D1_FACTORY_OPTIONS d2d_opts{};
        if (FAILED(D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                __uuidof(ID2D1Factory1),
                &d2d_opts,
                &d2d_factory_))) {
            return false;
        }
        if (FAILED(d2d_factory_->CreateDevice(dxgi_device_.Get(), &d2d_device_))) return false;
        if (FAILED(d2d_device_->CreateDeviceContext(
                D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &d2d_ctx_))) {
            return false;
        }
        d2d_ctx_->SetDpi(dpi_, dpi_);
        d2d_ctx_->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        d2d_ctx_->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

        // DXGI swap chain for DirectComposition (true per-pixel premultiplied alpha)
        ComPtr<IDXGIAdapter> adapter;
        ComPtr<IDXGIFactory2> dxgi_factory;
        if (FAILED(dxgi_device_->GetAdapter(&adapter))) return false;
        if (FAILED(adapter->GetParent(IID_PPV_ARGS(&dxgi_factory)))) return false;

        DXGI_SWAP_CHAIN_DESC1 sc_desc{};
        sc_desc.Width = px_w_;
        sc_desc.Height = px_h_;
        sc_desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        sc_desc.SampleDesc.Count = 1;
        sc_desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        sc_desc.BufferCount = 2;
        sc_desc.Scaling = DXGI_SCALING_STRETCH;
        sc_desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
        sc_desc.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;

        if (FAILED(dxgi_factory->CreateSwapChainForComposition(
                d3d_device_.Get(), &sc_desc, nullptr, &swap_chain_))) {
            return false;
        }

        ComPtr<IDXGISurface> back_buf;
        if (FAILED(swap_chain_->GetBuffer(0, IID_PPV_ARGS(&back_buf)))) return false;

        D2D1_BITMAP_PROPERTIES1 bp = D2D1::BitmapProperties1(
            D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            dpi_,
            dpi_);
        if (FAILED(d2d_ctx_->CreateBitmapFromDxgiSurface(back_buf.Get(), &bp, &target_bmp_))) {
            return false;
        }
        d2d_ctx_->SetTarget(target_bmp_.Get());

        // DirectComposition tree binding swap chain directly to transparent HWND
        if (FAILED(DCompositionCreateDevice(dxgi_device_.Get(), IID_PPV_ARGS(&dcomp_device_)))) {
            return false;
        }
        if (FAILED(dcomp_device_->CreateTargetForHwnd(hwnd_, TRUE, &dcomp_target_))) return false;
        if (FAILED(dcomp_device_->CreateVisual(&dcomp_visual_))) return false;
        if (FAILED(dcomp_visual_->SetContent(swap_chain_.Get()))) return false;
        if (FAILED(dcomp_target_->SetRoot(dcomp_visual_.Get()))) return false;
        if (FAILED(dcomp_device_->Commit())) return false;

        // DirectWrite text format (clean modern display sans)
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED,
                __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(dwrite_factory_.GetAddressOf())))) {
            return false;
        }

        if (FAILED(dwrite_factory_->CreateTextFormat(
                L"Segoe UI Variable Display",
                nullptr,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                17.5f,
                L"en-US",
                &lyric_fmt_))) {
            if (FAILED(dwrite_factory_->CreateTextFormat(
                    L"Segoe UI",
                    nullptr,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    17.5f,
                    L"en-US",
                    &lyric_fmt_))) {
                return false;
            }
        }
        lyric_fmt_->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        lyric_fmt_->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        lyric_fmt_->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

        if (FAILED(d2d_ctx_->CreateSolidColorBrush(rgba(255, 255, 255, 1.0f), &solid_brush_))) {
            return false;
        }

        // Configure critically damped inflection springs
        pitch_spring_.stiffness = 280.0f;
        pitch_spring_.damping = 22.0f;

        amp_spring_.pos = 1.0f;
        amp_spring_.stiffness = 240.0f;
        amp_spring_.damping = 24.0f;

        expand_spring_.pos = 0.0f;
        expand_spring_.stiffness = 210.0f;
        expand_spring_.damping = 25.0f;

        width_spring_.pos = kCollapsedWidthDip;
        width_spring_.stiffness = 180.0f;
        width_spring_.damping = 24.0f;

        return true;
    }

    void render_frame(const NotchFrame& frame, float dt) {
        // 1. Update springs from incoming Rust FFI frame
        const auto& syl = frame.current_syllable;
        float target_expand = std::clamp(frame.expand_ratio, 0.0f, 1.0f);
        float target_pitch = syl.is_active ? std::clamp(syl.pitch_offset_y, -1.0f, 1.0f) : 0.0f;
        float target_amp = syl.is_active ? std::clamp(syl.amplitude_scale, 1.0f, 1.35f) : 1.0f;

        expand_spring_.step(target_expand, dt);
        pitch_spring_.step(target_pitch, dt);
        amp_spring_.step(target_amp, dt);

        float expand = std::clamp(expand_spring_.pos, 0.0f, 1.0f);
        float amp_norm = std::clamp((amp_spring_.pos - 1.0f) / 0.35f, 0.0f, 1.0f);

        // 2. Build/cache DirectWrite layout for active lyric line
        Utf16LineMapping mapped = map_utf8_line(
            frame.line_text, frame.active_byte_start, frame.active_byte_end);

        ComPtr<IDWriteTextLayout> layout;
        float measured_text_w = 0.0f;
        if (!mapped.text.empty()) {
            const float max_layout_w = kExpandedMaxWidthDip - 52.0f;
            if (SUCCEEDED(dwrite_factory_->CreateTextLayout(
                    mapped.text.c_str(),
                    static_cast<UINT32>(mapped.text.size()),
                    lyric_fmt_.Get(),
                    max_layout_w,
                    44.0f,
                    &layout))) {
                DWRITE_TEXT_METRICS tm{};
                if (SUCCEEDED(layout->GetMetrics(&tm))) {
                    measured_text_w = tm.widthIncludingTrailingWhitespace;
                }
            }
        }

        // Dynamically size expanded pill width to wrap the lyric line cleanly
        float expanded_target_w = std::clamp(
            measured_text_w + 68.0f, kExpandedMinWidthDip, kExpandedMaxWidthDip);
        float target_w = kCollapsedWidthDip + (expanded_target_w - kCollapsedWidthDip) * expand;
        width_spring_.step(target_w, dt);

        float notch_w = std::clamp(width_spring_.pos, kCollapsedWidthDip, kExpandedMaxWidthDip);
        float notch_h = kCollapsedHeightDip + (kExpandedHeightDip - kCollapsedHeightDip) * expand;
        float cx = kCanvasWidthDip * 0.5f;
        float corner_r = 16.0f + 7.0f * expand;
        float ear_r = 9.0f + 2.0f * expand;

        // Smoothly shrink into top bezel when fully collapsed (< 0.02)
        float bezel_y_offset = -notch_h * (1.0f - std::clamp(expand * 3.5f, 0.0f, 1.0f));
        float shell_alpha = std::clamp(expand * 3.0f, 0.0f, 1.0f);

        // 3. Begin Direct2D frame
        d2d_ctx_->BeginDraw();
        d2d_ctx_->SetTransform(D2D1::Matrix3x2F::Identity());
        d2d_ctx_->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));

        if (shell_alpha > 0.005f) {
            d2d_ctx_->SetTransform(D2D1::Matrix3x2F::Translation(0.0f, bezel_y_offset));

            ComPtr<ID2D1PathGeometry> shell_geo =
                build_notch_geometry(d2d_factory_.Get(), cx, notch_w, notch_h, corner_r, ear_r);

            if (shell_geo) {
                // Obsidian vertical glass gradient fill
                D2D1_GRADIENT_STOP stops[2] = {
                    {0.0f, rgba(9, 10, 14, 0.96f * shell_alpha)},
                    {1.0f, rgba(16, 18, 24, 0.95f * shell_alpha)},
                };
                ComPtr<ID2D1GradientStopCollection> stop_col;
                ComPtr<ID2D1LinearGradientBrush> bg_brush;
                if (SUCCEEDED(d2d_ctx_->CreateGradientStopCollection(stops, 2, &stop_col)) &&
                    SUCCEEDED(d2d_ctx_->CreateLinearGradientBrush(
                        D2D1::LinearGradientBrushProperties(
                            D2D1::Point2F(cx, 0.0f), D2D1::Point2F(cx, notch_h)),
                        stop_col.Get(),
                        &bg_brush))) {
                    d2d_ctx_->FillGeometry(shell_geo.Get(), bg_brush.Get());
                }

                // Clip interior contents cleanly to the concave notch silhouette
                ComPtr<ID2D1Layer> clip_layer;
                if (SUCCEEDED(d2d_ctx_->CreateLayer(&clip_layer))) {
                    D2D1_LAYER_PARAMETERS1 lp = D2D1::LayerParameters1(
                        D2D1::InfiniteRect(),
                        shell_geo.Get(),
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        D2D1::Matrix3x2F::Identity(),
                        1.0f,
                        nullptr,
                        D2D1_LAYER_OPTIONS1_NONE);
                    d2d_ctx_->PushLayer(lp, clip_layer.Get());

                    // Subtle vocal-reactive ambient glow inside notch when belting
                    if (amp_norm > 0.02f && expand > 0.15f) {
                        D2D1_GRADIENT_STOP glow_stops[2] = {
                            {0.0f, rgba(130, 175, 255, 0.16f * amp_norm * expand)},
                            {1.0f, rgba(130, 175, 255, 0.0f)},
                        };
                        ComPtr<ID2D1GradientStopCollection> gcol;
                        ComPtr<ID2D1RadialGradientBrush> rbrush;
                        if (SUCCEEDED(d2d_ctx_->CreateGradientStopCollection(glow_stops, 2, &gcol)) &&
                            SUCCEEDED(d2d_ctx_->CreateRadialGradientBrush(
                                D2D1::RadialGradientBrushProperties(
                                    D2D1::Point2F(cx, notch_h * 0.56f),
                                    D2D1::Point2F(0.0f, 0.0f),
                                    notch_w * 0.48f,
                                    notch_h * 0.72f),
                                gcol.Get(),
                                &rbrush))) {
                            d2d_ctx_->FillRectangle(
                                D2D1::RectF(cx - notch_w * 0.5f, 0.0f, cx + notch_w * 0.5f, notch_h),
                                rbrush.Get());
                        }
                    }

                    // Render inflected lyric line when expanded enough to read cleanly
                    float text_vis = std::clamp((expand - 0.18f) / 0.82f, 0.0f, 1.0f);
                    if (layout && text_vis > 0.01f) {
                        draw_inflected_lyric_line(
                            layout.Get(),
                            mapped,
                            syl,
                            cx,
                            notch_w,
                            notch_h,
                            text_vis,
                            amp_norm);
                    }

                    d2d_ctx_->PopLayer();
                }

                // Crisp 1px top-lit rim stroke (brightens subtly on vocal belting)
                solid_brush_->SetColor(
                    rgba(255, 255, 255, (0.11f + 0.08f * amp_norm) * shell_alpha));
                d2d_ctx_->DrawGeometry(shell_geo.Get(), solid_brush_.Get(), 1.0f);
            }
        }

        HRESULT hr = d2d_ctx_->EndDraw();
        if (SUCCEEDED(hr)) {
            swap_chain_->Present(1, 0);
        }
    }

private:
    void draw_inflected_lyric_line(
        IDWriteTextLayout* layout,
        const Utf16LineMapping& mapped,
        const SyllableRenderState& syl,
        float cx,
        float notch_w,
        float notch_h,
        float text_vis,
        float amp_norm) {
        const float layout_w = kExpandedMaxWidthDip - 52.0f;
        const float layout_h = 44.0f;
        const float origin_x = cx - layout_w * 0.5f;
        // Slightly below top bezel so upward ±4px pitch micro-float never clips
        const float origin_y = (notch_h - layout_h) * 0.5f + 3.0f;

        // Compute active syllable pixel bounds via DirectWrite HitTestTextRange
        bool has_active_syl = syl.is_active && mapped.u16_end > mapped.u16_start;
        float syl_left = 0.0f;
        float syl_right = 0.0f;
        float syl_top = origin_y;
        float syl_bottom = origin_y + layout_h;

        if (has_active_syl) {
            UINT32 actual_count = 0;
            UINT32 range_len = mapped.u16_end - mapped.u16_start;
            layout->HitTestTextRange(
                mapped.u16_start, range_len, origin_x, origin_y, nullptr, 0, &actual_count);
            if (actual_count > 0) {
                std::vector<DWRITE_HIT_TEST_METRICS> metrics(actual_count);
                if (SUCCEEDED(layout->HitTestTextRange(
                        mapped.u16_start,
                        range_len,
                        origin_x,
                        origin_y,
                        metrics.data(),
                        actual_count,
                        &actual_count)) &&
                    actual_count > 0) {
                    syl_left = metrics[0].left;
                    syl_right = metrics[0].left + metrics[0].width;
                    syl_top = metrics[0].top;
                    syl_bottom = metrics[0].top + metrics[0].height;
                    for (UINT32 i = 1; i < actual_count; ++i) {
                        syl_left = std::min(syl_left, metrics[i].left);
                        syl_right = std::max(syl_right, metrics[i].left + metrics[i].width);
                        syl_top = std::min(syl_top, metrics[i].top);
                        syl_bottom = std::max(syl_bottom, metrics[i].top + metrics[i].height);
                    }
                } else {
                    has_active_syl = false;
                }
            } else {
                has_active_syl = false;
            }
        }

        const float pill_left = cx - notch_w * 0.5f;
        const float pill_right = cx + notch_w * 0.5f;

        if (!has_active_syl) {
            // Calm dimmed base line (#888888)
            solid_brush_->SetColor(rgba(136, 136, 136, 0.85f * text_vis));
            d2d_ctx_->DrawTextLayout(
                D2D1::Point2F(origin_x, origin_y), layout, solid_brush_.Get());
            return;
        }

        // --- Pass 1: Completed prefix [pill_left .. syl_left] in bright #FFFFFF ---
        if (syl_left > pill_left) {
            d2d_ctx_->PushAxisAlignedClip(
                D2D1::RectF(pill_left, 0.0f, syl_left, notch_h),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            solid_brush_->SetColor(rgba(255, 255, 255, 0.94f * text_vis));
            d2d_ctx_->DrawTextLayout(
                D2D1::Point2F(origin_x, origin_y), layout, solid_brush_.Get());
            d2d_ctx_->PopAxisAlignedClip();
        }

        // --- Pass 2: Upcoming suffix [syl_right .. pill_right] in dimmed #888888 ---
        if (pill_right > syl_right) {
            d2d_ctx_->PushAxisAlignedClip(
                D2D1::RectF(syl_right, 0.0f, pill_right, notch_h),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            solid_brush_->SetColor(rgba(136, 136, 136, 0.85f * text_vis));
            d2d_ctx_->DrawTextLayout(
                D2D1::Point2F(origin_x, origin_y), layout, solid_brush_.Get());
            d2d_ctx_->PopAxisAlignedClip();
        }

        // --- Pass 3: Active syllable with spring pitch micro-float, belting scale/glow & sweep ---
        // Pitch contour -> ±4.0px vertical micro-float (high notes float upward = negative Y)
        float pitch_float_y = std::clamp(-pitch_spring_.pos * 4.0f, -4.0f, 4.0f);
        // Subtle vibrato shimmer when vocal pitch oscillates
        float vibrato_y =
            (syl.vibrato_phase != 0.0f) ? (std::sin(syl.vibrato_phase) * 0.85f) : 0.0f;
        float total_float_y = std::clamp(pitch_float_y + vibrato_y, -4.5f, 4.5f);

        // Loudness / belting -> text scale (1.0x -> 1.12x), opacity (0.75 -> 1.0), soft bloom
        float syl_scale = 1.0f + 0.12f * amp_norm;
        float fg_opacity = (0.75f + 0.25f * amp_norm) * text_vis;

        float syl_cx = (syl_left + syl_right) * 0.5f;
        float syl_cy = (syl_top + syl_bottom) * 0.5f;
        float syl_w = std::max(syl_right - syl_left, 1.0f);
        float progress = std::clamp(syl.progress, 0.0f, 1.0f);
        float sweep_x = syl_left + syl_w * progress;

        D2D1_MATRIX_3X2_F prev_xf;
        d2d_ctx_->GetTransform(&prev_xf);
        D2D1_MATRIX_3X2_F local_xf =
            D2D1::Matrix3x2F::Scale(syl_scale, syl_scale, D2D1::Point2F(syl_cx, syl_cy)) *
            D2D1::Matrix3x2F::Translation(0.0f, total_float_y);
        d2d_ctx_->SetTransform(local_xf * prev_xf);

        // Clip strictly to the active syllable's horizontal bounds (+tiny bleed for bloom/italic)
        d2d_ctx_->PushAxisAlignedClip(
            D2D1::RectF(syl_left - 1.5f, 0.0f, syl_right + 1.5f, notch_h),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        // 3a. Dimmed base (#888888) for unswept portion of active syllable
        solid_brush_->SetColor(rgba(136, 136, 136, 0.88f * text_vis));
        d2d_ctx_->DrawTextLayout(
            D2D1::Point2F(origin_x, origin_y), layout, solid_brush_.Get());

        // 3b. Subtle belting drop-shadow / bloom behind the swept portion
        if (amp_norm > 0.05f && progress > 0.01f) {
            float bloom_alpha = (0.14f + 0.24f * amp_norm) * text_vis;
            solid_brush_->SetColor(rgba(185, 215, 255, bloom_alpha));
            d2d_ctx_->PushAxisAlignedClip(
                D2D1::RectF(syl_left - 2.0f, 0.0f, sweep_x + 4.0f, notch_h),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            static constexpr float kBloomOffsets[4][2] = {
                {-1.1f, 0.0f}, {1.1f, 0.0f}, {0.0f, -1.1f}, {0.0f, 1.1f}};
            for (const auto& off : kBloomOffsets) {
                d2d_ctx_->DrawTextLayout(
                    D2D1::Point2F(origin_x + off[0], origin_y + off[1]),
                    layout,
                    solid_brush_.Get());
            }
            d2d_ctx_->PopAxisAlignedClip();
        }

        // 3c. Masked gradient fill sweep (#FFFFFF foreground feathering cleanly across `progress`)
        const float feather = 10.0f;
        D2D1_GRADIENT_STOP sweep_stops[2] = {
            {0.0f, rgba(255, 255, 255, fg_opacity)},
            {1.0f, rgba(255, 255, 255, 0.0f)},
        };
        ComPtr<ID2D1GradientStopCollection> sweep_col;
        ComPtr<ID2D1LinearGradientBrush> sweep_brush;
        if (SUCCEEDED(d2d_ctx_->CreateGradientStopCollection(sweep_stops, 2, &sweep_col)) &&
            SUCCEEDED(d2d_ctx_->CreateLinearGradientBrush(
                D2D1::LinearGradientBrushProperties(
                    D2D1::Point2F(sweep_x - feather, syl_cy),
                    D2D1::Point2F(sweep_x + 2.0f, syl_cy)),
                sweep_col.Get(),
                &sweep_brush))) {
            d2d_ctx_->DrawTextLayout(
                D2D1::Point2F(origin_x, origin_y), layout, sweep_brush.Get());
        } else {
            // Fallback hard clip if gradient creation ever fails
            d2d_ctx_->PushAxisAlignedClip(
                D2D1::RectF(syl_left - 1.5f, 0.0f, sweep_x, notch_h),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            solid_brush_->SetColor(rgba(255, 255, 255, fg_opacity));
            d2d_ctx_->DrawTextLayout(
                D2D1::Point2F(origin_x, origin_y), layout, solid_brush_.Get());
            d2d_ctx_->PopAxisAlignedClip();
        }

        d2d_ctx_->PopAxisAlignedClip();
        d2d_ctx_->SetTransform(prev_xf);
    }

    HWND hwnd_ = nullptr;
    float dpi_ = 96.0f;
    uint32_t px_w_ = 680;
    uint32_t px_h_ = 104;

    ComPtr<ID3D11Device> d3d_device_;
    ComPtr<IDXGIDevice> dxgi_device_;
    ComPtr<IDXGISwapChain1> swap_chain_;
    ComPtr<ID2D1Factory1> d2d_factory_;
    ComPtr<ID2D1Device> d2d_device_;
    ComPtr<ID2D1DeviceContext> d2d_ctx_;
    ComPtr<ID2D1Bitmap1> target_bmp_;
    ComPtr<IDCompositionDevice> dcomp_device_;
    ComPtr<IDCompositionTarget> dcomp_target_;
    ComPtr<IDCompositionVisual> dcomp_visual_;
    ComPtr<IDWriteFactory> dwrite_factory_;
    ComPtr<IDWriteTextFormat> lyric_fmt_;
    ComPtr<ID2D1SolidColorBrush> solid_brush_;

    Spring1D pitch_spring_;
    Spring1D amp_spring_;
    Spring1D expand_spring_;
    Spring1D width_spring_;
};

LRESULT CALLBACK notch_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
        case WM_DESTROY:
            PostQuitMessage(0);
            return 0;
        case WM_NCHITTEST:
            return HTTRANSPARENT;
        default:
            return DefWindowProcW(hwnd, msg, wp, lp);
    }
}

}  // namespace

int32_t run_notch_window(bool demo_mode, rust::Str lyrics_path) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

    HINSTANCE hinst = GetModuleHandleW(nullptr);
    const wchar_t* kClassName = L"NotchFlyInflectionLyricsOverlay";

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = notch_wnd_proc;
    wc.hInstance = hinst;
    wc.lpszClassName = kClassName;
    RegisterClassExW(&wc);

    // Anchor centered at the top edge of the primary display
    HMONITOR mon = MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    GetMonitorInfoW(mon, &mi);

    UINT dpi_val = GetDpiForSystem();
    float dpi_f = static_cast<float>(dpi_val > 0 ? dpi_val : 96);
    float scale = dpi_f / 96.0f;

    int win_w_px = static_cast<int>(std::lround(kCanvasWidthDip * scale));
    int win_h_px = static_cast<int>(std::lround(kCanvasHeightDip * scale));
    int mon_w_px = mi.rcMonitor.right - mi.rcMonitor.left;
    int win_x = mi.rcMonitor.left + (mon_w_px - win_w_px) / 2;
    int win_y = mi.rcMonitor.top;

    DWORD ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST |
                     WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
    HWND hwnd = CreateWindowExW(
        ex_style,
        kClassName,
        L"NotchFly Inflection Lyrics",
        WS_POPUP | WS_VISIBLE,
        win_x,
        win_y,
        win_w_px,
        win_h_px,
        nullptr,
        nullptr,
        hinst,
        nullptr);

    if (!hwnd) {
        return 1;
    }

    // Exclude overlay from Aero Peek & keep click-through topmost
    BOOL exclude_peek = TRUE;
    DwmSetWindowAttribute(hwnd, DWMWA_EXCLUDED_FROM_PEEK, &exclude_peek, sizeof(exclude_peek));
    SetWindowPos(
        hwnd, HWND_TOPMOST, win_x, win_y, win_w_px, win_h_px, SWP_NOACTIVATE | SWP_SHOWWINDOW);

    Direct2DNotchRenderer renderer;
    if (!renderer.init(
            hwnd,
            static_cast<uint32_t>(win_w_px),
            static_cast<uint32_t>(win_h_px),
            dpi_f)) {
        DestroyWindow(hwnd);
        return 2;
    }

    // Construct the Rust core engine across the cxx FFI boundary
    auto engine = [&]() {
        if (demo_mode) {
            return notch_lyrics::new_demo_engine();
        }
        if (!lyrics_path.empty()) {
            return notch_lyrics::new_engine_with_lyrics_file(lyrics_path);
        }
        return notch_lyrics::new_engine();
    }();

    LARGE_INTEGER freq{};
    LARGE_INTEGER prev_t{};
    QueryPerformanceFrequency(&freq);
    QueryPerformanceCounter(&prev_t);

    MSG msg{};
    bool running = true;
    while (running) {
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_QUIT) {
                running = false;
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if (!running) break;

        LARGE_INTEGER now_t{};
        QueryPerformanceCounter(&now_t);
        float dt = static_cast<float>(now_t.QuadPart - prev_t.QuadPart) /
                   static_cast<float>(freq.QuadPart);
        prev_t = now_t;
        dt = std::clamp(dt, 0.001f, 0.05f);

        NotchFrame frame = engine->tick(dt);
        renderer.render_frame(frame, dt);
    }

    DestroyWindow(hwnd);
    return 0;
}

}  // namespace notch_lyrics
