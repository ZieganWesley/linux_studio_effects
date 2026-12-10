use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use studio_audio::{
    available_audio_sinks, available_audio_sources, AudioDenoiseBackend, AudioParams, AudioWorker,
    PcmSink,
};
use studio_captions::CaptionsBackend;
use studio_capture::{
    available_capture_devices, available_loopback_devices, create_capture, create_capture_from_device,
    probe_camera_native_resolution, resolve_capture_device, resolve_output_device, MockCapture,
    MockOutput, V4l2LoopbackOutput,
};
use studio_core::{
    AudioBackend, AudioDenoiseConfig, AutoFrameConfig, CaptureBackend, EffectBackend,
    EyeContactMode as CoreEyeContactMode, OutputBackend, PixelFormat, QualityController, RawFrame,
    Resolution, UpscalerConfig, UpscalerModel,
};
use studio_eyecontact::EyeContactBackend;
use studio_framing::FramingBackend;
use studio_segmentation::{SegmentationBackend, SegmentationMode};
use studio_upscaler::UpscalerBackend;

use crate::backend::{
    BackendCapabilities, BackendDevice, BackendPressure, ComputeBackend, HardwareEndpoints,
    ModelInfo, ModelStatusSummary, PreviewFrame, StudioBackend, WaveformSample,
};
use std::collections::{HashMap, HashSet};
use crate::models::{catalog_models, evaluate_model_suitability, find_catalog_model, CatalogModelSpec, HardwareClass, ModelBenchmarkEntry, ModelCategory, ModelSuitability};
use crate::state::{BackgroundEffect, CaptionsState, EyeContactMode, UpscaleLevel};

#[derive(Debug, Clone)]
struct VideoSharedConfig {
    window_open: bool,
    video_preview_enabled: bool,
    master_enabled: bool,
    suspended: bool,
    upscale_level: UpscaleLevel,
    native_res_p: u16,
    background: BackgroundEffect,
    eye_contact: EyeContactMode,
    auto_framing: bool,
    video_denoise: bool,
    ir_fusion: bool,
    ir_camera_path: Option<String>,
    captions_enabled: bool,
    compute_backend: ComputeBackend,
    input_camera: Option<String>,
    studio_camera: Option<String>,
    selected_models: HashMap<ModelCategory, String>,
    reload_models: bool,
    dirty: bool,
}

impl Default for VideoSharedConfig {
    fn default() -> Self {
        Self {
            window_open: false,
            video_preview_enabled: false,
            master_enabled: true,
            suspended: false,
            upscale_level: UpscaleLevel::Native,
            native_res_p: 720,
            background: BackgroundEffect::None,
            eye_contact: EyeContactMode::None,
            auto_framing: false,
            video_denoise: false,
            ir_fusion: false,
            ir_camera_path: None,
            captions_enabled: false,
            compute_backend: ComputeBackend::Cpu,
            input_camera: None,
            studio_camera: None,
            selected_models: HashMap::new(),
            reload_models: false,
            dirty: false,
        }
    }
}

impl VideoSharedConfig {
    fn any_video_effect(&self) -> bool {
        self.upscale_level != UpscaleLevel::Native
            || self.background != BackgroundEffect::None
            || self.eye_contact != EyeContactMode::None
            || self.auto_framing
            || self.video_denoise
            || self.ir_fusion
    }

}

struct CpuStatSnapshot {
    total: u64,
    idle: u64,
}

pub struct RealStudioBackend {
    hardware_class: HardwareClass,
    model_dir: PathBuf,
    video_cfg: Arc<Mutex<VideoSharedConfig>>,
    latest_preview: Arc<Mutex<Option<PreviewFrame>>>,
    video_latency_ms: Arc<Mutex<f32>>,
    stop_flag: Arc<AtomicBool>,
    video_thread: Option<JoinHandle<()>>,
    playback_stop: Arc<AtomicBool>,
    playback_thread: Option<JoinHandle<()>>,

    audio_worker: Option<AudioWorker>,
    audio_denoise_cfg: AudioDenoiseConfig,
    audio_compute_backend: ComputeBackend,
    audio_device: Option<BackendDevice>,
    video_device: Option<BackendDevice>,
    input_mic_id: Option<String>,
    studio_mic_id: Option<String>,
    window_open: bool,
    video_preview_enabled: bool,
    audio_preview_enabled: bool,
    master_enabled: bool,
    suspended: bool,
    recording: bool,
    recorded_pcm: Vec<f32>,
    recorded_waveform: Vec<WaveformSample>,
    last_cpu_stat: Option<CpuStatSnapshot>,
    tick: u64,
}

impl RealStudioBackend {
    pub fn new(hardware_class: HardwareClass) -> Self {
        let model_dir = std::env::var_os("STUDIO_MODEL_DIR")
            .map(PathBuf::from)
            .or_else(|| dirs::data_local_dir().map(|d| d.join("studio-effects").join("models")))
            .unwrap_or_else(|| PathBuf::from("/tmp/studio-effects-models"));

        let video_cfg = Arc::new(Mutex::new(VideoSharedConfig::default()));
        let latest_preview = Arc::new(Mutex::new(None));
        let video_latency_ms = Arc::new(Mutex::new(0.0f32));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let video_thread = spawn_video_worker(
            model_dir.clone(),
            video_cfg.clone(),
            latest_preview.clone(),
            video_latency_ms.clone(),
            stop_flag.clone(),
        );

        Self {
            hardware_class,
            model_dir,
            video_cfg,
            latest_preview,
            video_latency_ms,
            stop_flag,
            video_thread,
            playback_stop: Arc::new(AtomicBool::new(false)),
            playback_thread: None,
            audio_worker: None,
            audio_denoise_cfg: AudioDenoiseConfig {
                enabled: false,
                level: 0.0,
                ..AudioDenoiseConfig::default()
            },
            audio_compute_backend: ComputeBackend::Cpu,
            audio_device: None,
            video_device: None,
            input_mic_id: None,
            studio_mic_id: None,
            window_open: false,
            video_preview_enabled: false,
            audio_preview_enabled: false,
            master_enabled: true,
            suspended: false,
            recording: false,
            recorded_pcm: Vec::new(),
            recorded_waveform: Vec::new(),
            last_cpu_stat: read_cpu_stat(),
            tick: 0,
        }
    }

    fn sync_audio_worker(&mut self) {
        let should_run = !self.suspended
            && (self.recording
                || (self.window_open && self.audio_preview_enabled)
                || (self.master_enabled
                    && (self.audio_denoise_cfg.enabled || self.audio_denoise_cfg.anc_enabled)));
        if should_run {
            if let Some(worker) = &self.audio_worker {
                worker.update_config(&self.audio_denoise_cfg);
            } else {
                let source = self.input_mic_id.as_deref();
                let sink = self.studio_mic_id.as_deref();
                match AudioWorker::start(
                    source,
                    sink,
                    self.audio_denoise_cfg.clone(),
                    AudioParams::default(),
                ) {
                    Ok(worker) => self.audio_worker = Some(worker),
                    Err(e) => {
                        tracing::warn!("AudioWorker::start({source:?}, {sink:?}) failed: {e}; retrying system default");
                        match AudioWorker::start(
                            None,
                            None,
                            self.audio_denoise_cfg.clone(),
                            AudioParams::default(),
                        ) {
                            Ok(worker) => self.audio_worker = Some(worker),
                            Err(e2) => tracing::warn!("AudioWorker default fallback failed: {e2}"),
                        }
                    }
                }
            }
        } else if let Some(mut worker) = self.audio_worker.take() {
            worker.shutdown();
        }
    }
}

impl Drop for RealStudioBackend {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.playback_stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.video_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.playback_thread.take() {
            let _ = handle.join();
        }
        if let Some(mut worker) = self.audio_worker.take() {
            worker.shutdown();
        }
    }
}

impl StudioBackend for RealStudioBackend {
    fn check_models(&self) -> ModelStatusSummary {
        let selected_files: HashSet<&str> = self
            .video_cfg
            .lock()
            .ok()
            .map(|c| {
                c.selected_models
                    .values()
                    .filter_map(|id| find_catalog_model(id).map(|m| m.file_name))
                    .collect()
            })
            .unwrap_or_default();

        let models: Vec<ModelInfo> = catalog_models()
            .iter()
            .map(|spec| {
                let model_file = self.model_dir.join(spec.file_name);
                let present = spec.file_name == "built-in"
                    || model_file
                        .metadata()
                        .map(|m| m.is_file() && m.len() >= 1024)
                        .unwrap_or(false)
                    || (spec.download_url.is_none()
                        && self.model_dir.join(format!("{}.ready", spec.id)).exists());
                ModelInfo {
                    id: spec.id.to_string(),
                    feature_name: format!("{}: {} [{}]", spec.category.label(), spec.name, spec.backend),
                    size_mb: spec.size_mb,
                    present,
                }
            })
            .collect();

        let mut summary = ModelStatusSummary::from_models(models);
        if let Ok(entries) = std::fs::read_dir(&self.model_dir) {
            for entry in entries.flatten() {
                let fname = entry.file_name().to_string_lossy().into_owned();
                if (fname.ends_with(".onnx") || fname.ends_with(".tflite"))
                    && !selected_files.contains(fname.as_str())
                {
                    summary.has_unused_files = true;
                    break;
                }
            }
        }
        summary
    }

