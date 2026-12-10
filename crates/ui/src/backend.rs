use serde::{Deserialize, Serialize};

use std::collections::HashMap;
use crate::models::{catalog_models, evaluate_model_suitability, specs_for_class, CatalogModelSpec, HardwareClass, ModelBenchmarkEntry, ModelCategory, ModelSuitability};

/// Available hardware compute backend categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComputeBackend {
    Cpu,
    Gpu,
    Npu,
    Tpu,
}

impl ComputeBackend {
    pub const ALL: [ComputeBackend; 4] = [
        ComputeBackend::Cpu,
        ComputeBackend::Gpu,
        ComputeBackend::Npu,
        ComputeBackend::Tpu,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ComputeBackend::Cpu => "CPU",
            ComputeBackend::Gpu => "GPU",
            ComputeBackend::Npu => "NPU",
            ComputeBackend::Tpu => "TPU",
        }
    }
}

impl std::fmt::Display for ComputeBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Specific hardware device under a compute backend (e.g., multiple GPUs).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BackendDevice {
    pub id: String,
    pub backend: ComputeBackend,
    pub name: String,
}

impl std::fmt::Display for BackendDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} — {}", self.backend.label(), self.name)
    }
}

/// Status of an AI/media model required for Studio Effects features.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub feature_name: String,
    pub size_mb: u64,
    pub present: bool,
}

/// Summary of model availability and approximate download size.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelStatusSummary {
    pub models: Vec<ModelInfo>,
    pub total_size_mb: u64,
    pub missing_size_mb: u64,
    pub has_unused_files: bool,
}

impl ModelStatusSummary {
    pub fn from_models(models: Vec<ModelInfo>) -> Self {
        let total_size_mb = models.iter().map(|m| m.size_mb).sum();
        let missing_size_mb = models
            .iter()
            .filter(|m| !m.present)
            .map(|m| m.size_mb)
            .sum();
        Self {
            models,
            total_size_mb,
            missing_size_mb,
            has_unused_files: false,
        }
    }

    pub fn has_missing(&self) -> bool {
        self.models.iter().any(|m| !m.present)
    }
}

/// Supported capabilities discovered during the first-run hardware benchmark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendCapabilities {
    pub backend: ComputeBackend,
    pub available: bool,
    pub devices: Vec<BackendDevice>,
    /// Supported video resolutions in vertical pixels (e.g., [240, 560, 720, 1080, 1440]).
    pub supported_resolutions_p: Vec<u16>,
    /// Maximum recommended upscale tier (0 = None, 1 = Low, 2 = Medium, 3 = High, 4 = Custom).
    pub max_upscale_tier: u8,
    pub supports_portrait_blur: bool,
    pub supports_eye_contact: bool,
    pub supports_auto_framing: bool,
    pub supports_mic_denoise: bool,
    pub score: u32,
}

/// Real-time resource pressure & processing delay across backends.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BackendPressure {
    pub cpu_percent: f32,
    pub gpu_percent: f32,
    pub npu_percent: f32,
    pub tpu_percent: f32,
    /// Combined RAM + Swap usage percentage (0.0..=100.0).
    pub memory_swap_percent: f32,
    pub memory_mb: f32,
    pub video_delay_ms: f32,
    pub audio_delay_ms: f32,
}

/// Downscaled RGBA preview frame for the webcam preview widget.
#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Dual-channel waveform sample (raw input vs. denoised output, normalized 0.0..=1.0).
#[derive(Debug, Clone, Copy, Default)]
pub struct WaveformSample {
    pub raw_amplitude: f32,
    pub denoised_amplitude: f32,
}

/// Available physical and virtual Studio Camera / Studio Mic endpoints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HardwareEndpoints {
    pub input_cameras: Vec<String>,
    pub studio_cameras: Vec<String>,
    pub input_mics: Vec<String>,
    pub studio_mics: Vec<String>,
    pub has_virtual_camera: bool,
    pub has_dual_ir_camera: bool,
    pub ir_camera_path: Option<String>,
    pub anc_eligible: bool,
    pub anc_ineligible_reason: Option<String>,
}

