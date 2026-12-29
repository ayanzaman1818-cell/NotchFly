#include "renderer.h"

#include <windows.h>
#include <ole2.h>
#include <shellapi.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <d2d1_1.h>
#include <dcomp.h>
#include <dwrite_3.h>
#include <wincodec.h>
#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <cstring>
#include <string>
#include <unordered_map>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace {

constexpr float PI_F = 3.14159265358979323846f;

inline D2D1_COLOR_F unpack_rgba(uint32_t rgba) {
    float r = static_cast<float>((rgba >> 24) & 0xFF) / 255.0f;
    float g = static_cast<float>((rgba >> 16) & 0xFF) / 255.0f;
    float b = static_cast<float>((rgba >> 8) & 0xFF) / 255.0f;
    float a = static_cast<float>(rgba & 0xFF) / 255.0f;
    return D2D1::ColorF(r, g, b, a);
}

inline uint32_t lerp_rgba(uint32_t c0, uint32_t c1, float t) {
    t = std::clamp(t, 0.0f, 1.0f);
    auto mix = [t](uint32_t a, uint32_t b) -> uint32_t {
        float fa = static_cast<float>(a);
        float fb = static_cast<float>(b);
        return static_cast<uint32_t>(std::clamp(static_cast<int>(std::lround(fa + (fb - fa) * t)), 0, 255));
    };
    uint32_t r = mix((c0 >> 24) & 0xFF, (c1 >> 24) & 0xFF);
    uint32_t g = mix((c0 >> 16) & 0xFF, (c1 >> 16) & 0xFF);
    uint32_t b = mix((c0 >> 8) & 0xFF, (c1 >> 8) & 0xFF);
    uint32_t a = mix(c0 & 0xFF, c1 & 0xFF);
    return (r << 24) | (g << 16) | (b << 8) | a;
}

struct TextFormatKey {
    uint32_t size_tenths;
    int32_t weight;
    int32_t align_h;
    int32_t align_v;
    int32_t display_font;

    bool operator==(const TextFormatKey& o) const {
        return size_tenths == o.size_tenths && weight == o.weight &&
               align_h == o.align_h && align_v == o.align_v &&
               display_font == o.display_font;
    }
};

struct TextFormatKeyHash {
    size_t operator()(const TextFormatKey& k) const noexcept {
        size_t h = static_cast<size_t>(k.size_tenths) * 2654435761u;
        h ^= static_cast<size_t>(k.weight) << 3;
        h ^= static_cast<size_t>(k.align_h) << 11;
        h ^= static_cast<size_t>(k.align_v) << 15;
        h ^= static_cast<size_t>(k.display_font) << 19;
        return h;
    }
};

// Workstream A2: Cached DirectWrite IDWriteTextLayout key (avoids per-frame re-layout during morphs/slides).
struct TextLayoutKey {
    std::wstring text;
    uint32_t w_half;
    uint32_t h_half;
    uint32_t size_tenths;
    int32_t weight;
    int32_t align_h;
    int32_t align_v;
    int32_t display_font;
    int32_t tabular_nums;
    int32_t tracking_milli;

    bool operator==(const TextLayoutKey& o) const {
        return w_half == o.w_half && h_half == o.h_half &&
               size_tenths == o.size_tenths && weight == o.weight &&
               align_h == o.align_h && align_v == o.align_v &&
               display_font == o.display_font && tabular_nums == o.tabular_nums &&
               tracking_milli == o.tracking_milli && text == o.text;
    }
};

struct TextLayoutKeyHash {
    size_t operator()(const TextLayoutKey& k) const noexcept {
        size_t h = std::hash<std::wstring>{}(k.text);
        h ^= static_cast<size_t>(k.w_half) * 2654435761u;
        h ^= (static_cast<size_t>(k.h_half) << 7) ^ (static_cast<size_t>(k.size_tenths) << 13);
        h ^= (static_cast<size_t>(k.weight) << 3) ^ (static_cast<size_t>(k.align_h) << 11);
        h ^= (static_cast<size_t>(k.align_v) << 15) ^ (static_cast<size_t>(k.display_font) << 19);
        h ^= (static_cast<size_t>(k.tabular_nums) << 21) ^ (static_cast<size_t>(k.tracking_milli) * 40503u);
        return h;
    }
};

struct TextLayoutEntry {
    ComPtr<IDWriteTextLayout> layout;
    uint64_t last_used = 0;
};

bool font_exists_in(IDWriteFontCollection* col, const wchar_t* family) {
    if (!col) return false;
    UINT32 idx = 0;
    BOOL exists = FALSE;
    return SUCCEEDED(col->FindFamilyName(family, &idx, &exists)) && exists;
}

class JarvisDropTarget final : public IDropTarget {
    LONG ref_count_ = 1;
    JgpuDragHoverCb on_hover_ = nullptr;
    JgpuDropFileCb on_drop_file_ = nullptr;
    bool is_file_drag_ = false;

