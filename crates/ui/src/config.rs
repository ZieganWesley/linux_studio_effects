use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::backend::{BackendCapabilities, BackendDevice, ComputeBackend};
use crate::models::{HardwareClass, ModelBenchmarkEntry, ModelCategory};
use crate::state::{AudioInputState, CaptionsState, SettingsState, WebcamState};

fn default_input_camera() -> String {
    "Auto-detect".to_string()
}
fn default_studio_camera() -> String {
    "Studio Camera (v4l2loopback)".to_string()
}
fn default_input_mic() -> String {
    "System Default Mic".to_string()
}
fn default_studio_mic() -> String {
    "Studio Mic (CleanMic)".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub master_enabled: bool,
    pub benchmark_completed: bool,
    #[serde(default)]
    pub hardware_class: HardwareClass,
    #[serde(default = "default_input_camera")]
    pub input_camera: String,
    #[serde(default = "default_studio_camera")]
    pub studio_camera: String,
    #[serde(default = "default_input_mic")]
    pub input_mic: String,
    #[serde(default = "default_studio_mic")]
    pub studio_mic: String,
    pub capabilities: Vec<BackendCapabilities>,
    #[serde(default)]
    pub model_benchmarks: Vec<ModelBenchmarkEntry>,
    #[serde(default)]
    pub selected_models: HashMap<ModelCategory, String>,
    pub video_device: BackendDevice,
    pub audio_device: BackendDevice,
    pub webcam: WebcamState,
    pub audio_input: AudioInputState,
    pub captions: CaptionsState,
    pub run_in_background: bool,
    pub autostart: bool,
    pub respect_system_boundaries: bool,
    pub debug_logs_enabled: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_cpu = BackendDevice {
            id: "cpu:0".to_string(),
            backend: ComputeBackend::Cpu,
            name: "Host CPU".to_string(),
        };
        Self {
            master_enabled: true,
            benchmark_completed: false,
            hardware_class: HardwareClass::detect_host(),
            input_camera: default_input_camera(),
            studio_camera: default_studio_camera(),
            input_mic: default_input_mic(),
            studio_mic: default_studio_mic(),
            capabilities: Vec::new(),
            model_benchmarks: Vec::new(),
            selected_models: HashMap::new(),
            video_device: default_cpu.clone(),
            audio_device: default_cpu,
            webcam: WebcamState::default(),
            audio_input: AudioInputState::default(),
            captions: CaptionsState::default(),
            run_in_background: true,
            autostart: false,
            respect_system_boundaries: true,
            debug_logs_enabled: false,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("studio-effects-ui").join("config.toml"))
    }

    pub fn load_or_default() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(content) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        toml::from_str(&content).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::config_path() else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let serialized = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(path, serialized)
    }

    pub fn has_any_active_effect(&self) -> bool {
        self.master_enabled
            && (self.webcam.is_active() || self.audio_input.is_active() || self.captions.enabled)
    }

    pub fn apply_settings(&mut self, settings: &SettingsState) {
        self.hardware_class = settings.hardware_class;
        self.selected_models = settings.selected_models.clone();
        self.input_camera = settings.input_camera.clone();
        self.studio_camera = settings.studio_camera.clone();
        self.input_mic = settings.input_mic.clone();
        self.studio_mic = settings.studio_mic.clone();
        self.video_device = settings.video_device.clone();
        self.audio_device = settings.audio_device.clone();
        self.run_in_background = settings.run_in_background;
        self.autostart = settings.autostart;
        self.respect_system_boundaries = settings.respect_system_boundaries;
        self.debug_logs_enabled = settings.debug_logs_enabled;
    }

    /// Writes or removes the XDG autostart desktop entry in `~/.config/autostart/`.
    pub fn sync_autostart_desktop_entry(enabled: bool, exec_path: &str) -> std::io::Result<()> {
        let Some(config_dir) = dirs::config_dir() else {
            return Ok(());
        };
        let autostart_dir = config_dir.join("autostart");
        let desktop_file = autostart_dir.join("studio-effects-ui.desktop");

        if enabled {
            std::fs::create_dir_all(&autostart_dir)?;
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=Studio Effects\nExec={exec_path} --minimized\nX-GNOME-Autostart-enabled=true\nTerminal=false\n"
            );
            std::fs::write(desktop_file, content)?;
        } else if desktop_file.exists() {
            std::fs::remove_file(desktop_file)?;
        }
        Ok(())
    }

    /// Installs the XDG `.desktop` entry and theme-aware (`currentColor`) scalable + symbolic SVGs
    /// into `~/.local/share/` so Wayland taskbars and app launchers resolve `studio-effects-ui`.
    pub fn install_desktop_entry_and_icons(exec_path: &str) -> std::io::Result<()> {
        let Some(data_dir) = dirs::data_dir() else {
            return Ok(());
        };
        Self::install_desktop_entry_and_icons_in(&data_dir, exec_path)
    }

    pub fn install_desktop_entry_and_icons_in(
        data_dir: &std::path::Path,
        exec_path: &str,
    ) -> std::io::Result<()> {
        let apps_dir = data_dir.join("applications");
        let scalable_dir = data_dir.join("icons/hicolor/scalable/apps");
        let symbolic_dir = data_dir.join("icons/hicolor/symbolic/apps");

        std::fs::create_dir_all(&apps_dir)?;
        std::fs::create_dir_all(&scalable_dir)?;
        std::fs::create_dir_all(&symbolic_dir)?;

        let desktop_content = format!(
            "[Desktop Entry]\nType=Application\nName=Studio Effects\nComment=Wayland Studio Effects control center\nExec={exec_path}\nIcon=studio-effects-ui\nTerminal=false\nCategories=AudioVideo;Audio;Video;Utility;\nStartupWMClass=studio-effects-ui\n"
        );
        std::fs::write(apps_dir.join("studio-effects-ui.desktop"), desktop_content)?;
        std::fs::write(
            scalable_dir.join("studio-effects-ui.svg"),
            crate::tray::APP_ICON_SVG.as_bytes(),
        )?;
        std::fs::write(
            symbolic_dir.join("studio-effects-ui-symbolic.svg"),
            crate::tray::APP_ICON_SVG.as_bytes(),
        )?;
        Ok(())
    }
}
