use crate::models::HardwareClass;
use std::collections::HashSet;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpscaleMode {
    None,
    Low,
    Medium,
    High,
    Custom,
}

impl UpscaleMode {
    pub const ALL: [UpscaleMode; 5] = [
        UpscaleMode::None,
        UpscaleMode::Low,
        UpscaleMode::Medium,
        UpscaleMode::High,
        UpscaleMode::Custom,
    ];

    pub fn effective_strength(self, custom_value: f32) -> f32 {
        match self {
            UpscaleMode::None => 0.0,
            UpscaleMode::Low => 0.25,
            UpscaleMode::Medium => 0.55,
            UpscaleMode::High => 0.85,
            UpscaleMode::Custom => custom_value.clamp(0.0, 1.0),
        }
    }
}

impl std::fmt::Display for UpscaleMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            UpscaleMode::None => "None",
            UpscaleMode::Low => "Low",
            UpscaleMode::Medium => "Medium",
            UpscaleMode::High => "High",
            UpscaleMode::Custom => "Custom",
        })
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
    pub upscale_mode: UpscaleMode,
    pub custom_upscale: f32,
    pub resolution_p: u16,
    pub background: BackgroundEffect,
    pub eye_contact: EyeContactMode,
    pub auto_framing: bool,
}

impl Default for WebcamState {
    fn default() -> Self {
        Self {
            upscale_mode: UpscaleMode::None,
            custom_upscale: 0.5,
            resolution_p: 720,
            background: BackgroundEffect::None,
            eye_contact: EyeContactMode::None,
            auto_framing: false,
        }
    }
}

