//! 4-Tab Apple HIG Settings Studio (tonal elevation, dynamic per-tab height):
//!   Tab 0: General (Profile & AI Keys + Features & System)
//!   Tab 1: Customize (Surface & Palette, Shape/Motion/Behavior, Display & Interaction w/ scroll fade)
//!   Tab 2: Keybinds (10 interactive global shortcut cards rendered as distinct keycap chips)
//!   Tab 3: Updates (Hero release status card, disabled Install when Up to date, 30m default cadence)

use std::time::Instant;

use crate::ffi::{rgba, with_alpha, AlignH, AlignV, GpuRenderer, Icon, Rect};
use crate::prefs::{rgb_hex, AnimSpeed, ThemePreset, ACCENT_SWATCHES};
use crate::theme_tokens;
use crate::ui::{
    ActiveInput, HitKind, HitZone, NotchUi, SliderKind, COL_AMBER, COL_GREEN, COL_MUTED,
    COL_PRIMARY, COL_SECONDARY, FL_DISPLAY, FL_TABULAR,
};

impl NotchUi {
    pub(crate) fn draw_settings_studio(&mut self, gfx: &mut GpuRenderer, a: f32, mx: f32, my: f32) {
        let cx = self.center_x();
        let w = self.cur_w;
        let h = self.cur_h;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = theme_tokens::SPACE_LG; // 16px matching Expanded HUD & Dropzone
        let al = move |c: u32| with_alpha(c, a);
        let top_hl = self.prefs.customization.top_highlight_col();

        // --- HEADER: < Home | [General | Customize | Keybinds | Updates] | v3.0.0  [×] ---
        let hdr_y = 14.0;
        self.draw_home_pill(gfx, left + pad, hdr_y, a, mx, my);

        let tabs = ["General", "Customize", "Keybinds", "Updates"];
        let seg_w = 276.0;
        let seg_r = Rect::new(cx - seg_w * 0.5, hdr_y, seg_w, theme_tokens::HEADER_H);
        gfx.draw_rounded_rect(seg_r, theme_tokens::RADIUS_MD, al(theme_tokens::FILL_SUBTLE), 0, 0.0);
        let tw = (seg_w - 8.0) / 4.0;
        let pill_x = seg_r.x + 2.0 + self.settings_tab_pill_spr.value.clamp(0.0, 3.0) * (tw + 1.3);
        gfx.draw_elevated_card(Rect::new(pill_x, seg_r.y + 2.0, tw, 24.0), 9.0, al(theme_tokens::FILL_ACTIVE), al(top_hl));
        for (i, lbl) in tabs.iter().enumerate() {
            let tr = Rect::new(seg_r.x + 2.0 + i as f32 * (tw + 1.3), seg_r.y + 2.0, tw, 24.0);
            let act = self.settings_tab == i;
            let hv = tr.contains(mx, my);
            if !act && hv {
                gfx.draw_rounded_rect(tr, 9.0, al(theme_tokens::FILL_HOVER), 0, 0.0);
            }
            gfx.draw_text(
                tr,
                lbl,
                theme_tokens::TYPE_CAPTION,
                600,
                al(if act { COL_PRIMARY } else if hv { rgba(255, 255, 255, 224) } else { COL_SECONDARY }),
                AlignH::Center,
                AlignV::Center,
                0,
                0.0,
            );
            self.hits.push(HitZone { rect: tr, kind: HitKind::SettingsTab(i) });
        }

        // Right: muted plain-text version readout (non-interactive look) + close X
        let ver_r = Rect::new(right - pad - 84.0, hdr_y, 50.0, theme_tokens::HEADER_H);
        gfx.draw_text(
            ver_r,
            crate::updater::CURRENT_VERSION,
            theme_tokens::TYPE_MICRO,
            500,
            al(COL_MUTED),
            AlignH::Right,
            AlignV::Center,
            FL_DISPLAY | FL_TABULAR,
            0.0,
        );
        self.draw_close_circle(gfx, right - pad - 26.0, hdr_y + 1.0, a, mx, my);

        let body = Rect::new(left + pad, 52.0, w - pad * 2.0, h - 68.0);
        if self.prefs.customization.micro_morphs && self.settings_tab_state.animating {
            let ts = self.settings_tab_state;
            gfx.push_rounded_clip(body, 0.0);
            if let Some(prev_t) = ts.outgoing_tab {
                let oa = a * ts.outgoing_alpha;
                if oa > 0.02 {
                    let hits_before = self.hits.len();
                    gfx.push_transform(ts.outgoing_dx, 0.0, 1.0, 1.0, cx, body.y + body.h * 0.5);
                    self.draw_settings_tab_body(prev_t, gfx, body, oa, -9999.0, -9999.0);
                    gfx.pop_transform();
                    self.hits.truncate(hits_before);
                }
            }
            let ia = a * ts.incoming_alpha;
            if ia > 0.02 {
                gfx.push_transform(ts.incoming_dx, 0.0, 1.0, 1.0, cx, body.y + body.h * 0.5);
                self.draw_settings_tab_body(self.settings_tab, gfx, body, ia, mx, my);
                gfx.pop_transform();
            }
            gfx.pop_clip();
        } else {
            self.draw_settings_tab_body(self.settings_tab, gfx, body, a, mx, my);
        }
    }

    fn draw_settings_tab_body(&mut self, tab: usize, gfx: &mut GpuRenderer, body: Rect, a: f32, mx: f32, my: f32) {
        match tab {
            0 => self.draw_settings_general(gfx, body, a, mx, my),
            1 => self.draw_settings_customize(gfx, body, a, mx, my),
            2 => self.draw_settings_keybinds(gfx, body, a, mx, my),
            _ => self.draw_settings_updates(gfx, body, a, mx, my),
        }
    }

