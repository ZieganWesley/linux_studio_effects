use eframe::egui;
use std::time::{Duration, Instant};
use studio_audio::{
    available_audio_sinks, available_audio_sources, AudioDenoiseBackend, AudioDevice, AudioWorker,
};
use studio_captions::CaptionsBackend;
use studio_capture::{
    available_capture_devices, available_loopback_devices, create_capture,
    create_capture_from_device, resolve_capture_device, resolve_output_device, CaptureDevice,
    PipelineRunner, V4l2LoopbackOutput,
};
use studio_core::{
    mean_frame_diff, AppConfig, AudioDenoiseConfig, CaptureBackend, DevicePreference,
    EffectBackend, EyeContactMode, OutputBackend, Pipeline, PipelineStage, RawFrame, Resolution,
};
use studio_eyecontact::EyeContactBackend;
use studio_framing::FramingBackend;
use studio_segmentation::SegmentationBackend;
use studio_upscaler::UpscalerBackend;
use tracing::info;

#[cfg(feature = "bench")]
fn read_cpu_ticks() -> u64 {
    if let Ok(s) = std::fs::read_to_string("/proc/self/stat") {
        let parts: Vec<&str> = s.split_whitespace().collect();
        if parts.len() > 14 {
            let utime: u64 = parts[13].parse().unwrap_or(0);
            let stime: u64 = parts[14].parse().unwrap_or(0);
            return utime + stime;
        }
    }
    0
}

#[cfg(feature = "bench")]
fn read_rss_kb() -> u64 {
    if let Ok(s) = std::fs::read_to_string("/proc/self/statm") {
        let parts: Vec<&str> = s.split_whitespace().collect();
        if parts.len() > 1 {
            let pages: u64 = parts[1].parse().unwrap_or(0);
            return pages * 4; // 4 KB pages
        }
    }
    0
}

#[cfg(feature = "bench")]
fn hardware_summary() -> String {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .map(|l| l.split(':').nth(1).unwrap_or("").trim().to_string())
        })
        .unwrap_or_else(|| "unknown CPU".to_string());
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let mem_kb = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("MemTotal"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
        })
        .unwrap_or(0);
    format!("CPU: {} ({} cores), RAM: {} MB", cpu, cores, mem_kb / 1024)
}

#[derive(Debug, Clone)]
#[cfg(feature = "bench")]
struct BenchmarkReport {
    cycles: usize,
    width: u32,
    height: u32,
    avg_latency_ms: f64,
    avg_capture_ms: f64,
    avg_process_ms: f64,
    avg_output_ms: f64,
    avg_audio_ms: f64,
    throughput_fps: f64,
    peak_rss_kb: u64,
    frames_written: u64,
    budget_ms: f64,
    verdict: &'static str,
}

#[cfg(feature = "bench")]
impl BenchmarkReport {
    fn verdict_for(avg_ms: f64, budget_ms: f64) -> &'static str {
        if avg_ms <= budget_ms {
            "PASS"
        } else {
            "FAIL"
        }
    }
}

#[cfg(feature = "bench")]
fn run_benchmark() {
    let report = run_benchmark_with(50, Resolution::new(320, 240));
    print_benchmark_report(&report);
}

#[cfg(feature = "bench")]
fn run_benchmark_with(cycles: usize, resolution: Resolution) -> BenchmarkReport {
    use std::time::Instant;
    use studio_capture::{MockCapture, MockOutput};
    use studio_core::{AudioBackend, CaptureBackend, OutputBackend, Pipeline, PipelineStage};

    println!("=== Studio Effects Benchmark ===");
    println!("Hardware: {}", hardware_summary());
    println!("Backends: segmentation, framing, eye-contact, upscaler, audio-denoise, captions");
    println!(
        "Cycles: {} @ {}x{}",
        cycles, resolution.width, resolution.height
    );
    println!();

    // Build pipeline with all effect stages.
    let mut pipeline = Pipeline::new();
    pipeline.add_stage(PipelineStage::new(Box::new(
        studio_segmentation::SegmentationBackend::default(),
    )));
    pipeline.add_stage(PipelineStage::new(Box::new(
        studio_framing::FramingBackend::default(),
    )));
    pipeline.add_stage(PipelineStage::new(Box::new(
        studio_eyecontact::EyeContactBackend::default(),
    )));
    pipeline.add_stage(PipelineStage::new(Box::new(
        studio_upscaler::UpscalerBackend::default(),
    )));
    pipeline.add_stage(PipelineStage::new(Box::new(
        studio_captions::CaptionsBackend::default(),
    )));

    let mut capture = MockCapture::new(resolution);
    let mut output = MockOutput::new();
    capture.init(resolution).unwrap();
    output.init(resolution).unwrap();

    let mut audio = studio_audio::AudioDenoiseBackend::default();
    audio.init().unwrap();

    let mut total_ms = 0u128;
    let mut peak_rss = 0u64;

    let mut total_cap = 0u128;
    let mut total_proc = 0u128;
    let mut total_out = 0u128;
    let mut total_audio = 0u128;
    for cycle in 1..=cycles {
        let c0 = read_cpu_ticks();
        let m0 = read_rss_kb();
        let t0 = Instant::now();

        let tc = Instant::now();
        let mut frame = capture.capture_frame().unwrap();
        let cap_us = tc.elapsed().as_micros();
        let tp = Instant::now();
        pipeline.process_frame(&mut frame).unwrap();
        let proc_us = tp.elapsed().as_micros();
        let to = Instant::now();
        output.write_frame(&frame).unwrap();
        let out_us = to.elapsed().as_micros();
        let ta = Instant::now();
        let mut samples = vec![0.5f32; 256];
        audio.process_audio(&mut samples).unwrap();
        let audio_us = ta.elapsed().as_micros();

        let elapsed = t0.elapsed();
        let c1 = read_cpu_ticks();
        let m1 = read_rss_kb();
        let ms = elapsed.as_micros() as f64 / 1000.0;
        total_ms += elapsed.as_micros();
        total_cap += cap_us;
        total_proc += proc_us;
        total_out += out_us;
        total_audio += audio_us;
        if m1 > peak_rss {
            peak_rss = m1;
        }
        println!(
            "cycle {:>3}/{}: total {:.3} ms (cap {:.3} + proc {:.3} + out {:.3} + audio {:.3}) | cpu_ticks {} | rss {} KB -> {} KB",
            cycle,
            cycles,
            ms,
            cap_us as f64 / 1000.0,
            proc_us as f64 / 1000.0,
            out_us as f64 / 1000.0,
            audio_us as f64 / 1000.0,
            c1.saturating_sub(c0),
            m0,
            m1
        );
    }

    let avg_ms = (total_ms as f64 / cycles as f64) / 1000.0;
    let fps = if avg_ms > 0.0 { 1000.0 / avg_ms } else { 0.0 };
    let avg_cap = (total_cap as f64 / cycles as f64) / 1000.0;
    let avg_proc = (total_proc as f64 / cycles as f64) / 1000.0;
    let avg_out = (total_out as f64 / cycles as f64) / 1000.0;
    let avg_audio = (total_audio as f64 / cycles as f64) / 1000.0;
    let budget_ms = 33.0;
    BenchmarkReport {
        cycles,
        width: resolution.width,
        height: resolution.height,
        avg_latency_ms: avg_ms,
        avg_capture_ms: avg_cap,
        avg_process_ms: avg_proc,
        avg_output_ms: avg_out,
        avg_audio_ms: avg_audio,
        throughput_fps: fps,
        peak_rss_kb: peak_rss,
        frames_written: output.frames_written,
        budget_ms,
        verdict: BenchmarkReport::verdict_for(avg_ms, budget_ms),
    }
}

