use eframe::egui;
use studio_audio::AudioDenoiseBackend;
use studio_captions::CaptionsBackend;
use studio_capture::{create_capture, PipelineRunner, V4l2LoopbackOutput};
use studio_core::{
    AppConfig, DevicePreference, EyeContactMode, Pipeline, PipelineStage, Resolution,
};
use studio_eyecontact::EyeContactBackend;
use studio_framing::FramingBackend;
use studio_segmentation::SegmentationBackend;
use studio_upscaler::UpscalerBackend;
use tracing::info;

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

impl BenchmarkReport {
    fn verdict_for(avg_ms: f64, budget_ms: f64) -> &'static str {
        if avg_ms <= budget_ms {
            "PASS"
        } else {
            "FAIL"
        }
    }
}

fn run_benchmark() {
    let report = run_benchmark_with(50, Resolution::new(320, 240));
    print_benchmark_report(&report);
}

fn run_benchmark_with(cycles: usize, resolution: Resolution) -> BenchmarkReport {
    use std::time::Instant;
    use studio_capture::{MockCapture, MockOutput};
    use studio_core::{AudioBackend, CaptureBackend, OutputBackend, Pipeline, PipelineStage};

    println!("=== Studio Effects Benchmark ===");
    println!("Hardware: {}", hardware_summary());
    println!(
        "Backends: segmentation, framing, eye-contact, upscaler, audio-denoise, captions, ocr"
    );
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
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench" || a == "bench") {
        run_benchmark();
        return Ok(());
    }
    info!("Starting Studio Effects");

    let config = AppConfig::default();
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
    video_preview: bool,
    audio_preview: bool,
    audio_samples: Vec<f32>,
    status: String,
    frames_processed: u64,
    runner: Option<PipelineRunner>,
}

impl StudioApp {
    fn new(config: AppConfig) -> Self {
        Self {
            config,
            segmentation: SegmentationBackend::default(),
            framing: FramingBackend::default(),
            eye_contact: EyeContactBackend::default(),
            upscaler: UpscalerBackend::default(),
            audio: AudioDenoiseBackend::default(),
            captions: CaptionsBackend::default(),
            running: false,
            active_tab: 0,
            video_preview: false,
            audio_preview: false,
            audio_samples: vec![0.0; 256],
            status: "Stopped".to_string(),
            frames_processed: 0,
            runner: None,
        }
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

    fn sync_pipeline_levels(&mut self) {
        if let Some(runner) = &mut self.runner {
            let pipeline = runner.pipeline_mut();
            // Stage order: segmentation, framing, eyecontact, upscaler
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
            // Sync audio/captions/ocr levels from UI controls each frame.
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

    fn start(&mut self) {
        if self.running {
            return;
        }
        let resolution = studio_core::Resolution::new(1280, 720);
        let pipeline = self.build_pipeline();
        let capture = create_capture(true);
        let output: Box<dyn studio_core::OutputBackend> = Box::new(V4l2LoopbackOutput::default());
        let mut runner = PipelineRunner::new(capture, pipeline, output);
        runner.set_audio(Box::new(AudioDenoiseBackend::default()));
        runner.set_captions(Box::new(CaptionsBackend::default()));
        match runner.init(resolution) {
            Ok(()) => {
                self.sync_pipeline_levels_with(&mut runner);
                runner.set_running(true);
                self.runner = Some(runner);
                self.running = true;
                self.status = "Running".to_string();
                self.frames_processed = 0;
            }
            Err(e) => {
                self.status = format!("Start failed: {}", e);
            }
        }
    }

    fn sync_pipeline_levels_with(&self, runner: &mut PipelineRunner) {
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

    fn stop(&mut self) {
        if let Some(runner) = &mut self.runner {
            runner.release();
        }
        self.runner = None;
        self.running = false;
        self.status = "Stopped".to_string();
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Drive the pipeline one frame per UI tick while running.
        if self.running {
            self.sync_pipeline_levels();
            if let Some(runner) = &mut self.runner {
                match runner.step() {
                    Ok(()) => {
                        self.frames_processed += 1;
                        self.status = format!("Running ({} frames)", self.frames_processed);
                    }
                    Err(e) => {
                        self.status = format!("Error: {}", e);
                        self.stop();
                    }
                }
            }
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
                        self.video_preview = !self.video_preview;
                    }
                    ui.label(if self.video_preview {
                        "Showing: WITH effects"
                    } else {
                        "Showing: WITHOUT effects"
                    });
                });
                // Up/down indicator
                ui.label(if self.video_preview {
                    "▲ effects ON"
                } else {
                    "▼ effects OFF"
                });

                // Captions
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.captions.enabled, "Auto Captions");
                });
            } else {
                // ---- Audio tab ----
                ui.label("Audio Effects");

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

        // Request repaint while running to keep driving frames.
        if self.running {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmark_verdict_threshold_logic() {
        assert_eq!(BenchmarkReport::verdict_for(0.0, 33.0), "PASS");
        assert_eq!(BenchmarkReport::verdict_for(33.0, 33.0), "PASS");
        assert_eq!(BenchmarkReport::verdict_for(33.001, 33.0), "FAIL");
    }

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
