use studio_core::{AutoFrameConfig, EffectBackend, RawFrame, Resolution};
use studio_framing::FramingBackend;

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
fn test_framing_level_clamp() {
    let mut b = FramingBackend::default();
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
fn test_framing_init() {
    let mut b = FramingBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_framing_config() {
    let b = FramingBackend::default();
    assert!(b.config().enabled);
    assert!(b.config().max_zoom > b.config().min_zoom);
}

#[test]
fn test_framing_disabled_process() {
    let mut b = FramingBackend::default();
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
fn test_framing_custom_config() {
    let cfg = AutoFrameConfig {
        enabled: false,
        min_zoom: 1.2,
        max_zoom: 2.5,
        padding: 0.2,
        smoothing: 0.5,
    };
    let b = FramingBackend::new(cfg);
    assert!(!b.is_enabled());
    assert_eq!(b.config().min_zoom, 1.2);
}