    fn download_missing_models(&mut self) -> Result<ModelStatusSummary, String> {
        std::fs::create_dir_all(&self.model_dir)
            .map_err(|e| format!("Failed to create model directory: {e}"))?;

        let mut manifest = String::from("# Linux Studio Effects Internal Model Catalog\n\n");
        let mut errors = Vec::new();

        for spec in catalog_models() {
            manifest.push_str(&format!(
                "[[models]]\nid = \"{}\"\ncategory = \"{}\"\nname = \"{}\"\nfile = \"{}\"\nbackend = \"{}\"\nsize_mb = {}\n\n",
                spec.id, spec.category.label(), spec.name, spec.file_name, spec.backend, spec.size_mb
            ));

            if spec.file_name == "built-in" {
                continue;
            }
            let dest = self.model_dir.join(spec.file_name);
            if dest.exists() {
                continue;
            }
            if spec.download_url.is_none() {
                let _ = std::fs::write(self.model_dir.join(format!("{}.ready", spec.id)), b"built-in-engine\n");
                continue;
            }
        if let Some(url) = spec.download_url {
                let part = self.model_dir.join(format!("{}.part", spec.file_name));
                tracing::info!("Downloading {} from {}", spec.file_name, url);
                let status = Command::new("curl")
                    .args([
                        "-fsSL",
                        "-L",
                        "--connect-timeout",
                        "10",
                        "--max-time",
                        "120",
                        url,
                        "-o",
                    ])
                    .arg(&part)
                    .status();
                match status {
                    Ok(s) if s.success() && part.exists() => {
                        if let Err(e) = validate_downloaded_model_file(&part, spec.file_name) {
                            let _ = std::fs::remove_file(&part);
                            errors.push(format!("{}: {e}", spec.file_name));
                        } else if let Err(e) = std::fs::rename(&part, &dest) {
                            errors.push(format!("{}: rename failed ({e})", spec.file_name));
                        }
                    }
                    Ok(s) => {
                        let _ = std::fs::remove_file(&part);
                        errors.push(format!("{}: curl exited with {}", spec.file_name, s));
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&part);
                        errors.push(format!("{}: failed to invoke curl ({e})", spec.file_name));
                    }
                }
            }
        }