    static bool has_hdrop(IDataObject* data) {
        if (!data) return false;
        FORMATETC fe = { CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL };
        return data->QueryGetData(&fe) == S_OK;
    }

public:
    JarvisDropTarget(JgpuDragHoverCb on_hover, JgpuDropFileCb on_drop_file)
        : on_hover_(on_hover), on_drop_file_(on_drop_file) {}

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IDropTarget) {
            *ppv = static_cast<IDropTarget*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return static_cast<ULONG>(InterlockedIncrement(&ref_count_));
    }

    ULONG STDMETHODCALLTYPE Release() override {
        ULONG cnt = static_cast<ULONG>(InterlockedDecrement(&ref_count_));
        if (cnt == 0) delete this;
        return cnt;
    }

    HRESULT STDMETHODCALLTYPE DragEnter(IDataObject* pDataObj, DWORD, POINTL, DWORD* pdwEffect) override {
        is_file_drag_ = has_hdrop(pDataObj);
        if (pdwEffect) {
            *pdwEffect = is_file_drag_ ? DROPEFFECT_COPY : DROPEFFECT_NONE;
        }
        if (is_file_drag_ && on_hover_) {
            on_hover_(1);
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DragOver(DWORD, POINTL, DWORD* pdwEffect) override {
        if (pdwEffect) {
            *pdwEffect = is_file_drag_ ? DROPEFFECT_COPY : DROPEFFECT_NONE;
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DragLeave() override {
        if (is_file_drag_) {
            is_file_drag_ = false;
            if (on_hover_) on_hover_(0);
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE Drop(IDataObject* pDataObj, DWORD, POINTL, DWORD* pdwEffect) override {
        bool dropped = false;
        if (has_hdrop(pDataObj)) {
            FORMATETC fe = { CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL };
            STGMEDIUM stg = {};
            if (SUCCEEDED(pDataObj->GetData(&fe, &stg))) {
                HDROP hdrop = reinterpret_cast<HDROP>(stg.hGlobal);
                UINT count = DragQueryFileW(hdrop, 0xFFFFFFFFu, nullptr, 0);
                for (UINT i = 0; i < count; ++i) {
                    UINT len = DragQueryFileW(hdrop, i, nullptr, 0);
                    if (len > 0 && len < 4096) {
                        std::wstring buf(len + 1, L'\0');
                        UINT written = DragQueryFileW(hdrop, i, buf.data(), len + 1);
                        if (written > 0 && on_drop_file_) {
                            on_drop_file_(reinterpret_cast<const uint16_t*>(buf.data()), written);
                            dropped = true;
                        }
                    }
                }
                ReleaseStgMedium(&stg);
            }
        }
        if (pdwEffect) {
            *pdwEffect = dropped ? DROPEFFECT_COPY : DROPEFFECT_NONE;
        }
        is_file_drag_ = false;
        if (on_hover_) on_hover_(0);
        return S_OK;
    }
};

} // namespace

struct JarvisGpuRenderer {
    HWND hwnd = nullptr;
    uint32_t width_dip = 920;
    uint32_t height_dip = 420;
    float dpi_scale = 1.0f;
    bool ole_inited = false;
    bool drop_registered = false;
    bool in_frame = false;

    ComPtr<ID3D11Device> d3d_device;
    ComPtr<IDXGIDevice> dxgi_device;
    ComPtr<IDXGIFactory2> dxgi_factory;
    ComPtr<IDXGISwapChain1> swap_chain;

    ComPtr<ID2D1Factory1> d2d_factory;
    ComPtr<ID2D1Device> d2d_device;
    ComPtr<ID2D1DeviceContext> d2d_ctx;
    ComPtr<ID2D1Bitmap1> target_bitmap;
    ComPtr<ID2D1SolidColorBrush> solid_brush;
    ComPtr<ID2D1BitmapBrush> noise_brush;
    ComPtr<ID2D1StrokeStyle> round_stroke;
    ComPtr<ID2D1StrokeStyle> dashed_stroke;
    bool improved_glass = false;

    ComPtr<IDCompositionDevice> dcomp_device;
    ComPtr<IDCompositionTarget> dcomp_target;
    ComPtr<IDCompositionVisual> dcomp_visual;

    ComPtr<IDWriteFactory3> dwrite_factory;
    ComPtr<IDWriteFontCollection1> custom_fonts;
    ComPtr<IDWriteTypography> tnum_typography;
    ComPtr<IWICImagingFactory> wic_factory;

    ComPtr<ID2D1Bitmap1> album_bitmap;
    std::vector<uint8_t> cached_album_bytes;
    uint32_t album_color_primary = 0x0A84FFFF;
    uint32_t album_color_secondary = 0xBF5AF2FF;
    bool has_album_palette = false;

    std::wstring display_family = L"Segoe UI Variable Display";
    std::wstring text_family = L"Segoe UI Variable Text";
    bool use_custom_display = false;
    bool use_custom_text = false;

    std::unordered_map<TextFormatKey, ComPtr<IDWriteTextFormat>, TextFormatKeyHash> format_cache;
    std::unordered_map<TextLayoutKey, TextLayoutEntry, TextLayoutKeyHash> layout_cache;
    uint64_t layout_clock = 0;
    std::vector<D2D1_MATRIX_3X2_F> xf_stack;

    bool init_factories() {
        HRESULT hr = OleInitialize(nullptr);
        ole_inited = SUCCEEDED(hr);

        D2D1_FACTORY_OPTIONS opts = {};
        if (FAILED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory1), &opts, &d2d_factory))) {
            return false;
        }
        ComPtr<IUnknown> dw_unk;
        if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory3), &dw_unk))) {
            return false;
        }
        if (FAILED(dw_unk.As(&dwrite_factory))) {
            return false;
        }

        // OpenType tabular numerals (`tnum`) so timers/counters never jitter horizontally
        if (SUCCEEDED(dwrite_factory->CreateTypography(&tnum_typography))) {
            DWRITE_FONT_FEATURE feat = { DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, 1 };
            tnum_typography->AddFontFeature(feat);
        }

        // Fallback system font probe (overridden when bundled SF Pro .otf files are loaded)
        ComPtr<IDWriteFontCollection> sys_col;
        if (SUCCEEDED(dwrite_factory->GetSystemFontCollection(&sys_col))) {
            if (font_exists_in(sys_col.Get(), L"SF Pro Display")) {
                display_family = L"SF Pro Display";
            } else if (font_exists_in(sys_col.Get(), L"Segoe UI Variable Display")) {
                display_family = L"Segoe UI Variable Display";
            } else {
                display_family = L"Segoe UI";
            }
            if (font_exists_in(sys_col.Get(), L"SF Pro Text")) {
                text_family = L"SF Pro Text";
            } else if (font_exists_in(sys_col.Get(), L"Segoe UI Variable Text")) {
                text_family = L"Segoe UI Variable Text";
            } else {
                text_family = L"Segoe UI";
            }
        }

        CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&wic_factory));

        D2D1_STROKE_STYLE_PROPERTIES stroke_props = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND,
            D2D1_CAP_STYLE_ROUND,
            D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND
        );
        d2d_factory->CreateStrokeStyle(stroke_props, nullptr, 0, &round_stroke);

        D2D1_STROKE_STYLE_PROPERTIES dash_props = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND,
            D2D1_CAP_STYLE_ROUND,
            D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND,
            10.0f,
            D2D1_DASH_STYLE_CUSTOM,
            0.0f
        );
        float dashes[2] = { 3.5f, 3.0f };
        d2d_factory->CreateStrokeStyle(dash_props, dashes, 2, &dashed_stroke);
        return true;
    }

    int32_t load_bundled_fonts(const std::wstring& dir) {
        if (!dwrite_factory || dir.empty()) return 0;

        ComPtr<IDWriteFontSetBuilder> builder;
        if (FAILED(dwrite_factory->CreateFontSetBuilder(&builder))) return 0;

        std::wstring pattern = dir;
        if (!pattern.empty() && pattern.back() != L'\\' && pattern.back() != L'/') {
            pattern.push_back(L'\\');
        }
        std::wstring base_dir = pattern;
        pattern += L"*.otf";

        WIN32_FIND_DATAW fd = {};
        HANDLE hFind = FindFirstFileW(pattern.c_str(), &fd);
        int32_t loaded = 0;
        if (hFind != INVALID_HANDLE_VALUE) {
            do {
                if ((fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0) {
                    std::wstring full = base_dir + fd.cFileName;
                    ComPtr<IDWriteFontFile> font_file;
                    if (SUCCEEDED(dwrite_factory->CreateFontFileReference(full.c_str(), nullptr, &font_file))) {
                        BOOL supported = FALSE;
                        DWRITE_FONT_FILE_TYPE file_type = DWRITE_FONT_FILE_TYPE_UNKNOWN;
                        DWRITE_FONT_FACE_TYPE face_type = DWRITE_FONT_FACE_TYPE_UNKNOWN;
                        UINT32 faces = 0;
                        if (SUCCEEDED(font_file->Analyze(&supported, &file_type, &face_type, &faces)) && supported && faces > 0) {
                            for (UINT32 fi = 0; fi < faces; ++fi) {
                                ComPtr<IDWriteFontFaceReference> ref;
                                if (SUCCEEDED(dwrite_factory->CreateFontFaceReference(
                                    font_file.Get(), fi, DWRITE_FONT_SIMULATIONS_NONE, &ref
                                ))) {
                                    if (SUCCEEDED(builder->AddFontFaceReference(ref.Get()))) {
                                        ++loaded;
                                    }
                                }
                            }
                        }
                    }
                }
            } while (FindNextFileW(hFind, &fd));
            FindClose(hFind);
        }

        if (loaded == 0) return 0;

        ComPtr<IDWriteFontSet> font_set;
        if (FAILED(builder->CreateFontSet(&font_set))) return 0;

        ComPtr<IDWriteFontCollection1> col;
        if (FAILED(dwrite_factory->CreateFontCollectionFromFontSet(font_set.Get(), &col))) return 0;

        custom_fonts = col;
        format_cache.clear();

        if (font_exists_in(custom_fonts.Get(), L"SF Pro Display")) {
            display_family = L"SF Pro Display";
            use_custom_display = true;
        }
        if (font_exists_in(custom_fonts.Get(), L"SF Pro Text")) {
            text_family = L"SF Pro Text";
            use_custom_text = true;
        } else if (use_custom_display) {
            text_family = L"SF Pro Display";
            use_custom_text = true;
        }
        return loaded;
    }

    bool create_device_resources() {
        release_device_resources();

        UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        D3D_FEATURE_LEVEL levels[] = { D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1 };
        HRESULT hr = D3D11CreateDevice(
            nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags,
            levels, ARRAYSIZE(levels), D3D11_SDK_VERSION,
            &d3d_device, nullptr, nullptr
        );
        if (FAILED(hr)) {
            hr = D3D11CreateDevice(
                nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags,
                levels, ARRAYSIZE(levels), D3D11_SDK_VERSION,
                &d3d_device, nullptr, nullptr
            );
            if (FAILED(hr)) return false;
        }

        if (FAILED(d3d_device.As(&dxgi_device))) return false;
        if (FAILED(CreateDXGIFactory2(0, IID_PPV_ARGS(&dxgi_factory)))) return false;
        if (FAILED(d2d_factory->CreateDevice(dxgi_device.Get(), &d2d_device))) return false;
        if (FAILED(d2d_device->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &d2d_ctx))) return false;

        d2d_ctx->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        d2d_ctx->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        if (FAILED(d2d_ctx->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &solid_brush))) return false;

        // Workstream A4: Deterministic 64x64 monochrome micro-grain texture (16 KB VRAM, zero per-frame cost)
        {
            constexpr uint32_t N = 64;
            uint8_t pixels[N * N * 4];
            uint32_t rng = 0x9E3779B9u;
            for (uint32_t i = 0; i < N * N; ++i) {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                uint8_t v = static_cast<uint8_t>(rng & 0xFF);
                // Premultiplied subtle white grain (~2.4% peak alpha)
                uint8_t a = static_cast<uint8_t>((static_cast<uint32_t>(v) * 6u) / 255u);
                pixels[i * 4 + 0] = a;
                pixels[i * 4 + 1] = a;
                pixels[i * 4 + 2] = a;
                pixels[i * 4 + 3] = a;
            }
            ComPtr<ID2D1Bitmap1> noise_bmp;
            D2D1_BITMAP_PROPERTIES1 bp = D2D1::BitmapProperties1(
                D2D1_BITMAP_OPTIONS_NONE,
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED)
            );
            if (SUCCEEDED(d2d_ctx->CreateBitmap(D2D1::SizeU(N, N), pixels, N * 4, &bp, &noise_bmp))) {
                D2D1_BITMAP_BRUSH_PROPERTIES bbp = D2D1::BitmapBrushProperties(
                    D2D1_EXTEND_MODE_WRAP,
                    D2D1_EXTEND_MODE_WRAP,
                    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR
                );
                d2d_ctx->CreateBitmapBrush(noise_bmp.Get(), bbp, &noise_brush);
            }
        }

        if (!create_swap_chain_and_dcomp()) return false;

        if (!cached_album_bytes.empty()) {
            decode_album_bitmap(cached_album_bytes.data(), static_cast<uint32_t>(cached_album_bytes.size()));
        }
        return true;
    }

    bool create_swap_chain_and_dcomp() {
        uint32_t px_w = std::max<uint32_t>(16, static_cast<uint32_t>(std::lround(width_dip * dpi_scale)));
        uint32_t px_h = std::max<uint32_t>(16, static_cast<uint32_t>(std::lround(height_dip * dpi_scale)));

        DXGI_SWAP_CHAIN_DESC1 desc = {};
        desc.Width = px_w;
        desc.Height = px_h;
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
        desc.BufferCount = 2;
        desc.SampleDesc.Count = 1;
        desc.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;
        desc.Scaling = DXGI_SCALING_STRETCH;

        if (FAILED(dxgi_factory->CreateSwapChainForComposition(dxgi_device.Get(), &desc, nullptr, &swap_chain))) {
            return false;
        }
        if (!bind_swap_chain_bitmap()) return false;

        if (FAILED(DCompositionCreateDevice(dxgi_device.Get(), IID_PPV_ARGS(&dcomp_device)))) return false;
        if (FAILED(dcomp_device->CreateTargetForHwnd(hwnd, TRUE, &dcomp_target))) return false;
        if (FAILED(dcomp_device->CreateVisual(&dcomp_visual))) return false;
        if (FAILED(dcomp_visual->SetContent(swap_chain.Get()))) return false;
        if (FAILED(dcomp_target->SetRoot(dcomp_visual.Get()))) return false;
        if (FAILED(dcomp_device->Commit())) return false;
        return true;
    }

    bool bind_swap_chain_bitmap() {
        target_bitmap.Reset();
        d2d_ctx->SetTarget(nullptr);

        ComPtr<IDXGISurface> surface;
        if (FAILED(swap_chain->GetBuffer(0, IID_PPV_ARGS(&surface)))) return false;

        D2D1_BITMAP_PROPERTIES1 props = D2D1::BitmapProperties1(
            D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f * dpi_scale,
            96.0f * dpi_scale
        );
        if (FAILED(d2d_ctx->CreateBitmapFromDxgiSurface(surface.Get(), &props, &target_bitmap))) {
            return false;
        }
        d2d_ctx->SetTarget(target_bitmap.Get());
        d2d_ctx->SetDpi(96.0f * dpi_scale, 96.0f * dpi_scale);
        return true;
    }

    void release_device_resources() {
        album_bitmap.Reset();
        target_bitmap.Reset();
        noise_brush.Reset();
        solid_brush.Reset();
        if (d2d_ctx) d2d_ctx->SetTarget(nullptr);
        dcomp_visual.Reset();
        dcomp_target.Reset();
        dcomp_device.Reset();
        swap_chain.Reset();
        d2d_ctx.Reset();
        d2d_device.Reset();
        dxgi_factory.Reset();
        dxgi_device.Reset();
        d3d_device.Reset();
    }

    ComPtr<ID2D1PathGeometry> build_notch_geometry(float cx, float w, float h, float corner_r, float ear_r) {
        ComPtr<ID2D1PathGeometry> geom;
        if (!d2d_factory || w < 2.0f || h < 0.75f) return geom;
        if (FAILED(d2d_factory->CreatePathGeometry(&geom))) return geom;

        float half_w = w * 0.5f;
        float left = cx - half_w;
        float right = cx + half_w;

        // Exact spec: concave ears flare smoothly into top bezel via quadratic Bezier:
        // ear = min(16px, h * 0.5)
        float er = std::clamp(ear_r, 0.0f, std::min(16.0f, h * 0.5f));
        float cr = std::clamp(corner_r, 0.5f, std::min({ half_w * 0.5f, h - er * 0.5f, h * 0.5f }));
        cr = std::max(0.5f, std::min(cr, h));
        float k = 0.55228475f;

        ComPtr<ID2D1GeometrySink> sink;
        if (FAILED(geom->Open(&sink))) return nullptr;

        // Start at top-left outer ear tip (flush at y = 0)
        sink->BeginFigure(D2D1::Point2F(left - er, 0.0f), D2D1_FIGURE_BEGIN_FILLED);

        // Concave left ear: quadratic Bezier flaring smoothly from top bezel into left wall
        if (er > 0.25f) {
            sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(
                D2D1::Point2F(left, 0.0f),
                D2D1::Point2F(left, er)
            ));
        }

        // Left vertical wall down to bottom-left corner start
        float side_bot = std::max(er, h - cr);
        sink->AddLine(D2D1::Point2F(left, side_bot));

        // Bottom-left smooth rounded corner
        sink->AddBezier(D2D1::BezierSegment(
            D2D1::Point2F(left, side_bot + cr * k),
            D2D1::Point2F(left + cr * (1.0f - k), h),
            D2D1::Point2F(left + cr, h)
        ));

        // Flat bottom edge
        sink->AddLine(D2D1::Point2F(right - cr, h));

        // Bottom-right smooth rounded corner
        sink->AddBezier(D2D1::BezierSegment(
            D2D1::Point2F(right - cr * (1.0f - k), h),
            D2D1::Point2F(right, side_bot + cr * k),
            D2D1::Point2F(right, side_bot)
        ));

        // Right vertical wall up to right ear base
        sink->AddLine(D2D1::Point2F(right, er));

        // Concave right ear: quadratic Bezier flaring smoothly back into top bezel
        if (er > 0.25f) {
            sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(
                D2D1::Point2F(right, 0.0f),
                D2D1::Point2F(right + er, 0.0f)
            ));
        }

        sink->EndFigure(D2D1_FIGURE_END_CLOSED);
        sink->Close();
        return geom;
    }

    IDWriteTextFormat* get_text_format(float font_size, int32_t weight, int32_t align_h, int32_t align_v, int32_t display_font) {
        TextFormatKey key{
            static_cast<uint32_t>(std::lround(font_size * 10.0f)),
            weight,
            align_h,
            align_v,
            display_font
        };
        auto it = format_cache.find(key);
        if (it != format_cache.end()) {
            return it->second.Get();
        }

        DWRITE_FONT_WEIGHT dw_weight = DWRITE_FONT_WEIGHT_REGULAR;
        if (weight >= 700) dw_weight = DWRITE_FONT_WEIGHT_BOLD;
        else if (weight >= 600) dw_weight = DWRITE_FONT_WEIGHT_SEMI_BOLD;
        else if (weight >= 500) dw_weight = DWRITE_FONT_WEIGHT_MEDIUM;

        const bool want_disp = (display_font & 1) != 0;
        const bool want_wrap = (display_font & 4) != 0;
        const wchar_t* fam = want_disp ? display_family.c_str() : text_family.c_str();
        IDWriteFontCollection* col = (want_disp ? use_custom_display : use_custom_text)
            ? custom_fonts.Get()
            : nullptr;

        ComPtr<IDWriteTextFormat> fmt;
        if (FAILED(dwrite_factory->CreateTextFormat(
            fam, col, dw_weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            font_size, L"en-us", &fmt
        ))) {
            return nullptr;
        }

        fmt->SetTextAlignment(
            align_h == 1 ? DWRITE_TEXT_ALIGNMENT_CENTER :
            align_h == 2 ? DWRITE_TEXT_ALIGNMENT_TRAILING :
                           DWRITE_TEXT_ALIGNMENT_LEADING
        );
        fmt->SetParagraphAlignment(
            align_v == 1 ? DWRITE_PARAGRAPH_ALIGNMENT_CENTER :
            align_v == 2 ? DWRITE_PARAGRAPH_ALIGNMENT_FAR :
                           DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        );
        if (want_wrap) {
            fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        } else {
            fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            ComPtr<IDWriteInlineObject> ellipsis;
            if (SUCCEEDED(dwrite_factory->CreateEllipsisTrimmingSign(fmt.Get(), &ellipsis))) {
                DWRITE_TRIMMING trim = { DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0 };
                fmt->SetTrimming(&trim, ellipsis.Get());
            }
        }

        IDWriteTextFormat* raw = fmt.Get();
        format_cache.emplace(key, std::move(fmt));
        return raw;
    }

    bool decode_album_bitmap(const uint8_t* bytes, uint32_t len) {
        album_bitmap.Reset();
        if (!bytes || len == 0 || !wic_factory || !d2d_ctx) return false;

        ComPtr<IWICStream> stream;
        if (FAILED(wic_factory->CreateStream(&stream))) return false;
        if (FAILED(stream->InitializeFromMemory(const_cast<BYTE*>(bytes), len))) return false;

        ComPtr<IWICBitmapDecoder> decoder;
        if (FAILED(wic_factory->CreateDecoderFromStream(
            stream.Get(), nullptr, WICDecodeMetadataCacheOnLoad, &decoder
        ))) return false;

        ComPtr<IWICBitmapFrameDecode> frame;
        if (FAILED(decoder->GetFrame(0, &frame))) return false;

        ComPtr<IWICFormatConverter> converter;
        if (FAILED(wic_factory->CreateFormatConverter(&converter))) return false;
        if (FAILED(converter->Initialize(
            frame.Get(), GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone, nullptr, 0.0, WICBitmapPaletteTypeCustom
        ))) return false;

        D2D1_BITMAP_PROPERTIES1 props = D2D1::BitmapProperties1(
            D2D1_BITMAP_OPTIONS_NONE,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED)
        );
        if (FAILED(d2d_ctx->CreateBitmapFromWicBitmap(converter.Get(), &props, &album_bitmap))) {
            return false;
        }

        // Extract the 2 MAIN, BIGGEST dominant colors by pixel area from decoded album art!
        UINT bw = 0, bh = 0;
        if (SUCCEEDED(converter->GetSize(&bw, &bh)) && bw > 0 && bh > 0) {
            // Downscale via WIC scaler to 32x32 (1024 samples) for crisp area-accurate clustering (<0.15ms)
            constexpr UINT S = 32;
            ComPtr<IWICBitmapScaler> scaler;
            if (SUCCEEDED(wic_factory->CreateBitmapScaler(&scaler)) &&
                SUCCEEDED(scaler->Initialize(converter.Get(), S, S, WICBitmapInterpolationModeFant))) {
                std::vector<uint8_t> px(S * S * 4, 0);
                if (SUCCEEDED(scaler->CopyPixels(nullptr, S * 4, static_cast<UINT>(px.size()), px.data()))) {
                    // 6x6x6 RGB quantized color cube (216 buckets) — captures exact dominant areas
                    struct Bin { float r = 0, g = 0, b = 0, sat_sum = 0; int count = 0; };
                    Bin cube[216];
                    for (size_t i = 0; i < px.size(); i += 4) {
                        float b = px[i] / 255.0f;
                        float g = px[i + 1] / 255.0f;
                        float r = px[i + 2] / 255.0f;
                        float mx = std::max({ r, g, b });
                        float mn = std::min({ r, g, b });
                        if (mx < 0.13f) continue; // skip near-black OLED background pixels
                        float sat = (mx > 0.001f) ? (mx - mn) / mx : 0.0f;
                        int ri = std::clamp(static_cast<int>(r * 5.999f), 0, 5);
                        int gi = std::clamp(static_cast<int>(g * 5.999f), 0, 5);
                        int bi = std::clamp(static_cast<int>(b * 5.999f), 0, 5);
                        int idx = ri * 36 + gi * 6 + bi;
                        cube[idx].r += r;
                        cube[idx].g += g;
                        cube[idx].b += b;
                        cube[idx].sat_sum += sat;
                        cube[idx].count++;
                    }

                    struct Candidate { float r, g, b, score; int count; };
                    std::vector<Candidate> cands;
                    cands.reserve(64);
                    for (int i = 0; i < 216; ++i) {
                        if (cube[i].count < 6) continue; // ignore tiny noise specks
                        float cnt = static_cast<float>(cube[i].count);
                        float r = cube[i].r / cnt;
                        float g = cube[i].g / cnt;
                        float b = cube[i].b / cnt;
                        float avg_sat = cube[i].sat_sum / cnt;
                        float luma = 0.299f * r + 0.587f * g + 0.114f * b;
                        // Prioritize BIGGEST pixel area first, with chromatic lift so main colors beat dull grey
                        float chroma_mul = (avg_sat >= 0.22f)
                            ? (1.0f + avg_sat * 1.65f)
                            : (luma > 0.55f ? 0.52f : 0.22f);
                        float score = cnt * chroma_mul;
                        cands.push_back({ r, g, b, score, cube[i].count });
                    }
                    std::sort(cands.begin(), cands.end(), [](const Candidate& a, const Candidate& b) {
                        return a.score > b.score;
                    });

                    auto to_oled_rgba = [](float r, float g, float b) -> uint32_t {
                        // Preserve true hue! Only gently lift overly dark dominant colors so they read on OLED
                        float mx = std::max({ r, g, b, 0.001f });
                        float gain = (mx < 0.68f) ? (0.76f / mx) : 1.0f;
                        uint32_t R = static_cast<uint32_t>(std::clamp(r * gain * 255.0f, 0.0f, 255.0f));
                        uint32_t G = static_cast<uint32_t>(std::clamp(g * gain * 255.0f, 0.0f, 255.0f));
                        uint32_t B = static_cast<uint32_t>(std::clamp(b * gain * 255.0f, 0.0f, 255.0f));
                        return (R << 24) | (G << 16) | (B << 8) | 0xFFu;
                    };

                    if (!cands.empty()) {
                        const auto& c1 = cands[0];
                        album_color_primary = to_oled_rgba(c1.r, c1.g, c1.b);

                        // Pick the 2nd BIGGEST distinct color with meaningful area (perceptual distance >= 0.28)
                        const Candidate* best2 = nullptr;
                        for (size_t i = 1; i < cands.size(); ++i) {
                            const auto& c = cands[i];
                            if (c.count < 12) continue;
                            float dr = c.r - c1.r;
                            float dg = c.g - c1.g;
                            float db = c.b - c1.b;
                            float dist = std::sqrt(dr * dr + dg * dg + db * db);
                            if (dist >= 0.28f) {
                                best2 = &c;
                                break;
                            }
                        }
                        if (best2) {
                            album_color_secondary = to_oled_rgba(best2->r, best2->g, best2->b);
                        } else {
                            // Monochrome cover: derive a clean lighter highlight of Color 1 (never random blue!)
                            float lr = std::min(1.0f, c1.r + (1.0f - c1.r) * 0.42f);
                            float lg = std::min(1.0f, c1.g + (1.0f - c1.g) * 0.42f);
                            float lb = std::min(1.0f, c1.b + (1.0f - c1.b) * 0.42f);
                            album_color_secondary = to_oled_rgba(lr, lg, lb);
                        }
                        has_album_palette = true;
                    } else {
                        has_album_palette = false;
                    }
                }
            }
        }
        return true;
    }
};

