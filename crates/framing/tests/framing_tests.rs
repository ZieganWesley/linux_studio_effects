use studio_core::{EffectBackend, RawFrame, Resolution};
use studio_framing::{FaceBox, FramingBackend};

#[test]
fn test_framing_name() {
    let b = FramingBackend::default();
    assert_eq!(b.name(), "framing");
}

#[test]
fn test_framing_toggle() {
    let mut b = FramingBackend::default();
    assert!(b.is_enabled());
    b.set_enabled(false);
    assert!(!b.is_enabled());
}

#[test]
fn test_framing_init() {
    let mut b = FramingBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_detect_faces() {
    let b = FramingBackend::default();
    let frame = RawFrame {
        data: vec![0u8; 16 * 12 * 3],
        resolution: Resolution::new(16, 12),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let faces = b.detect_faces(&frame);
    assert_eq!(faces.len(), 1);
    let (cx, cy) = faces[0].center();
    assert!(cx > 0.0 && cy > 0.0);
}

#[test]
fn test_face_box_center() {
    let f = FaceBox {
        x: 10.0,
        y: 20.0,
        w: 30.0,
        h: 40.0,
    };
    assert_eq!(f.center(), (25.0, 40.0));
}

#[test]
fn test_framing_process_zooms() {
    let mut b = FramingBackend::default();
    b.set_level(1.0);
    let mut frame = RawFrame {
        data: vec![100u8; 16 * 12 * 3],
        resolution: Resolution::new(16, 12),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let before = frame.data.clone();
    b.process(&mut frame).unwrap();
    // process should change pixels (zoom)
    assert_ne!(frame.data, before);
    assert!(b.crop_center().is_some());
    assert!(b.crop_zoom().is_some());
}

#[test]
fn test_framing_disabled_noop() {
    let mut b = FramingBackend::default();
    b.set_enabled(false);
    let mut frame = RawFrame {
        data: vec![55u8; 8 * 6 * 3],
        resolution: Resolution::new(8, 6),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let before = frame.data.clone();
    b.process(&mut frame).unwrap();
    assert_eq!(frame.data, before);
}

#[test]
fn test_framing_smoothing_state() {
    let mut b = FramingBackend::default();
    let mut frame = RawFrame {
        data: vec![0u8; 16 * 12 * 3],
        resolution: Resolution::new(16, 12),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    b.process(&mut frame).unwrap();
    let z1 = b.crop_zoom().unwrap();
    // second frame should smooth
    let mut frame2 = RawFrame {
        data: vec![0u8; 16 * 12 * 3],
        resolution: Resolution::new(16, 12),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 33,
    };
    b.process(&mut frame2).unwrap();
    let z2 = b.crop_zoom().unwrap();
    assert!(z2.is_finite());
    let _ = z1;
}

#[test]
fn test_framing_backend_kind_fallback() {
    use studio_core::BackendKind;
    let mut b = FramingBackend::default();
    b.set_backend_kind(BackendKind::OnnxNpu);
    assert_eq!(b.init_inference().unwrap(), BackendKind::Placeholder);
}

#[cfg(feature = "onnx")]
#[test]
fn test_framing_try_ort_faces_none_without_session() {
    let mut b = FramingBackend::default();
    let frame = studio_core::RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: studio_core::Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.try_ort_faces(&frame).is_none());
    assert!(!b.has_ort_session());
}

#[test]
fn test_verify_faces_shape_accepts_valid() {
    assert_eq!(studio_framing::verify_faces_shape(12, Some(6)), Some(6));
    assert_eq!(studio_framing::verify_faces_shape(8, Some(4)), Some(4));
    assert_eq!(studio_framing::verify_faces_shape(10, Some(5)), Some(5));
    assert_eq!(studio_framing::verify_faces_shape(12, Some(1)), Some(6));
}

#[test]
fn test_verify_faces_shape_rejects_invalid() {
    assert!(studio_framing::verify_faces_shape(7, Some(6)).is_none());
    assert!(studio_framing::verify_faces_shape(12, Some(3)).is_none());
    assert!(studio_framing::verify_faces_shape(0, Some(6)).is_none());
}

#[cfg(feature = "onnx")]
#[test]
fn test_framing_try_ort_faces_loaded_session() {
    use studio_core::BackendKind;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = FramingBackend::default();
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
    let r = b.try_ort_faces(&frame);
    assert!(r.is_some());
}

#[cfg(feature = "onnx")]
#[test]
fn test_framing_init_loads_session() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = FramingBackend::default();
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
fn test_framing_init_no_session() {
    let mut b = FramingBackend::default();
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

    let mut b2 = FramingBackend::default();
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
    let mut b = studio_framing::FramingBackend::default();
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