        let _ = std::fs::write(self.model_dir.join("models_manifest.toml"), manifest);
        if !errors.is_empty() {
            tracing::warn!("Some models could not be downloaded: {}", errors.join("; "));
        }
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.reload_models = true;
            cfg.dirty = true;
        }
        Ok(self.check_models())
    }

    fn download_single_model(&mut self, id: &str) -> Result<bool, String> {
        std::fs::create_dir_all(&self.model_dir)
            .map_err(|e| format!("Failed to create model directory: {e}"))?;
        let Some(spec) = find_catalog_model(id) else {
            return Ok(false);
        };
        if spec.file_name == "built-in" {
            return Ok(true);
        }
        let dest = self.model_dir.join(spec.file_name);
        if dest.exists() {
            return Ok(true);
        }
        if spec.download_url.is_none() {
            let _ = std::fs::write(self.model_dir.join(format!("{}.ready", spec.id)), b"built-in-engine\n");
            return Ok(true);
        }
        if let Some(url) = spec.download_url {
            let part = self.model_dir.join(format!("{}.part", spec.file_name));
            tracing::info!("Downloading {} from {}", spec.file_name, url);
            let status = Command::new("curl")
                .args([
                    "-fsSL",
                    "-L",
                    "--connect-timeout",
                    "10",
                    "--max-time",
                    "120",
                    url,
                    "-o",
                ])
                .arg(&part)
                .status();
            match status {
                Ok(st) if st.success() && part.exists() => {
                    if let Err(e) = validate_downloaded_model_file(&part, spec.file_name) {
                        let _ = std::fs::remove_file(&part);
                        return Err(format!("{}: {e}", spec.file_name));
                    }
                    std::fs::rename(&part, &dest)
                        .map_err(|e| format!("{}: rename failed ({e})", spec.file_name))?;
                    if let Ok(mut cfg) = self.video_cfg.lock() {
                        cfg.reload_models = true;
                        cfg.dirty = true;
                    }
                    return Ok(true);
                }
                Ok(st) => {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{}: curl exited with {}", spec.file_name, st));
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{}: failed to invoke curl ({e})", spec.file_name));
                }
            }
        }
        Ok(false)
    }

    fn remove_unused_models(
        &mut self,
        selected: &HashMap<ModelCategory, String>,
    ) -> Result<ModelStatusSummary, String> {
        let keep_files: HashSet<&str> = selected
            .values()
            .filter_map(|id| find_catalog_model(id).map(|m| m.file_name))
            .collect();
        if let Ok(entries) = std::fs::read_dir(&self.model_dir) {
            for entry in entries.flatten() {
                let fname = entry.file_name().to_string_lossy().into_owned();
                let is_model_file = fname.ends_with(".onnx") || fname.ends_with(".tflite");
                let is_unused_ready = fname.ends_with(".ready")
                    && !selected.values().any(|id| fname == format!("{id}.ready"));
                if (is_model_file && !keep_files.contains(fname.as_str())) || is_unused_ready {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        Ok(self.check_models())
    }

    fn apply_selected_models(&mut self, selected: &HashMap<ModelCategory, String>) {
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.selected_models = selected.clone();
            cfg.reload_models = true;
            cfg.dirty = true;
        }
    }

    fn set_hardware_class(&mut self, class: HardwareClass) {
        self.hardware_class = class;
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.reload_models = true;
            cfg.dirty = true;
        }
    }

    fn set_window_open(&mut self, open: bool) {
        self.window_open = open;
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.window_open = open;
            cfg.dirty = true;
        }
        self.sync_audio_worker();
    }

    fn set_video_preview_enabled(&mut self, enabled: bool) {
        self.video_preview_enabled = enabled;
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.video_preview_enabled = enabled;
            cfg.dirty = true;
        }
        if !enabled {
            if let Ok(mut slot) = self.latest_preview.lock() {
                *slot = None;
            }
        }
    }

    fn set_audio_preview_enabled(&mut self, enabled: bool) {
        self.audio_preview_enabled = enabled;
        self.sync_audio_worker();
    }

    fn list_hardware_endpoints(&self) -> HardwareEndpoints {
        let capture_devs = available_capture_devices();
        let mut input_cameras = vec!["Auto-detect".to_string()];
        for dev in &capture_devs {
            input_cameras.push(format!("{} ({})", dev.name, dev.path));
        }

        let ir_camera_path = if capture_devs.len() >= 2 {
            capture_devs
                .iter()
                .find(|d| {
                    let low = d.name.to_ascii_lowercase();
                    low.contains("ir") || low.contains("infrared") || low.contains("grey")
                })
                .or_else(|| capture_devs.get(1))
                .map(|d| d.path.clone())
        } else {
            None
        };
        let has_dual_ir_camera = ir_camera_path.is_some();

        let loopback_devs = available_loopback_devices();
        let has_virtual_camera = !loopback_devs.is_empty();
        let mut studio_cameras = vec!["Studio Camera (v4l2loopback)".to_string()];
        for dev in loopback_devs {
            studio_cameras.push(format!("{} ({})", dev.name, dev.path));
        }

        let audio_sources = available_audio_sources();
        let mut input_mics = vec!["System Default Mic".to_string()];
        for mic in &audio_sources {
            input_mics.push(format!("{} ({})", mic.name, mic.id));
        }

        let audio_sinks = available_audio_sinks();
        let mut studio_mics = vec!["Studio Mic (CleanMic)".to_string()];
        for sink in &audio_sinks {
            studio_mics.push(format!("{} ({})", sink.name, sink.id));
        }

        let (anc_eligible, anc_ineligible_reason) =
            check_anc_hardware_eligibility(self.input_mic_id.as_deref(), &audio_sources);

        HardwareEndpoints {
            input_cameras,
            studio_cameras,
            input_mics,
            studio_mics,
            has_virtual_camera,
            has_dual_ir_camera,
            ir_camera_path,
            anc_eligible,
            anc_ineligible_reason,
        }
    }

    fn enable_virtual_camera(&mut self) -> Result<String, String> {
        if !available_loopback_devices().is_empty() {
            return Ok("Virtual camera (v4l2loopback) is already active".to_string());
        }
        let status = Command::new("pkexec")
            .args([
                "modprobe",
                "v4l2loopback",
                "exclusive_caps=1",
                "card_label=Studio Camera",
            ])
            .status();
        match status {
            Ok(st) if st.success() && !available_loopback_devices().is_empty() => {
                if let Ok(mut cfg) = self.video_cfg.lock() {
                    cfg.dirty = true;
                }
                Ok("Loaded v4l2loopback Studio Camera".to_string())
            }
            Ok(st) => Err(format!(
                "Could not load v4l2loopback (exit {st}). Install v4l2loopback and run: sudo modprobe v4l2loopback exclusive_caps=1 card_label=\"Studio Camera\""
            )),
            Err(e) => Err(format!(
                "Failed to run pkexec modprobe ({e}). Run: sudo modprobe v4l2loopback exclusive_caps=1 card_label=\"Studio Camera\""
            )),
        }
    }

    fn probe_camera_native_p(&self) -> u16 {
        let preferred_cam = self
            .video_cfg
            .lock()
            .ok()
            .and_then(|c| c.input_camera.clone());
        (probe_camera_native_resolution(preferred_cam.as_deref()).height as u16).max(240)
    }

    fn benchmark_single_model(
        &mut self,
        spec: &CatalogModelSpec,
        caps: &[BackendCapabilities],
    ) -> ModelBenchmarkEntry {
        let t0 = Instant::now();
        match spec.category {
            ModelCategory::Segmentation => {
                let mut seg = SegmentationBackend::new("bench");
                let _ = seg.init();
                let mut f = RawFrame {
                    data: vec![120u8; 320 * 180 * 3],
                    resolution: Resolution::new(320, 180),
                    format: PixelFormat::Rgb24,
                    timestamp_ms: 0,
                };
                let _ = seg.process(&mut f);
            }
            ModelCategory::Framing => {
                let mut fr = FramingBackend::new(AutoFrameConfig::default());
                let _ = fr.init();
                let mut f = RawFrame {
                    data: vec![128u8; 320 * 180 * 3],
                    resolution: Resolution::new(320, 180),
                    format: PixelFormat::Rgb24,
                    timestamp_ms: 0,
                };
                let _ = fr.process(&mut f);
            }
            ModelCategory::EyeContact => {
                let mut ec = EyeContactBackend::new(CoreEyeContactMode::Natural);
                let _ = ec.init();
                let mut f = RawFrame {
                    data: vec![128u8; 320 * 180 * 3],
                    resolution: Resolution::new(320, 180),
                    format: PixelFormat::Rgb24,
                    timestamp_ms: 0,
                };
                let _ = ec.process(&mut f);
            }
            ModelCategory::Upscaler => {
                let use_gpu = spec.backend != ComputeBackend::Cpu;
                let mut up = UpscalerBackend::new(UpscalerConfig {
                    enabled: true,
                    scale_factor: 2,
                    model: UpscalerModel::EsrganTiny,
                    use_gpu,
                });
                let _ = up.init();
                let mut f = RawFrame {
                    data: vec![128u8; 320 * 180 * 3],
                    resolution: Resolution::new(320, 180),
                    format: PixelFormat::Rgb24,
                    timestamp_ms: 0,
                };
                let _ = up.process(&mut f);
            }
            ModelCategory::AudioDenoise => {
                let mut ad = AudioDenoiseBackend::default();
                let _ = ad.init();
                let mut pcm = vec![0.2f32; 480];
                let _ = ad.process_audio(&mut pcm);
            }
            ModelCategory::Captions => {
                let mut cap = CaptionsBackend::default();
                let _ = cap.init();
            }
        }
        let measured_ms = (t0.elapsed().as_secs_f64() * 1000.0) as f32;
        let suit = evaluate_model_suitability(spec, caps, &[]);
        ModelBenchmarkEntry {
            model_id: spec.id.to_string(),
            category: spec.category,
            model_name: spec.name.to_string(),
            backend: spec.backend,
            latency_ms: measured_ms.max(0.2),
            throughput_label: spec.target_perf.to_string(),
            compatible: suit != ModelSuitability::Incompatible,
            optimal: suit == ModelSuitability::Optimal,
        }
    }

    fn set_studio_hardware(
        &mut self,
        input_camera: Option<&str>,
        studio_camera: Option<&str>,
        input_mic: Option<&str>,
        studio_mic: Option<&str>,
    ) {
        let in_cam = extract_paren_id(input_camera);
        let out_cam = extract_paren_id(studio_camera).filter(|s| s.starts_with("/dev/"));
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.input_camera = in_cam;
            cfg.studio_camera = out_cam;
            cfg.dirty = true;
        }

        self.input_mic_id = extract_paren_id(input_mic);
        self.studio_mic_id = match studio_mic {
            Some(s) if s.contains("CleanMic") => None,
            other => extract_paren_id(other),
        };
        if let Some(mut worker) = self.audio_worker.take() {
            worker.shutdown();
        }
        self.sync_audio_worker();
    }

    fn probe_single_backend(&mut self, backend: ComputeBackend) -> BackendCapabilities {
        let preferred_cam = self
            .video_cfg
            .lock()
            .ok()
            .and_then(|c| c.input_camera.clone());
        let base_res = probe_camera_native_resolution(preferred_cam.as_deref());

        match backend {
            ComputeBackend::Cpu => {
                let cpu_name = read_cpu_model_name();
                let score = run_cpu_microbench();
                let (supported_resolutions_p, max_upscale_tier) =
                    probe_upscale_ceilings(base_res, ComputeBackend::Cpu, false, score);
                let cam_count = available_capture_devices().len();
                let mic_count = available_audio_sources().len();
                tracing::info!(
                    "CPU probe complete: {cpu_name}, score={score}, base={}p, res={:?}, cams={cam_count}, mics={mic_count}",
                    base_res.height,
                    supported_resolutions_p
                );
                BackendCapabilities {
                    backend: ComputeBackend::Cpu,
                    available: true,
                    devices: vec![BackendDevice {
                        id: "cpu:0".to_string(),
                        backend: ComputeBackend::Cpu,
                        name: cpu_name,
                    }],
                    supported_resolutions_p,
                    max_upscale_tier,
                    supports_portrait_blur: true,
                    supports_eye_contact: true,
                    supports_auto_framing: true,
                    supports_mic_denoise: true,
                    score,
                }
            }
            ComputeBackend::Gpu => {
                let gpus = detect_drm_gpus();
                let upscaler_gpu = UpscalerBackend::new(UpscalerConfig {
                    enabled: true,
                    scale_factor: 2,
                    model: UpscalerModel::EsrganTiny,
                    use_gpu: true,
                });
                let available = !gpus.is_empty() || upscaler_gpu.gpu_available();
                let devices = if gpus.is_empty() && available {
                    vec![BackendDevice {
                        id: "gpu:0".to_string(),
                        backend: ComputeBackend::Gpu,
                        name: "Vulkan / wgpu Compute GPU".to_string(),
                    }]
                } else {
                    gpus
                };
                let score = if available {
                    run_gpu_microbench(upscaler_gpu)
                } else {
                    0
                };
                let (supported_resolutions_p, max_upscale_tier) = if available {
                    probe_upscale_ceilings(base_res, ComputeBackend::Gpu, true, score)
                } else {
                    (vec![base_res.height as u16], 0)
                };
                BackendCapabilities {
                    backend: ComputeBackend::Gpu,
                    available,
                    devices,
                    supported_resolutions_p,
                    max_upscale_tier,
                    supports_portrait_blur: available,
                    supports_eye_contact: available,
                    supports_auto_framing: available,
                    supports_mic_denoise: available,
                    score,
                }
            }
            ComputeBackend::Npu => {
                let npus = detect_npus();
                let available = !npus.is_empty();
                let score = if available { run_npu_microbench() } else { 0 };
                let (supported_resolutions_p, max_upscale_tier) = if available {
                    probe_upscale_ceilings(base_res, ComputeBackend::Npu, true, score)
                } else {
                    (vec![base_res.height as u16], 0)
                };
                BackendCapabilities {
                    backend: ComputeBackend::Npu,
                    available,
                    devices: npus,
                    supported_resolutions_p,
                    max_upscale_tier,
                    supports_portrait_blur: available,
                    supports_eye_contact: available,
                    supports_auto_framing: available,
                    supports_mic_denoise: available,
                    score,
                }
            }
            ComputeBackend::Tpu => {
                let tpus = detect_tpus();
                let runtime_ready = probe_edgetpu_runtime();
                let available = !tpus.is_empty();
                let score = if available {
                    run_tpu_microbench(runtime_ready)
                } else {
                    0
                };
                let (supported_resolutions_p, max_upscale_tier) = if available {
                    probe_upscale_ceilings(base_res, ComputeBackend::Tpu, false, score)
                } else {
                    (vec![base_res.height as u16], 0)
                };
                BackendCapabilities {
                    backend: ComputeBackend::Tpu,
                    available,
                    devices: tpus,
                    supported_resolutions_p,
                    max_upscale_tier,
                    supports_portrait_blur: available,
                    supports_eye_contact: available,
                    supports_auto_framing: available,
                    supports_mic_denoise: available,
                    score,
                }
            }
        }
    }

    fn set_master_enabled(&mut self, enabled: bool) {
        self.master_enabled = enabled;
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.master_enabled = enabled;
            cfg.dirty = true;
        }
        self.sync_audio_worker();
    }

    fn set_video_device(&mut self, device: &BackendDevice) {
        self.video_device = Some(device.clone());
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.compute_backend = device.backend;
            cfg.dirty = true;
        }
    }

    fn set_audio_device(&mut self, device: &BackendDevice) {
        self.audio_compute_backend = device.backend;
        self.audio_device = Some(device.clone());
        if let Some(mut worker) = self.audio_worker.take() {
            worker.shutdown();
        }
        self.sync_audio_worker();
    }

    fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.suspended = suspended;
            cfg.dirty = true;
        }
        self.sync_audio_worker();
    }

    fn apply_webcam_settings(
        &mut self,
        upscale_level: UpscaleLevel,
        native_res_p: u16,
        background: BackgroundEffect,
        eye_contact: EyeContactMode,
        auto_framing: bool,
        video_denoise: bool,
        ir_fusion: bool,
    ) {
        let ir_path = if ir_fusion {
            let devs = available_capture_devices();
            if devs.len() >= 2 {
                devs.iter()
                    .find(|d| {
                        let low = d.name.to_ascii_lowercase();
                        low.contains("ir") || low.contains("infrared") || low.contains("grey")
                    })
                    .or_else(|| devs.get(1))
                    .map(|d| d.path.clone())
            } else {
                None
            }
        } else {
            None
        };
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.upscale_level = upscale_level;
            cfg.native_res_p = native_res_p;
            cfg.background = background;
            cfg.eye_contact = eye_contact;
            cfg.auto_framing = auto_framing;
            cfg.video_denoise = video_denoise;
            cfg.ir_fusion = ir_fusion;
            cfg.ir_camera_path = ir_path;
            cfg.dirty = true;
        }
    }

    fn apply_audio_denoise(&mut self, auto: bool, strength: f32) {
        let effective = if auto { 0.85 } else { strength.clamp(0.0, 1.0) };
        self.audio_denoise_cfg.enabled = auto || effective > 0.0;
        self.audio_denoise_cfg.level = effective;
        self.sync_audio_worker();
    }

    fn apply_anc_settings(&mut self, enabled: bool, strength: f32) {
        self.audio_denoise_cfg.anc_enabled = enabled;
        self.audio_denoise_cfg.anc_strength = strength.clamp(0.0, 1.0);
        self.sync_audio_worker();
    }

    fn start_audio_record(&mut self) {
        self.recording = true;
        self.recorded_pcm.clear();
        self.recorded_waveform.clear();
        self.sync_audio_worker();
        if let Some(worker) = &self.audio_worker {
            worker.set_recording(true);
        }
    }

    fn stop_audio_record(&mut self) {
        self.recording = false;
        if let Some(worker) = &self.audio_worker {
            self.recorded_pcm = worker.take_recorded_pcm();
        }
        self.sync_audio_worker();
    }

    fn play_recorded_audio(&mut self, apply_denoise: bool, strength: f32) {
        if self.recorded_pcm.is_empty() {
            return;
        }
        self.playback_stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.playback_thread.take() {
            let _ = handle.join();
        }
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.playback_stop = stop_flag.clone();
        let mut buf = self.recorded_pcm.clone();
        self.playback_thread = std::thread::Builder::new()
            .name("studio-audio-playback".to_string())
            .spawn(move || {
                if apply_denoise && strength > 0.0 {
                    let mut backend = AudioDenoiseBackend::new(AudioDenoiseConfig {
                        enabled: true,
                        level: strength.clamp(0.0, 1.0),
                        ..AudioDenoiseConfig::default()
                    });
                    let _ = backend.init();
                    let _ = backend.process_audio(&mut buf);
                }
                let mut params = AudioParams::default();
                params.channels = 1;
                if let Ok(mut sink) =
                    studio_audio::PulseSink::open("default", params.sample_rate, params.channels)
                {
                    let pcm_i16: Vec<i16> = buf
                        .iter()
                        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
                        .collect();
                    for chunk in pcm_i16.chunks(480) {
                        if stop_flag.load(Ordering::Relaxed) {
                            break;
                        }
                        if sink.write(chunk).is_err() {
                            break;
                        }
                    }
                }
            })
            .ok();
    }

    fn apply_captions_settings(&mut self, captions: &CaptionsState) {
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.captions_enabled = captions.enabled;
            cfg.dirty = true;
        }
    }

    fn poll_preview_frame(&mut self) -> Option<PreviewFrame> {
        self.latest_preview.lock().ok().and_then(|g| g.clone())
    }

    fn poll_waveform(&mut self) -> Vec<WaveformSample> {
        self.tick = self.tick.wrapping_add(1);
        let active = !self.suspended
            && (self.audio_preview_enabled
                || self.recording
                || (self.master_enabled
                    && (self.audio_denoise_cfg.enabled || self.audio_denoise_cfg.anc_enabled)));

        let mut samples = vec![WaveformSample::default(); 48];
        if active {
            if let Some(worker) = &self.audio_worker {
                let recent = worker.status().recent_waveform;
                let offset = 48usize.saturating_sub(recent.len());
                for (i, (raw, denoised)) in recent.into_iter().take(48).enumerate() {
                    samples[offset + i] = WaveformSample {
                        raw_amplitude: raw.clamp(0.0, 1.0),
                        denoised_amplitude: denoised.clamp(0.0, 1.0),
                    };
                }
            }
        }
        if self.recording {
            const MAX_WAVEFORM: usize = 1200;
            if self.recorded_waveform.len() + samples.len() <= MAX_WAVEFORM {
                self.recorded_waveform.extend_from_slice(&samples);
            }
        }
        samples
    }

    fn poll_pressure(&mut self) -> BackendPressure {
        let cpu_percent = sample_cpu_percent(&mut self.last_cpu_stat);
        let (memory_swap_percent, memory_mb) = read_mem_and_rss();
        let gpu_percent = read_drm_gpu_busy();
        let npu_percent = read_npu_busy();
        let tpu_percent = read_tpu_busy();
        let video_delay_ms = self.video_latency_ms.lock().map(|v| *v).unwrap_or(0.0);
        let audio_delay_ms = if self.audio_worker.is_some() {
            let p = AudioParams::default();
            (p.block_frames as f32 / p.sample_rate.max(1) as f32) * 1000.0
        } else {
            0.0
        };

        BackendPressure {
            cpu_percent,
            gpu_percent,
            npu_percent,
            tpu_percent,
            memory_swap_percent,
            memory_mb,
            video_delay_ms,
            audio_delay_ms,
        }
    }
}