extern "C" {

JarvisGpuRenderer* jgpu_create(void* hwnd, uint32_t width_dip, uint32_t height_dip, float dpi_scale) {
    auto* ctx = new JarvisGpuRenderer();
    ctx->hwnd = reinterpret_cast<HWND>(hwnd);
    ctx->width_dip = width_dip;
    ctx->height_dip = height_dip;
    ctx->dpi_scale = std::max(1.0f, dpi_scale);

    if (!ctx->init_factories() || !ctx->create_device_resources()) {
        jgpu_destroy(ctx);
        return nullptr;
    }
    return ctx;
}

int32_t jgpu_register_drop_target(
    JarvisGpuRenderer* ctx,
    JgpuDragHoverCb on_hover,
    JgpuDropFileCb on_drop_file
) {
    if (!ctx || !ctx->hwnd) return 0;
    if (ctx->drop_registered) {
        RevokeDragDrop(ctx->hwnd);
        ctx->drop_registered = false;
    }
    auto* dt = new JarvisDropTarget(on_hover, on_drop_file);
    HRESULT hr = RegisterDragDrop(ctx->hwnd, dt);
    dt->Release();
    if (SUCCEEDED(hr)) {
        ctx->drop_registered = true;
        return 1;
    }
    return 0;
}

void jgpu_destroy(JarvisGpuRenderer* ctx) {
    if (!ctx) return;
    if (ctx->drop_registered && ctx->hwnd) {
        RevokeDragDrop(ctx->hwnd);
        ctx->drop_registered = false;
    }
    ctx->layout_cache.clear();
    ctx->format_cache.clear();
    ctx->release_device_resources();
    ctx->round_stroke.Reset();
    ctx->tnum_typography.Reset();
    ctx->custom_fonts.Reset();
    ctx->wic_factory.Reset();
    ctx->dwrite_factory.Reset();
    ctx->d2d_factory.Reset();
    if (ctx->ole_inited) {
        OleUninitialize();
    }
    delete ctx;
}

int32_t jgpu_load_fonts_dir(JarvisGpuRenderer* ctx, const uint16_t* dir_utf16, uint32_t len) {
    if (!ctx || !dir_utf16 || len == 0) return 0;
    std::wstring dir(reinterpret_cast<const wchar_t*>(dir_utf16), len);
    return ctx->load_bundled_fonts(dir);
}

int32_t jgpu_resize(JarvisGpuRenderer* ctx, uint32_t width_dip, uint32_t height_dip, float dpi_scale) {
    if (!ctx || !ctx->swap_chain) return 0;
    ctx->width_dip = width_dip;
    ctx->height_dip = height_dip;
    ctx->dpi_scale = std::max(1.0f, dpi_scale);

    ctx->target_bitmap.Reset();
    ctx->d2d_ctx->SetTarget(nullptr);
    // Clear cached DirectWrite formats & layouts so text re-rasterizes cleanly at the new monitor DPI
    ctx->layout_cache.clear();
    ctx->format_cache.clear();

    uint32_t px_w = std::max<uint32_t>(16, static_cast<uint32_t>(std::lround(width_dip * ctx->dpi_scale)));
    uint32_t px_h = std::max<uint32_t>(16, static_cast<uint32_t>(std::lround(height_dip * ctx->dpi_scale)));

    HRESULT hr = ctx->swap_chain->ResizeBuffers(2, px_w, px_h, DXGI_FORMAT_B8G8R8A8_UNORM, 0);
    if (FAILED(hr)) {
        return ctx->create_device_resources() ? 1 : 0;
    }
    if (!ctx->bind_swap_chain_bitmap()) {
        return 0;
    }
    if (ctx->dcomp_device) {
        ctx->dcomp_device->Commit();
    }
    return 1;
}

int32_t jgpu_begin_frame(JarvisGpuRenderer* ctx) {
    if (!ctx || !ctx->d2d_ctx) return 0;
    ctx->xf_stack.clear();
    ctx->d2d_ctx->BeginDraw();
    ctx->d2d_ctx->SetTransform(D2D1::Matrix3x2F::Identity());
    ctx->d2d_ctx->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
    ctx->in_frame = true;
    return 1;
}

int32_t jgpu_end_frame(JarvisGpuRenderer* ctx, int32_t vsync) {
    if (!ctx || !ctx->in_frame) return 0;
    ctx->in_frame = false;

    HRESULT hr = ctx->d2d_ctx->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET) {
        ctx->create_device_resources();
        return 0;
    }
    if (FAILED(hr)) return 0;

    HRESULT phr = ctx->swap_chain->Present(vsync ? 1 : 0, 0);
    if (phr == DXGI_ERROR_DEVICE_REMOVED || phr == DXGI_ERROR_DEVICE_RESET) {
        ctx->create_device_resources();
        return 0;
    }
    if (ctx->dcomp_device) {
        ctx->dcomp_device->Commit();
    }
    return 1;
}

void jgpu_set_improved_glass(JarvisGpuRenderer* ctx, int32_t enabled) {
    if (!ctx) return;
    ctx->improved_glass = (enabled != 0);
}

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
) {
    if (!ctx || !ctx->in_frame || w < 2.0f || h < 0.75f) return;

    auto geom = ctx->build_notch_geometry(cx, w, h, corner_r, ear_r);
    if (!geom) return;

    // 1. Obsidian base fill (with optional Workstream A4 vertical glass gradient + micro-grain)
    D2D1_COLOR_F fc = unpack_rgba(fill_rgba);
    if (ctx->improved_glass && h >= 12.0f) {
        D2D1_COLOR_F top_c = D2D1::ColorF(
            std::min(1.0f, fc.r + 0.032f),
            std::min(1.0f, fc.g + 0.034f),
            std::min(1.0f, fc.b + 0.042f),
            fc.a
        );
        D2D1_COLOR_F mid_c = fc;
        D2D1_COLOR_F bot_c = D2D1::ColorF(
            std::max(0.0f, fc.r * 0.78f),
            std::max(0.0f, fc.g * 0.78f),
            std::max(0.0f, fc.b * 0.82f),
            std::min(1.0f, fc.a + 0.03f)
        );
        D2D1_GRADIENT_STOP gstops[3] = {
            { 0.0f, top_c },
            { 0.42f, mid_c },
            { 1.0f, bot_c }
        };
        ComPtr<ID2D1GradientStopCollection> gsc;
        ComPtr<ID2D1LinearGradientBrush> lg;
        if (SUCCEEDED(ctx->d2d_ctx->CreateGradientStopCollection(gstops, 3, &gsc)) &&
            SUCCEEDED(ctx->d2d_ctx->CreateLinearGradientBrush(
                D2D1::LinearGradientBrushProperties(D2D1::Point2F(cx, 0.0f), D2D1::Point2F(cx, h)),
                gsc.Get(),
                &lg
            ))) {
            ctx->d2d_ctx->FillGeometry(geom.Get(), lg.Get());
        } else {
            ctx->solid_brush->SetColor(fc);
            ctx->d2d_ctx->FillGeometry(geom.Get(), ctx->solid_brush.Get());
        }
        if (ctx->noise_brush) {
            ctx->d2d_ctx->FillGeometry(geom.Get(), ctx->noise_brush.Get());
        }
    } else {
        ctx->solid_brush->SetColor(fc);
        ctx->d2d_ctx->FillGeometry(geom.Get(), ctx->solid_brush.Get());
    }

    // 2. Subtle ambient album-art or orb color diffusion clipped inside silhouette
    if (tint_strength > 0.005f && (tint_rgba & 0xFF) > 0 && h >= 20.0f) {
        D2D1_COLOR_F gc = unpack_rgba(tint_rgba);
        float a0 = std::min(0.28f, gc.a * tint_strength);
        D2D1_GRADIENT_STOP stops[2] = {
            { 0.0f, D2D1::ColorF(gc.r, gc.g, gc.b, a0) },
            { 1.0f, D2D1::ColorF(gc.r, gc.g, gc.b, 0.0f) }
        };
        ComPtr<ID2D1GradientStopCollection> gsc;
        if (SUCCEEDED(ctx->d2d_ctx->CreateGradientStopCollection(stops, 2, &gsc))) {
            ComPtr<ID2D1RadialGradientBrush> rad;
            D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES rp = D2D1::RadialGradientBrushProperties(
                D2D1::Point2F(cx + w * 0.20f, h * 0.48f),
                D2D1::Point2F(0.0f, 0.0f),
                std::max(w * 0.52f, 90.0f),
                std::max(h * 0.95f, 44.0f)
            );
            if (SUCCEEDED(ctx->d2d_ctx->CreateRadialGradientBrush(rp, gsc.Get(), &rad))) {
                ctx->d2d_ctx->FillGeometry(geom.Get(), rad.Get());
            }
        }
    }

    // 3. Crisp 1px DIP inner hairline rim clipped strictly inside silhouette
    if ((rim_rgba & 0xFF) > 0 && h >= 8.0f) {
        D2D1_LAYER_PARAMETERS1 lp1 = D2D1::LayerParameters1(
            D2D1::InfiniteRect(), geom.Get(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
        );
        ctx->d2d_ctx->PushLayer(lp1, nullptr);
        if (ctx->improved_glass) {
            // Top-lit inner glass rim: ~9% white along top/ear shoulders tapering cleanly to ~4% at bottom
            D2D1_COLOR_F rc = unpack_rgba(rim_rgba);
            float top_a = std::clamp(std::max(rc.a, 0.095f), 0.06f, 0.16f);
            float bot_a = std::clamp(rc.a * 0.45f, 0.03f, 0.08f);
            D2D1_GRADIENT_STOP rstops[2] = {
                { 0.0f, D2D1::ColorF(1.0f, 1.0f, 1.0f, top_a) },
                { 1.0f, D2D1::ColorF(1.0f, 1.0f, 1.0f, bot_a) }
            };
            ComPtr<ID2D1GradientStopCollection> rgsc;
            ComPtr<ID2D1LinearGradientBrush> rlg;
            if (SUCCEEDED(ctx->d2d_ctx->CreateGradientStopCollection(rstops, 2, &rgsc)) &&
                SUCCEEDED(ctx->d2d_ctx->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(D2D1::Point2F(cx, 0.0f), D2D1::Point2F(cx, h)),
                    rgsc.Get(),
                    &rlg
                ))) {
                ctx->d2d_ctx->DrawGeometry(geom.Get(), rlg.Get(), 2.0f);
            } else {
                ctx->solid_brush->SetColor(rc);
                ctx->d2d_ctx->DrawGeometry(geom.Get(), ctx->solid_brush.Get(), 2.0f);
            }
        } else {
            ctx->solid_brush->SetColor(unpack_rgba(rim_rgba));
            ctx->d2d_ctx->DrawGeometry(geom.Get(), ctx->solid_brush.Get(), 2.0f);
        }
        ctx->solid_brush->SetColor(fc);
        ctx->d2d_ctx->FillRectangle(
            D2D1::RectF(cx - w * 0.5f - ear_r - 2.0f, 0.0f, cx + w * 0.5f + ear_r + 2.0f, 1.25f),
            ctx->solid_brush.Get()
        );
        ctx->d2d_ctx->PopLayer();
    }
}

void jgpu_push_notch_clip(JarvisGpuRenderer* ctx, float cx, float w, float h, float corner_r, float ear_r) {
    if (!ctx || !ctx->in_frame) return;
    auto geom = ctx->build_notch_geometry(cx, w, h, corner_r, ear_r);
    D2D1_LAYER_PARAMETERS1 lp = D2D1::LayerParameters1(
        D2D1::RectF(cx - w * 0.5f - ear_r, 0.0f, cx + w * 0.5f + ear_r, h),
        geom.Get(),
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
    );
    ctx->d2d_ctx->PushLayer(lp, nullptr);
}

void jgpu_push_rounded_clip(JarvisGpuRenderer* ctx, float x, float y, float w, float h, float r) {
    if (!ctx || !ctx->in_frame) return;
    ComPtr<ID2D1RoundedRectangleGeometry> rg;
    ctx->d2d_factory->CreateRoundedRectangleGeometry(
        D2D1::RoundedRect(D2D1::RectF(x, y, x + w, y + h), r, r),
        &rg
    );
    D2D1_LAYER_PARAMETERS1 lp = D2D1::LayerParameters1(
        D2D1::RectF(x, y, x + w, y + h),
        rg.Get(),
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
    );
    ctx->d2d_ctx->PushLayer(lp, nullptr);
}

void jgpu_pop_clip(JarvisGpuRenderer* ctx) {
    if (!ctx || !ctx->in_frame) return;
    ctx->d2d_ctx->PopLayer();
}

void jgpu_push_transform(
    JarvisGpuRenderer* ctx,
    float tx,
    float ty,
    float sx,
    float sy,
    float pivot_x,
    float pivot_y
) {
    if (!ctx || !ctx->in_frame) return;
    D2D1_MATRIX_3X2_F prev;
    ctx->d2d_ctx->GetTransform(&prev);
    ctx->xf_stack.push_back(prev);
    D2D1_MATRIX_3X2_F local =
        D2D1::Matrix3x2F::Scale(sx, sy, D2D1::Point2F(pivot_x, pivot_y)) *
        D2D1::Matrix3x2F::Translation(tx, ty);
    ctx->d2d_ctx->SetTransform(local * prev);
}

void jgpu_pop_transform(JarvisGpuRenderer* ctx) {
    if (!ctx || !ctx->in_frame || ctx->xf_stack.empty()) return;
    D2D1_MATRIX_3X2_F prev = ctx->xf_stack.back();
    ctx->xf_stack.pop_back();
    ctx->d2d_ctx->SetTransform(prev);
}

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
) {
    if (!ctx || !ctx->in_frame || w <= 0.0f || h <= 0.0f) return;
    float rr = std::min({ r, w * 0.5f, h * 0.5f });
    D2D1_ROUNDED_RECT rect = D2D1::RoundedRect(D2D1::RectF(x, y, x + w, y + h), rr, rr);
    if ((fill_rgba & 0xFF) > 0) {
        ctx->solid_brush->SetColor(unpack_rgba(fill_rgba));
        ctx->d2d_ctx->FillRoundedRectangle(rect, ctx->solid_brush.Get());
    }
    if ((stroke_rgba & 0xFF) > 0 && stroke_w > 0.0f) {
        ctx->solid_brush->SetColor(unpack_rgba(stroke_rgba));
        // Inset stroke by half width for razor-sharp 1px hairline
        float half = stroke_w * 0.5f;
        D2D1_ROUNDED_RECT sr = D2D1::RoundedRect(
            D2D1::RectF(x + half, y + half, x + w - half, y + h - half),
            std::max(0.0f, rr - half), std::max(0.0f, rr - half)
        );
        ctx->d2d_ctx->DrawRoundedRectangle(sr, ctx->solid_brush.Get(), stroke_w);
    }
}

void jgpu_draw_elevated_card(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float r,
    uint32_t fill_rgba,
    uint32_t top_highlight_rgba
) {
    if (!ctx || !ctx->in_frame || w <= 0.0f || h <= 0.0f) return;
    float rr = std::min({ r, w * 0.5f, h * 0.5f });
    D2D1_ROUNDED_RECT rect = D2D1::RoundedRect(D2D1::RectF(x, y, x + w, y + h), rr, rr);
    if ((fill_rgba & 0xFF) > 0) {
        ctx->solid_brush->SetColor(unpack_rgba(fill_rgba));
        ctx->d2d_ctx->FillRoundedRectangle(rect, ctx->solid_brush.Get());
    }
    // Subtle Apple dark-glass top inner highlight that fades cleanly to 0 down the sides/bottom
    if ((top_highlight_rgba & 0xFF) > 0 && h >= 10.0f) {
        D2D1_COLOR_F hc = unpack_rgba(top_highlight_rgba);
        float fade_h = std::min(h * 0.45f, std::max(14.0f, rr + 2.0f));
        D2D1_GRADIENT_STOP stops[3] = {
            { 0.0f, D2D1::ColorF(hc.r, hc.g, hc.b, hc.a) },
            { 0.32f, D2D1::ColorF(hc.r, hc.g, hc.b, hc.a * 0.34f) },
            { 1.0f, D2D1::ColorF(hc.r, hc.g, hc.b, 0.0f) }
        };
        ComPtr<ID2D1GradientStopCollection> gsc;
        if (SUCCEEDED(ctx->d2d_ctx->CreateGradientStopCollection(stops, 3, &gsc))) {
            ComPtr<ID2D1LinearGradientBrush> lg;
            if (SUCCEEDED(ctx->d2d_ctx->CreateLinearGradientBrush(
                D2D1::LinearGradientBrushProperties(D2D1::Point2F(x, y), D2D1::Point2F(x, y + fade_h)),
                gsc.Get(),
                &lg
            ))) {
                D2D1_ROUNDED_RECT sr = D2D1::RoundedRect(
                    D2D1::RectF(x + 0.5f, y + 0.5f, x + w - 0.5f, y + h - 0.5f),
                    std::max(0.0f, rr - 0.5f), std::max(0.0f, rr - 0.5f)
                );
                ctx->d2d_ctx->DrawRoundedRectangle(sr, lg.Get(), 1.0f);
            }
        }
    }
}

