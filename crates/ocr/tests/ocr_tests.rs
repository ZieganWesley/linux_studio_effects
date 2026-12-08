use studio_core::OcrConfig;
use studio_ocr::OcrBackend;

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
fn test_ocr_extract_text() {
    let b = OcrBackend::default();
    let result = b.extract_text(&[0u8; 16], (0, 0, 4, 4));
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "");
}