/// Trait implemented by any host application / media daemon integrating `studio-ui`.
pub trait StudioBackend: Send + Sync {
    fn check_models(&self) -> ModelStatusSummary;
    fn download_missing_models(&mut self) -> Result<ModelStatusSummary, String>;
    fn download_single_model(&mut self, id: &str) -> Result<bool, String> {
        let _ = id;
        Ok(true)
    }

    fn probe_single_backend(&mut self, backend: ComputeBackend) -> BackendCapabilities;
    fn probe_backends(&mut self) -> Vec<BackendCapabilities> {
        ComputeBackend::ALL
            .into_iter()
            .map(|b| self.probe_single_backend(b))
            .collect()
    }

    fn set_hardware_class(&mut self, _class: HardwareClass) {}
    fn set_window_open(&mut self, _open: bool) {}
    fn set_video_preview_enabled(&mut self, _enabled: bool) {}
    fn set_audio_preview_enabled(&mut self, _enabled: bool) {}
    fn list_hardware_endpoints(&self) -> HardwareEndpoints {
        HardwareEndpoints {
            input_cameras: vec!["Auto-detect".to_string()],
            studio_cameras: vec!["Studio Camera (v4l2loopback)".to_string()],
            input_mics: vec!["System Default Mic".to_string()],
            studio_mics: vec!["Studio Mic (CleanMic)".to_string()],
            ..Default::default()
        }
    }
    fn set_studio_hardware(
        &mut self,
        _input_camera: Option<&str>,
        _studio_camera: Option<&str>,
        _input_mic: Option<&str>,
        _studio_mic: Option<&str>,
    ) {
    }
    fn set_master_enabled(&mut self, enabled: bool);
    fn set_video_device(&mut self, device: &BackendDevice);
    fn set_audio_device(&mut self, device: &BackendDevice);
    fn set_suspended(&mut self, suspended: bool);

    fn probe_camera_native_p(&self) -> u16 {
        720
    }

    fn enable_virtual_camera(&mut self) -> Result<String, String> {
        Ok("Virtual camera ready".to_string())
    }

    fn benchmark_single_model(
        &mut self,
        spec: &CatalogModelSpec,
        caps: &[BackendCapabilities],
    ) -> ModelBenchmarkEntry {
        let suit = evaluate_model_suitability(spec, caps, &[]);
        let latency_ms = match spec.backend {
            ComputeBackend::Cpu => 14.0,
            ComputeBackend::Gpu => 5.5,
            ComputeBackend::Npu => 3.8,
            ComputeBackend::Tpu => 3.2,
        };
        ModelBenchmarkEntry {
            model_id: spec.id.to_string(),
            category: spec.category,
            model_name: spec.name.to_string(),
            backend: spec.backend,
            latency_ms,
            throughput_label: spec.target_perf.to_string(),
            compatible: suit != ModelSuitability::Incompatible,
            optimal: suit == ModelSuitability::Optimal,
        }
    }

    fn apply_selected_models(&mut self, _selected: &HashMap<ModelCategory, String>) {}

    fn remove_unused_models(
        &mut self,
        _selected: &HashMap<ModelCategory, String>,
    ) -> Result<ModelStatusSummary, String> {
        Ok(self.check_models())
    }

    fn apply_webcam_settings(
        &mut self,
        upscale_level: crate::state::UpscaleLevel,
        native_res_p: u16,
        background: crate::state::BackgroundEffect,
        eye_contact: crate::state::EyeContactMode,
        auto_framing: bool,
        video_denoise: bool,
        ir_fusion: bool,
    );

    fn apply_audio_denoise(&mut self, auto: bool, strength: f32);
    fn apply_anc_settings(&mut self, _enabled: bool, _strength: f32) {}
    fn start_audio_record(&mut self);
    fn stop_audio_record(&mut self);
    fn play_recorded_audio(&mut self, apply_denoise: bool, strength: f32);

    fn apply_captions_settings(&mut self, captions: &crate::state::CaptionsState);

