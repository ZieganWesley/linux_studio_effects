use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use studio_ui::diagnostics::build_issue_report_zip;
use studio_ui::state::{AppRoute, DenoiseMode, Message, StudioState, UpscaleLevel};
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
    assert_eq!(UpscaleLevel::Native.scale_factor(), 0);
    assert_eq!(UpscaleLevel::Scale1x.target_p(720), 720);
    assert_eq!(UpscaleLevel::Scale2x.target_p(720), 1080);
    assert_eq!(UpscaleLevel::Scale4x.target_p(720), 1440);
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
fn live_preview_starts_paused_toggles_independently_and_pauses_on_tab_switch() {
    use studio_ui::state::MainTab;

    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    let (mut state, _) = StudioState::new(cfg, None);
    let backend = Arc::new(Mutex::new(MockBackend::default()));

    // Both previews default to paused
    assert!(!state.video_preview_enabled);
    assert!(!state.audio_preview_enabled);

    // Starting video preview does NOT start audio preview
    let _ = state.update(Message::ToggleVideoPreview, backend.clone());
    assert!(state.video_preview_enabled);
    assert!(!state.audio_preview_enabled);

    // Switching to Audio tab pauses video preview
    let _ = state.update(Message::SelectMainTab(MainTab::Audio), backend.clone());
    assert!(!state.video_preview_enabled);
    assert!(!state.audio_preview_enabled);

    // Starting audio preview does NOT start video preview
    let _ = state.update(Message::ToggleAudioPreview, backend.clone());
    assert!(state.audio_preview_enabled);
    assert!(!state.video_preview_enabled);

    // Switching to Settings tab pauses audio preview
    let _ = state.update(Message::SelectMainTab(MainTab::Settings), backend);
    assert!(!state.audio_preview_enabled);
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

#[test]
fn software_anc_attenuates_low_frequency_hum_on_any_backend() {
    use studio_audio::AudioDenoiseBackend;
    use studio_core::{AudioBackend, AudioDenoiseConfig};

    let mut cfg = AudioDenoiseConfig::default();
    cfg.enabled = false;
    cfg.anc_enabled = true;
    cfg.anc_strength = 1.0;

    let mut backend = AudioDenoiseBackend::new(cfg);
    backend.init().unwrap();

    let mut samples: Vec<f32> = (0..960)
        .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 60.0 * (i as f32) / 48_000.0).sin())
        .collect();
    let rms_before: f32 = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    backend.process_audio(&mut samples).unwrap();
    let rms_after: f32 = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    assert!(rms_after < rms_before * 0.5, "ANC should attenuate 60 Hz hum");
}

#[test]
fn anc_toggle_updates_audio_input_state() {
    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    let (mut state, _) = StudioState::new(cfg, None);
    let backend = Arc::new(Mutex::new(MockBackend::default()));

    assert!(!state.config.audio_input.anc_enabled);
    let _ = state.update(Message::ToggleAnc(true), backend.clone());
    assert!(state.config.audio_input.anc_enabled);
    let _ = state.update(Message::SetAncStrength(0.85), backend);
    assert!((state.config.audio_input.anc_strength - 0.85).abs() < 1e-5);
}

#[test]
fn subtab_switch_pauses_active_preview_and_anc_marks_audio_active() {
    use studio_ui::state::{AudioSubTab, VideoSubTab};

    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    cfg.audio_input.denoise_mode = DenoiseMode::Custom;
    cfg.audio_input.custom_strength = 0.0;
    let (mut state, _) = StudioState::new(cfg, None);
    let backend = Arc::new(Mutex::new(MockBackend::default()));

    assert!(!state.config.audio_input.is_active());
    let _ = state.update(Message::ToggleAnc(true), backend.clone());
    assert!(state.config.audio_input.is_active());

    let _ = state.update(Message::ToggleVideoPreview, backend.clone());
    assert!(state.video_preview_enabled);
    let _ = state.update(Message::SelectVideoSubTab(VideoSubTab::Captions), backend.clone());
    assert!(!state.video_preview_enabled);

    let _ = state.update(Message::ToggleAudioPreview, backend.clone());
    assert!(state.audio_preview_enabled);
    let _ = state.update(Message::SelectAudioSubTab(AudioSubTab::Output), backend);
    assert!(!state.audio_preview_enabled);
}