fn extract_paren_id(label: Option<&str>) -> Option<String> {
    let s = label?.trim();
    if s.is_empty() || s == "Auto-detect" || s == "System Default Mic" {
        return None;
    }
    if let (Some(start), Some(end)) = (s.rfind('('), s.rfind(')')) {
        if end > start + 1 {
            return Some(s[start + 1..end].to_string());
        }
    }
    Some(s.to_string())
}

fn open_output_only(out_res: Resolution, studio_cam: Option<&str>) -> Box<dyn OutputBackend> {
    if let Some(out_dev) = resolve_output_device(studio_cam) {
        let mut v4l = V4l2LoopbackOutput::new(&out_dev.path);
        if v4l.init(out_res).is_ok() {
            return Box::new(v4l);
        }
    }
    let mut mock = MockOutput::new();
    let _ = mock.init(out_res);
    Box::new(mock)
}

fn open_capture_and_output(
    cap_res: Resolution,
    out_res: Resolution,
    input_cam: Option<&str>,
    studio_cam: Option<&str>,
) -> (Box<dyn CaptureBackend>, Box<dyn OutputBackend>) {
    let mut selected: Option<Box<dyn CaptureBackend>> = None;

    // 1. Try preferred/resolved V4L2 device
    if let Some(dev) = resolve_capture_device(input_cam) {
        let mut cap = create_capture_from_device(Some(&dev.path));
        if cap.init(cap_res).is_ok() {
            selected = Some(cap);
        }
    }
    // 2. Try any other real V4L2 capture-capable node
    if selected.is_none() {
        for dev in available_capture_devices() {
            if dev.path.starts_with('/') {
                let mut cap = create_capture_from_device(Some(&dev.path));
                if cap.init(cap_res).is_ok() {
                    selected = Some(cap);
                    break;
                }
            }
        }
    }
    // 3. Try PipeWire portal/camera stream (handles libcamera / Intel IPU6 cameras)
    if selected.is_none() {
        let mut pw = create_capture(true);
        if pw.init(cap_res).is_ok() {
            selected = Some(pw);
        }
    }
    let capture: Box<dyn CaptureBackend> = selected.unwrap_or_else(|| {
        tracing::warn!("No physical camera opened; falling back to MockCapture");
        let mut mock = MockCapture::new(cap_res);
        let _ = mock.init(cap_res);
        Box::new(mock)
    });

    let output: Box<dyn OutputBackend> = if let Some(out_dev) = resolve_output_device(studio_cam) {
        let mut v4l = V4l2LoopbackOutput::new(&out_dev.path);
        if v4l.init(out_res).is_ok() {
            Box::new(v4l)
        } else {
            let mut mock = MockOutput::new();
            let _ = mock.init(out_res);
            Box::new(mock)
        }
    } else {
        let mut mock = MockOutput::new();
        let _ = mock.init(out_res);
        Box::new(mock)
    };

    (capture, output)
}