#[cfg(feature = "bench")]
fn print_benchmark_report(report: &BenchmarkReport) {
    println!();
    println!("=== Summary ===");
    println!("Status: OK (all {} cycles completed)", report.cycles);
    println!("Backend: Rust/CPU (NPU unavailable in this build)");
    println!(
        "Avg latency: {:.3} ms/frame (budget {:.1} ms) -> {}",
        report.avg_latency_ms, report.budget_ms, report.verdict
    );
    println!("Throughput: {:.1} fps", report.throughput_fps);
    println!(
        "Per-stage avg: capture {:.3} ms | process {:.3} ms | output {:.3} ms | audio {:.3} ms",
        report.avg_capture_ms, report.avg_process_ms, report.avg_output_ms, report.avg_audio_ms
    );
    println!("Peak RSS: {} KB", report.peak_rss_kb);
    println!("Frames written: {}", report.frames_written);
    println!(
        "BENCH_JSON: {{\"cycles\":{},\"resolution\":\"{}x{}\",\"avg_latency_ms\":{:.3},\"avg_capture_ms\":{:.3},\"avg_process_ms\":{:.3},\"avg_output_ms\":{:.3},\"avg_audio_ms\":{:.3},\"throughput_fps\":{:.1},\"peak_rss_kb\":{},\"frames_written\":{},\"budget_ms\":{:.1},\"verdict\":\"{}\"}}",
        report.cycles,
        report.width,
        report.height,
        report.avg_latency_ms,
        report.avg_capture_ms,
        report.avg_process_ms,
        report.avg_output_ms,
        report.avg_audio_ms,
        report.throughput_fps,
        report.peak_rss_kb,
        report.frames_written,
        report.budget_ms,
        report.verdict
    );
}

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt::init();
    #[cfg(feature = "bench")]
    let args: Vec<String> = std::env::args().collect();
    #[cfg(feature = "bench")]
    if args.iter().any(|a| a == "--bench" || a == "bench") {
        run_benchmark();
        return Ok(());
    }
    info!("Starting Studio Effects");

    let config = AppConfig::load(&AppConfig::default_path()).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([420.0, 700.0])
            .with_title("Studio Effects"),
        ..Default::default()
    };

    eframe::run_native(
        "Studio Effects",
        options,
        Box::new(|_cc| Ok(Box::new(StudioApp::new(config)))),
    )
}

fn frame_to_color_image(frame: &studio_core::RawFrame) -> egui::ColorImage {
    let w = frame.resolution.width as usize;
    let h = frame.resolution.height as usize;
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            if i + 2 < frame.data.len() {
                pixels.push(egui::Color32::from_rgb(
                    frame.data[i],
                    frame.data[i + 1],
                    frame.data[i + 2],
                ));
            } else {
                pixels.push(egui::Color32::BLACK);
            }
        }
    }
    egui::ColorImage {
        size: [w, h],
        pixels,
    }
}

/// Direction threshold for the brightness indicator: 0.5% of full scale.
const BRIGHTNESS_EPSILON: f32 = 0.005;

/// Mean byte value of a frame in `0.0..=1.0`, or `None` when the frame has no data.
fn frame_mean_brightness(frame: &RawFrame) -> Option<f32> {
    if frame.data.is_empty() {
        return None;
    }
    let total: u64 = frame.data.iter().map(|b| *b as u64).sum();
    Some((total as f64 / (frame.data.len() as f64 * 255.0)) as f32)
}

/// Brightness of the with-effects frame minus the without-effects frame.
/// `None` when either frame has no data.
fn brightness_delta_from_frames(
    input: Option<&RawFrame>,
    output: Option<&RawFrame>,
) -> Option<f32> {
    match (
        input.and_then(frame_mean_brightness),
        output.and_then(frame_mean_brightness),
    ) {
        (Some(inp), Some(out)) => Some(out - inp),
        _ => None,
    }
}

