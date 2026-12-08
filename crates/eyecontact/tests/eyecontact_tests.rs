use studio_core::{EffectBackend, EyeContactMode, RawFrame, Resolution};
use studio_eyecontact::EyeContactBackend;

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
fn test_eyecontact_set_mode() {
    let mut b = EyeContactBackend::default();
    b.set_mode(EyeContactMode::Natural);
    assert_eq!(b.mode(), EyeContactMode::Natural);
    assert!(b.is_enabled());
    b.set_mode(EyeContactMode::GazeLock);
    assert_eq!(b.mode(), EyeContactMode::GazeLock);
    b.set_mode(EyeContactMode::Off);
    assert!(!b.is_enabled());
}

#[test]
fn test_eyecontact_toggle() {
    let mut b = EyeContactBackend::default();
    b.set_mode(EyeContactMode::Natural);
    assert!(b.is_enabled());
    b.set_enabled(false);
    assert!(!b.is_enabled());
}

#[test]
fn test_eyecontact_level_clamp() {
    let mut b = EyeContactBackend::default();
    b.set_mode(EyeContactMode::Natural);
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
fn test_eyecontact_init() {
    let mut b = EyeContactBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_eyecontact_disabled_process() {
    let mut b = EyeContactBackend::default();
    let mut frame = RawFrame {
        data: vec![0u8; 4 * 4 * 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(b.process(&mut frame).is_ok());
}