void jgpu_draw_v_fade(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    uint32_t top_rgba,
    uint32_t bottom_rgba
) {
    if (!ctx || !ctx->in_frame || w <= 0.0f || h <= 0.0f) return;
    D2D1_GRADIENT_STOP stops[2] = {
        { 0.0f, unpack_rgba(top_rgba) },
        { 1.0f, unpack_rgba(bottom_rgba) }
    };
    ComPtr<ID2D1GradientStopCollection> gsc;
    if (FAILED(ctx->d2d_ctx->CreateGradientStopCollection(stops, 2, &gsc))) return;
    ComPtr<ID2D1LinearGradientBrush> lg;
    if (SUCCEEDED(ctx->d2d_ctx->CreateLinearGradientBrush(
        D2D1::LinearGradientBrushProperties(D2D1::Point2F(x, y), D2D1::Point2F(x, y + h)),
        gsc.Get(),
        &lg
    ))) {
        ctx->d2d_ctx->FillRectangle(D2D1::RectF(x, y, x + w, y + h), lg.Get());
    }
}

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
) {
    if (!ctx || !ctx->in_frame || w <= 0.0f || h <= 0.0f) return;
    float rr = std::min({ r, w * 0.5f, h * 0.5f });
    D2D1_ROUNDED_RECT rect = D2D1::RoundedRect(D2D1::RectF(x, y, x + w, y + h), rr, rr);
    if ((fill_rgba & 0xFF) > 0) {
        ctx->solid_brush->SetColor(unpack_rgba(fill_rgba));
        ctx->d2d_ctx->FillRoundedRectangle(rect, ctx->solid_brush.Get());
    }
    if ((stroke_rgba & 0xFF) > 0 && stroke_w > 0.0f) {
        ctx->solid_brush->SetColor(unpack_rgba(stroke_rgba));
        float half = stroke_w * 0.5f;
        D2D1_ROUNDED_RECT sr = D2D1::RoundedRect(
            D2D1::RectF(x + half, y + half, x + w - half, y + h - half),
            std::max(0.0f, rr - half), std::max(0.0f, rr - half)
        );
        ctx->d2d_ctx->DrawRoundedRectangle(sr, ctx->solid_brush.Get(), stroke_w, ctx->dashed_stroke.Get());
    }
}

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
) {
    if (!ctx || !ctx->in_frame || strength <= 0.005f || w < 24.0f || h < 18.0f) return;
    auto geom = ctx->build_notch_geometry(cx, w, h, corner_r, ear_r);
    if (!geom) return;

    D2D1_LAYER_PARAMETERS1 lp = D2D1::LayerParameters1(
        D2D1::RectF(cx - w * 0.5f - ear_r, 0.0f, cx + w * 0.5f + ear_r, h),
        geom.Get(),
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
    );
    ctx->d2d_ctx->PushLayer(lp, nullptr);

    auto draw_lobe = [&](float lx, float ly, float rx, float ry, uint32_t col, float peak) {
        D2D1_COLOR_F c = unpack_rgba(col);
        float a0 = std::clamp(peak * strength, 0.0f, 0.34f);
        D2D1_GRADIENT_STOP st[3] = {
            { 0.0f, D2D1::ColorF(c.r, c.g, c.b, a0) },
            { 0.52f, D2D1::ColorF(c.r, c.g, c.b, a0 * 0.32f) },
            { 1.0f, D2D1::ColorF(c.r, c.g, c.b, 0.0f) }
        };
        ComPtr<ID2D1GradientStopCollection> gsc;
        if (FAILED(ctx->d2d_ctx->CreateGradientStopCollection(st, 3, &gsc))) return;
        ComPtr<ID2D1RadialGradientBrush> br;
        D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES rp = D2D1::RadialGradientBrushProperties(
            D2D1::Point2F(lx, ly), D2D1::Point2F(0.0f, 0.0f), rx, ry
        );
        if (SUCCEEDED(ctx->d2d_ctx->CreateRadialGradientBrush(rp, gsc.Get(), &br))) {
            ctx->d2d_ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(lx, ly), rx, ry), br.Get());
        }
    };

    float drift1 = std::sin(time_sec * 0.55f) * 18.0f;
    float drift2 = std::cos(time_sec * 0.42f) * 16.0f;
    draw_lobe(cx - w * 0.24f + drift1, h * 0.28f, w * 0.42f, h * 0.68f, color_a, 0.22f);
    draw_lobe(cx + w * 0.24f + drift2, h * 0.52f, w * 0.44f, h * 0.72f, color_b, 0.20f);
    draw_lobe(cx + w * 0.05f - drift1 * 0.5f, h * 0.22f, w * 0.36f, h * 0.55f, color_a, 0.14f);

    ctx->d2d_ctx->PopLayer();
}

void jgpu_draw_circle(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float r,
    uint32_t fill_rgba,
    uint32_t stroke_rgba,
    float stroke_w
) {
    if (!ctx || !ctx->in_frame || r <= 0.0f) return;
    D2D1_ELLIPSE ell = D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r);
    if ((fill_rgba & 0xFF) > 0) {
        ctx->solid_brush->SetColor(unpack_rgba(fill_rgba));
        ctx->d2d_ctx->FillEllipse(ell, ctx->solid_brush.Get());
    }
    if ((stroke_rgba & 0xFF) > 0 && stroke_w > 0.0f) {
        ctx->solid_brush->SetColor(unpack_rgba(stroke_rgba));
        ctx->d2d_ctx->DrawEllipse(ell, ctx->solid_brush.Get(), stroke_w);
    }
}

void jgpu_draw_ring(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float r,
    float thickness,
    float pct,
    uint32_t track_rgba,
    uint32_t fill_rgba
) {
    if (!ctx || !ctx->in_frame || r <= 1.0f || thickness <= 0.2f) return;

    // 1. Background ring track
    if ((track_rgba & 0xFF) > 0) {
        ctx->solid_brush->SetColor(unpack_rgba(track_rgba));
        ctx->d2d_ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), ctx->solid_brush.Get(), thickness);
    }

    // 2. Active clockwise arc starting at 12 o'clock (-PI/2)
    float p = std::clamp(pct, 0.0f, 1.0f);
    if (p <= 0.002f || (fill_rgba & 0xFF) == 0) return;

    ctx->solid_brush->SetColor(unpack_rgba(fill_rgba));
    if (p >= 0.998f) {
        ctx->d2d_ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), ctx->solid_brush.Get(), thickness);
        return;
    }

    float start_ang = -PI_F * 0.5f;
    float sweep = p * 2.0f * PI_F;
    float end_ang = start_ang + sweep;

    D2D1_POINT_2F start_pt = D2D1::Point2F(cx + r * std::cos(start_ang), cy + r * std::sin(start_ang));
    D2D1_POINT_2F end_pt = D2D1::Point2F(cx + r * std::cos(end_ang), cy + r * std::sin(end_ang));

    ComPtr<ID2D1PathGeometry> arc;
    if (FAILED(ctx->d2d_factory->CreatePathGeometry(&arc))) return;
    ComPtr<ID2D1GeometrySink> sink;
    if (FAILED(arc->Open(&sink))) return;

    sink->BeginFigure(start_pt, D2D1_FIGURE_BEGIN_HOLLOW);
    sink->AddArc(D2D1::ArcSegment(
        end_pt,
        D2D1::SizeF(r, r),
        0.0f,
        D2D1_SWEEP_DIRECTION_CLOCKWISE,
        (sweep > PI_F) ? D2D1_ARC_SIZE_LARGE : D2D1_ARC_SIZE_SMALL
    ));
    sink->EndFigure(D2D1_FIGURE_END_OPEN);
    sink->Close();

    ctx->d2d_ctx->DrawGeometry(arc.Get(), ctx->solid_brush.Get(), thickness, ctx->round_stroke.Get());
}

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
) {
    if (!ctx || !ctx->in_frame || w <= 0.0f || h <= 0.0f) return;
    float p = std::clamp(pct, 0.0f, 1.0f);
    float r = vertical ? (w * 0.5f) : (h * 0.5f);

    jgpu_draw_rounded_rect(ctx, x, y, w, h, r, track_rgba, 0, 0.0f);

    if (p > 0.002f) {
        jgpu_push_rounded_clip(ctx, x, y, w, h, r);
        ctx->solid_brush->SetColor(unpack_rgba(fill_rgba));
        if (vertical) {
            float fh = h * p;
            ctx->d2d_ctx->FillRectangle(D2D1::RectF(x, y + (h - fh), x + w, y + h), ctx->solid_brush.Get());
        } else {
            float fw = std::max(r * 1.4f, w * p);
            ctx->d2d_ctx->FillRoundedRectangle(
                D2D1::RoundedRect(D2D1::RectF(x, y, x + fw, y + h), r, r),
                ctx->solid_brush.Get()
            );
        }
        jgpu_pop_clip(ctx);
    }
}

void jgpu_draw_line(
    JarvisGpuRenderer* ctx,
    float x1,
    float y1,
    float x2,
    float y2,
    float thickness,
    uint32_t rgba
) {
    if (!ctx || !ctx->in_frame || (rgba & 0xFF) == 0) return;
    ctx->solid_brush->SetColor(unpack_rgba(rgba));
    ctx->d2d_ctx->DrawLine(
        D2D1::Point2F(x1, y1),
        D2D1::Point2F(x2, y2),
        ctx->solid_brush.Get(),
        thickness,
        ctx->round_stroke.Get()
    );
}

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
) {
    if (!ctx || !ctx->in_frame || !norm_pts || count < 2 || w <= 4.0f || h <= 4.0f || alpha <= 0.01f) return;

    std::vector<D2D1_POINT_2F> pts(count);
    for (uint32_t i = 0; i < count; ++i) {
        float t = static_cast<float>(i) / static_cast<float>(count - 1);
        float v = std::clamp(norm_pts[i], 0.0f, 1.0f);
        pts[i] = D2D1::Point2F(x + t * w, y + (1.0f - v) * h);
    }

    // Build smooth cubic Bezier curve + closed area fill geometry
    ComPtr<ID2D1PathGeometry> line_geom;
    ComPtr<ID2D1PathGeometry> fill_geom;
    if (FAILED(ctx->d2d_factory->CreatePathGeometry(&line_geom))) return;
    if (FAILED(ctx->d2d_factory->CreatePathGeometry(&fill_geom))) return;

    ComPtr<ID2D1GeometrySink> ls, fs;
    if (FAILED(line_geom->Open(&ls)) || FAILED(fill_geom->Open(&fs))) return;

    ls->BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
    fs->BeginFigure(D2D1::Point2F(pts[0].x, y + h), D2D1_FIGURE_BEGIN_FILLED);
    fs->AddLine(pts[0]);

    for (uint32_t i = 0; i + 1 < count; ++i) {
        D2D1_POINT_2F p0 = pts[i];
        D2D1_POINT_2F p1 = pts[i + 1];
        float mid_x = (p0.x + p1.x) * 0.5f;
        D2D1_BEZIER_SEGMENT seg = D2D1::BezierSegment(
            D2D1::Point2F(mid_x, p0.y),
            D2D1::Point2F(mid_x, p1.y),
            p1
        );
        ls->AddBezier(seg);
        fs->AddBezier(seg);
    }
    ls->EndFigure(D2D1_FIGURE_END_OPEN);
    ls->Close();

    fs->AddLine(D2D1::Point2F(pts[count - 1].x, y + h));
    fs->EndFigure(D2D1_FIGURE_END_CLOSED);
    fs->Close();

    // Vertical soft gradient under the curve
    D2D1_COLOR_F fc = unpack_rgba(fill_rgba);
    D2D1_GRADIENT_STOP stops[2] = {
        { 0.0f, D2D1::ColorF(fc.r, fc.g, fc.b, fc.a * alpha * 0.34f) },
        { 1.0f, D2D1::ColorF(fc.r, fc.g, fc.b, 0.0f) }
    };
    ComPtr<ID2D1GradientStopCollection> gsc;
    if (SUCCEEDED(ctx->d2d_ctx->CreateGradientStopCollection(stops, 2, &gsc))) {
        ComPtr<ID2D1LinearGradientBrush> lg;
        if (SUCCEEDED(ctx->d2d_ctx->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(D2D1::Point2F(x, y), D2D1::Point2F(x, y + h)),
            gsc.Get(),
            &lg
        ))) {
            ctx->d2d_ctx->FillGeometry(fill_geom.Get(), lg.Get());
        }
    }

    D2D1_COLOR_F lc = unpack_rgba(line_rgba);
    ctx->solid_brush->SetColor(D2D1::ColorF(lc.r, lc.g, lc.b, lc.a * alpha));
    ctx->d2d_ctx->DrawGeometry(line_geom.Get(), ctx->solid_brush.Get(), 2.2f, ctx->round_stroke.Get());

    // Glowing "Now" dot on point 0
    jgpu_draw_circle(ctx, pts[0].x, pts[0].y, 4.2f, (line_rgba & 0xFFFFFF00u) | static_cast<uint32_t>(alpha * 90.0f), 0, 0.0f);
    jgpu_draw_circle(ctx, pts[0].x, pts[0].y, 2.6f, (0xFFFFFF00u) | static_cast<uint32_t>(alpha * 255.0f), line_rgba, 1.3f);
}