/// Text for the up/down indicator, built from the real frame brightness delta.
/// The preview toggle is not an input, so the arrow only moves when the frames
/// change.
fn brightness_indicator(delta: Option<f32>) -> String {
    match delta {
        Some(d) if d > BRIGHTNESS_EPSILON => {
            format!("▲ brighter with effects ({:+.1}%)", d * 100.0)
        }
        Some(d) if d < -BRIGHTNESS_EPSILON => {
            format!("▼ darker with effects ({:+.1}%)", d * 100.0)
        }
        Some(_) => "= same brightness with effects".to_string(),
        None => "— no frame yet".to_string(),
    }
}

/// Fixed-rate frame clock. The UI loop asks once per repaint whether the next
/// frame is due, so the loop never free-runs.
#[derive(Debug, Clone)]
struct FramePacer {
    interval: Duration,
    next: Option<Instant>,
}

impl FramePacer {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            next: None,
        }
    }

    fn reset(&mut self) {
        self.next = None;
    }

    /// True when a frame is due. Advances the deadline by one interval and
    /// never lets it fall behind the current time.
    fn due(&mut self, now: Instant) -> bool {
        match self.next {
            None => {
                self.next = Some(now + self.interval);
                true
            }
            Some(next) if now >= next => {
                let advanced = next + self.interval;
                self.next = Some(if advanced > now {
                    advanced
                } else {
                    now + self.interval
                });
                true
            }
            Some(_) => false,
        }
    }

    /// Time left before the next frame, at least 1 ms.
    fn wait_hint(&self, now: Instant) -> Duration {
        match self.next {
            Some(next) => next
                .saturating_duration_since(now)
                .max(Duration::from_millis(1)),
            None => Duration::from_millis(1),
        }
    }
}

/// Target frame interval for the UI loop (30 frames per second).
fn frame_interval(fps: f64) -> Duration {
    if fps <= 0.0 {
        return Duration::from_millis(1);
    }
    Duration::from_secs_f64(1.0 / fps)
}

const TARGET_FPS: f64 = 30.0;

struct StudioApp {
    config: AppConfig,
    segmentation: SegmentationBackend,
    framing: FramingBackend,
    eye_contact: EyeContactBackend,
    upscaler: UpscalerBackend,
    audio: AudioDenoiseBackend,
    captions: CaptionsBackend,
    running: bool,
    active_tab: usize,
    audio_preview: bool,
    audio_samples: Vec<f32>,
    status: String,
    frames_processed: u64,
    runner: Option<PipelineRunner>,
    preview_with: Option<egui::TextureHandle>,
    preview_without: Option<egui::TextureHandle>,
    preview_before: Option<egui::TextureHandle>,
    preview_after: Option<egui::TextureHandle>,
    frame_diff: Option<f32>,
    /// Brightness of the with-effects frame minus the without-effects frame.
    brightness_delta: Option<f32>,
    pacer: FramePacer,
    capture_devices: Vec<CaptureDevice>,
    output_devices: Vec<CaptureDevice>,
    active_capture: String,
    active_output: String,
    audio_sources: Vec<AudioDevice>,
    audio_sinks: Vec<AudioDevice>,
    audio_worker: Option<AudioWorker>,
    audio_status: String,
}

impl StudioApp {
    fn new(config: AppConfig) -> Self {
        let mut app = Self {
            config,
            segmentation: SegmentationBackend::default(),
            framing: FramingBackend::default(),
            eye_contact: EyeContactBackend::default(),
            upscaler: UpscalerBackend::default(),
            audio: AudioDenoiseBackend::default(),
            captions: CaptionsBackend::default(),
            running: false,
            active_tab: 0,
            audio_preview: false,
            audio_samples: vec![0.0; 256],
            status: "Stopped".to_string(),
            frames_processed: 0,
            runner: None,
            preview_with: None,
            preview_without: None,
            preview_before: None,
            preview_after: None,
            frame_diff: None,
            brightness_delta: None,
            pacer: FramePacer::new(frame_interval(TARGET_FPS)),
            capture_devices: Vec::new(),
            output_devices: Vec::new(),
            active_capture: "-".to_string(),
            active_output: "-".to_string(),
            audio_sources: Vec::new(),
            audio_sinks: Vec::new(),
            audio_worker: None,
            audio_status: "Audio: stopped".to_string(),
        };
        app.rescan_devices();
        app
    }

    /// Refresh the list of real cameras and v4l2loopback nodes.
    fn rescan_devices(&mut self) {
        self.capture_devices = available_capture_devices()
            .into_iter()
            .filter(|d| d.path != "mock")
            .collect();
        self.output_devices = available_loopback_devices();
        self.audio_sources = available_audio_sources();
        self.audio_sinks = available_audio_sinks();
    }

    fn audio_config(&self) -> AudioDenoiseConfig {
        AudioDenoiseConfig {
            enabled: self.audio.enabled,
            vad_threshold: self.config.audio_denoise.vad_threshold,
            echo_cancel: self.config.audio_denoise.echo_cancel,
            level: self.config.effect_levels.mic_denoise,
            echo_cancel_delay: self.config.audio_denoise.echo_cancel_delay,
        }
    }

    /// Open the real microphone and virtual sink. A failure is shown, and the
    /// video path keeps running.
    fn start_audio(&mut self) {
        let params = studio_audio::AudioParams::default();
        match AudioWorker::start(
            self.config.audio_capture_device.as_deref(),
            self.config.audio_output_device.as_deref(),
            self.audio_config(),
            params,
        ) {
            Ok(worker) => {
                let created = if worker.cleanmic_created {
                    " (CleanMic sink created)"
                } else {
                    ""
                };
                self.audio_status = format!(
                    "Audio: {} -> {} ({} Hz, {} ch){}",
                    worker.source_id, worker.sink_id, params.sample_rate, params.channels, created
                );
                self.audio_worker = Some(worker);
                // The sink list changes when CleanMic was just created.
                self.audio_sinks = available_audio_sinks();
            }
            Err(e) => {
                self.audio_worker = None;
                self.audio_status = format!("Audio error: {}", e);
            }
        }
    }

