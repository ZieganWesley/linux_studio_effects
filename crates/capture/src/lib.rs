//! Camera capture backends: PipeWire portal (Wayland) + v4l2 fallback.

use studio_core::{CaptureBackend, RawFrame, Resolution, StudioError};
use tracing::info;

/// PipeWire portal-based capture (Wayland).
pub struct PipeWireCapture {
    resolution: Option<Resolution>,
    enabled: bool,
}

impl PipeWireCapture {
    pub fn new() -> Self {
        Self {
            resolution: None,
            enabled: false,
        }
    }
}

impl Default for PipeWireCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl CaptureBackend for PipeWireCapture {
    fn name(&self) -> &str {
        "pipewire-portal"
    }

    fn init(&mut self, resolution: Resolution) -> Result<(), StudioError> {
        info!(
            "Initializing PipeWire portal capture at {}x{}",
            resolution.width, resolution.height
        );
        self.resolution = Some(resolution);
        self.enabled = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<RawFrame, StudioError> {
        let res = self.resolution.unwrap_or(Resolution::new(1280, 720));
        // Stub: real implementation uses xdg-desktop-portal + PipeWire stream
        Ok(RawFrame {
            data: vec![0u8; (res.pixels() * 3) as usize],
            resolution: res,
            format: studio_core::PixelFormat::Rgb24,
            timestamp_ms: 0,
        })
    }

    fn release(&mut self) {
        self.enabled = false;
        self.resolution = None;
    }
}

/// v4l2 direct capture fallback (unsandboxed).
pub struct V4l2Capture {
    device_path: String,
    resolution: Option<Resolution>,
    enabled: bool,
}

impl V4l2Capture {
    pub fn new(device_path: &str) -> Self {
        Self {
            device_path: device_path.to_string(),
            resolution: None,
            enabled: false,
        }
    }
}

impl CaptureBackend for V4l2Capture {
    fn name(&self) -> &str {
        "v4l2"
    }

    fn init(&mut self, resolution: Resolution) -> Result<(), StudioError> {
        info!(
            "Initializing v4l2 capture on {} at {}x{}",
            self.device_path, resolution.width, resolution.height
        );
        self.resolution = Some(resolution);
        self.enabled = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<RawFrame, StudioError> {
        let res = self.resolution.unwrap_or(Resolution::new(1280, 720));
        Ok(RawFrame {
            data: vec![0u8; (res.pixels() * 3) as usize],
            resolution: res,
            format: studio_core::PixelFormat::Rgb24,
            timestamp_ms: 0,
        })
    }

    fn release(&mut self) {
        self.enabled = false;
        self.resolution = None;
    }
}

/// Auto-select best available capture backend.
pub fn create_capture(prefer_portal: bool) -> Box<dyn CaptureBackend> {
    if prefer_portal {
        Box::new(PipeWireCapture::new())
    } else {
        Box::new(V4l2Capture::new("/dev/video0"))
    }
}