void jgpu_draw_qr_matrix(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float size,
    const uint8_t* modules,
    uint32_t dim,
    float alpha
) {
    if (!ctx || !ctx->in_frame || !modules || dim == 0 || size < 16.0f || alpha <= 0.01f) return;
    uint32_t white = 0xFFFFFF00u | static_cast<uint32_t>(std::clamp(alpha, 0.0f, 1.0f) * 255.0f);
    uint32_t dark = 0x0B0B0D00u | static_cast<uint32_t>(std::clamp(alpha, 0.0f, 1.0f) * 255.0f);
    jgpu_draw_rounded_rect(ctx, x, y, size, size, 10.0f, white, 0, 0.0f);

    float pad = std::max(6.0f, size * 0.075f);
    float inner = size - pad * 2.0f;
    float cell = inner / static_cast<float>(dim);
    ctx->solid_brush->SetColor(unpack_rgba(dark));

    for (uint32_t r = 0; r < dim; ++r) {
        for (uint32_t c = 0; c < dim; ++c) {
            if (modules[r * dim + c]) {
                float px = x + pad + c * cell;
                float py = y + pad + r * cell;
                ctx->d2d_ctx->FillRectangle(
                    D2D1::RectF(px, py, px + cell + 0.15f, py + cell + 0.15f),
                    ctx->solid_brush.Get()
                );
            }
        }
    }
}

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
) {
    if (!ctx || !ctx->in_frame || !utf16 || len == 0 || (rgba & 0xFF) == 0 || w <= 1.0f || h <= 1.0f) return;
    IDWriteTextFormat* fmt = ctx->get_text_format(font_size, weight, align_h, align_v, display_font);
    if (!fmt) return;

    ctx->solid_brush->SetColor(unpack_rgba(rgba));

    // Workstream A2: Reuse cached IDWriteTextLayout across frames & morph transitions (bounded 256-entry LRU)
    if (len <= 256) {
        TextLayoutKey key;
        key.text.assign(reinterpret_cast<const wchar_t*>(utf16), len);
        key.w_half = static_cast<uint32_t>(std::max(1.0f, std::round(w * 2.0f)));
        key.h_half = static_cast<uint32_t>(std::max(1.0f, std::round(h * 2.0f)));
        key.size_tenths = static_cast<uint32_t>(std::max(1.0f, std::round(font_size * 10.0f)));
        key.weight = weight;
        key.align_h = align_h;
        key.align_v = align_v;
        key.display_font = display_font;
        key.tabular_nums = tabular_nums;
        key.tracking_milli = static_cast<int32_t>(std::round(tracking_em * 1000.0f));

        ctx->layout_clock++;
        auto it = ctx->layout_cache.find(key);
        IDWriteTextLayout* cached = nullptr;
        if (it != ctx->layout_cache.end()) {
            it->second.last_used = ctx->layout_clock;
            cached = it->second.layout.Get();
        } else {
            if (ctx->layout_cache.size() >= 256) {
                auto oldest = ctx->layout_cache.begin();
                for (auto cur = ctx->layout_cache.begin(); cur != ctx->layout_cache.end(); ++cur) {
                    if (cur->second.last_used < oldest->second.last_used) {
                        oldest = cur;
                    }
                }
                ctx->layout_cache.erase(oldest);
            }
            ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(ctx->dwrite_factory->CreateTextLayout(
                reinterpret_cast<const WCHAR*>(utf16), len, fmt, w, h, &layout
            ))) {
                DWRITE_TEXT_RANGE range = { 0, len };
                if (tabular_nums && ctx->tnum_typography) {
                    layout->SetTypography(ctx->tnum_typography.Get(), range);
                }
                if (std::abs(tracking_em) > 0.001f) {
                    ComPtr<IDWriteTextLayout1> layout1;
                    if (SUCCEEDED(layout.As(&layout1))) {
                        float track_dip = font_size * tracking_em;
                        layout1->SetCharacterSpacing(0.0f, track_dip, 0.0f, range);
                    }
                }
                cached = layout.Get();
                ctx->layout_cache.emplace(std::move(key), TextLayoutEntry{ std::move(layout), ctx->layout_clock });
            }
        }
        if (cached) {
            ctx->d2d_ctx->DrawTextLayout(
                D2D1::Point2F(x, y),
                cached,
                ctx->solid_brush.Get(),
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
            );
            return;
        }
    }

    // Fallback for very long multi-paragraph strings (>256 chars)
    if (tabular_nums || std::abs(tracking_em) > 0.001f) {
        ComPtr<IDWriteTextLayout> layout;
        if (SUCCEEDED(ctx->dwrite_factory->CreateTextLayout(
            reinterpret_cast<const WCHAR*>(utf16), len, fmt, w, h, &layout
        ))) {
            DWRITE_TEXT_RANGE range = { 0, len };
            if (tabular_nums && ctx->tnum_typography) {
                layout->SetTypography(ctx->tnum_typography.Get(), range);
            }
            if (std::abs(tracking_em) > 0.001f) {
                ComPtr<IDWriteTextLayout1> layout1;
                if (SUCCEEDED(layout.As(&layout1))) {
                    float track_dip = font_size * tracking_em;
                    layout1->SetCharacterSpacing(0.0f, track_dip, 0.0f, range);
                }
            }
            ctx->d2d_ctx->DrawTextLayout(
                D2D1::Point2F(x, y),
                layout.Get(),
                ctx->solid_brush.Get(),
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
            );
            return;
        }
    }

    ctx->d2d_ctx->DrawTextW(
        reinterpret_cast<const WCHAR*>(utf16),
        len,
        fmt,
        D2D1::RectF(x, y, x + w, y + h),
        ctx->solid_brush.Get(),
        D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
    );
}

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
) {
    if (!ctx || !ctx->in_frame || !utf16 || len == 0 || w <= 1.0f || h <= 1.0f) return;
    IDWriteTextFormat* fmt = ctx->get_text_format(font_size, weight, 1, 1, 1); // Center, Center, SF Pro Display
    if (!fmt) return;

    IDWriteTextLayout* layout = nullptr;
    ComPtr<IDWriteTextLayout> temp_layout;
    if (len <= 256) {
        TextLayoutKey key;
        key.text.assign(reinterpret_cast<const wchar_t*>(utf16), len);
        key.w_half = static_cast<uint32_t>(std::max(1.0f, std::round(w * 2.0f)));
        key.h_half = static_cast<uint32_t>(std::max(1.0f, std::round(h * 2.0f)));
        key.size_tenths = static_cast<uint32_t>(std::max(1.0f, std::round(font_size * 10.0f)));
        key.weight = weight;
        key.align_h = 1;
        key.align_v = 1;
        key.display_font = 1;
        key.tabular_nums = 0;
        key.tracking_milli = static_cast<int32_t>(std::round(tracking_em * 1000.0f));

        ctx->layout_clock++;
        auto it = ctx->layout_cache.find(key);
        if (it != ctx->layout_cache.end()) {
            it->second.last_used = ctx->layout_clock;
            layout = it->second.layout.Get();
        } else {
            if (ctx->layout_cache.size() >= 256) {
                auto oldest = ctx->layout_cache.begin();
                for (auto cur = ctx->layout_cache.begin(); cur != ctx->layout_cache.end(); ++cur) {
                    if (cur->second.last_used < oldest->second.last_used) oldest = cur;
                }
                ctx->layout_cache.erase(oldest);
            }
            ComPtr<IDWriteTextLayout> created;
            if (SUCCEEDED(ctx->dwrite_factory->CreateTextLayout(
                reinterpret_cast<const WCHAR*>(utf16), len, fmt, w, h, &created
            ))) {
                if (std::abs(tracking_em) > 0.001f) {
                    ComPtr<IDWriteTextLayout1> layout1;
                    if (SUCCEEDED(created.As(&layout1))) {
                        DWRITE_TEXT_RANGE range = { 0, len };
                        layout1->SetCharacterSpacing(0.0f, font_size * tracking_em, 0.0f, range);
                    }
                }
                layout = created.Get();
                ctx->layout_cache.emplace(std::move(key), TextLayoutEntry{ std::move(created), ctx->layout_clock });
            }
        }
    } else if (SUCCEEDED(ctx->dwrite_factory->CreateTextLayout(
        reinterpret_cast<const WCHAR*>(utf16), len, fmt, w, h, &temp_layout
    ))) {
        layout = temp_layout.Get();
    }
    if (!layout) return;

    uint32_t u0 = std::min(syl_u16_start, len);
    uint32_t u1 = std::clamp(syl_u16_end, u0, len);
    bool has_syl = (u1 > u0);

    float syl_left = x;
    float syl_right = x;
    float syl_top = y;
    float syl_bottom = y + h;

    if (has_syl) {
        UINT32 count = 0;
        UINT32 rlen = u1 - u0;
        layout->HitTestTextRange(u0, rlen, x, y, nullptr, 0, &count);
        if (count > 0) {
            std::vector<DWRITE_HIT_TEST_METRICS> m(count);
            if (SUCCEEDED(layout->HitTestTextRange(u0, rlen, x, y, m.data(), count, &count)) && count > 0) {
                syl_left = m[0].left;
                syl_right = m[0].left + m[0].width;
                syl_top = m[0].top;
                syl_bottom = m[0].top + m[0].height;
                for (UINT32 i = 1; i < count; ++i) {
                    syl_left = std::min(syl_left, m[i].left);
                    syl_right = std::max(syl_right, m[i].left + m[i].width);
                    syl_top = std::min(syl_top, m[i].top);
                    syl_bottom = std::max(syl_bottom, m[i].top + m[i].height);
                }
            } else {
                has_syl = false;
            }
        } else {
            has_syl = false;
        }
    }

    if (!has_syl) {
        ctx->solid_brush->SetColor(unpack_rgba(active_rgba));
        ctx->d2d_ctx->DrawTextLayout(
            D2D1::Point2F(x, y), layout, ctx->solid_brush.Get(), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
        );
        return;
    }

    const float pad_v = 10.0f;
    // Pass 1: Completed prefix [x .. syl_left] in bright active_rgba
    if (syl_left > x) {
        ctx->d2d_ctx->PushAxisAlignedClip(
            D2D1::RectF(x - 4.0f, y - pad_v, syl_left, y + h + pad_v),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
        );
        ctx->solid_brush->SetColor(unpack_rgba(active_rgba));
        ctx->d2d_ctx->DrawTextLayout(
            D2D1::Point2F(x, y), layout, ctx->solid_brush.Get(), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
        );
        ctx->d2d_ctx->PopAxisAlignedClip();
    }

    // Pass 2: Upcoming suffix [syl_right .. x + w] in dimmed base_rgba
    if (x + w > syl_right) {
        ctx->d2d_ctx->PushAxisAlignedClip(
            D2D1::RectF(syl_right, y - pad_v, x + w + 4.0f, y + h + pad_v),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
        );
        ctx->solid_brush->SetColor(unpack_rgba(base_rgba));
        ctx->d2d_ctx->DrawTextLayout(
            D2D1::Point2F(x, y), layout, ctx->solid_brush.Get(), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
        );
        ctx->d2d_ctx->PopAxisAlignedClip();
    }

    // Pass 3: Active syllable with pitch micro-float, belting scale/bloom & feathered gradient sweep
    float sc = std::clamp(syl_scale, 1.0f, 1.15f);
    float dy = std::clamp(pitch_float_y, -5.0f, 5.0f);
    float prog = std::clamp(progress, 0.0f, 1.0f);
    float syl_cx = (syl_left + syl_right) * 0.5f;
    float syl_cy = (syl_top + syl_bottom) * 0.5f;
    float syl_w = std::max(syl_right - syl_left, 1.0f);
    float sweep_x = syl_left + syl_w * prog;

    D2D1_MATRIX_3X2_F prev_xf;
    ctx->d2d_ctx->GetTransform(&prev_xf);
    D2D1_MATRIX_3X2_F local_xf =
        D2D1::Matrix3x2F::Scale(sc, sc, D2D1::Point2F(syl_cx, syl_cy)) *
        D2D1::Matrix3x2F::Translation(0.0f, dy);
    ctx->d2d_ctx->SetTransform(local_xf * prev_xf);

    ctx->d2d_ctx->PushAxisAlignedClip(
        D2D1::RectF(syl_left - 1.5f, y - pad_v, syl_right + 1.5f, y + h + pad_v),
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
    );

    // 3a. Dimmed base pass for unswept portion
    ctx->solid_brush->SetColor(unpack_rgba(base_rgba));
    ctx->d2d_ctx->DrawTextLayout(
        D2D1::Point2F(x, y), layout, ctx->solid_brush.Get(), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
    );

    // 3b. Soft belting bloom behind swept portion
    float bloom = std::clamp(bloom_strength, 0.0f, 1.0f);
    if (bloom > 0.03f && prog > 0.01f && (glow_rgba & 0xFF) > 0) {
        D2D1_COLOR_F gc = unpack_rgba(glow_rgba);
        gc.a *= (0.14f + 0.26f * bloom);
        ctx->solid_brush->SetColor(gc);
        ctx->d2d_ctx->PushAxisAlignedClip(
            D2D1::RectF(syl_left - 2.0f, y - pad_v, sweep_x + 4.0f, y + h + pad_v),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
        );
        static constexpr float kBloomOff[4][2] = {
            {-1.15f, 0.0f}, {1.15f, 0.0f}, {0.0f, -1.15f}, {0.0f, 1.15f}
        };
        for (const auto& o : kBloomOff) {
            ctx->d2d_ctx->DrawTextLayout(
                D2D1::Point2F(x + o[0], y + o[1]), layout, ctx->solid_brush.Get(), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
            );
        }
        ctx->d2d_ctx->PopAxisAlignedClip();
    }

    // 3c. Masked feathered linear-gradient fill sweep across `progress`
    D2D1_COLOR_F ac = unpack_rgba(active_rgba);
    D2D1_GRADIENT_STOP stops[2] = {
        { 0.0f, ac },
        { 1.0f, D2D1::ColorF(ac.r, ac.g, ac.b, 0.0f) }
    };
    ComPtr<ID2D1GradientStopCollection> gsc;
    ComPtr<ID2D1LinearGradientBrush> sweep_br;
    if (SUCCEEDED(ctx->d2d_ctx->CreateGradientStopCollection(stops, 2, &gsc)) &&
        SUCCEEDED(ctx->d2d_ctx->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(
                D2D1::Point2F(sweep_x - 10.0f, syl_cy),
                D2D1::Point2F(sweep_x + 2.0f, syl_cy)
            ),
            gsc.Get(),
            &sweep_br
        ))) {
        ctx->d2d_ctx->DrawTextLayout(
            D2D1::Point2F(x, y), layout, sweep_br.Get(), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
        );
    } else {
        ctx->d2d_ctx->PushAxisAlignedClip(
            D2D1::RectF(syl_left - 1.5f, y - pad_v, sweep_x, y + h + pad_v),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
        );
        ctx->solid_brush->SetColor(ac);
        ctx->d2d_ctx->DrawTextLayout(
            D2D1::Point2F(x, y), layout, ctx->solid_brush.Get(), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
        );
        ctx->d2d_ctx->PopAxisAlignedClip();
    }

    ctx->d2d_ctx->PopAxisAlignedClip();
    ctx->d2d_ctx->SetTransform(prev_xf);
}

int32_t jgpu_upload_album_art(JarvisGpuRenderer* ctx, const uint8_t* bytes, uint32_t len) {
    if (!ctx) return 0;
    if (!bytes || len == 0) {
        ctx->cached_album_bytes.clear();
        ctx->album_bitmap.Reset();
        ctx->has_album_palette = false;
        return 1;
    }
    ctx->cached_album_bytes.assign(bytes, bytes + len);
    return ctx->decode_album_bitmap(bytes, len) ? 1 : 0;
}

int32_t jgpu_get_album_palette(JarvisGpuRenderer* ctx, uint32_t* out_primary, uint32_t* out_secondary) {
    if (!ctx || !ctx->has_album_palette) return 0;
    if (out_primary) *out_primary = ctx->album_color_primary;
    if (out_secondary) *out_secondary = ctx->album_color_secondary;
    return 1;
}

int32_t jgpu_draw_album_art(
    JarvisGpuRenderer* ctx,
    float x,
    float y,
    float w,
    float h,
    float r,
    float alpha
) {
    if (!ctx || !ctx->in_frame || !ctx->album_bitmap || alpha <= 0.01f) return 0;
    jgpu_push_rounded_clip(ctx, x, y, w, h, r);
    ctx->d2d_ctx->DrawBitmap(
        ctx->album_bitmap.Get(),
        D2D1::RectF(x, y, x + w, y + h),
        std::clamp(alpha, 0.0f, 1.0f),
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
    );
    jgpu_pop_clip(ctx);
    return 1;
}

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
) {
    if (!ctx || !ctx->in_frame || strength <= 0.005f || (rgba & 0xFF) == 0) return;
    D2D1_COLOR_F c = unpack_rgba(rgba);
    float a0 = std::clamp(c.a * strength, 0.0f, 0.75f);
    D2D1_GRADIENT_STOP stops[3] = {
        { 0.0f, D2D1::ColorF(c.r, c.g, c.b, a0) },
        { 0.55f, D2D1::ColorF(c.r, c.g, c.b, a0 * 0.35f) },
        { 1.0f, D2D1::ColorF(c.r, c.g, c.b, 0.0f) }
    };
    ComPtr<ID2D1GradientStopCollection> gsc;
    if (FAILED(ctx->d2d_ctx->CreateGradientStopCollection(stops, 3, &gsc))) return;
    ComPtr<ID2D1RadialGradientBrush> rad;
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES rp = D2D1::RadialGradientBrushProperties(
        D2D1::Point2F(gx, gy), D2D1::Point2F(0.0f, 0.0f), gr, gr
    );
    if (FAILED(ctx->d2d_ctx->CreateRadialGradientBrush(rp, gsc.Get(), &rad))) return;

    jgpu_push_rounded_clip(ctx, x, y, w, h, r);
    ctx->d2d_ctx->FillRectangle(D2D1::RectF(x, y, x + w, y + h), rad.Get());
    jgpu_pop_clip(ctx);
}

