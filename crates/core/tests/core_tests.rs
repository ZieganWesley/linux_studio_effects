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

// ---- mean_frame_diff -------------------------------------------------------

fn rgb_frame(width: u32, height: u32, byte: u8) -> RawFrame {
    RawFrame {
        data: vec![byte; (width * height * 3) as usize],
        resolution: Resolution::new(width, height),
        format: PixelFormat::Rgb24,
        timestamp_ms: 0,
    }
}

#[test]
fn test_frame_diff_identical_frames_is_zero() {
    let a = RawFrame {
        data: (0..48u8).collect(),
        resolution: Resolution::new(4, 4),
        format: PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let b = a.clone();
    assert_eq!(mean_frame_diff(&a, &b), Some(0.0));
}

#[test]
fn test_frame_diff_controlled_delta_is_twenty_percent() {
    // Every channel moves by 51 of 255 = 20%.
    let a = rgb_frame(2, 2, 0);
    let b = rgb_frame(2, 2, 51);
    let diff = mean_frame_diff(&a, &b).unwrap();
    assert!((diff - 0.2).abs() < 1e-6, "diff = {diff}");
}

#[test]
fn test_frame_diff_black_against_white_is_one() {
    let black = rgb_frame(4, 4, 0);
    let white = rgb_frame(4, 4, 255);
    assert_eq!(mean_frame_diff(&black, &white), Some(1.0));
    assert_eq!(mean_frame_diff(&white, &black), Some(1.0));
}

#[test]
fn test_frame_diff_rejects_mismatched_data_length() {
    let a = rgb_frame(2, 2, 0);
    let mut b = rgb_frame(2, 2, 0);
    b.data.pop();
    assert_eq!(mean_frame_diff(&a, &b), None);
}

#[test]
fn test_frame_diff_rejects_mismatched_resolution() {
    let a = rgb_frame(2, 2, 0);
    let b = rgb_frame(4, 1, 0);
    assert_eq!(a.data.len(), b.data.len());
    assert_eq!(mean_frame_diff(&a, &b), None);
}

#[test]
fn test_frame_diff_rejects_mismatched_pixel_format() {
    let a = rgb_frame(2, 2, 0);
    let mut b = rgb_frame(2, 2, 0);
    b.format = PixelFormat::Rgba32;
    assert_eq!(mean_frame_diff(&a, &b), None);
}

#[test]
fn test_frame_diff_rejects_empty_frames() {
    let a = RawFrame {
        data: Vec::new(),
        resolution: Resolution::new(0, 0),
        format: PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let b = a.clone();
    assert_eq!(mean_frame_diff(&a, &b), None);
}
