use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use studio_ui::diagnostics::build_issue_report_zip;
use studio_ui::state::{AppRoute, DenoiseMode, Message, StudioState, UpscaleMode};
use studio_ui::tray::render_tray_icon;
use studio_ui::{
    specs_for_class, AppConfig, BackendPressure, ComputeBackend, HardwareClass, MockBackend,
    RealStudioBackend, StudioBackend,
};

#[test]
fn first_run_starts_on_benchmark_and_persists_completion() {
    let cfg = AppConfig::default();
    assert!(!cfg.benchmark_completed);

    let (mut state, _) = StudioState::new(cfg, None);
    assert_eq!(state.route, AppRoute::Benchmark);

    let mut mock = MockBackend::default();
    let summary = mock.check_models();
    assert!(summary.has_missing());
    assert!(summary.missing_size_mb > 0);

    let downloaded = mock.download_missing_models().unwrap();
    assert!(!downloaded.has_missing());
    assert_eq!(downloaded.missing_size_mb, 0);

    let caps = mock.probe_backends();
    let backend = Arc::new(Mutex::new(mock));

    let _ = state.update(Message::ModelsChecked(downloaded), backend.clone());
    assert!(!state.model_status.has_missing());

    let _ = state.update(Message::BenchmarkFinished(caps), backend);
    assert!(state.config.benchmark_completed);
    assert_eq!(state.route, AppRoute::Main);
    assert_eq!(state.settings.video_device.backend, ComputeBackend::Npu);
    assert_eq!(state.settings.audio_device.backend, ComputeBackend::Npu);
}

#[test]
fn subsequent_runs_skip_benchmark() {
    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;

    let (state, _) = StudioState::new(cfg, None);
    assert_eq!(state.route, AppRoute::Main);
}

#[test]
fn tray_status_reflects_active_services_and_fades_when_idle() {
    let (mut state, _) = StudioState::new(AppConfig::default(), None);
    let (active, _) = state.active_status_summary();
    assert!(!active);

    let faded_icon = render_tray_icon(false);
    let active_icon = render_tray_icon(true);
    assert_ne!(faded_icon.data, active_icon.data);

    let backend = Arc::new(Mutex::new(MockBackend::default()));
    let _ = state.update(Message::ToggleAutoFraming(true), backend);
    let (now_active, summary) = state.active_status_summary();
    assert!(now_active);
    assert!(summary.contains("Webcam"));
}

#[test]
fn master_toggle_controls_active_status_and_tray() {
    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    cfg.webcam.auto_framing = true;
    assert!(cfg.master_enabled);

    let (mut state, _) = StudioState::new(cfg, None);
    let (active, _) = state.active_status_summary();
    assert!(active);

    let backend = Arc::new(Mutex::new(MockBackend::default()));
    let _ = state.update(Message::ToggleMaster(false), backend.clone());
    assert!(!state.config.master_enabled);
    assert!(!state.config.has_any_active_effect());

    let (active_after_disable, summary) = state.active_status_summary();
    assert!(!active_after_disable);
    assert!(summary.contains("Disabled"));

    let _ = state.update(Message::ToggleMaster(true), backend);
    assert!(state.config.master_enabled);
    assert!(state.config.has_any_active_effect());
}

#[test]
fn single_backend_probe_returns_requested_backend() {
    let mut mock = MockBackend::default();
    for kind in ComputeBackend::ALL {
        let cap = mock.probe_single_backend(kind);
        assert_eq!(cap.backend, kind);
        assert!(cap.available);
        assert!(!cap.devices.is_empty());
    }
}

#[test]
fn all_seven_hardware_classes_have_six_labeled_models() {
    assert_eq!(HardwareClass::ALL.len(), 7);
    for class in HardwareClass::ALL {
        let specs = specs_for_class(class);
        assert_eq!(specs.len(), 6, "expected 6 models for {}", class.label());
        for spec in specs {
            assert!(!spec.feature.is_empty());
            assert!(!spec.model_name.is_empty());
            assert!(!spec.runtime.is_empty());
            assert!(!spec.target_perf.is_empty());
        }
    }
}

#[test]
fn hardware_class_selection_updates_settings_and_config() {
    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    let (mut state, _) = StudioState::new(cfg, None);
    let backend = Arc::new(Mutex::new(MockBackend::default()));

    let _ = state.update(
        Message::SelectHardwareClass(HardwareClass::DesktopWithDgpuNpu),
        backend,
    );
    assert_eq!(
        state.settings.hardware_class,
        HardwareClass::DesktopWithDgpuNpu
    );
    assert_eq!(
        state.config.hardware_class,
        HardwareClass::DesktopWithDgpuNpu
    );
}

#[test]
fn real_backend_probes_cpu_and_polls_pressure() {
    let mut backend = RealStudioBackend::new(HardwareClass::Laptop);
    let cpu = backend.probe_single_backend(ComputeBackend::Cpu);
    assert!(cpu.available);
    assert!(cpu.score > 0);

    let pressure = backend.poll_pressure();
    assert!(pressure.memory_swap_percent >= 0.0);
    let models = backend.check_models();
    assert_eq!(models.models.len(), 6);
}