    fn stop_audio(&mut self) {
        if let Some(mut worker) = self.audio_worker.take() {
            worker.stop();
        }
        self.audio_status = "Audio: stopped".to_string();
    }

    fn save_config(&self) {
        let path = AppConfig::default_path();
        if let Some(parent) = std::path::Path::new(&path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = self.config.save(&path) {
            tracing::error!("Failed to save config: {}", e);
        }
    }

    fn build_pipeline(&self) -> Pipeline {
        let mut pipeline = Pipeline::new();
        pipeline.add_stage(PipelineStage::new(Box::new(SegmentationBackend::default())));
        pipeline.add_stage(PipelineStage::new(Box::new(FramingBackend::default())));
        pipeline.add_stage(PipelineStage::new(Box::new(EyeContactBackend::default())));
        pipeline.add_stage(PipelineStage::new(Box::new(UpscalerBackend::default())));
        pipeline
    }

    fn start(&mut self) {
        if self.running {
            return;
        }
        // The old run's values must not show before the first new frame.
        self.frame_diff = None;
        self.brightness_delta = None;
        self.pacer.reset();
        let resolution = studio_core::Resolution::new(1280, 720);
        let pipeline = self.build_pipeline();
        self.rescan_devices();

        // Real camera: configured path, else first V4L2 camera, else the
        // PipeWire portal backend.
        let camera = resolve_capture_device(self.config.capture_device.as_deref());
        let (capture, capture_label): (Box<dyn CaptureBackend>, String) = match &camera {
            Some(d) => (
                create_capture_from_device(Some(&d.path)),
                format!("{} ({})", d.name, d.path),
            ),
            None => (create_capture(true), "PipeWire portal".to_string()),
        };

        // Virtual camera: configured node, else first v4l2loopback node.
        let virtual_cam = resolve_output_device(self.config.output_device.as_deref());
        let (output, output_label): (Box<dyn OutputBackend>, String) = match &virtual_cam {
            Some(d) => (
                Box::new(V4l2LoopbackOutput::new(&d.path)),
                format!("{} ({})", d.name, d.path),
            ),
            None => {
                let default = V4l2LoopbackOutput::default();
                let label = default.device_path().to_string();
                (Box::new(default), label)
            }
        };

        let mut runner = PipelineRunner::new(capture, pipeline, output);
        runner.set_captions(Box::new(CaptionsBackend::default()));
        match runner.init(resolution) {
            Ok(()) => {
                self.runner = Some(runner);
                self.sync_pipeline_levels();
                if let Some(r) = &mut self.runner {
                    r.set_running(true);
                }
                self.running = true;
                self.active_capture = capture_label;
                self.active_output = output_label;
                self.status = format!("Running: {} -> {}", self.active_capture, self.active_output);
                self.frames_processed = 0;
                self.start_audio();
            }
            Err(e) => {
                self.status = format!("Start failed: {}", e);
            }
        }
    }

    fn sync_pipeline_levels(&mut self) {
        if let Some(runner) = &mut self.runner {
            let pipeline = runner.pipeline_mut();
            if let Some(s) = pipeline.stages.get_mut(0) {
                s.enabled = self.segmentation.enabled;
                s.level = self.config.effect_levels.portrait_blur;
            }
            if let Some(s) = pipeline.stages.get_mut(1) {
                s.enabled = self.framing.enabled;
                s.level = self.config.effect_levels.auto_frame;
            }
            if let Some(s) = pipeline.stages.get_mut(2) {
                s.enabled = self.eye_contact.mode() != EyeContactMode::Off;
                s.level = self.config.effect_levels.eye_contact;
            }
            if let Some(s) = pipeline.stages.get_mut(3) {
                s.enabled = self.upscaler.enabled;
                s.level = self.config.effect_levels.upscale;
            }
            if let Some(a) = runner.audio_mut() {
                a.set_enabled(self.audio.enabled);
                a.set_level(self.config.effect_levels.mic_denoise);
                a.set_vad_threshold(self.config.audio_denoise.vad_threshold);
                a.set_echo_cancel(self.config.audio_denoise.echo_cancel);
                a.set_echo_cancel_delay(self.config.audio_denoise.echo_cancel_delay);
            }
            if let Some(c) = runner.captions_mut() {
                c.set_enabled(self.captions.enabled);
            }
        }
    }

    fn stop(&mut self) {
        self.stop_audio();
        if let Some(mut runner) = self.runner.take() {
            runner.release();
        }
        self.running = false;
        self.pacer.reset();
        self.frame_diff = None;
        self.brightness_delta = None;
        self.status = "Stopped".to_string();
    }

    /// Ordered teardown for app exit: stop the loop, join and free the audio
    /// worker (including the CleanMic node), then release the camera and the
    /// v4l2loopback streams. Idempotent.
    fn teardown(&mut self) {
        self.running = false;
        self.pacer.reset();
        if let Some(mut worker) = self.audio_worker.take() {
            worker.shutdown();
        }
        if let Some(mut runner) = self.runner.take() {
            runner.release();
        }
        self.frame_diff = None;
        self.brightness_delta = None;
        self.status = "Stopped".to_string();
        self.audio_status = "Audio: stopped".to_string();
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Ordered teardown when the user closes the window.
        if ctx.input(|i| i.viewport().close_requested())
            && (self.running || self.runner.is_some() || self.audio_worker.is_some())
        {
            self.teardown();
        }

        // Drive the pipeline at the paced rate while running.
        if self.running {
            self.sync_pipeline_levels();
            let now = Instant::now();
            if self.pacer.due(now) {
                if let Some(runner) = &mut self.runner {
                    match runner.step() {
                        Ok(()) => {
                            self.frames_processed += 1;
                            self.status = format!(
                                "Running: {} -> {} ({} frames)",
                                self.active_capture, self.active_output, self.frames_processed
                            );
                            // Compare the with-effects and without-effects frames.
                            let input = runner.last_input_frame();
                            let output = runner.last_output_frame();
                            self.frame_diff = match (input, output) {
                                (Some(inp), Some(out)) => mean_frame_diff(inp, out),
                                _ => None,
                            };
                            self.brightness_delta = brightness_delta_from_frames(input, output);
                            // Refresh live preview textures (with/without effects).
                            if let Some(out) = runner.last_output_frame() {
                                let img = frame_to_color_image(out);
                                self.preview_with = Some(ctx.load_texture(
                                    "preview_with",
                                    img,
                                    egui::TextureOptions::LINEAR,
                                ));
                            }
                            if let Some(inp) = runner.last_input_frame() {
                                let img = frame_to_color_image(inp);
                                self.preview_without = Some(ctx.load_texture(
                                    "preview_without",
                                    img,
                                    egui::TextureOptions::LINEAR,
                                ));
                            }
                        }
                        Err(e) => {
                            self.status = format!("Error: {}", e);
                            self.stop();
                        }
                    }
                }
            }
            ctx.request_repaint_after(self.pacer.wait_hint(Instant::now()));
        }

        // Refresh audio progress and push live slider values to the worker.
        if let Some(worker) = &self.audio_worker {
            let st = worker.status();
            let cfg = self.audio_config();
            worker.update_config(&cfg);
            self.audio_status = match st.last_error {
                Some(e) => format!("Audio error: {}", e),
                None if st.running => format!(
                    "Audio: {} -> {} ({} frames, {} blocks){}",
                    st.running_source,
                    st.running_sink,
                    st.frames,
                    st.blocks,
                    st.note
                        .as_deref()
                        .map(|n| format!(" - {}", n))
                        .unwrap_or_default()
                ),
                None => "Audio: stopped".to_string(),
            };
            self.audio_samples = if st.peak > 0.0 {
                vec![st.peak.min(1.0); 256]
            } else {
                vec![0.0; 256]
            };
        }

        // Refresh synthetic before/after preview textures while on the Video tab.
        if self.active_tab == 0 {
            let mut before = RawFrame {
                data: vec![0u8; 32 * 32 * 3],
                resolution: Resolution::new(32, 32),
                format: studio_core::PixelFormat::Rgb24,
                timestamp_ms: 0,
            };
            for y in 0..32usize {
                for x in 0..32usize {
                    let i = (y * 32 + x) * 3;
                    before.data[i] = (x * 8) as u8;
                    before.data[i + 1] = (y * 8) as u8;
                    before.data[i + 2] = 128;
                }
            }
            let img_before = frame_to_color_image(&before);
            self.preview_before =
                Some(ctx.load_texture("preview_before", img_before, egui::TextureOptions::LINEAR));

            let mut after = before.clone();
            let _ = self.segmentation.process(&mut after);
            let img_after = frame_to_color_image(&after);
            self.preview_after =
                Some(ctx.load_texture("preview_after", img_after, egui::TextureOptions::LINEAR));
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Studio Effects");
            ui.separator();

            // Device selector
            ui.label("Processing Device");
            egui::ComboBox::from_label("")
                .selected_text(format!("{:?}", self.config.device))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.config.device, DevicePreference::Auto, "Auto");
                    ui.selectable_value(&mut self.config.device, DevicePreference::Npu, "NPU");
                    ui.selectable_value(&mut self.config.device, DevicePreference::IGpu, "iGPU");
                    ui.selectable_value(&mut self.config.device, DevicePreference::Cpu, "CPU");
                });

