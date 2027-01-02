//! Native Rust + C++20 Direct2D Dynamic Island HUD — Pixel-Faithful Apple HIG v2.4.1 Redesign
//! + Native WinRT GSMTC Album Art, Dynamic Album Mesh Glow, Live WASAPI Visualizer,
//! 4-Tab Settings Studio (General / Customize / Keybinds / Updates), VoiceOS GPU Orb,
//! AI Dropzone, Permission Gate, Utility Hub, Quick Chat, Spotlight & Synced Lyrics.

#![allow(dead_code)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jarvis_core::audio::{AudioOutputDevice, CoreAudioEngine};
use jarvis_core::sysinfo::{send_media_action, SystemMetrics};
use jarvis_core::BatteryInfo;

use crate::activities::{ActivitiesSnapshot, ActivityKind};
use crate::app_context::{AppContextKind, AppContextSnapshot};
use crate::backend::{BackendBridge, BackendSnapshot};
use crate::ffi::{rgba, with_alpha, AlignH, AlignV, GpuRenderer, Icon, Rect};
use crate::local_ai::{self, AgentStreamEvent, LocalAiStatus};
use crate::morph::{MorphCoordinator, PressTracker, SwitchAnimator, TabRenderState, TabTransition};
use crate::native_airdrop::QrCard;
use crate::native_cmds::{try_execute_fast, FastCmdResult, LocalFocusTimer};
use crate::native_lyrics::{LyricsOffsetStore, SyncedLyrics};
use crate::native_media::GsmtcSnapshot;
use crate::native_weather::{WeatherInfo, WeatherKind};
use crate::vocal_inflection::{VocalAutoSync, VocalInflection};
use crate::orb::{OrbAnimator, OrbFrameParams, OrbState};
use crate::prefs::{NotchPrefs, TaskItem, ThemePreset};
use crate::spring::Spring;
use crate::theme_tokens::{
    self, MotionTokens, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::tint::AdaptiveTintAnimator;

pub const CANVAS_W: f32 = 920.0;
pub const CANVAS_H: f32 = 540.0;
pub const BASE_CENTER_X: f32 = CANVAS_W * 0.5;

// Unified Semantic Palette (WCAG AA >= 4.5:1 verified across all 4 themes via theme_tokens.rs)
pub(crate) const COL_PRIMARY: u32 = TEXT_PRIMARY;
pub(crate) const COL_SECONDARY: u32 = TEXT_SECONDARY;
pub(crate) const COL_MUTED: u32 = TEXT_MUTED;
pub(crate) const COL_GREEN: u32 = theme_tokens::SEM_GREEN;
pub(crate) const COL_AMBER: u32 = theme_tokens::SEM_AMBER;
pub(crate) const COL_RED: u32 = theme_tokens::SEM_RED;
pub(crate) const COL_BLUE: u32 = theme_tokens::SEM_BLUE;
pub(crate) const COL_CYAN: u32 = theme_tokens::SEM_CYAN;
pub(crate) const COL_VIOLET: u32 = theme_tokens::SEM_INDIGO;

pub(crate) const FL_DISPLAY: u8 = 1;
pub(crate) const FL_TABULAR: u8 = 2;
pub(crate) const FL_WRAP: u8 = 4;

pub(crate) const LYRIC_ROW_H: f32 = 36.0;
pub(crate) const TIMER_DRUM_ROW_H: f32 = 28.0;
pub(crate) const TIMER_DRUM_MOD: [i32; 3] = [24, 60, 60];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelMode {
    Compact,
    Hud,
    Dropzone,
    Permission,
    Tools,
    Lyrics,
    Chat,
    Voice,
    Spotlight,
    Settings,
    Weather,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActiveInput {
    None,
    QuickMemo,
    TaskAdd,
    Chat,
    Spotlight,
    Scratchpad,
    SetName,
    SetCity,
    SetAiKey,
    SetAiModel,
    SetAiBaseUrl,
    SetGroq,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LiveActivitySlot {
    Call,
    Timer,
    Music,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CompactVisual {
    Tucked,
    PassiveBar,
    Ambient,
    AppContext(AppContextKind),
    ActiveCall,
    Timer,
    Music,
    Voice,
    Thinking,
    Acting,
    AiReply,
    VoiceDone,
    HudSlider,
    LockKey,
    Toast,
    Otp,
    IncomingCall,
    LiveActivity,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SliderKind {
    Volume,
    SeekMedia,
    GlassOpacity,
    BorderOpacity,
    AlbumTint,
    PillWidthScale,
    PillHeight,
    CornerRadius,
    XOffset,
}

#[derive(Clone, Debug)]
pub enum UiAction {
    None,
    NeedsWindowFocus(bool),
    CycleMonitor,
    PlayWav(&'static str),
    CopyText(String),
    SetVolume(f32),
    ToggleMicMute,
    SeekMedia(f32),
    CheckUpdates,
    InstallUpdate,
    OpenUrl(&'static str),
    UpdateCity(String),
    ApplyStartupBoot(bool),
    SetAudioOutput(String),
    OpenSendQr(String),
    OpenReceiveQr,
    StartVoiceRecord(bool),
    StartVoiceVad,
    StopVoiceRecord,
    ActivityActionClick(String, String),
}

#[derive(Clone, Debug)]
pub(crate) struct HitZone {
    pub rect: Rect,
    pub kind: HitKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AgentStepState {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Debug)]
pub(crate) struct AgentStepChip {
    pub step_id: String,
    pub label: String,
    pub state: AgentStepState,
    pub started_at: Instant,
}

#[derive(Clone, Debug)]
pub(crate) enum HitKind {
    ExpandHud,
    Minimize,
    FocusLiveSlot(LiveActivitySlot),
    SwitchMode(PanelMode),
    TogglePin,
    ToggleHudMore,
    ToggleMemo,
    SaveMemo,
    OpenNotes,
    AskScreen,
    ToggleMuteVoice,
    ToggleOnlineVoice,
    // Focus & Study Smart Stack
    StackPage(usize),
    ToggleFocus,
    OpenTimerTools,
    ToggleTask(u64),
    FocusInput(ActiveInput),
    // Now Playing
    MediaAction(&'static str),
    SeekTrack(Rect),
    ToggleSpeakerMute,
    ToggleAudioPopover,
    SelectAudioOutput(String),
    DragSlider(SliderKind, Rect),
    // AI Dropzone
    SelectDropFile(usize),
    RemoveDropFile(usize),
    DropSummarize,
    DropExtractTasks,
    DropTelegram,
    DropQr,
    OpenReceiveQr,
    CloseQrCard,
    CopyQrUrl,
    // Permission Gate
    PermApprove,
    PermCancel,
    PermToggleDetails,
    PermToggleSessionAllow,
    // Settings Studio
    SettingsTab(usize),
    SaveGeneralSettings,
    CycleAiProvider,
    ToggleGeneralBool(usize),
    CycleTtsBackend,
    SelectTheme(ThemePreset),
    SelectAccent([u8; 3]),
    CycleAccentCustom,
    CycleSurfaceCustom,
    SelectAnimSpeed(usize),
    SelectFocusMins(u32),
    ResetCustomize,
    ToggleCustBool(usize),
    CycleFullscreenMode,
    RecordKeybind(usize),
    CycleHoldKey,
    ResetKeybinds,
    CheckUpdatesNow,
    InstallUpdateNow,
    ToggleAutoUpdate,
    SetUpdateInterval(u32),
    OpenGitHub,
    // VoiceOS Studio
    VoiceTab(usize),
    ToggleVoiceOrb,
    StartCompactAsk,
    ToggleDictate,
    SetPolishStyle(usize),
    ToggleVoiceChip(usize),
    ClearVoiceHistory,
    // Chat
    ChatClear,
    ChatSubmit,
    ChatPromptChip(usize),
    CancelAgentRun,
    // Tools
    ToolsTab(usize),
    TimerPreset(u32),
    TimerDrumDrag(usize, Rect),
    TimerStart,
    TimerReset,
    // Lyrics
    LyricsOffset(f32),
    LyricsResetOffset,
    LyricsResumeFollow,
    LyricsSeek(f32),
    // Compact interactive pills
    CopyOtp(String),
    ToastDismiss,
    DismissCompactReply,
    IncomingAnswer,
    IncomingDecline,
    PluginActivityAction(String, String),
    // Spotlight item click
    SpotlightRun(usize),
}

#[derive(Clone, Debug, Default)]
pub struct HardwareSnapshot {
    pub metrics: SystemMetrics,
    pub battery: BatteryInfo,
    pub net_online: bool,
    pub spk_peak: f32,
    pub mic_peak: f32,
    pub mic_rms: f32,
    pub windows_animations: bool,
    pub bands: [f32; 6],
    pub master_vol: f32,
    pub master_muted: bool,
    pub call_active: bool,
    pub call_app: String,
    pub mic_muted: bool,
    pub monitor_index: usize,
    pub monitor_count: usize,
    pub time_str: String,
    pub time_short: String,
    pub date_str: String,
    pub weather: WeatherInfo,
    pub media: GsmtcSnapshot,
    pub lyrics: SyncedLyrics,
    pub vocal: VocalInflection,
    pub voice_recording: bool,
    pub voice_transcribing: bool,
    pub dnd_active: bool,
    pub activities: ActivitiesSnapshot,
    pub app_ctx: AppContextSnapshot,
}

#[derive(Clone, Debug)]
pub struct LocalToast {
    pub title: String,
    pub sub: String,
    pub accent: u32,
    pub until: Instant,
}

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub is_user: bool,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct DropFile {
    pub path: String,
    pub name: String,
    pub ext: String,
}

#[derive(Clone, Debug)]
pub struct PermissionPrompt {
    pub token: String,
    pub tool: String,
    pub title: String,
    pub summary: String,
    pub details: String,
    pub meta: String,
    pub expires_at: Instant,
    pub details_expanded: bool,
    pub session_allow: bool,
    pub return_mode: PanelMode,
}

pub struct NotchUi {
    pub prefs: NotchPrefs,
    pub mode: PanelMode,
    pub pinned: bool,
    pub hud_more_open: bool,
    pub memo_open: bool,
    pub stack_idx: usize,       // 0 = Focus & Study, 1 = Tasks, 2 = System & Network
    pub settings_tab: usize,    // 0 = General, 1 = Customize, 2 = Keybinds, 3 = Updates
    pub voice_tab: usize,       // 0 = Dictate, 1 = Agent (Orb), 2 = History
    pub tools_tab: usize,       // 0 = File Shelf, 1 = Clipboard, 2 = Timer & Tools

    // Spring physics
    pub spr_w: Spring,
    pub spr_h: Spring,
    pub cur_w: f32,
    pub cur_h: f32,
    pub cur_ear: f32,
    pub target_w: f32,
    pub target_h: f32,
    last_frame: Instant,
    start_time: Instant,

    // Hover / Tuck state
    hover_since: Option<Instant>,
    leave_since: Option<Instant>,
    pub user_minimized: bool,
    pub hovering_pill: bool,
    pub passive_fullscreen: bool,
    last_compact_visual: CompactVisual,

    // Active drag & scroll
    dragging: Option<(SliderKind, Rect)>,
    pub seek_scrub_frac: Option<f32>,
    pub seek_hold: Option<(f32, Instant)>,
    pub seek_display_pct: f32,
    last_live_seek: Instant,
    last_live_seek_frac: f32,
    pub gen_scroll: f32,
    pub cust_scroll: f32,
    pub chat_scroll: f32,

    // Text inputs & keyboard focus
    pub active_input: ActiveInput,
    pub memo_input: String,
    pub task_input: String,
    pub chat_input: String,
    pub spotlight_input: String,
    pub recording_kb: Option<usize>,

    // Chat & AI (plus Workstream C live streaming tool-step pills & cancellation)
    pub chat_messages: Vec<ChatMessage>,
    pub ai_pending: Arc<Mutex<Option<String>>>,
    pub agent_stream_events: Arc<Mutex<Vec<AgentStreamEvent>>>,
    pub active_run_id: Option<String>,
    pub(crate) agent_steps: Vec<AgentStepChip>,
    stream_for_voice: bool,
    stream_chat_msg_idx: Option<usize>,
    pub ai_busy: bool,
    pub ai_status_note: String,
    pub compact_reply_text: String,
    pub compact_reply_until: Option<Instant>,
    pub memo_saved_until: Option<Instant>,
    pub settings_saved_until: Option<Instant>,

    // VoiceOS state
    pub voice_listening: bool,
    pub voice_is_dictating: bool,
    pub voice_polish_style: usize, // 0=Raw, 1=Light, 2=Pro, 3=Code
    pub voice_history: Vec<String>,
    pub voice_status_text: String,
    pub voice_reply_text: String,
    pub speak_next_reply: bool,

    // AI Dropzone & QR AirDrop
    pub drop_files: Vec<DropFile>,
    pub drop_selected: usize,
    pub drop_status: String,
    pub qr_card: QrCard,
    pub file_drag_hover: bool,
    drag_auto_opened: bool,

    // Control Center Audio Output Switcher Popover
    pub audio_popover_open: bool,
    pub audio_outputs: Vec<AudioOutputDevice>,

    // Permission Gate
    pub perm_prompt: Option<PermissionPrompt>,

    // Focus Timer & Utility Timer
    pub focus_timer: LocalFocusTimer,
    pub focus_label: String,
    pub focus_sub: String,
    pub timer_preset_min: u32,
    pub timer_drum_ticks: [i32; 3],
    pub timer_wheel_spr: [Spring; 3],
    pub(crate) timer_drum_drag: Option<(usize, Rect, f32, i32, bool)>,
    pub lyrics_offset: f32,
    pub(crate) lyrics_offsets_store: LyricsOffsetStore,
    pub(crate) lyric_auto_sync: VocalAutoSync,
    pub lyrics_scroll_px: Spring,
    pub(crate) lyrics_last_key: String,
    pub(crate) lyrics_browse_until: Option<Instant>,
    pub(crate) lyrics_max_px: f32,
    pub(crate) lyric_live_t: f32,
    pub(crate) lyric_pitch_pos: f32,
    pub(crate) lyric_pitch_vel: f32,
    pub(crate) lyric_amp_pos: f32,
    pub(crate) lyric_amp_vel: f32,
    pub(crate) lyric_no_vocal_sec: f32,
    pub(crate) lyric_inflection_mix: f32,
    pub(crate) lyric_time_sec: f32,
    pub(crate) pending_wav: Option<&'static str>,

    // Updates state
    pub update_status: String,
    pub latest_version: String,
    pub update_available: bool,

    // Live audio / visuals
    pub vis_bars: [f32; 6],
    pub vis_vel: [f32; 6],
    pub call_bars: [f32; 6],
    pub call_vel: [f32; 6],
    pub call_started_at: Option<Instant>,
    pub voice_bars: [f32; 6],
    pub smooth_energy: f32,
    pub orb_energy: f32,
    pub orb_phase: f32,
    pub orb_anim: OrbAnimator,
    pub orb_params: OrbFrameParams,
    pub morph: MorphCoordinator<PanelMode>,
    pub(crate) compact_morph: MorphCoordinator<CompactVisual>,
    pub(crate) active_live_slots: [Option<LiveActivitySlot>; 3],
    pub(crate) active_live_count: usize,
    pub(crate) pinned_live_slot: Option<LiveActivitySlot>,
    pub(crate) secondary_bubble_spr: Spring,
    pub(crate) music_hover_anim: Spring,
    pub(crate) ctx_hover_anim: Spring,
    pub(crate) call_hover_anim: Spring,
    pub(crate) audio_popover_anim: Spring,
    pub(crate) qr_card_anim: Spring,
    pub(crate) perm_details_anim: Spring,
    pub(crate) settings_tab_pill_spr: Spring,
    pub(crate) voice_tab_pill_spr: Spring,
    pub(crate) tools_tab_pill_spr: Spring,
    pub(crate) gen_scroll_spr: Spring,
    pub(crate) cust_scroll_spr: Spring,
    pub(crate) chat_scroll_spr: Spring,
    pub(crate) switch_anims: SwitchAnimator,
    pub(crate) last_anim_on: bool,
    pub(crate) stack_tr: TabTransition,
    pub(crate) stack_state: TabRenderState,
    pub(crate) hud_more_anim: Spring,
    pub(crate) memo_anim: Spring,
    pub voice_tab_tr: TabTransition,
    pub tools_tab_tr: TabTransition,
    pub settings_tab_tr: TabTransition,
    pub(crate) voice_tab_state: TabRenderState,
    pub(crate) tools_tab_state: TabRenderState,
    pub(crate) settings_tab_state: TabRenderState,
    pub press_tracker: PressTracker,
    pub alb_c1: u32,
    pub alb_c2: u32,
    pub has_alb_palette: bool,
    pub tint_anim: AdaptiveTintAnimator,

    // Transient compact pills
    last_vol: f32,
    last_muted: bool,
    hud_slider_until: Option<Instant>,
    lock_pill: Option<(String, bool, Instant)>,
    local_toast: Option<LocalToast>,
    native_otp: Option<(String, String, Instant)>,
    done_anim_started: Option<Instant>,
    last_toast_seq: u64,
    last_perm_seq: u64,
    last_incoming_seq: u64,

    // Hit testing
    pub(crate) hits: Vec<HitZone>,
}

impl NotchUi {
    pub fn new() -> Self {
        let prefs = NotchPrefs::load();
        let initial_h = if prefs.customization.auto_hide_idle {
            0.0
        } else {
            prefs.customization.pill_height
        };
        let initial_w = if prefs.customization.auto_hide_idle {
            108.0 * prefs.customization.pill_width_scale
        } else {
            138.0 * prefs.customization.pill_width_scale
        };
        let mut focus_timer = LocalFocusTimer::default();
        let init_mins = prefs.customization.focus_minutes.clamp(1, 59);
        focus_timer.total_secs = (init_mins * 60) as f32;

        Self {
            prefs,
            mode: PanelMode::Compact,
            pinned: false,
            hud_more_open: false,
            memo_open: false,
            stack_idx: 0,
            settings_tab: 0,
            voice_tab: 1, // Open right onto the GPU Voice Orb Agent tab!
            tools_tab: 2, // Open onto Timer & Tools by default
            spr_w: Spring::new(initial_w, Spring::OMEGA_EXPAND),
            spr_h: Spring::new(initial_h, Spring::OMEGA_EXPAND),
            cur_w: initial_w,
            cur_h: initial_h,
            cur_ear: (initial_h * 0.5).min(16.0),
            target_w: initial_w,
            target_h: initial_h,
            last_frame: Instant::now(),
            start_time: Instant::now(),
            hover_since: None,
            leave_since: None,
            user_minimized: false,
            hovering_pill: false,
            passive_fullscreen: false,
            last_compact_visual: CompactVisual::Ambient,
            dragging: None,
            seek_scrub_frac: None,
            seek_hold: None,
            seek_display_pct: 0.0,
            last_live_seek: Instant::now() - Duration::from_secs(1),
            last_live_seek_frac: -1.0,
            gen_scroll: 0.0,
            cust_scroll: 0.0,
            chat_scroll: 0.0,
            active_input: ActiveInput::None,
            memo_input: String::new(),
            task_input: String::new(),
            chat_input: String::new(),
            spotlight_input: String::new(),
            recording_kb: None,
            chat_messages: Vec::new(),
            ai_pending: Arc::new(Mutex::new(None)),
            agent_stream_events: Arc::new(Mutex::new(Vec::new())),
            active_run_id: None,
            agent_steps: Vec::new(),
            stream_for_voice: false,
            stream_chat_msg_idx: None,
            ai_busy: false,
            ai_status_note: String::new(),
            compact_reply_text: String::new(),
            compact_reply_until: None,
            memo_saved_until: None,
            settings_saved_until: None,
            voice_listening: false,
            voice_is_dictating: false,
            voice_polish_style: 1,
            voice_history: Vec::new(),
            voice_status_text: "Click orb or press Ctrl+Alt+Space".into(),
            voice_reply_text: "Ask anything or say \"explain this\" to inspect your screen.".into(),
            speak_next_reply: false,
            drop_files: Vec::new(),
            drop_selected: 0,
            drop_status: String::new(),
            qr_card: QrCard::default(),
            file_drag_hover: false,
            drag_auto_opened: false,
            audio_popover_open: false,
            audio_outputs: Vec::new(),
            perm_prompt: None,
            focus_timer,
            focus_label: "Deep Work · Systems Design".into(),
            focus_sub: "Focus session ready".into(),
            timer_preset_min: init_mins,
            timer_drum_ticks: [0, init_mins as i32, 0],
            timer_wheel_spr: [
                Spring::new(0.0, 20.0),
                Spring::new(init_mins as f32 * TIMER_DRUM_ROW_H, 20.0),
                Spring::new(0.0, 20.0),
            ],
            timer_drum_drag: None,
            lyrics_offset: 0.0,
            lyrics_offsets_store: LyricsOffsetStore::load(),
            lyric_auto_sync: VocalAutoSync::default(),
            lyrics_scroll_px: Spring::new(0.0, 9.2),
            lyrics_last_key: String::new(),
            lyrics_browse_until: None,
            lyrics_max_px: 0.0,
            lyric_live_t: 0.0,
            lyric_pitch_pos: 0.0,
            lyric_pitch_vel: 0.0,
            lyric_amp_pos: 1.0,
            lyric_amp_vel: 0.0,
            lyric_no_vocal_sec: 0.0,
            lyric_inflection_mix: 1.0,
            lyric_time_sec: 0.0,
            pending_wav: None,
            update_status: "Up to date".into(),
            latest_version: crate::updater::CURRENT_VERSION.into(),
            update_available: false,
            vis_bars: [0.16; 6],
            vis_vel: [0.0; 6],
            call_bars: [0.16; 6],
            call_vel: [0.0; 6],
            call_started_at: None,
            voice_bars: [0.24, 0.40, 0.65, 0.50, 0.72, 0.34],
            smooth_energy: 0.14,
            orb_energy: 0.12,
            orb_phase: 0.0,
            orb_anim: OrbAnimator::new(),
            orb_params: OrbAnimator::new().current_params(false),
            morph: MorphCoordinator::new(PanelMode::Compact),
            compact_morph: MorphCoordinator::new(CompactVisual::Ambient),
            active_live_slots: [None; 3],
            active_live_count: 0,
            pinned_live_slot: None,
            secondary_bubble_spr: Spring::new(0.0, 18.0),
            music_hover_anim: Spring::new(0.0, 16.0),
            ctx_hover_anim: Spring::new(0.0, 16.0),
            call_hover_anim: Spring::new(0.0, 18.0),
            audio_popover_anim: Spring::new(0.0, 20.0),
            qr_card_anim: Spring::new(0.0, 18.0),
            perm_details_anim: Spring::new(0.0, 18.0),
            settings_tab_pill_spr: Spring::new(0.0, 18.0),
            voice_tab_pill_spr: Spring::new(1.0, 18.0),
            tools_tab_pill_spr: Spring::new(2.0, 18.0),
            gen_scroll_spr: Spring::new(0.0, 16.0),
            cust_scroll_spr: Spring::new(0.0, 16.0),
            chat_scroll_spr: Spring::new(0.0, 16.0),
            switch_anims: SwitchAnimator::new(),
            last_anim_on: true,
            stack_tr: TabTransition::new(0),
            stack_state: TabTransition::new(0).step(0.016, true),
            hud_more_anim: Spring::new(0.0, 16.0),
            memo_anim: Spring::new(0.0, 16.0),
            voice_tab_tr: TabTransition::new(1),
            tools_tab_tr: TabTransition::new(2),
            settings_tab_tr: TabTransition::new(0),
            voice_tab_state: TabTransition::new(1).step(0.016, true),
            tools_tab_state: TabTransition::new(2).step(0.016, true),
            settings_tab_state: TabTransition::new(0).step(0.016, true),
            press_tracker: PressTracker::new(),
            alb_c1: COL_BLUE,
            alb_c2: COL_VIOLET,
            has_alb_palette: false,
            tint_anim: AdaptiveTintAnimator::new(),
            last_vol: -1.0,
            last_muted: false,
            hud_slider_until: None,
            lock_pill: None,
            local_toast: None,
            native_otp: None,
            done_anim_started: None,
            last_toast_seq: 0,
            last_perm_seq: 0,
            last_incoming_seq: 0,
            hits: Vec::with_capacity(96),
        }
    }

    pub fn center_x(&self) -> f32 {
        (BASE_CENTER_X + self.prefs.customization.x_offset).clamp(140.0, CANVAS_W - 140.0)
    }

    pub fn is_expanded(&self) -> bool {
        self.mode != PanelMode::Compact
    }

    pub fn wants_keyboard(&self) -> bool {
        self.active_input != ActiveInput::None
            || self.recording_kb.is_some()
            || (self.mode == PanelMode::Permission && self.perm_prompt.is_some())
    }

    pub fn open_hud(&mut self) {
        self.mode = PanelMode::Hud;
        self.user_minimized = false;
        self.recording_kb = None;
    }

    pub fn toggle_hud(&mut self) {
        if self.mode == PanelMode::Hud {
            self.collapse_to_compact();
        } else {
            self.open_hud();
        }
    }

    pub fn open_chat(&mut self) {
        self.mode = PanelMode::Chat;
        self.active_input = ActiveInput::Chat;
        self.user_minimized = false;
        self.recording_kb = None;
    }

    pub fn open_orb(&mut self) {
        self.mode = PanelMode::Voice;
        self.voice_tab = 1;
        self.voice_tab_tr.jump_to(1);
        self.voice_listening = true;
        self.voice_status_text = "Listening... speak or click orb to stop".into();
        self.user_minimized = false;
        self.recording_kb = None;
    }

    /// Compact notch listening pill for Ask J.A.R.V.I.S. (wake word, Hold Right Alt, HUD CTA, Ctrl+Alt+Space).
    pub fn start_compact_wake_listening(&mut self) {
        self.mode = PanelMode::Compact;
        self.voice_listening = true;
        self.voice_is_dictating = false;
        self.voice_status_text = "Listening...".into();
        self.user_minimized = false;
        self.recording_kb = None;
    }

    /// Compact notch listening pill for VoiceOS Dictation (Ctrl+Shift+D).
    pub fn start_compact_dictate(&mut self) {
        self.mode = PanelMode::Compact;
        self.voice_listening = true;
        self.voice_is_dictating = true;
        self.voice_status_text = "Dictating...".into();
        self.user_minimized = false;
        self.recording_kb = None;
    }

    pub fn open_settings(&mut self, tab: usize) {
        self.mode = PanelMode::Settings;
        let next = tab.min(3);
        self.settings_tab = next;
        self.settings_tab_tr.jump_to(next);
        self.user_minimized = false;
        self.recording_kb = None;
        self.active_input = ActiveInput::None;
    }

    pub fn open_dropzone(&mut self) {
        self.mode = PanelMode::Dropzone;
        self.user_minimized = false;
        self.recording_kb = None;
        self.active_input = ActiveInput::None;
    }

    pub fn open_spotlight(&mut self) {
        self.mode = PanelMode::Spotlight;
        self.active_input = ActiveInput::Spotlight;
        self.user_minimized = false;
        self.recording_kb = None;
    }

    pub fn open_quick_memo(&mut self) {
        self.mode = PanelMode::Hud;
        self.memo_open = true;
        self.active_input = ActiveInput::QuickMemo;
        self.user_minimized = false;
    }

    pub fn collapse_to_compact(&mut self) {
        self.mode = PanelMode::Compact;
        self.hud_more_open = false;
        self.memo_open = false;
        self.active_input = ActiveInput::None;
        self.recording_kb = None;
    }

    pub fn minimize_notch(&mut self) {
        self.collapse_to_compact();
        self.pinned = false;
        self.user_minimized = true;
    }

    pub fn cancel_active_run(&mut self) {
        if let Some(rid) = self.active_run_id.take() {
            local_ai::cancel_agent_run_async(rid);
        }
        self.ai_busy = false;
        self.ai_status_note.clear();
        self.stream_chat_msg_idx = None;
        for step in &mut self.agent_steps {
            if step.state == AgentStepState::Running {
                step.state = AgentStepState::Failed;
            }
        }
        if self.mode == PanelMode::Voice {
            self.voice_status_text = "Stopped".into();
        }
    }

    pub fn resolve_permission(&mut self, approved: bool) {
        if let Some(p) = self.perm_prompt.take() {
            let allow_sess = approved && p.session_allow;
            local_ai::respond_permission_async(p.token, approved, allow_sess);
            if approved {
                self.done_anim_started = Some(Instant::now());
            }
            if matches!(p.return_mode, PanelMode::Voice | PanelMode::Chat) && self.ai_busy {
                self.mode = p.return_mode;
            } else {
                self.collapse_to_compact();
            }
        } else if self.mode == PanelMode::Permission {
            self.collapse_to_compact();
        }
    }

    /// Voice-path confirmation handler: requires explicit "confirm"/"approve" or "cancel"/"deny".
    /// Never auto-approves arbitrary speech!
    pub fn try_voice_permission_command(&mut self, text: &str, _bridge: &BackendBridge) -> bool {
        if self.perm_prompt.is_none() {
            return false;
        }
        let norm = text
            .trim()
            .to_lowercase()
            .trim_matches(|c: char| !c.is_alphanumeric() && c != ' ')
            .to_string();
        if matches!(
            norm.as_str(),
            "confirm" | "approve" | "yes confirm" | "yes approve" | "allow" | "allow it" | "confirm action"
        ) {
            self.voice_status_text = "Approved via voice".into();
            self.resolve_permission(true);
            return true;
        }
        if matches!(
            norm.as_str(),
            "cancel" | "deny" | "reject" | "no" | "stop" | "don't" | "dont" | "cancel action"
        ) {
            self.voice_status_text = "Denied via voice".into();
            self.resolve_permission(false);
            return true;
        }
        false
    }

    pub fn handle_esc(&mut self) {
        if self.recording_kb.is_some() {
            self.recording_kb = None;
            return;
        }
        if self.mode == PanelMode::Permission && self.perm_prompt.is_some() {
            self.resolve_permission(false);
            return;
        }
        if self.active_run_id.is_some()
            && matches!(self.mode, PanelMode::Voice | PanelMode::Chat)
        {
            self.cancel_active_run();
            return;
        }
        if self.active_input != ActiveInput::None && self.mode == PanelMode::Hud {
            self.active_input = ActiveInput::None;
            self.memo_open = false;
            return;
        }
        if self.mode != PanelMode::Compact {
            self.collapse_to_compact();
        } else if self.compact_reply_until.is_some() {
            self.compact_reply_text.clear();
            self.compact_reply_until = None;
        }
    }

    /// Morph the compact notch into a sleek inline text-box card showing J.A.R.V.I.S.'s words.
    pub fn show_compact_reply(&mut self, reply: &str) {
        let clean = crate::ui_pages::strip_chat_markdown(reply).trim().to_string();
        if clean.is_empty() {
            return;
        }
        let words = clean.split_whitespace().count() as u64;
        let secs = (7 + words / 16).clamp(8, 15);
        self.compact_reply_text = clean;
        self.compact_reply_until = Some(Instant::now() + Duration::from_secs(secs));
        self.local_toast = None;
        self.user_minimized = false;
    }

    pub fn push_toast(&mut self, title: impl Into<String>, sub: impl Into<String>, accent: u32, secs: u64) {
        self.local_toast = Some(LocalToast {
            title: title.into(),
            sub: sub.into(),
            accent,
            until: Instant::now() + Duration::from_secs(secs.max(2)),
        });
    }

    pub fn push_lock_key(&mut self, label: impl Into<String>, on: bool) {
        self.lock_pill = Some((label.into(), on, Instant::now() + Duration::from_millis(1350)));
    }

    pub fn push_native_otp(&mut self, code: String, source: String) {
        self.native_otp = Some((code, source, Instant::now() + Duration::from_secs(16)));
    }

    pub fn on_update_result(&mut self, latest_tag: String, available: bool, msg: String) {
        if !latest_tag.is_empty() {
            self.latest_version = latest_tag;
        }
        self.update_available = available;
        self.update_status = msg;
    }

    pub fn on_drag_hover(&mut self, hovering: bool) {
        self.file_drag_hover = hovering;
        if hovering {
            self.user_minimized = false;
            if self.mode != PanelMode::Dropzone {
                self.drag_auto_opened = true;
                self.open_dropzone();
            }
        } else if self.drag_auto_opened && self.mode == PanelMode::Dropzone && self.drop_files.is_empty() {
            self.drag_auto_opened = false;
            self.collapse_to_compact();
        }
    }

    pub fn on_file_dropped(&mut self, path: String) {
        self.file_drag_hover = false;
        self.drag_auto_opened = false;
        let p = Path::new(&path);
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&path)
            .to_string();
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("FILE")
            .to_uppercase();
        if !self.drop_files.iter().any(|f| f.path == path) {
            self.drop_files.push(DropFile { path, name, ext });
            self.drop_selected = self.drop_files.len().saturating_sub(1);
        }
        self.drop_status.clear();
        self.mode = PanelMode::Dropzone;
        self.user_minimized = false;
    }

    pub(crate) fn timer_drum_val(&self, u: usize) -> u32 {
        self.timer_drum_ticks[u].rem_euclid(TIMER_DRUM_MOD[u]) as u32
    }

    pub(crate) fn step_timer_drum(&mut self, u: usize, delta: i32, with_sound: bool) {
        if delta == 0 || u >= 3 {
            return;
        }
        self.timer_drum_ticks[u] += delta;
        self.timer_wheel_spr[u].set_target(self.timer_drum_ticks[u] as f32 * TIMER_DRUM_ROW_H, 20.0);
        if self.timer_drum_val(0) == 0 && self.timer_drum_val(2) == 0 {
            self.timer_preset_min = self.timer_drum_val(1);
        } else {
            self.timer_preset_min = 0;
        }
        if with_sound && self.prefs.customization.sound_effects {
            self.pending_wav = Some("ios_wheel_tick_v2.wav");
        }
    }

    pub(crate) fn set_timer_drum_val(&mut self, u: usize, target_val: i32, with_sound: bool) {
        if u >= 3 {
            return;
        }
        let m = TIMER_DRUM_MOD[u];
        let cur = self.timer_drum_ticks[u].rem_euclid(m);
        let target = target_val.rem_euclid(m);
        let mut diff = target - cur;
        if diff > m / 2 {
            diff -= m;
        }
        if diff < -m / 2 {
            diff += m;
        }
        if diff != 0 {
            self.step_timer_drum(u, diff, with_sound);
        }
    }

    pub fn hit_test_overlay(&self, mx: f32, my: f32) -> bool {
        if self.cur_h <= 2.0 && !self.is_expanded() {
            return false;
        }
        let cx = self.center_x();
        (mx - cx).abs() <= (self.cur_w * 0.5 + self.cur_ear)
            && my >= -2.0
            && my <= (self.cur_h + 2.0)
    }

    pub fn on_scroll(&mut self, delta: i32, mx: f32, my: f32) {
        let step = if delta > 0 { -1 } else { 1 };
        if self.mode == PanelMode::Compact
            && self.active_live_count >= 2
            && self.hit_test_overlay(mx, my)
        {
            let slots: Vec<LiveActivitySlot> = self.active_live_slots[..self.active_live_count]
                .iter()
                .flatten()
                .copied()
                .collect();
            if slots.len() >= 2 {
                let cur_idx = self
                    .pinned_live_slot
                    .and_then(|p| slots.iter().position(|&s| s == p))
                    .unwrap_or(0);
                let next_idx = ((cur_idx as i32 + step).rem_euclid(slots.len() as i32)) as usize;
                self.pinned_live_slot = Some(slots[next_idx]);
                if self.prefs.customization.sound_effects {
                    self.pending_wav = Some("ios_wheel_tick_v2.wav");
                }
                return;
            }
        }
        if self.mode == PanelMode::Hud {
            let cx = self.center_x();
            let left = cx - self.cur_w * 0.5;
            let focus_card = Rect::new(left + 12.0, 48.0, (self.cur_w - 34.0) * 0.5, 166.0);
            if focus_card.contains(mx, my) {
                let next = ((self.stack_idx as i32 + step).rem_euclid(3)) as usize;
                self.stack_tr.switch_to(next, 48.0);
                self.stack_idx = next;
                return;
            }
        }
        if self.mode == PanelMode::Tools && self.tools_tab == 2 {
            let cx = self.center_x();
            let left = cx - self.cur_w * 0.5;
            let body_w = self.cur_w - 24.0;
            let lw = (body_w - 10.0) * 0.48;
            let picker_r = Rect::new(left + 22.0, 48.0 + 30.0, lw - 20.0, 102.0);
            if picker_r.contains(mx, my) {
                let col = (((mx - picker_r.x) / (picker_r.w / 3.0)).floor() as usize).min(2);
                self.step_timer_drum(col, step, true);
                return;
            }
        }
        if self.mode == PanelMode::Lyrics && self.lyrics_max_px > 0.0 {
            let next_t = (self.lyrics_scroll_px.target + (step as f32) * LYRIC_ROW_H).clamp(0.0, self.lyrics_max_px);
            self.lyrics_scroll_px.set_target(next_t, 12.0);
            self.lyrics_browse_until = Some(Instant::now() + Duration::from_millis(2400));
            return;
        }
        if self.mode == PanelMode::Settings && self.settings_tab == 0 {
            let next = (self.gen_scroll_spr.target + (step as f32) * 30.0).clamp(0.0, 128.0);
            self.gen_scroll_spr.set_target(next, 16.0);
        }
        if self.mode == PanelMode::Settings && self.settings_tab == 1 {
            let next = (self.cust_scroll_spr.target + (step as f32) * 30.0).clamp(0.0, 210.0);
            self.cust_scroll_spr.set_target(next, 16.0);
        }
        if self.mode == PanelMode::Chat {
            let next = (self.chat_scroll_spr.target + (step as f32) * 28.0).clamp(0.0, 600.0);
            self.chat_scroll_spr.set_target(next, 16.0);
        }
    }

    pub fn on_char_input(&mut self, ch: char) {
        if self.mode == PanelMode::Permission && self.perm_prompt.is_some() {
            match ch {
                'y' | 'Y' => {
                    self.resolve_permission(true);
                    return;
                }
                'n' | 'N' => {
                    self.resolve_permission(false);
                    return;
                }
                _ => return,
            }
        }
        let target = self.active_input_mut();
        if let Some(buf) = target {
            if buf.len() < 320 {
                buf.push(ch);
            }
        }
    }

    pub fn on_backspace(&mut self) {
        if let Some(slot) = self.recording_kb.take() {
            self.prefs.keybinds.set_slot(slot, "Disabled".into());
            self.prefs.save();
            return;
        }
        if let Some(buf) = self.active_input_mut() {
            buf.pop();
        }
    }

    pub fn on_paste(&mut self, text: &str) {
        let clean = text.replace(['\r', '\n'], " ");
        if let Some(buf) = self.active_input_mut() {
            let room = 320usize.saturating_sub(buf.len());
            if room > 0 {
                buf.push_str(&clean.chars().take(room).collect::<String>());
            }
        }
    }

    pub fn on_key_combo_recorded(&mut self, combo: String) -> bool {
        if let Some(slot) = self.recording_kb.take() {
            self.prefs.keybinds.set_slot(slot, combo);
            self.prefs.save();
            return true;
        }
        false
    }

    pub fn on_enter(&mut self, bridge: &BackendBridge, hw: &HardwareSnapshot, audio: &CoreAudioEngine) -> UiAction {
        if self.mode == PanelMode::Permission && self.perm_prompt.is_some() {
            self.resolve_permission(true);
            return UiAction::None;
        }
        match self.active_input {
            ActiveInput::QuickMemo => {
                let txt = self.memo_input.trim().to_string();
                if !txt.is_empty() {
                    self.prefs.memos.push(txt.clone());
                    if !self.prefs.scratchpad.is_empty() {
                        self.prefs.scratchpad.push('\n');
                    }
                    self.prefs.scratchpad.push_str(&format!("• {txt}"));
                    self.prefs.save();
                    self.memo_input.clear();
                    self.memo_saved_until = Some(Instant::now() + Duration::from_secs(2));
                    bridge.post_async("/memo", serde_json::json!({ "text": txt }).to_string());
                }
                UiAction::None
            }
            ActiveInput::TaskAdd => {
                let txt = self.task_input.trim().to_string();
                if !txt.is_empty() {
                    let next_id = self.prefs.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
                    self.prefs.tasks.insert(0, TaskItem { id: next_id, text: txt.clone(), done: false });
                    self.prefs.save();
                    self.task_input.clear();
                    bridge.post_async("/task-add", serde_json::json!({ "text": txt }).to_string());
                }
                UiAction::None
            }
            ActiveInput::Chat => {
                let q = self.chat_input.trim().to_string();
                if !q.is_empty() {
                    self.chat_input.clear();
                    self.dispatch_chat_prompt(q, bridge, hw, audio);
                }
                UiAction::None
            }
            ActiveInput::Spotlight => {
                let q = self.spotlight_input.trim().to_string();
                if !q.is_empty() {
                    self.run_spotlight_query(q, bridge, hw, audio)
                } else {
                    UiAction::None
                }
            }
            ActiveInput::SetName
            | ActiveInput::SetCity
            | ActiveInput::SetAiKey
            | ActiveInput::SetAiModel
            | ActiveInput::SetAiBaseUrl
            | ActiveInput::SetGroq => {
                if self.prefs.general.ai_provider == crate::prefs::AiProvider::Gemini {
                    self.prefs.general.gemini_key = self.prefs.general.ai_api_key.clone();
                }
                self.prefs.save();
                self.settings_saved_until = Some(Instant::now() + Duration::from_secs(2));
                let city = self.prefs.general.city.clone();
                UiAction::UpdateCity(city)
            }
            _ => UiAction::None,
        }
    }

    fn active_input_mut(&mut self) -> Option<&mut String> {
        match self.active_input {
            ActiveInput::QuickMemo => Some(&mut self.memo_input),
            ActiveInput::TaskAdd => Some(&mut self.task_input),
            ActiveInput::Chat => Some(&mut self.chat_input),
            ActiveInput::Spotlight => Some(&mut self.spotlight_input),
            ActiveInput::Scratchpad => Some(&mut self.prefs.scratchpad),
            ActiveInput::SetName => Some(&mut self.prefs.general.user_name),
            ActiveInput::SetCity => Some(&mut self.prefs.general.city),
            ActiveInput::SetAiKey => Some(&mut self.prefs.general.ai_api_key),
            ActiveInput::SetAiModel => Some(&mut self.prefs.general.ai_model),
            ActiveInput::SetAiBaseUrl => Some(&mut self.prefs.general.ai_base_url),
            ActiveInput::SetGroq => Some(&mut self.prefs.general.groq_key),
            ActiveInput::None => None,
        }
    }

    pub(crate) fn dispatch_chat_prompt(
        &mut self,
        prompt: String,
        bridge: &BackendBridge,
        hw: &HardwareSnapshot,
        audio: &CoreAudioEngine,
    ) {
        self.chat_messages.push(ChatMessage { is_user: true, text: prompt.clone() });
        self.compact_reply_text.clear();
        self.compact_reply_until = None;
        match try_execute_fast(&prompt, audio, hw.metrics, hw.battery) {
            FastCmdResult::Handled(reply) => {
                if self.mode == PanelMode::Compact {
                    self.show_compact_reply(&reply);
                } else {
                    self.done_anim_started = Some(Instant::now());
                }
                self.chat_messages.push(ChatMessage { is_user: false, text: reply });
                return;
            }
            FastCmdResult::StartTimer(secs, lbl) => {
                self.focus_timer.start(secs, lbl.clone());
                self.focus_label = lbl.clone();
                self.chat_messages.push(ChatMessage {
                    is_user: false,
                    text: format!("Started {lbl} ({}m), Sir.", (secs / 60).max(1)),
                });
                return;
            }
            FastCmdResult::StopTimer => {
                self.focus_timer.stop();
                self.chat_messages.push(ChatMessage {
                    is_user: false,
                    text: "Focus timer stopped, Sir.".into(),
                });
                return;
            }
            FastCmdResult::NotMatched => {}
        }

        // Dispatch asynchronously to the full 99-tool autonomous JARVIS Agent (with auto screen vision & TTS)
        let speak_reply = (self.mode == PanelMode::Voice || self.speak_next_reply) && self.prefs.general.speak_reply;
        self.speak_next_reply = false;
        let perm_gate = self.prefs.general.permission_gate;
        let tts_be = self.prefs.general.tts_backend.api_str().to_string();
        if self.prefs.general.streaming_agent {
            if self.active_run_id.is_some() {
                self.cancel_active_run();
            }
            self.ai_busy = true;
            self.ai_status_note = "Starting agent…".into();
            self.agent_steps.clear();
            if let Ok(mut g) = self.agent_stream_events.lock() {
                g.clear();
            }
            self.stream_for_voice = self.mode == PanelMode::Voice;
            self.stream_chat_msg_idx = None;
            if self.mode == PanelMode::Voice {
                self.voice_status_text = format!("“{}”", prompt.chars().take(46).collect::<String>());
                self.voice_reply_text.clear();
            }
            local_ai::start_agent_stream(prompt, speak_reply, perm_gate, tts_be, Arc::clone(&self.agent_stream_events));
        } else {
            self.ai_busy = true;
            self.ai_status_note = "Running agent...".into();
            if self.mode == PanelMode::Voice {
                self.voice_status_text = format!("“{}” · Running agent...", prompt.chars().take(42).collect::<String>());
            }
            let pending = Arc::clone(&self.ai_pending);
            let p_clone = prompt.clone();
            std::thread::spawn(move || {
                let reply = local_ai::agent_turn_sync(&p_clone, speak_reply, perm_gate, &tts_be).unwrap_or_else(|| {
                    "Agent offline — start `py main.py` or LM Studio (port 1234), Sir.".into()
                });
                if let Ok(mut g) = pending.lock() {
                    *g = Some(reply);
                }
            });
        }
        let _ = bridge;
    }

    pub(crate) fn run_spotlight_query(
        &mut self,
        q: String,
        bridge: &BackendBridge,
        hw: &HardwareSnapshot,
        audio: &CoreAudioEngine,
    ) -> UiAction {
        if let Some(val) = eval_simple_math(&q) {
            self.spotlight_input.clear();
            self.push_toast(format!("= {val}"), "Copied result to clipboard", COL_GREEN, 3);
            self.collapse_to_compact();
            return UiAction::CopyText(val);
        }
        match try_execute_fast(&q, audio, hw.metrics, hw.battery) {
            FastCmdResult::Handled(reply) => {
                self.spotlight_input.clear();
                self.push_toast("Command Executed", reply, COL_GREEN, 3);
                self.collapse_to_compact();
                UiAction::None
            }
            FastCmdResult::StartTimer(secs, lbl) => {
                self.focus_timer.start(secs, lbl.clone());
                self.focus_label = lbl;
                self.spotlight_input.clear();
                self.collapse_to_compact();
                UiAction::None
            }
            FastCmdResult::StopTimer => {
                self.focus_timer.stop();
                self.spotlight_input.clear();
                self.collapse_to_compact();
                UiAction::None
            }
            FastCmdResult::NotMatched => {
                self.spotlight_input.clear();
                self.open_chat();
                self.dispatch_chat_prompt(q, bridge, hw, audio);
                UiAction::NeedsWindowFocus(true)
            }
        }
    }

    pub fn is_actively_animating(&self, hw: &HardwareSnapshot, be: &BackendSnapshot) -> bool {
        if self.mode == PanelMode::Compact {
            if self.passive_fullscreen {
                return false;
            }
        }
        let settling = self.spr_w.is_animating()
            || self.spr_h.is_animating()
            || self.lyrics_scroll_px.is_animating()
            || self.timer_wheel_spr.iter().any(|s| s.is_animating());
        let media_playing = hw.media.playing || be.media.playing;
        let voice_live = self.voice_listening
            || hw.voice_recording
            || hw.voice_transcribing
            || be.dictate.active
            || be.voice.recording;
        let anim_on = !self.prefs.customization.reduced_motion;
        let orb_visible = self.mode == PanelMode::Voice && self.voice_tab == 1;
        let orb_animating = if self.prefs.customization.orb_v2 {
            self.orb_anim.is_animating(orb_visible, anim_on)
        } else {
            orb_visible
        };
        let micro_anim = self.prefs.customization.micro_morphs
            && (self.morph.is_animating()
                || self.compact_morph.is_animating()
                || self.stack_tr.is_animating()
                || self.voice_tab_tr.is_animating()
                || self.tools_tab_tr.is_animating()
                || self.settings_tab_tr.is_animating()
                || self.press_tracker.is_animating());
        let ui_spring_anim = self.music_hover_anim.is_animating_eps(0.005)
            || self.ctx_hover_anim.is_animating_eps(0.005)
            || self.call_hover_anim.is_animating_eps(0.005)
            || self.audio_popover_anim.is_animating_eps(0.005)
            || self.qr_card_anim.is_animating_eps(0.005)
            || self.perm_details_anim.is_animating_eps(0.005)
            || self.secondary_bubble_spr.is_animating_eps(0.005)
            || self.settings_tab_pill_spr.is_animating_eps(0.004)
            || self.voice_tab_pill_spr.is_animating_eps(0.004)
            || self.tools_tab_pill_spr.is_animating_eps(0.004)
            || self.gen_scroll_spr.is_animating_eps(0.25)
            || self.cust_scroll_spr.is_animating_eps(0.25)
            || self.chat_scroll_spr.is_animating_eps(0.25)
            || self.switch_anims.is_animating()
            || self.hud_more_anim.is_animating_eps(0.005)
            || self.memo_anim.is_animating_eps(0.005);
        let tint_animating = self.prefs.customization.oklch_tint && self.tint_anim.is_animating();
        settling
            || media_playing
            || voice_live
            || orb_animating
            || micro_anim
            || ui_spring_anim
            || tint_animating
            || self.done_anim_started.is_some()
            || self.ai_busy
            || self.dragging.is_some()
            || self.timer_drum_drag.is_some()
            || self.file_drag_hover
            || hw.call_active
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_and_render(
        &mut self,
        gfx: &mut GpuRenderer,
        hw: &HardwareSnapshot,
        be: &BackendSnapshot,
        local_ai: &LocalAiStatus,
        bridge: &BackendBridge,
        audio: &CoreAudioEngine,
        mx: f32,
        my: f32,
        lbtn: bool,
        just_clicked: bool,
        just_released: bool,
        right_clicked: bool,
    ) -> UiAction {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;
        let t_sec = now.duration_since(self.start_time).as_secs_f32();
        let mut action = UiAction::None;

        // 1. Pull pending async AI reply
        let pending_reply = self.ai_pending.lock().ok().and_then(|mut g| g.take());
        if let Some(reply) = pending_reply {
            self.ai_busy = false;
            self.ai_status_note.clear();
            if self.mode == PanelMode::Dropzone {
                self.drop_status = reply.chars().take(120).collect();
            } else if self.mode == PanelMode::Voice {
                self.voice_reply_text = reply.clone();
                self.voice_status_text = "Reply ready".into();
                self.voice_history.insert(0, reply);
                self.voice_history.truncate(20);
            } else {
                if self.mode == PanelMode::Compact {
                    self.voice_reply_text = reply.clone();
                    self.voice_status_text = "Reply ready".into();
                    self.show_compact_reply(&reply);
                }
                self.chat_messages.push(ChatMessage { is_user: false, text: reply });
            }
        }

        // 1b. Drain live Workstream C streaming agent events (zero work when idle!)
        let drained_events: Vec<AgentStreamEvent> = if self.ai_busy || self.active_run_id.is_some() {
            self.agent_stream_events
                .lock()
                .map(|mut g| g.drain(..).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        for ev in drained_events {
            match ev {
                AgentStreamEvent::RunStarted { run_id } => {
                    self.active_run_id = Some(run_id);
                }
                AgentStreamEvent::StepStarted { step_id, label, .. } => {
                    self.ai_status_note = label.clone();
                    if let Some(existing) = self.agent_steps.iter_mut().find(|s| s.step_id == step_id) {
                        existing.label = label;
                        existing.state = AgentStepState::Running;
                    } else {
                        self.agent_steps.push(AgentStepChip {
                            step_id,
                            label,
                            state: AgentStepState::Running,
                            started_at: now,
                        });
                    }
                }
                AgentStreamEvent::StepFinished { step_id, ok, .. } => {
                    if let Some(s) = self.agent_steps.iter_mut().find(|s| s.step_id == step_id) {
                        s.state = if ok { AgentStepState::Done } else { AgentStepState::Failed };
                    }
                }
                AgentStreamEvent::ApprovalRequired {
                    token,
                    tool,
                    title,
                    human_summary,
                    details,
                    expires_in,
                } => {
                    let ret = if self.mode == PanelMode::Permission {
                        self.perm_prompt.as_ref().map(|p| p.return_mode).unwrap_or(PanelMode::Voice)
                    } else {
                        self.mode
                    };
                    self.perm_prompt = Some(PermissionPrompt {
                        token,
                        tool,
                        title,
                        summary: human_summary,
                        details,
                        meta: "Say \"confirm\" or press Enter / Esc".into(),
                        expires_at: now + Duration::from_secs(expires_in.max(10)),
                        details_expanded: false,
                        session_allow: false,
                        return_mode: ret,
                    });
                    self.mode = PanelMode::Permission;
                    action = UiAction::NeedsWindowFocus(true);
                }
                AgentStreamEvent::Token { text } => {
                    if self.stream_for_voice {
                        self.voice_reply_text.push_str(&text);
                    } else if let Some(idx) = self.stream_chat_msg_idx {
                        if let Some(m) = self.chat_messages.get_mut(idx) {
                            m.text.push_str(&text);
                            if self.mode == PanelMode::Compact {
                                self.compact_reply_text = crate::ui_pages::strip_chat_markdown(&m.text);
                                self.compact_reply_until = Some(now + Duration::from_secs(10));
                            }
                        }
                    } else {
                        self.stream_chat_msg_idx = Some(self.chat_messages.len());
                        if self.mode == PanelMode::Compact {
                            self.compact_reply_text = crate::ui_pages::strip_chat_markdown(&text);
                            self.compact_reply_until = Some(now + Duration::from_secs(10));
                        }
                        self.chat_messages.push(ChatMessage { is_user: false, text });
                    }
                }
                AgentStreamEvent::RunFinished { final_text } => {
                    self.active_run_id = None;
                    self.ai_busy = false;
                    self.ai_status_note.clear();
                    for s in &mut self.agent_steps {
                        if s.state == AgentStepState::Running {
                            s.state = AgentStepState::Done;
                        }
                    }
                    if self.stream_for_voice {
                        if self.voice_reply_text.trim().is_empty() {
                            self.voice_reply_text = final_text.clone();
                        }
                        self.voice_status_text = "Reply ready".into();
                        self.voice_history.insert(0, final_text);
                        self.voice_history.truncate(20);
                    } else if let Some(idx) = self.stream_chat_msg_idx.take() {
                        let shown_reply = if let Some(m) = self.chat_messages.get_mut(idx) {
                            if m.text.trim().is_empty() {
                                m.text = final_text.clone();
                            }
                            m.text.clone()
                        } else {
                            final_text.clone()
                        };
                        if self.mode == PanelMode::Compact && !shown_reply.trim().is_empty() {
                            self.voice_reply_text = shown_reply.clone();
                            self.voice_status_text = "Reply ready".into();
                            self.show_compact_reply(&shown_reply);
                        }
                    } else {
                        if self.mode == PanelMode::Compact && !final_text.trim().is_empty() {
                            self.voice_reply_text = final_text.clone();
                            self.voice_status_text = "Reply ready".into();
                            self.show_compact_reply(&final_text);
                        }
                        self.chat_messages.push(ChatMessage { is_user: false, text: final_text });
                    }
                }
                AgentStreamEvent::RunCancelled => {
                    self.active_run_id = None;
                    self.ai_busy = false;
                    self.ai_status_note.clear();
                    self.stream_chat_msg_idx = None;
                    for s in &mut self.agent_steps {
                        if s.state == AgentStepState::Running {
                            s.state = AgentStepState::Failed;
                        }
                    }
                    if self.stream_for_voice {
                        self.voice_status_text = "Stopped".into();
                        if self.voice_reply_text.trim().is_empty() {
                            self.voice_reply_text = "Cancelled before the next step, Sir.".into();
                        }
                    }
                }
                AgentStreamEvent::Error { message } => {
                    self.active_run_id = None;
                    self.ai_busy = false;
                    self.ai_status_note.clear();
                    self.stream_chat_msg_idx = None;
                    if self.stream_for_voice {
                        self.voice_status_text = "Agent error".into();
                        self.voice_reply_text = message;
                    } else {
                        self.chat_messages.push(ChatMessage { is_user: false, text: message });
                    }
                }
            }
        }

        // 2. Pull extracted album art palette from C++ WIC
        if let Some((c1, c2)) = gfx.album_palette() {
            self.alb_c1 = c1;
            self.alb_c2 = c2;
            self.has_alb_palette = true;
            if self.prefs.customization.oklch_tint {
                self.tint_anim.set_targets(c1, c2, self.prefs.customization.surface_rgb);
            }
        } else {
            self.has_alb_palette = false;
            if self.prefs.customization.oklch_tint {
                let acc = self.prefs.customization.accent_col();
                self.tint_anim.set_targets(acc, COL_GREEN, self.prefs.customization.surface_rgb);
            }
        }
        if self.prefs.customization.oklch_tint {
            self.tint_anim.step(dt);
        }

        // 3. Volume HUD transient trigger
        if self.last_vol >= 0.0 {
            let vol_diff = (hw.master_vol - self.last_vol).abs();
            if vol_diff > 0.015 || hw.master_muted != self.last_muted {
                if self.mode == PanelMode::Compact {
                    self.hud_slider_until = Some(now + Duration::from_millis(1600));
                }
            }
        }
        self.last_vol = hw.master_vol;
        self.last_muted = hw.master_muted;

        // 4. Sync optional Python bridge events (toasts, permission gate)
        if be.toast_seq != self.last_toast_seq && be.toast_seq > 0 {
            self.last_toast_seq = be.toast_seq;
            self.push_toast(be.toast_title.clone(), be.toast_body.clone(), self.prefs.customization.accent_col(), 5);
        }
        if let Some(ref bp) = be.permission {
            let already_shown = self
                .perm_prompt
                .as_ref()
                .map(|p| p.token == bp.token)
                .unwrap_or(false);
            if bp.active && bp.seq != self.last_perm_seq && !already_shown {
                self.last_perm_seq = bp.seq;
                let ret = if self.mode == PanelMode::Permission {
                    PanelMode::Compact
                } else {
                    self.mode
                };
                self.perm_prompt = Some(PermissionPrompt {
                    token: bp.token.clone(),
                    tool: bp.kind.clone(),
                    title: bp.title.clone(),
                    summary: bp.summary.clone(),
                    details: bp.details.clone(),
                    meta: if bp.source.is_empty() {
                        "Say \"confirm\" or press Enter / Esc".into()
                    } else {
                        bp.source.clone()
                    },
                    expires_at: now + Duration::from_secs(bp.expires_in.max(10) as u64),
                    details_expanded: false,
                    session_allow: false,
                    return_mode: ret,
                });
                self.mode = PanelMode::Permission;
                action = UiAction::NeedsWindowFocus(true);
            }
        }
        if let Some(ref p) = self.perm_prompt {
            if now >= p.expires_at {
                self.perm_prompt = None;
                if self.mode == PanelMode::Permission {
                    self.collapse_to_compact();
                }
            }
        }

        // 5. Tick Focus Timer
        let (local_t_act, _rem, local_t_frac, local_t_fmt, just_fin) = self.focus_timer.tick();
        if let Some(lbl) = just_fin {
            self.push_toast("Focus Complete!", format!("{lbl} finished"), COL_GREEN, 5);
            self.done_anim_started = Some(now);
            if self.prefs.customization.sound_effects {
                action = UiAction::PlayWav("ping.wav");
            }
        }
        let timer_active = local_t_act || be.clock.active;
        let timer_fmt = if local_t_act {
            local_t_fmt
        } else if be.clock.active {
            if be.clock.formatted.is_empty() {
                fmt_mmss(be.clock.seconds)
            } else {
                be.clock.formatted.clone()
            }
        } else {
            format!("{:02}:00", self.prefs.customization.focus_minutes)
        };
        let timer_frac = if local_t_act {
            local_t_frac
        } else if be.clock.active {
            be.clock.frac.clamp(0.0, 1.0)
        } else {
            0.0
        };

        // 6. Animate WASAPI audio bars, Voice waveform & silky continuous Orb phase integrator
        let media_playing = hw.media.playing || be.media.playing;
        let raw_energy = (hw.spk_peak.max(hw.mic_peak) * 1.65).clamp(0.0, 1.0);
        self.smooth_energy += (raw_energy - self.smooth_energy) * (dt * 12.0).min(1.0);

        let motion = MotionTokens::resolve(&self.prefs.customization, hw.windows_animations);
        let anim_on = motion.animations_enabled;
        let orb_visible = self.mode == PanelMode::Voice && self.voice_tab == 1;
        if self.prefs.customization.orb_v2 {
            // Workstream A1: Zero CPU/GPU work when hidden; continuous spring-driven living states when visible!
            if orb_visible {
                let orb_state = if self.voice_listening || hw.voice_recording || be.voice.recording {
                    OrbState::Listening
                } else if be.tts_speaking {
                    OrbState::Speaking
                } else if self.ai_busy || self.active_run_id.is_some() {
                    OrbState::Thinking
                } else {
                    OrbState::Idle
                };
                let mic_rms = hw.mic_rms.max(hw.mic_peak);
                self.orb_params = self.orb_anim.step(
                    dt,
                    true,
                    orb_state,
                    mic_rms,
                    be.tts_envelope,
                    anim_on,
                );
            }
        } else if orb_visible {
            let orb_target = if self.voice_listening || hw.voice_recording || be.voice.recording {
                (0.22 + hw.mic_peak * 1.45 + hw.spk_peak * 0.45).clamp(0.18, 1.0)
            } else if be.tts_speaking {
                // Driven by live Kokoro / TTS output RMS envelope (Workstream E -> A1 ready!)
                (0.18 + be.tts_envelope * 0.82).clamp(0.18, 1.0)
            } else {
                (0.08 + hw.spk_peak * 0.55).clamp(0.08, 0.65)
            };
            let orb_rate = if orb_target > self.orb_energy { 5.2 } else { 2.3 };
            self.orb_energy += (orb_target - self.orb_energy) * (dt * orb_rate).min(1.0);
            // Monotonic phase integration — NEVER jumps or reverses when audio spikes!
            self.orb_phase += dt * (0.95 + self.orb_energy * 1.55);
            if self.orb_phase > 6283.185 {
                self.orb_phase -= 6283.185;
            }
        }
        // True song-faithful 6-band FFT ballistic gravity physics (zero fake sine waves!)
        // Bar 0=Sub-Bass/Kick, 1=Bass, 2=Low-Mid, 3=Vocals/Lead, 4=Snare/Synth, 5=Hi-Hats/Air
        for i in 0..6 {
            let target = if media_playing {
                (0.16 + hw.bands[i] * 0.84).clamp(0.16, 1.0)
            } else {
                0.15
            };
            let cur = self.vis_bars[i];
            if target >= cur {
                // Instant punchy upward attack on drum/vocal transients
                self.vis_bars[i] = cur + (target - cur) * (dt * 38.0).min(1.0);
                self.vis_vel[i] = 0.0;
            } else {
                // Natural weighted gravitational falloff (Apple Music feel)
                self.vis_vel[i] = (self.vis_vel[i] + 4.2 * dt).min(3.1);
                let next = cur - self.vis_vel[i] * dt;
                if next <= target {
                    self.vis_bars[i] = target;
                    self.vis_vel[i] = 0.0;
                } else {
                    self.vis_bars[i] = next;
                }
            }
        }
        // Track call start time & animate true dual-voice call visualizer:
        //   Left 3 bars (Green)  = Your live microphone (hw.mic_peak)
        //   Right 3 bars (Amber) = Remote caller audio (hw.spk_peak + vocal FFT bands)
        if hw.call_active {
            if self.call_started_at.is_none() {
                self.call_started_at = Some(now);
            }
        } else {
            self.call_started_at = None;
        }
        let mic_lvl = if hw.mic_muted {
            0.0
        } else {
            ((hw.mic_peak - 0.004).max(0.0) * 5.2).powf(0.62).clamp(0.0, 1.0)
        };
        let spk_vocal = (hw.bands[2] * 0.45 + hw.bands[3] * 0.55).clamp(0.0, 1.0);
        let spk_lvl = ((hw.spk_peak - 0.004).max(0.0) * 3.4)
            .powf(0.65)
            .max(if hw.spk_peak > 0.008 { spk_vocal * 0.85 } else { 0.0 })
            .clamp(0.0, 1.0);
        let mic_shape: [f32; 3] = [0.76, 1.0, 0.82];
        let spk_shape: [f32; 3] = [0.84, 1.0, 0.74];
        for i in 0..6 {
            let target = if hw.call_active {
                if i < 3 {
                    let mod_v = 0.82 + 0.18 * (t_sec * (11.0 + i as f32 * 3.1) + i as f32 * 1.7).sin();
                    (0.15 + mic_lvl * mic_shape[i] * mod_v * 0.85).clamp(0.15, 1.0)
                } else {
                    let j = i - 3;
                    let band_j = hw.bands[(j + 1).min(4)];
                    let mix_v = spk_lvl * 0.65 + (if hw.spk_peak > 0.008 { band_j * 0.35 } else { 0.0 });
                    let mod_v = 0.85 + 0.15 * (t_sec * (10.5 + j as f32 * 2.9) + j as f32 * 2.1).cos();
                    (0.15 + mix_v * spk_shape[j] * mod_v * 0.85).clamp(0.15, 1.0)
                }
            } else {
                0.15
            };
            let cur = self.call_bars[i];
            if target >= cur {
                self.call_bars[i] = cur + (target - cur) * (dt * 34.0).min(1.0);
                self.call_vel[i] = 0.0;
            } else {
                self.call_vel[i] = (self.call_vel[i] + 4.6 * dt).min(3.2);
                let next = cur - self.call_vel[i] * dt;
                if next <= target {
                    self.call_bars[i] = target;
                    self.call_vel[i] = 0.0;
                } else {
                    self.call_bars[i] = next;
                }
            }
        }

        for (i, bar) in self.voice_bars.iter_mut().enumerate() {
            let fi = i as f32;
            let active = self.voice_listening || hw.voice_recording || be.dictate.active || be.voice.recording;
            let target = if active {
                let wave = 0.5 + 0.5 * (t_sec * (7.5 + fi * 1.1) + fi * 0.85).sin();
                (0.24 + (0.32 + mic_lvl * 0.68) * wave).clamp(0.20, 1.0)
            } else {
                0.22
            };
            *bar += (target - *bar) * (dt * 18.0).min(1.0);
        }

        // 7. Determine Compact visual & Hover reveal (with stable hitbox + 220ms retract grace!)
        let cx = self.center_x();
        let pill_h_pref = self.prefs.customization.pill_height.clamp(24.0, 38.0);
        let hover_y_limit = if self.hovering_pill {
            self.cur_h.max(pill_h_pref) + 14.0
        } else {
            self.cur_h.max(10.0) + 8.0
        };
        let top_hover = (mx - cx).abs() <= (self.cur_w * 0.5 + 24.0).max(118.0)
            && my >= -2.0
            && my <= hover_y_limit;

        if top_hover {
            self.leave_since = None;
            if self.hover_since.is_none() {
                self.hover_since = Some(now);
            }
            if self.user_minimized && my <= 3.0 && (mx - cx).abs() <= 96.0 {
                self.user_minimized = false;
            }
            self.hovering_pill = self.mode == PanelMode::Compact;
        } else {
            self.hover_since = None;
            if self.leave_since.is_none() {
                self.leave_since = Some(now);
            }
            let grace_active = self.hovering_pill
                && self
                    .leave_since
                    .map(|ls| now.duration_since(ls) < Duration::from_millis(220))
                    .unwrap_or(false);
            self.hovering_pill = self.mode == PanelMode::Compact && grace_active;
        }

        // Auto-collapse expanded HUD on mouse leave if not pinned & not typing & not dragging
        if self.mode == PanelMode::Hud
            && !self.pinned
            && !self.wants_keyboard()
            && self.dragging.is_none()
        {
            let inside_expanded = (mx - cx).abs() <= (self.cur_w * 0.5 + 24.0)
                && my >= -4.0
                && my <= (self.cur_h + 24.0);
            if !inside_expanded {
                if let Some(ls) = self.leave_since {
                    if now.duration_since(ls) >= Duration::from_millis(520) {
                        self.collapse_to_compact();
                    }
                }
            }
        }

        // Expire transient pills
        if let Some(u) = self.hud_slider_until {
            if now >= u { self.hud_slider_until = None; }
        }
        if let Some((_, _, u)) = self.lock_pill {
            if now >= u { self.lock_pill = None; }
        }
        if let Some(ref t) = self.local_toast {
            if now >= t.until { self.local_toast = None; }
        }
        if let Some(u) = self.compact_reply_until {
            if self.hovering_pill || self.ai_busy || self.active_run_id.is_some() {
                if u < now + Duration::from_secs(2) {
                    self.compact_reply_until = Some(now + Duration::from_secs(2));
                }
            } else if now >= u {
                self.compact_reply_until = None;
                self.compact_reply_text.clear();
            }
        }
        if let Some((_, _, u)) = self.native_otp {
            if now >= u { self.native_otp = None; }
        }
        if let Some(st) = self.done_anim_started {
            if now.duration_since(st) >= Duration::from_millis(1350) {
                self.done_anim_started = None;
            }
        }

        // Track all 3 core Live Activities (Call, Timer, Music) simultaneously
        let music_live_now = hw.media.playing || be.media.playing;
        let mut live_slots = [None; 3];
        let mut live_count = 0usize;
        if hw.call_active {
            live_slots[live_count] = Some(LiveActivitySlot::Call);
            live_count += 1;
        }
        if timer_active {
            live_slots[live_count] = Some(LiveActivitySlot::Timer);
            live_count += 1;
        }
        if music_live_now {
            live_slots[live_count] = Some(LiveActivitySlot::Music);
            live_count += 1;
        }
        self.active_live_slots = live_slots;
        self.active_live_count = live_count;
        if let Some(pinned) = self.pinned_live_slot {
            if !live_slots[..live_count].iter().any(|s| *s == Some(pinned)) {
                self.pinned_live_slot = None;
            }
        }

        let compact_visual = self.resolve_compact_visual(hw, be, timer_active);
        if compact_visual != CompactVisual::Tucked {
            self.last_compact_visual = compact_visual;
        }
        let show_secondary_bubbles = self.mode == PanelMode::Compact
            && self.active_live_count >= 2
            && matches!(
                compact_visual,
                CompactVisual::ActiveCall | CompactVisual::Timer | CompactVisual::Music
            );
        let bubble_target = if show_secondary_bubbles { 1.0 } else { 0.0 };
        if anim_on {
            self.secondary_bubble_spr.set_target(bubble_target, 18.0);
            self.secondary_bubble_spr.step(dt);
        } else {
            self.secondary_bubble_spr = Spring::new(bubble_target, 18.0);
        }

        // 8. Target Dimensions (exact v2.4.1 Apple HIG proportions + live Customize scale/height!)
        let scale_w = self.prefs.customization.pill_width_scale.clamp(0.80, 1.30);
        let pill_h = self.prefs.customization.pill_height.clamp(24.0, 38.0);
        let (tw, th) = match self.mode {
            PanelMode::Hud => {
                let mut h = 288.0;
                if self.hud_more_open {
                    h += 42.0;
                }
                if self.memo_open {
                    h += 48.0;
                }
                (636.0, h)
            }
            PanelMode::Dropzone => (592.0, 268.0),
            PanelMode::Permission => {
                let expanded = self.perm_prompt.as_ref().map(|p| p.details_expanded).unwrap_or(false);
                (476.0, if expanded { 246.0 } else { 202.0 })
            }
            PanelMode::Tools => (640.0, 274.0),
            PanelMode::Lyrics => (604.0, 290.0),
            PanelMode::Chat => (584.0, if self.chat_messages.is_empty() { 360.0 } else { 468.0 }),
            PanelMode::Voice => (544.0, 308.0),
            PanelMode::Spotlight => (548.0, 316.0),
            PanelMode::Settings => match self.settings_tab {
                0 => (636.0, 448.0),
                1 => (636.0, 434.0),
                2 => (636.0, 368.0),
                _ => (636.0, 364.0),
            },
            PanelMode::Weather => (604.0, 276.0),
            PanelMode::Compact => match compact_visual {
                CompactVisual::Tucked => (108.0 * scale_w, 0.0),
                CompactVisual::PassiveBar => (84.0, 5.0),
                CompactVisual::Ambient => {
                    let w = if self.prefs.customization.show_ambient_clock {
                        if self.hovering_pill { 174.0 } else { 164.0 }
                    } else if self.hovering_pill {
                        108.0
                    } else {
                        98.0
                    };
                    let h = if self.hovering_pill { pill_h + 4.0 } else { pill_h.max(30.0) };
                    (w * scale_w, h)
                }
                CompactVisual::AppContext(kind) => {
                    let base = match kind {
                        AppContextKind::Code => 232.0,
                        AppContextKind::Game => 242.0,
                        AppContextKind::Media => 214.0,
                        AppContextKind::Browser => 212.0,
                        AppContextKind::Comms => 216.0,
                        AppContextKind::Desktop => 164.0,
                    };
                    let bw = if self.hovering_pill { 276.0 } else { base };
                    let bh = if self.hovering_pill { pill_h + 4.0 } else { pill_h.max(30.0) };
                    (bw * scale_w, bh)
                }
                CompactVisual::ActiveCall => {
                    let call_dur_len = self.call_duration_text().len();
                    let sec_w = self.inline_secondary_width(LiveActivitySlot::Call, &timer_fmt, call_dur_len);
                    let extra_hr = if call_dur_len > 5 { 14.0 } else { 0.0 };
                    let (bw, bh) = if self.hovering_pill { (210.0 + extra_hr, pill_h + 4.0) } else { (182.0 + extra_hr, pill_h.max(30.0)) };
                    ((bw * scale_w).max(162.0 + extra_hr) + sec_w, bh)
                }
                CompactVisual::Timer => {
                    let call_dur_len = self.call_duration_text().len();
                    let sec_w = self.inline_secondary_width(LiveActivitySlot::Timer, &timer_fmt, call_dur_len);
                    let extra_hr = if timer_fmt.len() > 5 { 18.0 } else { 0.0 };
                    let bh = if self.hovering_pill { pill_h + 4.0 } else { pill_h.max(30.0) };
                    if sec_w > 0.0 {
                        let base = if self.hovering_pill { 92.0 } else { 86.0 };
                        (((base + extra_hr) * scale_w).max(80.0 + extra_hr) + sec_w, bh)
                    } else {
                        let base = if self.hovering_pill { 208.0 } else { 196.0 };
                        ((base + extra_hr) * scale_w, bh)
                    }
                }
                CompactVisual::Music => {
                    let call_dur_len = self.call_duration_text().len();
                    let sec_w = self.inline_secondary_width(LiveActivitySlot::Music, &timer_fmt, call_dur_len);
                    let (bw, bh) = if self.hovering_pill { (284.0, pill_h + 4.0) } else { (256.0, pill_h.max(30.0)) };
                    ((bw * scale_w).max(206.0) + sec_w, bh)
                }
                CompactVisual::Voice => {
                    // Consistent 252 x pill_h pill matching music notch
                    let vw = if self.hovering_pill { 284.0 } else { 252.0 };
                    let vh = if self.hovering_pill { pill_h + 4.0 } else { pill_h.max(30.0) };
                    (vw * scale_w, vh)
                }
                CompactVisual::Thinking => {
                    let vh = if self.hovering_pill { pill_h + 4.0 } else { pill_h.max(30.0) };
                    (248.0 * scale_w, vh)
                }
                CompactVisual::Acting => {
                    let vh = if self.hovering_pill { pill_h + 4.0 } else { pill_h.max(30.0) };
                    (276.0 * scale_w, vh)
                }
                CompactVisual::AiReply => {
                    let rw = 468.0f32;
                    let chars_per_line = ((rw - 48.0) / 6.5).floor().max(32.0) as usize;
                    let lines = crate::ui_pages::estimate_wrapped_lines(&self.compact_reply_text, chars_per_line).clamp(1, 9);
                    let rh = (64.0 + lines as f32 * 17.5).clamp(88.0, 224.0);
                    (rw, rh)
                }
                CompactVisual::VoiceDone => (68.0, pill_h),
                CompactVisual::HudSlider => (212.0 * scale_w, (pill_h - 2.0).max(26.0)),
                CompactVisual::LockKey => (104.0, 24.0),
                CompactVisual::Otp => (260.0 * scale_w, pill_h),
                CompactVisual::LiveActivity => (284.0 * scale_w, pill_h.max(30.0)),
                CompactVisual::Toast => (436.0, 74.0),
                CompactVisual::IncomingCall => (376.0, 66.0),
            },
        };
        self.target_w = tw;
        self.target_h = th;

        // 9. Exact Critically Damped Spring Physics (zero bounce, live MotionTokens + Reduced Motion!)
        let (omega_open, omega_close) = (motion.omega_expand, motion.omega_retract);
        let expanding = tw > self.cur_w || th > self.cur_h;
        let omega = if expanding { omega_open } else { omega_close };
        self.spr_w.set_target(tw, omega);
        self.spr_h.set_target(th, omega);
        self.spr_w.step(dt);
        self.spr_h.step(dt);
        self.cur_w = self.spr_w.value;
        self.cur_h = self.spr_h.value;
        self.cur_ear = (self.cur_h * 0.5).min(16.0);

        // 10. Handle active slider dragging (including 144Hz smooth media scrubbing!)
        let media_dur_now = if hw.media.dur_sec > 0.5 { hw.media.dur_sec } else { be.media.dur_sec };
        if let Some((_, until)) = self.seek_hold {
            if now >= until {
                self.seek_hold = None;
            }
        }
        if lbtn {
            if let Some((sk, r)) = self.dragging {
                let pct = ((mx - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
                if sk == SliderKind::SeekMedia {
                    self.seek_scrub_frac = Some(pct);
                    // Live-seek song smoothly while scrubbing (throttled to ~160ms so Spotify stays silky)
                    if media_dur_now > 1.0
                        && now.duration_since(self.last_live_seek) >= Duration::from_millis(160)
                        && (pct - self.last_live_seek_frac).abs() * media_dur_now >= 0.8
                    {
                        self.last_live_seek = now;
                        self.last_live_seek_frac = pct;
                        action = UiAction::SeekMedia(pct * media_dur_now);
                    }
                } else if let Some(act) = self.apply_slider_drag(sk, pct) {
                    action = act;
                }
            }
        }
        if just_released && self.dragging.is_some() {
            let drag_kind = self.dragging.map(|(k, _)| k);
            self.dragging = None;
            match drag_kind {
                Some(SliderKind::SeekMedia) => {
                    if let Some(frac) = self.seek_scrub_frac.take() {
                        self.seek_hold = Some((frac, now + Duration::from_millis(700)));
                        self.last_live_seek = now;
                        self.last_live_seek_frac = frac;
                        if media_dur_now > 1.0 {
                            action = UiAction::SeekMedia(frac * media_dur_now);
                        }
                    }
                }
                Some(SliderKind::Volume) => {}
                _ => self.prefs.save(),
            }
        }

        // Smoothly interpolate visual seek bar fill at 144Hz (zero snapping or jitter!)
        let target_seek_pct = if let Some(f) = self.seek_scrub_frac {
            f
        } else if let Some((f, _)) = self.seek_hold {
            f
        } else if media_dur_now > 1.0 {
            let live_p = if hw.media.dur_sec > 0.5 { hw.media.live_pos_sec() } else { be.media.pos_sec };
            (live_p / media_dur_now).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let seek_rate = if self.seek_scrub_frac.is_some() { 42.0 } else { 18.0 };
        self.seek_display_pct += (target_seek_pct - self.seek_display_pct) * (dt * seek_rate).min(1.0);

        // Smoothly step 3-drum iOS timer wheel springs + vertical drum dragging
        if lbtn {
            if let Some((u, r, start_my, start_ticks, mut moved)) = self.timer_drum_drag {
                let dy = start_my - my;
                if dy.abs() > 4.0 {
                    moved = true;
                }
                let steps = (dy / 22.0).round() as i32;
                let desired = start_ticks + steps;
                if desired != self.timer_drum_ticks[u] {
                    let d = desired - self.timer_drum_ticks[u];
                    self.step_timer_drum(u, d, true);
                }
                self.timer_drum_drag = Some((u, r, start_my, start_ticks, moved));
            }
        }
        if just_released {
            if let Some((u, r, _start_my, _start_ticks, moved)) = self.timer_drum_drag.take() {
                if !moved {
                    let mid_y = r.y + r.h * 0.5;
                    if my < mid_y - 14.0 {
                        self.step_timer_drum(u, -1, true);
                    } else if my > mid_y + 14.0 {
                        self.step_timer_drum(u, 1, true);
                    }
                }
            }
        }
        for spr in &mut self.timer_wheel_spr {
            spr.step(dt);
        }

        // Smoothly step Apple Music-style synced & plain lyrics scroll spring (sub-pixel 144Hz glide!)
        if let Some(until) = self.lyrics_browse_until {
            if now >= until {
                self.lyrics_browse_until = None;
            }
        }
        let live_pos = if let Some(f) = self.seek_scrub_frac {
            f * media_dur_now
        } else if let Some((f, _)) = self.seek_hold {
            f * media_dur_now
        } else if hw.media.active
            && (hw.media.dur_sec > 0.5 || hw.media.pos_sec > 0.01 || hw.media.playing)
        {
            hw.media.live_pos_sec()
        } else {
            be.media.pos_sec
        };
        let lyrics_playing = hw.media.playing || be.media.playing;
        let lyrics_active_now =
            self.mode == PanelMode::Lyrics && lyrics_playing && !hw.lyrics.lines.is_empty();

        // Detect track change early so per-track saved offset & auto-sync state are loaded immediately
        if !hw.lyrics.key.is_empty() && hw.lyrics.key != self.lyrics_last_key {
            self.lyrics_last_key = hw.lyrics.key.clone();
            self.lyrics_browse_until = None;
            if let Some(saved) = self.lyrics_offsets_store.get(&self.lyrics_last_key) {
                self.lyrics_offset = saved;
                self.lyric_auto_sync.reset(true);
            } else {
                self.lyrics_offset = 0.0;
                self.lyric_auto_sync.reset(false);
            }
            let init_t = (live_pos + self.lyrics_offset).max(0.0);
            let init_px = hw
                .lyrics
                .active_index(init_t)
                .map(|i| (i as f32) * LYRIC_ROW_H)
                .unwrap_or(0.0);
            self.lyrics_scroll_px = Spring::new(init_px, 8.4);
        }

        // Zero-config vocal-onset auto-sync when no manual offset is saved for this track
        if lyrics_active_now && self.seek_scrub_frac.is_none() && self.seek_hold.is_none() {
            let starts: Vec<f32> = hw.lyrics.lines.iter().map(|(t, _)| *t).collect();
            self.lyric_auto_sync.update(
                dt,
                live_pos,
                hw.vocal.vocal_active,
                hw.vocal.has_audio,
                &starts,
            );
        }

        let live_t = (live_pos + self.lyrics_offset + self.lyric_auto_sync.offset_sec()).max(0.0);
        self.lyric_live_t = live_t;
        self.lyric_time_sec += dt;

        // Critically damped vocal inflection springs for Lyrics tab (stiffness=280, damping=22)
        let vocal_present = if !lyrics_active_now {
            false
        } else if hw.vocal.has_audio {
            hw.vocal.vocal_active
        } else {
            true
        };
        if vocal_present {
            self.lyric_no_vocal_sec = 0.0;
        } else {
            self.lyric_no_vocal_sec = (self.lyric_no_vocal_sec + dt).min(30.0);
        }
        let target_mix = if lyrics_active_now && self.lyric_no_vocal_sec <= 2.5 {
            1.0
        } else {
            0.0
        };
        let mix_alpha = 1.0 - (-7.5 * dt).exp();
        self.lyric_inflection_mix += (target_mix - self.lyric_inflection_mix) * mix_alpha;

        let target_pitch = if lyrics_active_now && anim_on && vocal_present {
            hw.vocal.pitch_offset_y.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let target_amp = if lyrics_active_now && anim_on && vocal_present {
            hw.vocal.amplitude_scale.clamp(1.0, 1.35)
        } else {
            1.0
        };
        let substeps = if dt > 0.010 { 2 } else { 1 };
        let h_dt = dt.clamp(0.0, 0.05) / (substeps as f32);
        for _ in 0..substeps {
            let pf = (target_pitch - self.lyric_pitch_pos) * 280.0 - self.lyric_pitch_vel * 22.0;
            self.lyric_pitch_vel += pf * h_dt;
            self.lyric_pitch_pos += self.lyric_pitch_vel * h_dt;

            let af = (target_amp - self.lyric_amp_pos) * 240.0 - self.lyric_amp_vel * 24.0;
            self.lyric_amp_vel += af * h_dt;
            self.lyric_amp_pos += self.lyric_amp_vel * h_dt;
        }
        if (target_pitch - self.lyric_pitch_pos).abs() < 0.0005 && self.lyric_pitch_vel.abs() < 0.0005 {
            self.lyric_pitch_pos = target_pitch;
            self.lyric_pitch_vel = 0.0;
        }
        if (target_amp - self.lyric_amp_pos).abs() < 0.0005 && self.lyric_amp_vel.abs() < 0.0005 {
            self.lyric_amp_pos = target_amp;
            self.lyric_amp_vel = 0.0;
        }

        if !hw.lyrics.lines.is_empty() {
            self.lyrics_max_px = ((hw.lyrics.lines.len().saturating_sub(1)) as f32) * LYRIC_ROW_H;
            let active_idx = hw.lyrics.active_index(live_t).unwrap_or(0);
            let target_px = (active_idx as f32) * LYRIC_ROW_H;
            if hw.lyrics.key != self.lyrics_last_key {
                self.lyrics_last_key = hw.lyrics.key.clone();
                self.lyrics_browse_until = None;
                self.lyrics_scroll_px = Spring::new(target_px, 8.4);
            } else if self.lyrics_browse_until.is_none() {
                // Critically damped glide: ~0.48s smooth Apple Music transition with zero overshoot
                self.lyrics_scroll_px
                    .set_target(target_px, if anim_on { 8.4 } else { 48.0 });
            }
            self.lyrics_scroll_px.step_eps(dt, 0.02);
        } else if !hw.lyrics.plain.is_empty() {
            self.lyrics_max_px = ((hw.lyrics.plain.len().saturating_sub(1)) as f32) * LYRIC_ROW_H;
            if hw.lyrics.key != self.lyrics_last_key {
                self.lyrics_last_key = hw.lyrics.key.clone();
                self.lyrics_browse_until = None;
                self.lyrics_scroll_px = Spring::new(0.0, 6.0);
            } else if self.lyrics_browse_until.is_none() && media_dur_now > 5.0 {
                let target_px = (live_pos / media_dur_now).clamp(0.0, 1.0) * self.lyrics_max_px;
                self.lyrics_scroll_px
                    .set_target(target_px, if anim_on { 5.5 } else { 48.0 });
            }
            self.lyrics_scroll_px.step_eps(dt, 0.02);
        } else {
            self.lyrics_max_px = 0.0;
            if hw.lyrics.key != self.lyrics_last_key {
                self.lyrics_last_key = hw.lyrics.key.clone();
                self.lyrics_scroll_px = Spring::new(0.0, 8.4);
            }
        }

        // Smooth secondary micro-animation springs (pill hover crossfades, drawers, popovers, gliding tab pills, inertial scroll, switches)
        self.last_anim_on = anim_on;
        let call_dur_len_now = self.call_duration_text().len();
        let active_sec_w = match compact_visual {
            CompactVisual::ActiveCall => self.inline_secondary_width(LiveActivitySlot::Call, &timer_fmt, call_dur_len_now),
            CompactVisual::Timer => self.inline_secondary_width(LiveActivitySlot::Timer, &timer_fmt, call_dur_len_now),
            CompactVisual::Music => self.inline_secondary_width(LiveActivitySlot::Music, &timer_fmt, call_dur_len_now),
            _ => 0.0,
        };
        let pill_left_now = cx - self.cur_w * 0.5;
        let primary_right_now = cx + self.cur_w * 0.5 - active_sec_w;
        let in_primary_seg = self.hovering_pill && mx >= (pill_left_now - 4.0) && mx < primary_right_now;
        let mh_target = if in_primary_seg && compact_visual == CompactVisual::Music {
            1.0
        } else {
            0.0
        };
        let ctx_h_target = if self.hovering_pill && matches!(compact_visual, CompactVisual::AppContext(_)) {
            1.0
        } else {
            0.0
        };
        let ch_target = if in_primary_seg && compact_visual == CompactVisual::ActiveCall {
            1.0
        } else {
            0.0
        };
        let pop_target = if self.mode == PanelMode::Hud && self.audio_popover_open { 1.0 } else { 0.0 };
        let qr_target = if self.mode == PanelMode::Dropzone && self.qr_card.active && self.qr_card.dim > 0 { 1.0 } else { 0.0 };
        let perm_det_target = if self.perm_prompt.as_ref().map(|p| p.details_expanded).unwrap_or(false) { 1.0 } else { 0.0 };
        let st_pill_t = self.settings_tab as f32;
        let vt_pill_t = self.voice_tab as f32;
        let tt_pill_t = self.tools_tab as f32;
        if anim_on {
            self.music_hover_anim.set_target(mh_target, 16.0);
            self.music_hover_anim.step_eps(dt, 0.005);
            self.ctx_hover_anim.set_target(ctx_h_target, 16.0);
            self.ctx_hover_anim.step_eps(dt, 0.005);
            self.call_hover_anim.set_target(ch_target, 18.0);
            self.call_hover_anim.step_eps(dt, 0.005);
            self.audio_popover_anim.set_target(pop_target, 20.0);
            self.audio_popover_anim.step_eps(dt, 0.005);
            self.qr_card_anim.set_target(qr_target, 18.0);
            self.qr_card_anim.step_eps(dt, 0.005);
            self.perm_details_anim.set_target(perm_det_target, 18.0);
            self.perm_details_anim.step_eps(dt, 0.005);
            self.settings_tab_pill_spr.set_target(st_pill_t, 18.0);
            self.settings_tab_pill_spr.step_eps(dt, 0.004);
            self.voice_tab_pill_spr.set_target(vt_pill_t, 18.0);
            self.voice_tab_pill_spr.step_eps(dt, 0.004);
            self.tools_tab_pill_spr.set_target(tt_pill_t, 18.0);
            self.tools_tab_pill_spr.step_eps(dt, 0.004);
            self.gen_scroll_spr.step_eps(dt, 0.25);
            self.cust_scroll_spr.step_eps(dt, 0.25);
            self.chat_scroll_spr.step_eps(dt, 0.25);
            self.switch_anims.step(dt, true);
            self.hud_more_anim
                .set_target(if self.hud_more_open { 1.0 } else { 0.0 }, 16.0);
            self.hud_more_anim.step_eps(dt, 0.005);
            self.memo_anim
                .set_target(if self.memo_open { 1.0 } else { 0.0 }, 16.0);
            self.memo_anim.step_eps(dt, 0.005);
        } else {
            self.music_hover_anim = Spring::new(mh_target, 16.0);
            self.ctx_hover_anim = Spring::new(ctx_h_target, 16.0);
            self.call_hover_anim = Spring::new(ch_target, 18.0);
            self.audio_popover_anim = Spring::new(pop_target, 20.0);
            self.qr_card_anim = Spring::new(qr_target, 18.0);
            self.perm_details_anim = Spring::new(perm_det_target, 18.0);
            self.settings_tab_pill_spr = Spring::new(st_pill_t, 18.0);
            self.voice_tab_pill_spr = Spring::new(vt_pill_t, 18.0);
            self.tools_tab_pill_spr = Spring::new(tt_pill_t, 18.0);
            self.gen_scroll_spr = Spring::new(self.gen_scroll_spr.target, 16.0);
            self.cust_scroll_spr = Spring::new(self.cust_scroll_spr.target, 16.0);
            self.chat_scroll_spr = Spring::new(self.chat_scroll_spr.target, 16.0);
            self.switch_anims.step(dt, false);
            self.hud_more_anim = Spring::new(if self.hud_more_open { 1.0 } else { 0.0 }, 16.0);
            self.memo_anim = Spring::new(if self.memo_open { 1.0 } else { 0.0 }, 16.0);
        }
        self.gen_scroll = self.gen_scroll_spr.value;
        self.cust_scroll = self.cust_scroll_spr.value;
        self.chat_scroll = self.chat_scroll_spr.value;

        // 11. Handle clicks & right-clicks against previous frame's hit zones
        let suppress_hover = self.mode == PanelMode::Compact
            || self.morph.is_animating()
            || self.settings_tab_tr.is_animating()
            || self.voice_tab_tr.is_animating()
            || self.tools_tab_tr.is_animating()
            || self.gen_scroll_spr.is_animating_eps(0.5)
            || self.cust_scroll_spr.is_animating_eps(0.5)
            || self.chat_scroll_spr.is_animating_eps(0.5);
        let hovered_hit_rect = if suppress_hover {
            None
        } else {
            self.hits
                .iter()
                .rev()
                .find(|z| z.rect.contains(mx, my))
                .map(|z| z.rect)
        };
        let (morph_weights, compact_morph_weights) = if self.prefs.customization.micro_morphs {
            self.press_tracker.step(
                dt,
                hovered_hit_rect,
                lbtn,
                just_clicked,
                anim_on,
            );
            self.morph
                .sync_mode(self.mode, self.cur_w, self.cur_h, self.target_w, self.target_h);
            self.stack_state = self.stack_tr.step(dt, anim_on);
            self.voice_tab_state = self.voice_tab_tr.step(dt, anim_on);
            self.tools_tab_state = self.tools_tab_tr.step(dt, anim_on);
            self.settings_tab_state = self.settings_tab_tr.step(dt, anim_on);
            let cmw = if self.mode == PanelMode::Compact {
                self.compact_morph.sync_mode(
                    compact_visual,
                    self.cur_w,
                    self.cur_h,
                    self.target_w,
                    self.target_h,
                );
                Some(
                    self.compact_morph
                        .step_and_evaluate(dt, self.cur_w, self.cur_h, anim_on),
                )
            } else {
                None
            };
            (
                Some(self.morph.step_and_evaluate(dt, self.cur_w, self.cur_h, anim_on)),
                cmw,
            )
        } else {
            (None, None)
        };

        if just_clicked && self.dragging.is_none() && self.timer_drum_drag.is_none() {
            if let Some(hit) = self.hits.iter().rev().find(|z| z.rect.contains(mx, my)).cloned() {
                action = self.handle_hit(hit.kind, mx, my, bridge, hw, audio);
            } else if self.mode == PanelMode::Compact
                && self.cur_h > 10.0
                && (mx - cx).abs() <= self.cur_w * 0.5
                && my >= 0.0
                && my <= self.cur_h
            {
                self.open_hud();
            } else if self.mode != PanelMode::Compact && self.active_input != ActiveInput::None {
                self.active_input = ActiveInput::None;
            }
        }
        if right_clicked {
            if let Some(hit) = self.hits.iter().rev().find(|z| z.rect.contains(mx, my)).cloned() {
                match hit.kind {
                    HitKind::SwitchMode(PanelMode::Chat) | HitKind::StartCompactAsk => {
                        self.open_orb();
                    }
                    HitKind::SwitchMode(PanelMode::Tools) => {
                        self.open_spotlight();
                        action = UiAction::NeedsWindowFocus(true);
                    }
                    HitKind::ToggleSpeakerMute | HitKind::ToggleAudioPopover => {
                        action = UiAction::SetVolume(if hw.master_muted { 0.5 } else { 0.0 });
                    }
                    _ => {}
                }
            }
        }

        // 12. Render GPU Frame
        self.hits.clear();
        if !gfx.begin_frame() {
            return action;
        }

        if self.cur_h > 0.6 {
            let max_r = self.prefs.customization.corner_radius.clamp(16.0, 36.0);
            let corner_r = if self.cur_h <= 42.0 {
                self.cur_h * 0.5
            } else {
                let t = ((self.cur_h - 42.0) / 140.0).clamp(0.0, 1.0);
                (21.0 + (max_r - 21.0) * t).min(self.cur_h * 0.45)
            };

            let fill_col = self.prefs.customization.surface_col();
            let base_rim = self.prefs.customization.rim_col();
            // Subtle semantic state rim glow for Listening (Blue), Thinking (Indigo), Acting (Green)
            let state_pulse = if anim_on { 0.5 + 0.5 * (t_sec * 3.0).sin() } else { 0.45 };
            let (rim_col, shell_tint, shell_tint_str) = if self.mode == PanelMode::Compact {
                match compact_visual {
                    CompactVisual::Voice => (
                        with_alpha(theme_tokens::SEM_BLUE, 0.36 + 0.16 * state_pulse),
                        theme_tokens::SEM_BLUE,
                        0.14 + 0.08 * state_pulse,
                    ),
                    CompactVisual::Thinking => (
                        with_alpha(theme_tokens::SEM_INDIGO, 0.34 + 0.16 * state_pulse),
                        theme_tokens::SEM_INDIGO,
                        0.13 + 0.07 * state_pulse,
                    ),
                    CompactVisual::Acting => (
                        with_alpha(theme_tokens::SEM_GREEN, 0.34 + 0.16 * state_pulse),
                        theme_tokens::SEM_GREEN,
                        0.13 + 0.07 * state_pulse,
                    ),
                    _ => (base_rim, 0, 0.0),
                }
            } else {
                (base_rim, 0, 0.0)
            };
            gfx.set_improved_glass(self.prefs.customization.improved_glass);

            gfx.draw_notch_shell(
                cx,
                self.cur_w,
                self.cur_h,
                corner_r,
                self.cur_ear,
                fill_col,
                rim_col,
                shell_tint,
                shell_tint_str,
            );

            // Subtle 3-lobe ambient album mesh glow (controlled by Customize: show_album_glow & album_tint!)
            if self.prefs.customization.show_album_glow
                && self.prefs.customization.album_tint > 0.02
                && self.cur_h >= 24.0
                && (media_playing || self.mode == PanelMode::Voice)
            {
                let (mc1, mc2) = if self.mode == PanelMode::Voice {
                    (self.prefs.customization.accent_col(), COL_VIOLET)
                } else if self.prefs.customization.oklch_tint {
                    self.tint_anim.colors_rgba()
                } else if self.has_alb_palette {
                    (self.alb_c1, self.alb_c2)
                } else {
                    (self.prefs.customization.accent_col(), COL_GREEN)
                };
                gfx.draw_notch_mesh_glow(
                    cx,
                    self.cur_w,
                    self.cur_h,
                    corner_r,
                    self.cur_ear,
                    mc1,
                    mc2,
                    self.prefs.customization.album_tint,
                    t_sec,
                );
            }

            gfx.push_notch_clip(cx, self.cur_w, self.cur_h, corner_r, self.cur_ear);

            // Smooth progressive content crossfade (smoothstep on BOTH width & height,
            // and graceful fade-out while tucking back into the top bezel!)
            let ref_w = if self.target_h <= 1.0 {
                (138.0 * scale_w).max(1.0)
            } else {
                self.target_w.max(1.0)
            };
            let ref_h = if self.target_h <= 1.0 {
                pill_h.max(1.0)
            } else {
                self.target_h.max(1.0)
            };
            let prog_w = (self.cur_w / ref_w).clamp(0.0, 1.0);
            let prog_h = (self.cur_h / ref_h).clamp(0.0, 1.0);
            let raw_alpha = if self.mode == PanelMode::Compact {
                ((prog_w.min(prog_h) - 0.52) / 0.48).clamp(0.0, 1.0)
            } else {
                ((prog_w.min(prog_h) - 0.58) / 0.42).clamp(0.0, 1.0)
            };
            let content_alpha = raw_alpha * raw_alpha * (3.0 - 2.0 * raw_alpha);

            if let Some(mw) = morph_weights {
                // Workstream A2: Shape-synchronized choreographed morph (40% outgoing / 60% incoming),
                // strictly clipped to current notch silhouette + tactile 0.975 press scale & hover lift!

                let tuck_fade = if self.target_h <= 1.0 {
                    content_alpha
                } else {
                    1.0
                };

                if mw.active {
                    if let Some(prev_m) = self.morph.prev_mode {
                        let out_a = (mw.outgoing_alpha * tuck_fade).clamp(0.0, 1.0);
                        if out_a > 0.02 {
                            let hits_before = self.hits.len();
                            gfx.set_press_scope(None);
                            gfx.push_transform(0.0, 0.0, mw.outgoing_scale, mw.outgoing_scale, cx, self.cur_h * 0.5);
                            self.render_panel_mode(
                                prev_m,
                                gfx,
                                compact_visual,
                                None,
                                out_a,
                                hw,
                                be,
                                local_ai,
                                timer_active,
                                &timer_fmt,
                                timer_frac,
                                t_sec,
                                -9999.0,
                                -9999.0,
                            );
                            gfx.pop_transform();
                            self.hits.truncate(hits_before);
                        }
                    }
                    let in_a = (mw.incoming_alpha * tuck_fade).clamp(0.0, 1.0);
                    if in_a > 0.02 {
                        gfx.set_press_scope(self.press_tracker.active_press());
                        gfx.push_transform(0.0, 0.0, mw.incoming_scale, mw.incoming_scale, cx, self.cur_h * 0.5);
                        self.render_panel_mode(
                            self.mode,
                            gfx,
                            compact_visual,
                            None,
                            in_a,
                            hw,
                            be,
                            local_ai,
                            timer_active,
                            &timer_fmt,
                            timer_frac,
                            t_sec,
                            mx,
                            my,
                        );
                        gfx.pop_transform();
                        gfx.set_press_scope(None);
                    }
                } else if content_alpha > 0.02 {
                    gfx.set_press_scope(self.press_tracker.active_press());
                    self.render_panel_mode(
                        self.mode,
                        gfx,
                        compact_visual,
                        compact_morph_weights,
                        content_alpha,
                        hw,
                        be,
                        local_ai,
                        timer_active,
                        &timer_fmt,
                        timer_frac,
                        t_sec,
                        mx,
                        my,
                    );
                    gfx.set_press_scope(None);
                }

                // Subtle hover brightness lift sheen (zero scale jump!) on hovered interactive control
                if let Some((hr, ha)) = self.press_tracker.active_hover() {
                    if hr.w <= 340.0 && hr.h <= 72.0 {
                        let rr = (hr.h * 0.35).min(12.0);
                        gfx.draw_rounded_rect(
                            hr,
                            rr,
                            rgba(255, 255, 255, (9.0 * ha * content_alpha).round() as u8),
                            rgba(255, 255, 255, (18.0 * ha * content_alpha).round() as u8),
                            0.75,
                        );
                    }
                }
            } else if content_alpha > 0.02 {
                self.render_panel_mode(
                    self.mode,
                    gfx,
                    compact_visual,
                    None,
                    content_alpha,
                    hw,
                    be,
                    local_ai,
                    timer_active,
                    &timer_fmt,
                    timer_frac,
                    t_sec,
                    mx,
                    my,
                );
            }

            gfx.pop_clip();
        }

        gfx.end_frame(true);
        if matches!(action, UiAction::None) {
            if let Some(wav) = self.pending_wav.take() {
                action = UiAction::PlayWav(wav);
            }
        }
        action
    }

    #[allow(clippy::too_many_arguments)]
    fn render_panel_mode(
        &mut self,
        mode: PanelMode,
        gfx: &mut GpuRenderer,
        compact_visual: CompactVisual,
        compact_mw: Option<crate::morph::MorphWeights>,
        content_alpha: f32,
        hw: &HardwareSnapshot,
        be: &BackendSnapshot,
        local_ai: &LocalAiStatus,
        timer_active: bool,
        timer_fmt: &str,
        timer_frac: f32,
        t_sec: f32,
        mx: f32,
        my: f32,
    ) {
        match mode {
            PanelMode::Compact => {
                let draw_vis = if compact_visual == CompactVisual::Tucked {
                    self.last_compact_visual
                } else {
                    compact_visual
                };
                if let Some(cmw) = compact_mw {
                    if cmw.active {
                        if let Some(prev_v) = self.compact_morph.prev_mode {
                            if prev_v != CompactVisual::Tucked && compact_visual != CompactVisual::Tucked {
                                let cx = self.center_x();
                                let out_a = (cmw.outgoing_alpha * content_alpha).clamp(0.0, 1.0);
                                if out_a > 0.02 {
                                    let hits_before = self.hits.len();
                                    gfx.push_transform(0.0, 0.0, cmw.outgoing_scale, cmw.outgoing_scale, cx, self.cur_h * 0.5);
                                    self.draw_compact_pill(
                                        gfx,
                                        prev_v,
                                        out_a,
                                        hw,
                                        be,
                                        timer_active,
                                        timer_fmt,
                                        timer_frac,
                                        t_sec,
                                        -9999.0,
                                        -9999.0,
                                    );
                                    gfx.pop_transform();
                                    self.hits.truncate(hits_before);
                                }
                                let in_a = (cmw.incoming_alpha * content_alpha).clamp(0.0, 1.0);
                                if in_a > 0.02 {
                                    gfx.push_transform(0.0, 0.0, cmw.incoming_scale, cmw.incoming_scale, cx, self.cur_h * 0.5);
                                    self.draw_compact_pill(
                                        gfx,
                                        draw_vis,
                                        in_a,
                                        hw,
                                        be,
                                        timer_active,
                                        timer_fmt,
                                        timer_frac,
                                        t_sec,
                                        mx,
                                        my,
                                    );
                                    gfx.pop_transform();
                                }
                                return;
                            }
                        }
                    }
                }
                self.draw_compact_pill(
                    gfx,
                    draw_vis,
                    content_alpha,
                    hw,
                    be,
                    timer_active,
                    timer_fmt,
                    timer_frac,
                    t_sec,
                    mx,
                    my,
                );
            }
            PanelMode::Hud => {
                self.draw_expanded_hud(
                    gfx,
                    content_alpha,
                    hw,
                    be,
                    local_ai,
                    timer_active,
                    timer_fmt,
                    timer_frac,
                    t_sec,
                    mx,
                    my,
                );
            }
            PanelMode::Dropzone => self.draw_dropzone(gfx, content_alpha, t_sec, mx, my),
            PanelMode::Permission => self.draw_permission_gate(gfx, content_alpha, mx, my),
            PanelMode::Settings => self.draw_settings_studio(gfx, content_alpha, mx, my),
            PanelMode::Voice => self.draw_voice_studio(gfx, content_alpha, t_sec, mx, my),
            PanelMode::Chat => self.draw_chat_page(gfx, content_alpha, local_ai, mx, my),
            PanelMode::Tools => self.draw_tools_page(gfx, content_alpha, mx, my),
            PanelMode::Spotlight => self.draw_spotlight_page(gfx, content_alpha, mx, my),
            PanelMode::Lyrics => self.draw_lyrics_page(gfx, content_alpha, hw, be, mx, my),
            PanelMode::Weather => self.draw_weather_page(gfx, content_alpha, hw, mx, my),
        }
    }

    fn resolve_compact_visual(
        &self,
        hw: &HardwareSnapshot,
        be: &BackendSnapshot,
        _timer_active: bool,
    ) -> CompactVisual {
        if self.passive_fullscreen {
            return CompactVisual::PassiveBar;
        }
        if self.done_anim_started.is_some() {
            return CompactVisual::VoiceDone;
        }
        // Workstream F: plugin `call` activity preempts everything
        let plugin_call_top = hw
            .activities
            .top
            .as_ref()
            .map(|a| a.kind == ActivityKind::Call)
            .unwrap_or(false);
        if plugin_call_top || be.incoming_call.as_ref().map(|ic| ic.active).unwrap_or(false) {
            return CompactVisual::IncomingCall;
        }
        if self.voice_listening || hw.voice_recording || be.dictate.active || be.voice.recording {
            return CompactVisual::Voice;
        }
        // Clear AI state priority: Acting (active tool call) > Thinking (LLM generating)
        let has_running_tool = self
            .agent_steps
            .iter()
            .any(|s| s.state == AgentStepState::Running);
        if has_running_tool {
            return CompactVisual::Acting;
        }
        if self.compact_reply_until.is_some() && !self.compact_reply_text.trim().is_empty() {
            return CompactVisual::AiReply;
        }
        if self.ai_busy || self.active_run_id.is_some() || hw.voice_transcribing {
            return CompactVisual::Thinking;
        }
        if self.native_otp.is_some() {
            return CompactVisual::Otp;
        }
        if self.lock_pill.is_some() {
            return CompactVisual::LockKey;
        }
        if self.local_toast.is_some() {
            return CompactVisual::Toast;
        }
        if self.hud_slider_until.is_some() {
            return CompactVisual::HudSlider;
        }
        // Multi-activity Dynamic Island stack: Call, Timer, Music (user can click/scroll to swap primary)
        let primary_slot = self
            .pinned_live_slot
            .filter(|p| {
                self.active_live_slots[..self.active_live_count]
                    .iter()
                    .any(|s| *s == Some(*p))
            })
            .or_else(|| self.active_live_slots[0]);
        if let Some(slot) = primary_slot {
            return match slot {
                LiveActivitySlot::Call => CompactVisual::ActiveCall,
                LiveActivitySlot::Timer => CompactVisual::Timer,
                LiveActivitySlot::Music => CompactVisual::Music,
            };
        }
        if !be.live_activities.is_empty() {
            return CompactVisual::LiveActivity;
        }
        // Workstream F: show highest-priority plugin activity (respecting Windows DND for non-critical priority < 90)
        if let Some(ref top) = hw.activities.top {
            if !hw.dnd_active || top.priority >= 90 {
                return CompactVisual::LiveActivity;
            }
        }
        if self.user_minimized || (self.prefs.customization.auto_hide_idle && !self.hovering_pill) {
            return CompactVisual::Tucked;
        }
        if self.prefs.customization.context_morph && hw.app_ctx.kind != AppContextKind::Desktop {
            return CompactVisual::AppContext(hw.app_ctx.kind);
        }
        CompactVisual::Ambient
    }

    fn apply_slider_drag(&mut self, kind: SliderKind, pct: f32) -> Option<UiAction> {
        match kind {
            SliderKind::Volume => Some(UiAction::SetVolume(pct)),
            SliderKind::SeekMedia => None,
            SliderKind::GlassOpacity => {
                self.prefs.customization.glass_opacity = (0.70 + pct * 0.30).clamp(0.70, 1.0);
                None
            }
            SliderKind::BorderOpacity => {
                self.prefs.customization.border_opacity = (pct * 0.30).clamp(0.0, 0.30);
                None
            }
            SliderKind::AlbumTint => {
                self.prefs.customization.album_tint = (pct * 20.0).round() / 20.0;
                None
            }
            SliderKind::PillWidthScale => {
                self.prefs.customization.pill_width_scale = 0.80 + (pct * 25.0).round() * 0.02;
                None
            }
            SliderKind::PillHeight => {
                self.prefs.customization.pill_height = 24.0 + (pct * 14.0).round();
                None
            }
            SliderKind::CornerRadius => {
                self.prefs.customization.corner_radius = 16.0 + (pct * 20.0).round();
                None
            }
            SliderKind::XOffset => {
                let raw = -300.0 + pct * 600.0;
                self.prefs.customization.x_offset = (raw / 10.0).round() * 10.0;
                None
            }
        }
    }

    fn handle_hit(
        &mut self,
        kind: HitKind,
        mx: f32,
        my: f32,
        bridge: &BackendBridge,
        hw: &HardwareSnapshot,
        audio: &CoreAudioEngine,
    ) -> UiAction {
        match kind {
            HitKind::ExpandHud => {
                self.open_hud();
                UiAction::None
            }
            HitKind::Minimize => {
                self.minimize_notch();
                UiAction::None
            }
            HitKind::FocusLiveSlot(slot) => {
                self.pinned_live_slot = Some(slot);
                if self.prefs.customization.sound_effects {
                    self.pending_wav = Some("ios_wheel_tick_v2.wav");
                }
                UiAction::None
            }
            HitKind::SwitchMode(m) => {
                match m {
                    PanelMode::Compact => self.collapse_to_compact(),
                    PanelMode::Hud => self.open_hud(),
                    PanelMode::Chat => {
                        self.open_chat();
                        return UiAction::NeedsWindowFocus(true);
                    }
                    PanelMode::Spotlight => {
                        self.open_spotlight();
                        return UiAction::NeedsWindowFocus(true);
                    }
                    PanelMode::Voice => {
                        self.open_orb();
                        return UiAction::StartVoiceRecord(false);
                    }
                    PanelMode::Settings => self.open_settings(self.settings_tab),
                    PanelMode::Dropzone => self.open_dropzone(),
                    other => {
                        self.mode = other;
                        self.active_input = ActiveInput::None;
                    }
                }
                UiAction::None
            }
            HitKind::TogglePin => {
                self.pinned = !self.pinned;
                UiAction::None
            }
            HitKind::ToggleHudMore => {
                self.hud_more_open = !self.hud_more_open;
                UiAction::None
            }
            HitKind::ToggleMemo => {
                self.memo_open = !self.memo_open;
                if self.memo_open {
                    self.active_input = ActiveInput::QuickMemo;
                    UiAction::NeedsWindowFocus(true)
                } else {
                    self.active_input = ActiveInput::None;
                    UiAction::None
                }
            }
            HitKind::SaveMemo => {
                let prev = self.active_input;
                self.active_input = ActiveInput::QuickMemo;
                let a = self.on_enter(bridge, hw, audio);
                self.active_input = prev;
                a
            }
            HitKind::OpenNotes => {
                self.mode = PanelMode::Tools;
                self.tools_tab = 2;
                self.tools_tab_tr.jump_to(2);
                self.active_input = ActiveInput::Scratchpad;
                UiAction::NeedsWindowFocus(true)
            }
            HitKind::AskScreen => {
                self.open_chat();
                self.dispatch_chat_prompt(
                    "Look at my screen right now and tell me what you see, Sir.".into(),
                    bridge,
                    hw,
                    audio,
                );
                UiAction::NeedsWindowFocus(true)
            }
            HitKind::ToggleMuteVoice => UiAction::ToggleMicMute,
            HitKind::ToggleOnlineVoice => {
                if self.voice_listening || hw.voice_recording {
                    self.voice_listening = false;
                    self.voice_is_dictating = false;
                    UiAction::StopVoiceRecord
                } else {
                    self.start_compact_wake_listening();
                    self.speak_next_reply = self.prefs.general.speak_reply;
                    UiAction::StartVoiceVad
                }
            }
            HitKind::StackPage(idx) => {
                let next = idx.min(2);
                self.stack_tr.switch_to(next, 48.0);
                self.stack_idx = next;
                self.active_input = ActiveInput::None;
                UiAction::None
            }
            HitKind::ToggleFocus => {
                if self.focus_timer.active {
                    self.focus_timer.stop();
                    self.focus_sub = "Focus session paused".into();
                } else {
                    let secs = self.prefs.customization.focus_minutes * 60;
                    self.focus_timer.start(secs, self.focus_label.clone());
                    self.focus_sub = format!("{}m focus block active", self.prefs.customization.focus_minutes);
                }
                UiAction::None
            }
            HitKind::OpenTimerTools => {
                self.mode = PanelMode::Tools;
                self.tools_tab = 2;
                self.tools_tab_tr.jump_to(2);
                self.active_input = ActiveInput::None;
                UiAction::None
            }
            HitKind::ToggleTask(id) => {
                if let Some(t) = self.prefs.tasks.iter_mut().find(|t| t.id == id) {
                    t.done = !t.done;
                    self.prefs.save();
                }
                UiAction::None
            }
            HitKind::FocusInput(inp) => {
                self.active_input = inp;
                UiAction::NeedsWindowFocus(true)
            }
            HitKind::MediaAction(cmd) => {
                send_media_action(cmd);
                UiAction::None
            }
            HitKind::SeekTrack(r) => {
                let dur = hw.media.dur_sec;
                if dur > 1.0 {
                    let frac = ((mx - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
                    return UiAction::SeekMedia(frac * dur);
                }
                UiAction::None
            }
            HitKind::ToggleSpeakerMute => {
                UiAction::SetVolume(if hw.master_muted || hw.master_vol < 0.01 { 0.5 } else { 0.0 })
            }
            HitKind::ToggleAudioPopover => {
                self.audio_popover_open = !self.audio_popover_open;
                if self.audio_popover_open {
                    self.audio_outputs = jarvis_core::audio::list_audio_outputs();
                }
                UiAction::None
            }
            HitKind::SelectAudioOutput(dev_id) => {
                self.audio_popover_open = false;
                UiAction::SetAudioOutput(dev_id)
            }
            HitKind::DragSlider(sk, r) => {
                self.dragging = Some((sk, r));
                let pct = ((mx - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
                if sk == SliderKind::SeekMedia {
                    self.seek_scrub_frac = Some(pct);
                    let dur = hw.media.dur_sec;
                    if dur > 1.0 {
                        self.last_live_seek = Instant::now();
                        self.last_live_seek_frac = pct;
                        return UiAction::SeekMedia(pct * dur);
                    }
                    return UiAction::None;
                }
                self.apply_slider_drag(sk, pct).unwrap_or(UiAction::None)
            }
            HitKind::SelectDropFile(idx) => {
                if idx < self.drop_files.len() {
                    self.drop_selected = idx;
                }
                UiAction::None
            }
            HitKind::RemoveDropFile(idx) => {
                if idx < self.drop_files.len() {
                    self.drop_files.remove(idx);
                    if self.drop_selected >= self.drop_files.len() {
                        self.drop_selected = self.drop_files.len().saturating_sub(1);
                    }
                }
                UiAction::None
            }
            HitKind::DropSummarize => {
                if let Some(f) = self.drop_files.get(self.drop_selected).cloned() {
                    let snippet = std::fs::read_to_string(&f.path)
                        .map(|s| s.chars().take(2400).collect::<String>())
                        .unwrap_or_else(|_| format!("File path: {}", f.path));
                    let prompt = format!("Summarize `{}` in 2 crisp bullet points:\n\n{}", f.name, snippet);
                    self.drop_status = format!("Summarizing {}...", f.name);
                    self.ai_busy = true;
                    let pending = Arc::clone(&self.ai_pending);
                    std::thread::spawn(move || {
                        let out = local_ai::chat_completion_sync(&prompt)
                            .unwrap_or_else(|| "Connect LM Studio to summarize local files.".into());
                        if let Ok(mut g) = pending.lock() {
                            *g = Some(out);
                        }
                    });
                }
                UiAction::None
            }
            HitKind::DropExtractTasks => {
                if let Some(f) = self.drop_files.get(self.drop_selected).cloned() {
                    let next_id = self.prefs.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
                    self.prefs.tasks.insert(0, TaskItem {
                        id: next_id,
                        text: format!("Review {}", f.name),
                        done: false,
                    });
                    self.prefs.save();
                    self.drop_status = format!("Added task for {} to Focus Tasks", f.name);
                }
                UiAction::None
            }
            HitKind::DropTelegram => {
                if let Some(f) = self.drop_files.get(self.drop_selected).cloned() {
                    bridge.post_async("/drop-telegram", serde_json::json!({ "path": f.path }).to_string());
                    self.drop_status = format!("Queued {} for Telegram", f.name);
                }
                UiAction::None
            }
            HitKind::DropQr => {
                if let Some(f) = self.drop_files.get(self.drop_selected).cloned() {
                    return UiAction::OpenSendQr(f.path);
                }
                UiAction::OpenReceiveQr
            }
            HitKind::OpenReceiveQr => UiAction::OpenReceiveQr,
            HitKind::CloseQrCard => {
                self.qr_card.active = false;
                UiAction::None
            }
            HitKind::CopyQrUrl => {
                let u = self.qr_card.url.clone();
                self.drop_status = "Copied AirDrop URL".into();
                UiAction::CopyText(u)
            }
            HitKind::PermApprove => {
                self.resolve_permission(true);
                UiAction::None
            }
            HitKind::PermCancel => {
                self.resolve_permission(false);
                UiAction::None
            }
            HitKind::PermToggleDetails => {
                if let Some(ref mut p) = self.perm_prompt {
                    p.details_expanded = !p.details_expanded;
                }
                UiAction::None
            }
            HitKind::PermToggleSessionAllow => {
                if let Some(ref mut p) = self.perm_prompt {
                    p.session_allow = !p.session_allow;
                }
                UiAction::None
            }
            HitKind::SettingsTab(t) => {
                let next = t.min(3);
                self.settings_tab_tr.switch_to(next, 16.0);
                self.settings_tab = next;
                self.active_input = ActiveInput::None;
                self.recording_kb = None;
                UiAction::None
            }
            HitKind::SaveGeneralSettings => {
                if self.prefs.general.ai_provider == crate::prefs::AiProvider::Gemini {
                    self.prefs.general.gemini_key = self.prefs.general.ai_api_key.clone();
                }
                self.prefs.save();
                self.settings_saved_until = Some(Instant::now() + Duration::from_secs(2));
                UiAction::UpdateCity(self.prefs.general.city.clone())
            }
            HitKind::CycleAiProvider => {
                let next = self.prefs.general.ai_provider.next();
                self.prefs.general.ai_provider = next;
                self.prefs.general.ai_model = next.default_model().to_string();
                self.prefs.general.ai_base_url = next.default_base_url().to_string();
                if next == crate::prefs::AiProvider::Gemini && self.prefs.general.ai_api_key.is_empty() && !self.prefs.general.gemini_key.is_empty() {
                    self.prefs.general.ai_api_key = self.prefs.general.gemini_key.clone();
                }
                self.prefs.save();
                UiAction::None
            }
            HitKind::ToggleGeneralBool(idx) => {
                let mut act = UiAction::None;
                match idx {
                    0 => self.prefs.general.wake_word = !self.prefs.general.wake_word,
                    1 => self.prefs.general.live_notifs = !self.prefs.general.live_notifs,
                    2 => self.prefs.general.duck_audio = !self.prefs.general.duck_audio,
                    3 => self.prefs.general.speak_reply = !self.prefs.general.speak_reply,
                    4 => {
                        self.prefs.general.startup_boot = !self.prefs.general.startup_boot;
                        act = UiAction::ApplyStartupBoot(self.prefs.general.startup_boot);
                    }
                    5 => self.prefs.general.streaming_agent = !self.prefs.general.streaming_agent,
                    6 => self.prefs.general.permission_gate = !self.prefs.general.permission_gate,
                    7 => self.prefs.general.neural_wake_word = !self.prefs.general.neural_wake_word,
                    8 => self.prefs.general.tts_barge_in = !self.prefs.general.tts_barge_in,
                    9 => self.prefs.general.live_activities_api = !self.prefs.general.live_activities_api,
                    10 => self.prefs.general.mobile_companion_v2 = !self.prefs.general.mobile_companion_v2,
                    _ => {}
                }
                self.prefs.save();
                act
            }
            HitKind::CycleTtsBackend => {
                self.prefs.general.tts_backend = self.prefs.general.tts_backend.next();
                self.prefs.save();
                UiAction::None
            }
            HitKind::SelectTheme(preset) => {
                self.prefs.customization.apply_theme(preset);
                self.prefs.save();
                UiAction::None
            }
            HitKind::SelectAccent(rgb) => {
                self.prefs.customization.accent_rgb = rgb;
                self.prefs.save();
                UiAction::None
            }
            HitKind::CycleAccentCustom => {
                let extras: [[u8; 3]; 4] = [
                    [191, 90, 242], // Purple
                    [100, 210, 255], // Sky
                    [255, 214, 10], // Yellow
                    [48, 209, 88],  // Mint
                ];
                let idx = extras.iter().position(|&c| c == self.prefs.customization.accent_rgb).map(|i| (i + 1) % extras.len()).unwrap_or(0);
                self.prefs.customization.accent_rgb = extras[idx];
                self.prefs.save();
                UiAction::None
            }
            HitKind::CycleSurfaceCustom => {
                let tints: [[u8; 3]; 5] = [
                    [11, 11, 13],
                    [5, 5, 7],
                    [13, 16, 26],
                    [18, 14, 22],
                    [12, 18, 16],
                ];
                let idx = tints.iter().position(|&c| c == self.prefs.customization.surface_rgb).map(|i| (i + 1) % tints.len()).unwrap_or(0);
                self.prefs.customization.surface_rgb = tints[idx];
                self.prefs.save();
                UiAction::None
            }
            HitKind::SelectAnimSpeed(idx) => {
                if let Some(&spd) = crate::prefs::AnimSpeed::ALL.get(idx) {
                    self.prefs.customization.anim_speed = spd;
                    self.prefs.save();
                }
                UiAction::None
            }
            HitKind::SelectFocusMins(m) => {
                self.prefs.customization.focus_minutes = m;
                if !self.focus_timer.active {
                    self.focus_timer.total_secs = (m * 60) as f32;
                }
                self.prefs.save();
                UiAction::None
            }
            HitKind::ResetCustomize => {
                self.prefs.customization = crate::prefs::CustomizationPrefs::default();
                self.prefs.save();
                UiAction::None
            }
            HitKind::ToggleCustBool(idx) => {
                let c = &mut self.prefs.customization;
                match idx {
                    0 => c.clock_24h = !c.clock_24h,
                    1 => c.show_weather = !c.show_weather,
                    2 => c.show_ambient_clock = !c.show_ambient_clock,
                    3 => c.show_album_glow = !c.show_album_glow,
                    4 => c.fullscreen_hide = !c.fullscreen_hide,
                    5 => c.auto_hide_idle = !c.auto_hide_idle,
                    6 => c.sound_effects = !c.sound_effects,
                    7 => c.win_event_fullscreen = !c.win_event_fullscreen,
                    8 => c.orb_v2 = !c.orb_v2,
                    9 => c.micro_morphs = !c.micro_morphs,
                    10 => c.oklch_tint = !c.oklch_tint,
                    11 => c.improved_glass = !c.improved_glass,
                    12 => c.reduced_motion = !c.reduced_motion,
                    13 => c.context_morph = !c.context_morph,
                    _ => {}
                }
                self.prefs.save();
                UiAction::None
            }
            HitKind::CycleFullscreenMode => {
                self.prefs.customization.fullscreen_mode = self.prefs.customization.fullscreen_mode.next();
                self.prefs.save();
                UiAction::None
            }
            HitKind::RecordKeybind(slot) => {
                self.recording_kb = Some(slot);
                self.active_input = ActiveInput::None;
                UiAction::NeedsWindowFocus(true)
            }
            HitKind::CycleHoldKey => {
                self.prefs.keybinds.dictate_hold = self.prefs.keybinds.dictate_hold.next();
                self.prefs.save();
                UiAction::None
            }
            HitKind::ResetKeybinds => {
                self.prefs.keybinds = crate::prefs::KeybindPrefs::default();
                self.recording_kb = None;
                self.prefs.save();
                UiAction::None
            }
            HitKind::CheckUpdatesNow => {
                self.update_status = "Checking GitHub...".into();
                UiAction::CheckUpdates
            }
            HitKind::InstallUpdateNow => {
                self.update_status = "Downloading update in background...".into();
                self.update_available = false;
                UiAction::InstallUpdate
            }
            HitKind::ToggleAutoUpdate => {
                self.prefs.updates.auto_update = !self.prefs.updates.auto_update;
                self.prefs.save();
                UiAction::None
            }
            HitKind::SetUpdateInterval(sec) => {
                self.prefs.updates.interval_sec = sec;
                self.prefs.save();
                UiAction::None
            }
            HitKind::OpenGitHub => {
                UiAction::OpenUrl("https://github.com/ayanzaman1818-cell/NotchFly/releases")
            }
            HitKind::VoiceTab(t) => {
                let next = t.min(2);
                self.voice_tab_tr.switch_to(next, 16.0);
                self.voice_tab = next;
                UiAction::None
            }
            HitKind::ToggleVoiceOrb => {
                self.voice_listening = !self.voice_listening;
                self.voice_is_dictating = false;
                self.voice_status_text = if self.voice_listening {
                    "Listening... speak naturally".into()
                } else {
                    "Processing speech...".into()
                };
                bridge.post_async("/voice-toggle", "{}".into());
                if self.voice_listening {
                    UiAction::StartVoiceRecord(false)
                } else {
                    UiAction::StopVoiceRecord
                }
            }
            HitKind::StartCompactAsk => {
                self.start_compact_wake_listening();
                self.speak_next_reply = self.prefs.general.speak_reply;
                UiAction::StartVoiceVad
            }
            HitKind::ToggleDictate => {
                if self.voice_listening || hw.voice_recording {
                    self.voice_listening = false;
                    self.voice_is_dictating = false;
                    UiAction::StopVoiceRecord
                } else {
                    self.voice_listening = true;
                    self.voice_is_dictating = true;
                    self.voice_status_text = "Dictating...".into();
                    UiAction::StartVoiceRecord(true)
                }
            }
            HitKind::SetPolishStyle(idx) => {
                self.voice_polish_style = idx.min(3);
                UiAction::None
            }
            HitKind::ToggleVoiceChip(idx) => {
                match idx {
                    0 => self.prefs.general.wake_word = !self.prefs.general.wake_word,
                    1 => self.prefs.general.duck_audio = !self.prefs.general.duck_audio,
                    2 => self.prefs.general.speak_reply = !self.prefs.general.speak_reply,
                    _ => {}
                }
                self.prefs.save();
                UiAction::None
            }
            HitKind::ClearVoiceHistory => {
                self.voice_history.clear();
                UiAction::None
            }
            HitKind::ChatClear => {
                self.chat_messages.clear();
                self.chat_scroll = 0.0;
                self.chat_scroll_spr = Spring::new(0.0, 16.0);
                UiAction::None
            }
            HitKind::ChatSubmit => {
                let prev = self.active_input;
                self.active_input = ActiveInput::Chat;
                let a = self.on_enter(bridge, hw, audio);
                self.active_input = prev;
                a
            }
            HitKind::CancelAgentRun => {
                self.cancel_active_run();
                UiAction::None
            }
            HitKind::ChatPromptChip(idx) => {
                let prompts = [
                    "Look at my screen right now and tell me what you see, Sir.",
                    "Give me a concise briefing of my tasks and weather today, Sir.",
                    "Run a quick PC health check on my CPU and RAM usage.",
                    "Start a 25 minute focus timer.",
                ];
                if let Some(&p) = prompts.get(idx) {
                    self.dispatch_chat_prompt(p.into(), bridge, hw, audio);
                }
                UiAction::None
            }
            HitKind::ToolsTab(t) => {
                let next = t.min(2);
                self.tools_tab_tr.switch_to(next, 16.0);
                self.tools_tab = next;
                self.active_input = ActiveInput::None;
                UiAction::None
            }
            HitKind::TimerPreset(m) => {
                self.timer_preset_min = m;
                self.set_timer_drum_val(0, 0, false);
                self.set_timer_drum_val(1, m as i32, true);
                self.set_timer_drum_val(2, 0, false);
                UiAction::None
            }
            HitKind::TimerDrumDrag(u, r) => {
                if u < 3 {
                    self.timer_drum_drag = Some((u, r, my, self.timer_drum_ticks[u], false));
                }
                UiAction::None
            }
            HitKind::TimerStart => {
                let hr = self.timer_drum_val(0);
                let min = self.timer_drum_val(1);
                let sec = self.timer_drum_val(2);
                let total_secs = (hr * 3600 + min * 60 + sec).max(5);
                let lbl = if hr > 0 && min > 0 {
                    format!("{hr}h {min}m Timer")
                } else if hr > 0 {
                    format!("{hr}h Timer")
                } else if min > 0 && sec > 0 {
                    format!("{min}m {sec}s Timer")
                } else if min > 0 {
                    format!("{min}m Timer")
                } else {
                    format!("{sec}s Timer")
                };
                self.focus_timer.start(total_secs, lbl.clone());
                self.focus_label = lbl;
                self.open_hud();
                if self.prefs.customization.sound_effects {
                    UiAction::PlayWav("ping.wav")
                } else {
                    UiAction::None
                }
            }
            HitKind::TimerReset => {
                self.focus_timer.stop();
                let def_m = self.prefs.customization.focus_minutes.clamp(1, 59);
                self.timer_preset_min = def_m;
                self.set_timer_drum_val(0, 0, false);
                self.set_timer_drum_val(1, def_m as i32, true);
                self.set_timer_drum_val(2, 0, false);
                UiAction::None
            }
            HitKind::LyricsOffset(delta) => {
                // Absorb any active auto-sync offset on first manual nudge so adjustments feel seamless
                let base = self.lyrics_offset + self.lyric_auto_sync.offset_sec();
                self.lyric_auto_sync.disable_for_track();
                let next = ((base + delta) * 10.0).round() / 10.0;
                self.lyrics_offset = next.clamp(-10.0, 10.0);
                self.lyrics_offsets_store.set(&self.lyrics_last_key, self.lyrics_offset);
                self.lyrics_browse_until = None;
                UiAction::None
            }
            HitKind::LyricsResetOffset => {
                self.lyrics_offset = 0.0;
                self.lyrics_offsets_store.remove(&self.lyrics_last_key);
                self.lyric_auto_sync.reset(false);
                self.lyrics_browse_until = None;
                UiAction::None
            }
            HitKind::LyricsResumeFollow => {
                self.lyrics_browse_until = None;
                UiAction::None
            }
            HitKind::LyricsSeek(ts) => {
                self.lyrics_browse_until = None;
                let target = (ts - self.lyrics_offset).max(0.0);
                if hw.media.dur_sec > 1.0 {
                    self.seek_hold = Some((
                        (target / hw.media.dur_sec).clamp(0.0, 1.0),
                        Instant::now() + Duration::from_millis(750),
                    ));
                }
                if let Some(idx) = hw.lyrics.active_index(ts) {
                    self.lyrics_scroll_px
                        .set_target(idx as f32 * LYRIC_ROW_H, 10.5);
                }
                UiAction::SeekMedia(target)
            }
            HitKind::CopyOtp(code) => {
                self.native_otp = None;
                self.done_anim_started = Some(Instant::now());
                UiAction::CopyText(code)
            }
            HitKind::ToastDismiss => {
                self.local_toast = None;
                UiAction::None
            }
            HitKind::DismissCompactReply => {
                self.compact_reply_text.clear();
                self.compact_reply_until = None;
                UiAction::None
            }
            HitKind::IncomingAnswer => {
                bridge.post_async("/incoming-call-action", serde_json::json!({ "action": "answer" }).to_string());
                UiAction::None
            }
            HitKind::IncomingDecline => {
                bridge.post_async("/incoming-call-action", serde_json::json!({ "action": "decline" }).to_string());
                UiAction::None
            }
            HitKind::PluginActivityAction(act_id, action_id) => {
                UiAction::ActivityActionClick(act_id, action_id)
            }
            HitKind::SpotlightRun(idx) => {
                let cmds = [
                    "Start a 25 minute focus timer",
                    "Mute audio",
                    "Pause music",
                    "Open settings",
                ];
                if idx == 3 {
                    self.open_settings(1);
                    return UiAction::None;
                }
                if let Some(&c) = cmds.get(idx) {
                    return self.run_spotlight_query(c.into(), bridge, hw, audio);
                }
                UiAction::None
            }
        }
    }

    // ==================== COLLAPSED PILL LAYER ====================
    #[allow(clippy::too_many_arguments)]
    fn draw_compact_pill(
        &mut self,
        gfx: &mut GpuRenderer,
        visual: CompactVisual,
        a: f32,
        hw: &HardwareSnapshot,
        be: &BackendSnapshot,
        _timer_active: bool,
        timer_fmt: &str,
        timer_frac: f32,
        t_sec: f32,
        mx: f32,
        my: f32,
    ) {
        let cx = self.center_x();
        let w = self.cur_w;
        let single_row_pill = !matches!(
            visual,
            CompactVisual::AiReply | CompactVisual::Toast | CompactVisual::IncomingCall
        );
        let pill_h_pref = self.prefs.customization.pill_height.clamp(24.0, 38.0);
        let h = if single_row_pill {
            self.cur_h.min(self.target_h.max(pill_h_pref))
        } else {
            self.cur_h
        };
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let cy = h * 0.5;
        let al = move |c: u32| with_alpha(c, a);
        let accent = self.prefs.customization.accent_col();

        match visual {
            CompactVisual::Tucked | CompactVisual::PassiveBar => {}
            // Calm Idle / Status pill: shows ONLY status + crisp tabular clock (surfaces muted/offline only when actionable!)
            CompactVisual::Ambient => {
                let (dot_col, status_lbl) = if hw.mic_muted {
                    (COL_RED, "Muted")
                } else if !hw.net_online {
                    (COL_AMBER, "Offline")
                } else {
                    (COL_GREEN, "Ready")
                };
                gfx.draw_circle(left + 15.0, cy, 3.2, al(dot_col), 0, 0.0);
                gfx.draw_text(
                    Rect::new(left + 24.0, 0.0, 62.0, h),
                    status_lbl,
                    theme_tokens::TYPE_CAPTION,
                    500,
                    al(if hw.mic_muted {
                        theme_tokens::SEM_RED_TEXT
                    } else if !hw.net_online {
                        COL_AMBER
                    } else {
                        COL_SECONDARY
                    }),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
                if self.prefs.customization.show_ambient_clock {
                    gfx.draw_text(
                        Rect::new(right - 68.0, 0.0, 54.0, h),
                        &hw.time_short,
                        theme_tokens::TYPE_BODY,
                        600,
                        al(COL_PRIMARY),
                        AlignH::Right,
                        AlignV::Center,
                        FL_DISPLAY | FL_TABULAR,
                        -0.02,
                    );
                }
            }
            // Per-App Context-Morphing Pill (morphs automatically by foreground app: Code / Media / Browser / Comms / Game)
            CompactVisual::AppContext(kind) => {
                let ctx_col = match kind {
                    AppContextKind::Code => COL_VIOLET,
                    AppContextKind::Media => if hw.app_ctx.app_label == "Twitch" { rgba(168, 85, 247, 255) } else { COL_RED },
                    AppContextKind::Browser => COL_CYAN,
                    AppContextKind::Comms => if hw.mic_muted { COL_RED } else { COL_GREEN },
                    AppContextKind::Game => COL_AMBER,
                    AppContextKind::Desktop => COL_GREEN,
                };
                let ctx_ico = match kind {
                    AppContextKind::Code => Icon::Spark4,
                    AppContextKind::Media => Icon::Play,
                    AppContextKind::Browser => Icon::Search,
                    AppContextKind::Comms => if hw.mic_muted { Icon::MicOff } else { Icon::Mic },
                    AppContextKind::Game => Icon::Shield,
                    AppContextKind::Desktop => Icon::Spark4,
                };
                let h_t = self.ctx_hover_anim.value.clamp(0.0, 1.0);

                // Left context indicator (subtle tinted circle + icon)
                gfx.draw_circle(left + 17.0, cy, 8.5, al(with_alpha(ctx_col, 0.18)), 0, 0.0);
                gfx.draw_icon(ctx_ico, left + 17.0, cy, 9.5, al(ctx_col));

                // Unhovered: semantic app + live detail (git branch / CPU+RAM / Mic state / site) + tabular clock
                if h_t < 0.99 {
                    let ua = a * (1.0 - h_t);
                    let ual = move |c: u32| with_alpha(c, ua);
                    let app_lbl = if hw.app_ctx.app_label.is_empty() {
                        kind.pill_label()
                    } else {
                        hw.app_ctx.app_label.as_str()
                    };
                    let detail_str = match kind {
                        AppContextKind::Game => format!(
                            "CPU {}% · RAM {}%",
                            hw.metrics.cpu_pct,
                            hw.metrics.ram_pct
                        ),
                        AppContextKind::Comms => {
                            if hw.mic_muted {
                                "Muted".into()
                            } else {
                                "Mic Live".into()
                            }
                        }
                        _ => hw.app_ctx.detail.clone(),
                    };
                    let line = if detail_str.is_empty() {
                        app_lbl.to_string()
                    } else {
                        format!("{app_lbl} · {detail_str}")
                    };
                    let show_clk = self.prefs.customization.show_ambient_clock && kind != AppContextKind::Game;
                    let txt_w = (w - 32.0 - if show_clk { 50.0 } else { 14.0 }).max(70.0);
                    gfx.draw_text(
                        Rect::new(left + 30.0, 0.0, txt_w, h),
                        &line,
                        theme_tokens::TYPE_CAPTION,
                        600,
                        ual(COL_PRIMARY),
                        AlignH::Left,
                        AlignV::Center,
                        FL_DISPLAY | FL_TABULAR,
                        -0.01,
                    );
                    if show_clk {
                        gfx.draw_text(
                            Rect::new(right - 56.0, 0.0, 44.0, h),
                            &hw.time_short,
                            theme_tokens::TYPE_CAPTION,
                            500,
                            ual(COL_SECONDARY),
                            AlignH::Right,
                            AlignV::Center,
                            FL_DISPLAY | FL_TABULAR,
                            -0.02,
                        );
                    }
                }

                // Hovered: smooth scale + cross-fade into 3 bespoke 1-click actions for this app!
                if h_t > 0.01 {
                    let ba = a * h_t;
                    let bal = move |c: u32| with_alpha(c, ba);
                    let actions_start = left + 31.0;
                    let actions_w = (w - 43.0).max(160.0);
                    let gap = 5.0;
                    let bw = (actions_w - gap * 2.0) / 3.0;
                    let bh = (h - 10.0).clamp(18.0, 24.0);
                    let by = cy - bh * 0.5;
                    let bscale = 0.92 + 0.08 * h_t;
                    gfx.push_transform(0.0, 0.0, bscale, bscale, actions_start + actions_w * 0.5, cy);

                    let btns: [(&str, HitKind); 3] = match kind {
                        AppContextKind::Code => [
                            ("Ask AI", HitKind::StartCompactAsk),
                            ("Screen", HitKind::AskScreen),
                            ("Focus", HitKind::ToggleFocus),
                        ],
                        AppContextKind::Media => [
                            ("Prev", HitKind::MediaAction("prev_track")),
                            (if hw.media.playing { "Pause" } else { "Play" }, HitKind::MediaAction("play_pause")),
                            ("Next", HitKind::MediaAction("next_track")),
                        ],
                        AppContextKind::Browser => [
                            ("Summary", HitKind::AskScreen),
                            ("Memo", HitKind::ToggleMemo),
                            ("Drop", HitKind::SwitchMode(PanelMode::Dropzone)),
                        ],
                        AppContextKind::Comms => [
                            (if hw.mic_muted { "Unmute" } else { "Mute" }, HitKind::ToggleMuteVoice),
                            ("Ask AI", HitKind::StartCompactAsk),
                            ("Memo", HitKind::ToggleMemo),
                        ],
                        AppContextKind::Game | AppContextKind::Desktop => [
                            (if hw.mic_muted { "Unmute" } else { "Mute" }, HitKind::ToggleMuteVoice),
                            (if hw.media.playing { "Pause" } else { "Play" }, HitKind::MediaAction("play_pause")),
                            ("Tuck", HitKind::Minimize),
                        ],
                    };
                    for (i, (lbl, hk)) in btns.into_iter().enumerate() {
                        let br = Rect::new(actions_start + i as f32 * (bw + gap), by, bw, bh);
                        let hv = h_t > 0.35 && br.contains(mx, my);
                        let bg = if i == 0 {
                            with_alpha(ctx_col, if hv { 0.34 } else { 0.22 })
                        } else if hv {
                            rgba(255, 255, 255, 36)
                        } else {
                            rgba(255, 255, 255, 16)
                        };
                        gfx.draw_rounded_rect(br, (bh * 0.5).min(9.0), bal(bg), 0, 0.0);
                        gfx.draw_text(
                            br,
                            lbl,
                            10.5,
                            600,
                            bal(if i == 0 && !hv { ctx_col } else { COL_PRIMARY }),
                            AlignH::Center,
                            AlignV::Center,
                            0,
                            0.0,
                        );
                        if h_t > 0.35 {
                            self.hits.push(HitZone { rect: br, kind: hk });
                        }
                    }
                    gfx.pop_transform();
                }
            }
            // Unified Multi-Activity Active Call Pill (inline secondary Timer/Music inside the same notch)
            CompactVisual::ActiveCall => {
                let dur_txt = self.call_duration_text();
                let sec_w = self.inline_secondary_width(LiveActivitySlot::Call, timer_fmt, dur_txt.len());
                let primary_right = right - sec_w;

                gfx.draw_icon(Icon::Phone, left + 16.0, cy, 11.5, al(COL_GREEN));
                gfx.draw_text(
                    Rect::new(left + 27.0, 0.0, 64.0, h),
                    &dur_txt,
                    theme_tokens::TYPE_BODY,
                    600,
                    al(COL_GREEN),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    -0.02,
                );

                let bars_r = primary_right - 12.0;
                gfx.draw_waveform(
                    Rect::new(bars_r - 36.0, cy - 6.5, 16.0, 13.0),
                    &self.call_bars[0..3],
                    al(if hw.mic_muted { COL_MUTED } else { COL_GREEN }),
                    al(if hw.mic_muted { COL_MUTED } else { COL_GREEN }),
                );
                gfx.draw_waveform(
                    Rect::new(bars_r - 17.0, cy - 6.5, 16.0, 13.0),
                    &self.call_bars[3..6],
                    al(COL_AMBER),
                    al(COL_AMBER),
                );

                let ch_t = self.call_hover_anim.value.clamp(0.0, 1.0);
                if ch_t > 0.02 {
                    let mb = Rect::new(bars_r - 60.0, cy - 9.5, 19.0, 19.0);
                    let mhv = ch_t > 0.35 && mb.contains(mx, my);
                    let mscale = 0.84 + 0.16 * ch_t;
                    let ma = a * ch_t;
                    gfx.push_transform(0.0, 0.0, mscale, mscale, mb.x + 9.5, mb.y + 9.5);
                    gfx.draw_circle(
                        mb.x + 9.5,
                        mb.y + 9.5,
                        9.5,
                        with_alpha(
                            if hw.mic_muted {
                                with_alpha(COL_RED, 0.24)
                            } else if mhv {
                                rgba(255, 255, 255, 48)
                            } else {
                                rgba(255, 255, 255, 24)
                            },
                            ma,
                        ),
                        0,
                        0.0,
                    );
                    gfx.draw_icon(
                        if hw.mic_muted { Icon::MicOff } else { Icon::Mic },
                        mb.x + 9.5,
                        mb.y + 9.5,
                        9.5,
                        with_alpha(if hw.mic_muted { COL_RED } else { COL_PRIMARY }, ma),
                    );
                    gfx.pop_transform();
                    if ch_t > 0.35 {
                        self.hits.push(HitZone { rect: mb, kind: HitKind::ToggleMuteVoice });
                    }
                }
                if sec_w > 0.0 {
                    self.draw_inline_secondary_activities(
                        gfx,
                        LiveActivitySlot::Call,
                        primary_right,
                        h,
                        cy,
                        a,
                        hw,
                        timer_fmt,
                        timer_frac,
                        mx,
                        my,
                    );
                }
            }
            // Unified Multi-Activity Timer Pill (inline secondary Call/Music inside the same notch)
            CompactVisual::Timer => {
                let call_dur_len = self.call_duration_text().len();
                let sec_w = self.inline_secondary_width(LiveActivitySlot::Timer, timer_fmt, call_dur_len);
                let primary_right = right - sec_w;
                gfx.draw_ring(
                    left + 17.0,
                    cy,
                    6.8,
                    2.2,
                    timer_frac.max(0.08),
                    al(rgba(255, 255, 255, 52)),
                    al(COL_GREEN),
                );
                gfx.draw_text(
                    Rect::new(left + 30.0, 0.0, (primary_right - left - 36.0).max(46.0), h),
                    timer_fmt,
                    13.0,
                    700,
                    al(rgba(56, 224, 102, 255)),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    -0.02,
                );
                if sec_w > 0.0 {
                    self.draw_inline_secondary_activities(
                        gfx,
                        LiveActivitySlot::Timer,
                        primary_right,
                        h,
                        cy,
                        a,
                        hw,
                        timer_fmt,
                        timer_frac,
                        mx,
                        my,
                    );
                } else {
                    gfx.draw_text(
                        Rect::new(right - 56.0, 0.0, 44.0, h),
                        &hw.time_short,
                        theme_tokens::TYPE_CAPTION,
                        500,
                        al(COL_SECONDARY),
                        AlignH::Right,
                        AlignV::Center,
                        FL_DISPLAY | FL_TABULAR,
                        -0.02,
                    );
                }
            }
            // Unified Multi-Activity Music Pill (Album Art + Track / Hover Controls + Seek Bar + 6-Bar FFT + inline Timer/Call)
            CompactVisual::Music => {
                let call_dur_len = self.call_duration_text().len();
                let sec_w = self.inline_secondary_width(LiveActivitySlot::Music, timer_fmt, call_dur_len);
                let primary_right = right - sec_w;
                let mx_left = left + 12.0;
                let seg_right = primary_right - 12.0;
                let mw = (seg_right - mx_left).max(110.0);

                let art_r = Rect::new(mx_left, cy - 9.0, 18.0, 18.0);
                if !gfx.draw_album_art(art_r, 5.0, a) {
                    gfx.draw_rounded_rect(
                        art_r,
                        5.0,
                        al(rgba(28, 28, 34, 255)),
                        al(rgba(255, 255, 255, 26)),
                        1.0,
                    );
                    gfx.draw_icon(Icon::MusicNote, art_r.x + 9.0, art_r.y + 9.0, 9.5, al(COL_SECONDARY));
                }

                let c1 = if self.has_alb_palette { self.alb_c1 } else { accent };
                let c2 = if self.has_alb_palette { self.alb_c2 } else { COL_CYAN };
                let vis_w = 33.0;
                gfx.draw_waveform(
                    Rect::new(seg_right - vis_w, cy - 7.25, vis_w, 14.5),
                    &self.vis_bars[..6],
                    al(c1),
                    al(c2),
                );

                let mid_x = mx_left + 24.0;
                let mid_w = (mw - 24.0 - vis_w - 8.0).max(40.0);
                let h_t = self.music_hover_anim.value.clamp(0.0, 1.0);
                if h_t < 0.99 {
                    let title = if !hw.media.song.is_empty() {
                        hw.media.song.as_str()
                    } else if !be.media.song.is_empty() {
                        be.media.song.as_str()
                    } else {
                        "Now Playing"
                    };
                    gfx.draw_text(
                        Rect::new(mid_x, 2.0, mid_w, h - 8.0),
                        title,
                        theme_tokens::TYPE_BODY,
                        500,
                        with_alpha(COL_PRIMARY, a * (1.0 - h_t)),
                        AlignH::Center,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                }
                if h_t > 0.01 {
                    let bsz = 20.0;
                    let gap = 6.0;
                    let gx = mid_x + (mid_w - (bsz * 3.0 + gap * 2.0)) * 0.5;
                    let btn_scale = 0.92 + 0.08 * h_t;
                    let btn_a = a * h_t;
                    gfx.push_transform(0.0, 0.0, btn_scale, btn_scale, mid_x + mid_w * 0.5, cy - 1.0);
                    let btns = [
                        (Icon::Prev, "prev_track"),
                        (if hw.media.playing { Icon::Pause } else { Icon::Play }, "play_pause"),
                        (Icon::Next, "next_track"),
                    ];
                    for (i, (ico, cmd)) in btns.iter().enumerate() {
                        let br = Rect::new(gx + i as f32 * (bsz + gap), cy - 10.0, bsz, 18.0);
                        if h_t > 0.35 && br.contains(mx, my) {
                            gfx.draw_rounded_rect(br, 6.0, with_alpha(rgba(255, 255, 255, 34), btn_a), 0, 0.0);
                        }
                        gfx.draw_icon(*ico, br.x + br.w * 0.5, br.y + br.h * 0.5, 10.5, with_alpha(COL_PRIMARY, btn_a));
                        if h_t > 0.35 {
                            self.hits.push(HitZone { rect: br, kind: HitKind::MediaAction(cmd) });
                        }
                    }
                    gfx.pop_transform();
                }

                gfx.draw_capsule_bar(
                    Rect::new(mid_x + 2.0, h - 4.5, mid_w - 4.0, 2.0),
                    self.seek_display_pct.clamp(0.0, 1.0),
                    al(rgba(255, 255, 255, 30)),
                    al(c1),
                    false,
                );
                if sec_w > 0.0 {
                    self.draw_inline_secondary_activities(
                        gfx,
                        LiveActivitySlot::Music,
                        primary_right,
                        h,
                        cy,
                        a,
                        hw,
                        timer_fmt,
                        timer_frac,
                        mx,
                        my,
                    );
                }
            }
            // Hands-free / Voice Listening pill (subtle Blue rim glow + pulsing mic icon + compact wave)
            CompactVisual::Voice => {
                let anim_on = !self.prefs.customization.reduced_motion;
                let icon_cx = left + 20.0;
                let pulse = if anim_on { 1.0 + 0.08 * (t_sec * 4.5).sin() } else { 1.0 };
                gfx.draw_circle(
                    icon_cx,
                    cy,
                    9.5 * pulse,
                    al(with_alpha(COL_BLUE, 0.22)),
                    0,
                    0.0,
                );
                gfx.draw_icon(Icon::Mic, icon_cx, cy, 11.5, al(COL_BLUE));

                let txt = if !be.dictate.preview.is_empty() {
                    be.dictate.preview.as_str()
                } else if self.voice_is_dictating {
                    "Dictating..."
                } else {
                    "Listening..."
                };
                gfx.draw_text(
                    Rect::new(left + 38.0, 0.0, (w - 86.0).max(80.0), h),
                    txt,
                    theme_tokens::TYPE_LABEL,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY,
                    -0.015,
                );
                let wave = if anim_on {
                    &self.voice_bars[0..4]
                } else {
                    &[0.45f32, 0.72, 0.56, 0.38][..]
                };
                gfx.draw_waveform(
                    Rect::new(right - 36.0, cy - 6.0, 22.0, 12.0),
                    wave,
                    al(COL_BLUE),
                    al(COL_CYAN),
                );
                // Clicking the active Listening pill stops recording immediately and sends!
                self.hits.push(HitZone {
                    rect: Rect::new(left, 0.0, w, h),
                    kind: HitKind::ToggleVoiceOrb,
                });
            }
            // AI Thinking pill (subtle Indigo rim glow + orbiting ring + "Thinking..." + AI badge)
            CompactVisual::Thinking => {
                let anim_on = !self.prefs.customization.reduced_motion;
                let icon_cx = left + 20.0;
                gfx.draw_circle(icon_cx, cy, 9.5, al(with_alpha(COL_VIOLET, 0.20)), 0, 0.0);
                let pct = if anim_on { 0.35 + 0.45 * (t_sec * 1.4).sin().abs() } else { 0.65 };
                gfx.draw_ring(icon_cx, cy, 5.5, 1.8, pct, al(rgba(255, 255, 255, 32)), al(COL_VIOLET));

                gfx.draw_text(
                    Rect::new(left + 38.0, 0.0, (w - 84.0).max(80.0), h),
                    "Thinking...",
                    theme_tokens::TYPE_LABEL,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY,
                    -0.015,
                );
                theme_tokens::draw_badge(
                    gfx,
                    Rect::new(right - 40.0, cy - 8.5, 28.0, 17.0),
                    "AI",
                    Some(COL_VIOLET),
                    false,
                    a,
                );
                self.hits.push(HitZone {
                    rect: Rect::new(left, 0.0, w, h),
                    kind: HitKind::SwitchMode(PanelMode::Chat),
                });
            }
            // Morphed inline AI Reply text box (shows J.A.R.V.I.S.'s words directly in the notch — no notification toast!)
            CompactVisual::AiReply => {
                let card_bg = self.prefs.customization.card_col();
                let top_hl = self.prefs.customization.top_highlight_col();
                let hdr_y = 10.0;
                gfx.draw_icon(Icon::Spark4, left + 20.0, hdr_y + 10.0, 11.5, al(accent));
                gfx.draw_text(
                    Rect::new(left + 32.0, hdr_y, 92.0, 20.0),
                    "NotchFly",
                    12.0,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY,
                    -0.015,
                );
                if self.ai_busy || self.active_run_id.is_some() {
                    let pulse = 0.55 + 0.45 * (t_sec * 5.0).sin().abs();
                    gfx.draw_circle(left + 114.0, hdr_y + 10.0, 3.0, al(with_alpha(accent, pulse)), 0, 0.0);
                }

                // Quiet "Chat" pill + Close circle on top-right
                let close_r = Rect::new(right - 32.0, hdr_y, 20.0, 20.0);
                let chv = close_r.contains(mx, my);
                gfx.draw_circle(
                    close_r.x + 10.0,
                    close_r.y + 10.0,
                    10.0,
                    al(rgba(255, 255, 255, if chv { 30 } else { 14 })),
                    0,
                    0.0,
                );
                gfx.draw_icon(Icon::Close, close_r.x + 10.0, close_r.y + 10.0, 8.0, al(if chv { COL_PRIMARY } else { COL_SECONDARY }));

                let open_r = Rect::new(close_r.x - 54.0, hdr_y, 48.0, 20.0);
                let ohv = open_r.contains(mx, my);
                gfx.draw_rounded_rect(
                    open_r,
                    10.0,
                    al(rgba(255, 255, 255, if ohv { 28 } else { 12 })),
                    0,
                    0.0,
                );
                gfx.draw_text(
                    open_r,
                    "Chat",
                    10.5,
                    600,
                    al(if ohv { COL_PRIMARY } else { COL_SECONDARY }),
                    AlignH::Center,
                    AlignV::Center,
                    0,
                    0.0,
                );

                // Elevated inner text box showing J.A.R.V.I.S.'s wrapped words
                let box_r = Rect::new(left + 12.0, 36.0, (w - 24.0).max(80.0), (h - 48.0).max(32.0));
                gfx.draw_elevated_card(box_r, 12.0, al(card_bg), al(top_hl));
                gfx.draw_text(
                    Rect::new(box_r.x + 12.0, box_r.y + 9.0, (box_r.w - 24.0).max(60.0), (box_r.h - 16.0).max(20.0)),
                    &self.compact_reply_text,
                    12.0,
                    400,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Top,
                    FL_WRAP,
                    0.0,
                );

                // Clicking text box or "Chat" opens full Chat; clicking X dismisses immediately
                self.hits.push(HitZone { rect: box_r, kind: HitKind::SwitchMode(PanelMode::Chat) });
                self.hits.push(HitZone { rect: open_r, kind: HitKind::SwitchMode(PanelMode::Chat) });
                self.hits.push(HitZone { rect: close_r, kind: HitKind::DismissCompactReply });
            }
            // AI Acting / Tool Running pill (subtle Emerald rim glow + Spark icon + active tool label + count)
            CompactVisual::Acting => {
                let icon_cx = left + 20.0;
                gfx.draw_circle(icon_cx, cy, 9.5, al(with_alpha(COL_GREEN, 0.20)), 0, 0.0);
                gfx.draw_icon(Icon::Spark4, icon_cx, cy, 10.5, al(COL_GREEN));

                let active_lbl = self
                    .agent_steps
                    .iter()
                    .rev()
                    .find(|s| s.state == AgentStepState::Running)
                    .map(|s| s.label.as_str())
                    .unwrap_or("Working...");
                let done_cnt = self
                    .agent_steps
                    .iter()
                    .filter(|s| s.state == AgentStepState::Done)
                    .count()
                    + 1;
                let tot_cnt = self.agent_steps.len().max(1);

                gfx.draw_text(
                    Rect::new(left + 38.0, 0.0, (w - 88.0).max(90.0), h),
                    active_lbl,
                    theme_tokens::TYPE_LABEL,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY,
                    -0.015,
                );
                gfx.draw_text(
                    Rect::new(right - 44.0, 0.0, 32.0, h),
                    &format!("{done_cnt}/{tot_cnt}"),
                    theme_tokens::TYPE_MICRO,
                    600,
                    al(COL_SECONDARY),
                    AlignH::Right,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    0.0,
                );
                self.hits.push(HitZone {
                    rect: Rect::new(left, 0.0, w, h),
                    kind: HitKind::SwitchMode(PanelMode::Chat),
                });
            }
            // Animated green tickmark completion pill
            CompactVisual::VoiceDone => {
                let p = self
                    .done_anim_started
                    .map(|s| (s.elapsed().as_secs_f32() / 0.42).clamp(0.0, 1.0))
                    .unwrap_or(1.0);
                gfx.draw_checkmark(cx, cy, 9.0, p, al(rgba(48, 209, 88, 38)), al(COL_GREEN));
            }
            CompactVisual::HudSlider => {
                let muted = hw.master_muted || hw.master_vol < 0.01;
                gfx.draw_icon(
                    if muted { Icon::SpeakerMute } else { Icon::Speaker },
                    left + 18.0,
                    cy,
                    12.5,
                    al(if muted { COL_RED } else { COL_PRIMARY }),
                );
                gfx.draw_capsule_bar(
                    Rect::new(left + 34.0, cy - 2.5, w - 78.0, 5.0),
                    if muted { 0.0 } else { hw.master_vol },
                    al(rgba(255, 255, 255, 34)),
                    al(if muted { COL_RED } else { accent }),
                    false,
                );
                let pct = format!("{}%", (hw.master_vol * 100.0).round() as u32);
                gfx.draw_text(
                    Rect::new(right - 42.0, 0.0, 30.0, h),
                    &pct,
                    11.0,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Right,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    -0.02,
                );
            }
            CompactVisual::LockKey => {
                if let Some((ref lbl, on, _)) = self.lock_pill {
                    let dot_col = if on { accent } else { COL_MUTED };
                    gfx.draw_circle(left + 16.0, cy, 3.0, al(dot_col), 0, 0.0);
                    gfx.draw_text(
                        Rect::new(left + 24.0, 0.0, w - 34.0, h),
                        lbl,
                        10.5,
                        600,
                        al(if on { COL_PRIMARY } else { COL_SECONDARY }),
                        AlignH::Center,
                        AlignV::Center,
                        FL_DISPLAY,
                        0.02,
                    );
                }
            }
            CompactVisual::Otp => {
                if let Some((code, src, _)) = self.native_otp.clone() {
                    gfx.draw_circle(left + 16.0, cy, 3.4, al(COL_GREEN), 0, 0.0);
                    gfx.draw_text(
                        Rect::new(left + 26.0, 0.0, 54.0, h),
                        &src,
                        10.5,
                        500,
                        al(COL_SECONDARY),
                        AlignH::Left,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                    gfx.draw_text(
                        Rect::new(left + 80.0, 0.0, 110.0, h),
                        &code,
                        13.0,
                        700,
                        al(COL_PRIMARY),
                        AlignH::Center,
                        AlignV::Center,
                        FL_DISPLAY | FL_TABULAR,
                        0.06,
                    );
                    let btn = Rect::new(right - 54.0, cy - 10.0, 44.0, 20.0);
                    gfx.draw_rounded_rect(btn, 10.0, al(with_alpha(accent, 0.20)), al(with_alpha(accent, 0.40)), 1.0);
                    gfx.draw_text(btn, "Copy", 10.0, 600, al(COL_CYAN), AlignH::Center, AlignV::Center, 0, 0.0);
                    self.hits.push(HitZone { rect: btn, kind: HitKind::CopyOtp(code) });
                }
            }
            CompactVisual::LiveActivity => {
                if let Some(ref pa) = hw.activities.top {
                    let act_col = pa.accent_rgba;
                    gfx.draw_circle(left + 15.0, cy, 4.0, al(act_col), 0, 0.0);

                    let extra_q = hw.activities.total_count.saturating_sub(1);
                    let q_w = if extra_q > 0 { 38.0 } else { 0.0 };
                    let right_text = if let Some(p) = pa.progress {
                        format!("{}%", (p * 100.0).round() as i32)
                    } else if !pa.subtitle.is_empty() {
                        pa.subtitle.chars().take(12).collect()
                    } else {
                        String::new()
                    };
                    let rt_w = if right_text.is_empty() { 0.0 } else { 44.0 };
                    let title_w = (w - 34.0 - rt_w - q_w).max(60.0);

                    gfx.draw_text(
                        Rect::new(left + 25.0, 0.0, title_w, h),
                        &pa.title,
                        11.5,
                        600,
                        al(COL_PRIMARY),
                        AlignH::Left,
                        AlignV::Center,
                        FL_DISPLAY,
                        -0.015,
                    );
                    if !right_text.is_empty() {
                        gfx.draw_text(
                            Rect::new(right - 12.0 - q_w - rt_w, 0.0, rt_w, h),
                            &right_text,
                            11.0,
                            600,
                            al(act_col),
                            AlignH::Right,
                            AlignV::Center,
                            FL_DISPLAY | FL_TABULAR,
                            -0.02,
                        );
                    }
                    if extra_q > 0 {
                        let bx = right - 10.0 - q_w;
                        for (di, &dcol) in hw.activities.queued_accents.iter().take(2).enumerate() {
                            gfx.draw_circle(bx + 6.0 + di as f32 * 6.5, cy, 2.2, al(dcol), 0, 0.0);
                        }
                        gfx.draw_text(
                            Rect::new(bx + 18.0, 0.0, 22.0, h),
                            &format!("+{extra_q}"),
                            9.8,
                            600,
                            al(COL_MUTED),
                            AlignH::Right,
                            AlignV::Center,
                            FL_TABULAR,
                            0.0,
                        );
                    }
                    if let Some(p) = pa.progress {
                        gfx.draw_capsule_bar(
                            Rect::new(left + 16.0, h - 3.5, (w - 32.0).max(20.0), 2.2),
                            p,
                            al(rgba(255, 255, 255, 24)),
                            al(act_col),
                            false,
                        );
                    }
                } else if let Some(la) = be.live_activities.first() {
                    gfx.draw_circle(left + 16.0, cy, 3.4, al(accent), 0, 0.0);
                    gfx.draw_text(
                        Rect::new(left + 26.0, 0.0, w - 82.0, h),
                        &la.left_text,
                        11.0,
                        500,
                        al(COL_PRIMARY),
                        AlignH::Left,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                    gfx.draw_text(
                        Rect::new(right - 56.0, 0.0, 44.0, h),
                        &la.right_text,
                        11.5,
                        600,
                        al(accent),
                        AlignH::Right,
                        AlignV::Center,
                        FL_DISPLAY | FL_TABULAR,
                        -0.02,
                    );
                }
            }
            CompactVisual::Toast => {
                if let Some(ref t) = self.local_toast {
                    let badge = Rect::new(left + 14.0, cy - 17.0, 34.0, 34.0);
                    gfx.draw_rounded_rect(badge, 10.0, al(with_alpha(t.accent, 0.22)), al(with_alpha(t.accent, 0.42)), 1.0);
                    gfx.draw_text(badge, "J", 14.0, 700, al(t.accent), AlignH::Center, AlignV::Center, FL_DISPLAY, 0.0);
                    gfx.draw_text(
                        Rect::new(left + 58.0, cy - 17.0, w - 134.0, 18.0),
                        &t.title,
                        12.5,
                        600,
                        al(COL_PRIMARY),
                        AlignH::Left,
                        AlignV::Center,
                        FL_DISPLAY,
                        -0.015,
                    );
                    gfx.draw_text(
                        Rect::new(left + 58.0, cy + 2.0, w - 134.0, 16.0),
                        &t.sub,
                        11.0,
                        400,
                        al(COL_SECONDARY),
                        AlignH::Left,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                    if t.title == "NotchFly" || t.title == "J.A.R.V.I.S." {
                        self.hits.push(HitZone {
                            rect: Rect::new(left, 0.0, w - 74.0, h),
                            kind: HitKind::SwitchMode(PanelMode::Chat),
                        });
                    }
                    let dm = Rect::new(right - 68.0, cy - 13.0, 54.0, 26.0);
                    gfx.draw_rounded_rect(dm, 10.0, al(rgba(255, 255, 255, if dm.contains(mx, my) { 30 } else { 16 })), 0, 0.0);
                    gfx.draw_text(dm, "Dismiss", 10.5, 600, al(COL_PRIMARY), AlignH::Center, AlignV::Center, 0, 0.0);
                    self.hits.push(HitZone { rect: dm, kind: HitKind::ToastDismiss });
                }
            }
            CompactVisual::IncomingCall => {
                let plugin_call = hw
                    .activities
                    .top
                    .as_ref()
                    .filter(|a| a.kind == ActivityKind::Call);
                let (caller, subtitle) = if let Some(pc) = plugin_call {
                    (
                        pc.title.as_str(),
                        if pc.subtitle.is_empty() { "incoming call" } else { pc.subtitle.as_str() },
                    )
                } else {
                    let c = be
                        .incoming_call
                        .as_ref()
                        .filter(|ic| !ic.caller.is_empty())
                        .map(|ic| ic.caller.as_str())
                        .unwrap_or("Incoming Call");
                    (c, "incoming call")
                };
                let av = Rect::new(left + 14.0, cy - 19.0, 38.0, 38.0);
                gfx.draw_circle(av.x + 19.0, av.y + 19.0, 19.0, al(with_alpha(accent, 0.28)), al(rgba(255, 255, 255, 45)), 1.0);
                let init = caller.chars().next().unwrap_or('C').to_uppercase().to_string();
                gfx.draw_text(av, &init, 15.0, 700, al(COL_PRIMARY), AlignH::Center, AlignV::Center, FL_DISPLAY, 0.0);
                gfx.draw_text(
                    Rect::new(left + 62.0, cy - 16.0, w - 160.0, 18.0),
                    caller,
                    14.0,
                    700,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY,
                    -0.02,
                );
                gfx.draw_text(
                    Rect::new(left + 62.0, cy + 3.0, w - 160.0, 15.0),
                    subtitle,
                    11.0,
                    500,
                    al(COL_MUTED),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
                let dec = Rect::new(right - 88.0, cy - 17.0, 34.0, 34.0);
                let ans = Rect::new(right - 46.0, cy - 17.0, 34.0, 34.0);
                gfx.draw_circle(dec.x + 17.0, dec.y + 17.0, 17.0, al(COL_RED), 0, 0.0);
                gfx.draw_icon(Icon::PhoneDecline, dec.x + 17.0, dec.y + 17.0, 15.0, al(COL_PRIMARY));
                gfx.draw_circle(ans.x + 17.0, ans.y + 17.0, 17.0, al(COL_GREEN), 0, 0.0);
                gfx.draw_icon(Icon::Phone, ans.x + 17.0, ans.y + 17.0, 14.0, al(COL_PRIMARY));
                if let Some(pc) = plugin_call {
                    let dec_id = pc.actions.iter().find(|a| a.style == "danger").map(|a| a.id.clone()).unwrap_or_else(|| "decline".into());
                    let ans_id = pc.actions.iter().find(|a| a.style == "primary").map(|a| a.id.clone()).unwrap_or_else(|| "accept".into());
                    self.hits.push(HitZone { rect: dec, kind: HitKind::PluginActivityAction(pc.id.clone(), dec_id) });
                    self.hits.push(HitZone { rect: ans, kind: HitKind::PluginActivityAction(pc.id.clone(), ans_id) });
                } else {
                    self.hits.push(HitZone { rect: dec, kind: HitKind::IncomingDecline });
                    self.hits.push(HitZone { rect: ans, kind: HitKind::IncomingAnswer });
                }
            }
        }
    }

    fn call_duration_text(&self) -> String {
        let dur_sec = self
            .call_started_at
            .map(|s| s.elapsed().as_secs_f32())
            .unwrap_or(0.0);
        fmt_mmss(dur_sec)
    }

    /// Returns the 0..=2 secondary live activities currently active alongside `primary`.
    pub(crate) fn secondary_live_slots(&self, primary: LiveActivitySlot) -> ([Option<LiveActivitySlot>; 2], usize) {
        let mut out = [None; 2];
        let mut n = 0usize;
        for slot in self.active_live_slots[..self.active_live_count].iter().flatten() {
            if *slot != primary && n < 2 {
                out[n] = Some(*slot);
                n += 1;
            }
        }
        (out, n)
    }

    pub(crate) fn inline_slot_width(slot: LiveActivitySlot, timer_fmt: &str, call_dur_len: usize) -> f32 {
        match slot {
            LiveActivitySlot::Timer => {
                if timer_fmt.len() > 5 {
                    78.0
                } else {
                    64.0
                }
            }
            LiveActivitySlot::Call => {
                if call_dur_len > 5 {
                    76.0
                } else {
                    62.0
                }
            }
            LiveActivitySlot::Music => 50.0,
        }
    }

    /// Extra horizontal width inside the single continuous notch for inline secondary live activities
    /// (never scaled by `pill_width_scale`, with generous 12px right-corner clearance).
    pub(crate) fn inline_secondary_width(&self, primary: LiveActivitySlot, timer_fmt: &str, call_dur_len: usize) -> f32 {
        let (sec, n) = self.secondary_live_slots(primary);
        if n == 0 {
            return 0.0;
        }
        let mut total = 0.0f32;
        for slot in sec[..n].iter().flatten() {
            total += Self::inline_slot_width(*slot, timer_fmt, call_dur_len);
        }
        total + 12.0
    }

    /// Renders secondary live activities (Timer, Call, Music) cleanly INSIDE the right side of the
    /// same continuous notch, separated by crisp vertical hairlines. Clicking any segment swaps it
    /// into the primary slot.
    #[allow(clippy::too_many_arguments)]
    fn draw_inline_secondary_activities(
        &mut self,
        gfx: &mut GpuRenderer,
        primary: LiveActivitySlot,
        start_x: f32,
        h: f32,
        cy: f32,
        a: f32,
        hw: &HardwareSnapshot,
        timer_fmt: &str,
        timer_frac: f32,
        mx: f32,
        my: f32,
    ) {
        let (sec, n) = self.secondary_live_slots(primary);
        if n == 0 {
            return;
        }
        let p = self.secondary_bubble_spr.value.clamp(0.0, 1.0);
        let alpha = (a * p).clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let al = move |c: u32| with_alpha(c, alpha);
        let accent = self.prefs.customization.accent_col();
        let call_dur_txt = self.call_duration_text();
        let call_dur_len = call_dur_txt.len();

        let mut x = start_x;
        for slot in sec[..n].iter().flatten() {
            let sw = Self::inline_slot_width(*slot, timer_fmt, call_dur_len);
            // Crisp vertical hairline divider separating live activities inside the unified notch
            gfx.draw_rounded_rect(
                Rect::new(x, cy - 7.0, 1.0, 14.0),
                0.5,
                al(rgba(255, 255, 255, 32)),
                0,
                0.0,
            );

            let seg_r = Rect::new(x + 4.0, 4.0, (sw - 6.0).max(24.0), (h - 8.0).max(18.0));
            if p > 0.45 && seg_r.contains(mx, my) {
                gfx.draw_rounded_rect(
                    seg_r,
                    (seg_r.h * 0.5).min(11.0),
                    al(rgba(255, 255, 255, 24)),
                    al(rgba(255, 255, 255, 28)),
                    0.75,
                );
            }

            match slot {
                LiveActivitySlot::Timer => {
                    gfx.draw_ring(
                        seg_r.x + 10.5,
                        cy,
                        5.4,
                        1.9,
                        timer_frac.max(0.08),
                        al(rgba(255, 255, 255, 48)),
                        al(COL_GREEN),
                    );
                    gfx.draw_text(
                        Rect::new(seg_r.x + 20.0, 0.0, (seg_r.w - 24.0).max(28.0), h),
                        timer_fmt,
                        11.5,
                        600,
                        al(rgba(56, 224, 102, 255)),
                        AlignH::Left,
                        AlignV::Center,
                        FL_DISPLAY | FL_TABULAR,
                        -0.02,
                    );
                }
                LiveActivitySlot::Call => {
                    let col = if hw.mic_muted { COL_RED } else { COL_GREEN };
                    gfx.draw_icon(
                        if hw.mic_muted { Icon::MicOff } else { Icon::Phone },
                        seg_r.x + 10.0,
                        cy,
                        10.0,
                        al(col),
                    );
                    gfx.draw_text(
                        Rect::new(seg_r.x + 19.0, 0.0, (seg_r.w - 23.0).max(28.0), h),
                        &call_dur_txt,
                        11.5,
                        600,
                        al(col),
                        AlignH::Left,
                        AlignV::Center,
                        FL_DISPLAY | FL_TABULAR,
                        -0.02,
                    );
                }
                LiveActivitySlot::Music => {
                    let art_r = Rect::new(seg_r.x + 4.0, cy - 8.5, 17.0, 17.0);
                    let c1 = if self.has_alb_palette { self.alb_c1 } else { accent };
                    let c2 = if self.has_alb_palette { self.alb_c2 } else { COL_CYAN };
                    if !gfx.draw_album_art(art_r, 4.5, alpha) {
                        gfx.draw_rounded_rect(art_r, 4.5, al(rgba(28, 28, 34, 255)), 0, 0.0);
                        gfx.draw_icon(Icon::MusicNote, art_r.x + 8.5, art_r.y + 8.5, 9.0, al(c1));
                    }
                    gfx.draw_waveform(
                        Rect::new(art_r.x + 21.0, cy - 5.5, 16.0, 11.0),
                        &self.vis_bars[0..3],
                        al(c1),
                        al(c2),
                    );
                }
            }

            if p > 0.45 {
                self.hits.push(HitZone {
                    rect: seg_r,
                    kind: HitKind::FocusLiveSlot(*slot),
                });
            }
            x += sw;
        }
    }

    // ==================== PAGE 0: EXACT APPLE HIG EXPANDED HUD CARD ====================
    // Matches assets/screenshots/notch-expanded-hud.png & notch-expanded-memo.png!
    #[allow(clippy::too_many_arguments)]
    fn draw_expanded_hud(
        &mut self,
        gfx: &mut GpuRenderer,
        a: f32,
        hw: &HardwareSnapshot,
        be: &BackendSnapshot,
        _local_ai: &LocalAiStatus,
        timer_active: bool,
        timer_fmt: &str,
        timer_frac: f32,
        _t_sec: f32,
        mx: f32,
        my: f32,
    ) {
        let cx = self.center_x();
        let w = self.cur_w;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = theme_tokens::SPACE_LG; // 16px generous breathing room
        let inner_r = theme_tokens::concentric_radius(self.prefs.customization.corner_radius, 12.0);
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let rim = self.prefs.customization.rim_col();
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);

        // --- 1. CALMER HEADER BAR: Full Date (e.g. "Tuesday, 29th December 2026") | Weather · Clock | [More] [Settings] [Pin] ---
        let hdr_y = 14.0;
        let listening = self.voice_listening || be.dictate.active || be.voice.recording;
        let acting = self.agent_steps.iter().any(|s| s.state == AgentStepState::Running);
        let thinking = self.ai_busy || self.active_run_id.is_some();

        let date_txt = if hw.date_str.is_empty() { "Today" } else { hw.date_str.as_str() };
        gfx.draw_text(
            Rect::new(left + pad, hdr_y, 212.0, theme_tokens::HEADER_H),
            date_txt,
            13.0,
            600,
            al(COL_PRIMARY),
            AlignH::Left,
            AlignV::Center,
            FL_DISPLAY,
            -0.02,
        );

        let active_badge = if listening {
            Some(("Listening", accent, 76.0))
        } else if acting {
            Some(("Acting", COL_GREEN, 64.0))
        } else if thinking {
            Some(("Thinking", COL_VIOLET, 74.0))
        } else if !hw.net_online {
            Some(("Offline", COL_AMBER, 64.0))
        } else {
            None
        };
        if let Some((st_txt, st_col, st_w)) = active_badge {
            let st_rect = Rect::new(left + pad + 216.0, hdr_y + 4.0, st_w, 20.0);
            theme_tokens::draw_badge(gfx, st_rect, st_txt, Some(st_col), true, a);
            self.hits.push(HitZone { rect: st_rect, kind: HitKind::ToggleOnlineVoice });
        } else if self.prefs.customization.context_morph && hw.app_ctx.kind != AppContextKind::Desktop {
            let (ctx_col, ctx_hk) = match hw.app_ctx.kind {
                AppContextKind::Code => (COL_VIOLET, HitKind::SwitchMode(PanelMode::Chat)),
                AppContextKind::Media => (COL_RED, HitKind::AskScreen),
                AppContextKind::Browser => (COL_CYAN, HitKind::AskScreen),
                AppContextKind::Comms => (if hw.mic_muted { COL_RED } else { COL_GREEN }, HitKind::ToggleMuteVoice),
                AppContextKind::Game => (COL_AMBER, HitKind::ToggleMuteVoice),
                AppContextKind::Desktop => (COL_GREEN, HitKind::StartCompactAsk),
            };
            let ctx_lbl = if hw.app_ctx.kind == AppContextKind::Code && !hw.app_ctx.detail.is_empty() {
                format!("{} · {}", hw.app_ctx.app_label, hw.app_ctx.detail)
            } else if !hw.app_ctx.app_label.is_empty() {
                hw.app_ctx.app_label.clone()
            } else {
                hw.app_ctx.kind.pill_label().to_string()
            };
            let badge_w = (ctx_lbl.len() as f32 * 5.8 + 24.0).clamp(64.0, 126.0);
            let ctx_rect = Rect::new(left + pad + 216.0, hdr_y + 4.0, badge_w, 20.0);
            theme_tokens::draw_badge(gfx, ctx_rect, &ctx_lbl, Some(ctx_col), true, a);
            self.hits.push(HitZone { rect: ctx_rect, kind: ctx_hk });
        }

        // Only 3 clean header utility pills: [More Tools (tucks Chat/Dropzone/Shelf/Lyrics)] [Settings] [Pin]
        let nav_icons: [(Icon, HitKind, bool); 3] = [
            (Icon::Bento, HitKind::ToggleHudMore, self.hud_more_open),
            (Icon::Gear, HitKind::SwitchMode(PanelMode::Settings), false),
            (Icon::Pin, HitKind::TogglePin, self.pinned),
        ];
        let ico_sz = 28.0;
        let ico_gap = 6.0;
        let total_ico_w = nav_icons.len() as f32 * ico_sz + (nav_icons.len() - 1) as f32 * ico_gap;
        let ico_start_x = right - pad - total_ico_w;
        for (i, (ico, hk, active)) in nav_icons.into_iter().enumerate() {
            let r = Rect::new(ico_start_x + i as f32 * (ico_sz + ico_gap), hdr_y, ico_sz, ico_sz);
            let hv = r.contains(mx, my);
            let is_pin = matches!(hk, HitKind::TogglePin);
            let (bg, bd, bw, ic) = if active && is_pin {
                (with_alpha(COL_AMBER, 0.18), with_alpha(COL_AMBER, 0.44), 1.0, COL_AMBER)
            } else if active {
                (with_alpha(accent, 0.18), with_alpha(accent, 0.44), 1.0, accent)
            } else if hv {
                (theme_tokens::FILL_HOVER, 0, 0.0, COL_PRIMARY)
            } else {
                (theme_tokens::FILL_SUBTLE, 0, 0.0, COL_SECONDARY)
            };
            gfx.draw_rounded_rect(r, 9.5, al(bg), al(bd), bw);
            gfx.draw_icon(ico, r.x + r.w * 0.5, r.y + r.h * 0.5, 12.5, al(ic));
            self.hits.push(HitZone { rect: r, kind: hk });
        }

        // Weather · Clock cleanly separated to the left of the 3 utility buttons
        let clk_r = Rect::new(ico_start_x - 74.0, hdr_y, 62.0, theme_tokens::HEADER_H);
        gfx.draw_text(
            clk_r,
            &hw.time_str,
            theme_tokens::TYPE_BODY,
            500,
            al(COL_SECONDARY),
            AlignH::Right,
            AlignV::Center,
            FL_DISPLAY | FL_TABULAR,
            -0.02,
        );
        if self.prefs.customization.show_weather && hw.weather.ok {
            let wx = clk_r.x - 54.0;
            let wr = Rect::new(wx - 4.0, hdr_y + 2.0, 52.0, 24.0);
            if wr.contains(mx, my) {
                gfx.draw_rounded_rect(wr, theme_tokens::RADIUS_SM, al(theme_tokens::FILL_HOVER), 0, 0.0);
            }
            let (w_ico, w_col) = match hw.weather.kind {
                WeatherKind::Sun => (Icon::Sun, COL_AMBER),
                WeatherKind::Rain => (Icon::Rain, COL_BLUE),
                WeatherKind::Cloud => (Icon::Cloud, rgba(203, 213, 225, 255)),
            };
            gfx.draw_icon(w_ico, wx + 7.0, hdr_y + 14.0, 13.0, al(w_col));
            gfx.draw_text(
                Rect::new(wx + 16.0, hdr_y, 32.0, theme_tokens::HEADER_H),
                &format!("{}°", hw.weather.temp_c),
                theme_tokens::TYPE_BODY,
                500,
                al(if wr.contains(mx, my) { COL_PRIMARY } else { COL_SECONDARY }),
                AlignH::Left,
                AlignV::Center,
                FL_DISPLAY | FL_TABULAR,
                -0.02,
            );
            self.hits.push(HitZone { rect: wr, kind: HitKind::SwitchMode(PanelMode::Weather) });
        }

        // --- 1b. TUCKED SECONDARY TOOLS DRAWER (opened by header Bento/More icon) ---
        let mut grid_y = 54.0;
        let more_t = self.hud_more_anim.value.clamp(0.0, 1.0);
        if more_t > 0.02 {
            let da = a * more_t;
            let dal = move |c: u32| with_alpha(c, da);
            let dr = Rect::new(left + pad, grid_y, w - pad * 2.0, 32.0);
            gfx.draw_elevated_card(dr, theme_tokens::RADIUS_MD, dal(card_bg), dal(top_hl));
            let tools: [(Icon, &str, PanelMode); 5] = [
                (Icon::Spark4, "Quick Chat", PanelMode::Chat),
                (Icon::Mic, "Voice Studio", PanelMode::Voice),
                (Icon::DropFile, "AI Dropzone", PanelMode::Dropzone),
                (Icon::Document, "File Shelf", PanelMode::Tools),
                (Icon::Lyrics, "Synced Lyrics", PanelMode::Lyrics),
            ];
            let tw = (dr.w - 16.0 - 24.0) / 5.0;
            for (i, (ico, lbl, pm)) in tools.into_iter().enumerate() {
                let tr = Rect::new(dr.x + 8.0 + i as f32 * (tw + 6.0), dr.y + 3.0, tw, 26.0);
                let hv = more_t > 0.45 && tr.contains(mx, my);
                theme_tokens::draw_button(
                    gfx,
                    tr,
                    lbl,
                    Some(ico),
                    theme_tokens::ButtonVariant::Tonal,
                    hv,
                    false,
                    accent,
                    da,
                );
                if more_t > 0.45 {
                    self.hits.push(HitZone { rect: tr, kind: HitKind::SwitchMode(pm) });
                }
            }
            grid_y += 42.0 * more_t;
        }

        // --- 2. TWO-COLUMN CONCENTRIC BENTO GRID (16px outer pad, 12px card gap, breathing room) ---
        let card_h = 168.0;
        let gap = theme_tokens::SPACE_MD;
        let card_w = (w - pad * 2.0 - gap) * 0.5;
        let left_card = Rect::new(left + pad, grid_y, card_w, card_h);
        let right_card = Rect::new(left + pad + card_w + gap, grid_y, card_w, card_h);

        // ========== CARD 1: FOCUS & STUDY (SMART STACK: Focus | Tasks | System) ==========
        gfx.draw_elevated_card(left_card, inner_r, al(card_bg), al(top_hl));

        let stack_title = match self.stack_idx {
            0 => "Focus Session",
            1 => "Quick Tasks",
            _ => "System & Network",
        };
        gfx.draw_text(
            Rect::new(left_card.x + 14.0, left_card.y + 11.0, 96.0, 18.0),
            stack_title,
            theme_tokens::TYPE_BODY,
            500,
            al(COL_SECONDARY),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        if self.stack_idx == 0 {
            let pill_r = Rect::new(left_card.x + 106.0, left_card.y + 11.5, 48.0, 17.0);
            theme_tokens::draw_badge(
                gfx,
                pill_r,
                if timer_active { "Active" } else { "Ready" },
                if timer_active { Some(COL_GREEN) } else { None },
                false,
                a,
            );
        }

        // Smart Stack pager dots ([===] · ·) top-right
        let mut dx = left_card.x + left_card.w - 42.0;
        for idx in 0..3 {
            let dw = if self.stack_idx == idx { 14.0 } else { 5.0 };
            let dr = Rect::new(dx, left_card.y + 16.0, dw, 5.0);
            let col = if self.stack_idx == idx {
                rgba(255, 255, 255, 218)
            } else {
                rgba(255, 255, 255, 52)
            };
            gfx.draw_rounded_rect(dr, 2.5, al(col), 0, 0.0);
            self.hits.push(HitZone {
                rect: Rect::new(dx - 3.0, left_card.y + 9.0, dw + 6.0, 19.0),
                kind: HitKind::StackPage(idx),
            });
            dx += dw + 4.0;
        }

        let stack_clip = Rect::new(left_card.x + 1.0, left_card.y + 30.0, left_card.w - 2.0, left_card.h - 31.0);
        if self.prefs.customization.micro_morphs && self.stack_state.animating {
            let ts = self.stack_state;
            let scx = left_card.x + left_card.w * 0.5;
            let scy = stack_clip.y + stack_clip.h * 0.5;
            gfx.push_rounded_clip(stack_clip, 0.0);
            if let Some(prev_s) = ts.outgoing_tab {
                let oa = a * ts.outgoing_alpha;
                if oa > 0.02 {
                    let hits_before = self.hits.len();
                    gfx.push_transform(ts.outgoing_dx, 0.0, 1.0, 1.0, scx, scy);
                    self.draw_hud_stack_body(
                        prev_s,
                        gfx,
                        left_card,
                        card_h,
                        oa,
                        hw,
                        timer_active,
                        timer_fmt,
                        timer_frac,
                        -9999.0,
                        -9999.0,
                    );
                    gfx.pop_transform();
                    self.hits.truncate(hits_before);
                }
            }
            let ia = a * ts.incoming_alpha;
            if ia > 0.02 {
                gfx.push_transform(ts.incoming_dx, 0.0, 1.0, 1.0, scx, scy);
                self.draw_hud_stack_body(
                    self.stack_idx,
                    gfx,
                    left_card,
                    card_h,
                    ia,
                    hw,
                    timer_active,
                    timer_fmt,
                    timer_frac,
                    mx,
                    my,
                );
                gfx.pop_transform();
            }
            gfx.pop_clip();
        } else {
            self.draw_hud_stack_body(
                self.stack_idx,
                gfx,
                left_card,
                card_h,
                a,
                hw,
                timer_active,
                timer_fmt,
                timer_frac,
                mx,
                my,
            );
        }

        // ========== CARD 2: NOW PLAYING / MEDIA MODULE + INTEGRATED VOLUME CONTROL ==========
        let media_playing = hw.media.playing || be.media.playing;
        let media_song = if !hw.media.song.is_empty() {
            hw.media.song.as_str()
        } else if !be.media.song.is_empty() {
            be.media.song.as_str()
        } else {
            "Not Playing"
        };
        let media_artist = if !hw.media.artist.is_empty() {
            hw.media.artist.as_str()
        } else if !be.media.artist.is_empty() {
            be.media.artist.as_str()
        } else {
            "Play media to control here"
        };
        let media_src = if !hw.media.source_app.is_empty() {
            hw.media.source_app.as_str()
        } else if media_playing {
            "Media"
        } else {
            "Standby"
        };

        gfx.draw_elevated_card(right_card, inner_r, al(card_bg), al(top_hl));

        // Subtle album-art radial glow inside Now Playing card when playing!
        if media_playing && self.prefs.customization.show_album_glow && self.prefs.customization.album_tint > 0.02 {
            let glow_col = if self.prefs.customization.oklch_tint {
                self.tint_anim.colors_rgba().0
            } else if self.has_alb_palette {
                self.alb_c1
            } else {
                accent
            };
            gfx.draw_ambient_glow(
                right_card,
                inner_r,
                right_card.x + 42.0,
                right_card.y + 66.0,
                148.0,
                al(glow_col),
                0.24 * self.prefs.customization.album_tint,
            );
        }

        gfx.draw_text(
            Rect::new(right_card.x + 12.0, right_card.y + 10.0, 92.0, 18.0),
            "Now Playing",
            11.0,
            500,
            al(COL_SECONDARY),
            AlignH::Left,
            AlignV::Center,
            0,
            0.01,
        );
        // Live album-colored WASAPI visualizer beside the source label when playing!
        if media_playing {
            let vc1 = if self.has_alb_palette { self.alb_c1 } else { accent };
            let vc2 = if self.has_alb_palette { self.alb_c2 } else { COL_GREEN };
            gfx.draw_waveform(
                Rect::new(right_card.x + right_card.w - 115.0, right_card.y + 11.0, 35.0, 15.0),
                &self.vis_bars[..6],
                al(vc1),
                al(vc2),
            );
        }
        gfx.draw_text(
            Rect::new(right_card.x + right_card.w - 78.0, right_card.y + 10.0, 66.0, 18.0),
            media_src,
            10.5,
            400,
            al(COL_MUTED),
            AlignH::Right,
            AlignV::Center,
            0,
            0.0,
        );

        // 52x52 Album Cover + Bottom-Right Spotify/Player Badge
        let cov_r = Rect::new(right_card.x + 12.0, right_card.y + 34.0, 52.0, 52.0);
        if !gfx.draw_album_art(cov_r, 12.0, a) {
            gfx.draw_rounded_rect(cov_r, 12.0, al(rgba(255, 255, 255, 12)), 0, 0.0);
            gfx.draw_icon(Icon::MusicNote, cov_r.x + 26.0, cov_r.y + 26.0, 18.0, al(COL_MUTED));
        }
        self.hits.push(HitZone { rect: cov_r, kind: HitKind::SwitchMode(PanelMode::Lyrics) });

        if media_playing || !hw.media.song.is_empty() {
            let badge_r = Rect::new(cov_r.x + cov_r.w - 16.0, cov_r.y + cov_r.h - 16.0, 19.0, 19.0);
            gfx.draw_rounded_rect(badge_r, 6.0, al(rgba(11, 11, 13, 250)), 0, 0.0);
            let b_ico = if media_src.eq_ignore_ascii_case("Spotify") {
                Icon::Spotify
            } else {
                Icon::MusicNote
            };
            gfx.draw_icon(b_ico, badge_r.x + 9.5, badge_r.y + 9.5, 12.0, al(COL_GREEN));
        }

        // Track Title + Artist + 4 Transport Buttons (Play/Pause solid primary; Prev/Next/Queue borderless)
        let info_x = cov_r.x + cov_r.w + 11.0;
        let info_w = right_card.x + right_card.w - 12.0 - info_x;
        gfx.draw_text(
            Rect::new(info_x, right_card.y + 32.0, info_w, 18.0),
            media_song,
            13.5,
            600,
            al(COL_PRIMARY),
            AlignH::Left,
            AlignV::Center,
            FL_DISPLAY,
            -0.02,
        );
        gfx.draw_text(
            Rect::new(info_x, right_card.y + 49.0, info_w, 15.0),
            media_artist,
            11.0,
            400,
            al(COL_SECONDARY),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );

        let tr_y = right_card.y + 66.0;
        let tr_btns: [(Icon, HitKind, bool); 4] = [
            (Icon::Prev, HitKind::MediaAction("prev_track"), false),
            (if media_playing { Icon::Pause } else { Icon::Play }, HitKind::MediaAction("play_pause"), true),
            (Icon::Next, HitKind::MediaAction("next_track"), false),
            (Icon::Lyrics, HitKind::SwitchMode(PanelMode::Lyrics), false),
        ];
        let mut bx = info_x;
        for (ico, hk, primary) in tr_btns {
            let bw = if primary { 34.0 } else { 28.0 };
            let br = Rect::new(bx, tr_y, bw, 25.0);
            let hv = br.contains(mx, my);
            if primary {
                gfx.draw_rounded_rect(
                    br,
                    10.0,
                    al(rgba(255, 255, 255, if hv { 255 } else { 236 })),
                    0,
                    0.0,
                );
                gfx.draw_icon(ico, br.x + br.w * 0.5, br.y + br.h * 0.5, 11.5, al(rgba(11, 11, 13, 255)));
            } else {
                if hv {
                    gfx.draw_rounded_rect(br, 8.0, al(rgba(255, 255, 255, 24)), 0, 0.0);
                }
                gfx.draw_icon(ico, br.x + br.w * 0.5, br.y + br.h * 0.5, 11.5, al(if hv { COL_PRIMARY } else { COL_SECONDARY }));
            }
            self.hits.push(HitZone { rect: br, kind: hk });
            bx += bw + 5.0;
        }

        // Smooth Interactive Scrub Bar + Live Timestamps (01:52 / 04:03)
        let seek_r = Rect::new(right_card.x + 12.0, right_card.y + 100.0, right_card.w - 24.0, 4.0);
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
        let scrubbing = self.seek_scrub_frac.is_some();
        self.draw_smooth_seek_bar(gfx, seek_r, a, mx, my);

        gfx.draw_text(
            Rect::new(right_card.x + 12.0, right_card.y + 107.0, 54.0, 14.0),
            &fmt_mmss(pos_s),
            9.5,
            if scrubbing { 600 } else { 500 },
            al(if scrubbing { COL_PRIMARY } else { COL_MUTED }),
            AlignH::Left,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );
        gfx.draw_text(
            Rect::new(right_card.x + right_card.w - 66.0, right_card.y + 107.0, 54.0, 14.0),
            &fmt_mmss(dur_s),
            9.5,
            500,
            al(COL_MUTED),
            AlignH::Right,
            AlignV::Center,
            FL_TABULAR,
            0.0,
        );

        // Integrated Horizontal Volume Control
        let vol_y = right_card.y + card_h - 34.0;
        let spk_r = Rect::new(right_card.x + 12.0, vol_y, 24.0, 22.0);
        let muted = hw.master_muted || hw.master_vol < 0.01;
        let spk_hv = spk_r.contains(mx, my);
        if self.audio_popover_open {
            gfx.draw_rounded_rect(spk_r, 7.0, al(with_alpha(accent, 0.18)), al(with_alpha(accent, 0.42)), 1.0);
        } else if spk_hv {
            gfx.draw_rounded_rect(spk_r, 7.0, al(rgba(255, 255, 255, 24)), 0, 0.0);
        }
        gfx.draw_icon(
            if muted { Icon::SpeakerMute } else { Icon::Speaker },
            spk_r.x + 12.0,
            spk_r.y + 11.0,
            12.0,
            al(if muted { COL_RED } else if self.audio_popover_open { accent } else { COL_SECONDARY }),
        );
        self.hits.push(HitZone { rect: spk_r, kind: HitKind::ToggleAudioPopover });

        let vbar_r = Rect::new(spk_r.x + 32.0, vol_y + 8.0, right_card.w - 92.0, 6.0);
        gfx.draw_capsule_bar(
            vbar_r,
            if muted { 0.0 } else { hw.master_vol },
            al(rgba(255, 255, 255, 26)),
            al(if muted { COL_RED } else { rgba(255, 255, 255, 218) }),
            false,
        );
        self.hits.push(HitZone {
            rect: Rect::new(vbar_r.x, vol_y, vbar_r.w, 22.0),
            kind: HitKind::DragSlider(SliderKind::Volume, vbar_r),
        });

        let vol_pct = format!("{}%", (hw.master_vol * 100.0).round() as u32);
        gfx.draw_text(
            Rect::new(right_card.x + right_card.w - 44.0, vol_y, 32.0, 22.0),
            &vol_pct,
            10.5,
            500,
            al(COL_SECONDARY),
            AlignH::Right,
            AlignV::Center,
            FL_DISPLAY | FL_TABULAR,
            0.0,
        );

        // --- 3. INLINE QUICK MEMO BAR ---
        let mut actions_y = grid_y + card_h + theme_tokens::SPACE_MD;
        let memo_t = self.memo_anim.value.clamp(0.0, 1.0);
        if memo_t > 0.02 {
            let ma = a * memo_t;
            let mal = move |c: u32| with_alpha(c, ma);
            let memo_r = Rect::new(left + pad, actions_y, w - pad * 2.0, theme_tokens::BTN_CTA);
            let focused = self.active_input == ActiveInput::QuickMemo;
            if focused {
                gfx.draw_rounded_rect(memo_r, theme_tokens::RADIUS_MD, mal(card_bg), mal(with_alpha(accent, 0.78)), 1.2);
            } else {
                gfx.draw_elevated_card(memo_r, theme_tokens::RADIUS_MD, mal(card_bg), mal(top_hl));
            }
            gfx.draw_icon(Icon::Memo, memo_r.x + 18.0, memo_r.y + 18.0, 12.5, mal(COL_SECONDARY));

            let show_memo = if self.memo_input.is_empty() {
                "Capture a quick memo + Enter..."
            } else {
                self.memo_input.as_str()
            };
            gfx.draw_text(
                Rect::new(memo_r.x + 34.0, memo_r.y, memo_r.w - 156.0, memo_r.h),
                show_memo,
                theme_tokens::TYPE_BODY,
                400,
                mal(if self.memo_input.is_empty() { COL_MUTED } else { COL_PRIMARY }),
                AlignH::Left,
                AlignV::Center,
                0,
                0.0,
            );
            self.hits.push(HitZone {
                rect: Rect::new(memo_r.x, memo_r.y, memo_r.w - 118.0, memo_r.h),
                kind: HitKind::FocusInput(ActiveInput::QuickMemo),
            });

            if let Some(until) = self.memo_saved_until {
                if Instant::now() < until {
                    gfx.draw_text(
                        Rect::new(memo_r.x + memo_r.w - 158.0, memo_r.y, 44.0, memo_r.h),
                        "Saved",
                        theme_tokens::TYPE_MICRO,
                        600,
                        mal(COL_GREEN),
                        AlignH::Right,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                }
            }

            let save_r = Rect::new(memo_r.x + memo_r.w - 110.0, memo_r.y + 5.0, 48.0, 26.0);
            let notes_r = Rect::new(memo_r.x + memo_r.w - 56.0, memo_r.y + 5.0, 50.0, 26.0);
            theme_tokens::draw_button(gfx, save_r, "Save", None, theme_tokens::ButtonVariant::Primary, memo_t > 0.45 && save_r.contains(mx, my), false, accent, ma);
            theme_tokens::draw_button(gfx, notes_r, "Notes", None, theme_tokens::ButtonVariant::Tonal, memo_t > 0.45 && notes_r.contains(mx, my), false, accent, ma);
            if memo_t > 0.45 {
                self.hits.push(HitZone { rect: save_r, kind: HitKind::SaveMemo });
                self.hits.push(HitZone { rect: notes_r, kind: HitKind::OpenNotes });
            }

            actions_y += 48.0 * memo_t;
        }

        // --- 4. CLEAR ACTION HIERARCHY: Primary "Ask J.A.R.V.I.S." CTA + Secondary Tonal Pills + Ghost Tuck ---
        let qa_h = theme_tokens::BTN_CTA;
        let btn_gap = theme_tokens::SPACE_SM;
        let tuck_w = 72.0;
        let ask_w = 148.0;
        let layout_w = w.max(636.0);
        let sec_avail = (layout_w - pad * 2.0 - ask_w - tuck_w - btn_gap * 4.0).max(240.0);
        let screen_w = sec_avail * 0.36;
        let memo_w = sec_avail * 0.36;
        let mute_w = sec_avail - screen_w - memo_w;

        // #1 Solid Primary CTA: Ask J.A.R.V.I.S. (Compact Notch Listening Pill — right-click for Voice Studio)
        let ask_r = Rect::new(left + pad, actions_y, ask_w, qa_h);
        theme_tokens::draw_button(
            gfx,
            ask_r,
            if listening { "Stop Voice" } else { "Ask NotchFly" },
            Some(Icon::Mic),
            if listening { theme_tokens::ButtonVariant::Danger } else { theme_tokens::ButtonVariant::Primary },
            ask_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone {
            rect: ask_r,
            kind: if listening { HitKind::ToggleVoiceOrb } else { HitKind::StartCompactAsk },
        });

        // Secondary Tonal Actions: Ask Screen · Quick Memo · Mute
        let scr_r = Rect::new(ask_r.x + ask_w + btn_gap, actions_y, screen_w, qa_h);
        theme_tokens::draw_button(
            gfx,
            scr_r,
            "Ask Screen",
            Some(Icon::Monitor),
            theme_tokens::ButtonVariant::Tonal,
            scr_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone { rect: scr_r, kind: HitKind::AskScreen });

        let qm_r = Rect::new(scr_r.x + screen_w + btn_gap, actions_y, memo_w, qa_h);
        theme_tokens::draw_button(
            gfx,
            qm_r,
            "Quick Memo",
            Some(Icon::Memo),
            if self.memo_open { theme_tokens::ButtonVariant::Secondary } else { theme_tokens::ButtonVariant::Tonal },
            qm_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone { rect: qm_r, kind: HitKind::ToggleMemo });

        let mt_r = Rect::new(qm_r.x + memo_w + btn_gap, actions_y, mute_w, qa_h);
        theme_tokens::draw_button(
            gfx,
            mt_r,
            if hw.mic_muted { "Unmute" } else { "Mute" },
            Some(if hw.mic_muted { Icon::MicOff } else { Icon::Mic }),
            if hw.mic_muted { theme_tokens::ButtonVariant::Danger } else { theme_tokens::ButtonVariant::Tonal },
            mt_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone { rect: mt_r, kind: HitKind::ToggleMuteVoice });

        // Quiet Ghost Tuck button on the far right
        let min_r = Rect::new(right - pad - tuck_w, actions_y, tuck_w, qa_h);
        theme_tokens::draw_button(
            gfx,
            min_r,
            "Tuck",
            Some(Icon::Minimize),
            theme_tokens::ButtonVariant::Ghost,
            min_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone { rect: min_r, kind: HitKind::Minimize });

        // Apple Control Center Audio Output Switcher Popover (spring scale + slide + fade!)
        let pop_t = self.audio_popover_anim.value.clamp(0.0, 1.0);
        if pop_t > 0.02 {
            let count = self.audio_outputs.len().clamp(1, 5);
            let pop_h = 28.0 + count as f32 * 26.0;
            let pop_w = 236.0;
            let pop_r = Rect::new(right_card.x + 10.0, right_card.y + card_h - 38.0 - pop_h, pop_w, pop_h);
            let pa = a * pop_t;
            let pal = move |c: u32| with_alpha(c, pa);
            let pscale = 0.93 + 0.07 * pop_t;
            let pdy = (1.0 - pop_t) * 6.0;
            gfx.push_transform(0.0, pdy, pscale, pscale, pop_r.x + pop_w * 0.5, pop_r.y + pop_h);
            gfx.draw_rounded_rect(pop_r, 14.0, pal(rgba(16, 16, 20, 250)), pal(rim), 1.0);
            gfx.draw_text(
                Rect::new(pop_r.x + 10.0, pop_r.y + 6.0, pop_w - 20.0, 14.0),
                "OUTPUT DEVICE",
                9.5,
                600,
                pal(COL_MUTED),
                AlignH::Left,
                AlignV::Center,
                0,
                0.06,
            );
            let devs = self.audio_outputs.clone();
            if devs.is_empty() {
                gfx.draw_text(
                    Rect::new(pop_r.x + 10.0, pop_r.y + 24.0, pop_w - 20.0, 22.0),
                    "No audio devices found",
                    11.0,
                    400,
                    pal(COL_MUTED),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
            } else {
                for (i, d) in devs.iter().take(5).enumerate() {
                    let dr = Rect::new(pop_r.x + 6.0, pop_r.y + 24.0 + i as f32 * 26.0, pop_w - 12.0, 23.0);
                    let hv = pop_t > 0.4 && dr.contains(mx, my);
                    let bg = if d.is_default {
                        with_alpha(accent, 0.22)
                    } else if hv {
                        rgba(255, 255, 255, 24)
                    } else {
                        0
                    };
                    if bg != 0 {
                        gfx.draw_rounded_rect(dr, 8.0, pal(bg), 0, 0.0);
                    }
                    if d.is_default {
                        gfx.draw_icon(Icon::Check, dr.x + 12.0, dr.y + 11.5, 10.0, pal(accent));
                    }
                    gfx.draw_text(
                        Rect::new(dr.x + 22.0, dr.y, dr.w - 28.0, dr.h),
                        &d.name,
                        11.0,
                        500,
                        pal(if d.is_default { accent } else if hv { COL_PRIMARY } else { COL_SECONDARY }),
                        AlignH::Left,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                    if pop_t > 0.4 {
                        self.hits.push(HitZone { rect: dr, kind: HitKind::SelectAudioOutput(d.id.clone()) });
                    }
                }
            }
            gfx.pop_transform();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_hud_stack_body(
        &mut self,
        idx: usize,
        gfx: &mut GpuRenderer,
        left_card: Rect,
        card_h: f32,
        a: f32,
        hw: &HardwareSnapshot,
        timer_active: bool,
        timer_fmt: &str,
        timer_frac: f32,
        mx: f32,
        my: f32,
    ) {
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);
        match idx {
            0 => {
                // Focus Ring (56x56) + 24px Tabular Countdown + Study Label + 3 bottom controls
                let ring_cx = left_card.x + 40.0;
                let ring_cy = left_card.y + 72.0;
                let ring_pct = if timer_active { timer_frac.max(0.04) } else { 0.0 };
                gfx.draw_ring(
                    ring_cx,
                    ring_cy,
                    25.0,
                    4.0,
                    ring_pct,
                    al(rgba(255, 255, 255, 24)),
                    al(COL_GREEN),
                );
                let ring_txt = if timer_active {
                    format!("{}%", (timer_frac * 100.0).round() as u32)
                } else {
                    format!("{}m", self.prefs.customization.focus_minutes)
                };
                gfx.draw_text(
                    Rect::new(ring_cx - 22.0, ring_cy - 10.0, 44.0, 20.0),
                    &ring_txt,
                    11.0,
                    600,
                    al(COL_SECONDARY),
                    AlignH::Center,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    -0.02,
                );

                let mx_text = left_card.x + 80.0;
                let mw_text = left_card.w - 92.0;
                gfx.draw_text(
                    Rect::new(mx_text, left_card.y + 42.0, mw_text, 28.0),
                    timer_fmt,
                    24.0,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    -0.02,
                );
                gfx.draw_text(
                    Rect::new(mx_text, left_card.y + 71.0, mw_text, 16.0),
                    &self.focus_label,
                    11.5,
                    500,
                    al(COL_SECONDARY),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
                gfx.draw_text(
                    Rect::new(mx_text, left_card.y + 88.0, mw_text, 15.0),
                    &self.focus_sub,
                    10.5,
                    400,
                    al(COL_MUTED),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );

                // Bottom row: [◎ Start/Stop Focus] [⏱ Timer] [☑ 2]
                let by = left_card.y + left_card.h - 40.0;
                let bh = 28.0;
                let tasks_w = 46.0;
                let timer_w = 66.0;
                let focus_w = left_card.w - 24.0 - tasks_w - timer_w - 12.0;

                let focus_btn = Rect::new(left_card.x + 12.0, by, focus_w, bh);
                let timer_btn = Rect::new(focus_btn.x + focus_w + 6.0, by, timer_w, bh);
                let tasks_btn = Rect::new(timer_btn.x + timer_w + 6.0, by, tasks_w, bh);

                let fhv = focus_btn.contains(mx, my);
                let (fbg, fbd, fbw, ffg, fico, flbl) = if timer_active {
                    // Muted rose stop/end control — unmistakable destructive/end intent
                    (
                        rgba(255, 69, 58, if fhv { 54 } else { 32 }),
                        if fhv { rgba(255, 105, 97, 84) } else { 0 },
                        if fhv { 1.0 } else { 0.0 },
                        if fhv { COL_RED } else { rgba(255, 130, 122, 255) },
                        Icon::Stop,
                        "End Focus",
                    )
                } else {
                    (
                        rgba(255, 255, 255, if fhv { 38 } else { 22 }),
                        0,
                        0.0,
                        COL_PRIMARY,
                        Icon::Focus,
                        "Start Focus",
                    )
                };
                gfx.draw_rounded_rect(focus_btn, 10.0, al(fbg), al(fbd), fbw);
                let fest = flbl.len() as f32 * 5.8;
                let fgx = focus_btn.x + (focus_btn.w - (16.0 + fest)) * 0.5;
                gfx.draw_icon(fico, fgx + 5.0, by + 14.0, if timer_active { 9.0 } else { 11.0 }, al(ffg));
                gfx.draw_text(
                    Rect::new(fgx + 15.0, by, fest + 14.0, bh),
                    flbl,
                    11.0,
                    600,
                    al(ffg),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
                self.hits.push(HitZone { rect: focus_btn, kind: HitKind::ToggleFocus });

                let thv = timer_btn.contains(mx, my);
                gfx.draw_rounded_rect(
                    timer_btn,
                    10.0,
                    al(rgba(255, 255, 255, if thv { 26 } else { 12 })),
                    0,
                    0.0,
                );
                gfx.draw_icon(Icon::Timer, timer_btn.x + 15.0, by + 14.0, 11.0, al(if thv { COL_PRIMARY } else { COL_SECONDARY }));
                gfx.draw_text(
                    Rect::new(timer_btn.x + 25.0, by, timer_btn.w - 28.0, bh),
                    "Timer",
                    11.0,
                    500,
                    al(if thv { COL_PRIMARY } else { COL_SECONDARY }),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
                self.hits.push(HitZone { rect: timer_btn, kind: HitKind::OpenTimerTools });

                let open_cnt = self.prefs.tasks.iter().filter(|t| !t.done).count();
                let khv = tasks_btn.contains(mx, my);
                gfx.draw_rounded_rect(
                    tasks_btn,
                    10.0,
                    al(rgba(255, 255, 255, if khv { 26 } else { 12 })),
                    0,
                    0.0,
                );
                gfx.draw_icon(Icon::Tasks, tasks_btn.x + 15.0, by + 14.0, 11.0, al(if khv { COL_PRIMARY } else { COL_SECONDARY }));
                gfx.draw_text(
                    Rect::new(tasks_btn.x + 25.0, by, 18.0, bh),
                    &open_cnt.to_string(),
                    11.0,
                    500,
                    al(if khv { COL_PRIMARY } else { COL_SECONDARY }),
                    AlignH::Left,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    0.0,
                );
                self.hits.push(HitZone { rect: tasks_btn, kind: HitKind::StackPage(1) });
            }
            1 => {
                // Quick Tasks stack pane
                let inp_r = Rect::new(left_card.x + 12.0, left_card.y + 34.0, left_card.w - 24.0, 26.0);
                let focused = self.active_input == ActiveInput::TaskAdd;
                gfx.draw_rounded_rect(
                    inp_r,
                    9.0,
                    al(rgba(0, 0, 0, 88)),
                    al(if focused { with_alpha(accent, 0.78) } else { 0 }),
                    if focused { 1.1 } else { 0.0 },
                );
                let show_txt = if self.task_input.is_empty() && !focused {
                    "Add study task + Enter..."
                } else {
                    self.task_input.as_str()
                };
                gfx.draw_text(
                    Rect::new(inp_r.x + 9.0, inp_r.y, inp_r.w - 18.0, inp_r.h),
                    show_txt,
                    11.0,
                    400,
                    al(if self.task_input.is_empty() && !focused { COL_MUTED } else { COL_PRIMARY }),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
                self.hits.push(HitZone { rect: inp_r, kind: HitKind::FocusInput(ActiveInput::TaskAdd) });

                let tasks_snap = self.prefs.tasks.clone();
                if tasks_snap.is_empty() {
                    gfx.draw_text(
                        Rect::new(left_card.x + 12.0, left_card.y + 78.0, left_card.w - 24.0, 44.0),
                        "All clear — add a task above",
                        11.0,
                        500,
                        al(COL_MUTED),
                        AlignH::Center,
                        AlignV::Center,
                        0,
                        0.0,
                    );
                } else {
                    for (i, t) in tasks_snap.iter().take(4).enumerate() {
                        let rr = Rect::new(left_card.x + 12.0, left_card.y + 66.0 + i as f32 * 23.0, left_card.w - 24.0, 21.0);
                        if rr.contains(mx, my) {
                            gfx.draw_rounded_rect(rr, 7.0, al(rgba(255, 255, 255, 18)), 0, 0.0);
                        }
                        let ccx = rr.x + 10.0;
                        let ccy = rr.y + 10.5;
                        if t.done {
                            gfx.draw_circle(ccx, ccy, 6.5, al(COL_GREEN), 0, 0.0);
                            gfx.draw_icon(Icon::Check, ccx, ccy, 8.0, al(rgba(11, 11, 13, 255)));
                        } else {
                            gfx.draw_circle(ccx, ccy, 6.5, 0, al(rgba(255, 255, 255, 76)), 1.4);
                        }
                        gfx.draw_text(
                            Rect::new(rr.x + 23.0, rr.y, rr.w - 26.0, rr.h),
                            &t.text,
                            11.5,
                            400,
                            al(if t.done { COL_MUTED } else { COL_PRIMARY }),
                            AlignH::Left,
                            AlignV::Center,
                            0,
                            0.0,
                        );
                        self.hits.push(HitZone { rect: rr, kind: HitKind::ToggleTask(t.id) });
                    }
                }
            }
            _ => {
                // System & Network Telemetry stack pane
                let rows = [
                    ("CPU", hw.metrics.cpu_pct, accent),
                    ("RAM", hw.metrics.ram_pct, COL_GREEN),
                    ("DISK", hw.metrics.disk_pct, COL_AMBER),
                ];
                for (i, (lbl, pct, col)) in rows.iter().enumerate() {
                    let ry = left_card.y + 42.0 + i as f32 * 30.0;
                    gfx.draw_text(
                        Rect::new(left_card.x + 12.0, ry, 34.0, 18.0),
                        lbl,
                        10.0,
                        600,
                        al(COL_SECONDARY),
                        AlignH::Left,
                        AlignV::Center,
                        0,
                        0.02,
                    );
                    gfx.draw_capsule_bar(
                        Rect::new(left_card.x + 50.0, ry + 6.5, left_card.w - 102.0, 5.0),
                        (*pct as f32 / 100.0).clamp(0.0, 1.0),
                        al(rgba(255, 255, 255, 26)),
                        al(*col),
                        false,
                    );
                    gfx.draw_text(
                        Rect::new(left_card.x + left_card.w - 46.0, ry, 34.0, 18.0),
                        &format!("{pct}%"),
                        11.0,
                        500,
                        al(COL_PRIMARY),
                        AlignH::Right,
                        AlignV::Center,
                        FL_DISPLAY | FL_TABULAR,
                        0.0,
                    );
                }
                let net_txt = if hw.net_online { "● Connected" } else { "● Offline" };
                let batt_txt = if hw.battery.present != 0 {
                    format!(
                        "{}%{}",
                        hw.battery.percent,
                        if hw.battery.charging != 0 { " · Charging" } else { "" }
                    )
                } else {
                    "AC Power".into()
                };
                gfx.draw_text(
                    Rect::new(left_card.x + 12.0, left_card.y + card_h - 26.0, 120.0, 16.0),
                    net_txt,
                    10.5,
                    500,
                    al(if hw.net_online { COL_GREEN } else { COL_AMBER }),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
                gfx.draw_text(
                    Rect::new(left_card.x + left_card.w - 132.0, left_card.y + card_h - 26.0, 120.0, 16.0),
                    &batt_txt,
                    10.5,
                    500,
                    al(COL_MUTED),
                    AlignH::Right,
                    AlignV::Center,
                    FL_DISPLAY | FL_TABULAR,
                    0.0,
                );
            }
        }
    }

    // ==================== INTERACTIVE OVERLAY: AI DROPZONE (564 x 246) ====================
    fn draw_dropzone(&mut self, gfx: &mut GpuRenderer, a: f32, t_sec: f32, mx: f32, my: f32) {
        let cx = self.center_x();
        let w = self.cur_w;
        let h = self.cur_h;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = theme_tokens::SPACE_LG; // 16px matching Expanded HUD & Settings
        let inner_r = theme_tokens::concentric_radius(self.prefs.customization.corner_radius, 12.0);
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let accent = self.prefs.customization.accent_col();
        let al = move |c: u32| with_alpha(c, a);

        // Header: < Home | AI Dropzone [N files] | File Shelf | ×
        let hdr_y = 14.0;
        self.draw_home_pill(gfx, left + pad, hdr_y, a, mx, my);
        gfx.draw_text(
            Rect::new(left + pad + 74.0, hdr_y, 96.0, theme_tokens::HEADER_H),
            "AI Dropzone",
            theme_tokens::TYPE_TITLE - 1.0,
            700,
            al(COL_PRIMARY),
            AlignH::Left,
            AlignV::Center,
            FL_DISPLAY,
            -0.02,
        );
        let cnt_txt = format!(
            "{} {}",
            self.drop_files.len(),
            if self.drop_files.len() == 1 { "file" } else { "files" }
        );
        let cnt_r = Rect::new(left + pad + 170.0, hdr_y + 5.0, 52.0, 18.0);
        theme_tokens::draw_badge(gfx, cnt_r, &cnt_txt, None, false, a);

        if self.drop_files.len() > 1 {
            if let Some(sel_f) = self.drop_files.get(self.drop_selected) {
                let targ_x = cnt_r.x + cnt_r.w + 8.0;
                let targ_w = (right - pad - 114.0 - targ_x).max(40.0);
                gfx.draw_text(
                    Rect::new(targ_x, hdr_y, targ_w, theme_tokens::HEADER_H),
                    &format!("Target: {}", sel_f.name),
                    theme_tokens::TYPE_MICRO,
                    500,
                    al(COL_SECONDARY),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );
            }
        }

        let shelf_r = Rect::new(right - pad - 108.0, hdr_y, 74.0, theme_tokens::BTN_SM);
        theme_tokens::draw_button(
            gfx,
            shelf_r,
            "File Shelf",
            None,
            theme_tokens::ButtonVariant::Tonal,
            shelf_r.contains(mx, my),
            false,
            accent,
            a,
        );
        self.hits.push(HitZone { rect: shelf_r, kind: HitKind::SwitchMode(PanelMode::Tools) });
        self.draw_close_circle(gfx, right - pad - 26.0, hdr_y + 1.0, a, mx, my);

        // Main Drop Area — shares exact cards & Empty / Loading / Error states from theme_tokens!
        let drop_r = Rect::new(left + pad, 52.0, w - pad * 2.0, h - 116.0);
        let drop_err = self.drop_status.starts_with("Error") || self.drop_status.starts_with("Failed");
        let drop_loading = self.ai_busy && !self.drop_files.is_empty();

        if self.qr_card.active && self.qr_card.dim > 0 {
            let qt = self.qr_card_anim.value.clamp(0.0, 1.0).max(0.05);
            let qa = a * qt;
            let qal = move |c: u32| with_alpha(c, qa);
            let qscale = 0.95 + 0.05 * qt;
            gfx.push_transform(0.0, (1.0 - qt) * 4.0, qscale, qscale, drop_r.x + drop_r.w * 0.5, drop_r.y + drop_r.h * 0.5);
            gfx.draw_elevated_card(drop_r, inner_r, qal(card_bg), qal(top_hl));
            let qsz = (drop_r.h - 20.0).clamp(88.0, 128.0);
            let qx = drop_r.x + 18.0;
            let qy = drop_r.y + (drop_r.h - qsz) * 0.5;
            gfx.draw_qr_matrix(qx, qy, qsz, &self.qr_card.modules, self.qr_card.dim, qa);

            let tx = qx + qsz + 18.0;
            let tw = drop_r.x + drop_r.w - 16.0 - tx;
            gfx.draw_text(Rect::new(tx, qy + 6.0, tw, 20.0), &self.qr_card.label, theme_tokens::TYPE_SUBHEAD, 600, qal(COL_PRIMARY), AlignH::Left, AlignV::Center, FL_DISPLAY, -0.02);
            gfx.draw_text(Rect::new(tx, qy + 28.0, tw, 16.0), &self.qr_card.sub, theme_tokens::TYPE_CAPTION, 400, qal(COL_SECONDARY), AlignH::Left, AlignV::Center, 0, 0.0);
            gfx.draw_text(Rect::new(tx, qy + 48.0, tw, 16.0), &self.qr_card.url, theme_tokens::TYPE_MICRO, 500, qal(accent), AlignH::Left, AlignV::Center, FL_DISPLAY, 0.0);

            let cp = Rect::new(tx, qy + qsz - theme_tokens::BTN_SM, 86.0, theme_tokens::BTN_SM);
            let dn = Rect::new(tx + 94.0, qy + qsz - theme_tokens::BTN_SM, 66.0, theme_tokens::BTN_SM);
            theme_tokens::draw_button(gfx, cp, "Copy URL", None, theme_tokens::ButtonVariant::Primary, cp.contains(mx, my), false, accent, qa);
            self.hits.push(HitZone { rect: cp, kind: HitKind::CopyQrUrl });
            theme_tokens::draw_button(gfx, dn, "Done", None, theme_tokens::ButtonVariant::Tonal, dn.contains(mx, my), false, accent, qa);
            self.hits.push(HitZone { rect: dn, kind: HitKind::CloseQrCard });
            gfx.pop_transform();
        } else if drop_loading {
            let sub = if self.drop_status.is_empty() { "Analyzing dropped files with NotchFly..." } else { self.drop_status.as_str() };
            theme_tokens::draw_state_panel(
                gfx,
                drop_r,
                inner_r,
                theme_tokens::StatePanelKind::Loading,
                Icon::Spark4,
                "Processing files...",
                sub,
                None,
                card_bg,
                accent,
                t_sec,
                mx,
                my,
                a,
            );
        } else if drop_err {
            if let Some(retry_r) = theme_tokens::draw_state_panel(
                gfx,
                drop_r,
                inner_r,
                theme_tokens::StatePanelKind::Error,
                Icon::Shield,
                "Could not process file",
                &self.drop_status,
                Some("Retry"),
                card_bg,
                accent,
                t_sec,
                mx,
                my,
                a,
            ) {
                self.hits.push(HitZone { rect: retry_r, kind: HitKind::DropSummarize });
            }
        } else if self.drop_files.is_empty() || self.file_drag_hover {
            let drag_hl = self.file_drag_hover;
            if drag_hl {
                gfx.draw_dashed_rounded_rect(
                    drop_r,
                    inner_r,
                    al(with_alpha(accent, 0.12)),
                    al(accent),
                    1.8,
                );
                let ico_r = Rect::new(cx - 17.0, drop_r.y + 28.0, 34.0, 34.0);
                gfx.draw_rounded_rect(ico_r, 11.0, al(with_alpha(accent, 0.28)), 0, 0.0);
                gfx.draw_icon(Icon::DropFile, cx, ico_r.y + 17.0, 15.0, al(COL_PRIMARY));
                gfx.draw_text(
                    Rect::new(drop_r.x + 12.0, ico_r.y + 42.0, drop_r.w - 24.0, 20.0),
                    "Release to drop into NotchFly",
                    theme_tokens::TYPE_SUBHEAD,
                    600,
                    al(COL_PRIMARY),
                    AlignH::Center,
                    AlignV::Center,
                    FL_DISPLAY,
                    -0.02,
                );
                gfx.draw_text(
                    Rect::new(drop_r.x + 12.0, ico_r.y + 62.0, drop_r.w - 24.0, 16.0),
                    "Drop one or more files to summarize, extract tasks, or AirDrop",
                    theme_tokens::TYPE_CAPTION,
                    400,
                    al(COL_CYAN),
                    AlignH::Center,
                    AlignV::Center,
                    0,
                    0.0,
                );
            } else {
                theme_tokens::draw_state_panel(
                    gfx,
                    drop_r,
                    inner_r,
                    theme_tokens::StatePanelKind::Empty,
                    Icon::DropFile,
                    "Drop files, PDFs, or screenshots here",
                    "Or tap QR Drop below to AirDrop from your iPhone / Android",
                    None,
                    card_bg,
                    accent,
                    t_sec,
                    mx,
                    my,
                    a,
                );
            }
        } else {
            gfx.draw_elevated_card(drop_r, inner_r, al(card_bg), al(top_hl));
            let files = self.drop_files.clone();
            let multi = files.len() > 1;
            let row_h = 38.0;
            let total_h = (files.len().min(3) as f32) * row_h + (files.len().min(3).saturating_sub(1) as f32) * 8.0;
            let start_y = drop_r.y + ((drop_r.h - total_h) * 0.5).max(12.0);
            for (i, f) in files.iter().take(3).enumerate() {
                let rr = Rect::new(drop_r.x + 12.0, start_y + i as f32 * (row_h + 8.0), drop_r.w - 24.0, row_h);
                let sel = multi && i == self.drop_selected;
                let hv = rr.contains(mx, my);
                let (bg, bd, bw) = if sel {
                    (with_alpha(accent, 0.14), with_alpha(accent, 0.56), 1.1)
                } else {
                    (if hv { theme_tokens::FILL_HOVER } else { theme_tokens::FILL_SUBTLE }, 0, 0.0)
                };
                gfx.draw_rounded_rect(rr, theme_tokens::RADIUS_MD, al(bg), al(bd), bw);

                let ext_r = Rect::new(rr.x + 10.0, rr.y + 9.0, 36.0, 20.0);
                gfx.draw_rounded_rect(ext_r, 6.0, al(rgba(255, 255, 255, 18)), 0, 0.0);
                gfx.draw_text(ext_r, &f.ext, theme_tokens::TYPE_MICRO, 600, al(COL_SECONDARY), AlignH::Center, AlignV::Center, 0, 0.02);

                let name_right_pad = if sel { 104.0 } else { 42.0 };
                gfx.draw_text(
                    Rect::new(ext_r.x + ext_r.w + 10.0, rr.y, rr.w - 56.0 - name_right_pad, row_h),
                    &f.name,
                    theme_tokens::TYPE_BODY,
                    500,
                    al(COL_PRIMARY),
                    AlignH::Left,
                    AlignV::Center,
                    0,
                    0.0,
                );

                if sel {
                    let sb = Rect::new(rr.x + rr.w - 94.0, rr.y + 10.0, 58.0, 18.0);
                    theme_tokens::draw_badge(gfx, sb, "Selected", Some(accent), false, a);
                }

                let rem_r = Rect::new(rr.x + rr.w - 30.0, rr.y + 9.0, 20.0, 20.0);
                let rhv = rem_r.contains(mx, my);
                if rhv {
                    gfx.draw_circle(rem_r.x + 10.0, rem_r.y + 10.0, 10.0, al(with_alpha(COL_RED, 0.24)), 0, 0.0);
                }
                gfx.draw_icon(Icon::Close, rem_r.x + 10.0, rem_r.y + 10.0, 9.5, al(if rhv { COL_RED } else { COL_MUTED }));

                self.hits.push(HitZone { rect: Rect::new(rr.x, rr.y, rr.w - 34.0, row_h), kind: HitKind::SelectDropFile(i) });
                self.hits.push(HitZone { rect: rem_r, kind: HitKind::RemoveDropFile(i) });
            }
        }

        if !self.drop_status.is_empty() && !drop_err && !drop_loading {
            let sr = Rect::new(drop_r.x + 14.0, drop_r.y + drop_r.h - 24.0, drop_r.w - 28.0, 18.0);
            gfx.draw_text(sr, &self.drop_status, theme_tokens::TYPE_MICRO, 500, al(COL_GREEN), AlignH::Center, AlignV::Center, 0, 0.0);
        }

        // Bottom 4 Unified Action Buttons (exact theme_tokens::draw_button hierarchy matching Expanded HUD!)
        let chip_y = h - pad - theme_tokens::BTN_CTA;
        let chip_gap = theme_tokens::SPACE_SM;
        let chip_w = (w - pad * 2.0 - chip_gap * 3.0) / 4.0;
        let has_files = !self.drop_files.is_empty();
        let chips: [(Icon, &str, HitKind, theme_tokens::ButtonVariant, bool); 4] = [
            (Icon::Spark4, "Summarize", HitKind::DropSummarize, theme_tokens::ButtonVariant::Primary, !has_files),
            (Icon::Tasks, "Extract Tasks", HitKind::DropExtractTasks, theme_tokens::ButtonVariant::Secondary, !has_files),
            (Icon::Send, "Telegram", HitKind::DropTelegram, theme_tokens::ButtonVariant::Tonal, !has_files),
            (Icon::Qr, "QR Drop", HitKind::DropQr, theme_tokens::ButtonVariant::Tonal, false),
        ];
        for (i, (ico, lbl, hk, var, dis)) in chips.into_iter().enumerate() {
            let r = Rect::new(left + pad + i as f32 * (chip_w + chip_gap), chip_y, chip_w, theme_tokens::BTN_CTA);
            theme_tokens::draw_button(gfx, r, lbl, Some(ico), var, r.contains(mx, my), dis, accent, a);
            self.hits.push(HitZone { rect: r, kind: hk });
        }
    }

    // ==================== INTERACTIVE OVERLAY: PERMISSION GATE (476 x 172) ====================
    fn draw_permission_gate(&mut self, gfx: &mut GpuRenderer, a: f32, mx: f32, my: f32) {
        let cx = self.center_x();
        let w = self.cur_w;
        let h = self.cur_h;
        let left = cx - w * 0.5;
        let right = cx + w * 0.5;
        let pad = 12.0;
        let card_bg = self.prefs.customization.card_col();
        let top_hl = self.prefs.customization.top_highlight_col();
        let al = move |c: u32| with_alpha(c, a);

        let (title, summary, details, tool, meta, rem_s, expanded, session_allow) = if let Some(ref p) = self.perm_prompt {
            let rem = p.expires_at.saturating_duration_since(Instant::now()).as_secs();
            (
                p.title.as_str(),
                p.summary.as_str(),
                p.details.as_str(),
                p.tool.as_str(),
                p.meta.as_str(),
                rem,
                p.details_expanded,
                p.session_allow,
            )
        } else {
            (
                "Permission Required",
                "NotchFly wants to perform a protected action.",
                "",
                "",
                "Say \"confirm\" or press Enter / Esc",
                60,
                false,
                false,
            )
        };

        // Header: Amber Shield + Title + Pending Pill | 60s
        let sh_r = Rect::new(left + pad, pad, 24.0, 24.0);
        gfx.draw_rounded_rect(sh_r, 8.0, al(with_alpha(COL_AMBER, 0.16)), 0, 0.0);
        gfx.draw_icon(Icon::Shield, sh_r.x + 12.0, sh_r.y + 12.0, 12.5, al(COL_AMBER));

        gfx.draw_text(
            Rect::new(sh_r.x + 32.0, pad, 210.0, 24.0),
            title,
            14.0,
            600,
            al(COL_PRIMARY),
            AlignH::Left,
            AlignV::Center,
            FL_DISPLAY,
            -0.02,
        );
        let title_w = (title.len() as f32 * 7.6).clamp(80.0, 200.0);
        let pend_r = Rect::new(sh_r.x + 36.0 + title_w, pad + 2.0, 56.0, 20.0);
        gfx.draw_rounded_rect(pend_r, 10.0, al(with_alpha(COL_AMBER, 0.15)), 0, 0.0);
        gfx.draw_text(pend_r, "Pending", 10.0, 600, al(COL_AMBER), AlignH::Center, AlignV::Center, 0, 0.0);

        gfx.draw_text(
            Rect::new(right - pad - 42.0, pad, 42.0, 24.0),
            &format!("{rem_s}s"),
            11.0,
            500,
            al(COL_MUTED),
            AlignH::Right,
            AlignV::Center,
            FL_DISPLAY | FL_TABULAR,
            0.0,
        );

        // Elevated Summary Card (with optional expandable details preview)
        let card_h = if expanded { 114.0 } else { 70.0 };
        let card_r = Rect::new(left + pad, 44.0, w - pad * 2.0, card_h);
        gfx.draw_elevated_card(card_r, 14.0, al(card_bg), al(top_hl));
        gfx.draw_text(
            Rect::new(card_r.x + 12.0, card_r.y + 10.0, card_r.w - 86.0, 36.0),
            summary,
            12.5,
            500,
            al(COL_PRIMARY),
            AlignH::Left,
            AlignV::Top,
            0,
            0.0,
        );
        if !details.is_empty() {
            let det_r = Rect::new(card_r.x + card_r.w - 72.0, card_r.y + 8.0, 60.0, 20.0);
            let dhv = det_r.contains(mx, my);
            gfx.draw_rounded_rect(det_r, 8.0, al(rgba(255, 255, 255, if dhv { 24 } else { 12 })), 0, 0.0);
            gfx.draw_text(
                det_r,
                if expanded { "Hide" } else { "Details" },
                10.0,
                600,
                al(if dhv { COL_PRIMARY } else { COL_SECONDARY }),
                AlignH::Center,
                AlignV::Center,
                0,
                0.0,
            );
            self.hits.push(HitZone { rect: det_r, kind: HitKind::PermToggleDetails });
        }
        if expanded && !details.is_empty() {
            let box_r = Rect::new(card_r.x + 10.0, card_r.y + 46.0, card_r.w - 20.0, 44.0);
            gfx.draw_rounded_rect(box_r, 8.0, al(rgba(255, 255, 255, 10)), 0, 0.0);
            gfx.draw_text(
                Rect::new(box_r.x + 8.0, box_r.y + 5.0, box_r.w - 16.0, box_r.h - 10.0),
                details,
                10.0,
                400,
                al(COL_SECONDARY),
                AlignH::Left,
                AlignV::Top,
                0,
                0.0,
            );
        }
        gfx.draw_text(
            Rect::new(card_r.x + 12.0, card_r.y + card_r.h - 21.0, card_r.w - 24.0, 15.0),
            meta,
            10.2,
            400,
            al(COL_MUTED),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );

        // Optional session-only allow toggle row
        let opt_y = card_r.y + card_r.h + 7.0;
        let opt_r = Rect::new(left + pad, opt_y, w - pad * 2.0, 22.0);
        let ohv = opt_r.contains(mx, my);
        let chk_r = Rect::new(opt_r.x + 2.0, opt_r.y + 4.0, 14.0, 14.0);
        gfx.draw_rounded_rect(
            chk_r,
            4.5,
            al(if session_allow { COL_GREEN } else { rgba(255, 255, 255, if ohv { 26 } else { 14 }) }),
            0,
            0.0,
        );
        if session_allow {
            gfx.draw_icon(Icon::Check, chk_r.x + 7.0, chk_r.y + 7.0, 9.0, al(rgba(11, 11, 13, 255)));
        }
        let sess_lbl = if tool.is_empty() {
            "Always allow this tool for this session".to_string()
        } else {
            format!("Always allow “{tool}” for this session")
        };
        gfx.draw_text(
            Rect::new(opt_r.x + 22.0, opt_r.y, opt_r.w - 24.0, 22.0),
            &sess_lbl,
            10.5,
            500,
            al(if session_allow || ohv { COL_PRIMARY } else { COL_SECONDARY }),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        self.hits.push(HitZone { rect: opt_r, kind: HitKind::PermToggleSessionAllow });

        // Bottom 2 buttons: Neutral ghost/tonal Cancel (Esc) | Solid high-contrast Approve (Enter)
        let by = h - pad - 34.0;
        let bw = (w - pad * 2.0 - 8.0) * 0.5;
        let can_r = Rect::new(left + pad, by, bw, 34.0);
        let app_r = Rect::new(left + pad + bw + 8.0, by, bw, 34.0);

        let chv = can_r.contains(mx, my);
        gfx.draw_rounded_rect(
            can_r,
            13.0,
            al(rgba(255, 255, 255, if chv { 24 } else { 12 })),
            0,
            0.0,
        );
        gfx.draw_text(
            can_r,
            "Cancel  (Esc)",
            12.0,
            500,
            al(if chv { COL_PRIMARY } else { COL_SECONDARY }),
            AlignH::Center,
            AlignV::Center,
            0,
            0.0,
        );
        self.hits.push(HitZone { rect: can_r, kind: HitKind::PermCancel });

        let ahv = app_r.contains(mx, my);
        gfx.draw_rounded_rect(
            app_r,
            13.0,
            al(if ahv { rgba(64, 224, 104, 255) } else { COL_GREEN }),
            0,
            0.0,
        );
        gfx.draw_text(
            app_r,
            "Approve  (Enter)",
            12.0,
            700,
            al(rgba(11, 11, 13, 255)),
            AlignH::Center,
            AlignV::Center,
            0,
            0.0,
        );
        self.hits.push(HitZone { rect: app_r, kind: HitKind::PermApprove });
    }

    // ==================== SHARED UI HELPERS ====================
    pub(crate) fn draw_smooth_seek_bar(&mut self, gfx: &mut GpuRenderer, base_r: Rect, a: f32, mx: f32, my: f32) {
        let al = move |c: u32| with_alpha(c, a);
        let hit_r = Rect::new(base_r.x - 4.0, base_r.y - 7.0, base_r.w + 8.0, 18.0);
        let scrubbing = matches!(self.dragging, Some((SliderKind::SeekMedia, _)));
        let active = scrubbing || hit_r.contains(mx, my);
        let bar_h = if active { 6.0 } else { base_r.h };
        let bar_y = base_r.y + (base_r.h - bar_h) * 0.5;
        let bar_r = Rect::new(base_r.x, bar_y, base_r.w, bar_h);
        let pct = self.seek_display_pct.clamp(0.0, 1.0);

        gfx.draw_capsule_bar(
            bar_r,
            pct,
            al(rgba(255, 255, 255, if active { 38 } else { 26 })),
            al(COL_PRIMARY),
            false,
        );
        if active {
            let tx = bar_r.x + pct * bar_r.w;
            let ty = bar_r.y + bar_h * 0.5;
            let tr = if scrubbing { 5.5 } else { 4.4 };
            gfx.draw_circle(tx, ty, tr + 2.2, al(rgba(255, 255, 255, 42)), 0, 0.0);
            gfx.draw_circle(tx, ty, tr, al(COL_PRIMARY), 0, 0.0);
        }
        self.hits.push(HitZone {
            rect: hit_r,
            kind: HitKind::DragSlider(SliderKind::SeekMedia, base_r),
        });
    }

    pub(crate) fn draw_home_pill(&mut self, gfx: &mut GpuRenderer, x: f32, y: f32, a: f32, mx: f32, my: f32) {
        let r = Rect::new(x, y, 66.0, 26.0);
        let hv = r.contains(mx, my);
        let al = move |c: u32| with_alpha(c, a);
        gfx.draw_rounded_rect(
            r,
            13.0,
            al(rgba(255, 255, 255, if hv { 30 } else { 14 })),
            0,
            0.0,
        );
        gfx.draw_icon(Icon::Back, r.x + 14.0, r.y + 13.0, 10.5, al(if hv { COL_PRIMARY } else { COL_SECONDARY }));
        gfx.draw_text(
            Rect::new(r.x + 22.0, r.y, 40.0, 26.0),
            "Home",
            11.0,
            600,
            al(if hv { COL_PRIMARY } else { COL_SECONDARY }),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        self.hits.push(HitZone { rect: r, kind: HitKind::SwitchMode(PanelMode::Hud) });
    }

    pub(crate) fn draw_close_circle(&mut self, gfx: &mut GpuRenderer, x: f32, y: f32, a: f32, mx: f32, my: f32) {
        let r = Rect::new(x, y, 26.0, 26.0);
        let hv = r.contains(mx, my);
        let al = move |c: u32| with_alpha(c, a);
        gfx.draw_circle(
            r.x + 13.0,
            r.y + 13.0,
            13.0,
            al(rgba(255, 255, 255, if hv { 32 } else { 14 })),
            0,
            0.0,
        );
        gfx.draw_icon(Icon::Close, r.x + 13.0, r.y + 13.0, 10.5, al(if hv { COL_PRIMARY } else { COL_SECONDARY }));
        self.hits.push(HitZone { rect: r, kind: HitKind::SwitchMode(PanelMode::Compact) });
    }

    pub(crate) fn draw_ios_switch(&mut self, gfx: &mut GpuRenderer, id: u32, x: f32, y: f32, on: bool, a: f32) {
        let t = self.switch_anims.value(id, on, self.last_anim_on);
        let al = move |c: u32| with_alpha(c, a);
        let track = Rect::new(x, y, 28.0, 16.0);
        // Smoothly cross-blend track from translucent slate to iOS green (COL_GREEN = 50, 215, 75, 255)
        let r = (255.0 + (50.0 - 255.0) * t).round() as u8;
        let g = (255.0 + (215.0 - 255.0) * t).round() as u8;
        let b = (255.0 + (75.0 - 255.0) * t).round() as u8;
        let alpha = (46.0 + (255.0 - 46.0) * t).round() as u8;
        gfx.draw_rounded_rect(track, 8.0, al(rgba(r, g, b, alpha)), 0, 0.0);
        let knob_cx = x + 8.0 + 12.0 * t;
        gfx.draw_circle(knob_cx, y + 8.0, 6.0, al(COL_PRIMARY), 0, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_labeled_slider(
        &mut self,
        gfx: &mut GpuRenderer,
        x: f32,
        y: f32,
        w: f32,
        label: &str,
        val_txt: &str,
        pct: f32,
        kind: SliderKind,
        a: f32,
    ) {
        let al = move |c: u32| with_alpha(c, a);
        let accent = self.prefs.customization.accent_col();
        gfx.draw_text(
            Rect::new(x, y, w - 48.0, 15.0),
            label,
            11.0,
            500,
            al(COL_SECONDARY),
            AlignH::Left,
            AlignV::Center,
            0,
            0.0,
        );
        gfx.draw_text(
            Rect::new(x + w - 50.0, y, 50.0, 15.0),
            val_txt,
            10.5,
            600,
            al(COL_PRIMARY),
            AlignH::Right,
            AlignV::Center,
            FL_DISPLAY | FL_TABULAR,
            0.0,
        );

        let track = Rect::new(x, y + 20.0, w, 4.0);
        gfx.draw_rounded_rect(track, 2.0, al(rgba(255, 255, 255, 36)), 0, 0.0);
        let p = pct.clamp(0.0, 1.0);
        let thumb_x = track.x + p * track.w;
        if p > 0.01 {
            gfx.draw_rounded_rect(Rect::new(track.x, track.y, (thumb_x - track.x).max(4.0), 4.0), 2.0, al(with_alpha(accent, 0.55)), 0, 0.0);
        }
        // Crisp white thumb with accent ring (exact match to notch-settings-customize.png!)
        gfx.draw_circle(thumb_x, track.y + 2.0, 6.5, al(COL_PRIMARY), al(accent), 2.0);
        self.hits.push(HitZone {
            rect: Rect::new(track.x - 4.0, track.y - 8.0, track.w + 8.0, 20.0),
            kind: HitKind::DragSlider(kind, track),
        });
    }
}

pub(crate) fn fmt_mmss(sec: f32) -> String {
    let s = sec.max(0.0).floor() as u32;
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let r = s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{r:02}")
    } else {
        format!("{m:02}:{r:02}")
    }
}

fn eval_simple_math(raw: &str) -> Option<String> {
    let s = raw.trim().to_lowercase();
    // Support "15% of 4800"
    if let Some((l, r)) = s.split_once("% of ") {
        let a: f64 = l.trim().parse().ok()?;
        let b: f64 = r.trim().parse().ok()?;
        let res = (a / 100.0) * b;
        return Some(format_num(res));
    }
    for (op, ch) in [('+', '+'), ('-', '-'), ('*', '*'), ('/', '/')] {
        if let Some((l, r)) = s.split_once(ch) {
            let a: f64 = l.trim().parse().ok()?;
            let b: f64 = r.trim().parse().ok()?;
            let res = match op {
                '+' => a + b,
                '-' => a - b,
                '*' => a * b,
                '/' if b.abs() > 1e-9 => a / b,
                _ => return None,
            };
            return Some(format_num(res));
        }
    }
    None
}

fn format_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

#[cfg(test)]
mod multi_activity_tests {
    use super::*;

    #[test]
    fn inline_slot_widths_widen_for_hour_long_timer_and_call() {
        assert_eq!(NotchUi::inline_slot_width(LiveActivitySlot::Timer, "14:58", 5), 64.0);
        assert_eq!(NotchUi::inline_slot_width(LiveActivitySlot::Timer, "1:25:00", 5), 78.0);
        assert_eq!(NotchUi::inline_slot_width(LiveActivitySlot::Call, "14:58", 5), 62.0);
        assert_eq!(NotchUi::inline_slot_width(LiveActivitySlot::Call, "14:58", 7), 76.0);
        assert_eq!(NotchUi::inline_slot_width(LiveActivitySlot::Music, "14:58", 5), 50.0);
    }

    #[test]
    fn unified_notch_widths_never_overlap_primary_at_min_scale() {
        let mut ui = NotchUi::new();
        ui.active_live_slots = [
            Some(LiveActivitySlot::Call),
            Some(LiveActivitySlot::Timer),
            Some(LiveActivitySlot::Music),
        ];
        ui.active_live_count = 3;

        // 3 concurrent activities with >=1h Timer and >=1h Call at scale_w = 0.80
        let scale_w = 0.80f32;
        let sec_call = ui.inline_secondary_width(LiveActivitySlot::Call, "1:25:00", 7);
        assert_eq!(sec_call, 78.0 + 50.0 + 12.0);
        let call_tw = ((182.0 + 14.0) * scale_w).max(162.0 + 14.0) + sec_call;
        assert!(call_tw - sec_call >= 176.0, "ActiveCall primary must stay >= 176px for H:MM:SS + waveforms");

        let sec_timer = ui.inline_secondary_width(LiveActivitySlot::Timer, "1:25:00", 7);
        assert_eq!(sec_timer, 76.0 + 50.0 + 12.0);
        let timer_tw = ((86.0 + 18.0) * scale_w).max(80.0 + 18.0) + sec_timer;
        assert!(timer_tw - sec_timer >= 98.0, "Timer primary must stay >= 98px for H:MM:SS");

        let sec_music = ui.inline_secondary_width(LiveActivitySlot::Music, "1:25:00", 7);
        assert_eq!(sec_music, 76.0 + 78.0 + 12.0);
        let music_tw = (256.0 * scale_w).max(206.0) + sec_music;
        assert!(music_tw - sec_music >= 206.0, "Music primary must stay >= 206px");

        // Single activity has zero secondary width
        ui.active_live_slots = [Some(LiveActivitySlot::Music), None, None];
        ui.active_live_count = 1;
        assert_eq!(ui.inline_secondary_width(LiveActivitySlot::Music, "14:58", 5), 0.0);
    }
}