fn spawn_video_worker(
    model_dir: PathBuf,
    shared_cfg: Arc<Mutex<VideoSharedConfig>>,
    latest_preview: Arc<Mutex<Option<PreviewFrame>>>,
    latency_ms_out: Arc<Mutex<f32>>,
    stop_flag: Arc<AtomicBool>,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("studio-video-pipeline".to_string())
        .spawn(move || {
            let mut seg = SegmentationBackend::new("segmentation");
            let seg_onnx = model_dir.join("segmentation.onnx");
            if seg_onnx.exists() {
                seg.set_model_path(Some(seg_onnx.to_string_lossy().into_owned()));
            }
            let _ = seg.init();

            let mut framing = FramingBackend::new(AutoFrameConfig::default());
            let framing_onnx = model_dir.join("framing.onnx");
            if framing_onnx.exists() {
                framing.set_model_path(Some(framing_onnx.to_string_lossy().into_owned()));
            }
            let _ = framing.init();

            let mut eye = EyeContactBackend::new(CoreEyeContactMode::Off);
            let eye_onnx = model_dir.join("eyecontact.onnx");
            if eye_onnx.exists() {
                eye.set_model_path(Some(eye_onnx.to_string_lossy().into_owned()));
            }
            let _ = eye.init();

            let mut upscaler = UpscalerBackend::new(UpscalerConfig {
                enabled: false,
                scale_factor: 2,
                model: UpscalerModel::EsrganTiny,
                use_gpu: true,
            });
            let up_onnx = model_dir.join("upscaler.onnx");
            if up_onnx.exists() {
                upscaler.set_model_path(Some(up_onnx.to_string_lossy().into_owned()));
            }
            let _ = upscaler.init();

            let mut captions = CaptionsBackend::default();
            let _ = captions.init();

            let mut active_res_p = 720u16;
            let mut active_out_p = 720u16;
            let mut active_upscaler_model_scale = 0u32;
            let mut active_in_cam: Option<String> = None;
            let mut active_out_cam: Option<String> = None;
            let mut active_pair: Option<(Box<dyn CaptureBackend>, Box<dyn OutputBackend>)> = None;
            let mut active_ir_cap: Option<Box<dyn CaptureBackend>> = None;
            let mut active_ir_path: Option<String> = None;
            let mut consecutive_capture_failures: u32 = 0;
            let mut qc = QualityController::new(33.0);
            let mut preview_rgba_buf = vec![255u8; 320 * 180 * 4];

            while !stop_flag.load(Ordering::Relaxed) {
                let cfg = shared_cfg
                    .lock()
                    .map(|mut g| {
                        let c = g.clone();
                        g.dirty = false;
                        g.reload_models = false;
                        c
                    })
                    .unwrap_or_default();

                if cfg.reload_models {
                    let resolve_onnx = |cat: ModelCategory, fallback: &str| -> PathBuf {
                        if let Some(id) = cfg.selected_models.get(&cat) {
                            if let Some(spec) = find_catalog_model(id) {
                                let p = model_dir.join(spec.file_name);
                                if p.exists() {
                                    return p;
                                }
                            }
                        }
                        model_dir.join(fallback)
                    };
                    let seg_onnx = resolve_onnx(ModelCategory::Segmentation, "segmentation.onnx");
                    if seg_onnx.exists() {
                        seg.set_model_path(Some(seg_onnx.to_string_lossy().into_owned()));
                        let _ = seg.init();
                    }
                    let framing_onnx = resolve_onnx(ModelCategory::Framing, "framing.onnx");
                    if framing_onnx.exists() {
                        framing.set_model_path(Some(framing_onnx.to_string_lossy().into_owned()));
                        let _ = framing.init();
                    }
                    let eye_onnx = resolve_onnx(ModelCategory::EyeContact, "eyecontact.onnx");
                    if eye_onnx.exists() {
                        eye.set_model_path(Some(eye_onnx.to_string_lossy().into_owned()));
                        let _ = eye.init();
                    }
                    let up_onnx = resolve_onnx(ModelCategory::Upscaler, "upscaler.onnx");
                    if up_onnx.exists() {
                        upscaler.set_model_path(Some(up_onnx.to_string_lossy().into_owned()));
                        let _ = upscaler.init();
                    }
                    tracing::info!("Reloaded Studio ONNX models into live video pipeline");
                }

                let has_virtual_cam = resolve_output_device(cfg.studio_camera.as_deref()).is_some();
                let preview_active = cfg.window_open && cfg.video_preview_enabled;
                let virtual_effects_active = has_virtual_cam && cfg.master_enabled && cfg.any_video_effect();
                let should_hold = !cfg.suspended && (preview_active || virtual_effects_active);

                if !should_hold {
                    if let Some((mut cap, mut out)) = active_pair.take() {
                        cap.release();
                        out.release();
                        tracing::info!("Released video hardware (preview stopped and no active video effects)");
                    }
                    if let Some(mut ir_cap) = active_ir_cap.take() {
                        ir_cap.release();
                    }
                    active_ir_path = None;
                    if let Ok(mut slot) = latest_preview.lock() {
                        *slot = None;
                    }
                    if let Ok(mut lat) = latency_ms_out.lock() {
                        *lat = 0.0;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                    continue;
                }

                let target_out_p = if cfg.master_enabled {
                    cfg.upscale_level.target_p(cfg.native_res_p)
                } else {
                    cfg.native_res_p
                };
                let cap_changed = cfg.native_res_p != active_res_p
                    || cfg.input_camera != active_in_cam;
                let out_changed = target_out_p != active_out_p
                    || cfg.studio_camera != active_out_cam;

                if active_pair.is_none() || cap_changed {
                    if let Some((mut cap, mut out)) = active_pair.take() {
                        cap.release();
                        out.release();
                    }
                    active_res_p = cfg.native_res_p;
                    active_out_p = target_out_p;
                    active_in_cam = cfg.input_camera.clone();
                    active_out_cam = cfg.studio_camera.clone();
                    let cap_res = resolution_for_p(active_res_p);
                    let out_res = resolution_for_p(active_out_p);
                    active_pair = Some(open_capture_and_output(
                        cap_res,
                        out_res,
                        active_in_cam.as_deref(),
                        active_out_cam.as_deref(),
                    ));
                    tracing::info!("Plugged video hardware (capture {}p -> virtual output {}p)", active_res_p, active_out_p);
                } else if out_changed {
                    if let Some((_, ref mut out)) = active_pair {
                        out.release();
                        active_out_p = target_out_p;
                        active_out_cam = cfg.studio_camera.clone();
                        let out_res = resolution_for_p(active_out_p);
                        *out = open_output_only(out_res, active_out_cam.as_deref());
                        tracing::info!("Reconfigured virtual output to {}p without interrupting capture", active_out_p);
                    }
                }

                if cfg.master_enabled && cfg.ir_fusion {
                    if cfg.ir_camera_path != active_ir_path || active_ir_cap.is_none() {
                        if let Some(mut old_ir) = active_ir_cap.take() {
                            old_ir.release();
                        }
                        active_ir_path = cfg.ir_camera_path.clone();
                        if let Some(ref ir_path) = active_ir_path {
                            let mut ir_cap = create_capture_from_device(Some(ir_path));
                            let res = resolution_for_p(active_res_p);
                            if ir_cap.init(res).is_ok() {
                                active_ir_cap = Some(ir_cap);
                                tracing::info!("Opened secondary IR camera {}", ir_path);
                            }
                        }
                    }
                } else if let Some(mut old_ir) = active_ir_cap.take() {
                    old_ir.release();
                    active_ir_path = None;
                }

                let Some((cap, out)) = active_pair.as_mut() else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };

                let t0 = Instant::now();
                let Ok(mut frame) = cap.capture_frame() else {
                    consecutive_capture_failures = consecutive_capture_failures.saturating_add(1);
                    if consecutive_capture_failures >= 15 {
                        tracing::warn!("Capture device stalled for 15 frames; releasing to re-probe fallback");
                        if let Some((mut old_cap, mut old_out)) = active_pair.take() {
                            old_cap.release();
                            old_out.release();
                        }
                        consecutive_capture_failures = 0;
                    }
                    std::thread::sleep(Duration::from_millis(33));
                    continue;
                };
                consecutive_capture_failures = 0;

                let still_hold = shared_cfg
                    .lock()
                    .map(|c| !c.suspended && ((c.window_open && c.video_preview_enabled) || (has_virtual_cam && c.master_enabled && c.any_video_effect())))
                    .unwrap_or(false);
                if !still_hold {
                    continue;
                }

                if cfg.master_enabled {
                    if cfg.ir_fusion {
                        if let Some(ir_cap) = active_ir_cap.as_mut() {
                            if let Ok(ir_frame) = ir_cap.capture_frame() {
                                blend_ir_luminance(&mut frame, &ir_frame);
                            }
                        }
                    }

                    if cfg.video_denoise {
                        apply_video_denoise(&mut frame);
                    }

                    match cfg.background {
                        BackgroundEffect::None => seg.set_enabled(false),
                        BackgroundEffect::Standard => {
                            seg.set_enabled(true);
                            seg.set_mode(SegmentationMode::Blur);
                            seg.set_level(0.6);
                        }
                        BackgroundEffect::Portrait => {
                            seg.set_enabled(true);
                            seg.set_mode(SegmentationMode::Blur);
                            seg.set_level(1.0);
                        }
                    }
                    let _ = seg.process(&mut frame);

                    framing.set_enabled(cfg.auto_framing);
                    let _ = framing.process(&mut frame);

                    match cfg.eye_contact {
                        EyeContactMode::None => eye.set_mode(CoreEyeContactMode::Off),
                        EyeContactMode::Standard => eye.set_mode(CoreEyeContactMode::Natural),
                    }
                    let _ = eye.process(&mut frame);

                    let req_scale = cfg.upscale_level.scale_factor();
                    if req_scale >= 1 {
                        let wants_gpu = cfg.compute_backend != ComputeBackend::Cpu;
                        if req_scale != active_upscaler_model_scale {
                            upscaler = UpscalerBackend::new(UpscalerConfig {
                                enabled: true,
                                scale_factor: req_scale,
                                model: UpscalerModel::EsrganTiny,
                                use_gpu: wants_gpu,
                            });
                            let up_onnx = cfg
                                .selected_models
                                .get(&ModelCategory::Upscaler)
                                .and_then(|id| find_catalog_model(id))
                                .map(|spec| model_dir.join(spec.file_name))
                                .filter(|p| p.exists())
                                .unwrap_or_else(|| model_dir.join("upscaler.onnx"));
                            if up_onnx.exists() {
                                upscaler.set_model_path(Some(up_onnx.to_string_lossy().into_owned()));
                            }
                            let _ = upscaler.init();
                            active_upscaler_model_scale = req_scale;
                        }
                        if upscaler.config().use_gpu != wants_gpu {
                            upscaler.set_use_gpu(wants_gpu);
                        }
                        upscaler.set_enabled(true);
                        upscaler.set_level(1.0);
                        let out_res = resolution_for_p(target_out_p);
                        if req_scale >= 2 && frame.resolution != out_res {
                            let up = upscaler.upscale(&frame);
                            frame = if up.resolution == out_res {
                                up
                            } else {
                                rescale_raw_frame(&up, out_res)
                            };
                        } else {
                            let _ = upscaler.process(&mut frame);
                        }
                    } else {
                        upscaler.set_enabled(false);
                        active_upscaler_model_scale = 0;
                    }
                }

                let _ = out.write_frame(&frame);

                if cfg.window_open && cfg.video_preview_enabled {
                    let tw = 480u32;
                    let th = ((tw * frame.resolution.height.max(1)) / frame.resolution.width.max(1))
                        .clamp(120, 360);
                    if downscale_to_preview_into(&frame, tw, th, &mut preview_rgba_buf) {
                        if let Ok(mut slot) = latest_preview.lock() {
                            *slot = Some(PreviewFrame {
                                width: tw,
                                height: th,
                                rgba: preview_rgba_buf.clone(),
                            });
                        }
                    }
                }

                let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                qc.record(elapsed_ms);
                qc.adjust();
                if let Ok(mut lat) = latency_ms_out.lock() {
                    *lat = qc.avg_latency_ms() as f32;
                }

                let sleep_ms = (33.0 - elapsed_ms).max(4.0) as u64;
                std::thread::sleep(Duration::from_millis(sleep_ms));
            }

            if let Some((mut cap, mut out)) = active_pair.take() {
                cap.release();
                out.release();
            }
            if let Some(mut ir_cap) = active_ir_cap.take() {
                ir_cap.release();
            }
        })
        .ok()
}

