use crate::models::{catalog_models, default_selected_models, HardwareClass, ModelBenchmarkEntry, ModelCategory};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use iced::futures::{SinkExt, Stream};
use iced::widget::image;
use iced::{stream, window, Subscription, Task, Theme};
use ksni::Handle;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, Mutex};

use crate::backend::{
    BackendCapabilities, BackendDevice, BackendPressure, ComputeBackend, HardwareEndpoints,
    ModelStatusSummary,
    PreviewFrame, StudioBackend, WaveformSample,
};
use crate::config::AppConfig;
use crate::diagnostics::{
    build_issue_report_zip, open_mailto_with_report, read_ram_plus_swap_percent,
    send_desktop_notification, sync_hardware_privacy_indicator,
};
use crate::theme::{portal_theme_subscription, read_portal_theme, NativeThemeTokens};
use crate::tray::{StudioTray, TrayCommand};
use crate::views;

const RESOURCE_SATURATION_THRESHOLD_PCT: f32 = 90.0;
const RESOURCE_SATURATION_DURATION: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppRoute {
    Benchmark,
    Main,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    Video,
    Audio,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoSubTab {
    Webcam,
    Captions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSubTab {
    Input,
    Output,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UpscaleLevel {
    #[default]
    Native,
    Scale1x,
    Scale2x,
    Scale4x,
}

impl UpscaleLevel {
    pub const ALL: [UpscaleLevel; 4] = [
        UpscaleLevel::Native,
        UpscaleLevel::Scale1x,
        UpscaleLevel::Scale2x,
        UpscaleLevel::Scale4x,
    ];

    pub fn scale_factor(self) -> u32 {
        match self {
            UpscaleLevel::Native => 0,
            UpscaleLevel::Scale1x => 1,
            UpscaleLevel::Scale2x => 2,
            UpscaleLevel::Scale4x => 4,
        }
    }

    pub fn target_p(self, native_p: u16) -> u16 {
        let base = native_p.max(240);
        match self {
            UpscaleLevel::Native => base,
            UpscaleLevel::Scale1x => base.max(720),
            UpscaleLevel::Scale2x => {
                if base <= 720 {
                    1080
                } else {
                    (base * 2).min(2160)
                }
            }
            UpscaleLevel::Scale4x => {
                if base <= 720 {
                    1440
                } else {
                    (base * 3).min(2160)
                }
            }
        }
    }

    pub fn label_for_native(self, native_p: u16) -> String {
        match self {
            UpscaleLevel::Native => format!("Native ({}p) / None", native_p),
            UpscaleLevel::Scale1x => format!("1x (~{}p AI)", self.target_p(native_p)),
            UpscaleLevel::Scale2x => format!("2x (~{}p AI)", self.target_p(native_p)),
            UpscaleLevel::Scale4x => format!("4x (~{}p AI)", self.target_p(native_p)),
        }
    }
}

impl std::fmt::Display for UpscaleLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            UpscaleLevel::Native => "Native / None",
            UpscaleLevel::Scale1x => "1x (~720p AI)",
            UpscaleLevel::Scale2x => "2x (~1080p AI)",
            UpscaleLevel::Scale4x => "4x (~1440p AI)",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpscaleOption {
    pub level: UpscaleLevel,
    pub native_p: u16,
}

impl std::fmt::Display for UpscaleOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.level.label_for_native(self.native_p))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackgroundEffect {
    None,
    Standard,
    Portrait,
}

impl BackgroundEffect {
    pub const ALL: [BackgroundEffect; 3] = [
        BackgroundEffect::None,
        BackgroundEffect::Standard,
        BackgroundEffect::Portrait,
    ];
}

impl std::fmt::Display for BackgroundEffect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BackgroundEffect::None => "None",
            BackgroundEffect::Standard => "Standard",
            BackgroundEffect::Portrait => "Portrait",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EyeContactMode {
    None,
    Standard,
}

impl EyeContactMode {
    pub const ALL: [EyeContactMode; 2] = [EyeContactMode::None, EyeContactMode::Standard];
}

impl std::fmt::Display for EyeContactMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            EyeContactMode::None => "None",
            EyeContactMode::Standard => "Standard",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DenoiseMode {
    Auto,
    Custom,
}

impl DenoiseMode {
    pub const ALL: [DenoiseMode; 2] = [DenoiseMode::Auto, DenoiseMode::Custom];
}

impl std::fmt::Display for DenoiseMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            DenoiseMode::Auto => "Auto",
            DenoiseMode::Custom => "Custom",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverlayPosition {
    Top,
    Bottom,
    BottomLeft,
    BottomRight,
}

impl OverlayPosition {
    pub const ALL: [OverlayPosition; 4] = [
        OverlayPosition::Top,
        OverlayPosition::Bottom,
        OverlayPosition::BottomLeft,
        OverlayPosition::BottomRight,
    ];
}

impl std::fmt::Display for OverlayPosition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            OverlayPosition::Top => "Top",
            OverlayPosition::Bottom => "Bottom",
            OverlayPosition::BottomLeft => "Bottom Left",
            OverlayPosition::BottomRight => "Bottom Right",
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebcamState {
    #[serde(default)]
    pub upscale_level: UpscaleLevel,
    #[serde(default = "default_native_res_p")]
    pub native_res_p: u16,
    pub background: BackgroundEffect,
    pub eye_contact: EyeContactMode,
    pub auto_framing: bool,
    #[serde(default)]
    pub video_denoise: bool,
    #[serde(default)]
    pub ir_fusion: bool,
}

fn default_native_res_p() -> u16 {
    720
}

impl Default for WebcamState {
    fn default() -> Self {
        Self {
            upscale_level: UpscaleLevel::Native,
            native_res_p: 720,
            background: BackgroundEffect::None,
            eye_contact: EyeContactMode::None,
            auto_framing: false,
            video_denoise: false,
            ir_fusion: false,
        }
    }
}

impl WebcamState {
    pub fn is_active(&self) -> bool {
        self.upscale_level != UpscaleLevel::Native
            || self.background != BackgroundEffect::None
            || self.eye_contact != EyeContactMode::None
            || self.auto_framing
            || self.video_denoise
            || self.ir_fusion
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioInputState {
    pub denoise_mode: DenoiseMode,
    pub custom_strength: f32,
    #[serde(default)]
    pub anc_enabled: bool,
    #[serde(default = "default_anc_strength")]
    pub anc_strength: f32,
    #[serde(skip)]
    pub is_recording: bool,
    #[serde(skip)]
    pub has_recording: bool,
    #[serde(skip)]
    pub is_playing: bool,
}

fn default_anc_strength() -> f32 {
    0.7
}

impl Default for AudioInputState {
    fn default() -> Self {
        Self {
            denoise_mode: DenoiseMode::Auto,
            custom_strength: 0.0,
            anc_enabled: false,
            anc_strength: 0.7,
            is_recording: false,
            has_recording: false,
            is_playing: false,
        }
    }
}

impl AudioInputState {
    pub fn is_active(&self) -> bool {
        self.denoise_mode == DenoiseMode::Auto || self.custom_strength > 0.01 || self.anc_enabled
    }

    pub fn effective_strength(&self) -> f32 {
        match self.denoise_mode {
            DenoiseMode::Auto => 0.7,
            DenoiseMode::Custom => self.custom_strength.clamp(0.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptionsState {
    pub enabled: bool,
    pub language: String,
    pub font_family: String,
    pub font_size: u16,
    pub bg_hex: String,
    pub position: OverlayPosition,
}

impl Default for CaptionsState {
    fn default() -> Self {
        Self {
            enabled: false,
            language: "English (Auto)".to_string(),
            font_family: "Sans".to_string(),
            font_size: 18,
            bg_hex: "#111114CC".to_string(),
            position: OverlayPosition::Bottom,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SettingsState {
    pub hardware_class: HardwareClass,
    pub input_camera: String,
    pub studio_camera: String,
    pub input_mic: String,
    pub studio_mic: String,
    pub endpoints: HardwareEndpoints,
    pub video_device: BackendDevice,
    pub audio_device: BackendDevice,
    pub video_expanded: HashSet<ComputeBackend>,
    pub audio_expanded: HashSet<ComputeBackend>,
    pub run_in_background: bool,
    pub autostart: bool,
    pub respect_system_boundaries: bool,
    pub debug_logs_enabled: bool,
    pub suspended: bool,
    pub selected_models: HashMap<ModelCategory, String>,
    pub pressure: BackendPressure,
    pub virtual_camera_status: Option<String>,
    pub issue_report_status: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    // Window & Lifecycle
    OpenMainWindow,
    WindowEvent(window::Id, window::Event),
    TrayCommand(TrayCommand),
    ThemeLoaded(NativeThemeTokens),
    Noop,

    // Models & Benchmark
    CheckModels,
    ModelsChecked(ModelStatusSummary),
    DownloadModels,
    DownloadModelStep(usize),
    DownloadModelStepDone(usize, Result<bool, String>),
    ModelsDownloaded(Result<ModelStatusSummary, String>),
    SkipDownloadToBenchmark,
    ToggleMaster(bool),
    RunBenchmark,
    BenchmarkStep(usize),
    BenchmarkStepDone(usize, BackendCapabilities),
    BenchmarkModelStep(usize),
    BenchmarkModelStepDone(usize, ModelBenchmarkEntry),
    BenchmarkFinished(Vec<BackendCapabilities>),
    NativeResProbed(u16),

    // Navigation
    SelectMainTab(MainTab),
    SelectVideoSubTab(VideoSubTab),
    SelectAudioSubTab(AudioSubTab),

    // Webcam
    SetUpscaleLevel(UpscaleLevel),
    SetBackgroundEffect(BackgroundEffect),
    SetEyeContact(EyeContactMode),
    ToggleAutoFraming(bool),
    ToggleVideoDenoise(bool),
    ToggleIrFusion(bool),
    EnableVirtualCamera,
    VirtualCameraResult(Result<String, String>),

    // Audio Input
    SetDenoiseMode(DenoiseMode),
    SetDenoiseStrength(f32),
    ToggleAnc(bool),
    SetAncStrength(f32),
    ToggleRecord,
    PlaybackRecorded,

    // Captions (Audio Output / Video Captions)
    ToggleCaptions(bool),
    SetCaptionsLanguage(String),
    SetCaptionsFont(String),
    SetCaptionsFontSize(u16),
    SetCaptionsBgHex(String),
    SetCaptionsPosition(OverlayPosition),

    // Settings
    SelectHardwareClass(HardwareClass),
    SelectCategoryModel(ModelCategory, String),
    MasterApplyModels,
    RemoveUnusedModels,
    ModelsRemoved(Result<ModelStatusSummary, String>),
    RefreshHardwareEndpoints,
    HardwareEndpointsLoaded(HardwareEndpoints),
    SelectInputCamera(String),
    SelectStudioCamera(String),
    SelectInputMic(String),
    SelectStudioMic(String),
    ToggleVideoBackendNode(ComputeBackend),
    ToggleAudioBackendNode(ComputeBackend),
    SelectVideoDevice(BackendDevice),
    SelectAudioDevice(BackendDevice),
    ToggleRunInBackground(bool),
    ToggleAutostart(bool),
    ToggleRespectBoundaries(bool),
    ToggleDebugLogs(bool),
    ClearDebugLogs,
    ResumeFromSuspend,
    RerunBenchmark,
    ReportIssue,

    // Telemetry / Live Preview ticks
    ToggleVideoPreview,
    ToggleAudioPreview,
    TickPreview,
    PreviewFrameReady(Option<PreviewFrame>),
    TickWaveform,
    WaveformReady(Vec<WaveformSample>),
    TickPressure,
    PressureReady(BackendPressure),
}

pub struct StudioState {
    pub main_window: Option<window::Id>,
    pub tray_handle: Option<Handle<StudioTray>>,
    pub route: AppRoute,
    pub main_tab: MainTab,
    pub video_sub_tab: VideoSubTab,
    pub audio_sub_tab: AudioSubTab,
    pub config: AppConfig,
    pub settings: SettingsState,
    pub theme_tokens: NativeThemeTokens,
    pub model_status: ModelStatusSummary,
    pub downloading_models: bool,
    pub download_progress: f32,
    pub download_current_model: Option<String>,
    pub download_queue: Vec<(String, String)>,
    pub model_download_error: Option<String>,
    pub benchmark_running: bool,
    pub benchmark_current: Option<ComputeBackend>,
    pub benchmark_current_model: Option<(ModelCategory, String, ComputeBackend)>,
    pub benchmark_progress: f32,
    pub benchmark_results: Vec<BackendCapabilities>,
    pub benchmark_model_results: Vec<ModelBenchmarkEntry>,
    pub video_preview_enabled: bool,
    pub audio_preview_enabled: bool,
    pub preview_handle: Option<image::Handle>,
    pub waveform: Vec<WaveformSample>,
    pub debug_logs: Vec<String>,
    pub overload_since: Option<Instant>,
}

impl StudioState {
    pub fn new(config: AppConfig, tray_handle: Option<Handle<StudioTray>>) -> (Self, Task<Message>) {
        let route = if config.benchmark_completed {
            AppRoute::Main
        } else {
            AppRoute::Benchmark
        };
        let mut video_expanded = HashSet::new();
        video_expanded.insert(config.video_device.backend);
        let mut audio_expanded = HashSet::new();
        audio_expanded.insert(config.audio_device.backend);

        let settings = SettingsState {
            hardware_class: config.hardware_class,
            input_camera: config.input_camera.clone(),
            studio_camera: config.studio_camera.clone(),
            input_mic: config.input_mic.clone(),
            studio_mic: config.studio_mic.clone(),
            endpoints: HardwareEndpoints {
                input_cameras: vec![config.input_camera.clone()],
                studio_cameras: vec![config.studio_camera.clone()],
                input_mics: vec![config.input_mic.clone()],
                studio_mics: vec![config.studio_mic.clone()],
                ..Default::default()
            },
            video_device: config.video_device.clone(),
            audio_device: config.audio_device.clone(),
            video_expanded,
            audio_expanded,
            run_in_background: config.run_in_background,
            autostart: config.autostart,
            respect_system_boundaries: config.respect_system_boundaries,
            debug_logs_enabled: config.debug_logs_enabled,
            suspended: false,
            selected_models: if config.selected_models.is_empty() {
                default_selected_models(&config.capabilities, &config.model_benchmarks)
            } else {
                config.selected_models.clone()
            },
            pressure: BackendPressure::default(),
            virtual_camera_status: None,
            issue_report_status: None,
        };

        let mut state = Self {
            main_window: None,
            tray_handle,
            route,
            main_tab: MainTab::Video,
            video_sub_tab: VideoSubTab::Webcam,
            audio_sub_tab: AudioSubTab::Input,
            config,
            settings,
            theme_tokens: NativeThemeTokens::default(),
            model_status: ModelStatusSummary::default(),
            downloading_models: false,
            download_progress: 0.0,
            download_current_model: None,
            download_queue: Vec::new(),
            model_download_error: None,
            benchmark_running: false,
            benchmark_current: None,
            benchmark_current_model: None,
            benchmark_progress: 0.0,
            benchmark_results: Vec::new(),
            benchmark_model_results: Vec::new(),
            video_preview_enabled: false,
            audio_preview_enabled: false,
            preview_handle: None,
            waveform: Vec::new(),
            debug_logs: Vec::new(),
            overload_since: None,
        };
        state.push_log("Studio UI daemon initialized");

        (
            state,
            Task::batch([
                Task::perform(read_portal_theme(), Message::ThemeLoaded),
                Task::done(Message::CheckModels),
            ]),
        )
    }

    pub fn push_log(&mut self, entry: impl Into<String>) {
        if self.settings.debug_logs_enabled || self.debug_logs.is_empty() {
            let line = format!("[{}] {}", self.debug_logs.len() + 1, entry.into());
            self.debug_logs.push(line);
            if self.debug_logs.len() > 250 {
                self.debug_logs.drain(0..50);
            }
        }
    }

    pub fn title(&self, _id: window::Id) -> String {
        "Studio Effects".to_string()
    }

    pub fn theme(&self, _id: window::Id) -> Theme {
        self.theme_tokens.to_iced_theme()
    }

    pub fn scale_factor(&self, _id: window::Id) -> f32 {
        self.theme_tokens.text_scale
    }

    pub fn active_video_capabilities(&self) -> Option<&BackendCapabilities> {
        self.config
            .capabilities
            .iter()
            .find(|c| c.backend == self.settings.video_device.backend && c.available)
    }

    pub fn active_audio_capabilities(&self) -> Option<&BackendCapabilities> {
        self.config
            .capabilities
            .iter()
            .find(|c| c.backend == self.settings.audio_device.backend && c.available)
    }

    pub fn supported_resolutions(&self) -> Vec<u16> {
        self.active_video_capabilities()
            .map(|c| c.supported_resolutions_p.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![720, 1080])
    }

    pub fn supported_upscale_levels(&self) -> Vec<UpscaleLevel> {
        UpscaleLevel::ALL.to_vec()
    }

    fn clamp_webcam_to_capabilities(&mut self) {
        if self.config.webcam.native_res_p < 240 {
            self.config.webcam.native_res_p = 720;
        }
    }

    pub fn active_status_summary(&self) -> (bool, String) {
        if !self.config.master_enabled {
            return (false, "Master switch disabled".to_string());
        }
        if self.settings.suspended {
            return (
                false,
                "Suspended: low system resources available".to_string(),
            );
        }
        let mut parts = Vec::new();
        if self.config.webcam.is_active() {
            parts.push(format!(
                "Webcam ({}p)",
                self.config.webcam.upscale_level.target_p(self.config.webcam.native_res_p)
            ));
        }
        if self.config.audio_input.is_active() {
            let pct = (self.config.audio_input.effective_strength() * 100.0).round() as u8;
            parts.push(format!("Denoise ({pct}%)"));
        }
        if self.config.captions.enabled {
            parts.push("Captions".to_string());
        }
        if parts.is_empty() {
            (false, "No active studio effects".to_string())
        } else {
            (true, format!("Active: {}", parts.join(" • ")))
        }
    }

    fn refresh_tray(&self) {
        let Some(handle) = &self.tray_handle else {
            return;
        };
        let (any_active, summary) = self.active_status_summary();
        let master_enabled = self.config.master_enabled;
        let handle = handle.clone();
        tokio::spawn(async move {
            handle
                .update(|tray: &mut StudioTray| {
                    tray.status.any_active = any_active;
                    tray.status.master_enabled = master_enabled;
                    tray.status.summary = summary;
                })
                .await;
        });
    }

    /// Evaluates whether CPU, GPU, or RAM+Swap has exceeded threshold for >3 seconds.
    /// Returns `true` if a transition into suspended state just occurred.
    pub fn evaluate_resource_boundaries(&mut self, pressure: BackendPressure, now: Instant) -> bool {
        if !self.settings.respect_system_boundaries || self.settings.suspended {
            self.overload_since = None;
            return false;
        }
        let overloaded = pressure.cpu_percent >= RESOURCE_SATURATION_THRESHOLD_PCT
            || pressure.gpu_percent >= RESOURCE_SATURATION_THRESHOLD_PCT
            || pressure.memory_swap_percent >= RESOURCE_SATURATION_THRESHOLD_PCT;

        if overloaded {
            match self.overload_since {
                None => {
                    self.overload_since = Some(now);
                    false
                }
                Some(since) if now.duration_since(since) >= RESOURCE_SATURATION_DURATION => {
                    self.settings.suspended = true;
                    self.overload_since = None;
                    self.push_log("Suspending Linux Studio services due to low resource available");
                    true
                }
                Some(_) => false,
            }
        } else {
            self.overload_since = None;
            false
        }
    }

    pub fn update<B: StudioBackend + 'static>(
        &mut self,
        message: Message,
        backend: Arc<Mutex<B>>,
    ) -> Task<Message> {
        match message {
            Message::ThemeLoaded(tokens) => {
                self.theme_tokens = tokens;
                Task::none()
            }
            Message::Noop => Task::none(),
            Message::CheckModels => Task::perform(
                async move { backend.lock().await.check_models() },
                Message::ModelsChecked,
            ),
            Message::ModelsChecked(summary) => {
                self.model_status = summary;
                Task::none()
            }
            Message::DownloadModels => {
                let queue: Vec<(String, String)> = self
                    .model_status
                    .models
                    .iter()
                    .filter(|m| !m.present)
                    .map(|m| (m.id.clone(), m.feature_name.clone()))
                    .collect();
                if queue.is_empty() {
                    return Task::done(Message::SkipDownloadToBenchmark);
                }
                self.downloading_models = true;
                self.download_progress = 0.0;
                self.download_queue = queue;
                self.download_current_model = self.download_queue.first().map(|(_, n)| n.clone());
                self.model_download_error = None;
                self.push_log("Downloading missing Studio models");
                Task::done(Message::DownloadModelStep(0))
            }
            Message::DownloadModelStep(idx) => {
                if idx >= self.download_queue.len() {
                    return Task::perform(
                        async move { Ok(backend.lock().await.check_models()) },
                        Message::ModelsDownloaded,
                    );
                }
                let (model_id, model_name) = self.download_queue[idx].clone();
                self.download_current_model = Some(model_name);
                Task::perform(
                    async move {
                        let res = backend.lock().await.download_single_model(&model_id);
                        (idx, res)
                    },
                    |(i, res)| Message::DownloadModelStepDone(i, res),
                )
            }
            Message::DownloadModelStepDone(idx, res) => {
                if let Err(e) = res {
                    self.model_download_error = Some(e.clone());
                    self.push_log(format!("Model download warning: {e}"));
                }
                let total = self.download_queue.len().max(1) as f32;
                self.download_progress = (idx + 1) as f32 / total;
                let next = idx + 1;
                if next < self.download_queue.len() {
                    Task::done(Message::DownloadModelStep(next))
                } else {
                    Task::perform(
                        async move { Ok(backend.lock().await.check_models()) },
                        Message::ModelsDownloaded,
                    )
                }
            }
            Message::ModelsDownloaded(result) => {
                self.downloading_models = false;
                self.download_current_model = None;
                self.download_progress = 1.0;
                match result {
                    Ok(summary) => {
                        self.model_status = summary;
                        self.push_log("Studio model download check finished");
                        if self.route == AppRoute::Benchmark && !self.config.benchmark_completed {
                            return Task::done(Message::RunBenchmark);
                        }
                    }
                    Err(e) => {
                        self.model_download_error = Some(e.clone());
                        self.push_log(format!("Model download failed: {e}"));
                    }
                }
                Task::none()
            }
            Message::SkipDownloadToBenchmark => {
                self.downloading_models = false;
                self.config.benchmark_completed = false;
                self.route = AppRoute::Benchmark;
                Task::done(Message::RunBenchmark)
            }
            Message::TrayCommand(TrayCommand::OpenOrToggle) | Message::OpenMainWindow => {
                if let Some(id) = self.main_window {
                    return window::gain_focus(id);
                }
                // Respect native DE window decorations; intercept CloseRequested for background mode
                let app_icon = iced::window::icon::from_rgba(
                    crate::tray::render_app_icon_rgba(64, self.theme_tokens.is_dark),
                    64,
                    64,
                )
                .ok();
                let (id, open_task) = window::open(window::Settings {
                    size: iced::Size::new(540.0, 720.0),
                    min_size: Some(iced::Size::new(480.0, 600.0)),
                    decorations: true,
                    exit_on_close_request: false,
                    resizable: false,
                    icon: app_icon,
                    platform_specific: iced::window::settings::PlatformSpecific {
                        application_id: "studio-effects-ui".to_string(),
                        ..Default::default()
                    },
                    ..Default::default()
                });
                self.main_window = Some(id);
                self.push_log("Opened main window");

                let b_open = backend.clone();
                let in_cam = self.settings.input_camera.clone();
                let out_cam = self.settings.studio_camera.clone();
                let in_mic = self.settings.input_mic.clone();
                let out_mic = self.settings.studio_mic.clone();
                let vid_dev = self.settings.video_device.clone();
                let aud_dev = self.settings.audio_device.clone();
                let open_hw = Task::perform(
                    async move {
                        let mut b = b_open.lock().await;
                        b.set_window_open(true);
                        b.set_video_device(&vid_dev);
                        b.set_audio_device(&aud_dev);
                        b.set_studio_hardware(
                            Some(&in_cam),
                            Some(&out_cam),
                            Some(&in_mic),
                            Some(&out_mic),
                        );
                        b.list_hardware_endpoints()
                    },
                    Message::HardwareEndpointsLoaded,
                );
                if !self.config.benchmark_completed {
                    self.route = AppRoute::Benchmark;
                    if !self.model_status.has_missing() {
                        return Task::batch([
                            open_task.discard(),
                            open_hw,
                            Task::done(Message::CheckModels),
                            Task::done(Message::RunBenchmark),
                        ]);
                    }
                }
                Task::batch([
                    open_task.discard(),
                    open_hw,
                    self.sync_privacy_indicator(),
                    Task::done(Message::CheckModels),
                ])
            }
            Message::TrayCommand(TrayCommand::ToggleMaster) => {
                let next = !self.config.master_enabled;
                self.update(Message::ToggleMaster(next), backend)
            }
            Message::ToggleMaster(enabled) => {
                self.config.master_enabled = enabled;
                let _ = self.config.save();
                self.push_log(format!("Master Studio Effects -> {enabled}"));
                self.refresh_tray();
                Task::batch([
                    self.sync_privacy_indicator(),
                    Task::perform(
                        async move {
                            backend.lock().await.set_master_enabled(enabled);
                        },
                        |_| Message::TickPressure,
                    ),
                ])
            }
            Message::TrayCommand(TrayCommand::Quit) => iced::exit(),
            Message::WindowEvent(id, event) => {
                if Some(id) == self.main_window {
                    match event {
                        window::Event::CloseRequested => {
                            if self.settings.run_in_background {
                                self.main_window = None;
                                self.video_preview_enabled = false;
                                self.audio_preview_enabled = false;
                                self.preview_handle = None;
                                self.waveform.clear();
                                self.push_log("Window closed to background tray (waiting for active Studio hardware)");
                                return Task::batch([
                                    window::close(id),
                                    self.sync_privacy_indicator(),
                                    Task::perform(
                                        async move {
                                            let mut b = backend.lock().await;
                                            b.set_video_preview_enabled(false);
                                            b.set_audio_preview_enabled(false);
                                            b.set_window_open(false);
                                        },
                                        |_| Message::Noop,
                                    ),
                                ]);
                            } else {
                                return iced::exit();
                            }
                        }
                        window::Event::Unfocused if self.settings.run_in_background => {
                            self.main_window = None;
                            self.video_preview_enabled = false;
                            self.audio_preview_enabled = false;
                            self.preview_handle = None;
                            self.waveform.clear();
                            self.push_log("Window unfocused; minimized to tray (waiting for active Studio hardware)");
                            return Task::batch([
                                window::close(id),
                                self.sync_privacy_indicator(),
                                Task::perform(
                                    async move {
                                        let mut b = backend.lock().await;
                                        b.set_video_preview_enabled(false);
                                        b.set_audio_preview_enabled(false);
                                        b.set_window_open(false);
                                    },
                                    |_| Message::Noop,
                                ),
                            ]);
                        }
                        window::Event::Closed => {
                            self.main_window = None;
                            self.video_preview_enabled = false;
                            self.audio_preview_enabled = false;
                            self.preview_handle = None;
                            self.waveform.clear();
                            return Task::batch([
                                self.sync_privacy_indicator(),
                                Task::perform(
                                    async move {
                                        let mut b = backend.lock().await;
                                        b.set_video_preview_enabled(false);
                                        b.set_audio_preview_enabled(false);
                                        b.set_window_open(false);
                                    },
                                    |_| Message::Noop,
                                ),
                            ]);
                        }
                        _ => {}
                    }
                }
                Task::none()
            }
            Message::RunBenchmark => {
                self.benchmark_running = true;
                self.benchmark_results.clear();
                self.benchmark_model_results.clear();
                self.benchmark_progress = 0.0;
                self.benchmark_current = Some(ComputeBackend::ALL[0]);
                self.benchmark_current_model = None;
                self.push_log("Started hardware & model benchmark");
                Task::batch([
                    Task::done(Message::TickPressure),
                    Task::perform(
                        async move { backend.lock().await.probe_camera_native_p() },
                        Message::NativeResProbed,
                    ),
                    Task::done(Message::BenchmarkStep(0)),
                ])
            }
            Message::NativeResProbed(native_p) => {
                self.config.webcam.native_res_p = native_p.max(240);
                Task::none()
            }
            Message::BenchmarkStep(idx) => {
                if idx >= ComputeBackend::ALL.len() {
                    return Task::done(Message::BenchmarkModelStep(0));
                }
                let target = ComputeBackend::ALL[idx];
                self.benchmark_current = Some(target);
                Task::perform(
                    async move {
                        tokio::time::sleep(Duration::from_millis(120)).await;
                        let mut guard = backend.lock().await;
                        (idx, guard.probe_single_backend(target))
                    },
                    |(i, cap)| Message::BenchmarkStepDone(i, cap),
                )
            }
            Message::BenchmarkStepDone(idx, cap) => {
                self.benchmark_results.push(cap);
                let total_steps = (ComputeBackend::ALL.len() + catalog_models().len()).max(1) as f32;
                self.benchmark_progress = (idx + 1) as f32 / total_steps;
                let next = idx + 1;
                if next < ComputeBackend::ALL.len() {
                    Task::batch([
                        Task::done(Message::TickPressure),
                        Task::done(Message::BenchmarkStep(next)),
                    ])
                } else {
                    Task::done(Message::BenchmarkModelStep(0))
                }
            }
            Message::BenchmarkModelStep(idx) => {
                let models = catalog_models();
                if idx >= models.len() {
                    return Task::done(Message::BenchmarkFinished(self.benchmark_results.clone()));
                }
                let spec = &models[idx];
                self.benchmark_current = Some(spec.backend);
                self.benchmark_current_model = Some((spec.category, spec.name.to_string(), spec.backend));
                let caps = self.benchmark_results.clone();
                Task::perform(
                    async move {
                        tokio::time::sleep(Duration::from_millis(60)).await;
                        let mut guard = backend.lock().await;
                        (idx, guard.benchmark_single_model(&catalog_models()[idx], &caps))
                    },
                    |(i, entry)| Message::BenchmarkModelStepDone(i, entry),
                )
            }
            Message::BenchmarkModelStepDone(idx, entry) => {
                self.benchmark_model_results.push(entry);
                let total_steps = (ComputeBackend::ALL.len() + catalog_models().len()).max(1) as f32;
                self.benchmark_progress =
                    (ComputeBackend::ALL.len() + idx + 1) as f32 / total_steps;
                let next = idx + 1;
                if next < catalog_models().len() {
                    Task::batch([
                        Task::done(Message::TickPressure),
                        Task::done(Message::BenchmarkModelStep(next)),
                    ])
                } else {
                    Task::done(Message::BenchmarkFinished(self.benchmark_results.clone()))
                }
            }
            Message::BenchmarkFinished(caps) => {
                self.benchmark_running = false;
                self.benchmark_current = None;
                self.benchmark_current_model = None;
                self.config.capabilities = caps;
                self.config.model_benchmarks = self.benchmark_model_results.clone();
                self.config.benchmark_completed = true;
                if let Some(best) = self
                    .config
                    .capabilities
                    .iter()
                    .filter(|c| c.available && !c.devices.is_empty())
                    .max_by_key(|c| c.score)
                {
                    let dev = best.devices[0].clone();
                    self.settings.video_device = dev.clone();
                    self.settings.audio_device = dev;
                    self.settings.video_expanded.insert(best.backend);
                    self.settings.audio_expanded.insert(best.backend);
                }
                self.settings.selected_models = default_selected_models(
                    &self.config.capabilities,
                    &self.config.model_benchmarks,
                );
                self.config.apply_settings(&self.settings);
                self.clamp_webcam_to_capabilities();
                let _ = self.config.save();
                self.push_log("Hardware & model benchmark completed");
                self.route = AppRoute::Main;
                let vdev = self.settings.video_device.clone();
                let adev = self.settings.audio_device.clone();
                let sel = self.settings.selected_models.clone();
                Task::perform(
                    async move {
                        let mut b = backend.lock().await;
                        b.set_video_device(&vdev);
                        b.set_audio_device(&adev);
                        b.apply_selected_models(&sel);
                    },
                    |_| Message::TickPressure,
                )
            }
            Message::SelectMainTab(tab) => {
                let mut tasks = Vec::new();
                if tab != MainTab::Video && self.video_preview_enabled {
                    self.video_preview_enabled = false;
                    self.preview_handle = None;
                    let b = backend.clone();
                    tasks.push(Task::perform(
                        async move { b.lock().await.set_video_preview_enabled(false); },
                        |_| Message::Noop,
                    ));
                }
                if tab != MainTab::Audio && self.audio_preview_enabled {
                    self.audio_preview_enabled = false;
                    self.waveform.clear();
                    let b = backend.clone();
                    tasks.push(Task::perform(
                        async move { b.lock().await.set_audio_preview_enabled(false); },
                        |_| Message::Noop,
                    ));
                }
                self.main_tab = tab;
                tasks.push(self.sync_privacy_indicator());
                if tab == MainTab::Settings {
                    tasks.push(Task::done(Message::CheckModels));
                }
                Task::batch(tasks)
            }
            Message::SelectVideoSubTab(sub) => {
                let mut tasks = Vec::new();
                if sub != self.video_sub_tab && self.video_preview_enabled {
                    self.video_preview_enabled = false;
                    self.preview_handle = None;
                    let b = backend.clone();
                    tasks.push(Task::perform(
                        async move { b.lock().await.set_video_preview_enabled(false); },
                        |_| Message::Noop,
                    ));
                    tasks.push(self.sync_privacy_indicator());
                }
                self.video_sub_tab = sub;
                Task::batch(tasks)
            }
            Message::SelectAudioSubTab(sub) => {
                let mut tasks = Vec::new();
                if sub != self.audio_sub_tab && self.audio_preview_enabled {
                    self.audio_preview_enabled = false;
                    self.waveform.clear();
                    let b = backend.clone();
                    tasks.push(Task::perform(
                        async move { b.lock().await.set_audio_preview_enabled(false); },
                        |_| Message::Noop,
                    ));
                    tasks.push(self.sync_privacy_indicator());
                }
                self.audio_sub_tab = sub;
                Task::batch(tasks)
            }
            Message::SetUpscaleLevel(level) => {
                self.config.webcam.upscale_level = level;
                self.push_log(format!(
                    "Webcam AI upscale -> {}",
                    level.label_for_native(self.config.webcam.native_res_p)
                ));
                self.sync_webcam(backend)
            }
            Message::SetBackgroundEffect(bg) => {
                self.config.webcam.background = bg;
                self.push_log(format!("Background effect -> {bg}"));
                self.sync_webcam(backend)
            }
            Message::SetEyeContact(eye) => {
                self.config.webcam.eye_contact = eye;
                self.push_log(format!("Eye contact -> {eye}"));
                self.sync_webcam(backend)
            }
            Message::ToggleAutoFraming(enabled) => {
                self.config.webcam.auto_framing = enabled;
                self.push_log(format!("Auto framing -> {enabled}"));
                self.sync_webcam(backend)
            }
            Message::ToggleVideoDenoise(enabled) => {
                self.config.webcam.video_denoise = enabled;
                self.push_log(format!("Video denoise -> {enabled}"));
                self.sync_webcam(backend)
            }
            Message::ToggleIrFusion(enabled) => {
                self.config.webcam.ir_fusion = enabled;
                self.push_log(format!("Dual-camera IR fusion -> {enabled}"));
                self.sync_webcam(backend)
            }
            Message::EnableVirtualCamera => {
                self.settings.virtual_camera_status = Some("Loading v4l2loopback...".to_string());
                Task::perform(
                    async move { backend.lock().await.enable_virtual_camera() },
                    Message::VirtualCameraResult,
                )
            }
            Message::VirtualCameraResult(res) => {
                match res {
                    Ok(msg) => {
                        self.settings.virtual_camera_status = Some(msg.clone());
                        self.push_log(msg);
                        return Task::done(Message::RefreshHardwareEndpoints);
                    }
                    Err(err) => {
                        self.settings.virtual_camera_status = Some(err.clone());
                        self.push_log(err);
                    }
                }
                Task::none()
            }
            Message::SetDenoiseMode(mode) => {
                self.config.audio_input.denoise_mode = mode;
                self.push_log(format!("Mic denoise -> {mode}"));
                self.sync_audio_input(backend)
            }
            Message::SetDenoiseStrength(strength) => {
                self.config.audio_input.custom_strength = strength;
                self.sync_audio_input(backend)
            }
            Message::ToggleAnc(enabled) => {
                if enabled && !self.settings.endpoints.anc_eligible {
                    self.config.audio_input.anc_enabled = false;
                    self.push_log("ANC blocked: requires inbuilt mic + separate headset/earphone");
                    return Task::none();
                }
                self.config.audio_input.anc_enabled = enabled;
                self.push_log(format!("Software ANC -> {enabled}"));
                self.sync_anc(backend)
            }
            Message::SetAncStrength(strength) => {
                self.config.audio_input.anc_strength = strength;
                self.sync_anc(backend)
            }
            Message::ToggleRecord => {
                let starting = !self.config.audio_input.is_recording;
                self.config.audio_input.is_recording = starting;
                if !starting {
                    self.config.audio_input.has_recording = true;
                }
                self.push_log(if starting {
                    "Audio sample recording started"
                } else {
                    "Audio sample recording stopped"
                });
                Task::perform(
                    async move {
                        let mut guard = backend.lock().await;
                        if starting {
                            guard.start_audio_record();
                        } else {
                            guard.stop_audio_record();
                        }
                    },
                    |_| Message::TickWaveform,
                )
            }
            Message::PlaybackRecorded => {
                let apply_denoise = self.config.audio_input.effective_strength() > 0.0;
                let strength = self.config.audio_input.effective_strength();
                self.config.audio_input.is_playing = true;
                self.push_log(format!(
                    "Playing recorded sample (denoise={apply_denoise}, strength={strength:.2})"
                ));
                Task::perform(
                    async move {
                        let mut guard = backend.lock().await;
                        guard.play_recorded_audio(apply_denoise, strength);
                    },
                    |_| Message::TickWaveform,
                )
            }
            Message::ToggleCaptions(enabled) => {
                self.config.captions.enabled = enabled;
                self.push_log(format!("Live captions -> {enabled}"));
                self.sync_captions(backend)
            }
            Message::SetCaptionsLanguage(lang) => {
                self.config.captions.language = lang;
                self.sync_captions(backend)
            }
            Message::SetCaptionsFont(font) => {
                self.config.captions.font_family = font;
                self.sync_captions(backend)
            }
            Message::SetCaptionsFontSize(size) => {
                self.config.captions.font_size = size;
                self.sync_captions(backend)
            }
            Message::SetCaptionsBgHex(hex) => {
                self.config.captions.bg_hex = hex;
                self.sync_captions(backend)
            }
            Message::SetCaptionsPosition(pos) => {
                self.config.captions.position = pos;
                self.sync_captions(backend)
            }
            Message::RefreshHardwareEndpoints => Task::perform(
                async move { backend.lock().await.list_hardware_endpoints() },
                Message::HardwareEndpointsLoaded,
            ),
            Message::HardwareEndpointsLoaded(endpoints) => {
                let mut tasks = Vec::new();
                if !endpoints.anc_eligible && self.config.audio_input.anc_enabled {
                    self.config.audio_input.anc_enabled = false;
                    self.push_log("ANC disabled: requires inbuilt mic + separate headset/earphone");
                    tasks.push(self.sync_anc(backend.clone()));
                }
                if !endpoints.has_dual_ir_camera && self.config.webcam.ir_fusion {
                    self.config.webcam.ir_fusion = false;
                    tasks.push(self.sync_webcam(backend.clone()));
                }
                self.settings.endpoints = endpoints;
                if tasks.is_empty() {
                    Task::none()
                } else {
                    Task::batch(tasks)
                }
            }
            Message::SelectInputCamera(cam) => {
                self.settings.input_camera = cam;
                self.sync_studio_hardware(backend)
            }
            Message::SelectStudioCamera(cam) => {
                self.settings.studio_camera = cam;
                self.sync_studio_hardware(backend)
            }
            Message::SelectInputMic(mic) => {
                self.settings.input_mic = mic;
                self.sync_studio_hardware(backend)
            }
            Message::SelectStudioMic(mic) => {
                self.settings.studio_mic = mic;
                self.sync_studio_hardware(backend)
            }
            Message::SelectHardwareClass(class) => {
                self.settings.hardware_class = class;
                self.config.apply_settings(&self.settings);
                let _ = self.config.save();
                Task::none()
            }
            Message::SelectCategoryModel(cat, model_id) => {
                self.settings.selected_models.insert(cat, model_id);
                Task::none()
            }
            Message::MasterApplyModels => {
                self.config.apply_settings(&self.settings);
                let _ = self.config.save();
                let sel = self.settings.selected_models.clone();
                self.push_log("Applied selected AI models across backends");
                Task::perform(
                    async move {
                        let mut b = backend.lock().await;
                        b.apply_selected_models(&sel);
                        b.check_models()
                    },
                    Message::ModelsChecked,
                )
            }
            Message::RemoveUnusedModels => {
                let sel = self.settings.selected_models.clone();
                self.push_log("Removing unused models from disk");
                Task::perform(
                    async move { backend.lock().await.remove_unused_models(&sel) },
                    Message::ModelsRemoved,
                )
            }
            Message::ModelsRemoved(result) => {
                match result {
                    Ok(summary) => {
                        self.model_status = summary;
                        self.push_log("Unused models removed");
                    }
                    Err(e) => {
                        self.model_download_error = Some(e.clone());
                        self.push_log(format!("Failed to remove unused models: {e}"));
                    }
                }
                Task::none()
            }
            Message::ToggleVideoBackendNode(b) => {
                if !self.settings.video_expanded.remove(&b) {
                    self.settings.video_expanded.insert(b);
                }
                Task::none()
            }
            Message::ToggleAudioBackendNode(b) => {
                if !self.settings.audio_expanded.remove(&b) {
                    self.settings.audio_expanded.insert(b);
                }
                Task::none()
            }
            Message::SelectVideoDevice(dev) => {
                self.settings.video_device = dev.clone();
                self.clamp_webcam_to_capabilities();
                self.config.apply_settings(&self.settings);
                let _ = self.config.save();
                self.push_log(format!("Video device -> {} [{}]", dev.name, dev.backend));
                Task::perform(
                    async move {
                        backend.lock().await.set_video_device(&dev);
                    },
                    |_| Message::TickPressure,
                )
            }
            Message::SelectAudioDevice(dev) => {
                self.settings.audio_device = dev.clone();
                self.config.apply_settings(&self.settings);
                let _ = self.config.save();
                self.push_log(format!("Audio device -> {}", dev.name));
                Task::perform(
                    async move {
                        backend.lock().await.set_audio_device(&dev);
                    },
                    |_| Message::TickPressure,
                )
            }
            Message::ToggleRunInBackground(enabled) => {
                self.settings.run_in_background = enabled;
                self.config.apply_settings(&self.settings);
                let _ = self.config.save();
                Task::none()
            }
            Message::ToggleAutostart(enabled) => {
                self.settings.autostart = enabled;
                self.config.apply_settings(&self.settings);
                let _ = self.config.save();
                let exe = std::env::current_exe()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| "studio-effects-ui".to_string());
                let _ = AppConfig::sync_autostart_desktop_entry(enabled, &exe);
                Task::none()
            }
            Message::ToggleRespectBoundaries(enabled) => {
                self.settings.respect_system_boundaries = enabled;
                self.overload_since = None;
                self.config.apply_settings(&self.settings);
                let _ = self.config.save();
                self.push_log(format!("Respect system boundaries -> {enabled}"));
                Task::none()
            }
            Message::ClearDebugLogs => {
                self.debug_logs.clear();
                Task::none()
            }
            Message::ToggleDebugLogs(enabled) => {
                self.settings.debug_logs_enabled = enabled;
                self.config.apply_settings(&self.settings);
                let _ = self.config.save();
                if enabled {
                    self.push_log("Debug logging enabled");
                }
                Task::none()
            }
            Message::ResumeFromSuspend => {
                self.settings.suspended = false;
                self.overload_since = None;
                self.push_log("Resumed Linux Studio services");
                self.refresh_tray();
                Task::perform(
                    async move {
                        backend.lock().await.set_suspended(false);
                    },
                    |_| Message::TickPressure,
                )
            }
            Message::RerunBenchmark => {
                self.route = AppRoute::Benchmark;
                Task::done(Message::RunBenchmark)
            }
            Message::ReportIssue => {
                match build_issue_report_zip(&self.config, &self.debug_logs) {
                    Ok(path) => {
                        self.settings.issue_report_status =
                            Some(format!("Saved report: {}", path.display()));
                        self.push_log(format!("Generated issue report {}", path.display()));
                        open_mailto_with_report(&path);
                    }
                    Err(e) => {
                        self.settings.issue_report_status =
                            Some(format!("Report error: {e}"));
                    }
                }
                Task::none()
            }
            Message::ToggleVideoPreview => {
                self.video_preview_enabled = !self.video_preview_enabled;
                let enabled = self.video_preview_enabled;
                if !enabled {
                    self.preview_handle = None;
                }
                self.push_log(if enabled {
                    "Video live preview enabled"
                } else {
                    "Video live preview paused"
                });
                Task::batch([
                    self.sync_privacy_indicator(),
                    Task::perform(
                        async move {
                            backend.lock().await.set_video_preview_enabled(enabled);
                        },
                        move |_| {
                            if enabled {
                                Message::TickPreview
                            } else {
                                Message::Noop
                            }
                        },
                    ),
                ])
            }
            Message::ToggleAudioPreview => {
                self.audio_preview_enabled = !self.audio_preview_enabled;
                let enabled = self.audio_preview_enabled;
                if !enabled {
                    self.waveform.clear();
                }
                self.push_log(if enabled {
                    "Audio live preview enabled"
                } else {
                    "Audio live preview paused"
                });
                Task::batch([
                    self.sync_privacy_indicator(),
                    Task::perform(
                        async move {
                            backend.lock().await.set_audio_preview_enabled(enabled);
                        },
                        move |_| {
                            if enabled {
                                Message::TickWaveform
                            } else {
                                Message::Noop
                            }
                        },
                    ),
                ])
            }
            Message::TickPreview => Task::perform(
                async move { backend.lock().await.poll_preview_frame() },
                Message::PreviewFrameReady,
            ),
            Message::PreviewFrameReady(frame) => {
                if let Some(f) = frame {
                    self.preview_handle = Some(image::Handle::from_rgba(f.width, f.height, f.rgba));
                }
                Task::none()
            }
            Message::TickWaveform => Task::perform(
                async move { backend.lock().await.poll_waveform() },
                Message::WaveformReady,
            ),
            Message::WaveformReady(samples) => {
                self.waveform = samples;
                Task::none()
            }
            Message::TickPressure => Task::perform(
                async move {
                    let mut pressure = backend.lock().await.poll_pressure();
                    if let Some(ram_swap) = read_ram_plus_swap_percent() {
                        pressure.memory_swap_percent = ram_swap;
                    }
                    pressure
                },
                Message::PressureReady,
            ),
            Message::PressureReady(pressure) => {
                self.settings.pressure = pressure;
                if self.evaluate_resource_boundaries(pressure, Instant::now()) {
                    self.refresh_tray();
                    return Task::perform(
                        async move {
                            backend.lock().await.set_suspended(true);
                            send_desktop_notification(
                                "Linux Studio Services Suspended",
                                "Suspending Linux Studio services due to low resource available",
                            )
                            .await;
                        },
                        |_| Message::Noop,
                    );
                }
                Task::none()
            }
        }
    }

    fn sync_studio_hardware<B: StudioBackend + 'static>(
        &mut self,
        backend: Arc<Mutex<B>>,
    ) -> Task<Message> {
        self.config.apply_settings(&self.settings);
        let _ = self.config.save();
        let in_cam = self.settings.input_camera.clone();
        let out_cam = self.settings.studio_camera.clone();
        let in_mic = self.settings.input_mic.clone();
        let out_mic = self.settings.studio_mic.clone();
        self.push_log(format!(
            "Studio hardware routing: cam [{in_cam} -> {out_cam}], mic [{in_mic} -> {out_mic}]"
        ));
        Task::perform(
            async move {
                backend.lock().await.set_studio_hardware(
                    Some(&in_cam),
                    Some(&out_cam),
                    Some(&in_mic),
                    Some(&out_mic),
                );
            },
            |_| Message::Noop,
        )
    }

    fn sync_privacy_indicator(&self) -> Task<Message> {
        let camera_active = !self.settings.suspended
            && ((self.main_window.is_some() && self.video_preview_enabled)
                || (self.config.master_enabled && self.config.webcam.is_active()));
        let mic_active = !self.settings.suspended
            && ((self.main_window.is_some() && self.audio_preview_enabled)
                || (self.config.master_enabled && self.config.audio_input.is_active()));
        Task::perform(
            sync_hardware_privacy_indicator(camera_active, mic_active),
            |_| Message::Noop,
        )
    }

    fn sync_webcam<B: StudioBackend + 'static>(&self, backend: Arc<Mutex<B>>) -> Task<Message> {
        let cam = self.config.webcam.clone();
        let _ = self.config.save();
        self.refresh_tray();
        Task::batch([
            self.sync_privacy_indicator(),
            Task::perform(
                async move {
                    backend.lock().await.apply_webcam_settings(
                        cam.upscale_level,
                        cam.native_res_p,
                        cam.background,
                        cam.eye_contact,
                        cam.auto_framing,
                        cam.video_denoise,
                        cam.ir_fusion,
                    );
                },
                |_| Message::TickPreview,
            ),
        ])
    }

    fn sync_anc<B: StudioBackend + 'static>(&self, backend: Arc<Mutex<B>>) -> Task<Message> {
        let enabled = self.config.audio_input.anc_enabled;
        let strength = self.config.audio_input.anc_strength;
        let _ = self.config.save();
        self.refresh_tray();
        Task::batch([
            self.sync_privacy_indicator(),
            Task::perform(
                async move {
                    backend.lock().await.apply_anc_settings(enabled, strength);
                },
                |_| Message::TickWaveform,
            ),
        ])
    }

    fn sync_audio_input<B: StudioBackend + 'static>(&self, backend: Arc<Mutex<B>>) -> Task<Message> {
        let auto = self.config.audio_input.denoise_mode == DenoiseMode::Auto;
        let strength = self.config.audio_input.effective_strength();
        let _ = self.config.save();
        self.refresh_tray();
        Task::batch([
            self.sync_privacy_indicator(),
            Task::perform(
                async move {
                    backend.lock().await.apply_audio_denoise(auto, strength);
                },
                |_| Message::TickWaveform,
            ),
        ])
    }

    fn sync_captions<B: StudioBackend + 'static>(&self, backend: Arc<Mutex<B>>) -> Task<Message> {
        let cap = self.config.captions.clone();
        let _ = self.config.save();
        self.refresh_tray();
        Task::perform(
            async move {
                backend.lock().await.apply_captions_settings(&cap);
            },
            |_| Message::TickPressure,
        )
    }

    pub fn view(&self, _id: window::Id) -> iced::Element<'_, Message> {
        views::root_view(self)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            window::events().map(|(id, e)| Message::WindowEvent(id, e)),
            Subscription::run(tray_stream),
            portal_theme_subscription(),
        ];

        // Monitor system resource boundaries even in background if enabled & services are active
        if self.benchmark_running || (self.settings.respect_system_boundaries && self.config.has_any_active_effect()) {
            subs.push(
                iced::time::every(Duration::from_secs(1)).map(|_| Message::TickPressure),
            );
        }

        if self.main_window.is_some() && self.route == AppRoute::Main {
            match (self.main_tab, self.video_sub_tab, self.audio_sub_tab) {
                (MainTab::Video, VideoSubTab::Webcam, _) if self.video_preview_enabled => {
                    subs.push(
                        iced::time::every(Duration::from_millis(66))
                            .map(|_| Message::TickPreview),
                    );
                }
                (MainTab::Audio, _, AudioSubTab::Input)
                    if self.audio_preview_enabled
                        || self.config.audio_input.is_recording
                        || self.config.audio_input.is_playing =>
                {
                    subs.push(
                        iced::time::every(Duration::from_millis(50))
                            .map(|_| Message::TickWaveform),
                    );
                }
                (MainTab::Settings, _, _) => {
                    subs.push(
                        iced::time::every(Duration::from_millis(750))
                            .map(|_| Message::TickPressure),
                    );
                }
                _ => {}
            }
        }

        Subscription::batch(subs)
    }
}

static TRAY_TX: OnceLock<broadcast::Sender<TrayCommand>> = OnceLock::new();

pub fn init_tray_channel() -> broadcast::Sender<TrayCommand> {
    TRAY_TX
        .get_or_init(|| {
            let (tx, _rx) = broadcast::channel(32);
            tx
        })
        .clone()
}

fn tray_stream() -> impl Stream<Item = Message> {
    stream::channel(16, |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
        let Some(tx) = TRAY_TX.get() else {
            std::future::pending::<()>().await;
            return;
        };
        let mut rx = tx.subscribe();
        loop {
            match rx.recv().await {
                Ok(cmd) => {
                    let _ = output.send(Message::TrayCommand(cmd)).await;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}
