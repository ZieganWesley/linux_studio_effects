use studio_captions::CaptionsBackend;
use studio_core::{CaptionConfig, CaptionPosition};

#[test]
fn test_captions_default_disabled() {
    let b = CaptionsBackend::default();
    assert!(!b.is_enabled());
}

#[test]
fn test_captions_toggle() {
    let mut b = CaptionsBackend::default();
    assert!(!b.is_enabled());
    b.set_enabled(true);
    assert!(b.is_enabled());
    b.set_enabled(false);
    assert!(!b.is_enabled());
}

#[test]
fn test_captions_init() {
    let mut b = CaptionsBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_captions_config() {
    let b = CaptionsBackend::default();
    assert_eq!(b.config().language, "en");
    assert_eq!(b.config().overlay_position, CaptionPosition::Bottom);
}

#[test]
fn test_captions_custom_config() {
    let cfg = CaptionConfig {
        enabled: true,
        language: "es".to_string(),
        overlay_position: CaptionPosition::Top,
    };
    let b = CaptionsBackend::new(cfg);
    assert!(b.is_enabled());
    assert_eq!(b.config().language, "es");
}

#[test]
fn test_captions_config_mut() {
    let mut b = CaptionsBackend::default();
    b.config_mut().language = "fr".to_string();
    assert_eq!(b.config().language, "fr");
}
