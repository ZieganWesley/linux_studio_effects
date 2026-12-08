use studio_capture::{create_capture, PipeWireCapture, V4l2Capture};
use studio_core::{CaptureBackend, OutputBackend, Resolution};

#[test]
fn test_pipewire_capture_name() {
    let c = PipeWireCapture::new();
    assert_eq!(c.name(), "pipewire-portal");
}

#[test]
fn test_v4l2_capture_name() {
    let c = V4l2Capture::new("/dev/video0");
    assert_eq!(c.name(), "v4l2");
}

#[test]
fn test_pipewire_capture_init() {
    let mut c = PipeWireCapture::new();
    assert!(c.init(Resolution::new(1280, 720)).is_ok());
}

#[test]
fn test_v4l2_capture_init() {
    let mut c = V4l2Capture::new("/dev/video0");
    assert!(c.init(Resolution::new(1280, 720)).is_ok());
}

#[test]
fn test_pipewire_capture_frame() {
    let mut c = PipeWireCapture::new();
    c.init(Resolution::new(64, 64)).unwrap();
    let frame = c.capture_frame().unwrap();
    assert_eq!(frame.resolution.width, 64);
    assert_eq!(frame.resolution.height, 64);
    assert_eq!(frame.data.len(), 64 * 64 * 3);
}

#[test]
fn test_v4l2_capture_frame() {
    let mut c = V4l2Capture::new("/dev/video0");
    c.init(Resolution::new(32, 32)).unwrap();
    let frame = c.capture_frame().unwrap();
    assert_eq!(frame.data.len(), 32 * 32 * 3);
}

#[test]
fn test_create_capture_portal() {
    let c = create_capture(true);
    assert_eq!(c.name(), "pipewire-portal");
}

#[test]
fn test_create_capture_v4l2() {
    let c = create_capture(false);
    assert_eq!(c.name(), "v4l2");
}

#[test]
fn test_capture_release() {
    let mut c = PipeWireCapture::new();
    c.init(Resolution::new(64, 64)).unwrap();
    c.release();
    // After release, capture_frame still works with default resolution
    let frame = c.capture_frame().unwrap();
    assert!(!frame.data.is_empty());
}

#[test]
fn test_capture_graceful_fallback() {
    let mut c = PipeWireCapture::new();
    c.init(Resolution::new(16, 16)).unwrap();
    // Should succeed whether or not a real device exists.
    let frame = c.capture_frame().unwrap();
    assert_eq!(frame.data.len(), 16 * 16 * 3);
    let mut o = studio_capture::V4l2LoopbackOutput::default();
    o.init(Resolution::new(16, 16)).unwrap();
    assert!(o.write_frame(&frame).is_ok());
}

#[test]
fn test_available_devices_nonempty() {
    use studio_capture::available_capture_devices;
    let devs = available_capture_devices();
    assert!(!devs.is_empty());
}
