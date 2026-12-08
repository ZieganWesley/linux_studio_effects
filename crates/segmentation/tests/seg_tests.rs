use studio_core::{EffectBackend, RawFrame, Resolution};
use studio_segmentation::SegmentationBackend;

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
    // Level is stored internally; process should not panic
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
