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
    };
    let b = UpscalerBackend::new(cfg);
    assert!(!b.is_enabled());
    assert_eq!(b.config().scale_factor, 4);
}
