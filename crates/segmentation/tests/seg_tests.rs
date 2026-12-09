use studio_core::{EffectBackend, RawFrame, Resolution};
use studio_segmentation::{SegmentationBackend, SegmentationMode};

#[test]
fn test_segmentation_name() {
    let b = SegmentationBackend::default();
    assert_eq!(b.name(), "segmentation");
}

#[test]
fn test_segmentation_toggle() {
    let mut b = SegmentationBackend::default();
    assert!(b.is_enabled());
    b.set_enabled(false);
    assert!(!b.is_enabled());
}

#[test]
fn test_segmentation_level_clamp() {
    let mut b = SegmentationBackend::default();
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
fn test_segmentation_init() {
    let mut b = SegmentationBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_segmentation_mask_shape() {
    let b = SegmentationBackend::default();
    let frame = RawFrame {
        data: vec![0u8; 8 * 6 * 3],
        resolution: Resolution::new(8, 6),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let mask = b.generate_mask(&frame);
    assert_eq!(mask.len(), 8 * 6);
    // center should be foreground-ish
    assert!(mask[3 * 8 + 4] > 0.5);
    // corner should be background-ish
    assert!(mask[0] < 0.5);
}

#[test]
fn test_segmentation_replace_mode() {
    let mut b = SegmentationBackend::default();
    b.set_mode(SegmentationMode::Replace);
    b.background_color = [10, 20, 30];
    b.set_level(1.0);
    let mut frame = RawFrame {
        data: vec![200u8; 8 * 8 * 3],
        resolution: Resolution::new(8, 8),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let before = frame.data.clone();
    b.process(&mut frame).unwrap();
    // some pixel changed (background replaced)
    assert_ne!(frame.data, before);
}

#[test]
fn test_segmentation_off_mode_noop() {
    let mut b = SegmentationBackend::default();
    b.set_mode(SegmentationMode::Off);
    let mut frame = RawFrame {
        data: vec![123u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let before = frame.data.clone();
    b.process(&mut frame).unwrap();
    assert_eq!(frame.data, before);
}

#[test]
fn test_segmentation_disabled_noop() {
    let mut b = SegmentationBackend::default();
    b.set_enabled(false);
    let mut frame = RawFrame {
        data: vec![123u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let before = frame.data.clone();
    b.process(&mut frame).unwrap();
    assert_eq!(frame.data, before);
}

#[test]
fn test_segmentation_last_mask() {
    let mut b = SegmentationBackend::default();
    let mut frame = RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    b.process(&mut frame).unwrap();
    assert!(b.last_mask().is_some());
    assert_eq!(b.last_mask().unwrap().len(), 16);
}

#[test]
fn test_segmentation_backend_kind_fallback() {
    use studio_core::BackendKind;
    let mut b = studio_segmentation::SegmentationBackend::default();
    b.set_backend_kind(BackendKind::OnnxNpu);
    assert_eq!(b.init_inference().unwrap(), BackendKind::Placeholder);
    assert!(b.device_availability().cpu);
}

#[cfg(feature = "onnx")]
#[test]
fn test_segmentation_try_ort_mask_none_without_session() {
    let mut b = SegmentationBackend::default();
    let frame = RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.try_ort_mask(&frame).is_none());
    assert!(!b.has_ort_session());
}

#[test]
fn test_verify_mask_shape_accepts_valid() {
    assert!(studio_segmentation::verify_mask_shape(16, &[1, 4, 4], 4, 4));
    assert!(studio_segmentation::verify_mask_shape(16, &[], 4, 4));
}

#[test]
fn test_verify_mask_shape_rejects_wrong_count() {
    assert!(!studio_segmentation::verify_mask_shape(
        15,
        &[1, 4, 4],
        4,
        4
    ));
    assert!(!studio_segmentation::verify_mask_shape(0, &[1, 4, 4], 4, 4));
}

#[test]
fn test_verify_mask_shape_rejects_wrong_spatial() {
    assert!(!studio_segmentation::verify_mask_shape(
        16,
        &[1, 2, 8],
        4,
        4
    ));
    assert!(!studio_segmentation::verify_mask_shape(
        16,
        &[1, 4, 2],
        4,
        4
    ));
}

#[cfg(feature = "onnx")]
#[test]
fn test_segmentation_try_ort_mask_loaded_session() {
    use studio_core::BackendKind;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = SegmentationBackend::default();
    b.set_backend_kind(BackendKind::OnnxCpu);
    b.set_model_path(Some(path.to_string()));
    assert_eq!(b.init_inference().unwrap(), BackendKind::OnnxCpu);
    assert!(b.has_ort_session());
    let frame = RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    let r = b.try_ort_mask(&frame);
    assert!(r.is_some());
    assert_eq!(r.unwrap().len(), 16);
}

#[cfg(feature = "onnx")]
#[test]
fn test_segmentation_init_loads_session() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = SegmentationBackend::default();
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
fn test_segmentation_init_no_session() {
    let mut b = SegmentationBackend::default();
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

    let mut b2 = SegmentationBackend::default();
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
    let mut b = studio_segmentation::SegmentationBackend::default();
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
