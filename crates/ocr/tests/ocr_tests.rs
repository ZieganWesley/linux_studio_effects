use studio_core::EffectBackend;
use studio_core::OcrConfig;
use studio_ocr::{OcrBackend, OcrRegion};

#[test]
fn test_ocr_default_disabled() {
    let b = OcrBackend::default();
    assert!(!b.is_enabled());
}

#[test]
fn test_ocr_toggle() {
    let mut b = OcrBackend::default();
    assert!(!b.is_enabled());
    b.set_enabled(true);
    assert!(b.is_enabled());
    b.set_enabled(false);
    assert!(!b.is_enabled());
}

#[test]
fn test_ocr_init() {
    let mut b = OcrBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_ocr_config() {
    let b = OcrBackend::default();
    assert_eq!(b.config().language, "eng");
}

#[test]
fn test_ocr_custom_config() {
    let cfg = OcrConfig {
        enabled: true,
        language: "deu".to_string(),
    };
    let b = OcrBackend::new(cfg);
    assert!(b.is_enabled());
    assert_eq!(b.config().language, "deu");
}

#[test]
fn test_ocr_config_mut() {
    let mut b = OcrBackend::default();
    b.config_mut().language = "fra".to_string();
    assert_eq!(b.config().language, "fra");
}

#[test]
fn test_ocr_region_area() {
    let r = OcrRegion {
        x: 0,
        y: 0,
        w: 4,
        h: 4,
    };
    assert_eq!(r.area(), 16);
}

#[test]
fn test_ocr_extract_text() {
    let mut b = OcrBackend::default();
    let frame = vec![100u8; 8 * 8 * 3];
    let region = OcrRegion {
        x: 0,
        y: 0,
        w: 4,
        h: 4,
    };
    let result = b.extract_text(&frame, region, 8).unwrap();
    assert!(result.starts_with("OCR:eng:"));
    assert_eq!(b.last_region(), Some(region));
    assert_eq!(b.last_text(), result);
}

#[test]
fn test_ocr_extract_too_small_frame() {
    let mut b = OcrBackend::default();
    let frame = vec![0u8; 4];
    let region = OcrRegion {
        x: 0,
        y: 0,
        w: 4,
        h: 4,
    };
    assert!(b.extract_text(&frame, region, 8).is_err());
}

#[test]
fn test_ocr_zero_width_error() {
    let mut b = OcrBackend::default();
    let frame = vec![0u8; 16];
    let region = OcrRegion {
        x: 0,
        y: 0,
        w: 2,
        h: 2,
    };
    assert!(b.extract_text(&frame, region, 0).is_err());
}

#[test]
fn test_ocr_copy_to_clipboard() {
    let mut b = OcrBackend::default();
    b.copy_to_clipboard("hello");
    assert_eq!(b.clipboard_text(), "hello");
}

#[test]
fn test_ocr_capture_and_copy() {
    let mut b = OcrBackend::default();
    let frame = vec![50u8; 8 * 8 * 3];
    let region = OcrRegion {
        x: 1,
        y: 1,
        w: 2,
        h: 2,
    };
    let text = b.capture_and_copy(&frame, region, 8).unwrap();
    assert_eq!(b.clipboard_text(), text);
    assert!(text.starts_with("OCR:"));
}

#[test]
fn test_ocr_register_hotkey() {
    let mut b = OcrBackend::default();
    assert!(!b.hotkey_registered());
    b.register_hotkey("Ctrl+Shift+O").unwrap();
    assert!(b.hotkey_registered());
}

#[test]
fn test_ocr_different_regions_different_text() {
    let mut b = OcrBackend::default();
    let mut frame = vec![0u8; 8 * 8 * 3];
    // make region bright
    for slot in frame.iter_mut() {
        *slot = 200;
    }
    let r1 = OcrRegion {
        x: 0,
        y: 0,
        w: 2,
        h: 2,
    };
    let t1 = b.extract_text(&frame, r1, 8).unwrap();
    // darken
    for slot in frame.iter_mut() {
        *slot = 10;
    }
    let r2 = OcrRegion {
        x: 0,
        y: 0,
        w: 2,
        h: 2,
    };
    let t2 = b.extract_text(&frame, r2, 8).unwrap();
    assert_ne!(t1, t2);
}

#[test]
fn test_ocr_effect_backend_name() {
    let b = OcrBackend::default();
    assert_eq!(b.name(), "ocr");
}

#[test]
fn test_ocr_backend_kind_fallback() {
    use studio_core::BackendKind;
    let mut b = studio_ocr::OcrBackend::default();
    b.set_backend_kind(BackendKind::OnnxNpu);
    assert_eq!(b.init_inference().unwrap(), BackendKind::Placeholder);
}

#[test]
fn test_hotkey_parse() {
    use studio_ocr::Hotkey;
    let h = Hotkey::parse("Ctrl+Shift+O").unwrap();
    assert_eq!(h.modifiers, vec!["Ctrl".to_string(), "Shift".to_string()]);
    assert_eq!(h.key, "O");
    assert_eq!(h.display(), "Ctrl+Shift+O");
}

#[test]
fn test_region_selector() {
    use studio_ocr::RegionSelector;
    let mut rs = RegionSelector::default();
    rs.begin(10, 20);
    rs.update(30, 50);
    let r = rs.finish().unwrap();
    assert_eq!(r.x, 10);
    assert_eq!(r.y, 20);
    assert_eq!(r.w, 20);
    assert_eq!(r.h, 30);
}

#[cfg(feature = "onnx")]
#[test]
fn test_ocr_try_ort_extract_text_none_without_session() {
    let mut b = OcrBackend::default();
    let frame = vec![10u8; 8 * 8 * 3];
    let region = OcrRegion {
        x: 0,
        y: 0,
        w: 2,
        h: 2,
    };
    assert!(b.try_ort_extract_text(&frame, region, 8).is_none());
    assert!(!b.has_ort_session());
}

#[cfg(feature = "onnx")]
#[test]
fn test_ocr_try_ort_extract_text_loaded_session() {
    use studio_core::BackendKind;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = OcrBackend::default();
    b.set_backend_kind(BackendKind::OnnxCpu);
    b.set_model_path(Some(path.to_string()));
    assert_eq!(b.init_inference().unwrap(), BackendKind::OnnxCpu);
    assert!(b.has_ort_session());
    let region = OcrRegion {
        x: 0,
        y: 0,
        w: 2,
        h: 1,
    };
    let data = vec![100u8; 6];
    let r = b.try_ort_extract_text(&data, region, 2);
    assert!(r.is_some());
}

#[cfg(feature = "onnx")]
#[test]
fn test_ocr_init_loads_session() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = OcrBackend::default();
    b.set_model_path(Some(path.to_string()));
    b.init();
    assert!(b.has_ort_session());
}

#[cfg(feature = "onnx")]
#[test]
#[ignore = "requires libonnxruntime (set ORT_DYLIB_PATH)"]
fn test_onnx_path_runs() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = studio_ocr::OcrBackend::default();
    b.set_model_path(Some(path.to_string()));
    b.init();
    assert!(b.has_ort_session());
    let frame_data = vec![0u8; 4 * 4 * 3];
    let region = studio_ocr::OcrRegion {
        x: 0,
        y: 0,
        w: 4,
        h: 4,
    };
    let _ = b.extract_text(&frame_data, region, 4);
}