    fn poll_preview_frame(&mut self) -> Option<PreviewFrame>;
    fn poll_waveform(&mut self) -> Vec<WaveformSample>;
    fn poll_pressure(&mut self) -> BackendPressure;
}

/// Built-in mock backend for standalone UI testing and integration verification.
#[derive(Debug)]
pub struct MockBackend {
    pub models: Vec<ModelInfo>,
    pub master_enabled: bool,
    pub video_device: Option<BackendDevice>,
    pub audio_device: Option<BackendDevice>,
    pub suspended: bool,
    pub recording: bool,
    pub recorded_samples: Vec<WaveformSample>,
    pub denoise_strength: f32,
    tick: u64,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self {
            models: catalog_models()
                .iter()
                .map(|m| ModelInfo {
                    id: m.id.to_string(),
                    feature_name: format!("{}: {}", m.category.label(), m.name),
                    size_mb: m.size_mb,
                    present: m.file_name == "built-in",
                })
                .collect(),
            master_enabled: true,
            video_device: None,
            audio_device: None,
            suspended: false,
            recording: false,
            recorded_samples: Vec::new(),
            denoise_strength: 0.0,
            tick: 0,
        }
    }
}

impl StudioBackend for MockBackend {
    fn check_models(&self) -> ModelStatusSummary {
        ModelStatusSummary::from_models(self.models.clone())
    }

    fn download_missing_models(&mut self) -> Result<ModelStatusSummary, String> {
        for m in &mut self.models {
            m.present = true;
        }
        Ok(self.check_models())
    }

    fn download_single_model(&mut self, id: &str) -> Result<bool, String> {
        if let Some(m) = self.models.iter_mut().find(|m| m.id == id) {
            m.present = true;
        }
        Ok(true)
    }

    fn probe_single_backend(&mut self, backend: ComputeBackend) -> BackendCapabilities {
        match backend {
            ComputeBackend::Cpu => BackendCapabilities {
                backend: ComputeBackend::Cpu,
                available: true,
                devices: vec![BackendDevice {
                    id: "cpu:0".to_string(),
                    backend: ComputeBackend::Cpu,
                    name: "Host CPU (NEON/AVX2)".to_string(),
                }],
                supported_resolutions_p: vec![240, 560, 720],
                max_upscale_tier: 2,
                supports_portrait_blur: true,
                supports_eye_contact: false,
                supports_auto_framing: true,
                supports_mic_denoise: true,
                score: 45,
            },
            ComputeBackend::Gpu => BackendCapabilities {
                backend: ComputeBackend::Gpu,
                available: true,
                devices: vec![
                    BackendDevice {
                        id: "gpu:0".to_string(),
                        backend: ComputeBackend::Gpu,
                        name: "Integrated GPU (Vulkan/GLES)".to_string(),
                    },
                    BackendDevice {
                        id: "gpu:1".to_string(),
                        backend: ComputeBackend::Gpu,
                        name: "Discrete GPU (Secondary)".to_string(),
                    },
                ],
                supported_resolutions_p: vec![240, 560, 720, 1080],
                max_upscale_tier: 4,
                supports_portrait_blur: true,
                supports_eye_contact: true,
                supports_auto_framing: true,
                supports_mic_denoise: true,
                score: 82,
            },
            ComputeBackend::Npu => BackendCapabilities {
                backend: ComputeBackend::Npu,
                available: true,
                devices: vec![BackendDevice {
                    id: "npu:0".to_string(),
                    backend: ComputeBackend::Npu,
                    name: "Dedicated NPU Accelerator".to_string(),
                }],
                supported_resolutions_p: vec![240, 560, 720, 1080, 1440],
                max_upscale_tier: 4,
                supports_portrait_blur: true,
                supports_eye_contact: true,
                supports_auto_framing: true,
                supports_mic_denoise: true,
                score: 96,
            },
            ComputeBackend::Tpu => BackendCapabilities {
                backend: ComputeBackend::Tpu,
                available: true,
                devices: vec![BackendDevice {
                    id: "tpu:0".to_string(),
                    backend: ComputeBackend::Tpu,
                    name: "Coral Edge TPU (Simulated)".to_string(),
                }],
                supported_resolutions_p: vec![240, 560, 720, 1080, 1440],
                max_upscale_tier: 3,
                supports_portrait_blur: true,
                supports_eye_contact: true,
                supports_auto_framing: true,
                supports_mic_denoise: true,
                score: 92,
            },
        }
    }