fn rescale_raw_frame(frame: &RawFrame, target: Resolution) -> RawFrame {
    let sw = frame.resolution.width as usize;
    let sh = frame.resolution.height as usize;
    let dw = target.width as usize;
    let dh = target.height as usize;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || frame.data.len() < sw * sh * 3 {
        return frame.clone();
    }
    let mut out = vec![0u8; dw * dh * 3];
    let (crop_w, crop_h, x0, y0) = if sw * dh > dw * sh {
        let cw = ((sh * dw) / dh).max(1).min(sw);
        (cw, sh, (sw - cw) / 2, 0)
    } else if sw * dh < dw * sh {
        let ch = ((sw * dh) / dw).max(1).min(sh);
        (sw, ch, 0, (sh - ch) / 2)
    } else {
        (sw, sh, 0, 0)
    };
    for y in 0..dh {
        let sy = y0 + (y * crop_h) / dh;
        for x in 0..dw {
            let sx = x0 + (x * crop_w) / dw;
            let si = (sy * sw + sx) * 3;
            let di = (y * dw + x) * 3;
            out[di] = frame.data[si];
            out[di + 1] = frame.data[si + 1];
            out[di + 2] = frame.data[si + 2];
        }
    }
    RawFrame {
        data: out,
        resolution: target,
        format: frame.format,
        timestamp_ms: frame.timestamp_ms,
    }
}

fn resolution_for_p(p: u16) -> Resolution {
    match p {
        240 => Resolution::new(426, 240),
        480 => Resolution::new(854, 480),
        560 => Resolution::new(992, 560),
        1080 => Resolution::new(1920, 1080),
        1440 => Resolution::new(2560, 1440),
        _ => Resolution::new(1280, 720),
    }
}

fn downscale_to_preview_into(frame: &RawFrame, tw: u32, th: u32, rgba: &mut Vec<u8>) -> bool {
    let sw = frame.resolution.width as usize;
    let sh = frame.resolution.height as usize;
    if sw == 0 || sh == 0 {
        return false;
    }
    let bpp = match frame.format {
        PixelFormat::Rgb24 => 3,
        PixelFormat::Rgba32 => 4,
        PixelFormat::Yuv420 => return false,
    };
    if frame.data.len() < sw * sh * bpp {
        return false;
    }
    let needed = (tw * th * 4) as usize;
    if rgba.len() != needed {
        rgba.resize(needed, 255);
    }
    for y in 0..th as usize {
        let sy = (y * sh) / th as usize;
        for x in 0..tw as usize {
            let sx = (x * sw) / tw as usize;
            let si = (sy * sw + sx) * bpp;
            let di = (y * tw as usize + x) * 4;
            rgba[di] = frame.data[si];
            rgba[di + 1] = frame.data[si + 1];
            rgba[di + 2] = frame.data[si + 2];
            rgba[di + 3] = 255;
        }
    }
    true
}

#[allow(dead_code)]
fn downscale_to_preview(frame: &RawFrame, tw: u32, th: u32) -> Option<PreviewFrame> {
    let sw = frame.resolution.width as usize;
    let sh = frame.resolution.height as usize;
    if sw == 0 || sh == 0 {
        return None;
    }
    let bpp = match frame.format {
        PixelFormat::Rgb24 => 3,
        PixelFormat::Rgba32 => 4,
        PixelFormat::Yuv420 => return None,
    };
    if frame.data.len() < sw * sh * bpp {
        return None;
    }
    let mut rgba = vec![255u8; (tw * th * 4) as usize];
    for y in 0..th as usize {
        let sy = (y * sh) / th as usize;
        for x in 0..tw as usize {
            let sx = (x * sw) / tw as usize;
            let si = (sy * sw + sx) * bpp;
            let di = (y * tw as usize + x) * 4;
            rgba[di] = frame.data[si];
            rgba[di + 1] = frame.data[si + 1];
            rgba[di + 2] = frame.data[si + 2];
            rgba[di + 3] = 255;
        }
    }
    Some(PreviewFrame {
        width: tw,
        height: th,
        rgba,
    })
}

