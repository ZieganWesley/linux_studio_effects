use studio_core::{EffectBackend, EyeContactMode, RawFrame, Resolution};
use studio_eyecontact::{EyeContactBackend, EyeRegion, Landmark};

#[test]
fn test_eyecontact_name() {
    let b = EyeContactBackend::default();
    assert_eq!(b.name(), "eyecontact");
}

#[test]
fn test_eyecontact_default_off() {
    let b = EyeContactBackend::default();
    assert_eq!(b.mode(), EyeContactMode::Off);
    assert!(!b.is_enabled());
}

#[test]
fn test_set_mode_natural() {
    let mut b = EyeContactBackend::default();
    b.set_mode(EyeContactMode::Natural);
    assert_eq!(b.mode(), EyeContactMode::Natural);
    assert!(b.is_enabled());
}

#[test]
fn test_set_mode_gazelock() {
    let mut b = EyeContactBackend::default();
    b.set_mode(EyeContactMode::GazeLock);
    assert_eq!(b.mode(), EyeContactMode::GazeLock);
}

#[test]
fn test_init() {
    let mut b = EyeContactBackend::new(EyeContactMode::Natural);
    assert!(b.init().is_ok());
}

#[test]
fn test_detect_eyes() {
    let b = EyeContactBackend::new(EyeContactMode::Natural);
    let frame = RawFrame {
        data: vec![0u8; 32 * 24 * 3],
        resolution: Resolution::new(32, 24),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let (l, r) = b.detect_eyes(&frame);
    assert!(l.is_some());
    assert!(r.is_some());
}

#[test]
fn test_process_natural_changes_pixels() {
    let mut b = EyeContactBackend::new(EyeContactMode::Natural);
    b.set_level(1.0);
    let mut data = vec![0u8; 32 * 24 * 3];
    for (i, slot) in data.iter_mut().enumerate() {
        *slot = (i % 251) as u8;
    }
    let mut frame = RawFrame {
        data,
        resolution: Resolution::new(32, 24),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let before = frame.data.clone();
    b.process(&mut frame).unwrap();
    assert_ne!(frame.data, before);
    assert!(b.last_left_eye().is_some());
    assert!(b.last_right_eye().is_some());
}

#[test]
fn test_process_gazelock() {
    let mut b = EyeContactBackend::new(EyeContactMode::GazeLock);
    b.set_level(0.8);
    let mut frame = RawFrame {
        data: vec![50u8; 32 * 24 * 3],
        resolution: Resolution::new(32, 24),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.process(&mut frame).is_ok());
}

#[test]
fn test_off_mode_noop() {
    let mut b = EyeContactBackend::default();
    let mut frame = RawFrame {
        data: vec![7u8; 8 * 6 * 3],
        resolution: Resolution::new(8, 6),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let before = frame.data.clone();
    b.process(&mut frame).unwrap();
    assert_eq!(frame.data, before);
}

#[test]
fn test_disabled_noop() {
    let mut b = EyeContactBackend::new(EyeContactMode::Natural);
    b.set_enabled(false);
    assert_eq!(b.mode(), EyeContactMode::Off);
    let mut frame = RawFrame {
        data: vec![7u8; 8 * 6 * 3],
        resolution: Resolution::new(8, 6),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let before = frame.data.clone();
    b.process(&mut frame).unwrap();
    assert_eq!(frame.data, before);
}

#[test]
fn test_landmark_types() {
    let l = Landmark { x: 1.0, y: 2.0 };
    let e = EyeRegion {
        left: l,
        right: l,
        top: 0.0,
        bottom: 4.0,
    };
    assert_eq!(e.top, 0.0);
}

#[test]
fn test_eyecontact_backend_kind_fallback() {
    use studio_core::BackendKind;
    let mut b = EyeContactBackend::default();
    b.set_backend_kind(BackendKind::OnnxNpu);
    assert_eq!(b.init_inference().unwrap(), BackendKind::Placeholder);
}

#[cfg(feature = "onnx")]
#[test]
fn test_eyecontact_try_ort_eyes_none_without_session() {
    let mut b = EyeContactBackend::new(studio_core::EyeContactMode::Natural);
    let frame = studio_core::RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: studio_core::Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.try_ort_eyes(&frame).is_none());
    assert!(!b.has_ort_session());
}

#[test]
fn test_verify_eyes_shape_accepts_valid() {
    assert!(studio_eyecontact::verify_eyes_shape(4, Some(4)));
    assert!(studio_eyecontact::verify_eyes_shape(4, Some(1)));
    assert!(studio_eyecontact::verify_eyes_shape(8, None));
}

#[test]
fn test_verify_eyes_shape_rejects_invalid() {
    assert!(!studio_eyecontact::verify_eyes_shape(3, Some(4)));
    assert!(!studio_eyecontact::verify_eyes_shape(4, Some(2)));
}

#[cfg(feature = "onnx")]
#[test]
fn test_eyecontact_try_ort_eyes_loaded_session() {
    use studio_core::BackendKind;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = EyeContactBackend::default();
    b.set_backend_kind(BackendKind::OnnxCpu);
    b.set_model_path(Some(path.to_string()));
    assert_eq!(b.init_inference().unwrap(), BackendKind::OnnxCpu);
    assert!(b.has_ort_session());
    let frame = studio_core::RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: studio_core::Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let r = b.try_ort_eyes(&frame);
    assert!(r.is_some());
}

#[cfg(feature = "onnx")]
#[test]
fn test_eyecontact_init_loads_session() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = EyeContactBackend::default();
    b.set_model_path(Some(path.to_string()));
    b.init();
    assert!(b.has_ort_session());
    let mut frame = RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.process(&mut frame).is_ok());
}

#[cfg(feature = "onnx")]
#[test]
fn test_eyecontact_init_no_session() {
    let mut b = EyeContactBackend::default();
    b.set_model_path(Some("/nonexistent/model.onnx".to_string()));
    b.init();
    assert!(!b.has_ort_session());
    let mut frame = RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.process(&mut frame).is_ok());

    let mut b2 = EyeContactBackend::default();
    if b2.init().is_err() {
        return;
    }
    assert!(!b2.has_ort_session());
    assert!(b2.process(&mut frame).is_ok());
}

#[cfg(feature = "onnx")]
#[test]
#[ignore = "requires libonnxruntime (set ORT_DYLIB_PATH)"]
fn test_onnx_path_runs() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = studio_eyecontact::EyeContactBackend::default();
    b.set_model_path(Some(path.to_string()));
    b.init();
    assert!(b.has_ort_session());
    let mut frame = studio_core::RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: studio_core::Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let _ = b.process(&mut frame);
}
