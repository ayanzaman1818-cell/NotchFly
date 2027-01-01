//! Persistent Apple HIG Settings Studio Preferences (General, Customize, Keybinds, Updates, Tasks & Memos).
//! Saved atomically to `%APPDATA%\JARVIS-Notch\prefs.json` so every slider, theme, accent color,
//! toggle, and custom keybind works live at 144Hz and persists across restarts.

#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ffi::rgba;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ThemePreset {
    Obsidian,
    Oled,
    Midnight,
    Graphite,
}

impl ThemePreset {
    pub const ALL: [ThemePreset; 4] = [
        ThemePreset::Obsidian,
        ThemePreset::Oled,
        ThemePreset::Midnight,
        ThemePreset::Graphite,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Obsidian => "Obsidian",
            Self::Oled => "Pitch OLED",
            Self::Midnight => "Midnight",
            Self::Graphite => "Graphite",
        }
    }

    pub fn surface_rgb(self) -> [u8; 3] {
        match self {
            Self::Obsidian => [11, 11, 13],  // #0B0B0D
            Self::Oled => [0, 0, 0],         // #000000
            Self::Midnight => [15, 17, 26],  // #0F111A
            Self::Graphite => [22, 22, 27],  // #16161B
        }
    }

    pub fn card_rgb(self) -> [u8; 3] {
        match self {
            Self::Obsidian => [23, 23, 28],  // #17171C (crisp tonal lift over #0B0B0D)
            Self::Oled => [16, 16, 20],      // #101014 (tonal lift over #000000)
            Self::Midnight => [26, 30, 44],  // #1A1E2C
            Self::Graphite => [34, 34, 42],  // #22222A
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum AnimSpeed {
    Snappy,
    Balanced,
    Smooth,
    Instant,
}

impl AnimSpeed {
    pub const ALL: [AnimSpeed; 4] = [
        AnimSpeed::Snappy,
        AnimSpeed::Balanced,
        AnimSpeed::Smooth,
        AnimSpeed::Instant,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Snappy => "Snappy",
            Self::Balanced => "Balanced",
            Self::Smooth => "Smooth",
            Self::Instant => "Instant",
        }
    }

    pub fn omegas(self) -> (f32, f32) {
        match self {
            Self::Snappy => (17.5, 20.5),
            Self::Balanced => (13.6, 16.0),
            Self::Smooth => (9.6, 11.4),
            Self::Instant => (60.0, 60.0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum HoldKey {
    RightAlt,
    RightCtrl,
    CapsLock,
    F8,
    Disabled,
}

impl HoldKey {
    pub fn label(self) -> &'static str {
        match self {
            Self::RightAlt => "Right Alt",
            Self::RightCtrl => "Right Ctrl",
            Self::CapsLock => "Caps Lock",
            Self::F8 => "F8",
            Self::Disabled => "Disabled",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::RightAlt => Self::RightCtrl,
            Self::RightCtrl => Self::CapsLock,
            Self::CapsLock => Self::F8,
            Self::F8 => Self::Disabled,
            Self::Disabled => Self::RightAlt,
        }
    }
}

pub const ACCENT_SWATCHES: [[u8; 3]; 7] = [
    [10, 132, 255],  // #0A84FF Apple Blue
    [48, 209, 88],   // #30D158 Emerald Green
    [255, 159, 10],  // #FF9F0A Amber
    [255, 69, 58],   // #FF453A Coral Red
    [94, 92, 230],   // #5E5CE6 Indigo
    [50, 173, 230],  // #32ADE6 Cyan
    [255, 55, 95],   // #FF375F Rose
];

pub fn rgb_hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum FullscreenMode {
    Hide,
    Passive,
    OnTop,
}

impl FullscreenMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hide => "Hide",
            Self::Passive => "Passive Bar",
            Self::OnTop => "Stay On Top",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Hide => Self::Passive,
            Self::Passive => Self::OnTop,
            Self::OnTop => Self::Hide,
        }
    }
}

impl Default for FullscreenMode {
    fn default() -> Self {
        Self::Hide
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomizationPrefs {
    pub theme: ThemePreset,
    pub surface_rgb: [u8; 3],
    pub card_rgb: [u8; 3],
    pub accent_rgb: [u8; 3],
    pub glass_opacity: f32,
    pub border_opacity: f32,
    pub album_tint: f32,
    pub pill_width_scale: f32,
    pub pill_height: f32,
    pub corner_radius: f32,
    pub x_offset: f32,
    pub anim_speed: AnimSpeed,
    pub focus_minutes: u32,
    pub clock_24h: bool,
    pub show_weather: bool,
    pub show_ambient_clock: bool,
    pub show_album_glow: bool,
    pub fullscreen_hide: bool,
    pub auto_hide_idle: bool,
    pub sound_effects: bool,
    pub win_event_fullscreen: bool,
    pub fullscreen_mode: FullscreenMode,
    pub fullscreen_allow_apps: Vec<String>,
    pub fullscreen_deny_apps: Vec<String>,
    pub orb_v2: bool,
    pub micro_morphs: bool,
    pub oklch_tint: bool,
    pub improved_glass: bool,
    pub reduced_motion: bool,
    pub context_morph: bool,
}

impl Default for CustomizationPrefs {
    fn default() -> Self {
        Self {
            theme: ThemePreset::Obsidian,
            surface_rgb: ThemePreset::Obsidian.surface_rgb(),
            card_rgb: ThemePreset::Obsidian.card_rgb(),
            accent_rgb: [10, 132, 255], // #0A84FF
            glass_opacity: 0.94,
            border_opacity: 0.12,
            album_tint: 1.0,
            pill_width_scale: 1.0,
            pill_height: 30.0,
            corner_radius: 28.0,
            x_offset: 0.0,
            anim_speed: AnimSpeed::Balanced,
            focus_minutes: 25,
            clock_24h: false,
            show_weather: true,
            show_ambient_clock: true,
            show_album_glow: true,
            fullscreen_hide: true,
            auto_hide_idle: false,
            sound_effects: true,
            win_event_fullscreen: false,
            fullscreen_mode: FullscreenMode::Hide,
            fullscreen_allow_apps: Vec::new(),
            fullscreen_deny_apps: Vec::new(),
            orb_v2: true,
            micro_morphs: true,
            oklch_tint: true,
            improved_glass: true,
            reduced_motion: false,
            context_morph: true,
        }
    }
}

impl CustomizationPrefs {
    pub fn apply_theme(&mut self, preset: ThemePreset) {
        self.theme = preset;
        self.surface_rgb = preset.surface_rgb();
        self.card_rgb = preset.card_rgb();
    }

    pub fn surface_col(&self) -> u32 {
        let a = (self.glass_opacity.clamp(0.70, 1.0) * 255.0).round() as u8;
        rgba(self.surface_rgb[0], self.surface_rgb[1], self.surface_rgb[2], a)
    }

    pub fn card_col(&self) -> u32 {
        let a = ((self.glass_opacity * 0.96).clamp(0.70, 1.0) * 255.0).round() as u8;
        rgba(self.card_rgb[0], self.card_rgb[1], self.card_rgb[2], a)
    }

    pub fn card_hover_col(&self) -> u32 {
        let r = self.card_rgb[0].saturating_add(12);
        let g = self.card_rgb[1].saturating_add(12);
        let b = self.card_rgb[2].saturating_add(14);
        rgba(r, g, b, 240)
    }

    pub fn rim_col(&self) -> u32 {
        let a = (self.border_opacity.clamp(0.0, 0.35) * 255.0).round() as u8;
        rgba(255, 255, 255, a)
    }

    pub fn card_rim_col(&self) -> u32 {
        let a = ((self.border_opacity * 0.70).clamp(0.0, 0.30) * 255.0).round() as u8;
        rgba(255, 255, 255, a)
    }

    /// Faint top inner bevel highlight for borderless tonal elevation cards.
    pub fn top_highlight_col(&self) -> u32 {
        let a = ((self.border_opacity * 0.55).clamp(0.04, 0.14) * 255.0).round() as u8;
        rgba(255, 255, 255, a)
    }

    /// Subtle stepped fill for grouped rows sitting inside elevated cards (no 1px border).
    pub fn row_col(&self) -> u32 {
        rgba(255, 255, 255, 11)
    }

    pub fn row_hover_col(&self) -> u32 {
        rgba(255, 255, 255, 22)
    }

    pub fn accent_col(&self) -> u32 {
        rgba(self.accent_rgb[0], self.accent_rgb[1], self.accent_rgb[2], 255)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct KeybindPrefs {
    pub dashboard: String,
    pub voice: String,
    pub spotlight: String,
    pub dictate_toggle: String,
    pub dictate_hold: HoldKey,
    pub repaste: String,
    pub settings: String,
    pub dropzone: String,
    pub quick_memo: String,
    pub mute_voice: String,
}

impl Default for KeybindPrefs {
    fn default() -> Self {
        Self {
            dashboard: "Ctrl+/".into(),
            voice: "Ctrl+Alt+Space".into(),
            spotlight: "Alt+Space".into(),
            dictate_toggle: "Ctrl+Shift+D".into(),
            dictate_hold: HoldKey::RightAlt,
            repaste: "Alt+Shift+Z".into(),
            settings: "Ctrl+,".into(),
            dropzone: "Ctrl+Shift+U".into(),
            quick_memo: "Ctrl+Shift+M".into(),
            mute_voice: "Ctrl+Shift+V".into(),
        }
    }
}

impl KeybindPrefs {
    pub fn get_slot(&self, idx: usize) -> &str {
        match idx {
            0 => &self.dashboard,
            1 => &self.voice,
            2 => &self.spotlight,
            3 => &self.dictate_toggle,
            5 => &self.repaste,
            6 => &self.settings,
            7 => &self.dropzone,
            8 => &self.quick_memo,
            9 => &self.mute_voice,
            _ => "",
        }
    }

    pub fn set_slot(&mut self, idx: usize, val: String) {
        match idx {
            0 => self.dashboard = val,
            1 => self.voice = val,
            2 => self.spotlight = val,
            3 => self.dictate_toggle = val,
            5 => self.repaste = val,
            6 => self.settings = val,
            7 => self.dropzone = val,
            8 => self.quick_memo = val,
            9 => self.mute_voice = val,
            _ => {}
        }
    }
}

/// Parse a shortcut string like `"Ctrl+/"`, `"Ctrl+Alt+Space"`, `"Alt+Space"`, `"Ctrl+Shift+M"`
/// into `(ctrl, alt, shift, vk_code)`.
pub fn parse_hotkey(spec: &str) -> Option<(bool, bool, bool, u16)> {
    let s = spec.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("Disabled") {
        return None;
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut key_tok = "";
    for part in s.split('+') {
        let p = part.trim();
        if p.eq_ignore_ascii_case("Ctrl") || p.eq_ignore_ascii_case("Control") {
            ctrl = true;
        } else if p.eq_ignore_ascii_case("Alt") {
            alt = true;
        } else if p.eq_ignore_ascii_case("Shift") {
            shift = true;
        } else if !p.is_empty() {
            key_tok = p;
        }
    }
    let vk: u16 = match key_tok.to_ascii_uppercase().as_str() {
        "SPACE" => 0x20,
        "/" | "SLASH" => 0xBF,      // VK_OEM_2
        "," | "COMMA" => 0xBC,      // VK_OEM_COMMA
        "." | "PERIOD" => 0xBE,     // VK_OEM_PERIOD
        ";" => 0xBA,                // VK_OEM_1
        "-" => 0xBD,
        "=" => 0xBB,
        "[" => 0xDB,
        "]" => 0xDD,
        "TAB" => 0x09,
        "ENTER" => 0x0D,
        "F1" => 0x70,
        "F2" => 0x71,
        "F3" => 0x72,
        "F4" => 0x73,
        "F5" => 0x74,
        "F6" => 0x75,
        "F7" => 0x76,
        "F8" => 0x77,
        "F9" => 0x78,
        "F10" => 0x79,
        "F11" => 0x7A,
        "F12" => 0x7B,
        k if k.len() == 1 => {
            let b = k.as_bytes()[0];
            if b.is_ascii_alphanumeric() {
                b as u16
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some((ctrl, alt, shift, vk))
}

pub fn format_vk_combo(ctrl: bool, alt: bool, shift: bool, vk: u16) -> Option<String> {
    let key_name: String = match vk {
        0x20 => "Space".into(),
        0xBF => "/".into(),
        0xBC => ",".into(),
        0xBE => ".".into(),
        0xBA => ";".into(),
        0xBD => "-".into(),
        0xBB => "=".into(),
        0xDB => "[".into(),
        0xDD => "]".into(),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => ((vk as u8) as char).to_string(),
        _ => return None,
    };
    let mut parts: Vec<String> = Vec::new();
    if ctrl {
        parts.push("Ctrl".into());
    }
    if alt {
        parts.push("Alt".into());
    }
    if shift {
        parts.push("Shift".into());
    }
    parts.push(key_name);
    Some(parts.join("+"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum TtsBackend {
    Sapi,
    Kokoro,
    Edge,
}

impl TtsBackend {
    pub fn api_str(self) -> &'static str {
        match self {
            Self::Sapi => "sapi",
            Self::Kokoro => "kokoro",
            Self::Edge => "edge",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sapi => "SAPI",
            Self::Kokoro => "Kokoro-82M",
            Self::Edge => "Edge (Opt-in)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Sapi => Self::Kokoro,
            Self::Kokoro => Self::Edge,
            Self::Edge => Self::Sapi,
        }
    }
}

impl Default for TtsBackend {
    fn default() -> Self {
        Self::Sapi
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum AiProvider {
    Local,
    OpenAI,
    Anthropic,
    Gemini,
    Groq,
    OpenRouter,
    Custom,
}

impl AiProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "Local (LM Studio / Ollama)",
            Self::OpenAI => "OpenAI",
            Self::Anthropic => "Anthropic (Claude)",
            Self::Gemini => "Google Gemini",
            Self::Groq => "Groq",
            Self::OpenRouter => "OpenRouter",
            Self::Custom => "Custom OpenAI-Compat",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::OpenAI => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Gemini => "Gemini",
            Self::Groq => "Groq",
            Self::OpenRouter => "OpenRouter",
            Self::Custom => "Custom",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::Local => "http://127.0.0.1:1234/v1",
            Self::OpenAI => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            Self::Groq => "https://api.groq.com/openai/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Custom => "",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::Local => "local-model",
            Self::OpenAI => "gpt-4o-mini",
            Self::Anthropic => "claude-sonnet-4-5",
            Self::Gemini => "gemini-2.5-flash",
            Self::Groq => "llama-3.3-70b-versatile",
            Self::OpenRouter => "openai/gpt-4o-mini",
            Self::Custom => "",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Local => Self::OpenAI,
            Self::OpenAI => Self::Anthropic,
            Self::Anthropic => Self::Gemini,
            Self::Gemini => Self::Groq,
            Self::Groq => Self::OpenRouter,
            Self::OpenRouter => Self::Custom,
            Self::Custom => Self::Local,
        }
    }
}

impl Default for AiProvider {
    fn default() -> Self {
        Self::Local
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralPrefs {
    pub user_name: String,
    pub city: String,
    pub ai_provider: AiProvider,
    pub ai_api_key: String,
    pub ai_model: String,
    pub ai_base_url: String,
    pub gemini_key: String,
    pub groq_key: String,
    pub wake_word: bool,
    pub live_notifs: bool,
    pub duck_audio: bool,
    pub speak_reply: bool,
    pub startup_boot: bool,
    pub streaming_agent: bool,
    pub permission_gate: bool,
    pub neural_wake_word: bool,
    pub wake_threshold: f32,
    pub wake_patience: u32,
    pub tts_backend: TtsBackend,
    pub tts_barge_in: bool,
    pub live_activities_api: bool,
    pub mobile_companion_v2: bool,
    pub companion_max_mb: u32,
}

impl Default for GeneralPrefs {
    fn default() -> Self {
        Self {
            user_name: "User".into(),
            city: "Dhaka".into(),
            ai_provider: AiProvider::Local,
            ai_api_key: String::new(),
            ai_model: String::new(),
            ai_base_url: String::new(),
            gemini_key: String::new(),
            groq_key: String::new(),
            wake_word: true,
            live_notifs: true,
            duck_audio: true,
            speak_reply: true,
            startup_boot: false,
            streaming_agent: false,
            permission_gate: false,
            neural_wake_word: false,
            wake_threshold: 0.45,
            wake_patience: 2,
            tts_backend: TtsBackend::Sapi,
            tts_barge_in: false,
            live_activities_api: false,
            mobile_companion_v2: false,
            companion_max_mb: 256,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatePrefs {
    pub auto_update: bool,
    pub interval_sec: u32,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self {
            auto_update: true,
            interval_sec: 1800, // 30m sensible background cadence (was 45s)
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskItem {
    pub id: u64,
    pub text: String,
    pub done: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NotchPrefs {
    pub prefs_version: u32,
    pub customization: CustomizationPrefs,
    pub keybinds: KeybindPrefs,
    pub general: GeneralPrefs,
    pub updates: UpdatePrefs,
    pub tasks: Vec<TaskItem>,
    pub memos: Vec<String>,
    pub scratchpad: String,
}

impl Default for NotchPrefs {
    fn default() -> Self {
        Self {
            prefs_version: 1,
            customization: CustomizationPrefs::default(),
            keybinds: KeybindPrefs::default(),
            general: GeneralPrefs::default(),
            updates: UpdatePrefs::default(),
            tasks: vec![
                TaskItem { id: 1, text: "Review architecture & notes".into(), done: false },
                TaskItem { id: 2, text: "Deep Work · Systems Design".into(), done: false },
            ],
            memos: Vec::new(),
            scratchpad: String::new(),
        }
    }
}

/// Returns `%APPDATA%\NotchFly`, automatically migrating saved settings & tokens from legacy
/// `%APPDATA%\JARVIS-Notch` on first run so existing users lose nothing.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let new_dir = base.join("NotchFly");
    let legacy_dir = base.join("JARVIS-Notch");
    if !new_dir.join("prefs.json").exists() && legacy_dir.exists() {
        let _ = fs::create_dir_all(&new_dir);
        for fname in ["prefs.json", "bridge_token", "activity_token"] {
            let src = legacy_dir.join(fname);
            let dst = new_dir.join(fname);
            if src.exists() && !dst.exists() {
                let _ = fs::copy(&src, &dst);
            }
        }
    }
    new_dir
}

fn prefs_path() -> PathBuf {
    data_dir().join("prefs.json")
}

fn read_env_key(key: &str) -> Option<String> {
    if let Ok(v) = std::env::var(key) {
        if !v.trim().is_empty() {
            return Some(v.trim().to_string());
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..6 {
            if let Some(dir) = cur {
                candidates.push(dir.join(".env"));
                cur = dir.parent().map(|p| p.to_path_buf());
            }
        }
    }
    candidates.push(PathBuf::from(r"g:\jarvis\.env"));
    for path in candidates {
        if let Ok(raw) = fs::read_to_string(&path) {
            for line in raw.lines() {
                let s = line.trim();
                if s.is_empty() || s.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = s.split_once('=') {
                    if k.trim() == key {
                        let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                        if !val.is_empty() {
                            return Some(val);
                        }
                    }
                }
            }
        }
    }
    None
}

impl NotchPrefs {
    pub fn load() -> Self {
        let p = prefs_path();
        let mut prefs = if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(mut parsed) = serde_json::from_str::<NotchPrefs>(raw.trim_start_matches('\u{feff}')) {
                // Migrate aggressive legacy 45s update polling to 30m
                if parsed.updates.interval_sec == 45 {
                    parsed.updates.interval_sec = 1800;
                }
                // Upgrade legacy low-contrast Obsidian card_rgb to crisper tonal step
                if parsed.customization.theme == ThemePreset::Obsidian
                    && parsed.customization.card_rgb == [20, 20, 24]
                {
                    parsed.customization.card_rgb = ThemePreset::Obsidian.card_rgb();
                }
                parsed
            } else {
                Self::default()
            }
        } else {
            Self::default()
        };

        // Migrate v0 prefs once to enable transitions & polish flags by default
        if prefs.prefs_version < 1 {
            prefs.customization.orb_v2 = true;
            prefs.customization.micro_morphs = true;
            prefs.customization.oklch_tint = true;
            prefs.customization.improved_glass = true;
            prefs.prefs_version = 1;
            prefs.save();
        }

        // Auto-hydrate Groq & Gemini keys from .env when not explicitly set in prefs.json
        if prefs.general.groq_key.trim().is_empty() {
            if let Some(k) = read_env_key("GROQ_API_KEY") {
                prefs.general.groq_key = k;
            }
        }
        if prefs.general.gemini_key.trim().is_empty() {
            if let Some(k) = read_env_key("GEMINI_API_KEY") {
                prefs.general.gemini_key = k;
            }
        }
        prefs
    }

    pub fn save(&self) {
        let p = prefs_path();
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(&p, json);
        }
    }
}
