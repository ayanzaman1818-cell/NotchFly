//! Subpages matching v2.4.1 Apple HIG design:
//!   - VoiceOS Studio (Dictate | Agent with 144Hz GPU Plasma Voice Orb | History)
//!   - Quick AI Chat (Hero empty state + prompt chips + scrolling conversation + composer)
//!   - Utility Hub (File Shelf | Clipboard | Timer & Tools + Scratchpad)
//!   - Spotlight Command Bar (Alt+Space — live math, fast commands, AI search)
//!   - Synced Lyrics Stage

use crate::backend::BackendSnapshot;
use crate::ffi::{rgba, with_alpha, AlignH, AlignV, GpuRenderer, Icon, Rect};
use crate::local_ai::LocalAiStatus;
use crate::native_weather::WeatherKind;
use crate::ui::{
    fmt_mmss, ActiveInput, AgentStepState, HardwareSnapshot, HitKind, HitZone, NotchUi, PanelMode,
    COL_AMBER, COL_BLUE, COL_CYAN, COL_GREEN, COL_MUTED, COL_PRIMARY, COL_RED, COL_SECONDARY,
    COL_VIOLET, FL_DISPLAY, FL_TABULAR, FL_WRAP, LYRIC_ROW_H, TIMER_DRUM_MOD, TIMER_DRUM_ROW_H,
};

/// Strip raw markdown syntax (`**bold**`, `__italic__`, `` `code` ``, `### `) so GPU chat bubbles render clean prose.
pub(crate) fn strip_chat_markdown(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for (idx, line) in raw.replace('\r', "").split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        let body = if let Some(rest) = trimmed.strip_prefix("### ") {
            rest
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            rest
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            rest
        } else if let Some(rest) = trimmed.strip_prefix("* ") {
            out.push_str("• ");
            rest
        } else if let Some(rest) = trimmed.strip_prefix("- ") {
            out.push_str("• ");
            rest
        } else {
            line
        };
        let cleaned = body.replace("**", "").replace("__", "").replace('`', "");
        out.push_str(&cleaned);
    }
    out
}

/// Estimate wrapped visual line count respecting explicit newlines and word boundaries.
pub(crate) fn estimate_wrapped_lines(text: &str, max_chars: usize) -> usize {
    let cap = max_chars.max(12);
    let mut total: usize = 0;
    for para in text.split('\n') {
        let p = para.trim_end();
        if p.is_empty() {
            total += 1;
            continue;
        }
        let mut line_len: usize = 0;
        let mut para_lines: usize = 1;
        for word in p.split_whitespace() {
            let wlen = word.chars().count();
            if line_len == 0 {
                if wlen > cap {
                    para_lines += (wlen - 1) / cap;
                    line_len = ((wlen - 1) % cap) + 1;
                } else {
                    line_len = wlen;
                }
            } else if line_len + 1 + wlen <= cap {
                line_len += 1 + wlen;
            } else {
                para_lines += 1;
                if wlen > cap {
                    para_lines += (wlen - 1) / cap;
                    line_len = ((wlen - 1) % cap) + 1;
                } else {
                    line_len = wlen;
                }
            }
        }
        total += para_lines;
    }
    total.max(1)
}