void jgpu_draw_voice_orb(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float radius,
    float phase,
    float energy,
    uint32_t color_a,
    uint32_t color_b,
    float alpha
) {
    if (!ctx || !ctx->in_frame || radius < 2.0f || alpha <= 0.01f) return;
    float e = std::clamp(energy, 0.0f, 1.0f);
    // Gentle organic breathing (never jittery!)
    float breathe = std::sin(phase * 0.75f) * 0.025f + e * 0.09f;
    float r = radius * (1.0f + breathe);
    D2D1_COLOR_F ca = unpack_rgba(color_a);
    D2D1_COLOR_F cb = unpack_rgba(color_b);
    D2D1_COLOR_F cc = D2D1::ColorF(0.35f, 0.86f, 1.0f, 1.0f); // luminous cyan
    D2D1_COLOR_F cd = D2D1::ColorF(0.95f, 0.42f, 0.88f, 1.0f); // subtle iridescent rose-magenta

    auto draw_radial_ell = [&](float ox, float oy, float rx, float ry, D2D1_COLOR_F col, float a_peak) {
        float pk = std::clamp(a_peak * alpha, 0.0f, 1.0f);
        if (pk <= 0.002f) return;
        D2D1_GRADIENT_STOP st[3] = {
            { 0.0f, D2D1::ColorF(col.r, col.g, col.b, pk) },
            { 0.50f, D2D1::ColorF(col.r, col.g, col.b, pk * 0.38f) },
            { 1.0f, D2D1::ColorF(col.r, col.g, col.b, 0.0f) }
        };
        ComPtr<ID2D1GradientStopCollection> gsc;
        if (FAILED(ctx->d2d_ctx->CreateGradientStopCollection(st, 3, &gsc))) return;
        ComPtr<ID2D1RadialGradientBrush> br;
        D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES rp = D2D1::RadialGradientBrushProperties(
            D2D1::Point2F(ox, oy), D2D1::Point2F(0.0f, 0.0f), rx, ry
        );
        if (SUCCEEDED(ctx->d2d_ctx->CreateRadialGradientBrush(rp, gsc.Get(), &br))) {
            ctx->d2d_ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(ox, oy), rx, ry), br.Get());
        }
    };

    // 1. Soft atmospheric dual-tone outer halo
    draw_radial_ell(
        cx + std::cos(phase * 0.55f) * (r * 0.12f),
        cy + std::sin(phase * 0.65f) * (r * 0.12f),
        r * (1.58f + e * 0.22f),
        r * (1.58f + e * 0.22f),
        ca,
        0.24f + e * 0.18f
    );
    draw_radial_ell(
        cx - std::cos(phase * 0.48f) * (r * 0.14f),
        cy - std::sin(phase * 0.52f) * (r * 0.14f),
        r * 1.42f,
        r * 1.42f,
        cb,
        0.16f + e * 0.12f
    );

    // 2. Subtle expanding sound-wave ripple ring when speaking/listening
    if (e > 0.16f) {
        float wave_t = std::fmod(phase * 0.32f, 1.0f);
        float wr = r * (1.03f + wave_t * 0.42f);
        float wa = (1.0f - wave_t) * (1.0f - wave_t) * (0.28f * e) * alpha;
        ctx->solid_brush->SetColor(D2D1::ColorF(cc.r, cc.g, cc.b, wa));
        ctx->d2d_ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), wr, wr), ctx->solid_brush.Get(), 1.15f);
    }

    // 3. Clipped liquid glass sphere with smooth Lissajous aurora clouds + 3D orbiting Siri/JARVIS ribbons
    ComPtr<ID2D1EllipseGeometry> sphere;
    if (SUCCEEDED(ctx->d2d_factory->CreateEllipseGeometry(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), &sphere))) {
        D2D1_LAYER_PARAMETERS1 lp = D2D1::LayerParameters1(
            D2D1::RectF(cx - r - 2.0f, cy - r - 2.0f, cx + r + 2.0f, cy + r + 2.0f),
            sphere.Get(),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
        );
        ctx->d2d_ctx->PushLayer(lp, nullptr);

        // Deep cosmic obsidian-sapphire core
        ctx->solid_brush->SetColor(D2D1::ColorF(0.025f, 0.035f, 0.095f, 0.96f * alpha));
        ctx->d2d_ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), ctx->solid_brush.Get());

        // Smooth continuous Lissajous plasma lobes (ZERO phase jump!)
        float orbit = r * (0.30f + e * 0.06f);
        draw_radial_ell(
            cx + std::cos(phase * 0.85f) * orbit,
            cy + std::sin(phase * 1.10f) * orbit,
            r * 0.94f, r * 0.82f, ca, 0.82f
        );
        draw_radial_ell(
            cx + std::cos(-phase * 0.68f + 2.15f) * orbit,
            cy + std::sin(-phase * 0.92f + 1.40f) * orbit,
            r * 0.88f, r * 0.94f, cb, 0.78f
        );
        draw_radial_ell(
            cx + std::cos(phase * 1.05f + 4.10f) * (orbit * 0.85f),
            cy + std::sin(phase * 0.78f + 3.60f) * (orbit * 0.85f),
            r * 0.76f, r * 0.72f, cc, 0.74f + e * 0.16f
        );
        draw_radial_ell(
            cx + std::cos(-phase * 0.54f + 5.20f) * (orbit * 0.75f),
            cy + std::sin(phase * 0.88f + 0.70f) * (orbit * 0.75f),
            r * 0.62f, r * 0.62f, cd, 0.34f + e * 0.18f
        );

        // 3D orbiting translucent energy ribbons (Siri / JARVIS liquid rings)
        D2D1_MATRIX_3X2_F prev_xf;
        ctx->d2d_ctx->GetTransform(&prev_xf);
        auto draw_ribbon = [&](float deg, float squash, D2D1_COLOR_F col, float sw, float a_ring) {
            ctx->d2d_ctx->SetTransform(
                D2D1::Matrix3x2F::Rotation(deg, D2D1::Point2F(cx, cy)) * prev_xf
            );
            ctx->solid_brush->SetColor(D2D1::ColorF(col.r, col.g, col.b, a_ring * alpha));
            ctx->d2d_ctx->DrawEllipse(
                D2D1::Ellipse(D2D1::Point2F(cx, cy), r * 0.84f, r * squash),
                ctx->solid_brush.Get(),
                sw
            );
        };
        float deg1 = phase * 26.0f;
        float deg2 = -phase * 19.0f + 58.0f;
        float deg3 = phase * 14.0f + 122.0f;
        draw_ribbon(deg1, 0.36f + 0.08f * std::sin(phase * 0.9f), cc, 1.45f, 0.42f + e * 0.24f);
        draw_ribbon(deg2, 0.42f + 0.08f * std::cos(phase * 0.7f), cd, 1.25f, 0.32f + e * 0.20f);
        draw_ribbon(deg3, 0.30f + 0.06f * std::sin(phase * 1.1f), D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), 1.0f, 0.24f + e * 0.16f);
        ctx->d2d_ctx->SetTransform(prev_xf);

        // Soft luminous inner core glow
        draw_radial_ell(
            cx + std::cos(phase * 0.6f) * (r * 0.08f),
            cy + std::sin(phase * 0.8f) * (r * 0.08f),
            r * (0.44f + e * 0.10f), r * (0.44f + e * 0.10f),
            D2D1::ColorF(0.88f, 0.97f, 1.0f, 1.0f),
            0.52f + e * 0.22f
        );

        // Delicate upper-left curved glass dome sheen (restrained, Apple-style)
        draw_radial_ell(
            cx - r * 0.26f,
            cy - r * 0.42f,
            r * 0.56f, r * 0.30f,
            D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f),
            0.28f
        );

        ctx->d2d_ctx->PopLayer();

        // Ultra-subtle tinted glass rim (soft cyan-white, no harsh grey wireframe!)
        ctx->solid_brush->SetColor(D2D1::ColorF(0.75f, 0.90f, 1.0f, (0.20f + e * 0.12f) * alpha));
        ctx->d2d_ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r - 0.5f, r - 0.5f), ctx->solid_brush.Get(), 0.9f);
    }
}

static D2D1_COLOR_F hue_rotate_rgb(D2D1_COLOR_F c, float deg) {
    if (std::fabs(deg) < 0.01f) return c;
    float rad = deg * (PI_F / 180.0f);
    float cos_a = std::cos(rad);
    float sin_a = std::sin(rad);
    constexpr float k = 1.0f / 3.0f;
    constexpr float sq = 0.577350269f; // 1 / sqrt(3)
    float m00 = cos_a + (1.0f - cos_a) * k;
    float m01 = k * (1.0f - cos_a) - sq * sin_a;
    float m02 = k * (1.0f - cos_a) + sq * sin_a;
    float m10 = k * (1.0f - cos_a) + sq * sin_a;
    float m11 = cos_a + k * (1.0f - cos_a);
    float m12 = k * (1.0f - cos_a) - sq * sin_a;
    float m20 = k * (1.0f - cos_a) - sq * sin_a;
    float m21 = k * (1.0f - cos_a) + sq * sin_a;
    float m22 = cos_a + k * (1.0f - cos_a);
    return D2D1::ColorF(
        std::clamp(c.r * m00 + c.g * m01 + c.b * m02, 0.0f, 1.0f),
        std::clamp(c.r * m10 + c.g * m11 + c.b * m12, 0.0f, 1.0f),
        std::clamp(c.r * m20 + c.g * m21 + c.b * m22, 0.0f, 1.0f),
        c.a
    );
}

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
) {
    if (!ctx || !ctx->in_frame || radius < 2.0f || alpha <= 0.01f) return;

    float g = std::clamp(glow, 0.0f, 1.0f);
    float turb = std::clamp(turbulence, 0.0f, 1.0f);
    float op = std::clamp(orbital_pulse, 0.0f, 1.0f);
    float breathe = reduced_motion ? 0.0f : (std::sin(phase * 0.72f) * (0.014f + turb * 0.018f));
    float r = radius * std::clamp(radius_scale, 0.90f, 1.22f) * (1.0f + breathe);

    D2D1_COLOR_F ca = hue_rotate_rgb(unpack_rgba(color_a), hue_shift_deg);
    D2D1_COLOR_F cb = hue_rotate_rgb(unpack_rgba(color_b), hue_shift_deg);
    D2D1_COLOR_F cc = hue_rotate_rgb(D2D1::ColorF(0.30f, 0.84f, 1.0f, 1.0f), hue_shift_deg * 0.7f);
    D2D1_COLOR_F cd = hue_rotate_rgb(D2D1::ColorF(0.76f, 0.48f, 0.98f, 1.0f), hue_shift_deg * 0.5f);

    auto draw_radial_ell = [&](float ox, float oy, float rx, float ry, D2D1_COLOR_F col, float a_peak) {
        float pk = std::clamp(a_peak * alpha, 0.0f, 1.0f);
        if (pk <= 0.002f) return;
        D2D1_GRADIENT_STOP st[3] = {
            { 0.0f, D2D1::ColorF(col.r, col.g, col.b, pk) },
            { 0.48f, D2D1::ColorF(col.r, col.g, col.b, pk * 0.36f) },
            { 1.0f, D2D1::ColorF(col.r, col.g, col.b, 0.0f) }
        };
        ComPtr<ID2D1GradientStopCollection> gsc;
        if (FAILED(ctx->d2d_ctx->CreateGradientStopCollection(st, 3, &gsc))) return;
        ComPtr<ID2D1RadialGradientBrush> br;
        D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES rp = D2D1::RadialGradientBrushProperties(
            D2D1::Point2F(ox, oy), D2D1::Point2F(0.0f, 0.0f), rx, ry
        );
        if (SUCCEEDED(ctx->d2d_ctx->CreateRadialGradientBrush(rp, gsc.Get(), &br))) {
            ctx->d2d_ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(ox, oy), rx, ry), br.Get());
        }
    };

    // 1. Restrained obsidian atmospheric outer halo (zero neon glare)
    float halo_drift = reduced_motion ? 0.0f : (r * (0.06f + turb * 0.08f));
    draw_radial_ell(
        cx + std::cos(phase * 0.48f) * halo_drift,
        cy + std::sin(phase * 0.56f) * halo_drift,
        r * (1.46f + g * 0.24f),
        r * (1.46f + g * 0.24f),
        ca,
        0.14f + g * 0.20f
    );
    draw_radial_ell(
        cx - std::cos(phase * 0.41f) * halo_drift,
        cy - std::sin(phase * 0.46f) * halo_drift,
        r * (1.32f + g * 0.16f),
        r * (1.32f + g * 0.16f),
        cb,
        0.10f + g * 0.14f
    );

    // 2. Acoustic envelope ripple (Listening / Speaking only, disabled in reduced motion)
    if (!reduced_motion && g > 0.46f && op < 0.5f) {
        float wave_t = std::fmod(phase * 0.28f, 1.0f);
        float wr = r * (1.03f + wave_t * (0.28f + turb * 0.16f));
        float wa = (1.0f - wave_t) * (1.0f - wave_t) * ((g - 0.40f) * 0.34f) * (1.0f - op) * alpha;
        if (wa > 0.004f) {
            ctx->solid_brush->SetColor(D2D1::ColorF(cc.r, cc.g, cc.b, wa));
            ctx->d2d_ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), wr, wr), ctx->solid_brush.Get(), 1.1f);
        }
    }

    // 3. Clipped obsidian liquid-glass sphere
    ComPtr<ID2D1EllipseGeometry> sphere;
    if (SUCCEEDED(ctx->d2d_factory->CreateEllipseGeometry(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), &sphere))) {
        D2D1_LAYER_PARAMETERS1 lp = D2D1::LayerParameters1(
            D2D1::RectF(cx - r - 2.0f, cy - r - 2.0f, cx + r + 2.0f, cy + r + 2.0f),
            sphere.Get(),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
        );
        ctx->d2d_ctx->PushLayer(lp, nullptr);

        // Deep obsidian-sapphire base (#070912)
        ctx->solid_brush->SetColor(D2D1::ColorF(0.027f, 0.035f, 0.072f, 0.98f * alpha));
        ctx->d2d_ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), ctx->solid_brush.Get());

        // Continuous Lissajous plasma lobes driven smoothly by turbulence & glow
        float orbit = reduced_motion ? (r * 0.16f) : (r * (0.20f + turb * 0.16f));
        float p = reduced_motion ? 0.45f : phase;
        draw_radial_ell(
            cx + std::cos(p * 0.78f) * orbit,
            cy + std::sin(p * 0.96f) * orbit,
            r * (0.86f + turb * 0.12f), r * (0.78f + turb * 0.10f), ca, 0.56f + g * 0.30f
        );
        draw_radial_ell(
            cx + std::cos(-p * 0.62f + 2.15f) * orbit,
            cy + std::sin(-p * 0.84f + 1.40f) * orbit,
            r * (0.82f + turb * 0.10f), r * (0.88f + turb * 0.10f), cb, 0.50f + g * 0.28f
        );
        draw_radial_ell(
            cx + std::cos(p * 0.94f + 4.10f) * (orbit * 0.82f),
            cy + std::sin(p * 0.72f + 3.55f) * (orbit * 0.82f),
            r * (0.68f + turb * 0.14f), r * (0.64f + turb * 0.14f), cc, 0.44f + g * 0.34f
        );
        draw_radial_ell(
            cx + std::cos(-p * 0.50f + 5.20f) * (orbit * 0.70f),
            cy + std::sin(p * 0.80f + 0.70f) * (orbit * 0.70f),
            r * 0.58f, r * 0.58f, cd, 0.22f + turb * 0.24f
        );

        // Soft fluid ribbon arcs (subtle in Idle, expressive in Listening/Speaking, hidden in reduced motion)
        if (!reduced_motion) {
            D2D1_MATRIX_3X2_F prev_xf;
            ctx->d2d_ctx->GetTransform(&prev_xf);
            auto draw_ribbon = [&](float deg, float squash, D2D1_COLOR_F col, float sw, float a_ring) {
                if (a_ring <= 0.01f) return;
                ctx->d2d_ctx->SetTransform(
                    D2D1::Matrix3x2F::Rotation(deg, D2D1::Point2F(cx, cy)) * prev_xf
                );
                ctx->solid_brush->SetColor(D2D1::ColorF(col.r, col.g, col.b, a_ring * alpha));
                ctx->d2d_ctx->DrawEllipse(
                    D2D1::Ellipse(D2D1::Point2F(cx, cy), r * 0.80f, r * squash),
                    ctx->solid_brush.Get(),
                    sw
                );
            };
            float rib_vis = 0.18f + turb * 0.36f;
            draw_ribbon(phase * 22.0f, 0.34f + 0.06f * std::sin(phase * 0.8f), cc, 1.25f, rib_vis);
            draw_ribbon(-phase * 16.0f + 62.0f, 0.40f + 0.06f * std::cos(phase * 0.65f), cd, 1.10f, rib_vis * 0.78f);
            ctx->d2d_ctx->SetTransform(prev_xf);
        }

        // Luminous acoustic core (reacts smoothly to mic RMS & TTS envelope)
        draw_radial_ell(
            cx + (reduced_motion ? 0.0f : std::cos(phase * 0.55f) * (r * 0.06f)),
            cy + (reduced_motion ? 0.0f : std::sin(phase * 0.70f) * (r * 0.06f)),
            r * (0.34f + g * 0.18f), r * (0.34f + g * 0.18f),
            D2D1::ColorF(0.90f, 0.97f, 1.0f, 1.0f),
            0.28f + g * 0.46f
        );

        // Restrained Apple curved upper-left dome specular
        draw_radial_ell(
            cx - r * 0.26f,
            cy - r * 0.42f,
            r * 0.54f, r * 0.28f,
            D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f),
            0.24f
        );

        ctx->d2d_ctx->PopLayer();

        // 4. Thinking / Tool-Running Orbital Pulse Ring (fades in smoothly via `orbital_pulse`)
        if (!reduced_motion && op > 0.02f) {
            float orbit_r = r + 3.2f;
            float pulse_mod = 0.70f + 0.30f * std::sin(phase * 2.1f);
            auto draw_arc = [&](float start_rad, float sweep_rad, D2D1_COLOR_F col, float sw, float a_arc) {
                float end_rad = start_rad + sweep_rad;
                D2D1_POINT_2F p0 = D2D1::Point2F(cx + orbit_r * std::cos(start_rad), cy + orbit_r * std::sin(start_rad));
                D2D1_POINT_2F p1 = D2D1::Point2F(cx + orbit_r * std::cos(end_rad), cy + orbit_r * std::sin(end_rad));
                ComPtr<ID2D1PathGeometry> arc;
                if (FAILED(ctx->d2d_factory->CreatePathGeometry(&arc))) return;
                ComPtr<ID2D1GeometrySink> sink;
                if (FAILED(arc->Open(&sink))) return;
                sink->BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
                sink->AddArc(D2D1::ArcSegment(
                    p1,
                    D2D1::SizeF(orbit_r, orbit_r),
                    0.0f,
                    D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    (sweep_rad > PI_F) ? D2D1_ARC_SIZE_LARGE : D2D1_ARC_SIZE_SMALL
                ));
                sink->EndFigure(D2D1_FIGURE_END_OPEN);
                sink->Close();
                ctx->solid_brush->SetColor(D2D1::ColorF(col.r, col.g, col.b, a_arc * alpha));
                ctx->d2d_ctx->DrawGeometry(arc.Get(), ctx->solid_brush.Get(), sw, ctx->round_stroke.Get());
            };
            float a1 = phase * 1.65f;
            draw_arc(a1, 1.35f, cc, 1.75f, 0.72f * op * pulse_mod);
            draw_arc(a1 + PI_F, 0.95f, cd, 1.35f, 0.52f * op * pulse_mod);
            // Leading orbital telemetry bead
            float bx = cx + orbit_r * std::cos(a1 + 1.35f);
            float by = cy + orbit_r * std::sin(a1 + 1.35f);
            ctx->solid_brush->SetColor(D2D1::ColorF(0.92f, 0.98f, 1.0f, 0.85f * op * alpha));
            ctx->d2d_ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(bx, by), 2.1f, 2.1f), ctx->solid_brush.Get());
        }

        // 5. Crisp 1px obsidian glass specular rim
        ctx->solid_brush->SetColor(D2D1::ColorF(0.82f, 0.92f, 1.0f, (0.16f + g * 0.14f) * alpha));
        ctx->d2d_ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r - 0.5f, r - 0.5f), ctx->solid_brush.Get(), 0.95f);
    }
}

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
) {
    if (!ctx || !ctx->in_frame || !bars || count == 0) return;
    float gap = (count > 1) ? 2.5f : 0.0f;
    float bw = std::max(2.0f, (w - gap * (count - 1)) / static_cast<float>(count));
    float mid_y = y + h * 0.5f;

    for (uint32_t i = 0; i < count; ++i) {
        float t = (count > 1) ? static_cast<float>(i) / static_cast<float>(count - 1) : 0.0f;
        float amp = std::clamp(bars[i], 0.16f, 1.0f);
        float bh = std::max(bw, h * amp);
        float bx = x + i * (bw + gap);
        float by = mid_y - bh * 0.5f;
        jgpu_draw_rounded_rect(ctx, bx, by, bw, bh, bw * 0.5f, lerp_rgba(color_a, color_b, t), 0, 0.0f);
    }
}