    fn set_hardware_class(&mut self, class: HardwareClass) {
        self.models = specs_for_class(class)
            .into_iter()
            .map(|spec| ModelInfo {
                id: format!("{}:{}", class.label(), spec.file_name),
                feature_name: format!("{} ({})", spec.feature, spec.model_name),
                size_mb: spec.size_mb,
                present: spec.file_name == "built-in",
            })
            .collect();
    }

    fn set_master_enabled(&mut self, enabled: bool) {
        self.master_enabled = enabled;
    }

    fn set_video_device(&mut self, device: &BackendDevice) {
        self.video_device = Some(device.clone());
    }

    fn set_audio_device(&mut self, device: &BackendDevice) {
        self.audio_device = Some(device.clone());
    }

    fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
    }

    fn apply_webcam_settings(
        &mut self,
        _upscale_level: crate::state::UpscaleLevel,
        _native_res_p: u16,
        _background: crate::state::BackgroundEffect,
        _eye_contact: crate::state::EyeContactMode,
        _auto_framing: bool,
        _video_denoise: bool,
        _ir_fusion: bool,
    ) {
    }

    fn apply_audio_denoise(&mut self, auto: bool, strength: f32) {
        self.denoise_strength = if auto { 0.7 } else { strength };
    }

    fn start_audio_record(&mut self) {
        self.recording = true;
        self.recorded_samples.clear();
    }

    fn stop_audio_record(&mut self) {
        self.recording = false;
    }

    fn play_recorded_audio(&mut self, _apply_denoise: bool, _strength: f32) {}

    fn apply_captions_settings(&mut self, _captions: &crate::state::CaptionsState) {}

    fn poll_preview_frame(&mut self) -> Option<PreviewFrame> {
        self.tick = self.tick.wrapping_add(1);
        let w = 160;
        let h = 90;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        let shift = (self.tick % 60) as u8;
        for y in 0..h {
            for x in 0..w {
                rgba.push(((x as u8).wrapping_add(shift)) / 2 + 40);
                rgba.push(((y as u8).wrapping_add(shift)) / 2 + 50);
                rgba.push(110);
                rgba.push(255);
            }
        }
        Some(PreviewFrame {
            width: w,
            height: h,
            rgba,
        })
    }

    fn poll_waveform(&mut self) -> Vec<WaveformSample> {
        self.tick = self.tick.wrapping_add(1);
        let mut out = Vec::with_capacity(48);
        for i in 0..48 {
            let phase = ((self.tick + i as u64) as f32) * 0.25;
            let raw = (phase.sin().abs() * 0.75 + 0.15).min(1.0);
            let denoised = raw * (1.0 - self.denoise_strength * 0.65);
            out.push(WaveformSample {
                raw_amplitude: raw,
                denoised_amplitude: denoised,
            });
        }
        if self.recording {
            self.recorded_samples.extend_from_slice(&out);
        }
        out
    }

    fn poll_pressure(&mut self) -> BackendPressure {
        self.tick = self.tick.wrapping_add(1);
        let wave = ((self.tick as f32) * 0.2).sin().abs();
        BackendPressure {
            cpu_percent: 14.0 + wave * 12.0,
            gpu_percent: 28.0 + wave * 18.0,
            npu_percent: 22.0 + wave * 15.0,
            tpu_percent: 18.0 + wave * 12.0,
            memory_swap_percent: 38.0 + wave * 5.0,
            memory_mb: 34.5,
            video_delay_ms: 11.4 + wave * 2.5,
            audio_delay_ms: 6.2 + wave * 1.4,
        }
    }
}