            ui.separator();

            // Real hardware endpoints: camera and virtual camera.
            let cameras = self.capture_devices.clone();
            let camera_text = self
                .config
                .capture_device
                .clone()
                .unwrap_or_else(|| "Auto (first camera)".to_string());
            ui.horizontal(|ui| {
                ui.label("Camera");
                egui::ComboBox::from_id_salt("capture_device")
                    .selected_text(camera_text)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                self.config.capture_device.is_none(),
                                "Auto (first camera)",
                            )
                            .clicked()
                        {
                            self.config.capture_device = None;
                        }
                        if cameras.is_empty() {
                            ui.label("No /dev/video* camera found");
                        }
                        for d in &cameras {
                            let selected =
                                self.config.capture_device.as_deref() == Some(d.path.as_str());
                            if ui
                                .selectable_label(selected, format!("{} ({})", d.name, d.path))
                                .clicked()
                            {
                                self.config.capture_device = Some(d.path.clone());
                            }
                        }
                    });
            });

            let outputs = self.output_devices.clone();
            let output_text = self
                .config
                .output_device
                .clone()
                .unwrap_or_else(|| "Auto (first loopback)".to_string());
            ui.horizontal(|ui| {
                ui.label("Virtual cam");
                egui::ComboBox::from_id_salt("output_device")
                    .selected_text(output_text)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                self.config.output_device.is_none(),
                                "Auto (first loopback)",
                            )
                            .clicked()
                        {
                            self.config.output_device = None;
                        }
                        if outputs.is_empty() {
                            ui.label("No v4l2loopback device found");
                        }
                        for d in &outputs {
                            let selected =
                                self.config.output_device.as_deref() == Some(d.path.as_str());
                            if ui
                                .selectable_label(selected, format!("{} ({})", d.name, d.path))
                                .clicked()
                            {
                                self.config.output_device = Some(d.path.clone());
                            }
                        }
                    });
                if ui.button("Rescan").clicked() {
                    self.rescan_devices();
                }
            });

            ui.separator();

            // Tab bar
            ui.horizontal(|ui| {
                if ui.selectable_label(self.active_tab == 0, "Video").clicked() {
                    self.active_tab = 0;
                }
                if ui.selectable_label(self.active_tab == 1, "Audio").clicked() {
                    self.active_tab = 1;
                }
            });
            ui.separator();

            if self.active_tab == 0 {
                // ---- Video tab ----
                ui.label("Video Effects");

                // Portrait blur
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.segmentation.enabled, "Portrait Blur");
                    ui.add(
                        egui::Slider::new(&mut self.config.effect_levels.portrait_blur, 0.0..=1.0)
                            .text("Level"),
                    );
                });

                // Auto frame
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.framing.enabled, "Auto Frame");
                    ui.add(
                        egui::Slider::new(&mut self.config.effect_levels.auto_frame, 0.0..=1.0)
                            .text("Level"),
                    );
                });
                if self.framing.enabled {
                    ui.indent("auto_frame_opts", |ui| {
                        ui.add(
                            egui::Slider::new(&mut self.config.auto_frame.min_zoom, 1.0..=1.5)
                                .text("Min Zoom"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.auto_frame.max_zoom, 1.5..=3.0)
                                .text("Max Zoom"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.auto_frame.padding, 0.0..=0.5)
                                .text("Padding"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.auto_frame.smoothing, 0.0..=1.0)
                                .text("Smoothing"),
                        );
                    });
                }

                // Eye contact
                ui.horizontal(|ui| {
                    let mut ec_enabled = self.eye_contact.mode() != EyeContactMode::Off;
                    if ui.checkbox(&mut ec_enabled, "Eye Contact").changed() {
                        if ec_enabled {
                            self.eye_contact.set_mode(EyeContactMode::Natural);
                        } else {
                            self.eye_contact.set_mode(EyeContactMode::Off);
                        }
                    }
                    ui.add(
                        egui::Slider::new(&mut self.config.effect_levels.eye_contact, 0.0..=1.0)
                            .text("Level"),
                    );
                });
                if self.eye_contact.mode() != EyeContactMode::Off {
                    ui.indent("ec_opts", |ui| {
                        let mut mode = self.eye_contact.mode();
                        egui::ComboBox::from_label("Mode")
                            .selected_text(format!("{:?}", mode))
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(&mut mode, EyeContactMode::Natural, "Natural")
                                    .clicked()
                                {
                                    self.eye_contact.set_mode(EyeContactMode::Natural);
                                }
                                if ui
                                    .selectable_value(
                                        &mut mode,
                                        EyeContactMode::GazeLock,
                                        "Gaze Lock",
                                    )
                                    .clicked()
                                {
                                    self.eye_contact.set_mode(EyeContactMode::GazeLock);
                                }
                            });
                    });
                }

                // Upscaler
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.upscaler.enabled, "Live Upscaler");
                    ui.add(
                        egui::Slider::new(&mut self.config.effect_levels.upscale, 0.0..=1.0)
                            .text("Level"),
                    );
                });
                if self.upscaler.enabled {
                    ui.indent("up_opts", |ui| {
                        ui.add(
                            egui::Slider::new(&mut self.config.upscaler.scale_factor, 2..=4)
                                .text("Scale"),
                        );
                    });
                }

                ui.separator();
                // Preview toggle (with/without)
                ui.horizontal(|ui| {
                    if ui.button("Preview").clicked() {
                        self.config.video_preview = !self.config.video_preview;
                    }
                    ui.label(if self.config.video_preview {
                        "Showing: WITH effects"
                    } else {
                        "Showing: WITHOUT effects"
                    });
                });
                // Live frame-diff preview: WITH effects vs WITHOUT effects.
                ui.horizontal(|ui| {
                    ui.label("WITH effects");
                    if let Some(tex) = &self.preview_with {
                        ui.image((tex.id(), egui::Vec2::new(160.0, 90.0)));
                    } else {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::Vec2::new(160.0, 90.0),
                            egui::Sense::hover(),
                        );
                        ui.painter()
                            .rect_filled(rect, 4.0, egui::Color32::DARK_GRAY);
                    }
                    ui.label("WITHOUT effects");
                    if let Some(tex) = &self.preview_without {
                        ui.image((tex.id(), egui::Vec2::new(160.0, 90.0)));
                    } else {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::Vec2::new(160.0, 90.0),
                            egui::Sense::hover(),
                        );
                        ui.painter()
                            .rect_filled(rect, 4.0, egui::Color32::DARK_GRAY);
                    }
                });
                ui.label(match self.frame_diff {
                    Some(d) => format!("Frame difference: {:.2}%", d * 100.0),
                    None => "Frame difference: not available".to_string(),
                });
                // Up/down indicator from the real with/without frame brightness.
                ui.label(brightness_indicator(self.brightness_delta));

                // Single preview image that changes with the toggle.
                let selected = if self.config.video_preview {
                    self.preview_after.as_ref()
                } else {
                    self.preview_before.as_ref()
                };
                if let Some(tex) = selected {
                    ui.image((tex.id(), egui::Vec2::new(220.0, 120.0)));
                } else {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::Vec2::new(220.0, 120.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 6.0, egui::Color32::DARK_GRAY);
                }

                // Captions
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.captions.enabled, "Auto Captions");
                });
            } else {
                // ---- Audio tab ----
                ui.label("Audio Effects");

                let sources = self.audio_sources.clone();
                let source_text = self
                    .config
                    .audio_capture_device
                    .clone()
                    .unwrap_or_else(|| "System default source".to_string());
                ui.horizontal(|ui| {
                    ui.label("Microphone");
                    egui::ComboBox::from_id_salt("audio_capture_device")
                        .selected_text(source_text)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    self.config.audio_capture_device.is_none(),
                                    "System default source",
                                )
                                .clicked()
                            {
                                self.config.audio_capture_device = None;
                            }
                            if sources.is_empty() {
                                ui.label("No ALSA source listed");
                            }
                            for d in &sources {
                                let selected = self.config.audio_capture_device.as_deref()
                                    == Some(d.id.as_str());
                                if ui
                                    .selectable_label(selected, format!("{} ({})", d.name, d.id))
                                    .clicked()
                                {
                                    self.config.audio_capture_device = Some(d.id.clone());
                                }
                            }
                        });
                });

                let sinks = self.audio_sinks.clone();
                let sink_text = self
                    .config
                    .audio_output_device
                    .clone()
                    .unwrap_or_else(|| "System default sink".to_string());
                ui.horizontal(|ui| {
                    ui.label("Virtual mic");
                    egui::ComboBox::from_id_salt("audio_output_device")
                        .selected_text(sink_text)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    self.config.audio_output_device.is_none(),
                                    "System default sink",
                                )
                                .clicked()
                            {
                                self.config.audio_output_device = None;
                            }
                            if sinks.is_empty() {
                                ui.label("No ALSA sink listed");
                            }
                            for d in &sinks {
                                let selected = self.config.audio_output_device.as_deref()
                                    == Some(d.id.as_str());
                                if ui
                                    .selectable_label(selected, format!("{} ({})", d.name, d.id))
                                    .clicked()
                                {
                                    self.config.audio_output_device = Some(d.id.clone());
                                }
                            }
                        });
                    if ui.button("Rescan").clicked() {
                        self.rescan_devices();
                    }
                });
                ui.label(egui::RichText::new(&self.audio_status).small());
                ui.separator();

                // Mic denoise
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.audio.enabled, "Mic Denoise");
                    ui.add(
                        egui::Slider::new(&mut self.config.effect_levels.mic_denoise, 0.0..=1.0)
                            .text("Level"),
                    );
                });
                if self.audio.enabled {
                    ui.indent("audio_opts", |ui| {
                        ui.add(
                            egui::Slider::new(
                                &mut self.config.audio_denoise.vad_threshold,
                                0.0..=1.0,
                            )
                            .text("VAD Threshold"),
                        );
                        ui.checkbox(&mut self.config.audio_denoise.echo_cancel, "Echo Cancel");
                        ui.add(
                            egui::Slider::new(
                                &mut self.config.audio_denoise.echo_cancel_delay,
                                1..=256,
                            )
                            .text("AEC Delay (taps)"),
                        );
                    });
                }

                ui.separator();
                // Preview toggle (with/without) + waveform
                ui.horizontal(|ui| {
                    if ui.button("Preview").clicked() {
                        self.audio_preview = !self.audio_preview;
                    }
                    ui.label(if self.audio_preview {
                        "WITH denoise"
                    } else {
                        "WITHOUT denoise"
                    });
                });
                // Stacked waveforms: top = with, bottom = without
                ui.label("Waveform (with)");
                let mut with_samples = self.audio_samples.clone();
                // apply denoise-ish gain to preview
                if self.audio_preview {
                    for s in with_samples.iter_mut() {
                        *s *= 0.6;
                    }
                }
                let points_with: Vec<egui::Pos2> = with_samples
                    .iter()
                    .enumerate()
                    .map(|(i, v)| egui::Pos2::new(i as f32, *v * 50.0))
                    .collect();
                let (_r, painter) =
                    ui.allocate_painter(egui::Vec2::new(300.0, 60.0), egui::Sense::hover());
                for w in points_with.windows(2) {
                    painter.line_segment(
                        [w[0], w[1]],
                        egui::Stroke::new(1.0_f32, egui::Color32::GREEN),
                    );
                }
                ui.label("Waveform (without)");
                let points_without: Vec<egui::Pos2> = self
                    .audio_samples
                    .iter()
                    .enumerate()
                    .map(|(i, v)| egui::Pos2::new(i as f32, *v * 50.0))
                    .collect();
                let (_r, painter) =
                    ui.allocate_painter(egui::Vec2::new(300.0, 60.0), egui::Sense::hover());
                for w in points_without.windows(2) {
                    painter
                        .line_segment([w[0], w[1]], egui::Stroke::new(1.0_f32, egui::Color32::RED));
                }
                // Audio playback up/down stacked
                ui.horizontal(|ui| {
                    if ui.button("Play Up").clicked() {
                        // nudge samples up
                        for s in self.audio_samples.iter_mut() {
                            *s = (*s + 0.05).clamp(-1.0, 1.0);
                        }
                    }
                    if ui.button("Play Down").clicked() {
                        for s in self.audio_samples.iter_mut() {
                            *s = (*s - 0.05).clamp(-1.0, 1.0);
                        }
                    }
                });
            }

            ui.separator();

            // Pipeline control
            ui.label("Pipeline");
            ui.horizontal(|ui| {
                if !self.running {
                    if ui.button("Start").clicked() {
                        self.start();
                    }
                } else if ui.button("Stop").clicked() {
                    self.stop();
                }
                ui.label(&self.status);
            });

            ui.separator();

            if ui.button("Save Settings").clicked() {
                self.save_config();
            }

            ui.label(
                egui::RichText::new("Backend: Rust | UI: egui")
                    .small()
                    .weak(),
            );
        });

        // Keep a slow repaint while stopped so slider edits still redraw.
        if !self.running {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

impl Drop for StudioApp {
    fn drop(&mut self) {
        // Make sure no thread, node or device handle survives the app.
        self.teardown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "bench")]
    #[test]
    fn benchmark_verdict_threshold_logic() {
        assert_eq!(BenchmarkReport::verdict_for(0.0, 33.0), "PASS");
        assert_eq!(BenchmarkReport::verdict_for(33.0, 33.0), "PASS");
        assert_eq!(BenchmarkReport::verdict_for(33.001, 33.0), "FAIL");
    }

    #[test]
    fn video_preview_toggle_persists() {
        let cfg = studio_core::AppConfig {
            video_preview: true,
            ..Default::default()
        };
        let serialized = toml::to_string(&cfg).unwrap();
        let loaded: studio_core::AppConfig = toml::from_str(&serialized).unwrap();
        assert!(loaded.video_preview);
        // off round-trips too
        let mut cfg2 = loaded;
        cfg2.video_preview = false;
        let s2 = toml::to_string(&cfg2).unwrap();
        let loaded2: studio_core::AppConfig = toml::from_str(&s2).unwrap();
        assert!(!loaded2.video_preview);
    }

    fn frame(width: u32, height: u32, byte: u8) -> RawFrame {
        RawFrame {
            data: vec![byte; (width * height * 3) as usize],
            resolution: Resolution::new(width, height),
            format: studio_core::PixelFormat::Rgb24,
            timestamp_ms: 0,
        }
    }

    fn indicator_for(input: &RawFrame, output: &RawFrame) -> String {
        brightness_indicator(brightness_delta_from_frames(Some(input), Some(output)))
    }

    #[test]
    fn brightness_indicator_black_to_white_is_up() {
        let black = frame(4, 4, 0);
        let white = frame(4, 4, 255);
        assert_eq!(
            indicator_for(&black, &white),
            "▲ brighter with effects (+100.0%)"
        );
        assert!(indicator_for(&black, &white).starts_with('▲'));
    }

    #[test]
    fn brightness_indicator_white_to_black_is_down() {
        let black = frame(4, 4, 0);
        let white = frame(4, 4, 255);
        assert_eq!(
            indicator_for(&white, &black),
            "▼ darker with effects (-100.0%)"
        );
        assert!(indicator_for(&white, &black).starts_with('▼'));
    }

    #[test]
    fn brightness_indicator_reports_the_measured_percentage() {
        // Mid grey against black is a 50% rise.
        let black = frame(8, 8, 0);
        let grey = frame(8, 8, 128);
        assert_eq!(
            indicator_for(&black, &grey),
            "▲ brighter with effects (+50.2%)"
        );
    }

    #[test]
    fn brightness_indicator_equal_mean_is_same() {
        // Identical frames.
        let a = frame(4, 4, 90);
        assert_eq!(
            indicator_for(&a, &a.clone()),
            "= same brightness with effects"
        );

        // Different pixels, same mean: the indicator follows the mean.
        let mut left = frame(2, 1, 0);
        left.data = vec![0, 0, 0, 255, 255, 255];
        let mut right = frame(2, 1, 0);
        right.data = vec![255, 255, 255, 0, 0, 0];
        assert_eq!(
            indicator_for(&left, &right),
            "= same brightness with effects"
        );
    }

    #[test]
    fn brightness_indicator_ignores_a_delta_below_the_threshold() {
        assert_eq!(
            brightness_indicator(Some(BRIGHTNESS_EPSILON / 2.0)),
            "= same brightness with effects"
        );
        assert_eq!(
            brightness_indicator(Some(-BRIGHTNESS_EPSILON / 2.0)),
            "= same brightness with effects"
        );
    }

    #[test]
    fn brightness_indicator_empty_frame_is_no_frame() {
        let empty = frame(0, 0, 0);
        let white = frame(4, 4, 255);
        assert!(empty.data.is_empty());
        assert_eq!(indicator_for(&empty, &white), "— no frame yet");
        assert_eq!(indicator_for(&white, &empty), "— no frame yet");
        assert_eq!(indicator_for(&empty, &empty), "— no frame yet");
        assert_eq!(brightness_indicator(None), "— no frame yet");
    }

    #[test]
    fn brightness_indicator_does_not_read_the_preview_toggle() {
        // The function has no toggle input, so the same frames always give the
        // same text, whatever the preview shows.
        let black = frame(4, 4, 0);
        let white = frame(4, 4, 255);
        let first = indicator_for(&black, &white);
        let second = indicator_for(&black, &white);
        assert_eq!(first, second);
        assert!(first.starts_with('▲'));
    }

    #[test]
    fn frame_interval_for_30_fps_is_about_33_ms() {
        assert_eq!(frame_interval(30.0).as_micros(), 33_333);
        assert!(frame_interval(0.0) >= Duration::from_millis(1));
    }

    #[test]
    fn frame_pacer_honors_the_interval() {
        let start = Instant::now();
        let mut pacer = FramePacer::new(Duration::from_millis(33));
        // First frame is always due.
        assert!(pacer.due(start));
        // Inside the interval nothing is due.
        assert!(!pacer.due(start + Duration::from_millis(10)));
        assert!(!pacer.due(start + Duration::from_millis(32)));
        // Once the interval passes the next frame is due.
        assert!(pacer.due(start + Duration::from_millis(33)));
        // The wait hint is at least 1 ms.
        assert!(pacer.wait_hint(Instant::now()) >= Duration::from_millis(1));
    }

    #[test]
    fn frame_pacer_reset_restarts_the_clock() {
        let start = Instant::now();
        let mut pacer = FramePacer::new(Duration::from_millis(33));
        assert!(pacer.due(start));
        pacer.reset();
        // After reset the next frame is due again immediately.
        assert!(pacer.due(start + Duration::from_millis(1)));
    }

    #[test]
    fn teardown_is_idempotent() {
        let mut app = StudioApp::new(AppConfig::default());
        app.teardown();
        assert!(!app.running);
        assert!(app.runner.is_none());
        assert!(app.audio_worker.is_none());
        // A second call must not panic or change state.
        app.teardown();
        assert!(!app.running);
        assert!(app.runner.is_none());
        assert!(app.audio_worker.is_none());
    }

    #[test]
    fn stop_and_restart_does_not_panic() {
        let mut app = StudioApp::new(AppConfig::default());
        app.stop();
        assert!(!app.running);
        // Calling stop again is safe (restartable worker lifecycle).
        app.stop();
        assert!(!app.running);
    }

    #[cfg(feature = "bench")]
    #[test]
    fn benchmark_runs_profiling_path() {
        let report = run_benchmark_with(2, Resolution::new(8, 8));
        assert_eq!(report.cycles, 2);
        assert_eq!(report.frames_written, 2);
        assert!(report.avg_latency_ms >= 0.0);
        assert!(report.avg_capture_ms >= 0.0);
        assert!(report.avg_process_ms >= 0.0);
        assert!(report.avg_output_ms >= 0.0);
        assert_eq!(
            report.verdict,
            BenchmarkReport::verdict_for(report.avg_latency_ms, report.budget_ms)
        );
    }
}