void jgpu_draw_checkmark(
    JarvisGpuRenderer* ctx,
    float cx,
    float cy,
    float r,
    float progress,
    uint32_t circle_rgba,
    uint32_t tick_rgba
) {
    if (!ctx || !ctx->in_frame) return;
    float p = std::clamp(progress, 0.0f, 1.0f);
    jgpu_draw_circle(ctx, cx, cy, r, circle_rgba, 0, 0.0f);

    float p1x = cx - r * 0.42f, p1y = cy + r * 0.02f;
    float p2x = cx - r * 0.10f, p2y = cy + r * 0.34f;
    float p3x = cx + r * 0.44f, p3y = cy - r * 0.30f;

    float seg1 = std::clamp(p / 0.45f, 0.0f, 1.0f);
    if (seg1 > 0.0f) {
        jgpu_draw_line(ctx, p1x, p1y, p1x + (p2x - p1x) * seg1, p1y + (p2y - p1y) * seg1, 2.0f, tick_rgba);
    }
    if (p > 0.45f) {
        float seg2 = std::clamp((p - 0.45f) / 0.55f, 0.0f, 1.0f);
        jgpu_draw_line(ctx, p2x, p2y, p2x + (p3x - p2x) * seg2, p2y + (p3y - p2y) * seg2, 2.0f, tick_rgba);
    }
}

