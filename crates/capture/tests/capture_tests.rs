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

use studio_capture::PipeWireBackend;

struct FakeBackend {
    available: bool,
    read: Option<Vec<u8>>,
    open_ok: bool,
}

impl PipeWireBackend for FakeBackend {
    fn available(&self) -> bool {
        self.available
    }
    fn enumerate(&self) -> Vec<studio_capture::CaptureDevice> {
        if self.available {
            vec![studio_capture::CaptureDevice {
                path: "pw:1".to_string(),
                name: "fake-pipewire".to_string(),
            }]
        } else {
            Vec::new()
        }
    }
    fn open(
        &mut self,
        _resolution: studio_core::Resolution,
    ) -> Result<(), studio_core::StudioError> {
        if self.open_ok {
            Ok(())
        } else {
            Err(studio_core::StudioError::Io(std::io::Error::other(
                "open failed",
            )))
        }
    }
    fn read_frame(
        &mut self,
        resolution: studio_core::Resolution,
    ) -> Result<Vec<u8>, studio_core::StudioError> {
        if let Some(data) = &self.read {
            Ok(data.clone())
        } else if self.available {
            Ok(vec![7u8; (resolution.pixels() * 3) as usize])
        } else {
            Err(studio_core::StudioError::Io(std::io::Error::other(
                "read failed",
            )))
        }
    }
}

#[test]
fn test_pipewire_backend_available_path() {
    let backend = FakeBackend {
        available: true,
        read: Some(vec![9u8; 4 * 4 * 3]),
        open_ok: true,
    };
    let mut c = PipeWireCapture::with_backend(Box::new(backend));
    assert!(c.device_available());
    c.init(studio_core::Resolution::new(4, 4)).unwrap();
    let frame = c.capture_frame().unwrap();
    assert!(frame.data.iter().all(|&b| b == 9));
}

#[test]
fn test_pipewire_backend_fallback_path() {
    let backend = FakeBackend {
        available: false,
        read: None,
        open_ok: false,
    };
    let mut c = PipeWireCapture::with_backend(Box::new(backend));
    assert!(!c.device_available() || std::path::Path::new("/dev/video0").exists());
    c.init(studio_core::Resolution::new(4, 4)).unwrap();
    let frame = c.capture_frame().unwrap();
    assert_eq!(frame.data.len(), 4 * 4 * 3);
    // Fallback gradient has a distinctive third byte.
    assert_eq!(frame.data[2], 128);
}

#[test]
fn test_pipewire_backend_enumerate() {
    let backend = FakeBackend {
        available: true,
        read: None,
        open_ok: true,
    };
    let devices = backend.enumerate();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].name, "fake-pipewire");
}