#[test]
fn multi_gpu_device_selection_updates_video_and_audio_backends() {
    use studio_ui::BackendDevice;

    let mut cfg = AppConfig::default();
    cfg.benchmark_completed = true;
    let (mut state, _) = StudioState::new(cfg, None);
    let backend = Arc::new(Mutex::new(MockBackend::default()));

    let gpu2 = BackendDevice {
        id: "gpu:1".to_string(),
        backend: ComputeBackend::Gpu,
        name: "Discrete GPU (card2)".to_string(),
    };
    let _ = state.update(Message::SelectVideoDevice(gpu2.clone()), backend.clone());
    let _ = state.update(Message::SelectAudioDevice(gpu2.clone()), backend);

    assert_eq!(state.settings.video_device.id, "gpu:1");
    assert_eq!(state.settings.audio_device.id, "gpu:1");
}

#[test]
fn real_backend_waveform_is_flat_when_audio_preview_paused() {
    let mut backend = RealStudioBackend::new(HardwareClass::Laptop);
    let samples = backend.poll_waveform();
    assert_eq!(samples.len(), 48);
    assert!(samples.iter().all(|s| s.raw_amplitude == 0.0 && s.denoised_amplitude == 0.0));
}

#[test]
fn tpu_backend_probing_and_selection() {
    assert!(ComputeBackend::ALL.contains(&ComputeBackend::Tpu));
    assert_eq!(ComputeBackend::Tpu.label(), "TPU");

    let mut mock = MockBackend::default();
    let tpu_cap = mock.probe_single_backend(ComputeBackend::Tpu);
    assert_eq!(tpu_cap.backend, ComputeBackend::Tpu);
    assert!(tpu_cap.available);
    assert!(tpu_cap.score > 0);
    assert!(!tpu_cap.devices.is_empty());

    let pressure = mock.poll_pressure();
    assert!(pressure.tpu_percent >= 0.0 && pressure.tpu_percent <= 100.0);

    let mut real = RealStudioBackend::new(HardwareClass::Laptop);
    let real_tpu = real.probe_single_backend(ComputeBackend::Tpu);
    assert_eq!(real_tpu.backend, ComputeBackend::Tpu);
    assert!(!real_tpu.supported_resolutions_p.is_empty());
}

#[test]
fn desktop_entry_and_dark_light_icon_installation() {
    let tmp = std::env::temp_dir().join("studio_effects_icon_test");
    let _ = std::fs::remove_dir_all(&tmp);
    AppConfig::install_desktop_entry_and_icons_in(&tmp, "/usr/bin/studio-effects")
        .expect("install desktop entry and icons");

    let desktop = std::fs::read_to_string(tmp.join("applications/studio-effects-ui.desktop"))
        .expect("read desktop file");
    assert!(desktop.contains("Icon=studio-effects-ui"));
    assert!(desktop.contains("StartupWMClass=studio-effects-ui"));
    assert!(desktop.contains("Exec=/usr/bin/studio-effects"));

    let scalable = std::fs::read_to_string(tmp.join("icons/hicolor/scalable/apps/studio-effects-ui.svg"))
        .expect("read scalable svg");
    let symbolic = std::fs::read_to_string(tmp.join("icons/hicolor/symbolic/apps/studio-effects-ui-symbolic.svg"))
        .expect("read symbolic svg");
    assert!(scalable.contains("currentColor"));
    assert!(symbolic.contains("currentColor"));

    let dark_rgba = studio_ui::tray::render_app_icon_rgba(64, true);
    let light_rgba = studio_ui::tray::render_app_icon_rgba(64, false);
    assert_eq!(dark_rgba.len(), 64 * 64 * 4);
    assert_eq!(light_rgba.len(), 64 * 64 * 4);
    assert_ne!(dark_rgba, light_rgba);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn hardware_privacy_state_tracks_camera_and_mic_without_toast() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        studio_ui::diagnostics::sync_hardware_privacy_indicator(true, false).await;
        assert_eq!(studio_ui::diagnostics::current_hardware_privacy_state(), (true, false));

        studio_ui::diagnostics::sync_hardware_privacy_indicator(true, true).await;
        assert_eq!(studio_ui::diagnostics::current_hardware_privacy_state(), (true, true));

        studio_ui::diagnostics::sync_hardware_privacy_indicator(false, false).await;
        assert_eq!(studio_ui::diagnostics::current_hardware_privacy_state(), (false, false));
    });
}
