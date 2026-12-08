use studio_core::*;

#[test]
fn test_resolution_pixels() {
    let r = Resolution::new(1920, 1080);
    assert_eq!(r.pixels(), 1920 * 1080);
}

#[test]
fn test_effect_levels_default() {
    let levels = EffectLevels::default();
    assert_eq!(levels.portrait_blur, 1.0);
    assert_eq!(levels.auto_frame, 0.8);
}

#[test]
fn test_app_config_default() {
    let config = AppConfig::default();
    assert_eq!(config.device, DevicePreference::Auto);
    assert!(config.effect_levels.portrait_blur > 0.0);
}

#[test]
fn test_pipeline_empty() {
    let pipeline = Pipeline::default();
    assert_eq!(pipeline.stage_count(), 0);
}

#[test]
fn test_raw_frame_size() {
    let frame = RawFrame {
        data: vec![0u8; 1280 * 720 * 3],
        resolution: Resolution::new(1280, 720),
        format: PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert_eq!(frame.data.len(), 1280 * 720 * 3);
}

#[test]
fn test_auto_frame_config_default() {
    let cfg = AutoFrameConfig::default();
    assert!(cfg.enabled);
    assert!(cfg.max_zoom > cfg.min_zoom);
}

#[test]
fn test_upscaler_config_default() {
    let cfg = UpscalerConfig::default();
    assert!(cfg.enabled);
    assert_eq!(cfg.scale_factor, 2);
}

#[test]
fn test_audio_denoise_config_default() {
    let cfg = AudioDenoiseConfig::default();
    assert!(cfg.enabled);
    assert!(cfg.echo_cancel);
}

#[test]
fn test_caption_config_default() {
    let cfg = CaptionConfig::default();
    assert!(!cfg.enabled);
    assert_eq!(cfg.language, "en");
}

#[test]
fn test_ocr_config_default() {
    let cfg = OcrConfig::default();
    assert!(!cfg.enabled);
}

#[test]
fn test_eye_contact_mode_default() {
    assert_eq!(EyeContactMode::default(), EyeContactMode::Off);
}

#[test]
fn test_quality_controller_adapt() {
    let mut qc = QualityController::default();
    for _ in 0..5 {
        qc.record(50.0);
    }
    assert!(qc.should_drop_frame());
    let before = qc.recommended_scale();
    qc.adjust();
    assert!(qc.recommended_scale() <= before);
    assert!(qc.drop_count > 0);
}

#[test]
fn test_config_profiles() {
    let mut cfg = AppConfig::default();
    cfg.effect_levels.portrait_blur = 0.42;
    cfg.save_profile("test_profile_xyz").unwrap();
    assert!(AppConfig::list_profiles().contains(&"test_profile_xyz".to_string()));
    let loaded = AppConfig::load_profile("test_profile_xyz").unwrap();
    assert!((loaded.effect_levels.portrait_blur - 0.42).abs() < 1e-6);
    // cleanup
    let _ = std::fs::remove_file(format!(
        "{}/test_profile_xyz.toml",
        AppConfig::profiles_dir()
    ));
}

#[test]
fn test_crash_dump_write() {
    let path = write_crash_dump("test crash").unwrap();
    assert!(std::path::Path::new(&path).exists());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn test_export_diagnostics() {
    let dest = "/tmp/diag_test.txt";
    export_diagnostics(dest).unwrap();
    assert!(std::path::Path::new(dest).exists());
    let _ = std::fs::remove_file(dest);
}

#[test]
fn test_i18n_translator() {
    let tr = Translator::default();
    assert_eq!(tr.t("app.title"), "Studio Effects");
    assert_eq!(tr.t("btn.start"), "Start");
    assert_eq!(Locale::from_code("es"), Locale::Es);
    assert_eq!(Locale::Es.code(), "es");
}