    // ==================== TAB 0: GENERAL ====================
    fn draw_settings_general(&mut self, gfx: &mut GpuRenderer, body: Rect, a: f32, mx: f32, my: f32) {
        let al = move |c: u32| with_alpha(c, a);
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let row_bg = self.prefs.customization.row_col();
        let row_hv = self.prefs.customization.row_hover_col();
        let accent = self.prefs.customization.accent_col();
        let inner_r = theme_tokens::RADIUS_CARD;
        let gap = theme_tokens::SPACE_MD;
        let lw = (body.w - gap) * 0.52;
        let rw = body.w - gap - lw;
        let lcard = Rect::new(body.x, body.y, lw, body.h);
        let rcard = Rect::new(body.x + lw + gap, body.y, rw, body.h);

        // Left Card: Profile & Universal BYOK AI Provider (Local, OpenAI, Anthropic, Gemini, Groq, OpenRouter, Custom)
        gfx.draw_elevated_card(lcard, inner_r, al(card_bg), al(top_hl));
        theme_tokens::draw_section_header(
            gfx,
            Rect::new(lcard.x + 14.0, lcard.y + 12.0, 146.0, 14.0),
            "PROFILE & AI PROVIDER",
            a,
        );
        let prov = self.prefs.general.ai_provider;
        let prov_lbl = format!("AI: {}", prov.short_label());
        let prov_r = Rect::new(lcard.x + lcard.w - 130.0, lcard.y + 8.0, 116.0, 22.0);
        theme_tokens::draw_button(
            gfx,
            prov_r,
            &prov_lbl,
            Some(Icon::Spark4),
            theme_tokens::ButtonVariant::Tonal,
            prov_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone { rect: prov_r, kind: HitKind::CycleAiProvider });

        let fw2 = (lcard.w - 36.0) * 0.5;
        let name_val = self.prefs.general.user_name.clone();
        let city_val = self.prefs.general.city.clone();
        let model_val = self.prefs.general.ai_model.clone();
        let url_val = self.prefs.general.ai_base_url.clone();
        let key_val = self.prefs.general.ai_api_key.clone();
        let groq_val = self.prefs.general.groq_key.clone();

        self.draw_settings_input(gfx, Rect::new(lcard.x + 14.0, lcard.y + 34.0, fw2, 46.0), "Your Name", &name_val, "User", ActiveInput::SetName, false, None, a);
        self.draw_settings_input(gfx, Rect::new(lcard.x + 22.0 + fw2, lcard.y + 34.0, fw2, 46.0), "City (Weather)", &city_val, "Dhaka", ActiveInput::SetCity, false, None, a);

        self.draw_settings_input(
            gfx,
            Rect::new(lcard.x + 14.0, lcard.y + 88.0, fw2, 46.0),
            "Model ID",
            &model_val,
            prov.default_model(),
            ActiveInput::SetAiModel,
            false,
            None,
            a,
        );
        self.draw_settings_input(
            gfx,
            Rect::new(lcard.x + 22.0 + fw2, lcard.y + 88.0, fw2, 46.0),
            "API Base URL",
            &url_val,
            prov.default_base_url(),
            ActiveInput::SetAiBaseUrl,
            false,
            None,
            a,
        );
        let key_ph = if prov == crate::prefs::AiProvider::Local {
            "Optional for local models"
        } else {
            "Paste provider API key (BYOK)"
        };
        self.draw_settings_input(
            gfx,
            Rect::new(lcard.x + 14.0, lcard.y + 142.0, lcard.w - 28.0, 48.0),
            &format!("{} API Key", prov.short_label()),
            &key_val,
            key_ph,
            ActiveInput::SetAiKey,
            true,
            Some(prov == crate::prefs::AiProvider::Local || !key_val.trim().is_empty()),
            a,
        );
        self.draw_settings_input(
            gfx,
            Rect::new(lcard.x + 14.0, lcard.y + 198.0, lcard.w - 28.0, 48.0),
            "Groq Key (Optional Voice STT)",
            &groq_val,
            "Paste Groq key for Whisper voice",
            ActiveInput::SetGroq,
            true,
            Some(!groq_val.trim().is_empty()),
            a,
        );

        let save_r = Rect::new(lcard.x + 14.0, lcard.y + lcard.h - 42.0, 144.0, theme_tokens::BTN_SM);
        theme_tokens::draw_button(
            gfx,
            save_r,
            "Save Profile & AI",
            None,
            theme_tokens::ButtonVariant::Primary,
            save_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone { rect: save_r, kind: HitKind::SaveGeneralSettings });

        if let Some(u) = self.settings_saved_until {
            if Instant::now() < u {
                gfx.draw_text(
                    Rect::new(save_r.x + save_r.w + 10.0, save_r.y, 100.0, theme_tokens::BTN_SM),
                    "Saved",
                    theme_tokens::TYPE_CAPTION,
                    600,
                    al(COL_GREEN),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
            }
        }

        // Right Card: Features & System — scrollable viewport with spacious 30px rows (zero overflow!)
        gfx.draw_elevated_card(rcard, inner_r, al(card_bg), al(top_hl));
        theme_tokens::draw_section_header(
            gfx,
            Rect::new(rcard.x + 14.0, rcard.y + 12.0, 128.0, 14.0),
            "FEATURES & SYSTEM",
            a,
        );
        // Pluggable TTS Engine cycle pill (SAPI / Kokoro-82M / Edge Opt-in)
        let tts_lbl = format!("TTS: {}", self.prefs.general.tts_backend.label());
        let tts_r = Rect::new(rcard.x + rcard.w - 122.0, rcard.y + 8.0, 108.0, 22.0);
        theme_tokens::draw_button(
            gfx,
            tts_r,
            &tts_lbl,
            None,
            theme_tokens::ButtonVariant::Tonal,
            tts_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone { rect: tts_r, kind: HitKind::CycleTtsBackend });

        let toggles: [(&str, bool); 11] = [
            ("\"JARVIS\" Wake Word", self.prefs.general.wake_word),
            ("Live App Notifications", self.prefs.general.live_notifs),
            ("Auto-Duck Music", self.prefs.general.duck_audio),
            ("Spoken AI Replies", self.prefs.general.speak_reply),
            ("Start on Windows Boot", self.prefs.general.startup_boot),
            ("Streaming Agent & Stop", self.prefs.general.streaming_agent),
            ("Permission Gate (Safety)", self.prefs.general.permission_gate),
            ("Neural Wake Word (ONNX)", self.prefs.general.neural_wake_word),
            ("TTS Voice Barge-In", self.prefs.general.tts_barge_in),
            ("Live Activities Plugin API", self.prefs.general.live_activities_api),
            ("Mobile Companion v2 (HTTPS)", self.prefs.general.mobile_companion_v2),
        ];

        let list_vp = Rect::new(rcard.x + 10.0, rcard.y + 36.0, rcard.w - 20.0, rcard.h - 68.0);
        let row_h = theme_tokens::ROW_H;
        let row_gap = 6.0;
        let total_list_h = toggles.len() as f32 * (row_h + row_gap) + 4.0;
        let max_gen_scroll = (total_list_h - list_vp.h).max(0.0);
        self.gen_scroll_spr.target = self.gen_scroll_spr.target.clamp(0.0, max_gen_scroll);
        self.gen_scroll = self.gen_scroll.clamp(0.0, max_gen_scroll);

        gfx.push_rounded_clip(list_vp, 8.0);
        let hits_start = self.hits.len();
        for (i, (lbl, on)) in toggles.into_iter().enumerate() {
            let rr = Rect::new(
                list_vp.x + 2.0,
                list_vp.y - self.gen_scroll + i as f32 * (row_h + row_gap),
                list_vp.w - 10.0,
                row_h,
            );
            if rr.y + rr.h < list_vp.y || rr.y > list_vp.y + list_vp.h {
                continue;
            }
            let hv = rr.contains(mx, my) && list_vp.contains(mx, my);
            gfx.draw_rounded_rect(rr, theme_tokens::RADIUS_SM + 2.0, al(if hv { row_hv } else { row_bg }), 0, 0.0);
            gfx.draw_text(
                Rect::new(rr.x + 10.0, rr.y, rr.w - 50.0, rr.h),
                lbl,
                theme_tokens::TYPE_BODY,
                500,
                al(COL_PRIMARY),
                AlignH::Left,
                AlignV::Center,
                0,
                0.0,
            );
            // Perfectly vertically centered 16px iOS switch inside 30px row!
            self.draw_ios_switch(gfx, 100 + i as u32, rr.x + rr.w - 38.0, rr.y + (row_h - 16.0) * 0.5, on, a);
            let vis_top = rr.y.max(list_vp.y);
            let vis_bot = (rr.y + rr.h).min(list_vp.y + list_vp.h);
            if vis_bot > vis_top + 4.0 {
                self.hits.push(HitZone {
                    rect: Rect::new(rr.x, vis_top, rr.w, vis_bot - vis_top),
                    kind: HitKind::ToggleGeneralBool(i),
                });
            }
        }
        let _ = hits_start;

        // Scroll-edge dissolves + subtle scrollbar thumb
        let card_base = self.prefs.customization.card_col() & 0xFFFF_FF00;
        let fade_opaque = with_alpha(card_base | 0xFF, 0.94 * a);
        let fade_clear = card_base;
        if self.gen_scroll < max_gen_scroll - 1.0 {
            gfx.draw_v_fade(
                Rect::new(list_vp.x, list_vp.y + list_vp.h - 22.0, list_vp.w, 22.0),
                fade_clear,
                fade_opaque,
            );
        }
        if self.gen_scroll > 1.0 {
            gfx.draw_v_fade(
                Rect::new(list_vp.x, list_vp.y, list_vp.w, 16.0),
                fade_opaque,
                fade_clear,
            );
        }
        if max_gen_scroll > 1.0 {
            let track_h = list_vp.h - 8.0;
            let thumb_h = (track_h * (list_vp.h / total_list_h)).clamp(24.0, track_h);
            let frac = (self.gen_scroll / max_gen_scroll).clamp(0.0, 1.0);
            let ty = list_vp.y + 4.0 + frac * (track_h - thumb_h);
            gfx.draw_rounded_rect(
                Rect::new(list_vp.x + list_vp.w - 4.0, ty, 3.0, thumb_h),
                1.5,
                al(rgba(255, 255, 255, 64)),
                0,
                0.0,
            );
        }
        gfx.pop_clip();

        gfx.draw_text(
            Rect::new(rcard.x + 14.0, rcard.y + rcard.h - 24.0, rcard.w - 28.0, 16.0),
            "Scroll for all toggles · Auto-saves to prefs.json",
            theme_tokens::TYPE_MICRO,
            400,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_settings_input(
        &mut self,
        gfx: &mut GpuRenderer,
        r: Rect,
        label: &str,
        value: &str,
        placeholder: &str,
        target: ActiveInput,
        mask: bool,
        key_ok: Option<bool>,
        a: f32,
    ) {
        let al = move |c: u32| with_alpha(c, a);
        let accent = self.prefs.customization.accent_col();
        gfx.draw_text(
            Rect::new(r.x, r.y, r.w - 52.0, 15.0),
            label,
            10.5,
            500,
            al(COL_SECONDARY),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        if let Some(ok) = key_ok {
            let pr = Rect::new(r.x + r.w - 48.0, r.y, 48.0, 15.0);
            gfx.draw_rounded_rect(
                pr,
                7.5,
                al(if ok { with_alpha(COL_GREEN, 0.16) } else { rgba(255, 255, 255, 16) }),
                0,
                0.0,
            );
            gfx.draw_text(
                pr,
                if ok { "Set" } else { "Not set" },
                9.5,
                600,
                al(if ok { COL_GREEN } else { COL_MUTED }),
                AlignH::Center,
                AlignV::Center,
                0,
                0.0,
            );
        }
        let box_r = Rect::new(r.x, r.y + 19.0, r.w, 28.0);
        let focused = self.active_input == target;
        // Crisp ring strictly when focused; recessed tonal fill otherwise
        gfx.draw_rounded_rect(
            box_r,
            10.0,
            al(rgba(0, 0, 0, 96)),
            al(if focused { accent } else { 0 }),
            if focused { 1.15 } else { 0.0 },
        );
        let masked: String;
        let show = if value.is_empty() {
            placeholder
        } else if mask && !focused {
            masked = "•".repeat(value.len().min(20));
            &masked
        } else {
            value
        };
        gfx.draw_text(
            Rect::new(box_r.x + 9.0, box_r.y, box_r.w - 18.0, box_r.h),
            show,
            11.5,
            400,
            al(if value.is_empty() { COL_MUTED } else { COL_PRIMARY }),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        self.hits.push(HitZone { rect: box_r, kind: HitKind::FocusInput(target) });
    }

    // ==================== TAB 1: FULL CUSTOMIZATION ====================
    fn draw_settings_customize(&mut self, gfx: &mut GpuRenderer, body: Rect, a: f32, mx: f32, my: f32) {
        let al = move |c: u32| with_alpha(c, a);
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let row_bg = self.prefs.customization.row_col();
        let row_hv = self.prefs.customization.row_hover_col();
        let accent = self.prefs.customization.accent_col();
        let inner_r = 16.0;

        let gap = 10.0;
        let top_h = 252.0;
        let bot_h = 278.0;
        let bottom_pad = 18.0;
        let total_content_h = top_h + gap + bot_h + bottom_pad;
        let max_scroll = (total_content_h - body.h).max(0.0);
        self.cust_scroll_spr.target = self.cust_scroll_spr.target.clamp(0.0, max_scroll);
        self.cust_scroll = self.cust_scroll.clamp(0.0, max_scroll);

        let hits_start = self.hits.len();
        gfx.push_rounded_clip(body, 14.0);
        let sy = body.y - self.cust_scroll;
        let cw = (body.w - gap) * 0.5;
        let lcard = Rect::new(body.x, sy, cw, top_h);
        let rcard = Rect::new(body.x + cw + gap, sy, cw, top_h);

        // --- LEFT CARD: SURFACE & PALETTE ---
        gfx.draw_elevated_card(lcard, inner_r, al(card_bg), al(top_hl));
        gfx.draw_text(
            Rect::new(lcard.x + 12.0, lcard.y + 10.0, lcard.w - 24.0, 14.0),
            "SURFACE & PALETTE",
            10.0,
            600,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            0,
            0.06,
        );

        // Glass Theme 4 chips (borderless inactive, crisp ring strictly on active selection)
        gfx.draw_text(Rect::new(lcard.x + 12.0, lcard.y + 27.0, 120.0, 14.0), "Glass Theme", 11.0, 500, al(COL_SECONDARY), AlignH::Left, AlignV::Center, 0, 0.0);
        let chip_w = (lcard.w - 24.0 - 12.0) / 4.0;
        for (i, preset) in ThemePreset::ALL.iter().enumerate() {
            let cr = Rect::new(lcard.x + 12.0 + i as f32 * (chip_w + 4.0), lcard.y + 44.0, chip_w, 24.0);
            let act = self.prefs.customization.theme == *preset;
            let hv = cr.contains(mx, my) && body.contains(mx, my);
            gfx.draw_rounded_rect(
                cr,
                9.0,
                al(if act { with_alpha(accent, 0.20) } else if hv { row_hv } else { row_bg }),
                al(if act { accent } else { 0 }),
                if act { 1.1 } else { 0.0 },
            );
            gfx.draw_text(cr, preset.label(), 10.0, 500, al(if act || hv { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
            if cr.y + cr.h > body.y && cr.y < body.y + body.h {
                self.hits.push(HitZone { rect: cr, kind: HitKind::SelectTheme(*preset) });
            }
        }

        // Accent Color + hex + 7 swatches + '+' custom
        let acc_hex = rgb_hex(self.prefs.customization.accent_rgb);
        gfx.draw_text(Rect::new(lcard.x + 12.0, lcard.y + 74.0, 120.0, 14.0), "Accent Color", 11.0, 500, al(COL_SECONDARY), AlignH::Left, AlignV::Center, 0, 0.0);
        gfx.draw_text(Rect::new(lcard.x + lcard.w - 78.0, lcard.y + 74.0, 66.0, 14.0), &acc_hex, 10.5, 600, al(COL_PRIMARY), AlignH::Right, AlignV::Center, FL_DISPLAY | FL_TABULAR, 0.0);

        for (i, rgb) in ACCENT_SWATCHES.iter().enumerate() {
            let sx = lcard.x + 23.0 + i as f32 * 28.0;
            let scy = lcard.y + 101.0;
            let act = self.prefs.customization.accent_rgb == *rgb;
            gfx.draw_circle(sx, scy, 11.0, al(rgba(rgb[0], rgb[1], rgb[2], 255)), al(if act { COL_PRIMARY } else { 0 }), if act { 2.0 } else { 0.0 });
            if scy + 12.0 > body.y && scy - 12.0 < body.y + body.h {
                self.hits.push(HitZone { rect: Rect::new(sx - 12.0, scy - 12.0, 24.0, 24.0), kind: HitKind::SelectAccent(*rgb) });
            }
        }
        let plus_cx = lcard.x + 23.0 + 7.0 * 28.0;
        let plus_cy = lcard.y + 101.0;
        gfx.draw_circle(plus_cx, plus_cy, 11.0, al(rgba(255, 255, 255, 16)), 0, 0.0);
        gfx.draw_text(Rect::new(plus_cx - 10.0, plus_cy - 11.0, 20.0, 22.0), "+", 13.0, 600, al(COL_SECONDARY), AlignH::Center, AlignV::Center, 0, 0.0);
        if plus_cy + 12.0 > body.y && plus_cy - 12.0 < body.y + body.h {
            self.hits.push(HitZone { rect: Rect::new(plus_cx - 12.0, plus_cy - 12.0, 24.0, 24.0), kind: HitKind::CycleAccentCustom });
        }

        // Custom Surface Tint
        let surf_hex = rgb_hex(self.prefs.customization.surface_rgb);
        gfx.draw_text(Rect::new(lcard.x + 12.0, lcard.y + 120.0, 140.0, 22.0), "Custom Surface Tint", 11.0, 500, al(COL_SECONDARY), AlignH::Left, AlignV::Center, 0, 0.0);
        let st_r = Rect::new(lcard.x + lcard.w - 94.0, lcard.y + 120.0, 82.0, 22.0);
        gfx.draw_rounded_rect(st_r, 8.0, al(if st_r.contains(mx, my) { row_hv } else { row_bg }), 0, 0.0);
        let srgb = self.prefs.customization.surface_rgb;
        gfx.draw_rounded_rect(Rect::new(st_r.x + 5.0, st_r.y + 4.0, 14.0, 14.0), 4.0, al(rgba(srgb[0], srgb[1], srgb[2], 255)), al(rgba(255, 255, 255, 42)), 1.0);
        gfx.draw_text(Rect::new(st_r.x + 22.0, st_r.y, 56.0, 22.0), &surf_hex, 10.5, 600, al(COL_PRIMARY), AlignH::Left, AlignV::Center, FL_DISPLAY | FL_TABULAR, 0.0);
        if st_r.y + st_r.h > body.y && st_r.y < body.y + body.h {
            self.hits.push(HitZone { rect: st_r, kind: HitKind::CycleSurfaceCustom });
        }

        // 3 Sliders: Glass Opacity, Shell Rim, Album Art Tint
        let go_pct = ((self.prefs.customization.glass_opacity - 0.70) / 0.30).clamp(0.0, 1.0);
        let bo_pct = (self.prefs.customization.border_opacity / 0.30).clamp(0.0, 1.0);
        let at_pct = self.prefs.customization.album_tint.clamp(0.0, 1.0);
        self.draw_labeled_slider(gfx, lcard.x + 12.0, lcard.y + 149.0, lcard.w - 24.0, "Glass Opacity", &format!("{}%", (self.prefs.customization.glass_opacity * 100.0).round() as u32), go_pct, SliderKind::GlassOpacity, a);
        self.draw_labeled_slider(gfx, lcard.x + 12.0, lcard.y + 181.0, lcard.w - 24.0, "Outer Rim Opacity", &format!("{}%", (self.prefs.customization.border_opacity * 100.0).round() as u32), bo_pct, SliderKind::BorderOpacity, a);
        self.draw_labeled_slider(gfx, lcard.x + 12.0, lcard.y + 213.0, lcard.w - 24.0, "Album Art Tint", &format!("{}%", (self.prefs.customization.album_tint * 100.0).round() as u32), at_pct, SliderKind::AlbumTint, a);

        // --- RIGHT CARD: SHAPE, MOTION & BEHAVIOR ---
        gfx.draw_elevated_card(rcard, inner_r, al(card_bg), al(top_hl));
        gfx.draw_text(
            Rect::new(rcard.x + 12.0, rcard.y + 10.0, 180.0, 14.0),
            "SHAPE, MOTION & BEHAVIOR",
            10.0,
            600,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            0,
            0.06,
        );
        let rst_r = Rect::new(rcard.x + rcard.w - 58.0, rcard.y + 8.0, 46.0, 20.0);
        gfx.draw_rounded_rect(rst_r, 10.0, al(rgba(255, 255, 255, if rst_r.contains(mx, my) { 26 } else { 12 })), 0, 0.0);
        gfx.draw_text(rst_r, "Reset", 10.5, 500, al(if rst_r.contains(mx, my) { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
        if rst_r.y + rst_r.h > body.y && rst_r.y < body.y + body.h {
            self.hits.push(HitZone { rect: rst_r, kind: HitKind::ResetCustomize });
        }

        // 4 Sliders
        let pws = ((self.prefs.customization.pill_width_scale - 0.80) / 0.50).clamp(0.0, 1.0);
        let ph = ((self.prefs.customization.pill_height - 24.0) / 14.0).clamp(0.0, 1.0);
        let cr = ((self.prefs.customization.corner_radius - 16.0) / 20.0).clamp(0.0, 1.0);
        let xo = ((self.prefs.customization.x_offset + 300.0) / 600.0).clamp(0.0, 1.0);

        self.draw_labeled_slider(gfx, rcard.x + 12.0, rcard.y + 28.0, rcard.w - 24.0, "Pill Width Scale", &format!("{}%", (self.prefs.customization.pill_width_scale * 100.0).round() as u32), pws, SliderKind::PillWidthScale, a);
        self.draw_labeled_slider(gfx, rcard.x + 12.0, rcard.y + 58.0, rcard.w - 24.0, "Collapsed Pill Height", &format!("{}px", self.prefs.customization.pill_height.round() as u32), ph, SliderKind::PillHeight, a);
        self.draw_labeled_slider(gfx, rcard.x + 12.0, rcard.y + 88.0, rcard.w - 24.0, "Expanded Corner Radius", &format!("{}px", self.prefs.customization.corner_radius.round() as u32), cr, SliderKind::CornerRadius, a);
        self.draw_labeled_slider(gfx, rcard.x + 12.0, rcard.y + 118.0, rcard.w - 24.0, "Horizontal Offset", &format!("{}px", self.prefs.customization.x_offset.round() as i32), xo, SliderKind::XOffset, a);

        // Spring Motion Speed 4 chips
        gfx.draw_text(Rect::new(rcard.x + 12.0, rcard.y + 150.0, 160.0, 14.0), "Spring Motion Speed", 11.0, 500, al(COL_SECONDARY), AlignH::Left, AlignV::Center, 0, 0.0);
        for (i, spd) in AnimSpeed::ALL.iter().enumerate() {
            let sr = Rect::new(rcard.x + 12.0 + i as f32 * (chip_w + 4.0), rcard.y + 167.0, chip_w, 24.0);
            let act = self.prefs.customization.anim_speed == *spd;
            let hv = sr.contains(mx, my) && body.contains(mx, my);
            gfx.draw_rounded_rect(
                sr,
                9.0,
                al(if act { with_alpha(accent, 0.20) } else if hv { row_hv } else { row_bg }),
                al(if act { accent } else { 0 }),
                if act { 1.1 } else { 0.0 },
            );
            gfx.draw_text(sr, spd.label(), 10.0, 500, al(if act || hv { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
            if sr.y + sr.h > body.y && sr.y < body.y + body.h {
                self.hits.push(HitZone { rect: sr, kind: HitKind::SelectAnimSpeed(i) });
            }
        }

        // Default Focus Block 4 chips (15m, 25m, 45m, 60m)
        gfx.draw_text(Rect::new(rcard.x + 12.0, rcard.y + 198.0, 160.0, 14.0), "Default Focus Block", 11.0, 500, al(COL_SECONDARY), AlignH::Left, AlignV::Center, 0, 0.0);
        let fmins: [u32; 4] = [15, 25, 45, 60];
        for (i, m) in fmins.iter().enumerate() {
            let fr = Rect::new(rcard.x + 12.0 + i as f32 * (chip_w + 4.0), rcard.y + 215.0, chip_w, 24.0);
            let act = self.prefs.customization.focus_minutes == *m;
            let hv = fr.contains(mx, my) && body.contains(mx, my);
            gfx.draw_rounded_rect(
                fr,
                9.0,
                al(if act { with_alpha(accent, 0.20) } else if hv { row_hv } else { row_bg }),
                al(if act { accent } else { 0 }),
                if act { 1.1 } else { 0.0 },
            );
            gfx.draw_text(fr, &format!("{m}m"), 10.5, 500, al(if act || hv { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, FL_DISPLAY | FL_TABULAR, 0.0);
            if fr.y + fr.h > body.y && fr.y < body.y + body.h {
                self.hits.push(HitZone { rect: fr, kind: HitKind::SelectFocusMins(*m) });
            }
        }

        // --- BOTTOM FULL-WIDTH CARD: DISPLAY & INTERACTION (2-col grid of 7 iOS switches, generous bottom padding) ---
        let bot_y = sy + top_h + gap;
        let bot_card = Rect::new(body.x, bot_y, body.w, bot_h);
        gfx.draw_elevated_card(bot_card, inner_r, al(card_bg), al(top_hl));
        gfx.draw_text(
            Rect::new(bot_card.x + 12.0, bot_card.y + 10.0, 200.0, 14.0),
            "DISPLAY & INTERACTION",
            10.0,
            600,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            0,
            0.06,
        );
        // Fullscreen Mode selector pill (Hide / Passive Bar / Stay On Top)
        let fs_mode_lbl = format!("FS Mode: {}", self.prefs.customization.fullscreen_mode.label());
        let fs_r = Rect::new(bot_card.x + bot_card.w - 148.0, bot_card.y + 6.0, 136.0, 20.0);
        let fs_hv = fs_r.contains(mx, my) && body.contains(mx, my);
        gfx.draw_rounded_rect(fs_r, 8.0, al(if fs_hv { row_hv } else { row_bg }), 0, 0.0);
        gfx.draw_text(
            fs_r,
            &fs_mode_lbl,
            10.0,
            600,
            al(if fs_hv { COL_PRIMARY } else { COL_SECONDARY }),
            AlignH::Center,
            AlignV::Center,
            0,
            0.0,
        );
        if fs_r.y + fs_r.h > body.y && fs_r.y < body.y + body.h {
            self.hits.push(HitZone { rect: fs_r, kind: HitKind::CycleFullscreenMode });
        }

        let c = &self.prefs.customization;
        let ctogs: [(&str, bool); 14] = [
            ("24-Hour Clock", c.clock_24h),
            ("Show Weather in HUD", c.show_weather),
            ("Ambient Pill Clock", c.show_ambient_clock),
            ("Album Mesh Glow", c.show_album_glow),
            ("Hide in Fullscreen", c.fullscreen_hide),
            ("Auto-Tuck When Idle", c.auto_hide_idle),
            ("Sound Effects & Chimes", c.sound_effects),
            ("Event Fullscreen & Z-Order", c.win_event_fullscreen),
            ("Living Orb v2 (Spring States)", c.orb_v2),
            ("Micro-Morphs & Press Physics", c.micro_morphs),
            ("Adaptive OKLCH Tint (WCAG)", c.oklch_tint),
            ("Improved Obsidian Glass", c.improved_glass),
            ("Reduced Motion", c.reduced_motion),
            ("Per-App Context Morph", c.context_morph),
        ];
        let tw = (bot_card.w - 32.0) * 0.5;
        for (i, (lbl, on)) in ctogs.into_iter().enumerate() {
            let col = i % 2;
            let row = i / 2;
            let rr = Rect::new(
                bot_card.x + 12.0 + col as f32 * (tw + 8.0),
                bot_card.y + 30.0 + row as f32 * 34.0,
                tw,
                28.0,
            );
            let hv = rr.contains(mx, my) && body.contains(mx, my);
            gfx.draw_rounded_rect(rr, 10.0, al(if hv { row_hv } else { row_bg }), 0, 0.0);
            gfx.draw_text(
                Rect::new(rr.x + 10.0, rr.y, rr.w - 48.0, rr.h),
                lbl,
                11.5,
                500,
                al(COL_PRIMARY),
                AlignH::Left,
                AlignV::Center,
                0,
                0.0,
            );
            self.draw_ios_switch(gfx, 200 + i as u32, rr.x + rr.w - 37.0, rr.y + 6.0, on, a);
            let vis_top = rr.y.max(body.y);
            let vis_bot = (rr.y + rr.h).min(body.y + body.h);
            if vis_bot > vis_top + 4.0 {
                self.hits.push(HitZone {
                    rect: Rect::new(rr.x, vis_top, rr.w, vis_bot - vis_top),
                    kind: HitKind::ToggleCustBool(i),
                });
            }
        }

        // Subtle scroll-edge fades so overflowing toggle rows dissolve gracefully instead of hard-clipping
        let shell_base = self.prefs.customization.surface_col() & 0xFFFF_FF00;
        let fade_opaque = with_alpha(shell_base | 0xFF, 0.94 * a);
        let fade_clear = shell_base;
        if self.cust_scroll < max_scroll - 1.0 {
            gfx.draw_v_fade(
                Rect::new(body.x, body.y + body.h - 28.0, body.w, 28.0),
                fade_clear,
                fade_opaque,
            );
        }
        if self.cust_scroll > 1.0 {
            gfx.draw_v_fade(
                Rect::new(body.x, body.y, body.w, 18.0),
                fade_opaque,
                fade_clear,
            );
        }

        // Minimal macOS-style scroll indicator thumb
        if max_scroll > 1.0 {
            let track_h = body.h - 16.0;
            let thumb_h = (track_h * (body.h / total_content_h)).clamp(28.0, track_h);
            let frac = (self.cust_scroll / max_scroll).clamp(0.0, 1.0);
            let ty = body.y + 8.0 + frac * (track_h - thumb_h);
            gfx.draw_rounded_rect(
                Rect::new(body.x + body.w - 3.5, ty, 3.0, thumb_h),
                1.5,
                al(rgba(255, 255, 255, 58)),
                0,
                0.0,
            );
        }

        gfx.pop_clip();

        // Clamp every Customize hit zone strictly inside the scroll viewport so scrolled-off
        // sliders/chips can never intercept header tab clicks.
        let mut idx = hits_start;
        while idx < self.hits.len() {
            let r = self.hits[idx].rect;
            let top = r.y.max(body.y);
            let bot = (r.y + r.h).min(body.y + body.h);
            if bot <= top + 2.0 {
                self.hits.remove(idx);
            } else {
                self.hits[idx].rect.y = top;
                self.hits[idx].rect.h = bot - top;
                idx += 1;
            }
        }
    }

    // ==================== TAB 2: GLOBAL KEYBINDS (TIGHT LAYOUT + DISTINCT KEYCAP CHIPS) ====================
    fn draw_settings_keybinds(&mut self, gfx: &mut GpuRenderer, body: Rect, a: f32, mx: f32, my: f32) {
        let al = move |c: u32| with_alpha(c, a);
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let accent = self.prefs.customization.accent_col();

        let hint = if self.recording_kb.is_some() {
            "Press your new shortcut combination now · Esc to cancel · Backspace to disable"
        } else {
            "Click any shortcut to rebind · Esc to cancel · Backspace to disable"
        };
        gfx.draw_text(
            Rect::new(body.x + 2.0, body.y, body.w - 86.0, 20.0),
            hint,
            10.5,
            500,
            al(if self.recording_kb.is_some() { accent } else { COL_MUTED }),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        let rst_r = Rect::new(body.x + body.w - 64.0, body.y, 64.0, 20.0);
        gfx.draw_rounded_rect(rst_r, 10.0, al(rgba(255, 255, 255, if rst_r.contains(mx, my) { 26 } else { 12 })), 0, 0.0);
        gfx.draw_text(rst_r, "Reset All", 10.5, 500, al(if rst_r.contains(mx, my) { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
        self.hits.push(HitZone { rect: rst_r, kind: HitKind::ResetKeybinds });

        let items: [(&str, &str, usize); 10] = [
            ("HUD Dashboard", "Expand or collapse main notch", 0),
            ("Ask NotchFly", "Tap to ask via compact notch", 1),
            ("Spotlight Search", "Apps, math, currency & AI", 2),
            ("VoiceOS Dictation", "Toggle in-place voice typing", 3),
            ("Hold to Ask NotchFly", "Hold key to talk to NotchFly", 4),
            ("Re-Paste Transcript", "Paste last voice transcript", 5),
            ("Open Settings", "Jump directly to Settings", 6),
            ("AI Dropzone", "Open file drop & AI actions", 7),
            ("Quick Memo", "Open HUD inline memo bar", 8),
            ("Mute / Unmute Voice", "Toggle mic & wake listener", 9),
        ];

        let col_gap = 10.0;
        let row_gap = 7.0;
        let rw = (body.w - col_gap) * 0.5;
        let rh = 50.0;
        for (idx, (name, desc, slot)) in items.into_iter().enumerate() {
            let col = idx % 2;
            let row = idx / 2;
            let r = Rect::new(
                body.x + col as f32 * (rw + col_gap),
                body.y + 26.0 + row as f32 * (rh + row_gap),
                rw,
                rh,
            );
            let rec = slot != 4 && self.recording_kb == Some(slot);
            if rec {
                gfx.draw_rounded_rect(r, 12.0, al(card_bg), al(with_alpha(accent, 0.72)), 1.15);
            } else {
                gfx.draw_elevated_card(r, 12.0, al(card_bg), al(top_hl));
            }

            if slot == 4 {
                // Hold-to-Dictate Key tactile selector keycap
                let sel_r = Rect::new(r.x + r.w - 94.0, r.y + 13.0, 84.0, 24.0);
                let hv = sel_r.contains(mx, my);
                gfx.draw_rounded_rect(
                    sel_r,
                    6.0,
                    al(rgba(255, 255, 255, if hv { 30 } else { 18 })),
                    al(if hv { accent } else { rgba(255, 255, 255, 34) }),
                    1.0,
                );
                gfx.draw_text(
                    Rect::new(sel_r.x + 8.0, sel_r.y, sel_r.w - 22.0, sel_r.h),
                    self.prefs.keybinds.dictate_hold.label(),
                    10.5,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY,
                    0.0,
                );
                gfx.draw_icon(Icon::ChevronDown, sel_r.x + sel_r.w - 11.0, sel_r.y + 12.0, 9.0, al(COL_SECONDARY));
                self.hits.push(HitZone { rect: sel_r, kind: HitKind::CycleHoldKey });

                let text_w = r.w - 110.0;
                gfx.draw_text(Rect::new(r.x + 11.0, r.y + 8.0, text_w, 16.0), name, 11.5, 600, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);
                gfx.draw_text(Rect::new(r.x + 11.0, r.y + 26.0, text_w, 14.0), desc, 10.0, 400, al(COL_MUTED), AlignH::Left, AlignV::Center, 0, 0.0);
            } else {
                let val = self.prefs.keybinds.get_slot(slot).to_string();
                let group_r = self.draw_keycap_combo(gfx, r.x + r.w - 10.0, r.y + rh * 0.5, &val, rec, r.contains(mx, my), mx, my, a);
                let text_w = (group_r.x - r.x - 18.0).max(118.0);
                gfx.draw_text(Rect::new(r.x + 11.0, r.y + 8.0, text_w, 16.0), name, 11.5, 600, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);
                gfx.draw_text(Rect::new(r.x + 11.0, r.y + 26.0, text_w, 14.0), desc, 10.0, 400, al(COL_MUTED), AlignH::Left, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: group_r, kind: HitKind::RecordKeybind(slot) });
            }
        }
    }

    /// Render a shortcut binding as distinct tactile keycap chips (e.g., `[Ctrl] + [/]`).
    #[allow(clippy::too_many_arguments)]
    fn draw_keycap_combo(
        &self,
        gfx: &mut GpuRenderer,
        right_x: f32,
        center_y: f32,
        combo: &str,
        recording: bool,
        row_hovered: bool,
        mx: f32,
        my: f32,
        a: f32,
    ) -> Rect {
        let al = move |c: u32| with_alpha(c, a);
        let accent = self.prefs.customization.accent_col();
        let cap_h = 22.0;
        let cap_y = center_y - cap_h * 0.5;

        if recording {
            let bw = 88.0;
            let r = Rect::new(right_x - bw, cap_y, bw, cap_h);
            gfx.draw_rounded_rect(r, 6.0, al(with_alpha(accent, 0.22)), al(accent), 1.0);
            gfx.draw_text(r, "Press keys...", 10.0, 600, al(accent), AlignH::Center, AlignV::Center, FL_DISPLAY, 0.0);
            return r;
        }

        if combo.trim().is_empty() || combo.eq_ignore_ascii_case("Disabled") {
            let bw = 64.0;
            let r = Rect::new(right_x - bw, cap_y, bw, cap_h);
            let hv = r.contains(mx, my);
            gfx.draw_rounded_rect(r, 6.0, al(rgba(255, 255, 255, if hv { 22 } else { 10 })), 0, 0.0);
            gfx.draw_text(r, "Disabled", 10.0, 500, al(COL_MUTED), AlignH::Center, AlignV::Center, 0, 0.0);
            return r;
        }

        let parts: Vec<&str> = combo.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
        let cap_w = |tok: &str| -> f32 {
            match tok {
                "Ctrl" => 31.0,
                "Alt" => 26.0,
                "Shift" => 35.0,
                "Space" => 42.0,
                "Tab" => 30.0,
                "Enter" => 38.0,
                t if t.len() == 1 => 22.0,
                t => (t.len() as f32 * 6.2 + 12.0).clamp(22.0, 54.0),
            }
        };
        let sep_w = 9.0;
        let total_w: f32 = parts.iter().map(|p| cap_w(p)).sum::<f32>()
            + (parts.len().saturating_sub(1) as f32) * sep_w;

        let group_r = Rect::new(right_x - total_w, cap_y - 2.0, total_w, cap_h + 4.0);
        let hv = group_r.contains(mx, my) || row_hovered;

        let mut x = right_x - total_w;
        for (i, tok) in parts.iter().enumerate() {
            let cw = cap_w(tok);
            let cr = Rect::new(x, cap_y, cw, cap_h);
            // Tactile keycap body + subtle top specular bevel + crisp rim
            gfx.draw_rounded_rect(
                cr,
                6.0,
                al(rgba(255, 255, 255, if hv { 30 } else { 19 })),
                al(rgba(255, 255, 255, if hv { 62 } else { 36 })),
                1.0,
            );
            // Faint bottom inner keycap depth edge
            gfx.draw_line(
                cr.x + 4.0,
                cr.y + cr.h - 1.5,
                cr.x + cr.w - 4.0,
                cr.y + cr.h - 1.5,
                1.0,
                al(rgba(0, 0, 0, 88)),
            );
            gfx.draw_text(
                cr,
                tok,
                10.0,
                600,
                al(COL_PRIMARY),
                AlignH::Center,
                AlignV::Center,
                FL_DISPLAY | FL_TABULAR,
                0.0,
            );
            x += cw;
            if i + 1 < parts.len() {
                gfx.draw_text(
                    Rect::new(x, cap_y, sep_w, cap_h),
                    "+",
                    9.5,
                    500,
                    al(COL_MUTED),
                    AlignH::Center,
                    AlignV::Center,
                    0,
                    0.0,
                );
                x += sep_w;
            }
        }
        group_r
    }

    // ==================== TAB 3: UPDATES & RELEASE MANAGER ====================
    fn draw_settings_updates(&mut self, gfx: &mut GpuRenderer, body: Rect, a: f32, mx: f32, my: f32) {
        let al = move |c: u32| with_alpha(c, a);
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let row_bg = self.prefs.customization.row_col();
        let row_hv = self.prefs.customization.row_hover_col();
        let accent = self.prefs.customization.accent_col();
        let inner_r = 16.0;

        // Top Hero Status Card (tonal elevation, no 1px border)
        let hero_h = 104.0;
        let hero = Rect::new(body.x, body.y, body.w, hero_h);
        gfx.draw_elevated_card(hero, inner_r, al(card_bg), al(top_hl));

        gfx.draw_text(
            Rect::new(hero.x + 12.0, hero.y + 11.0, 148.0, 20.0),
            "NotchFly",
            13.5,
            600,
            al(COL_PRIMARY),
            AlignH::Left,
            AlignV::Center,
            FL_DISPLAY,
            -0.02,
        );
        let pill_col = if self.update_available { accent } else { COL_GREEN };
        let pill_txt = if self.update_available { "Update Available" } else { "Up to date" };
        let pill_r = Rect::new(hero.x + 82.0, hero.y + 12.0, if self.update_available { 98.0 } else { 66.0 }, 18.0);
        gfx.draw_rounded_rect(pill_r, 9.0, al(with_alpha(pill_col, 0.16)), 0, 0.0);
        gfx.draw_text(pill_r, pill_txt, 10.0, 600, al(pill_col), AlignH::Center, AlignV::Center, 0, 0.0);

        let meta = format!(
            "Installed {} · Latest {} · Native Rust + C++20 GPU",
            crate::updater::CURRENT_VERSION,
            self.latest_version
        );
        gfx.draw_text(
            Rect::new(hero.x + 12.0, hero.y + 32.0, 360.0, 16.0),
            &meta,
            11.0,
            400,
            al(COL_SECONDARY),
            AlignH::Left,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );

        let chk_r = Rect::new(hero.x + hero.w - 178.0, hero.y + 14.0, 74.0, 26.0);
        let ins_r = Rect::new(hero.x + hero.w - 98.0, hero.y + 14.0, 86.0, 26.0);
        gfx.draw_rounded_rect(chk_r, 10.0, al(rgba(255, 255, 255, if chk_r.contains(mx, my) { 30 } else { 18 })), 0, 0.0);
        gfx.draw_text(chk_r, "Check Now", 10.5, 600, al(COL_PRIMARY), AlignH::Center, AlignV::Center, 0, 0.0);
        self.hits.push(HitZone { rect: chk_r, kind: HitKind::CheckUpdatesNow });

        // Install Update: solid accent ONLY when an update is available; disabled ghost when Up to date
        if self.update_available {
            gfx.draw_rounded_rect(
                ins_r,
                10.0,
                al(if ins_r.contains(mx, my) { accent } else { with_alpha(accent, 0.90) }),
                0,
                0.0,
            );
            gfx.draw_text(ins_r, "Install Update", 10.5, 600, al(COL_PRIMARY), AlignH::Center, AlignV::Center, 0, 0.0);
            self.hits.push(HitZone { rect: ins_r, kind: HitKind::InstallUpdateNow });
        } else {
            gfx.draw_rounded_rect(ins_r, 10.0, al(rgba(255, 255, 255, 8)), 0, 0.0);
            gfx.draw_text(ins_r, "Install Update", 10.5, 500, al(rgba(255, 255, 255, 68)), AlignH::Center, AlignV::Center, 0, 0.0);
        }

        // Bottom row inside Hero: Auto-Update toggle + Check every [5m] [30m] [1h] [Manual]
        let tog_r = Rect::new(hero.x + 12.0, hero.y + 60.0, 300.0, 30.0);
        gfx.draw_rounded_rect(tog_r, 10.0, al(if tog_r.contains(mx, my) { row_hv } else { row_bg }), 0, 0.0);
        gfx.draw_text(Rect::new(tog_r.x + 10.0, tog_r.y, 230.0, 30.0), "Auto-Update in Background", 11.5, 500, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);
        self.draw_ios_switch(gfx, 300, tog_r.x + tog_r.w - 37.0, tog_r.y + 7.0, self.prefs.updates.auto_update, a);
        self.hits.push(HitZone { rect: tog_r, kind: HitKind::ToggleAutoUpdate });

        gfx.draw_text(Rect::new(tog_r.x + tog_r.w + 10.0, hero.y + 60.0, 72.0, 30.0), "Check every", 10.5, 500, al(COL_MUTED), AlignH::Left, AlignV::Center, 0, 0.0);
        let ivs: [(u32, &str, f32); 4] = [(300, "5m", 34.0), (1800, "30m", 38.0), (3600, "1h", 32.0), (0, "Manual", 48.0)];
        let mut ix = tog_r.x + tog_r.w + 76.0;
        for (sec, lbl, bw) in ivs {
            let ir = Rect::new(ix, hero.y + 64.0, bw, 22.0);
            let act = self.prefs.updates.interval_sec == sec;
            let hv = ir.contains(mx, my);
            gfx.draw_rounded_rect(
                ir,
                8.0,
                al(if act { with_alpha(accent, 0.20) } else if hv { row_hv } else { row_bg }),
                al(if act { accent } else { 0 }),
                if act { 1.1 } else { 0.0 },
            );
            gfx.draw_text(
                ir,
                lbl,
                10.0,
                500,
                al(if act || hv { COL_PRIMARY } else { COL_SECONDARY }),
                AlignH::Center,
                AlignV::Center,
                FL_DISPLAY | FL_TABULAR,
                0.0,
            );
            self.hits.push(HitZone { rect: ir, kind: HitKind::SetUpdateInterval(sec) });
            ix += bw + 4.0;
        }

        // Bottom 2-Col: Release Notes (1.35fr) + Recent Releases (0.65fr)
        let bot_y = body.y + hero_h + 10.0;
        let bot_h = body.h - hero_h - 10.0;
        let lw = (body.w - 10.0) * 0.675;
        let rw = body.w - 10.0 - lw;
        let notes_card = Rect::new(body.x, bot_y, lw, bot_h);
        let hist_card = Rect::new(body.x + lw + 10.0, bot_y, rw, bot_h);

        gfx.draw_elevated_card(notes_card, inner_r, al(card_bg), al(top_hl));
        gfx.draw_text(
            Rect::new(notes_card.x + 12.0, notes_card.y + 12.0, 260.0, 16.0),
            "NOTCHFLY V3.2.2 · 2027-01-02",
            10.0,
            600,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            FL_TABULAR,
            0.05,
        );
        let gh_r = Rect::new(notes_card.x + notes_card.w - 94.0, notes_card.y + 10.0, 82.0, 20.0);
        gfx.draw_rounded_rect(gh_r, 10.0, al(rgba(255, 255, 255, if gh_r.contains(mx, my) { 26 } else { 12 })), 0, 0.0);
        gfx.draw_text(gh_r, "View on GitHub", 10.0, 500, al(if gh_r.contains(mx, my) { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
        self.hits.push(HitZone { rect: gh_r, kind: HitKind::OpenGitHub });

        let notes = "• Pure Rust + C++20 Direct2D / DirectComposition 144Hz GPU Notch\n• Tonal elevation surface system & OpenType tabular figures\n• Native WinRT GSMTC album art, 144Hz timeline & hardware seek\n• Dynamic 3-lobe Album Mesh Glow & 1024-pt FFT WASAPI visualizer\n• GPU Plasma Voice Orb, Keycap Shortcuts & Apple Ecosystem Pack";
        gfx.draw_text(
            Rect::new(notes_card.x + 12.0, notes_card.y + 38.0, notes_card.w - 24.0, notes_card.h - 48.0),
            notes,
            11.0,
            400,
            al(COL_SECONDARY),
            AlignH::Left,
            AlignV::Top,
            0,
            0.0,
        );

        gfx.draw_elevated_card(hist_card, inner_r, al(card_bg), al(top_hl));
        gfx.draw_text(
            Rect::new(hist_card.x + 12.0, hist_card.y + 12.0, hist_card.w - 24.0, 16.0),
            "RECENT RELEASES",
            10.0,
            600,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            0,
            0.06,
        );
        let rels = [
            ("v3.2.2", "2027-01-02"),
            ("v3.2.1", "2027-01-02"),
            ("v3.2.0", "2027-01-02"),
            ("v3.1.0", "2027-01-01"),
        ];
        for (i, (tag, date)) in rels.iter().enumerate() {
            let rr = Rect::new(hist_card.x + 12.0, hist_card.y + 36.0 + i as f32 * 33.0, hist_card.w - 24.0, 27.0);
            gfx.draw_rounded_rect(rr, 9.0, al(rgba(255, 255, 255, if i == 0 { 16 } else { 9 })), 0, 0.0);
            gfx.draw_text(Rect::new(rr.x + 9.0, rr.y, 64.0, rr.h), tag, 11.0, 600, al(COL_PRIMARY), AlignH::Left, AlignV::Center, FL_DISPLAY | FL_TABULAR, 0.0);
            gfx.draw_text(Rect::new(rr.x + rr.w - 78.0, rr.y, 70.0, rr.h), date, 10.0, 400, al(COL_MUTED), AlignH::Right, AlignV::Center, FL_DISPLAY | FL_TABULAR, 0.0);
        }
        let _ = COL_AMBER;
    }
}
