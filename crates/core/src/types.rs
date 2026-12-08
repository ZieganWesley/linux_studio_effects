use serde::{Deserialize, Serialize};

use crate::StudioError;

/// Processing device preference for NPU inference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DevicePreference {
    #[default]
    Auto,
    Npu,
    IGpu,
    Cpu,
}

/// Resolution for a video frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Resolution {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub fn pixels(&self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

/// A raw video frame buffer (RGB24 or RGBA).
#[derive(Debug, Clone)]
pub struct RawFrame {
    pub data: Vec<u8>,
    pub resolution: Resolution,
    pub format: PixelFormat,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    Rgb24,
    Rgba32,
    Yuv420,
}

/// Effect intensity levels (0.0 = off, 1.0 = max).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EffectLevels {
    pub portrait_blur: f32,
    pub auto_frame: f32,
    pub eye_contact: f32,
    pub upscale: f32,
    pub mic_denoise: f32,
}

impl Default for EffectLevels {
    fn default() -> Self {
        Self {
            portrait_blur: 1.0,
            auto_frame: 0.8,
            eye_contact: 0.5,
            upscale: 1.0,
            mic_denoise: 1.0,
        }
    }
}

/// Auto-frame configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoFrameConfig {
    pub enabled: bool,
    pub min_zoom: f32,
    pub max_zoom: f32,
    pub padding: f32,
    pub smoothing: f32,
}

impl Default for AutoFrameConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_zoom: 1.0,
            max_zoom: 2.0,
            padding: 0.15,
            smoothing: 0.3,
        }
    }
}

/// Eye contact correction mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EyeContactMode {
    #[default]
    Off,
    Natural,
    GazeLock,
}

/// Upscaler configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpscalerConfig {
    pub enabled: bool,
    pub scale_factor: u32,
    pub model: UpscalerModel,
    #[serde(default = "default_use_gpu")]
    pub use_gpu: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UpscalerModel {
    #[default]
    EsrganTiny,
    Fsrcnn,
}

impl Default for UpscalerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            scale_factor: 2,
            model: UpscalerModel::EsrganTiny,
            use_gpu: false,
        }
    }
}

fn default_use_gpu() -> bool {
    false
}

/// Caption display configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptionConfig {
    pub enabled: bool,
    pub language: String,
    pub overlay_position: CaptionPosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CaptionPosition {
    #[default]
    Bottom,
    Top,
}

impl Default for CaptionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            language: "en".to_string(),
            overlay_position: CaptionPosition::Bottom,
        }
    }
}

/// OCR configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrConfig {
    pub enabled: bool,
    pub language: String,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            language: "eng".to_string(),
        }
    }
}

/// Audio denoise configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDenoiseConfig {
    pub enabled: bool,
    pub vad_threshold: f32,
    pub echo_cancel: bool,
    #[serde(default = "default_audio_level")]
    pub level: f32,
    #[serde(default = "default_echo_cancel_delay")]
    pub echo_cancel_delay: usize,
}

impl Default for AudioDenoiseConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            vad_threshold: 0.5,
            echo_cancel: true,
            level: 1.0,
            echo_cancel_delay: 64,
        }
    }
}

fn default_audio_level() -> f32 {
    1.0
}

fn default_echo_cancel_delay() -> usize {
    64
}

fn default_model_dir() -> String {
    String::new()
}

/// Which inference runtime a backend should use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackendKind {
    #[default]
    /// Deterministic placeholder (no model required).
    Placeholder,
    /// ONNX Runtime on NPU.
    OnnxNpu,
    /// ONNX Runtime on CPU (fallback).
    OnnxCpu,
}

/// Reported device availability for NPU inference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DeviceAvailability {
    pub npu: bool,
    pub igpu: bool,
    pub cpu: bool,
}

impl DeviceAvailability {
    pub fn cpu_only() -> Self {
        Self {
            npu: false,
            igpu: false,
            cpu: true,
        }
    }
}

/// Full application configuration.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    pub device: DevicePreference,
    pub capture_resolution: Resolution,
    pub output_resolution: Resolution,
    pub effect_levels: EffectLevels,
    pub auto_frame: AutoFrameConfig,
    pub eye_contact_mode: EyeContactMode,
    pub upscaler: UpscalerConfig,
    pub captions: CaptionConfig,
    pub ocr: OcrConfig,
    pub audio_denoise: AudioDenoiseConfig,
    #[serde(default = "default_model_dir")]
    pub model_dir: String,
    pub virtual_camera_name: String,
    pub virtual_mic_name: String,
}

impl AppConfig {
    pub fn load(path: &str) -> Result<Self, StudioError> {
        let contents =
            std::fs::read_to_string(path).map_err(|e| StudioError::Config(e.to_string()))?;
        toml::from_str(&contents).map_err(|e| StudioError::Config(e.to_string()))
    }

    pub fn save(&self, path: &str) -> Result<(), StudioError> {
        let contents =
            toml::to_string_pretty(self).map_err(|e| StudioError::Config(e.to_string()))?;
        std::fs::write(path, contents).map_err(|e| StudioError::Config(e.to_string()))
    }

    pub fn profiles_dir() -> String {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        format!("{}/.config/studio-effects/profiles", home)
    }

    pub fn save_profile(&self, name: &str) -> Result<(), StudioError> {
        let dir = Self::profiles_dir();
        std::fs::create_dir_all(&dir).map_err(|e| StudioError::Config(e.to_string()))?;
        let path = format!("{}/{}.toml", dir, name);
        self.save(&path)
    }

    pub fn load_profile(name: &str) -> Result<Self, StudioError> {
        let path = format!("{}/{}.toml", Self::profiles_dir(), name);
        Self::load(&path)
    }

    pub fn list_profiles() -> Vec<String> {
        let dir = Self::profiles_dir();
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                if let Some(name) = e.path().file_stem().and_then(|s| s.to_str()) {
                    if e.path().extension().and_then(|x| x.to_str()) == Some("toml") {
                        out.push(name.to_string());
                    }
                }
            }
        }
        out.sort();
        out
    }

    pub fn default_path() -> String {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        format!("{}/.config/studio-effects/config.toml", home)
    }
}