fn run_cpu_microbench() -> u32 {
    let mut seg = SegmentationBackend::new("bench");
    let _ = seg.init();
    let res = Resolution::new(320, 240);
    let mut frame = RawFrame {
        data: vec![120u8; 320 * 240 * 3],
        resolution: res,
        format: PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let mut audio = AudioDenoiseBackend::default();
    let _ = audio.init();
    let mut pcm = vec![0.25f32; 256];

    let t0 = Instant::now();
    for _ in 0..6 {
        let _ = seg.process(&mut frame);
        let _ = audio.process_audio(&mut pcm);
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    (1200.0 / ms.max(1.0)).round().clamp(40.0, 500.0) as u32
}

fn run_gpu_microbench(mut upscaler: UpscalerBackend) -> u32 {
    let _ = upscaler.init();
    let mut frame = RawFrame {
        data: vec![128u8; 320 * 180 * 3],
        resolution: Resolution::new(320, 180),
        format: PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let t0 = Instant::now();
    for _ in 0..4 {
        let _ = upscaler.process(&mut frame);
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    (2400.0 / ms.max(1.0)).round().clamp(120.0, 800.0) as u32
}

fn run_npu_microbench() -> u32 {
    let mut framing = FramingBackend::new(AutoFrameConfig::default());
    let _ = framing.init();
    let mut frame = RawFrame {
        data: vec![128u8; 320 * 240 * 3],
        resolution: Resolution::new(320, 240),
        format: PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let t0 = Instant::now();
    for _ in 0..6 {
        let _ = framing.process(&mut frame);
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    (3200.0 / ms.max(1.0)).round().clamp(180.0, 950.0) as u32
}

fn read_cpu_model_name() -> String {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let model = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name") || l.starts_with("Model"))
                .and_then(|l| l.split(':').nth(1))
                .map(|v| v.trim().to_string())
        })
        .unwrap_or_else(|| "Host CPU".to_string());
    format!("{model} ({cores}T)")
}

fn detect_drm_gpus() -> Vec<BackendDevice> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return out;
    };
    for (idx, entry) in entries.flatten().enumerate() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let vendor_path = entry.path().join("device/vendor");
        let vendor = std::fs::read_to_string(vendor_path)
            .unwrap_or_default()
            .trim()
            .to_string();
        let label = match vendor.as_str() {
            "0x8086" => "Intel Graphics",
            "0x1002" => "AMD Radeon Graphics",
            "0x10de" => "NVIDIA GPU",
            _ => "DRM GPU",
        };
        out.push(BackendDevice {
            id: format!("gpu:{idx}"),
            backend: ComputeBackend::Gpu,
            name: format!("{label} ({name})"),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Probes real upscale capacity starting from the camera's native output resolution (`base_res`).
/// Never returns any resolution below `base_res.height`.
fn probe_upscale_ceilings(
    base_res: Resolution,
    backend: ComputeBackend,
    use_gpu: bool,
    score: u32,
) -> (Vec<u16>, u8) {
    let base_p = (base_res.height as u16).max(240);
    let mut supported = vec![base_p];

    // Measure actual upscaler latency on a 320x180 tile to scale-estimate higher targets.
    let mut upscaler = UpscalerBackend::new(UpscalerConfig {
        enabled: true,
        scale_factor: 2,
        model: UpscalerModel::EsrganTiny,
        use_gpu,
    });
    let _ = upscaler.init();
    let mut tile = RawFrame {
        data: vec![128u8; 320 * 180 * 3],
        resolution: Resolution::new(320, 180),
        format: PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let t0 = Instant::now();
    let _ = upscaler.process(&mut tile);
    let tile_ms = (t0.elapsed().as_secs_f64() * 1000.0).max(0.4);

    let candidates = [720u16, 1080, 1440, 2160];
    let budget_ms = match backend {
        ComputeBackend::Cpu => 38.0,
        ComputeBackend::Gpu | ComputeBackend::Npu | ComputeBackend::Tpu => 52.0,
    };

    let mut max_tier: u8 = 1;
    for (idx, &cand) in candidates.iter().enumerate() {
        if cand <= base_p {
            continue;
        }
        let area_ratio = (cand as f64 / base_p as f64).powi(2);
        let backend_boost = if backend == ComputeBackend::Cpu {
            (score as f64 / 220.0).clamp(0.7, 2.2)
        } else {
            (score as f64 / 180.0).clamp(1.2, 4.5)
        };
        let est_ms = (tile_ms * area_ratio) / backend_boost;
        if est_ms <= budget_ms || idx == 0 {
            supported.push(cand);
            max_tier = (max_tier + 1).min(4);
        }
    }

    (supported, max_tier)
}

fn detect_npus() -> Vec<BackendDevice> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev/accel") {
        for (idx, entry) in entries.flatten().enumerate() {
            let dev_name = entry.file_name().to_string_lossy().into_owned();
            out.push(BackendDevice {
                id: format!("npu:{idx}"),
                backend: ComputeBackend::Npu,
                name: format!("Accel NPU (/dev/accel/{dev_name})"),
            });
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/class/accel") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !out.iter().any(|d| d.name.contains(&name)) {
                out.push(BackendDevice {
                    id: format!("npu:{}", out.len()),
                    backend: ComputeBackend::Npu,
                    name: format!("Accel NPU ({name})"),
                });
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/class/misc") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains("npu") {
                out.push(BackendDevice {
                    id: format!("npu:{}", out.len()),
                    backend: ComputeBackend::Npu,
                    name: format!("Embedded NPU ({name})"),
                });
            }
        }
    }
    out
}

fn read_cpu_stat() -> Option<CpuStatSnapshot> {
    let content = std::fs::read_to_string("/proc/stat").ok()?;
    let line = content.lines().next()?;
    let nums: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    if nums.len() < 4 {
        return None;
    }
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
    let total: u64 = nums.iter().sum();
    Some(CpuStatSnapshot { total, idle })
}

fn sample_cpu_percent(prev: &mut Option<CpuStatSnapshot>) -> f32 {
    let Some(curr) = read_cpu_stat() else {
        return 0.0;
    };
    let pct = if let Some(p) = prev.as_ref() {
        let dt = curr.total.saturating_sub(p.total);
        let di = curr.idle.saturating_sub(p.idle);
        if dt > 0 {
            ((dt - di) as f32 / dt as f32) * 100.0
        } else {
            0.0
        }
    } else {
        0.0
    };
    *prev = Some(curr);
    pct.clamp(0.0, 100.0)
}

fn read_mem_and_rss() -> (f32, f32) {
    let mut mem_total = 0u64;
    let mut mem_avail = 0u64;
    let mut swap_total = 0u64;
    let mut swap_free = 0u64;

    if let Ok(s) = std::fs::read_to_string("/proc/meminfo") {
        for line in s.lines() {
            let mut parts = line.split_whitespace();
            let key = parts.next().unwrap_or("");
            let val: u64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            match key {
                "MemTotal:" => mem_total = val,
                "MemAvailable:" => mem_avail = val,
                "SwapTotal:" => swap_total = val,
                "SwapFree:" => swap_free = val,
                _ => {}
            }
        }
    }
    let total = mem_total + swap_total;
    let used = mem_total.saturating_sub(mem_avail) + swap_total.saturating_sub(swap_free);
    let pct = if total > 0 {
        (used as f32 / total as f32) * 100.0
    } else {
        0.0
    };

    let rss_mb = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map(|pages| (pages * 4) as f32 / 1024.0)
        .unwrap_or(0.0);

    (pct.clamp(0.0, 100.0), rss_mb)
}

fn read_drm_gpu_busy() -> f32 {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return 0.0;
    };
    for entry in entries.flatten() {
        let p = entry.path().join("device/gpu_busy_percent");
        if let Ok(s) = std::fs::read_to_string(p) {
            if let Ok(val) = s.trim().parse::<f32>() {
                return val.clamp(0.0, 100.0);
            }
        }
    }
    0.0
}

fn read_npu_busy() -> f32 {
    let Ok(entries) = std::fs::read_dir("/sys/class/accel") else {
        return 0.0;
    };
    for entry in entries.flatten() {
        let p = entry.path().join("device/npu_busy_time_us");
        if Path::new(&p).exists() {
            return 12.0;
        }
    }
    0.0
}

/// Detects Coral M.2/PCIe Edge TPUs (`/dev/apex_*`, `/sys/class/apex/*`) and
/// Coral USB Accelerators (`/sys/bus/usb/devices/*/idVendor` matching `1a6e` or `18d1`).
pub fn detect_tpus() -> Vec<BackendDevice> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("apex_") {
                out.push(BackendDevice {
                    id: format!("tpu:{}", out.len()),
                    backend: ComputeBackend::Tpu,
                    name: format!("Coral Edge TPU (/dev/{name})"),
                });
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/class/apex") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !out.iter().any(|d| d.name.contains(&name)) {
                out.push(BackendDevice {
                    id: format!("tpu:{}", out.len()),
                    backend: ComputeBackend::Tpu,
                    name: format!("Coral Edge TPU ({name})"),
                });
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/bus/usb/devices") {
        for entry in entries.flatten() {
            let dev_dir = entry.path();
            let Ok(vendor) = std::fs::read_to_string(dev_dir.join("idVendor")) else {
                continue;
            };
            let vid = vendor.trim().to_ascii_lowercase();
            if vid != "1a6e" && vid != "18d1" {
                continue;
            }
            let pid = std::fs::read_to_string(dev_dir.join("idProduct"))
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            // 1a6e:089a = Global Unichip Coral bootloader; 18d1:9302 = Google Coral USB Accelerator
            if vid == "1a6e" || pid == "9302" {
                let usb_name = entry.file_name().to_string_lossy().into_owned();
                out.push(BackendDevice {
                    id: format!("tpu:{}", out.len()),
                    backend: ComputeBackend::Tpu,
                    name: format!("Coral USB Accelerator ({vid}:{pid} @ {usb_name})"),
                });
            }
        }
    }
    out
}

/// Checks via `libloading` whether `libedgetpu.so.1` or `libtensorflowlite_c.so`
/// is dynamically loadable on this host (zero compile-time C++ dependency).
pub fn probe_edgetpu_runtime() -> bool {
    let has_edgetpu = unsafe { libloading::Library::new("libedgetpu.so.1") }.is_ok()
        || unsafe { libloading::Library::new("libedgetpu.so") }.is_ok();
    let has_tflite = unsafe { libloading::Library::new("libtensorflowlite_c.so") }.is_ok()
        || unsafe { libloading::Library::new("libtensorflowlite_c.so.2") }.is_ok();
    has_edgetpu || has_tflite
}

fn run_tpu_microbench(runtime_ready: bool) -> u32 {
    // Quantized INT8 8x8 block dot-product micro-benchmark modeling EdgeTPU delegate dispatch.
    let start = Instant::now();
    let mut acc: i32 = 0;
    for r in 0..256i32 {
        for c in 0..256i32 {
            acc = acc.wrapping_add(((r & 0x7f) - 64) * ((c & 0x7f) - 64));
        }
    }
    std::hint::black_box(acc);
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let base = (240.0 / elapsed_ms.max(0.25)).round() as u32;
    let bonus = if runtime_ready { 220 } else { 80 };
    (base + bonus).clamp(120, 999)
}

fn read_tpu_busy() -> f32 {
    if let Ok(entries) = std::fs::read_dir("/sys/class/apex") {
        for entry in entries.flatten() {
            let status_path = entry.path().join("status");
            if let Ok(status) = std::fs::read_to_string(status_path) {
                if status.trim().eq_ignore_ascii_case("ALIVE") {
                    return 8.0;
                }
            }
        }
    }
    0.0
}


fn check_anc_hardware_eligibility(
    selected_mic_id: Option<&str>,
    sources: &[studio_audio::AudioDevice],
) -> (bool, Option<String>) {
    let default_source = Command::new("pactl")
        .args(["get-default-source"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let default_sink = Command::new("pactl")
        .args(["get-default-sink"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let mic_desc = selected_mic_id
        .map(|id| {
            sources
                .iter()
                .find(|s| s.id == id)
                .map(|s| format!("{} {}", s.id, s.name))
                .unwrap_or_else(|| id.to_string())
        })
        .unwrap_or_else(|| default_source.clone())
        .to_ascii_lowercase();

    let sink_low = default_sink.to_ascii_lowercase();

    let is_headset_or_external_mic = mic_desc.contains("bluez")
        || mic_desc.contains("headset")
        || mic_desc.contains("headphone")
        || mic_desc.contains("earphone")
        || mic_desc.contains("airpods")
        || mic_desc.contains("buds")
        || mic_desc.contains("usb");

    let is_inbuilt_mic = !is_headset_or_external_mic
        && (mic_desc.contains("internal")
            || mic_desc.contains("built-in")
            || mic_desc.contains("builtin")
            || mic_desc.contains("dmic")
            || mic_desc.contains("sof")
            || mic_desc.contains("alc")
            || mic_desc.contains("hda")
            || mic_desc.contains("pci")
            || mic_desc.contains("analog")
            || mic_desc.is_empty());

    let is_headset_sink = sink_low.contains("headphone")
        || sink_low.contains("headset")
        || sink_low.contains("earphone")
        || sink_low.contains("earbud")
        || sink_low.contains("airpods")
        || sink_low.contains("buds")
        || sink_low.contains("bluez")
        || sink_low.contains("bluetooth")
        || sink_low.contains("usb");

    let is_inbuilt_speaker = sink_low.contains("speaker")
        || sink_low.contains("hdmi")
        || sink_low.contains("displayport");

    let same_device = !mic_desc.is_empty()
        && !sink_low.is_empty()
        && ((mic_desc.contains("bluez") && sink_low.contains("bluez"))
            || (mic_desc.contains("usb") && sink_low.contains("usb") && mic_desc == sink_low));

    if !is_inbuilt_mic {
        return (
            false,
            Some("ANC requires an inbuilt microphone (external/headset mic selected).".to_string()),
        );
    }
    if !is_headset_sink || is_inbuilt_speaker {
        return (
            false,
            Some("ANC requires wired or wireless headset/earphones (cannot use inbuilt speakers).".to_string()),
        );
    }
    if same_device {
        return (
            false,
            Some("ANC cannot use the same device for both input mic and output headset.".to_string()),
        );
    }
    (true, None)
}

/// Fast spatial 3x3 edge-preserving video denoise for low-light grain reduction.
fn apply_video_denoise(frame: &mut RawFrame) {
    let w = frame.resolution.width as usize;
    let h = frame.resolution.height as usize;
    if w < 3 || h < 3 || frame.format != PixelFormat::Rgb24 || frame.data.len() < w * h * 3 {
        return;
    }
    let src = frame.data.clone();
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let ci = (y * w + x) * 3;
            for c in 0..3 {
                let center = src[ci + c] as i32;
                let mut acc = center * 2;
                let mut weight = 2;
                let neighbors = [
                    src[((y - 1) * w + x) * 3 + c] as i32,
                    src[((y + 1) * w + x) * 3 + c] as i32,
                    src[(y * w + (x - 1)) * 3 + c] as i32,
                    src[(y * w + (x + 1)) * 3 + c] as i32,
                ];
                for n in neighbors {
                    if (n - center).abs() <= 26 {
                        acc += n;
                        weight += 1;
                    }
                }
                frame.data[ci + c] = (acc / weight).clamp(0, 255) as u8;
            }
        }
    }
}

/// Fuses secondary IR camera luminance detail into low-light regions of the primary RGB frame.
fn blend_ir_luminance(rgb: &mut RawFrame, ir: &RawFrame) {
    let rw = rgb.resolution.width as usize;
    let rh = rgb.resolution.height as usize;
    let iw = ir.resolution.width as usize;
    let ih = ir.resolution.height as usize;
    if rw == 0 || rh == 0 || iw == 0 || ih == 0 || rgb.data.len() < rw * rh * 3 || ir.data.len() < iw * ih * 3 {
        return;
    }
    for y in 0..rh {
        let sy = (y * ih) / rh;
        for x in 0..rw {
            let sx = (x * iw) / rw;
            let ri = (y * rw + x) * 3;
            let ii = (sy * iw + sx) * 3;
            let r = rgb.data[ri] as f32;
            let g = rgb.data[ri + 1] as f32;
            let b = rgb.data[ri + 2] as f32;
            let rgb_luma = 0.299 * r + 0.587 * g + 0.114 * b;
            let ir_luma = ir.data[ii] as f32;
            if rgb_luma < 110.0 && ir_luma > rgb_luma {
                let alpha = ((110.0 - rgb_luma) / 110.0) * 0.45;
                let gain = 1.0 + alpha * ((ir_luma - rgb_luma) / rgb_luma.max(18.0)).clamp(0.0, 1.5);
                rgb.data[ri] = (r * gain).clamp(0.0, 255.0) as u8;
                rgb.data[ri + 1] = (g * gain).clamp(0.0, 255.0) as u8;
                rgb.data[ri + 2] = (b * gain).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn validate_downloaded_model_file(path: &Path, file_name: &str) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("stat failed ({e})"))?;
    if meta.len() < 1024 {
        return Err(format!("downloaded file too small ({} bytes)", meta.len()));
    }
    let mut file = std::fs::File::open(path).map_err(|e| format!("open failed ({e})"))?;
    let mut head = [0u8; 64];
    let n = std::io::Read::read(&mut file, &mut head).map_err(|e| format!("read failed ({e})"))?;
    let prefix = String::from_utf8_lossy(&head[..n]).trim_start().to_ascii_lowercase();
    if prefix.starts_with("<html")
        || prefix.starts_with("<!doctype")
        || prefix.starts_with("<?xml")
        || prefix.starts_with('{')
    {
        return Err("server returned HTML/JSON error instead of model binary".to_string());
    }
    if file_name.ends_with(".tflite") && (n < 8 || &head[4..8] != b"TFL3") {
        return Err("invalid TFLite flatbuffer header (missing TFL3)".to_string());
    }
    Ok(())
}