#[test]
fn system_boundary_suspends_after_three_seconds_and_greys_tray() {
    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    cfg.webcam.auto_framing = true;

    let (mut state, _) = StudioState::new(cfg, None);
    let t0 = Instant::now();
    let high_pressure = BackendPressure {
        cpu_percent: 95.0,
        gpu_percent: 20.0,
        npu_percent: 10.0,
        memory_swap_percent: 50.0,
        memory_mb: 120.0,
        video_delay_ms: 15.0,
        audio_delay_ms: 7.0,
    };

    assert!(!state.evaluate_resource_boundaries(high_pressure, t0));
    assert!(!state.settings.suspended);

    assert!(!state.evaluate_resource_boundaries(high_pressure, t0 + Duration::from_secs(2)));
    assert!(!state.settings.suspended);

    assert!(state.evaluate_resource_boundaries(high_pressure, t0 + Duration::from_secs(4)));
    assert!(state.settings.suspended);

    let (tray_active, summary) = state.active_status_summary();
    assert!(!tray_active);
    assert!(summary.contains("Suspended"));
}

#[test]
fn denoise_zero_strength_still_allows_record_and_playback() {
    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    let (mut state, _) = StudioState::new(cfg, None);
    let backend = Arc::new(Mutex::new(MockBackend::default()));

    let _ = state.update(Message::SetDenoiseMode(DenoiseMode::Custom), backend.clone());
    let _ = state.update(Message::SetDenoiseStrength(0.0), backend.clone());
    assert_eq!(state.config.audio_input.effective_strength(), 0.0);

    let _ = state.update(Message::ToggleRecord, backend.clone());
    assert!(state.config.audio_input.is_recording);

    let _ = state.update(Message::ToggleRecord, backend.clone());
    assert!(!state.config.audio_input.is_recording);
    assert!(state.config.audio_input.has_recording);

    let _ = state.update(Message::PlaybackRecorded, backend);
    assert!(state.config.audio_input.is_playing);
}

#[test]
fn upscale_custom_slider_strength_mapping() {
    assert_eq!(UpscaleMode::None.effective_strength(0.9), 0.0);
    assert_eq!(UpscaleMode::Low.effective_strength(0.9), 0.25);
    assert_eq!(UpscaleMode::Medium.effective_strength(0.9), 0.55);
    assert_eq!(UpscaleMode::High.effective_strength(0.9), 0.85);
    assert_eq!(UpscaleMode::Custom.effective_strength(0.42), 0.42);
}

#[test]
fn issue_report_zip_is_created() {
    let cfg = AppConfig::default();
    let logs = vec!["[1] test log entry".to_string()];
    let zip_path = build_issue_report_zip(&cfg, &logs).expect("zip creation should succeed");
    assert!(zip_path.exists());
    let _ = std::fs::remove_file(zip_path);
}

#[test]
fn studio_hardware_routing_updates_settings_and_endpoints() {
    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    let (mut state, _) = StudioState::new(cfg, None);
    let backend = Arc::new(Mutex::new(MockBackend::default()));

    let _ = state.update(Message::SelectInputCamera("/dev/video0".to_string()), backend.clone());
    let _ = state.update(Message::SelectStudioCamera("Studio Camera (v4l2loopback)".to_string()), backend.clone());
    let _ = state.update(Message::SelectInputMic("default".to_string()), backend.clone());
    let _ = state.update(Message::SelectStudioMic("Studio Mic (CleanMic)".to_string()), backend);

    assert_eq!(state.settings.input_camera, "/dev/video0");
    assert_eq!(state.settings.studio_camera, "Studio Camera (v4l2loopback)");
    assert_eq!(state.settings.input_mic, "default");
    assert_eq!(state.settings.studio_mic, "Studio Mic (CleanMic)");
}

#[test]
fn live_preview_toggle_updates_state() {
    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    let (mut state, _) = StudioState::new(cfg, None);
    let backend = Arc::new(Mutex::new(MockBackend::default()));

    assert!(state.preview_enabled);
    let _ = state.update(Message::ToggleLivePreview, backend.clone());
    assert!(!state.preview_enabled);
    assert!(state.preview_handle.is_none());

    let _ = state.update(Message::ToggleLivePreview, backend);
    assert!(state.preview_enabled);
}

#[test]
fn real_backend_resolution_baseline_never_goes_below_camera_output() {
    let mut backend = RealStudioBackend::new(HardwareClass::Laptop);
    let cpu = backend.probe_single_backend(ComputeBackend::Cpu);
    assert!(!cpu.supported_resolutions_p.is_empty());
    let baseline = cpu.supported_resolutions_p[0];
    for &p in &cpu.supported_resolutions_p {
        assert!(p >= baseline, "resolution {p}p fell below baseline {baseline}p");
    }
}