impl NotchUi {
    // ==================== PAGE: VOICEOS STUDIO + GPU PLASMA VOICE ORB (544 x 308) ====================
    pub(crate) fn draw_voice_studio(&mut self, gfx: &mut GpuRenderer, a: f32, t_sec: f32, mx: f32, my: f32) {
        let cx = self.center_x();
        let w = self.cur_w;
        let h = self.cur_h;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = 12.0;
        let top_hl = self.prefs.customization.top_highlight_col();
        let al = move |c: u32| with_alpha(c, a);

        self.draw_home_pill(gfx, left + pad, pad, a, mx, my);

        let tabs = ["Dictate", "Agent Orb", "History"];
        let seg_w = 218.0;
        let seg_r = Rect::new(cx - seg_w * 0.5, pad, seg_w, 27.0);
        gfx.draw_rounded_rect(seg_r, 12.0, al(rgba(255, 255, 255, 11)), 0, 0.0);
        let tw = (seg_w - 6.0) / 3.0;
        let pill_x = seg_r.x + 2.0 + self.voice_tab_pill_spr.value.clamp(0.0, 2.0) * (tw + 1.0);
        gfx.draw_elevated_card(Rect::new(pill_x, seg_r.y + 2.0, tw, 23.0), 9.0, al(rgba(255, 255, 255, 34)), al(top_hl));
        for (i, lbl) in tabs.iter().enumerate() {
            let tr = Rect::new(seg_r.x + 2.0 + i as f32 * (tw + 1.0), seg_r.y + 2.0, tw, 23.0);
            let act = self.voice_tab == i;
            let hv = tr.contains(mx, my);
            if !act && hv {
                gfx.draw_rounded_rect(tr, 9.0, al(rgba(255, 255, 255, 14)), 0, 0.0);
            }
            gfx.draw_text(tr, lbl, 11.0, 600, al(if act { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
            self.hits.push(HitZone { rect: tr, kind: HitKind::VoiceTab(i) });
        }
        self.draw_close_circle(gfx, right - pad - 26.0, pad, a, mx, my);

        let body = Rect::new(left + pad, 48.0, w - pad * 2.0, h - 60.0);

        if self.prefs.customization.micro_morphs && self.voice_tab_state.animating {
            let ts = self.voice_tab_state;
            gfx.push_rounded_clip(body, 0.0);
            if let Some(prev_t) = ts.outgoing_tab {
                let oa = a * ts.outgoing_alpha;
                if oa > 0.02 {
                    let hits_before = self.hits.len();
                    gfx.push_transform(ts.outgoing_dx, 0.0, 1.0, 1.0, cx, body.y + body.h * 0.5);
                    self.draw_voice_tab_body(prev_t, gfx, body, oa, t_sec, -9999.0, -9999.0);
                    gfx.pop_transform();
                    self.hits.truncate(hits_before);
                }
            }
            let ia = a * ts.incoming_alpha;
            if ia > 0.02 {
                gfx.push_transform(ts.incoming_dx, 0.0, 1.0, 1.0, cx, body.y + body.h * 0.5);
                self.draw_voice_tab_body(self.voice_tab, gfx, body, ia, t_sec, mx, my);
                gfx.pop_transform();
            }
            gfx.pop_clip();
        } else {
            self.draw_voice_tab_body(self.voice_tab, gfx, body, a, t_sec, mx, my);
        }
    }

    fn draw_voice_tab_body(&mut self, tab: usize, gfx: &mut GpuRenderer, body: Rect, a: f32, t_sec: f32, mx: f32, my: f32) {
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);

        match tab {
            0 => {
                // Dictate Hero Card
                let hero = Rect::new(body.x, body.y, body.w, 84.0);
                gfx.draw_elevated_card(hero, 16.0, al(card_bg), al(top_hl));
                let fab = Rect::new(hero.x + 14.0, hero.y + 18.0, 48.0, 48.0);
                gfx.draw_circle(
                    fab.x + 24.0,
                    fab.y + 24.0,
                    24.0,
                    al(if self.voice_listening { COL_RED } else { accent }),
                    0,
                    0.0,
                );
                gfx.draw_icon(Icon::Mic, fab.x + 24.0, fab.y + 24.0, 18.0, al(COL_PRIMARY));
                self.hits.push(HitZone { rect: fab, kind: HitKind::ToggleDictate });

                let dict_hint = format!(
                    "Press {} or click mic to dictate",
                    self.prefs.keybinds.dictate_toggle
                );
                gfx.draw_text(
                    Rect::new(hero.x + 74.0, hero.y + 18.0, hero.w - 178.0, 20.0),
                    &dict_hint,
                    13.0,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY,
                    -0.02,
                );
                let hold_sub = format!(
                    "In-place voice typing · Hold {} to Ask NotchFly",
                    self.prefs.keybinds.dictate_hold.label()
                );
                gfx.draw_text(
                    Rect::new(hero.x + 74.0, hero.y + 42.0, hero.w - 178.0, 18.0),
                    &hold_sub,
                    11.0,
                    400,
                    al(COL_SECONDARY),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
                let duck_r = Rect::new(hero.x + hero.w - 92.0, hero.y + 28.0, 80.0, 26.0);
                let don = self.prefs.general.duck_audio;
                gfx.draw_rounded_rect(
                    duck_r,
                    10.0,
                    al(if don { with_alpha(accent, 0.18) } else { rgba(255, 255, 255, 12) }),
                    al(if don { with_alpha(accent, 0.42) } else { 0 }),
                    if don { 1.0 } else { 0.0 },
                );
                gfx.draw_text(duck_r, "Duck Audio", 10.5, 600, al(if don { COL_CYAN } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: duck_r, kind: HitKind::ToggleVoiceChip(1) });

                // Polish Style Bar (Raw | Light | Pro | Code)
                let pbar = Rect::new(body.x, body.y + 94.0, body.w, 42.0);
                gfx.draw_elevated_card(pbar, 14.0, al(card_bg), al(top_hl));
                gfx.draw_text(Rect::new(pbar.x + 12.0, pbar.y, 60.0, pbar.h), "Polish", 11.0, 600, al(COL_MUTED), AlignH::Left, AlignV::Center, 0, 0.0);
                let styles = ["Raw", "Light", "Pro", "Code"];
                let sw = (pbar.w - 92.0) / 4.0;
                for (i, s) in styles.iter().enumerate() {
                    let sr = Rect::new(pbar.x + 76.0 + i as f32 * (sw + 2.0), pbar.y + 7.0, sw - 4.0, 28.0);
                    let act = self.voice_polish_style == i;
                    let hv = sr.contains(mx, my);
                    gfx.draw_rounded_rect(
                        sr,
                        9.0,
                        al(if act { with_alpha(accent, 0.22) } else if hv { rgba(255, 255, 255, 22) } else { rgba(255, 255, 255, 10) }),
                        al(if act { accent } else { 0 }),
                        if act { 1.0 } else { 0.0 },
                    );
                    gfx.draw_text(sr, s, 11.0, 600, al(if act || hv { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
                    self.hits.push(HitZone { rect: sr, kind: HitKind::SetPolishStyle(i) });
                }

                // Last Transcript Card
                let lcard = Rect::new(body.x, body.y + 146.0, body.w, body.h - 146.0);
                gfx.draw_elevated_card(lcard, 16.0, al(card_bg), al(top_hl));
                gfx.draw_text(Rect::new(lcard.x + 12.0, lcard.y + 10.0, 140.0, 16.0), "LAST TRANSCRIPT", 10.0, 600, al(COL_MUTED), AlignH::Left, AlignV::Center, 0, 0.06);
                let fallback_hint = format!(
                    "Press {} in any app to dictate. Hold {} to Ask NotchFly.",
                    self.prefs.keybinds.dictate_toggle,
                    self.prefs.keybinds.dictate_hold.label()
                );
                let last_txt = self.voice_history.first().map(|s| s.as_str()).unwrap_or(&fallback_hint);
                let clean_last = strip_chat_markdown(last_txt);
                gfx.draw_text(Rect::new(lcard.x + 12.0, lcard.y + 32.0, lcard.w - 24.0, lcard.h - 42.0), &clean_last, 11.5, 400, al(COL_SECONDARY), AlignH::Left, AlignV::Top, FL_WRAP, 0.0);
            }
            1 => {
                // AGENT ORB TAB — FULL 144Hz GPU PLASMA VOICE ORB!
                let card = Rect::new(body.x, body.y, body.w, body.h);
                gfx.draw_elevated_card(card, 16.0, al(card_bg), al(top_hl));

                let orb_cx = card.x + 86.0;
                let orb_cy = card.y + 94.0;
                let (oa, ob) = if self.voice_listening {
                    (accent, COL_VIOLET)
                } else if self.has_alb_palette {
                    (self.alb_c1, self.alb_c2)
                } else {
                    (accent, COL_CYAN)
                };
                if self.prefs.customization.orb_v2 {
                    gfx.draw_voice_orb_v2(orb_cx, orb_cy, 44.0, self.orb_params, oa, ob, a);
                } else {
                    gfx.draw_voice_orb(orb_cx, orb_cy, 44.0, self.orb_phase, self.orb_energy, oa, ob, a);
                }
                let _ = t_sec;
                self.hits.push(HitZone {
                    rect: Rect::new(orb_cx - 48.0, orb_cy - 48.0, 96.0, 96.0),
                    kind: HitKind::ToggleVoiceOrb,
                });

                let btn = Rect::new(card.x + 28.0, card.y + card.h - 44.0, 116.0, 28.0);
                let bhv = btn.contains(mx, my);
                gfx.draw_rounded_rect(
                    btn,
                    10.0,
                    al(if self.voice_listening {
                        rgba(255, 69, 58, if bhv { 56 } else { 34 })
                    } else if bhv {
                        accent
                    } else {
                        with_alpha(accent, 0.90)
                    }),
                    0,
                    0.0,
                );
                gfx.draw_text(
                    btn,
                    if self.voice_listening { "Stop Listening" } else { "Start Listening" },
                    10.5,
                    600,
                    al(if self.voice_listening { rgba(255, 130, 122, 255) } else { COL_PRIMARY }),
                    AlignH::Center,
                    AlignV::Center,
                    0,
                    0.0,
                );
                self.hits.push(HitZone { rect: btn, kind: HitKind::ToggleVoiceOrb });

                // Right Column: Status + Stop Button + Live Tool-Step Pills + Streaming Reply + Toggles
                let rx = card.x + 172.0;
                let rw = card.w - 186.0;
                let can_stop = self.active_run_id.is_some();
                let status_w = if can_stop { rw - 82.0 } else { rw };
                gfx.draw_text(
                    Rect::new(rx, card.y + 18.0, status_w, 20.0),
                    &self.voice_status_text,
                    13.0,
                    600,
                    al(if self.voice_listening { accent } else { COL_PRIMARY }),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY,
                    -0.02,
                );
                if can_stop {
                    let st_r = Rect::new(rx + rw - 74.0, card.y + 16.0, 74.0, 22.0);
                    let shv = st_r.contains(mx, my);
                    gfx.draw_rounded_rect(
                        st_r,
                        9.0,
                        al(rgba(255, 69, 58, if shv { 64 } else { 36 })),
                        al(with_alpha(COL_RED, 0.45)),
                        1.0,
                    );
                    gfx.draw_icon(Icon::Stop, st_r.x + 13.0, st_r.y + 11.0, 8.5, al(rgba(255, 130, 122, 255)));
                    gfx.draw_text(
                        Rect::new(st_r.x + 21.0, st_r.y, st_r.w - 25.0, st_r.h),
                        "Stop",
                        10.5,
                        600,
                        al(rgba(255, 145, 138, 255)),
                        AlignH::Left,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                    self.hits.push(HitZone { rect: st_r, kind: HitKind::CancelAgentRun });
                }

                let has_steps = !self.agent_steps.is_empty();
                if has_steps {
                    self.draw_agent_step_pills(gfx, Rect::new(rx, card.y + 42.0, rw, 22.0), a, t_sec);
                }

                let reply_y = if has_steps { card.y + 70.0 } else { card.y + 44.0 };
                let reply_h = (card.y + card.h - 52.0 - reply_y).max(40.0);
                let clean_reply = strip_chat_markdown(&self.voice_reply_text);
                gfx.draw_text(
                    Rect::new(rx, reply_y, rw, reply_h),
                    &clean_reply,
                    11.5,
                    400,
                    al(COL_SECONDARY),
                    AlignH::Left,
                    AlignV::Top,
                    FL_WRAP,
                    0.0,
                );

                let chips: [(&str, bool, usize); 3] = [
                    ("Hey JARVIS", self.prefs.general.wake_word, 0),
                    ("Duck Audio", self.prefs.general.duck_audio, 1),
                    ("Voice Reply", self.prefs.general.speak_reply, 2),
                ];
                let cw = (rw - 12.0) / 3.0;
                for (i, (lbl, on, idx)) in chips.into_iter().enumerate() {
                    let cr = Rect::new(rx + i as f32 * (cw + 6.0), card.y + card.h - 44.0, cw, 28.0);
                    gfx.draw_rounded_rect(
                        cr,
                        10.0,
                        al(if on { with_alpha(accent, 0.16) } else { rgba(255, 255, 255, 11) }),
                        al(if on { with_alpha(accent, 0.40) } else { 0 }),
                        if on { 1.0 } else { 0.0 },
                    );
                    gfx.draw_text(cr, lbl, 10.5, 500, al(if on { COL_CYAN } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
                    self.hits.push(HitZone { rect: cr, kind: HitKind::ToggleVoiceChip(idx) });
                }
            }
            _ => {
                // History Tab
                let card = Rect::new(body.x, body.y, body.w, body.h);
                gfx.draw_elevated_card(card, 16.0, al(card_bg), al(top_hl));
                gfx.draw_text(
                    Rect::new(card.x + 14.0, card.y + 10.0, 140.0, 22.0),
                    &format!("{} transcripts", self.voice_history.len()),
                    11.0,
                    600,
                    al(COL_MUTED),
                    AlignH::Left,
                    AlignV::Center,
                    FL_TABULAR,
                    0.0,
                );
                let clr = Rect::new(card.x + card.w - 94.0, card.y + 10.0, 82.0, 22.0);
                gfx.draw_rounded_rect(clr, 9.0, al(rgba(255, 255, 255, if clr.contains(mx, my) { 26 } else { 12 })), 0, 0.0);
                gfx.draw_text(clr, "Clear History", 10.0, 600, al(COL_SECONDARY), AlignH::Center, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: clr, kind: HitKind::ClearVoiceHistory });

                if self.voice_history.is_empty() {
                    gfx.draw_text(card, "No voice transcripts yet", 12.0, 500, al(COL_MUTED), AlignH::Center, AlignV::Center, 0, 0.0);
                } else {
                    for (i, item) in self.voice_history.iter().take(5).enumerate() {
                        let rr = Rect::new(card.x + 12.0, card.y + 40.0 + i as f32 * 38.0, card.w - 24.0, 32.0);
                        gfx.draw_rounded_rect(rr, 10.0, al(rgba(255, 255, 255, 10)), 0, 0.0);
                        gfx.draw_text(Rect::new(rr.x + 10.0, rr.y, rr.w - 20.0, rr.h), item, 11.0, 400, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);
                    }
                }
            }
        }
    }

    // ==================== PAGE: QUICK AI CHAT (584 x 360 / 468) ====================
    pub(crate) fn draw_chat_page(&mut self, gfx: &mut GpuRenderer, a: f32, local_ai: &LocalAiStatus, mx: f32, my: f32) {
        let cx = self.center_x();
        let w = self.cur_w;
        let h = self.cur_h;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = 12.0;
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);

        self.draw_home_pill(gfx, left + pad, pad, a, mx, my);

        // Voice Orb quick jump button next to Home
        let mic_r = Rect::new(left + pad + 72.0, pad, 26.0, 26.0);
        gfx.draw_circle(mic_r.x + 13.0, mic_r.y + 13.0, 13.0, al(rgba(255, 255, 255, if mic_r.contains(mx, my) { 30 } else { 14 })), 0, 0.0);
        gfx.draw_icon(Icon::Mic, mic_r.x + 13.0, mic_r.y + 13.0, 11.5, al(COL_PRIMARY));
        self.hits.push(HitZone { rect: mic_r, kind: HitKind::SwitchMode(PanelMode::Voice) });

        // Model Pill centered (shows active BYOK provider/model or local model)
        let prov = self.prefs.general.ai_provider;
        let model_lbl_owned = if prov != crate::prefs::AiProvider::Local && !self.prefs.general.ai_model.trim().is_empty() {
            format!("{} · {}", prov.short_label(), self.prefs.general.ai_model.trim())
        } else if local_ai.online {
            local_ai.model_name.clone()
        } else {
            format!("NotchFly · {}", prov.short_label())
        };
        let model_lbl = model_lbl_owned.as_str();
        let mp_r = Rect::new(cx - 88.0, pad, 176.0, 26.0);
        gfx.draw_rounded_rect(mp_r, 13.0, al(rgba(255, 255, 255, 12)), 0, 0.0);
        gfx.draw_icon(Icon::Spark4, mp_r.x + 16.0, mp_r.y + 13.0, 11.0, al(accent));
        gfx.draw_text(Rect::new(mp_r.x + 28.0, mp_r.y, mp_r.w - 38.0, 26.0), model_lbl, 11.0, 600, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);

        // Trash + Close
        let tr_r = Rect::new(right - pad - 58.0, pad, 26.0, 26.0);
        gfx.draw_circle(tr_r.x + 13.0, tr_r.y + 13.0, 13.0, al(rgba(255, 255, 255, if tr_r.contains(mx, my) { 30 } else { 14 })), 0, 0.0);
        gfx.draw_icon(Icon::Trash, tr_r.x + 13.0, tr_r.y + 13.0, 11.5, al(COL_SECONDARY));
        self.hits.push(HitZone { rect: tr_r, kind: HitKind::ChatClear });
        self.draw_close_circle(gfx, right - pad - 26.0, pad, a, mx, my);

        let stage = Rect::new(left + pad, 48.0, w - pad * 2.0, h - 106.0);

        if self.chat_messages.is_empty() {
            let emb = Rect::new(cx - 22.0, stage.y + 22.0, 44.0, 44.0);
            gfx.draw_rounded_rect(emb, 14.0, al(with_alpha(accent, 0.16)), 0, 0.0);
            gfx.draw_icon(Icon::Spark4, cx, emb.y + 22.0, 19.0, al(accent));
            gfx.draw_text(
                Rect::new(stage.x, emb.y + 52.0, stage.w, 24.0),
                &format!("At your service, {}.", self.prefs.general.user_name),
                17.0,
                600,
                al(COL_PRIMARY),
                AlignH::Center,
                AlignV::Center,
                FL_DISPLAY,
                -0.02,
            );
            gfx.draw_text(
                Rect::new(stage.x, emb.y + 78.0, stage.w, 18.0),
                "Ask anything, inspect your screen, or command your PC.",
                11.5,
                400,
                al(COL_SECONDARY),
                AlignH::Center,
                AlignV::Center,
                0,
                0.0,
            );

            let chips: [(Icon, &str, u32); 4] = [
                (Icon::Monitor, "Inspect screen", COL_VIOLET),
                (Icon::Calendar, "Daily briefing", accent),
                (Icon::Focus, "PC health", COL_GREEN),
                (Icon::Timer, "25m Focus", COL_AMBER),
            ];
            let cw = (stage.w - 24.0) / 4.0;
            for (i, (ico, lbl, col)) in chips.iter().enumerate() {
                let cr = Rect::new(stage.x + i as f32 * (cw + 8.0), stage.y + stage.h - 46.0, cw, 34.0);
                let hv = cr.contains(mx, my);
                if hv {
                    gfx.draw_rounded_rect(cr, 12.0, al(self.prefs.customization.card_hover_col()), 0, 0.0);
                } else {
                    gfx.draw_elevated_card(cr, 12.0, al(card_bg), al(top_hl));
                }
                gfx.draw_icon(*ico, cr.x + 18.0, cr.y + 17.0, 12.0, al(*col));
                gfx.draw_text(Rect::new(cr.x + 30.0, cr.y, cr.w - 36.0, 34.0), lbl, 11.0, 500, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: cr, kind: HitKind::ChatPromptChip(i) });
            }
        } else {
            gfx.push_rounded_clip(stage, 12.0);
            let max_bw = (stage.w * 0.84).min(460.0);
            let chars_per_line = ((max_bw - 24.0) / 6.3).floor().max(28.0) as usize;
            let mut cy_msg = stage.y + 4.0 - self.chat_scroll;
            for msg in &self.chat_messages {
                let clean = strip_chat_markdown(&msg.text);
                let lines = estimate_wrapped_lines(&clean, chars_per_line).clamp(1, 14);
                let mh = 18.0 + lines as f32 * 16.5;
                let mw = if msg.is_user {
                    ((clean.chars().count() as f32 * 6.8) + 28.0).clamp(120.0, max_bw)
                } else {
                    max_bw
                };
                let mx_pos = if msg.is_user { stage.x + stage.w - mw } else { stage.x };
                let br = Rect::new(mx_pos, cy_msg, mw, mh);
                if msg.is_user {
                    gfx.draw_rounded_rect(br, 14.0, al(with_alpha(accent, 0.24)), 0, 0.0);
                } else {
                    gfx.draw_elevated_card(br, 14.0, al(card_bg), al(top_hl));
                }
                gfx.draw_text(
                    Rect::new(br.x + 12.0, br.y + 8.0, br.w - 24.0, br.h - 14.0),
                    &clean,
                    11.5,
                    400,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Top,
                    FL_WRAP,
                    0.0,
                );
                cy_msg += mh + 8.0;
            }
            if self.ai_busy {
                if !self.agent_steps.is_empty() {
                    let t_now = self.agent_steps.first().map(|s| s.started_at.elapsed().as_secs_f32()).unwrap_or(0.0);
                    self.draw_agent_step_pills(gfx, Rect::new(stage.x, cy_msg, stage.w, 22.0), a, t_now);
                } else {
                    gfx.draw_text(
                        Rect::new(stage.x + 8.0, cy_msg, 140.0, 20.0),
                        if self.ai_status_note.is_empty() { "Thinking..." } else { self.ai_status_note.as_str() },
                        11.0,
                        500,
                        al(accent),
                        AlignH::Left,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                }
            }
            gfx.pop_clip();
        }

        // Composer Bar
        let comp = Rect::new(left + pad, h - pad - 38.0, w - pad * 2.0, 38.0);
        let focused = self.active_input == ActiveInput::Chat;
        if focused {
            gfx.draw_rounded_rect(comp, 14.0, al(card_bg), al(with_alpha(accent, 0.75)), 1.2);
        } else {
            gfx.draw_elevated_card(comp, 14.0, al(card_bg), al(top_hl));
        }
        let show = if self.chat_input.is_empty() {
            "Ask NotchFly anything..."
        } else {
            self.chat_input.as_str()
        };
        gfx.draw_text(
            Rect::new(comp.x + 14.0, comp.y, comp.w - 60.0, comp.h),
            show,
            12.0,
            400,
            al(if self.chat_input.is_empty() { COL_MUTED } else { COL_PRIMARY }),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        self.hits.push(HitZone { rect: Rect::new(comp.x, comp.y, comp.w - 44.0, comp.h), kind: HitKind::FocusInput(ActiveInput::Chat) });

        let snd = Rect::new(comp.x + comp.w - 34.0, comp.y + 5.0, 28.0, 28.0);
        if self.active_run_id.is_some() {
            let shv = snd.contains(mx, my);
            gfx.draw_circle(snd.x + 14.0, snd.y + 14.0, 14.0, al(rgba(255, 69, 58, if shv { 235 } else { 195 })), 0, 0.0);
            gfx.draw_icon(Icon::Stop, snd.x + 14.0, snd.y + 14.0, 10.0, al(COL_PRIMARY));
            self.hits.push(HitZone { rect: snd, kind: HitKind::CancelAgentRun });
        } else {
            gfx.draw_circle(snd.x + 14.0, snd.y + 14.0, 14.0, al(accent), 0, 0.0);
            gfx.draw_icon(Icon::ArrowUp, snd.x + 14.0, snd.y + 14.0, 13.0, al(COL_PRIMARY));
            self.hits.push(HitZone { rect: snd, kind: HitKind::ChatSubmit });
        }
    }

    /// Compact row of streaming tool-step pills (max 2 visible + "+N steps" overflow badge).
    fn draw_agent_step_pills(&self, gfx: &mut GpuRenderer, row: Rect, a: f32, t_sec: f32) {
        let total = self.agent_steps.len();
        if total == 0 {
            return;
        }
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);
        let overflow = total.saturating_sub(2);
        let mut x = row.x;

        gfx.push_rounded_clip(row, 8.0);
        if overflow > 0 {
            let ov_txt = format!("+{overflow} step{}", if overflow == 1 { "" } else { "s" });
            let ov_w = (ov_txt.len() as f32 * 5.8 + 14.0).clamp(52.0, 74.0);
            let ov_r = Rect::new(x, row.y + 1.0, ov_w, 20.0);
            gfx.draw_rounded_rect(ov_r, 10.0, al(rgba(255, 255, 255, 16)), 0, 0.0);
            gfx.draw_text(ov_r, &ov_txt, 9.8, 600, al(COL_MUTED), AlignH::Center, AlignV::Center, FL_TABULAR, 0.0);
            x += ov_w + 5.0;
        }

        let start = total.saturating_sub(2);
        for step in &self.agent_steps[start..] {
            let enter = (step.started_at.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0);
            let sa = a * (enter * enter * (3.0 - 2.0 * enter));
            let avail = (row.x + row.w - x).max(0.0);
            if avail < 46.0 {
                break;
            }
            let est_w = (step.label.chars().count() as f32 * 5.8 + 28.0).clamp(72.0, 168.0).min(avail);
            let pr = Rect::new(x, row.y + 1.0, est_w, 20.0);
            let (bg, fg) = match step.state {
                AgentStepState::Running => (with_alpha(accent, 0.16), COL_PRIMARY),
                AgentStepState::Done => (with_alpha(COL_GREEN, 0.14), rgba(164, 240, 184, 255)),
                AgentStepState::Failed => (with_alpha(COL_RED, 0.15), rgba(255, 152, 146, 255)),
            };
            gfx.draw_rounded_rect(pr, 10.0, with_alpha(bg, sa), 0, 0.0);

            let icx = pr.x + 11.0;
            let icy = pr.y + 10.0;
            match step.state {
                AgentStepState::Running => {
                    let spin = 0.28 + 0.52 * (0.5 + 0.5 * (t_sec * 6.0).sin());
                    gfx.draw_ring(icx, icy, 4.6, 1.6, spin, with_alpha(rgba(255, 255, 255, 36), sa), with_alpha(accent, sa));
                }
                AgentStepState::Done => {
                    gfx.draw_icon(Icon::Check, icx, icy, 9.0, with_alpha(COL_GREEN, sa));
                }
                AgentStepState::Failed => {
                    gfx.draw_icon(Icon::Close, icx, icy, 8.0, with_alpha(COL_RED, sa));
                }
            }
            gfx.draw_text(
                Rect::new(pr.x + 20.0, pr.y, pr.w - 25.0, pr.h),
                &step.label,
                10.0,
                500,
                with_alpha(fg, sa),
                AlignH::Left,
                AlignV::Center,
                0,
                0.0,
            );
            x += est_w + 5.0;
        }
        gfx.pop_clip();
    }

    // ==================== PAGE: UTILITY HUB (640 x 274) ====================
    pub(crate) fn draw_tools_page(&mut self, gfx: &mut GpuRenderer, a: f32, mx: f32, my: f32) {
        let cx = self.center_x();
        let w = self.cur_w;
        let h = self.cur_h;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = 12.0;
        let top_hl = self.prefs.customization.top_highlight_col();
        let al = move |c: u32| with_alpha(c, a);

        self.draw_home_pill(gfx, left + pad, pad, a, mx, my);

        let tabs = ["File Shelf", "Memos", "Timer & Tools"];
        let seg_w = 248.0;
        let seg_r = Rect::new(cx - seg_w * 0.5, pad, seg_w, 27.0);
        gfx.draw_rounded_rect(seg_r, 12.0, al(rgba(255, 255, 255, 11)), 0, 0.0);
        let tw = (seg_w - 6.0) / 3.0;
        let pill_x = seg_r.x + 2.0 + self.tools_tab_pill_spr.value.clamp(0.0, 2.0) * (tw + 1.0);
        gfx.draw_elevated_card(Rect::new(pill_x, seg_r.y + 2.0, tw, 23.0), 9.0, al(rgba(255, 255, 255, 34)), al(top_hl));
        for (i, lbl) in tabs.iter().enumerate() {
            let tr = Rect::new(seg_r.x + 2.0 + i as f32 * (tw + 1.0), seg_r.y + 2.0, tw, 23.0);
            let act = self.tools_tab == i;
            let hv = tr.contains(mx, my);
            if !act && hv {
                gfx.draw_rounded_rect(tr, 9.0, al(rgba(255, 255, 255, 14)), 0, 0.0);
            }
            gfx.draw_text(tr, lbl, 11.0, 600, al(if act { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
            self.hits.push(HitZone { rect: tr, kind: HitKind::ToolsTab(i) });
        }

        // Right: Spotlight + Settings + Close (borderless tonal hover pills)
        let sp_r = Rect::new(right - pad - 90.0, pad, 26.0, 26.0);
        let st_r = Rect::new(right - pad - 58.0, pad, 26.0, 26.0);
        if sp_r.contains(mx, my) {
            gfx.draw_circle(sp_r.x + 13.0, sp_r.y + 13.0, 13.0, al(rgba(255, 255, 255, 26)), 0, 0.0);
        }
        gfx.draw_icon(Icon::Search, sp_r.x + 13.0, sp_r.y + 13.0, 12.0, al(if sp_r.contains(mx, my) { COL_PRIMARY } else { COL_SECONDARY }));
        self.hits.push(HitZone { rect: sp_r, kind: HitKind::SwitchMode(PanelMode::Spotlight) });

        if st_r.contains(mx, my) {
            gfx.draw_circle(st_r.x + 13.0, st_r.y + 13.0, 13.0, al(rgba(255, 255, 255, 26)), 0, 0.0);
        }
        gfx.draw_icon(Icon::Gear, st_r.x + 13.0, st_r.y + 13.0, 12.0, al(if st_r.contains(mx, my) { COL_PRIMARY } else { COL_SECONDARY }));
        self.hits.push(HitZone { rect: st_r, kind: HitKind::SwitchMode(PanelMode::Settings) });
        self.draw_close_circle(gfx, right - pad - 26.0, pad, a, mx, my);

        let body = Rect::new(left + pad, 48.0, w - pad * 2.0, h - 60.0);
        if self.prefs.customization.micro_morphs && self.tools_tab_state.animating {
            let ts = self.tools_tab_state;
            gfx.push_rounded_clip(body, 0.0);
            if let Some(prev_t) = ts.outgoing_tab {
                let oa = a * ts.outgoing_alpha;
                if oa > 0.02 {
                    let hits_before = self.hits.len();
                    gfx.push_transform(ts.outgoing_dx, 0.0, 1.0, 1.0, cx, body.y + body.h * 0.5);
                    self.draw_tools_tab_body(prev_t, gfx, cx, body, oa, -9999.0, -9999.0);
                    gfx.pop_transform();
                    self.hits.truncate(hits_before);
                }
            }
            let ia = a * ts.incoming_alpha;
            if ia > 0.02 {
                gfx.push_transform(ts.incoming_dx, 0.0, 1.0, 1.0, cx, body.y + body.h * 0.5);
                self.draw_tools_tab_body(self.tools_tab, gfx, cx, body, ia, mx, my);
                gfx.pop_transform();
            }
            gfx.pop_clip();
        } else {
            self.draw_tools_tab_body(self.tools_tab, gfx, cx, body, a, mx, my);
        }
    }

    fn draw_tools_tab_body(&mut self, tab: usize, gfx: &mut GpuRenderer, cx: f32, body: Rect, a: f32, mx: f32, my: f32) {
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);
        match tab {
            0 => {
                let drop = Rect::new(body.x, body.y, body.w, body.h);
                gfx.draw_dashed_rounded_rect(drop, 16.0, al(card_bg), al(rgba(255, 255, 255, 24)), 1.4);
                gfx.draw_icon(Icon::DropFile, cx, drop.y + 44.0, 22.0, al(accent));
                gfx.draw_text(Rect::new(drop.x, drop.y + 68.0, drop.w, 22.0), "Two-Way Wi-Fi AirDrop & File Shelf", 13.5, 600, al(COL_PRIMARY), AlignH::Center, AlignV::Center, FL_DISPLAY, -0.02);
                gfx.draw_text(Rect::new(drop.x, drop.y + 90.0, drop.w, 18.0), "Drop files onto the notch to send, or scan Receive QR from your iPad / iPhone", 11.0, 400, al(COL_SECONDARY), AlignH::Center, AlignV::Center, 0, 0.0);
                let rec_r = Rect::new(cx - 118.0, drop.y + 124.0, 114.0, 30.0);
                let dz_r = Rect::new(cx + 4.0, drop.y + 124.0, 114.0, 30.0);
                gfx.draw_rounded_rect(rec_r, 10.0, al(if rec_r.contains(mx, my) { COL_GREEN } else { with_alpha(COL_GREEN, 0.90) }), 0, 0.0);
                gfx.draw_text(rec_r, "Receive QR", 11.0, 700, al(rgba(11, 11, 13, 255)), AlignH::Center, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: rec_r, kind: HitKind::OpenReceiveQr });

                gfx.draw_rounded_rect(dz_r, 10.0, al(rgba(255, 255, 255, if dz_r.contains(mx, my) { 26 } else { 14 })), 0, 0.0);
                gfx.draw_text(dz_r, "AI Dropzone", 11.0, 600, al(COL_PRIMARY), AlignH::Center, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: dz_r, kind: HitKind::SwitchMode(PanelMode::Dropzone) });
            }
            1 => {
                let card = Rect::new(body.x, body.y, body.w, body.h);
                gfx.draw_elevated_card(card, 16.0, al(card_bg), al(top_hl));
                if self.prefs.memos.is_empty() {
                    gfx.draw_text(card, "No quick memos saved yet — click Quick Memo on the HUD", 12.0, 500, al(COL_MUTED), AlignH::Center, AlignV::Center, 0, 0.0);
                } else {
                    for (i, m) in self.prefs.memos.iter().rev().take(5).enumerate() {
                        let rr = Rect::new(card.x + 12.0, card.y + 12.0 + i as f32 * 38.0, card.w - 24.0, 32.0);
                        gfx.draw_rounded_rect(rr, 10.0, al(rgba(255, 255, 255, 10)), 0, 0.0);
                        gfx.draw_text(Rect::new(rr.x + 10.0, rr.y, rr.w - 20.0, rr.h), m, 11.5, 400, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);
                    }
                }
            }
            _ => {
                // True iPhone 3-Drum Timer Dials (hr | min | sec) + Presets + Quick Tools + Scratchpad
                let lw = (body.w - 10.0) * 0.48;
                let rw = body.w - 10.0 - lw;
                let lcard = Rect::new(body.x, body.y, lw, body.h);
                let rcard = Rect::new(body.x + lw + 10.0, body.y, rw, body.h);

                gfx.draw_elevated_card(lcard, 16.0, al(card_bg), al(top_hl));
                let hr = self.timer_drum_val(0);
                let mn = self.timer_drum_val(1);
                let sc = self.timer_drum_val(2);
                gfx.draw_text(Rect::new(lcard.x + 12.0, lcard.y + 9.0, 110.0, 16.0), "FOCUS TIMER", 10.0, 600, al(COL_MUTED), AlignH::Left, AlignV::Center, 0, 0.06);
                let total_str = if hr > 0 {
                    format!("{hr:02}:{mn:02}:{sc:02}")
                } else {
                    format!("{mn:02}:{sc:02}")
                };
                gfx.draw_text(Rect::new(lcard.x + lcard.w - 94.0, lcard.y + 9.0, 82.0, 16.0), &total_str, 10.5, 600, al(accent), AlignH::Right, AlignV::Center, FL_DISPLAY | FL_TABULAR, 0.0);

                // 3-Drum iOS Wheel Picker (scroll or drag any column)
                let picker_r = Rect::new(lcard.x + 10.0, lcard.y + 30.0, lcard.w - 20.0, 102.0);
                gfx.draw_rounded_rect(picker_r, 12.0, al(rgba(0, 0, 0, 86)), 0, 0.0);

                gfx.push_rounded_clip(picker_r, 12.0);

                // iOS center glass selection band
                let band_h = 30.0;
                let band_y = picker_r.y + (picker_r.h - band_h) * 0.5;
                let band_r = Rect::new(picker_r.x + 4.0, band_y, picker_r.w - 8.0, band_h);
                gfx.draw_rounded_rect(band_r, 8.0, al(rgba(255, 255, 255, 18)), 0, 0.0);

                let col_w = picker_r.w / 3.0;
                let units = ["hr", "min", "sec"];
                let mid_y = picker_r.y + picker_r.h * 0.5;

                for u in 0..3 {
                    let col_r = Rect::new(picker_r.x + u as f32 * col_w, picker_r.y, col_w, picker_r.h);
                    let is_drag = matches!(self.timer_drum_drag, Some((du, ..)) if du == u);
                    if is_drag || col_r.contains(mx, my) {
                        gfx.draw_rounded_rect(
                            Rect::new(col_r.x + 2.0, col_r.y + 2.0, col_r.w - 4.0, col_r.h - 4.0),
                            9.0,
                            al(rgba(255, 255, 255, if is_drag { 14 } else { 7 })),
                            0,
                            0.0,
                        );
                    }

                    let scroll_ticks = self.timer_wheel_spr[u].value / TIMER_DRUM_ROW_H;
                    let center_tick = scroll_ticks.round() as i32;
                    let modulo = TIMER_DRUM_MOD[u];

                    for tick in (center_tick - 2)..=(center_tick + 2) {
                        let dist = tick as f32 - scroll_ticks;
                        let abs_d = dist.abs();
                        if abs_d > 2.25 {
                            continue;
                        }
                        let f = (1.0 - abs_d).clamp(0.0, 1.0);
                        let focus = f * f * (3.0 - 2.0 * f);
                        let row_alpha = if abs_d < 1.0 {
                            0.42 + 0.58 * focus
                        } else {
                            (0.42 * (1.0 - (abs_d - 1.0) / 1.25)).clamp(0.0, 0.42)
                        };
                        if row_alpha <= 0.02 {
                            continue;
                        }
                        let sz = ((12.0 + 7.5 * focus) * 2.0).round() * 0.5;
                        let wt = if focus > 0.55 { 700 } else if abs_d < 1.35 { 500 } else { 400 };
                        let val = tick.rem_euclid(modulo);
                        let ry = mid_y + dist * TIMER_DRUM_ROW_H - 14.0;
                        gfx.draw_text(
                            Rect::new(col_r.x + 4.0, ry, col_r.w - 30.0, 28.0),
                            &format!("{val:02}"),
                            sz,
                            wt,
                            al(with_alpha(COL_PRIMARY, row_alpha)),
                            AlignH::Right,
                            AlignV::Center,
                            FL_DISPLAY | FL_TABULAR,
                            -0.02,
                        );
                    }

                    // Static unit label on the center band ("hr", "min", "sec")
                    gfx.draw_text(
                        Rect::new(col_r.x + col_r.w - 25.0, band_y, 23.0, band_h),
                        units[u],
                        10.0,
                        600,
                        al(if is_drag { accent } else { COL_SECONDARY }),
                        AlignH::Left,
                        AlignV::Center,
                        0,
                        0.0,
                    );

                    if u < 2 {
                        let sx = col_r.x + col_r.w;
                        gfx.draw_line(sx, picker_r.y + 14.0, sx, picker_r.y + picker_r.h - 14.0, 1.0, al(rgba(255, 255, 255, 14)));
                    }

                    self.hits.push(HitZone { rect: col_r, kind: HitKind::TimerDrumDrag(u, col_r) });
                }

                gfx.pop_clip();

                // Compact quick presets right below the 3-drum dials
                let presets: [u32; 5] = [5, 10, 15, 25, 45];
                let pw = (lcard.w - 36.0) / 5.0;
                for (i, m) in presets.iter().enumerate() {
                    let pr = Rect::new(lcard.x + 10.0 + i as f32 * (pw + 4.0), lcard.y + 138.0, pw, 22.0);
                    let act = hr == 0 && mn == *m && sc == 0;
                    let hv = pr.contains(mx, my);
                    gfx.draw_rounded_rect(
                        pr,
                        7.0,
                        al(if act { with_alpha(accent, 0.22) } else if hv { rgba(255, 255, 255, 22) } else { rgba(255, 255, 255, 11) }),
                        al(if act { accent } else { 0 }),
                        if act { 1.0 } else { 0.0 },
                    );
                    gfx.draw_text(pr, &format!("{m}m"), 10.0, 600, al(if act || hv { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, FL_DISPLAY | FL_TABULAR, 0.0);
                    self.hits.push(HitZone { rect: pr, kind: HitKind::TimerPreset(*m) });
                }

                let sb = Rect::new(lcard.x + 10.0, lcard.y + lcard.h - 40.0, (lcard.w - 28.0) * 0.62, 30.0);
                let rb = Rect::new(sb.x + sb.w + 8.0, sb.y, lcard.w - 28.0 - sb.w, 30.0);
                gfx.draw_rounded_rect(sb, 10.0, al(if sb.contains(mx, my) { rgba(64, 224, 104, 255) } else { COL_GREEN }), 0, 0.0);
                gfx.draw_text(sb, "Start Timer", 11.5, 700, al(rgba(11, 11, 13, 255)), AlignH::Center, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: sb, kind: HitKind::TimerStart });

                gfx.draw_rounded_rect(rb, 10.0, al(rgba(255, 255, 255, if rb.contains(mx, my) { 24 } else { 12 })), 0, 0.0);
                gfx.draw_text(rb, "Reset", 11.5, 500, al(if rb.contains(mx, my) { COL_PRIMARY } else { COL_SECONDARY }), AlignH::Center, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: rb, kind: HitKind::TimerReset });

                // Right: Voice Orb quick card + Scratchpad Notes
                let qt_h = 36.0;
                let q1 = Rect::new(rcard.x, rcard.y, (rcard.w - 8.0) * 0.5, qt_h);
                let q2 = Rect::new(q1.x + q1.w + 8.0, rcard.y, q1.w, qt_h);
                if q1.contains(mx, my) {
                    gfx.draw_rounded_rect(q1, 12.0, al(self.prefs.customization.card_hover_col()), 0, 0.0);
                } else {
                    gfx.draw_elevated_card(q1, 12.0, al(card_bg), al(top_hl));
                }
                gfx.draw_icon(Icon::Mic, q1.x + 22.0, q1.y + 18.0, 12.5, al(accent));
                gfx.draw_text(Rect::new(q1.x + 34.0, q1.y, q1.w - 38.0, qt_h), "Voice Orb", 11.5, 500, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: q1, kind: HitKind::SwitchMode(PanelMode::Voice) });

                if q2.contains(mx, my) {
                    gfx.draw_rounded_rect(q2, 12.0, al(self.prefs.customization.card_hover_col()), 0, 0.0);
                } else {
                    gfx.draw_elevated_card(q2, 12.0, al(card_bg), al(top_hl));
                }
                gfx.draw_icon(Icon::Search, q2.x + 22.0, q2.y + 18.0, 12.5, al(COL_AMBER));
                gfx.draw_text(Rect::new(q2.x + 34.0, q2.y, q2.w - 38.0, qt_h), "Spotlight", 11.5, 500, al(COL_PRIMARY), AlignH::Left, AlignV::Center, 0, 0.0);
                self.hits.push(HitZone { rect: q2, kind: HitKind::SwitchMode(PanelMode::Spotlight) });

                let pad_r = Rect::new(rcard.x, rcard.y + qt_h + 8.0, rcard.w, rcard.h - qt_h - 8.0);
                let focused = self.active_input == ActiveInput::Scratchpad;
                if focused {
                    gfx.draw_rounded_rect(pad_r, 14.0, al(card_bg), al(with_alpha(accent, 0.78)), 1.2);
                } else {
                    gfx.draw_elevated_card(pad_r, 14.0, al(card_bg), al(top_hl));
                }
                let txt = if self.prefs.scratchpad.is_empty() {
                    "Quick scratchpad notes (click to type, auto-saved)..."
                } else {
                    self.prefs.scratchpad.as_str()
                };
                gfx.draw_text(
                    Rect::new(pad_r.x + 12.0, pad_r.y + 10.0, pad_r.w - 24.0, pad_r.h - 20.0),
                    txt,
                    11.5,
                    400,
                    al(if self.prefs.scratchpad.is_empty() { COL_MUTED } else { COL_PRIMARY }),
                    AlignH::Left,
                    AlignV::Top,
                    0,
                    0.0,
                );
                self.hits.push(HitZone { rect: pad_r, kind: HitKind::FocusInput(ActiveInput::Scratchpad) });
            }
        }
    }

    // ==================== PAGE: SPOTLIGHT COMMAND BAR (548 x 316, Alt+Space) ====================
    pub(crate) fn draw_spotlight_page(&mut self, gfx: &mut GpuRenderer, a: f32, mx: f32, my: f32) {
        let cx = self.center_x();
        let w = self.cur_w;
        let left = cx - w * 0.5;
        let pad = 12.0;
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);

        let bar = Rect::new(left + pad, pad, w - pad * 2.0, 42.0);
        gfx.draw_rounded_rect(bar, 14.0, al(card_bg), al(with_alpha(accent, 0.55)), 1.1);
        gfx.draw_icon(Icon::Search, bar.x + 18.0, bar.y + 21.0, 14.0, al(accent));

        let show = if self.spotlight_input.is_empty() {
            "Math (15% of 4800), commands (mute, pause, timer 10m), or Ask NotchFly..."
        } else {
            self.spotlight_input.as_str()
        };
        gfx.draw_text(
            Rect::new(bar.x + 36.0, bar.y, bar.w - 116.0, bar.h),
            show,
            12.5,
            500,
            al(if self.spotlight_input.is_empty() { COL_MUTED } else { COL_PRIMARY }),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        self.hits.push(HitZone { rect: Rect::new(bar.x, bar.y, bar.w - 76.0, bar.h), kind: HitKind::FocusInput(ActiveInput::Spotlight) });

        let kbd = Rect::new(bar.x + bar.w - 74.0, bar.y + 11.0, 62.0, 20.0);
        gfx.draw_rounded_rect(kbd, 6.0, al(rgba(255, 255, 255, 16)), al(rgba(255, 255, 255, 32)), 1.0);
        gfx.draw_text(kbd, &self.prefs.keybinds.spotlight, 9.5, 600, al(COL_SECONDARY), AlignH::Center, AlignV::Center, 0, 0.0);

        let suggestions = [
            ("Start 25m Deep Focus", "Focus timer with ring progress", "ACTION"),
            ("Mute / Unmute System Audio", "Instant CoreAudio control", "SYSTEM"),
            ("Play / Pause Media", "WinRT GSMTC media transport", "MEDIA"),
            ("Customize Notch Studio", "Themes, accent colors, keybinds", "SETTINGS"),
        ];
        for (i, (t, s, tag)) in suggestions.iter().enumerate() {
            let rr = Rect::new(left + pad, 66.0 + i as f32 * 56.0, w - pad * 2.0, 48.0);
            let hv = rr.contains(mx, my);
            if hv {
                gfx.draw_rounded_rect(rr, 12.0, al(with_alpha(accent, 0.16)), al(with_alpha(accent, 0.42)), 1.0);
            } else {
                gfx.draw_elevated_card(rr, 12.0, al(card_bg), al(top_hl));
            }
            gfx.draw_text(Rect::new(rr.x + 12.0, rr.y + 7.0, rr.w - 94.0, 18.0), t, 12.5, 600, al(COL_PRIMARY), AlignH::Left, AlignV::Center, FL_DISPLAY, -0.01);
            gfx.draw_text(Rect::new(rr.x + 12.0, rr.y + 25.0, rr.w - 94.0, 15.0), s, 10.5, 400, al(COL_SECONDARY), AlignH::Left, AlignV::Center, 0, 0.0);
            let pill = Rect::new(rr.x + rr.w - 74.0, rr.y + 14.0, 62.0, 20.0);
            gfx.draw_rounded_rect(pill, 6.0, al(rgba(255, 255, 255, 14)), 0, 0.0);
            gfx.draw_text(pill, tag, 9.0, 700, al(COL_MUTED), AlignH::Center, AlignV::Center, 0, 0.04);
            self.hits.push(HitZone { rect: rr, kind: HitKind::SpotlightRun(i) });
        }
    }

    // ==================== PAGE: LIVE SYNCED LYRICS (604 x 290) ====================
    pub(crate) fn draw_lyrics_page(
        &mut self,
        gfx: &mut GpuRenderer,
        a: f32,
        hw: &HardwareSnapshot,
        be: &BackendSnapshot,
        mx: f32,
        my: f32,
    ) {
        let cx = self.center_x();
        let w = self.cur_w;
        let h = self.cur_h;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = 12.0;
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);

        // Header: < Home | Art + Song (Artist) | -0.5s  +0.0s  +0.5s | ×
        self.draw_home_pill(gfx, left + pad, pad, a, mx, my);

        let song = if !hw.media.song.is_empty() {
            hw.media.song.as_str()
        } else {
            "Live Synced Lyrics"
        };
        let cov_r = Rect::new(left + pad + 76.0, pad + 1.0, 24.0, 24.0);
        if !gfx.draw_album_art(cov_r, 6.0, a) {
            gfx.draw_rounded_rect(cov_r, 6.0, al(rgba(255, 255, 255, 16)), 0, 0.0);
            gfx.draw_icon(Icon::MusicNote, cov_r.x + 12.0, cov_r.y + 12.0, 11.0, al(COL_MUTED));
        }

        let offset_left = right - pad - 156.0;
        let title_x = cov_r.x + cov_r.w + 8.0;
        let title_w = (offset_left - title_x - 8.0).max(80.0);
        if !hw.media.artist.is_empty() {
            gfx.draw_text(
                Rect::new(title_x, pad - 1.0, title_w, 15.0),
                song,
                12.0,
                600,
                al(COL_PRIMARY),
                AlignH::Left,
                AlignV::Center,
                FL_DISPLAY,
                -0.02,
            );
            gfx.draw_text(
                Rect::new(title_x, pad + 13.0, title_w, 13.0),
                &hw.media.artist,
                10.0,
                400,
                al(COL_MUTED),
                AlignH::Left,
                AlignV::Center,
                0,
                0.0,
            );
        } else {
            gfx.draw_text(
                Rect::new(title_x, pad, title_w, 26.0),
                song,
                12.5,
                600,
                al(COL_PRIMARY),
                AlignH::Left,
                AlignV::Center,
                FL_DISPLAY,
                -0.02,
            );
        }

        // Offset controls (-0.1s | +0.0s reset | +0.1s) — saved per track + vocal auto-sync indicator
        let om = Rect::new(right - pad - 156.0, pad + 2.0, 38.0, 22.0);
        let oz = Rect::new(right - pad - 116.0, pad + 2.0, 44.0, 22.0);
        let op = Rect::new(right - pad - 70.0, pad + 2.0, 38.0, 22.0);
        gfx.draw_rounded_rect(om, 7.0, al(rgba(255, 255, 255, if om.contains(mx, my) { 26 } else { 12 })), 0, 0.0);
        gfx.draw_text(om, "-0.1s", 10.0, 600, al(COL_SECONDARY), AlignH::Center, AlignV::Center, FL_TABULAR, 0.0);
        self.hits.push(HitZone { rect: om, kind: HitKind::LyricsOffset(-0.1) });

        let eff_offset = self.lyrics_offset + self.lyric_auto_sync.offset_sec();
        let is_auto = self.lyric_auto_sync.is_locked();
        let has_offset = eff_offset.abs() > 0.04;
        let oz_hv = oz.contains(mx, my);
        let badge_col = if is_auto { COL_CYAN } else { accent };
        if has_offset || oz_hv {
            gfx.draw_rounded_rect(
                oz,
                7.0,
                al(if has_offset {
                    with_alpha(badge_col, if oz_hv { 0.28 } else { 0.18 })
                } else {
                    rgba(255, 255, 255, 16)
                }),
                0,
                0.0,
            );
        }
        gfx.draw_text(
            oz,
            &format!("{:+.1}s", eff_offset),
            10.0,
            600,
            al(if has_offset { badge_col } else { COL_PRIMARY }),
            AlignH::Center,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );
        self.hits.push(HitZone { rect: oz, kind: HitKind::LyricsResetOffset });

        gfx.draw_rounded_rect(op, 7.0, al(rgba(255, 255, 255, if op.contains(mx, my) { 26 } else { 12 })), 0, 0.0);
        gfx.draw_text(op, "+0.1s", 10.0, 600, al(COL_SECONDARY), AlignH::Center, AlignV::Center, FL_TABULAR, 0.0);
        self.hits.push(HitZone { rect: op, kind: HitKind::LyricsOffset(0.1) });

        self.draw_close_circle(gfx, right - pad - 26.0, pad, a, mx, my);

        let stage = Rect::new(left + pad, 46.0, w - pad * 2.0, h - 114.0);
        let has_synced = !hw.lyrics.lines.is_empty();
        let has_plain = !hw.lyrics.plain.is_empty();

        if hw.media.song.is_empty() {
            gfx.draw_text(
                stage,
                "Play a track to see Apple Music-style live synced lyrics",
                13.0,
                500,
                al(COL_MUTED),
                AlignH::Center,
                AlignV::Center,
                FL_DISPLAY,
                -0.01,
            );
        } else if hw.lyrics.loading {
            gfx.draw_text(
                stage,
                "Fetching live synced lyrics...",
                13.0,
                500,
                al(COL_SECONDARY),
                AlignH::Center,
                AlignV::Center,
                FL_DISPLAY,
                -0.01,
            );
        } else if has_synced || has_plain {
            // Unified Apple Music-style smooth sub-pixel spring scroller for both synced & plain lyrics
            let anim_on = hw.windows_animations && !self.prefs.customization.reduced_motion;
            let glow_col = if self.prefs.customization.oklch_tint {
                self.tint_anim.colors_rgba().0
            } else if self.has_alb_palette {
                self.alb_c1
            } else {
                accent
            };

            let amp_norm = ((self.lyric_amp_pos - 1.0) / 0.35).clamp(0.0, 1.0) * self.lyric_inflection_mix;
            let active_synced_idx = if has_synced {
                hw.lyrics.active_index(self.lyric_live_t)
            } else {
                None
            };
            let playing_now = hw.media.playing || be.media.playing;

            gfx.push_rounded_clip(stage, 12.0);
            gfx.draw_ambient_glow(
                stage,
                12.0,
                cx,
                stage.y + stage.h * 0.5,
                165.0 + 28.0 * amp_norm,
                glow_col,
                (0.16 + 0.12 * amp_norm) * a,
            );

            let line_count = if has_synced {
                hw.lyrics.lines.len() as i32
            } else {
                hw.lyrics.plain.len() as i32
            };
            let scroll_idx = self.lyrics_scroll_px.value / LYRIC_ROW_H;
            let center_i = scroll_idx.round() as i32;
            let mid_y = stage.y + stage.h * 0.5 - LYRIC_ROW_H * 0.5;
            let surf_rgb = self.prefs.customization.surface_col();

            // Bypass active press_scope while drawing transformed lyric lines
            gfx.set_press_scope(None);

            for idx in (center_i - 3)..=(center_i + 3) {
                if idx < 0 || idx >= line_count {
                    continue;
                }
                let dist = (idx as f32) - scroll_idx;
                let abs_d = dist.abs();
                if abs_d > 2.85 {
                    continue;
                }

                // Cubic smoothstep focus around active center line
                let f = (1.0 - abs_d).clamp(0.0, 1.0);
                let focus = f * f * (3.0 - 2.0 * f);

                // Apple Music asymmetric opacity curve: upcoming lines stay slightly brighter than past lines
                let is_past = dist < 0.0;
                let mut line_alpha = if abs_d < 1.0 {
                    if is_past {
                        0.30 + 0.70 * focus
                    } else {
                        0.50 + 0.50 * focus
                    }
                } else if abs_d < 2.0 {
                    let t = abs_d - 1.0;
                    if is_past {
                        0.30 * (1.0 - t) + 0.15 * t
                    } else {
                        0.50 * (1.0 - t) + 0.24 * t
                    }
                } else {
                    let end_a = if is_past { 0.15 } else { 0.24 };
                    (end_a * (1.0 - (abs_d - 2.0) / 0.85)).clamp(0.0, end_a)
                };
                if line_alpha <= 0.015 {
                    continue;
                }

                let ry = mid_y + dist * LYRIC_ROW_H;
                let line_cy = ry + LYRIC_ROW_H * 0.5;
                let line_r = Rect::new(stage.x + 18.0, ry, stage.w - 36.0, LYRIC_ROW_H);
                let hovered = has_synced && stage.contains(mx, my) && line_r.contains(mx, my);
                if hovered && abs_d >= 0.45 {
                    line_alpha = (line_alpha + 0.26).min(0.95);
                }

                // Smooth GPU sub-pixel scale (0.80 -> 1.04) + elastic velocity cascade wave
                let scale = 0.80 + 0.24 * focus;
                let cascade_dy = if anim_on {
                    (dist * (-self.lyrics_scroll_px.velocity * 0.015)).clamp(-12.0, 12.0)
                } else {
                    0.0
                };

                let (ts_opt, txt) = if has_synced {
                    let (ts, ref t) = hw.lyrics.lines[idx as usize];
                    (Some(ts), t.as_str())
                } else {
                    (None, hw.lyrics.plain[idx as usize].as_str())
                };

                let wt = if focus > 0.52 { 700 } else if abs_d < 1.15 { 500 } else { 400 };
                gfx.push_transform(0.0, cascade_dy, scale, scale, cx, line_cy);
                if hovered && abs_d >= 0.45 {
                    gfx.draw_rounded_rect(
                        Rect::new(line_r.x + 24.0, line_r.y + 3.0, line_r.w - 48.0, line_r.h - 6.0),
                        10.0,
                        al(rgba(255, 255, 255, 16)),
                        0,
                        0.0,
                    );
                }

                let is_active_line = has_synced
                    && active_synced_idx == Some(idx as usize)
                    && focus > 0.35;
                if let Some((u0, u1, progress)) = is_active_line
                    .then(|| hw.lyrics.active_syllable_at(idx as usize, self.lyric_live_t))
                    .flatten()
                {
                    // Inflection Lyrics: pitch contour -> ±4px vertical micro-float + vibrato shimmer,
                    // loudness/belting -> opacity (0.75->1.0), scale (1.0->1.12x) & bloom, plus feathered sweep.
                    let pitch_float = if anim_on {
                        (-self.lyric_pitch_pos * 4.0 * self.lyric_inflection_mix).clamp(-4.0, 4.0)
                    } else {
                        0.0
                    };
                    let vibrato_dy = if anim_on && hw.vocal.vibrato_depth > 0.05 {
                        hw.vocal.vibrato_phase.sin() * 0.85 * hw.vocal.vibrato_depth * self.lyric_inflection_mix
                    } else {
                        0.0
                    };
                    let syl_scale = if anim_on {
                        1.0 + 0.12 * amp_norm
                    } else {
                        1.0
                    };
                    let fg_alpha = line_alpha * (0.75 + 0.25 * amp_norm);
                    let base_col = al(rgba(136, 136, 136, (line_alpha * 225.0).round() as u8));
                    let active_col = al(with_alpha(COL_PRIMARY, fg_alpha));
                    let bloom_col = al(with_alpha(glow_col, line_alpha));
                    gfx.draw_inflection_lyric_line(
                        line_r,
                        txt,
                        17.0,
                        wt,
                        base_col,
                        active_col,
                        bloom_col,
                        -0.02,
                        u0,
                        u1,
                        progress,
                        (pitch_float + vibrato_dy).clamp(-4.5, 4.5),
                        syl_scale,
                        if anim_on { amp_norm } else { 0.0 },
                    );
                } else {
                    gfx.draw_text(
                        line_r,
                        txt,
                        17.0,
                        wt,
                        al(with_alpha(COL_PRIMARY, line_alpha)),
                        AlignH::Center,
                        AlignV::Center,
                        FL_DISPLAY,
                        -0.02,
                    );
                }
                gfx.pop_transform();

                // Click any synced lyric line to seek straight to that line
                if let Some(ts) = ts_opt {
                    if stage.contains(line_r.x + line_r.w * 0.5, line_cy) {
                        self.hits.push(HitZone {
                            rect: line_r,
                            kind: HitKind::LyricsSeek(ts),
                        });
                    }
                }
            }

            // Subtle breathing instrumental-break indicator when >2.5s without vocals while playing
            if has_synced && playing_now && hw.vocal.has_audio && self.lyric_no_vocal_sec > 2.5 {
                let fade = ((self.lyric_no_vocal_sec - 2.5) / 0.8).clamp(0.0, 1.0) * a;
                for d in 0..3 {
                    let phase = self.lyric_time_sec * 3.2 - (d as f32) * 0.7;
                    let pulse = if anim_on { 0.35 + 0.65 * (0.5 + 0.5 * phase.sin()) } else { 0.6 };
                    let dx = cx + ((d as f32) - 1.0) * 10.0;
                    let dy = stage.y + stage.h - 10.0;
                    gfx.draw_circle(dx, dy, 2.2 + 0.6 * pulse, with_alpha(glow_col, 0.55 * pulse * fade), 0, 0.0);
                }
            }

            // Soft top & bottom glass edge fades so lyrics dissolve smoothly into obsidian surface
            let fade_h = 26.0;
            gfx.draw_v_fade(
                Rect::new(stage.x, stage.y, stage.w, fade_h),
                with_alpha(surf_rgb, a),
                with_alpha(surf_rgb, 0.0),
            );
            gfx.draw_v_fade(
                Rect::new(stage.x, stage.y + stage.h - fade_h, stage.w, fade_h),
                with_alpha(surf_rgb, 0.0),
                with_alpha(surf_rgb, a),
            );

            // Subtle badge for unsynced plain lyrics
            if !has_synced && has_plain {
                let ub = Rect::new(stage.x + stage.w - 102.0, stage.y + 6.0, 94.0, 19.0);
                gfx.draw_rounded_rect(ub, 9.5, al(rgba(255, 255, 255, 18)), 0, 0.0);
                gfx.draw_text(
                    ub,
                    "Unsynced · Scroll",
                    9.5,
                    600,
                    al(COL_SECONDARY),
                    AlignH::Center,
                    AlignV::Center,
                    0,
                    0.0,
                );
            }

            // Compact "Follow" pill when user manually scrolled away from live playback
            if self.lyrics_browse_until.is_some() {
                let fb = Rect::new(stage.x + stage.w - 64.0, stage.y + stage.h - 26.0, 56.0, 20.0);
                let fhv = fb.contains(mx, my);
                gfx.draw_rounded_rect(
                    fb,
                    10.0,
                    al(with_alpha(accent, if fhv { 0.34 } else { 0.22 })),
                    al(with_alpha(accent, 0.50)),
                    1.0,
                );
                gfx.draw_text(
                    fb,
                    "Follow",
                    10.0,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Center,
                    AlignV::Center,
                    0,
                    0.0,
                );
                self.hits.push(HitZone {
                    rect: fb,
                    kind: HitKind::LyricsResumeFollow,
                });
            }

            gfx.pop_clip();
        } else {
            gfx.draw_text(
                Rect::new(stage.x, stage.y + 38.0, stage.w, 28.0),
                &hw.media.song,
                18.0,
                700,
                al(COL_PRIMARY),
                AlignH::Center,
                AlignV::Center,
                FL_DISPLAY,
                -0.02,
            );
            gfx.draw_text(
                Rect::new(stage.x, stage.y + 70.0, stage.w, 20.0),
                &hw.media.artist,
                12.5,
                500,
                al(COL_SECONDARY),
                AlignH::Center,
                AlignV::Center,
                0,
                0.0,
            );
            gfx.draw_text(
                Rect::new(stage.x, stage.y + 96.0, stage.w, 18.0),
                &format!(
                    "No synced lyrics found · {} / {}",
                    fmt_mmss(hw.media.live_pos_sec()),
                    fmt_mmss(hw.media.dur_sec)
                ),
                11.0,
                500,
                al(COL_MUTED),
                AlignH::Center,
                AlignV::Center,
                FL_TABULAR,
                0.0,
            );
        }

        // Bottom seek bar + live timestamps + centered transport controls
        let dur_s = if hw.media.dur_sec > 0.5 { hw.media.dur_sec } else { be.media.dur_sec };
        let pos_s = if let Some(f) = self.seek_scrub_frac {
            f * dur_s
        } else if let Some((f, _)) = self.seek_hold {
            f * dur_s
        } else if hw.media.dur_sec > 0.5 {
            hw.media.live_pos_sec()
        } else {
            be.media.pos_sec
        };

        let seek_r = Rect::new(left + pad + 48.0, h - 55.0, w - pad * 2.0 - 96.0, 4.0);
        gfx.draw_text(
            Rect::new(left + pad + 4.0, h - 61.0, 40.0, 16.0),
            &fmt_mmss(pos_s),
            10.0,
            500,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );
        self.draw_smooth_seek_bar(gfx, seek_r, a, mx, my);
        gfx.draw_text(
            Rect::new(right - pad - 44.0, h - 61.0, 40.0, 16.0),
            &fmt_mmss(dur_s),
            10.0,
            500,
            al(COL_MUTED),
            AlignH::Right,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );

        let playing = hw.media.playing || be.media.playing;
        let btns = [
            (Icon::Prev, "prev_track", false),
            (if playing { Icon::Pause } else { Icon::Play }, "play_pause", true),
            (Icon::Next, "next_track", false),
        ];
        for (i, (ico, cmd, primary)) in btns.iter().enumerate() {
            let bw = if *primary { 34.0 } else { 28.0 };
            let bx = match i {
                0 => cx - 53.0,
                1 => cx - 17.0,
                _ => cx + 25.0,
            };
            let br = Rect::new(bx, h - 41.0, bw, 25.0);
            let hv = br.contains(mx, my);
            if *primary {
                gfx.draw_rounded_rect(br, 10.0, al(rgba(255, 255, 255, if hv { 255 } else { 236 })), 0, 0.0);
                gfx.draw_icon(*ico, br.x + br.w * 0.5, br.y + br.h * 0.5, 11.5, al(rgba(11, 11, 13, 255)));
            } else {
                if hv {
                    gfx.draw_rounded_rect(br, 8.0, al(rgba(255, 255, 255, 24)), 0, 0.0);
                }
                gfx.draw_icon(*ico, br.x + br.w * 0.5, br.y + br.h * 0.5, 11.5, al(if hv { COL_PRIMARY } else { COL_SECONDARY }));
            }
            self.hits.push(HitZone { rect: br, kind: HitKind::MediaAction(cmd) });
        }
    }

    // ==================== PAGE: APPLE WEATHER STUDIO (604 x 276) ====================
    pub(crate) fn draw_weather_page(&mut self, gfx: &mut GpuRenderer, a: f32, hw: &HardwareSnapshot, mx: f32, my: f32) {
        let cx = self.center_x();
        let w = self.cur_w;
        let h = self.cur_h;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = 12.0;
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);
        let wx = &hw.weather;

        // Header: < Home | City + H/L | ×
        self.draw_home_pill(gfx, left + pad, pad, a, mx, my);
        let city = if wx.city.is_empty() { "Local Weather" } else { wx.city.as_str() };
        gfx.draw_text(
            Rect::new(cx - 140.0, pad, 280.0, 26.0),
            &format!("{city}  ·  H:{}°  L:{}°", wx.high_c, wx.low_c),
            12.5,
            600,
            al(COL_PRIMARY),
            AlignH::Center,
            AlignV::Center,
            FL_DISPLAY | FL_TABULAR,
            -0.02,
        );
        self.draw_close_circle(gfx, right - pad - 26.0, pad, a, mx, my);

        let top_y = 48.0;
        let top_h = 148.0;
        let gap = 10.0;
        let hero_w = 192.0;
        let chart_w = w - pad * 2.0 - hero_w - gap;
        let hero_r = Rect::new(left + pad, top_y, hero_w, top_h);
        let chart_r = Rect::new(hero_r.x + hero_w + gap, top_y, chart_w, top_h);

        // --- LEFT HERO CARD: Big Apple SF Pro Display Temperature + Condition + Rain Alert ---
        gfx.draw_elevated_card(hero_r, 16.0, al(card_bg), al(top_hl));
        let (w_ico, sky_col) = match wx.kind {
            WeatherKind::Sun => (Icon::Sun, COL_AMBER),
            WeatherKind::Rain => (Icon::Rain, COL_BLUE),
            WeatherKind::Cloud => (Icon::Cloud, COL_CYAN),
        };
        gfx.draw_ambient_glow(hero_r, 16.0, hero_r.x + 36.0, hero_r.y + 36.0, 128.0, al(sky_col), 0.22);
        gfx.draw_icon(w_ico, hero_r.x + 26.0, hero_r.y + 26.0, 20.0, al(sky_col));
        gfx.draw_text(
            Rect::new(hero_r.x + 44.0, hero_r.y + 14.0, hero_w - 54.0, 24.0),
            &wx.desc,
            11.5,
            500,
            al(COL_SECONDARY),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        gfx.draw_text(
            Rect::new(hero_r.x + 14.0, hero_r.y + 42.0, hero_w - 28.0, 48.0),
            &format!("{}°", wx.temp_c),
            40.0,
            500,
            al(COL_PRIMARY),
            AlignH::Left,
            AlignV::Center,
            FL_DISPLAY | FL_TABULAR,
            -0.03,
        );
        gfx.draw_text(
            Rect::new(hero_r.x + 16.0, hero_r.y + 92.0, hero_w - 32.0, 16.0),
            &format!("Feels like {}°", wx.feels_c),
            11.0,
            500,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );
        if let Some(ref alert) = wx.rain_alert {
            let ar = Rect::new(hero_r.x + 10.0, hero_r.y + top_h - 30.0, hero_w - 20.0, 21.0);
            gfx.draw_rounded_rect(ar, 8.0, al(with_alpha(COL_BLUE, 0.18)), 0, 0.0);
            gfx.draw_text(ar, alert, 9.5, 600, al(COL_CYAN), AlignH::Center, AlignV::Center, 0, 0.0);
        }

        // --- RIGHT CARD: HOURLY TEMPERATURE SPARKLINE CURVE + 6 HOURLY SLOTS ---
        gfx.draw_elevated_card(chart_r, 16.0, al(card_bg), al(top_hl));
        gfx.draw_text(
            Rect::new(chart_r.x + 12.0, chart_r.y + 9.0, 180.0, 15.0),
            "HOURLY FORECAST",
            9.5,
            600,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            0,
            0.06,
        );

        let slots: Vec<_> = wx.hourly.iter().take(6).cloned().collect();
        if slots.len() >= 2 {
            let min_t = slots.iter().map(|s| s.temp_c).min().unwrap_or(15) as f32;
            let max_t = slots.iter().map(|s| s.temp_c).max().unwrap_or(28) as f32;
            let span = (max_t - min_t).max(4.0);
            let norm: Vec<f32> = slots.iter().map(|s| ((s.temp_c as f32 - min_t) / span).clamp(0.08, 0.94)).collect();
            gfx.draw_sparkline(
                Rect::new(chart_r.x + 24.0, chart_r.y + 32.0, chart_r.w - 48.0, 48.0),
                &norm,
                sky_col,
                sky_col,
                a,
            );

            let sw = (chart_r.w - 20.0) / slots.len() as f32;
            for (i, sl) in slots.iter().enumerate() {
                let sx = chart_r.x + 10.0 + i as f32 * sw;
                gfx.draw_text(
                    Rect::new(sx, chart_r.y + 88.0, sw, 16.0),
                    &format!("{}°", sl.temp_c),
                    11.5,
                    600,
                    al(if i == 0 { COL_PRIMARY } else { COL_SECONDARY }),
                    AlignH::Center,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    0.0,
                );
                let (si, sc) = match sl.kind {
                    WeatherKind::Sun => (Icon::Sun, COL_AMBER),
                    WeatherKind::Rain => (Icon::Rain, COL_BLUE),
                    WeatherKind::Cloud => (Icon::Cloud, rgba(203, 213, 225, 255)),
                };
                gfx.draw_icon(si, sx + sw * 0.5, chart_r.y + 112.0, 12.0, al(sc));
                let sub_lbl = if sl.rain_pct >= 30 {
                    format!("{}%", sl.rain_pct)
                } else {
                    sl.label.clone()
                };
                gfx.draw_text(
                    Rect::new(sx, chart_r.y + 126.0, sw, 14.0),
                    &sub_lbl,
                    9.5,
                    500,
                    al(if sl.rain_pct >= 30 { COL_CYAN } else { COL_MUTED }),
                    AlignH::Center,
                    AlignV::Center,
                    FL_TABULAR,
                    0.0,
                );
            }
        }

        // --- BOTTOM 4 APPLE WEATHER METRIC CARDS (UV | Humidity | Wind | Sunrise/Sunset) ---
        let bot_y = top_y + top_h + 10.0;
        let bot_h = h - bot_y - pad;
        let mw = (w - pad * 2.0 - 24.0) / 4.0;
        let uv_lbl = match wx.uv_index {
            0..=2 => "Low",
            3..=5 => "Moderate",
            6..=7 => "High",
            _ => "Very High",
        };
        let metrics = [
            ("UV INDEX", format!("{} · {uv_lbl}", wx.uv_index), if wx.uv_index >= 6 { COL_AMBER } else { COL_GREEN }),
            ("HUMIDITY", format!("{}%", wx.humidity), COL_CYAN),
            ("WIND", format!("{} km/h", wx.wind_kmph), accent),
            ("SUNSET", wx.sunset.clone(), COL_AMBER),
        ];
        for (i, (title, val, col)) in metrics.iter().enumerate() {
            let mr = Rect::new(left + pad + i as f32 * (mw + 8.0), bot_y, mw, bot_h);
            gfx.draw_elevated_card(mr, 13.0, al(card_bg), al(top_hl));
            gfx.draw_text(Rect::new(mr.x + 10.0, mr.y + 7.0, mr.w - 20.0, 13.0), title, 9.0, 600, al(COL_MUTED), AlignH::Left, AlignV::Center, 0, 0.06);
            gfx.draw_text(Rect::new(mr.x + 10.0, mr.y + 24.0, mr.w - 20.0, 22.0), val, 13.0, 600, al(*col), AlignH::Left, AlignV::Center, FL_DISPLAY | FL_TABULAR, -0.02);
        }
    }
}