void jgpu_draw_icon(
    JarvisGpuRenderer* ctx,
    int32_t icon_id,
    float cx,
    float cy,
    float size,
    uint32_t rgba
) {
    if (!ctx || !ctx->in_frame || (rgba & 0xFF) == 0) return;
    float r = size * 0.5f;
    ctx->solid_brush->SetColor(unpack_rgba(rgba));

    auto draw_tri = [&](D2D1_POINT_2F a, D2D1_POINT_2F b, D2D1_POINT_2F c) {
        ComPtr<ID2D1PathGeometry> g;
        if (FAILED(ctx->d2d_factory->CreatePathGeometry(&g))) return;
        ComPtr<ID2D1GeometrySink> s;
        if (FAILED(g->Open(&s))) return;
        s->BeginFigure(a, D2D1_FIGURE_BEGIN_FILLED);
        s->AddLine(b);
        s->AddLine(c);
        s->EndFigure(D2D1_FIGURE_END_CLOSED);
        s->Close();
        ctx->d2d_ctx->FillGeometry(g.Get(), ctx->solid_brush.Get());
    };

    switch (icon_id) {
        case 0: // Play
            draw_tri(
                D2D1::Point2F(cx - r * 0.38f, cy - r * 0.62f),
                D2D1::Point2F(cx + r * 0.68f, cy),
                D2D1::Point2F(cx - r * 0.38f, cy + r * 0.62f)
            );
            break;
        case 1: { // Pause
            float bw = std::max(2.0f, size * 0.21f);
            float bh = size * 0.66f;
            jgpu_draw_rounded_rect(ctx, cx - bw * 1.45f, cy - bh * 0.5f, bw, bh, bw * 0.42f, rgba, 0, 0);
            jgpu_draw_rounded_rect(ctx, cx + bw * 0.45f, cy - bh * 0.5f, bw, bh, bw * 0.42f, rgba, 0, 0);
            break;
        }
        case 2: // Prev
            jgpu_draw_rounded_rect(ctx, cx - r * 0.66f, cy - r * 0.52f, 2.0f, r * 1.04f, 1.0f, rgba, 0, 0);
            draw_tri(
                D2D1::Point2F(cx + r * 0.58f, cy - r * 0.54f),
                D2D1::Point2F(cx - r * 0.42f, cy),
                D2D1::Point2F(cx + r * 0.58f, cy + r * 0.54f)
            );
            break;
        case 3: // Next
            draw_tri(
                D2D1::Point2F(cx - r * 0.58f, cy - r * 0.54f),
                D2D1::Point2F(cx + r * 0.42f, cy),
                D2D1::Point2F(cx - r * 0.58f, cy + r * 0.54f)
            );
            jgpu_draw_rounded_rect(ctx, cx + r * 0.46f, cy - r * 0.52f, 2.0f, r * 1.04f, 1.0f, rgba, 0, 0);
            break;
        case 4: // Mic (clean Apple SF outlined capsule + curved U cradle)
        case 5: { // MicOff
            float mw = size * 0.34f;
            float mh = size * 0.52f;
            jgpu_draw_rounded_rect(ctx, cx - mw * 0.5f, cy - r * 0.78f, mw, mh, mw * 0.5f, 0, rgba, 1.45f);
            // Smooth U-shaped cradle arc
            ComPtr<ID2D1PathGeometry> g;
            if (SUCCEEDED(ctx->d2d_factory->CreatePathGeometry(&g))) {
                ComPtr<ID2D1GeometrySink> s;
                if (SUCCEEDED(g->Open(&s))) {
                    float ar = r * 0.52f;
                    float ay = cy - r * 0.04f;
                    s->BeginFigure(D2D1::Point2F(cx - ar, ay), D2D1_FIGURE_BEGIN_HOLLOW);
                    s->AddArc(D2D1::ArcSegment(
                        D2D1::Point2F(cx + ar, ay),
                        D2D1::SizeF(ar, ar), 0.0f, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL
                    ));
                    s->EndFigure(D2D1_FIGURE_END_OPEN);
                    s->Close();
                    ctx->solid_brush->SetColor(unpack_rgba(rgba));
                    ctx->d2d_ctx->DrawGeometry(g.Get(), ctx->solid_brush.Get(), 1.45f, ctx->round_stroke.Get());
                }
            }
            jgpu_draw_line(ctx, cx, cy + r * 0.48f, cx, cy + r * 0.80f, 1.45f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.26f, cy + r * 0.80f, cx + r * 0.26f, cy + r * 0.80f, 1.45f, rgba);
            if (icon_id == 5) {
                jgpu_draw_line(ctx, cx - r * 0.70f, cy - r * 0.70f, cx + r * 0.70f, cy + r * 0.70f, 1.75f, rgba);
            }
            break;
        }
        case 6: // Timer
            jgpu_draw_circle(ctx, cx, cy + r * 0.1f, r * 0.64f, 0, rgba, 1.5f);
            jgpu_draw_line(ctx, cx - r * 0.25f, cy - r * 0.74f, cx + r * 0.25f, cy - r * 0.74f, 1.5f, rgba);
            jgpu_draw_line(ctx, cx, cy + r * 0.1f, cx, cy - r * 0.26f, 1.5f, rgba);
            jgpu_draw_line(ctx, cx, cy + r * 0.1f, cx + r * 0.28f, cy + r * 0.1f, 1.5f, rgba);
            break;
        case 7: // Chat
            jgpu_draw_rounded_rect(ctx, cx - r * 0.72f, cy - r * 0.56f, r * 1.44f, r * 1.0f, 3.5f, 0, rgba, 1.5f);
            jgpu_draw_line(ctx, cx - r * 0.34f, cy - r * 0.14f, cx + r * 0.34f, cy - r * 0.14f, 1.3f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.34f, cy + r * 0.14f, cx + r * 0.12f, cy + r * 0.14f, 1.3f, rgba);
            break;
        case 8: // Speaker
        case 9: // SpeakerMute
            jgpu_draw_rounded_rect(ctx, cx - r * 0.72f, cy - r * 0.26f, r * 0.42f, r * 0.52f, 1.4f, rgba, 0, 0);
            draw_tri(
                D2D1::Point2F(cx - r * 0.34f, cy - r * 0.26f),
                D2D1::Point2F(cx + r * 0.16f, cy - r * 0.60f),
                D2D1::Point2F(cx + r * 0.16f, cy + r * 0.60f)
            );
            draw_tri(
                D2D1::Point2F(cx - r * 0.34f, cy + r * 0.26f),
                D2D1::Point2F(cx - r * 0.34f, cy - r * 0.26f),
                D2D1::Point2F(cx + r * 0.16f, cy + r * 0.60f)
            );
            if (icon_id == 8) {
                jgpu_draw_line(ctx, cx + r * 0.42f, cy - r * 0.26f, cx + r * 0.42f, cy + r * 0.26f, 1.5f, rgba);
                jgpu_draw_line(ctx, cx + r * 0.68f, cy - r * 0.46f, cx + r * 0.68f, cy + r * 0.46f, 1.5f, rgba);
            } else {
                jgpu_draw_line(ctx, cx + r * 0.36f, cy - r * 0.24f, cx + r * 0.76f, cy + r * 0.24f, 1.6f, 0xFF453AFF);
                jgpu_draw_line(ctx, cx + r * 0.76f, cy - r * 0.24f, cx + r * 0.36f, cy + r * 0.24f, 1.6f, 0xFF453AFF);
            }
            break;
        case 10: // Monitor
            jgpu_draw_rounded_rect(ctx, cx - r * 0.74f, cy - r * 0.58f, r * 1.48f, r * 0.96f, 2.5f, 0, rgba, 1.5f);
            jgpu_draw_line(ctx, cx - r * 0.32f, cy + r * 0.62f, cx + r * 0.32f, cy + r * 0.62f, 1.5f, rgba);
            jgpu_draw_line(ctx, cx, cy + r * 0.38f, cx, cy + r * 0.62f, 1.5f, rgba);
            break;
        case 11: // Close X
            jgpu_draw_line(ctx, cx - r * 0.44f, cy - r * 0.44f, cx + r * 0.44f, cy + r * 0.44f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.44f, cy - r * 0.44f, cx - r * 0.44f, cy + r * 0.44f, 1.6f, rgba);
            break;
        case 12: // Phone Answer
            jgpu_draw_line(ctx, cx - r * 0.42f, cy - r * 0.36f, cx - r * 0.16f, cy + r * 0.16f, 2.2f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.16f, cy + r * 0.16f, cx + r * 0.42f, cy + r * 0.42f, 2.2f, rgba);
            break;
        case 13: // Phone Decline
            jgpu_draw_line(ctx, cx - r * 0.52f, cy - r * 0.08f, cx, cy - r * 0.24f, 2.3f, rgba);
            jgpu_draw_line(ctx, cx, cy - r * 0.24f, cx + r * 0.52f, cy - r * 0.08f, 2.3f, rgba);
            break;
        case 14: // Spark
            jgpu_draw_line(ctx, cx, cy - r * 0.72f, cx, cy + r * 0.72f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.72f, cy, cx + r * 0.72f, cy, 1.6f, rgba);
            jgpu_draw_circle(ctx, cx, cy, r * 0.22f, rgba, 0, 0);
            break;
        case 15: { // Wifi / Connectivity arcs
            jgpu_draw_circle(ctx, cx, cy + r * 0.44f, r * 0.15f, rgba, 0, 0);
            auto draw_wifi_arc = [&](float rad) {
                ComPtr<ID2D1PathGeometry> g;
                if (FAILED(ctx->d2d_factory->CreatePathGeometry(&g))) return;
                ComPtr<ID2D1GeometrySink> s;
                if (FAILED(g->Open(&s))) return;
                float a1 = -PI_F * 0.78f;
                float a2 = -PI_F * 0.22f;
                float base_y = cy + r * 0.44f;
                s->BeginFigure(D2D1::Point2F(cx + rad * std::cos(a1), base_y + rad * std::sin(a1)), D2D1_FIGURE_BEGIN_HOLLOW);
                s->AddArc(D2D1::ArcSegment(
                    D2D1::Point2F(cx + rad * std::cos(a2), base_y + rad * std::sin(a2)),
                    D2D1::SizeF(rad, rad), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL
                ));
                s->EndFigure(D2D1_FIGURE_END_OPEN);
                s->Close();
                ctx->d2d_ctx->DrawGeometry(g.Get(), ctx->solid_brush.Get(), 1.45f, ctx->round_stroke.Get());
            };
            draw_wifi_arc(r * 0.52f);
            draw_wifi_arc(r * 0.94f);
            break;
        }
        case 16: // Memo / Note
            jgpu_draw_rounded_rect(ctx, cx - r * 0.58f, cy - r * 0.68f, r * 1.16f, r * 1.36f, 2.5f, 0, rgba, 1.45f);
            jgpu_draw_line(ctx, cx - r * 0.28f, cy - r * 0.24f, cx + r * 0.28f, cy - r * 0.24f, 1.3f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.28f, cy + r * 0.06f, cx + r * 0.28f, cy + r * 0.06f, 1.3f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.28f, cy + r * 0.36f, cx + r * 0.06f, cy + r * 0.36f, 1.3f, rgba);
            break;
        case 17: // Eye / Ask Screen
            jgpu_draw_rounded_rect(ctx, cx - r * 0.78f, cy - r * 0.42f, r * 1.56f, r * 0.84f, r * 0.42f, 0, rgba, 1.45f);
            jgpu_draw_circle(ctx, cx, cy, r * 0.24f, rgba, 0, 0);
            break;
        case 18: // Minimize horizontal bar (exact v2.4.1 dash)
            jgpu_draw_line(ctx, cx - r * 0.55f, cy, cx + r * 0.55f, cy, 1.85f, rgba);
            break;
        case 19: // Drop File / Upload
            jgpu_draw_line(ctx, cx, cy + r * 0.32f, cx, cy - r * 0.54f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.34f, cy - r * 0.22f, cx, cy - r * 0.56f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.34f, cy - r * 0.22f, cx, cy - r * 0.56f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.58f, cy + r * 0.62f, cx + r * 0.58f, cy + r * 0.62f, 1.6f, rgba);
            break;
        case 20: { // Shield / Permission Gate
            ComPtr<ID2D1PathGeometry> g;
            if (SUCCEEDED(ctx->d2d_factory->CreatePathGeometry(&g))) {
                ComPtr<ID2D1GeometrySink> s;
                if (SUCCEEDED(g->Open(&s))) {
                    s->BeginFigure(D2D1::Point2F(cx, cy - r * 0.76f), D2D1_FIGURE_BEGIN_HOLLOW);
                    s->AddLine(D2D1::Point2F(cx + r * 0.62f, cy - r * 0.44f));
                    s->AddLine(D2D1::Point2F(cx + r * 0.56f, cy + r * 0.16f));
                    s->AddLine(D2D1::Point2F(cx, cy + r * 0.76f));
                    s->AddLine(D2D1::Point2F(cx - r * 0.56f, cy + r * 0.16f));
                    s->AddLine(D2D1::Point2F(cx - r * 0.62f, cy - r * 0.44f));
                    s->EndFigure(D2D1_FIGURE_END_CLOSED);
                    s->Close();
                    ctx->d2d_ctx->DrawGeometry(g.Get(), ctx->solid_brush.Get(), 1.55f, ctx->round_stroke.Get());
                }
            }
            jgpu_draw_line(ctx, cx, cy - r * 0.22f, cx, cy + r * 0.14f, 1.6f, rgba);
            jgpu_draw_circle(ctx, cx, cy + r * 0.36f, 1.1f, rgba, 0, 0);
            break;
        }
        case 21: // Music Note
            jgpu_draw_line(ctx, cx - r * 0.22f, cy + r * 0.40f, cx - r * 0.22f, cy - r * 0.54f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.44f, cy + r * 0.26f, cx + r * 0.44f, cy - r * 0.64f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.22f, cy - r * 0.54f, cx + r * 0.44f, cy - r * 0.64f, 2.0f, rgba);
            jgpu_draw_circle(ctx, cx - r * 0.40f, cy + r * 0.46f, r * 0.22f, rgba, 0, 0);
            jgpu_draw_circle(ctx, cx + r * 0.26f, cy + r * 0.34f, r * 0.22f, rgba, 0, 0);
            break;
        case 22: // Cloud
        case 23: { // Rain (cloud + drops)
            float cyc = icon_id == 23 ? cy - r * 0.22f : cy;
            jgpu_draw_circle(ctx, cx - r * 0.34f, cyc + r * 0.10f, r * 0.34f, 0, rgba, 1.5f);
            jgpu_draw_circle(ctx, cx + r * 0.10f, cyc - r * 0.12f, r * 0.46f, 0, rgba, 1.5f);
            jgpu_draw_circle(ctx, cx + r * 0.52f, cyc + r * 0.14f, r * 0.30f, 0, rgba, 1.5f);
            ctx->solid_brush->SetColor(D2D1::ColorF(0, 0, 0, 0));
            if (icon_id == 23) {
                jgpu_draw_line(ctx, cx - r * 0.40f, cy + r * 0.36f, cx - r * 0.50f, cy + r * 0.74f, 1.5f, rgba);
                jgpu_draw_line(ctx, cx, cy + r * 0.36f, cx - r * 0.10f, cy + r * 0.74f, 1.5f, rgba);
                jgpu_draw_line(ctx, cx + r * 0.40f, cy + r * 0.36f, cx + r * 0.30f, cy + r * 0.74f, 1.5f, rgba);
            }
            break;
        }
        case 24: { // Sun (filled core + 8 crisp rays matching v2.4.1 screenshot)
            jgpu_draw_circle(ctx, cx, cy, r * 0.38f, rgba, 0, 0.0f);
            for (int i = 0; i < 8; ++i) {
                float a = i * PI_F * 0.25f;
                jgpu_draw_line(ctx, cx + std::cos(a) * r * 0.62f, cy + std::sin(a) * r * 0.62f,
                               cx + std::cos(a) * r * 0.92f, cy + std::sin(a) * r * 0.92f, 1.45f, rgba);
            }
            break;
        }
        case 25: // Calendar
            jgpu_draw_rounded_rect(ctx, cx - r * 0.74f, cy - r * 0.62f, r * 1.48f, r * 1.4f, 3.0f, 0, rgba, 1.5f);
            jgpu_draw_line(ctx, cx - r * 0.74f, cy - r * 0.20f, cx + r * 0.74f, cy - r * 0.20f, 1.4f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.36f, cy - r * 0.82f, cx - r * 0.36f, cy - r * 0.46f, 1.5f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.36f, cy - r * 0.82f, cx + r * 0.36f, cy - r * 0.46f, 1.5f, rgba);
            break;
        case 26: // Arrow Up (send)
            jgpu_draw_line(ctx, cx, cy + r * 0.56f, cx, cy - r * 0.56f, 1.8f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.46f, cy - r * 0.10f, cx, cy - r * 0.58f, 1.8f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.46f, cy - r * 0.10f, cx, cy - r * 0.58f, 1.8f, rgba);
            break;
        case 27: // Document
            jgpu_draw_rounded_rect(ctx, cx - r * 0.56f, cy - r * 0.72f, r * 1.12f, r * 1.44f, 2.5f, 0, rgba, 1.5f);
            jgpu_draw_line(ctx, cx - r * 0.28f, cy - r * 0.18f, cx + r * 0.28f, cy - r * 0.18f, 1.3f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.28f, cy + r * 0.12f, cx + r * 0.28f, cy + r * 0.12f, 1.3f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.28f, cy + r * 0.42f, cx + r * 0.08f, cy + r * 0.42f, 1.3f, rgba);
            break;
        case 28: // Image
            jgpu_draw_rounded_rect(ctx, cx - r * 0.74f, cy - r * 0.60f, r * 1.48f, r * 1.2f, 3.0f, 0, rgba, 1.5f);
            jgpu_draw_circle(ctx, cx - r * 0.30f, cy - r * 0.16f, r * 0.14f, rgba, 0, 0);
            jgpu_draw_line(ctx, cx - r * 0.62f, cy + r * 0.46f, cx - r * 0.10f, cy + r * 0.04f, 1.5f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.10f, cy + r * 0.04f, cx + r * 0.62f, cy + r * 0.46f, 1.5f, rgba);
            break;
        case 29: // Code </>
            jgpu_draw_line(ctx, cx - r * 0.30f, cy - r * 0.40f, cx - r * 0.72f, cy, 1.6f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.72f, cy, cx - r * 0.30f, cy + r * 0.40f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.30f, cy - r * 0.40f, cx + r * 0.72f, cy, 1.6f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.72f, cy, cx + r * 0.30f, cy + r * 0.40f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.10f, cy - r * 0.54f, cx - r * 0.10f, cy + r * 0.54f, 1.5f, rgba);
            break;
        case 30: // Return key
            jgpu_draw_line(ctx, cx + r * 0.60f, cy - r * 0.50f, cx + r * 0.60f, cy + r * 0.10f, 1.5f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.60f, cy + r * 0.10f, cx - r * 0.50f, cy + r * 0.10f, 1.5f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.50f, cy + r * 0.10f, cx - r * 0.12f, cy - r * 0.26f, 1.5f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.50f, cy + r * 0.10f, cx - r * 0.12f, cy + r * 0.46f, 1.5f, rgba);
            break;
        case 31: { // Bento 2x2 grid
            float s = r * 0.62f;
            float g = r * 0.12f;
            jgpu_draw_rounded_rect(ctx, cx - g - s, cy - g - s, s, s, 1.6f, rgba, 0, 0);
            jgpu_draw_rounded_rect(ctx, cx + g,     cy - g - s, s, s, 1.6f, rgba, 0, 0);
            jgpu_draw_rounded_rect(ctx, cx - g - s, cy + g,     s, s, 1.6f, rgba, 0, 0);
            jgpu_draw_rounded_rect(ctx, cx + g,     cy + g,     s, s, 1.6f, rgba, 0, 0);
            break;
        }
        case 32: { // Hub (3-node graph matching v2.4.1 header icon)
            float cr = r * 0.24f;
            jgpu_draw_line(ctx, cx - r * 0.50f, cy - r * 0.44f, cx, cy, 1.4f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.50f, cy - r * 0.44f, cx, cy, 1.4f, rgba);
            jgpu_draw_line(ctx, cx, cy, cx, cy + r * 0.62f, 1.4f, rgba);
            jgpu_draw_circle(ctx, cx, cy, cr, 0, rgba, 1.45f);
            jgpu_draw_circle(ctx, cx - r * 0.56f, cy - r * 0.50f, r * 0.18f, 0, rgba, 1.35f);
            jgpu_draw_circle(ctx, cx + r * 0.56f, cy - r * 0.50f, r * 0.18f, 0, rgba, 1.35f);
            jgpu_draw_circle(ctx, cx, cy + r * 0.68f, r * 0.18f, 0, rgba, 1.35f);
            break;
        }
        case 33: { // Pin (thumbtack matching v2.4.1 header icon)
            jgpu_draw_line(ctx, cx - r * 0.36f, cy - r * 0.68f, cx + r * 0.36f, cy - r * 0.68f, 1.45f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.28f, cy - r * 0.68f, cx - r * 0.22f, cy - r * 0.10f, 1.45f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.28f, cy - r * 0.68f, cx + r * 0.22f, cy - r * 0.10f, 1.45f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.22f, cy - r * 0.10f, cx - r * 0.52f, cy + r * 0.18f, 1.45f, rgba);
            jgpu_draw_line(ctx, cx + r * 0.22f, cy - r * 0.10f, cx + r * 0.52f, cy + r * 0.18f, 1.45f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.52f, cy + r * 0.18f, cx + r * 0.52f, cy + r * 0.18f, 1.45f, rgba);
            jgpu_draw_line(ctx, cx, cy + r * 0.18f, cx, cy + r * 0.78f, 1.45f, rgba);
            break;
        }
        case 34: { // Gear (settings)
            jgpu_draw_circle(ctx, cx, cy, r * 0.34f, 0, rgba, 1.45f);
            for (int i = 0; i < 8; ++i) {
                float a = i * PI_F * 0.25f;
                jgpu_draw_line(ctx, cx + std::cos(a) * r * 0.52f, cy + std::sin(a) * r * 0.52f,
                               cx + std::cos(a) * r * 0.78f, cy + std::sin(a) * r * 0.78f, 1.6f, rgba);
            }
            break;
        }
        case 35: { // Lyrics (3 staggered horizontal lines matching Now Playing 4th button)
            jgpu_draw_line(ctx, cx - r * 0.64f, cy - r * 0.44f, cx + r * 0.64f, cy - r * 0.44f, 1.6f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.64f, cy,             cx + r * 0.42f, cy,             1.6f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.64f, cy + r * 0.44f, cx + r * 0.12f, cy + r * 0.44f, 1.6f, rgba);
            break;
        }
        case 36: { // Tasks (rounded square + inner checkmark)
            jgpu_draw_rounded_rect(ctx, cx - r * 0.72f, cy - r * 0.72f, r * 1.44f, r * 1.44f, 3.0f, 0, rgba, 1.45f);
            jgpu_draw_line(ctx, cx - r * 0.34f, cy + r * 0.02f, cx - r * 0.06f, cy + r * 0.28f, 1.55f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.06f, cy + r * 0.28f, cx + r * 0.38f, cy - r * 0.26f, 1.55f, rgba);
            break;
        }
        case 37: { // Focus target (circle + inner dot)
            jgpu_draw_circle(ctx, cx, cy, r * 0.70f, 0, rgba, 1.5f);
            jgpu_draw_circle(ctx, cx, cy, r * 0.26f, rgba, 0, 0.0f);
            break;
        }
        case 38: { // Back chevron <
            jgpu_draw_line(ctx, cx + r * 0.26f, cy - r * 0.52f, cx - r * 0.30f, cy, 1.75f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.30f, cy, cx + r * 0.26f, cy + r * 0.52f, 1.75f, rgba);
            break;
        }
        case 39: { // Send (paper plane)
            ComPtr<ID2D1PathGeometry> g;
            if (SUCCEEDED(ctx->d2d_factory->CreatePathGeometry(&g))) {
                ComPtr<ID2D1GeometrySink> s;
                if (SUCCEEDED(g->Open(&s))) {
                    s->BeginFigure(D2D1::Point2F(cx + r * 0.72f, cy - r * 0.70f), D2D1_FIGURE_BEGIN_HOLLOW);
                    s->AddLine(D2D1::Point2F(cx + r * 0.16f, cy + r * 0.72f));
                    s->AddLine(D2D1::Point2F(cx - r * 0.14f, cy + r * 0.12f));
                    s->AddLine(D2D1::Point2F(cx - r * 0.74f, cy - r * 0.16f));
                    s->EndFigure(D2D1_FIGURE_END_CLOSED);
                    s->Close();
                    ctx->d2d_ctx->DrawGeometry(g.Get(), ctx->solid_brush.Get(), 1.45f, ctx->round_stroke.Get());
                }
            }
            jgpu_draw_line(ctx, cx + r * 0.68f, cy - r * 0.66f, cx - r * 0.12f, cy + r * 0.12f, 1.35f, rgba);
            break;
        }
        case 40: { // QR icon
            float s = r * 0.56f;
            jgpu_draw_rounded_rect(ctx, cx - r * 0.74f, cy - r * 0.74f, s, s, 1.2f, 0, rgba, 1.35f);
            jgpu_draw_rounded_rect(ctx, cx + r * 0.18f, cy - r * 0.74f, s, s, 1.2f, 0, rgba, 1.35f);
            jgpu_draw_rounded_rect(ctx, cx - r * 0.74f, cy + r * 0.18f, s, s, 1.2f, 0, rgba, 1.35f);
            jgpu_draw_rounded_rect(ctx, cx + r * 0.22f, cy + r * 0.22f, r * 0.24f, r * 0.24f, 0.8f, rgba, 0, 0);
            jgpu_draw_rounded_rect(ctx, cx + r * 0.52f, cy + r * 0.52f, r * 0.24f, r * 0.24f, 0.8f, rgba, 0, 0);
            break;
        }
        case 41: { // Spotify badge (green disc + 3 curved dark waves)
            jgpu_draw_circle(ctx, cx, cy, r * 0.86f, 0x30D158FF, 0, 0.0f);
            jgpu_draw_line(ctx, cx - r * 0.42f, cy - r * 0.24f, cx + r * 0.42f, cy - r * 0.16f, 1.4f, 0x0B0B0DFF);
            jgpu_draw_line(ctx, cx - r * 0.34f, cy + r * 0.04f, cx + r * 0.34f, cy + r * 0.10f, 1.3f, 0x0B0B0DFF);
            jgpu_draw_line(ctx, cx - r * 0.26f, cy + r * 0.30f, cx + r * 0.26f, cy + r * 0.34f, 1.2f, 0x0B0B0DFF);
            break;
        }
        case 42: { // Trash
            jgpu_draw_line(ctx, cx - r * 0.64f, cy - r * 0.44f, cx + r * 0.64f, cy - r * 0.44f, 1.45f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.22f, cy - r * 0.70f, cx + r * 0.22f, cy - r * 0.70f, 1.45f, rgba);
            jgpu_draw_rounded_rect(ctx, cx - r * 0.48f, cy - r * 0.44f, r * 0.96f, r * 1.14f, 2.0f, 0, rgba, 1.4f);
            break;
        }
        case 43: { // Search
            jgpu_draw_circle(ctx, cx - r * 0.14f, cy - r * 0.14f, r * 0.52f, 0, rgba, 1.55f);
            jgpu_draw_line(ctx, cx + r * 0.24f, cy + r * 0.24f, cx + r * 0.70f, cy + r * 0.70f, 1.65f, rgba);
            break;
        }
        case 44: { // ChevronDown
            jgpu_draw_line(ctx, cx - r * 0.44f, cy - r * 0.18f, cx, cy + r * 0.26f, 1.65f, rgba);
            jgpu_draw_line(ctx, cx, cy + r * 0.26f, cx + r * 0.44f, cy - r * 0.18f, 1.65f, rgba);
            break;
        }
        case 45: { // Checkmark
            jgpu_draw_line(ctx, cx - r * 0.48f, cy + r * 0.02f, cx - r * 0.12f, cy + r * 0.38f, 1.85f, rgba);
            jgpu_draw_line(ctx, cx - r * 0.12f, cy + r * 0.38f, cx + r * 0.52f, cy - r * 0.38f, 1.85f, rgba);
            break;
        }
        case 46: { // Spark4 (4-point diamond star matching v2.4.1 header icon & Summarize!)
            ComPtr<ID2D1PathGeometry> g;
            if (SUCCEEDED(ctx->d2d_factory->CreatePathGeometry(&g))) {
                ComPtr<ID2D1GeometrySink> s;
                if (SUCCEEDED(g->Open(&s))) {
                    float d = r * 0.80f;
                    float m = r * 0.24f;
                    s->BeginFigure(D2D1::Point2F(cx, cy - d), D2D1_FIGURE_BEGIN_FILLED);
                    s->AddLine(D2D1::Point2F(cx + m, cy - m));
                    s->AddLine(D2D1::Point2F(cx + d, cy));
                    s->AddLine(D2D1::Point2F(cx + m, cy + m));
                    s->AddLine(D2D1::Point2F(cx, cy + d));
                    s->AddLine(D2D1::Point2F(cx - m, cy + m));
                    s->AddLine(D2D1::Point2F(cx - d, cy));
                    s->AddLine(D2D1::Point2F(cx - m, cy - m));
                    s->EndFigure(D2D1_FIGURE_END_CLOSED);
                    s->Close();
                    ctx->d2d_ctx->FillGeometry(g.Get(), ctx->solid_brush.Get());
                }
            }
            break;
        }
        case 47: { // Stop (rounded stop square for End Focus)
            float s = r * 1.18f;
            jgpu_draw_rounded_rect(ctx, cx - s * 0.5f, cy - s * 0.5f, s, s, 2.2f, rgba, 0, 0.0f);
            break;
        }
        default:
            break;
    }
}

} // extern "C"
