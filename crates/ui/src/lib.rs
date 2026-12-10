//! `studio-ui` — Lightweight Wayland-native Studio Effects UI crate.
//!
//! Designed for SBCs and Linux Wayland desktops with minimal runtime dependencies:
//! - Uses `iced` 0.14 with `tiny-skia` software rendering (no GPU/Vulkan/GTK/Qt runtime required).
//! - Runs as a `ksni` system tray daemon that destroys the UI window when minimized/unfocused.
//! - Syncs light/dark, accent colors, and DE scaling from `org.freedesktop.portal.Settings`.

pub mod backend;
pub mod config;
pub mod diagnostics;
pub mod models;
pub mod real_backend;
pub mod state;
pub mod theme;
pub mod tray;
pub mod views;

use std::sync::Arc;
use tokio::sync::Mutex;

pub use backend::{
    BackendCapabilities, BackendDevice, BackendPressure, ComputeBackend, HardwareEndpoints, MockBackend, ModelInfo,
    ModelStatusSummary, PreviewFrame, StudioBackend, WaveformSample,
};
pub use config::AppConfig;
pub use models::{specs_for_class, HardwareClass, TierModelSpec};
pub use real_backend::RealStudioBackend;
pub use state::{
    AppRoute, AudioInputState, AudioSubTab, BackgroundEffect, CaptionsState, EyeContactMode,
    MainTab, OverlayPosition, SettingsState, StudioState, UpscaleLevel, VideoSubTab, WebcamState,
};

/// Launch the Studio UI daemon with any implementation of [`StudioBackend`].
pub fn run_ui<B: StudioBackend + 'static>(backend: B) -> iced::Result {
    let shared_backend: Arc<Mutex<B>> = Arc::new(Mutex::new(backend));
    let config = AppConfig::load_or_default();
    let exec_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "studio-effects".to_string());
    let _ = AppConfig::install_desktop_entry_and_icons(&exec_path);

    let tray_tx = state::init_tray_channel();
    let tray_handle = tray::spawn_tray_service(tray_tx, config.has_any_active_effect());

    iced::daemon(
        move || StudioState::new(config.clone(), tray_handle.clone()),
        move |state: &mut StudioState, message| state.update(message, shared_backend.clone()),
        StudioState::view,
    )
    .title(StudioState::title)
    .theme(StudioState::theme)
    .scale_factor(StudioState::scale_factor)
    .subscription(StudioState::subscription)
    .run()
}
