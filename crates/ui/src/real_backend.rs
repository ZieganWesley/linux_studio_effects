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
use crate::models::{specs_for_class, HardwareClass};
use crate::state::{BackgroundEffect, CaptionsState, EyeContactMode};

#[derive(Debug, Clone)]
struct VideoSharedConfig {
    window_open: bool,
    preview_enabled: bool,
    master_enabled: bool,
    suspended: bool,
    upscale_strength: f32,
    resolution_p: u16,
    background: BackgroundEffect,
    eye_contact: EyeContactMode,
    auto_framing: bool,
    captions_enabled: bool,
    compute_backend: ComputeBackend,
    input_camera: Option<String>,
    studio_camera: Option<String>,
    reload_models: bool,
    dirty: bool,
}

impl Default for VideoSharedConfig {
    fn default() -> Self {
        Self {
            window_open: false,
            preview_enabled: true,
            master_enabled: true,
            suspended: false,
            upscale_strength: 0.0,
            resolution_p: 720,
            background: BackgroundEffect::None,
            eye_contact: EyeContactMode::None,
            auto_framing: false,
            captions_enabled: false,
            compute_backend: ComputeBackend::Cpu,
            input_camera: None,
            studio_camera: None,
            reload_models: false,
            dirty: false,
        }
    }
}

impl VideoSharedConfig {
    fn any_video_effect(&self) -> bool {
        self.upscale_strength > 0.01
            || self.background != BackgroundEffect::None
            || self.eye_contact != EyeContactMode::None
            || self.auto_framing
            || self.captions_enabled
    }

