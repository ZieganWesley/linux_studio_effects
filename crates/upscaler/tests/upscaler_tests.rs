use studio_core::{EffectBackend, RawFrame, Resolution, UpscalerConfig, UpscalerModel};
use studio_upscaler::UpscalerBackend;

#[test]
fn test_upscaler_name() {
    let b = UpscalerBackend::default();
    assert_eq!(b.name(), "upscaler");
}

#[test]
fn test_upscaler_toggle() {
    let mut b = UpscalerBackend::default();
    assert!(b.is_enabled());
    b.set_enabled(false);
    assert!(!b.is_enabled());
}

#[test]
fn test_upscaler_level_clamp() {
    let mut b = UpscalerBackend::default();
    b.set_level(1.5);
    let mut frame = RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.process(&mut frame).is_ok());
}

#[test]
fn test_upscaler_init() {
    let mut b = UpscalerBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_upscaler_config() {
    let b = UpscalerBackend::default();
    assert!(b.config().enabled);
    assert_eq!(b.config().scale_factor, 2);
}

#[test]
fn test_upscaler_disabled_process() {
    let mut b = UpscalerBackend::default();
    b.set_enabled(false);
    let mut frame = RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.process(&mut frame).is_ok());
}

#[test]
fn test_upscaler_custom_config() {
    let cfg = UpscalerConfig {
        enabled: false,
        scale_factor: 4,
        model: UpscalerModel::Fsrcnn,
        use_gpu: false,
    };
    let b = UpscalerBackend::new(cfg);
    assert!(!b.is_enabled());
    assert_eq!(b.config().scale_factor, 4);
}

#[test]
fn test_upscale_doubles_resolution() {
    let mut b = UpscalerBackend::default();
    let mut data = vec![0u8; 4 * 4 * 3];
    for (i, slot) in data.iter_mut().enumerate() {
        *slot = (i % 251) as u8;
    }
    let frame = RawFrame {
        data,
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 5,
    };
    let out = b.upscale(&frame);
    assert_eq!(out.resolution, Resolution::new(8, 8));
    assert_eq!(out.data.len(), 8 * 8 * 3);
    assert_eq!(b.last_input(), Some((4, 4)));
    assert_eq!(b.last_output(), Some((8, 8)));
    assert_eq!(out.timestamp_ms, 5);
}

#[test]
fn test_upscale_scale_factor_4() {
    let cfg = UpscalerConfig {
        enabled: true,
        scale_factor: 4,
        model: UpscalerModel::Fsrcnn,
        use_gpu: false,
    };
    let mut b = UpscalerBackend::new(cfg);
    let frame = RawFrame {
        data: vec![100u8; 2 * 3 * 3],
        resolution: Resolution::new(2, 3),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let out = b.upscale(&frame);
    assert_eq!(out.resolution, Resolution::new(8, 12));
}

#[test]
fn test_upscale_preserves_corners() {
    // Top-left pixel of source should map to top-left of output.
    let mut b = UpscalerBackend::default();
    b.set_level(0.0); // no sharpening
    let mut data = vec![0u8; 2 * 2 * 3];
    data[0] = 200; // (0,0) R
    let frame = RawFrame {
        data,
        resolution: Resolution::new(2, 2),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let out = b.upscale(&frame);
    assert_eq!(out.data[0], 200);
}

#[test]
fn test_upscale_empty_frame() {
    let mut b = UpscalerBackend::default();
    let frame = RawFrame {
        data: vec![],
        resolution: Resolution::new(0, 0),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let out = b.upscale(&frame);
    assert_eq!(out.resolution, Resolution::new(0, 0));
}

#[test]
fn test_upscale_scale_1_identity() {
    let cfg = UpscalerConfig {
        enabled: true,
        scale_factor: 1,
        model: UpscalerModel::EsrganTiny,
        use_gpu: false,
    };
    let mut b = UpscalerBackend::new(cfg);
    b.set_level(0.0);
    let data = vec![10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
    let frame = RawFrame {
        data: data.clone(),
        resolution: Resolution::new(2, 2),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let out = b.upscale(&frame);
    assert_eq!(out.data, data);
}

#[test]
fn test_upscaler_gpu_fallback() {
    let b = studio_upscaler::UpscalerBackend::default();
    // GPU disabled by default; should report unavailable.
    assert!(!b.gpu_available());
    let mut b = studio_upscaler::UpscalerBackend::default();
    b.set_use_gpu(true);
    // Either available or not, but must not panic.
    let _ = b.gpu_available();
}

#[test]
fn test_upscaler_backend_kind_fallback() {
    use studio_core::BackendKind;
    let mut b = studio_upscaler::UpscalerBackend::default();
    b.set_backend_kind(BackendKind::OnnxNpu);
    assert_eq!(b.init_inference().unwrap(), BackendKind::Placeholder);
    assert!(b.device_availability().cpu);
}

#[cfg(feature = "onnx")]
#[test]
fn test_upscaler_init_loads_session() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = studio_upscaler::UpscalerBackend::default();
    b.set_model_path(Some(path.to_string()));
    b.init();
    assert!(b.has_ort_session());
}

#[cfg(feature = "onnx")]
#[test]
#[ignore = "requires libonnxruntime (set ORT_DYLIB_PATH)"]
fn test_onnx_path_runs() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = studio_upscaler::UpscalerBackend::default();
    b.set_model_path(Some(path.to_string()));
    b.init();
    assert!(b.has_ort_session());
    let frame = studio_core::RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: studio_core::Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let _ = b.upscale(&frame);
}