impl WebcamState {
    pub fn is_active(&self) -> bool {
        self.upscale_mode != UpscaleMode::None
            || self.background != BackgroundEffect::None
            || self.eye_contact != EyeContactMode::None
            || self.auto_framing
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioInputState {
    pub denoise_mode: DenoiseMode,
    pub custom_strength: f32,
    #[serde(skip)]
    pub is_recording: bool,
    #[serde(skip)]
    pub has_recording: bool,
    #[serde(skip)]
    pub is_playing: bool,
}

impl Default for AudioInputState {
    fn default() -> Self {
        Self {
            denoise_mode: DenoiseMode::Auto,
            custom_strength: 0.0,
            is_recording: false,
            has_recording: false,
            is_playing: false,
        }
    }
}

impl AudioInputState {
    pub fn is_active(&self) -> bool {
        self.denoise_mode == DenoiseMode::Auto || self.custom_strength > 0.01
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
    pub pressure: BackendPressure,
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
    ModelsDownloaded(Result<ModelStatusSummary, String>),
    ToggleMaster(bool),
    RunBenchmark,
    BenchmarkStep(usize),
    BenchmarkStepDone(usize, BackendCapabilities),
    BenchmarkFinished(Vec<BackendCapabilities>),

    // Navigation
    SelectMainTab(MainTab),
    SelectVideoSubTab(VideoSubTab),
    SelectAudioSubTab(AudioSubTab),

    // Webcam
    SetUpscaleMode(UpscaleMode),
    SetCustomUpscale(f32),
    SetResolution(u16),
    SetBackgroundEffect(BackgroundEffect),
    SetEyeContact(EyeContactMode),
    ToggleAutoFraming(bool),

    // Audio Input
    SetDenoiseMode(DenoiseMode),
    SetDenoiseStrength(f32),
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
    ToggleLivePreview,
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
    pub model_download_error: Option<String>,
    pub benchmark_running: bool,
    pub benchmark_current: Option<ComputeBackend>,
    pub benchmark_progress: f32,
    pub benchmark_results: Vec<BackendCapabilities>,
    pub preview_enabled: bool,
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
            pressure: BackendPressure::default(),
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
            model_download_error: None,
            benchmark_running: false,
            benchmark_current: None,
            benchmark_progress: 0.0,
            benchmark_results: Vec::new(),
            preview_enabled: true,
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

    pub fn supported_upscale_modes(&self) -> Vec<UpscaleMode> {
        let tier = self
            .active_video_capabilities()
            .map(|c| c.max_upscale_tier)
            .unwrap_or(4);
        match tier {
            0 => vec![UpscaleMode::None],
            1 => vec![UpscaleMode::None, UpscaleMode::Low],
            2 => vec![UpscaleMode::None, UpscaleMode::Low, UpscaleMode::Medium],
            3 => vec![
                UpscaleMode::None,
                UpscaleMode::Low,
                UpscaleMode::Medium,
                UpscaleMode::High,
            ],
            _ => UpscaleMode::ALL.to_vec(),
        }
    }

    fn clamp_webcam_to_capabilities(&mut self) {
        let res = self.supported_resolutions();
        if let Some(&min_p) = res.first() {
            if self.config.webcam.resolution_p < min_p || !res.contains(&self.config.webcam.resolution_p) {
                self.config.webcam.resolution_p = min_p;
            }
        }
        let modes = self.supported_upscale_modes();
        if !modes.contains(&self.config.webcam.upscale_mode) {
            self.config.webcam.upscale_mode = *modes.last().unwrap_or(&UpscaleMode::None);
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
            parts.push(format!("Webcam ({}p)", self.config.webcam.resolution_p));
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
                self.downloading_models = true;
                self.model_download_error = None;
                self.push_log("Downloading missing Studio models");
                Task::perform(
                    async move { backend.lock().await.download_missing_models() },
                    Message::ModelsDownloaded,
                )
            }
            Message::ModelsDownloaded(result) => {
                self.downloading_models = false;
                match result {
                    Ok(summary) => {
                        self.model_status = summary;
                        self.push_log("All Studio models downloaded");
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
            Message::TrayCommand(TrayCommand::OpenOrToggle) | Message::OpenMainWindow => {
                if let Some(id) = self.main_window {
                    return window::gain_focus(id);
                }
                // Respect native DE window decorations; intercept CloseRequested for background mode
                let (id, open_task) = window::open(window::Settings {
                    size: iced::Size::new(540.0, 720.0),
                    min_size: Some(iced::Size::new(480.0, 600.0)),
                    decorations: true,
                    exit_on_close_request: false,
                    resizable: true,
                    ..Default::default()
                });
                self.main_window = Some(id);
                self.push_log("Opened main window");

                let b_open = backend.clone();
                let open_hw = Task::perform(
                    async move {
                        let mut b = b_open.lock().await;
                        b.set_window_open(true);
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
                                self.push_log("Window closed to background tray (waiting for active Studio hardware)");
                                return Task::batch([
                                    window::close(id),
                                    self.sync_privacy_indicator(),
                                    Task::perform(
                                        async move {
                                            backend.lock().await.set_window_open(false);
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
                            self.push_log("Window unfocused; minimized to tray (waiting for active Studio hardware)");
                            return Task::batch([
                                window::close(id),
                                self.sync_privacy_indicator(),
                                Task::perform(
                                    async move {
                                        backend.lock().await.set_window_open(false);
                                    },
                                    |_| Message::Noop,
                                ),
                            ]);
                        }
                        window::Event::Closed => {
                            self.main_window = None;
                            return Task::batch([
                                self.sync_privacy_indicator(),
                                Task::perform(
                                    async move {
                                        backend.lock().await.set_window_open(false);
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
                self.benchmark_progress = 0.0;
                self.benchmark_current = Some(ComputeBackend::ALL[0]);
                self.push_log("Started hardware benchmark");
                Task::batch([
                    Task::done(Message::TickPressure),
                    Task::done(Message::BenchmarkStep(0)),
                ])
            }
            Message::BenchmarkStep(idx) => {
                if idx >= ComputeBackend::ALL.len() {
                    return Task::done(Message::BenchmarkFinished(self.benchmark_results.clone()));
                }
                let target = ComputeBackend::ALL[idx];
                self.benchmark_current = Some(target);
                Task::perform(
                    async move {
                        tokio::time::sleep(Duration::from_millis(180)).await;
                        let mut guard = backend.lock().await;
                        (idx, guard.probe_single_backend(target))
                    },
                    |(i, cap)| Message::BenchmarkStepDone(i, cap),
                )
            }
            Message::BenchmarkStepDone(idx, cap) => {
                self.benchmark_results.push(cap);
                self.benchmark_progress = (idx + 1) as f32 / ComputeBackend::ALL.len() as f32;
                let next = idx + 1;
                if next < ComputeBackend::ALL.len() {
                    Task::batch([
                        Task::done(Message::TickPressure),
                        Task::done(Message::BenchmarkStep(next)),
                    ])
                } else {
                    Task::done(Message::BenchmarkFinished(self.benchmark_results.clone()))
                }
            }
            Message::BenchmarkFinished(caps) => {
                self.benchmark_running = false;
                self.config.capabilities = caps;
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
                    self.config.apply_settings(&self.settings);
                }
                self.clamp_webcam_to_capabilities();
                let _ = self.config.save();
                self.push_log("Hardware benchmark completed");
                self.route = AppRoute::Main;
                let vdev = self.settings.video_device.clone();
                let adev = self.settings.audio_device.clone();
                Task::perform(
                    async move {
                        let mut b = backend.lock().await;
                        b.set_video_device(&vdev);
                        b.set_audio_device(&adev);
                    },
                    |_| Message::TickPressure,
                )
            }
            Message::SelectMainTab(tab) => {
                self.main_tab = tab;
                if tab == MainTab::Settings {
                    return Task::done(Message::CheckModels);
                }
                Task::none()
            }
            Message::SelectVideoSubTab(sub) => {
                self.video_sub_tab = sub;
                Task::none()
            }
            Message::SelectAudioSubTab(sub) => {
                self.audio_sub_tab = sub;
                Task::none()
            }
            Message::SetUpscaleMode(mode) => {
                self.config.webcam.upscale_mode = mode;
                self.push_log(format!("Webcam upscale -> {mode}"));
                self.sync_webcam(backend)
            }
            Message::SetCustomUpscale(v) => {
                self.config.webcam.custom_upscale = v;
                self.sync_webcam(backend)
            }
            Message::SetResolution(p) => {
                self.config.webcam.resolution_p = p;
                self.push_log(format!("Webcam resolution -> {p}p"));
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
            Message::SetDenoiseMode(mode) => {
                self.config.audio_input.denoise_mode = mode;
                self.push_log(format!("Mic denoise -> {mode}"));
                self.sync_audio_input(backend)
            }
            Message::SetDenoiseStrength(strength) => {
                self.config.audio_input.custom_strength = strength;
                self.sync_audio_input(backend)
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
                self.settings.endpoints = endpoints;
                Task::none()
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
                self.push_log(format!("Hardware scale set to {}", class.label()));
                Task::perform(
                    async move {
                        let mut b = backend.lock().await;
                        b.set_hardware_class(class);
                        b.check_models()
                    },
                    Message::ModelsChecked,
                )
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
            Message::ToggleLivePreview => {
                self.preview_enabled = !self.preview_enabled;
                let enabled = self.preview_enabled;
                if !enabled {
                    self.preview_handle = None;
                }
                self.push_log(if enabled {
                    "Live preview enabled"
                } else {
                    "Live preview paused"
                });
                Task::batch([
                    self.sync_privacy_indicator(),
                    Task::perform(
                        async move {
                            backend.lock().await.set_preview_enabled(enabled);
                        },
                        move |_| {
                            if enabled {
                                Message::TickPreview
                            } else {
                                Message::TickWaveform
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
            && ((self.main_window.is_some() && self.preview_enabled)
                || (self.config.master_enabled && self.config.webcam.is_active()));
        let mic_active = !self.settings.suspended
            && ((self.main_window.is_some() && self.preview_enabled)
                || (self.config.master_enabled && self.config.audio_input.is_active()));
        Task::perform(
            sync_hardware_privacy_indicator(camera_active, mic_active),
            |_| Message::Noop,
        )
    }

    fn sync_webcam<B: StudioBackend + 'static>(&self, backend: Arc<Mutex<B>>) -> Task<Message> {
        let cam = self.config.webcam.clone();
        let strength = cam.upscale_mode.effective_strength(cam.custom_upscale);
        let _ = self.config.save();
        self.refresh_tray();
        Task::batch([
            self.sync_privacy_indicator(),
            Task::perform(
                async move {
                    backend.lock().await.apply_webcam_settings(
                        strength,
                        cam.resolution_p,
                        cam.background,
                        cam.eye_contact,
                        cam.auto_framing,
                    );
                },
                |_| Message::TickPreview,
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
                (MainTab::Video, VideoSubTab::Webcam, _) if self.preview_enabled => {
                    subs.push(
                        iced::time::every(Duration::from_millis(66))
                            .map(|_| Message::TickPreview),
                    );
                }
                (MainTab::Audio, _, AudioSubTab::Input)
                    if self.preview_enabled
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