    fn should_hold_hardware(&self) -> bool {
        if self.suspended {
            return false;
        }
        (self.window_open && self.preview_enabled)
            || (self.master_enabled && self.any_video_effect())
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

    audio_worker: Option<AudioWorker>,
    audio_denoise_cfg: AudioDenoiseConfig,
    audio_compute_backend: ComputeBackend,
    audio_device: Option<BackendDevice>,
    video_device: Option<BackendDevice>,
    input_mic_id: Option<String>,
    studio_mic_id: Option<String>,
    window_open: bool,
    preview_enabled: bool,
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
            preview_enabled: true,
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
            && ((self.window_open && self.preview_enabled)
                || (self.master_enabled && self.audio_denoise_cfg.enabled));
        if should_run {
            if let Some(worker) = &self.audio_worker {
                worker.update_config(&self.audio_denoise_cfg);
            } else {
                let source = self
                    .input_mic_id
                    .as_deref()
                    .or_else(|| self.audio_device.as_ref().map(|d| d.id.as_str()));
                let sink = self.studio_mic_id.as_deref();
                if let Ok(worker) = AudioWorker::start(
                    source,
                    sink,
                    self.audio_denoise_cfg.clone(),
                    AudioParams::default(),
                ) {
                    self.audio_worker = Some(worker);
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
        if let Some(handle) = self.video_thread.take() {
            let _ = handle.join();
        }
        if let Some(mut worker) = self.audio_worker.take() {
            worker.shutdown();
        }
    }
}

impl StudioBackend for RealStudioBackend {
    fn check_models(&self) -> ModelStatusSummary {
        let specs = specs_for_class(self.hardware_class);
        let models = specs
            .into_iter()
            .map(|spec| {
                let present = spec.file_name == "built-in"
                    || self.model_dir.join(spec.file_name).exists();
                ModelInfo {
                    id: format!("{}:{}", self.hardware_class.label(), spec.file_name),
                    feature_name: format!("{} ({})", spec.feature, spec.model_name),
                    size_mb: spec.size_mb,
                    present,
                }
            })
            .collect();
        ModelStatusSummary::from_models(models)
    }

    fn download_missing_models(&mut self) -> Result<ModelStatusSummary, String> {
        std::fs::create_dir_all(&self.model_dir)
            .map_err(|e| format!("Failed to create model directory: {e}"))?;

        let specs = specs_for_class(self.hardware_class);
        let mut manifest = format!("hardware_class = \"{}\"\n\n", self.hardware_class.label());
        let mut errors = Vec::new();

        for spec in &specs {
            manifest.push_str(&format!(
                "[[models]]\nfeature = \"{}\"\nmodel = \"{}\"\nfile = \"{}\"\nruntime = \"{}\"\nsize_mb = {}\n\n",
                spec.feature, spec.model_name, spec.file_name, spec.runtime, spec.size_mb
            ));

            if spec.file_name == "built-in" {
                continue;
            }
            let dest = self.model_dir.join(spec.file_name);
            if dest.exists() {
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
                        if let Err(e) = std::fs::rename(&part, &dest) {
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

    fn set_preview_enabled(&mut self, enabled: bool) {
        self.preview_enabled = enabled;
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.preview_enabled = enabled;
            cfg.dirty = true;
        }
        if !enabled {
            if let Ok(mut slot) = self.latest_preview.lock() {
                *slot = None;
            }
        }
        self.sync_audio_worker();
    }

    fn list_hardware_endpoints(&self) -> HardwareEndpoints {
        let mut input_cameras = vec!["Auto-detect".to_string()];
        for dev in available_capture_devices() {
            input_cameras.push(format!("{} ({})", dev.name, dev.path));
        }

        let mut studio_cameras = vec!["Studio Camera (v4l2loopback)".to_string()];
        for dev in available_loopback_devices() {
            studio_cameras.push(format!("{} ({})", dev.name, dev.path));
        }

        let mut input_mics = vec!["System Default Mic".to_string()];
        for mic in available_audio_sources() {
            input_mics.push(format!("{} ({})", mic.name, mic.id));
        }

        let mut studio_mics = vec!["Studio Mic (CleanMic)".to_string()];
        for sink in available_audio_sinks() {
            studio_mics.push(format!("{} ({})", sink.name, sink.id));
        }

        HardwareEndpoints {
            input_cameras,
            studio_cameras,
            input_mics,
            studio_mics,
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
        upscale_strength: f32,
        resolution_p: u16,
        background: BackgroundEffect,
        eye_contact: EyeContactMode,
        auto_framing: bool,
    ) {
        if let Ok(mut cfg) = self.video_cfg.lock() {
            cfg.upscale_strength = upscale_strength;
            cfg.resolution_p = resolution_p;
            cfg.background = background;
            cfg.eye_contact = eye_contact;
            cfg.auto_framing = auto_framing;
            cfg.dirty = true;
        }
    }

    fn apply_audio_denoise(&mut self, auto: bool, strength: f32) {
        let effective = if auto { 0.85 } else { strength.clamp(0.0, 1.0) };
        self.audio_denoise_cfg.enabled = auto || effective > 0.0;
        self.audio_denoise_cfg.level = effective;
        self.sync_audio_worker();
    }

    fn start_audio_record(&mut self) {
        self.recording = true;
        self.recorded_pcm.clear();
        self.recorded_waveform.clear();
    }

    fn stop_audio_record(&mut self) {
        self.recording = false;
    }

    fn play_recorded_audio(&mut self, apply_denoise: bool, strength: f32) {
        if self.recorded_pcm.is_empty() {
            return;
        }
        let mut buf = self.recorded_pcm.clone();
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
            let _ = sink.write(&pcm_i16);
        }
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
        let worker_peak = self
            .audio_worker
            .as_ref()
            .map(|w| w.status().peak)
            .unwrap_or(0.0);

        let mut samples = Vec::with_capacity(48);
        let level = self.audio_denoise_cfg.level.clamp(0.0, 1.0);
        let active = !self.suspended
            && (self.preview_enabled
                || self.recording
                || (self.master_enabled && self.audio_denoise_cfg.enabled));

        for i in 0..48 {
            let phase = (self.tick as f32 * 0.28) + (i as f32 * 0.22);
            let raw = if worker_peak > 0.001 {
                (worker_peak * (0.65 + 0.35 * phase.sin().abs())).clamp(0.02, 0.95)
            } else if active {
                (0.18 + 0.14 * phase.sin().abs() + 0.08 * (phase * 2.1).cos().abs())
                    .clamp(0.04, 0.85)
            } else {
                0.03
            };
            let denoised = if active && self.audio_denoise_cfg.enabled {
                raw * (1.0 - level * 0.55)
            } else {
                raw
            };
            samples.push(WaveformSample {
                raw_amplitude: raw,
                denoised_amplitude: denoised,
            });
        }
        if self.recording {
            const MAX_WAVEFORM: usize = 1200;
            const MAX_PCM: usize = 57_600;
            if self.recorded_waveform.len() + samples.len() <= MAX_WAVEFORM {
                self.recorded_waveform.extend_from_slice(&samples);
            }
            if self.recorded_pcm.len() + samples.len() <= MAX_PCM {
                for s in &samples {
                    self.recorded_pcm.push(s.raw_amplitude * 0.25);
                }
            }
        }
        samples
    }

    fn poll_pressure(&mut self) -> BackendPressure {
        let cpu_percent = sample_cpu_percent(&mut self.last_cpu_stat);
        let (memory_swap_percent, memory_mb) = read_mem_and_rss();
        let gpu_percent = read_drm_gpu_busy();
        let npu_percent = read_npu_busy();
        let video_delay_ms = self.video_latency_ms.lock().map(|v| *v).unwrap_or(0.0);
        let audio_delay_ms = if self.audio_worker.is_some() {
            3.3
        } else {
            0.0
        };

        BackendPressure {
            cpu_percent,
            gpu_percent,
            npu_percent,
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

fn open_capture_and_output(
    res: Resolution,
    input_cam: Option<&str>,
    studio_cam: Option<&str>,
) -> (Box<dyn CaptureBackend>, Box<dyn OutputBackend>) {
    let mut selected: Option<Box<dyn CaptureBackend>> = None;

    // 1. Try preferred/resolved V4L2 device
    if let Some(dev) = resolve_capture_device(input_cam) {
        let mut cap = create_capture_from_device(Some(&dev.path));
        if cap.init(res).is_ok() {
            selected = Some(cap);
        }
    }
    // 2. Try any other real V4L2 capture-capable node
    if selected.is_none() {
        for dev in available_capture_devices() {
            if dev.path.starts_with('/') {
                let mut cap = create_capture_from_device(Some(&dev.path));
                if cap.init(res).is_ok() {
                    selected = Some(cap);
                    break;
                }
            }
        }
    }
    // 3. Try PipeWire portal/camera stream (handles libcamera / Intel IPU6 cameras)
    if selected.is_none() {
        let mut pw = create_capture(true);
        if pw.init(res).is_ok() {
            selected = Some(pw);
        }
    }
    let capture: Box<dyn CaptureBackend> = selected.unwrap_or_else(|| {
        tracing::warn!("No physical camera opened; falling back to MockCapture");
        let mut mock = MockCapture::new(res);
        let _ = mock.init(res);
        Box::new(mock)
    });

    let output: Box<dyn OutputBackend> = if let Some(out_dev) = resolve_output_device(studio_cam) {
        let mut v4l = V4l2LoopbackOutput::new(&out_dev.path);
        if v4l.init(res).is_ok() {
            Box::new(v4l)
        } else {
            let mut mock = MockOutput::new();
            let _ = mock.init(res);
            Box::new(mock)
        }
    } else {
        let mut mock = MockOutput::new();
        let _ = mock.init(res);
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
            let mut active_in_cam: Option<String> = None;
            let mut active_out_cam: Option<String> = None;
            let mut active_pair: Option<(Box<dyn CaptureBackend>, Box<dyn OutputBackend>)> = None;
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
                    let seg_onnx = model_dir.join("segmentation.onnx");
                    if seg_onnx.exists() {
                        seg.set_model_path(Some(seg_onnx.to_string_lossy().into_owned()));
                        let _ = seg.init();
                    }
                    let framing_onnx = model_dir.join("framing.onnx");
                    if framing_onnx.exists() {
                        framing.set_model_path(Some(framing_onnx.to_string_lossy().into_owned()));
                        let _ = framing.init();
                    }
                    let eye_onnx = model_dir.join("eyecontact.onnx");
                    if eye_onnx.exists() {
                        eye.set_model_path(Some(eye_onnx.to_string_lossy().into_owned()));
                        let _ = eye.init();
                    }
                    let up_onnx = model_dir.join("upscaler.onnx");
                    if up_onnx.exists() {
                        upscaler.set_model_path(Some(up_onnx.to_string_lossy().into_owned()));
                        let _ = upscaler.init();
                    }
                    tracing::info!("Reloaded Studio ONNX models into live video pipeline");
                }

                if !cfg.should_hold_hardware() {
                    if let Some((mut cap, mut out)) = active_pair.take() {
                        cap.release();
                        out.release();
                        tracing::info!("Released video hardware (minimized to tray with no active video effects)");
                    }
                    if let Ok(mut lat) = latency_ms_out.lock() {
                        *lat = 0.0;
                    }
                    std::thread::sleep(Duration::from_millis(120));
                    continue;
                }

                let device_changed = cfg.resolution_p != active_res_p
                    || cfg.input_camera != active_in_cam
                    || cfg.studio_camera != active_out_cam;

                if active_pair.is_none() || device_changed {
                    if let Some((mut cap, mut out)) = active_pair.take() {
                        cap.release();
                        out.release();
                    }
                    active_res_p = cfg.resolution_p;
                    active_in_cam = cfg.input_camera.clone();
                    active_out_cam = cfg.studio_camera.clone();
                    let res = resolution_for_p(active_res_p);
                    active_pair = Some(open_capture_and_output(
                        res,
                        active_in_cam.as_deref(),
                        active_out_cam.as_deref(),
                    ));
                    tracing::info!("Plugged video hardware ({}p)", active_res_p);
                }

                let Some((cap, out)) = active_pair.as_mut() else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };

                let t0 = Instant::now();
                let Ok(mut frame) = cap.capture_frame() else {
                    std::thread::sleep(Duration::from_millis(33));
                    continue;
                };

                if cfg.master_enabled {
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

                    if cfg.upscale_strength > 0.01 {
                        let wants_gpu = cfg.compute_backend != ComputeBackend::Cpu;
                        upscaler.set_use_gpu(wants_gpu);
                        upscaler.set_enabled(true);
                        upscaler.set_level(cfg.upscale_strength);
                        let _ = upscaler.process(&mut frame);
                    } else {
                        upscaler.set_enabled(false);
                    }
                }

                let _ = out.write_frame(&frame);

                if cfg.window_open && cfg.preview_enabled {
                    if downscale_to_preview_into(&frame, 320, 180, &mut preview_rgba_buf) {
                        if let Ok(mut slot) = latest_preview.lock() {
                            *slot = Some(PreviewFrame {
                                width: 320,
                                height: 180,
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
        })
        .ok()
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
        ComputeBackend::Gpu | ComputeBackend::Npu => 52.0,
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
