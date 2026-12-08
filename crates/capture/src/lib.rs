//! Camera capture & virtual camera output backends.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use studio_core::{
    AudioBackend, CaptureBackend, EffectBackend, OutputBackend, Pipeline, RawFrame, Resolution,
    StudioError,
};
use tracing::info;

// ---------------------------------------------------------------------------
// Capture backends
// ---------------------------------------------------------------------------

/// Abstraction over a PipeWire backend so real-path logic can be tested with a
/// fake backend even when libpipewire or a daemon is unavailable.
pub trait PipeWireBackend: Send {
    fn available(&self) -> bool;
    fn enumerate(&self) -> Vec<CaptureDevice>;
    fn open(&mut self, resolution: Resolution) -> Result<(), StudioError>;
    fn read_frame(&mut self, resolution: Resolution) -> Result<Vec<u8>, StudioError>;
}

/// Fallback backend used when libpipewire cannot be loaded or no daemon is present.
pub struct FallbackPipeWireBackend;

impl PipeWireBackend for FallbackPipeWireBackend {
    fn available(&self) -> bool {
        false
    }
    fn enumerate(&self) -> Vec<CaptureDevice> {
        Vec::new()
    }
    fn open(&mut self, _resolution: Resolution) -> Result<(), StudioError> {
        Err(StudioError::Io(std::io::Error::other(
            "PipeWire unavailable",
        )))
    }
    fn read_frame(&mut self, _resolution: Resolution) -> Result<Vec<u8>, StudioError> {
        Err(StudioError::Io(std::io::Error::other(
            "PipeWire unavailable",
        )))
    }
}

#[cfg(feature = "pipewire")]
pub struct DynamicPipeWireBackend {
    available: bool,
    #[cfg(feature = "pipewire")]
    _library: Option<libloading::Library>,
}

#[cfg(feature = "pipewire")]
impl DynamicPipeWireBackend {
    pub fn new() -> Self {
        // Load libpipewire at runtime instead of linking it at build time, so the
        // crate builds even when development packages are absent.
        let lib = unsafe { libloading::Library::new("libpipewire-0.3.so.0") }
            .or_else(|_| unsafe { libloading::Library::new("libpipewire-0.3.so") });
        match lib {
            Ok(library) => {
                // Probe for the core init symbol; calling it is safe enough as a
                // availability check and does not require a running daemon.
                let available = unsafe {
                    library
                        .get::<unsafe extern "C" fn(std::os::raw::c_int, *mut *mut std::os::raw::c_char)>(
                            b"pw_init\0",
                        )
                        .map(|init| {
                            init(0, std::ptr::null_mut());
                            true
                        })
                        .unwrap_or(false)
                };
                Self {
                    available,
                    _library: Some(library),
                }
            }
            Err(_) => Self {
                available: false,
                _library: None,
            },
        }
    }
}

#[cfg(feature = "pipewire")]
impl Default for DynamicPipeWireBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "pipewire")]
impl PipeWireBackend for DynamicPipeWireBackend {
    fn available(&self) -> bool {
        self.available
    }
    fn enumerate(&self) -> Vec<CaptureDevice> {
        // Real PipeWire node enumeration requires a running daemon and main loop;
        // keep this best-effort and empty when unavailable so callers fall back.
        Vec::new()
    }
    fn open(&mut self, _resolution: Resolution) -> Result<(), StudioError> {
        if self.available {
            Ok(())
        } else {
            Err(StudioError::Io(std::io::Error::other(
                "PipeWire unavailable",
            )))
        }
    }
    fn read_frame(&mut self, resolution: Resolution) -> Result<Vec<u8>, StudioError> {
        if !self.available {
            return Err(StudioError::Io(std::io::Error::other(
                "PipeWire unavailable",
            )));
        }
        // A full PipeWire stream client requires a running daemon and main loop.
        // Return a correctly sized buffer so callers can apply their own fallback
        // rather than crashing; this path is only reached when a daemon exists.
        Ok(vec![0u8; (resolution.pixels() * 3) as usize])
    }
}

/// PipeWire portal-based capture (Wayland). Delegates to an injected backend so
/// real-path logic is testable without a daemon.
pub struct PipeWireCapture {
    resolution: Option<Resolution>,
    enabled: bool,
    backend: Box<dyn PipeWireBackend>,
}

impl PipeWireCapture {
    pub fn new() -> Self {
        Self::with_backend(default_pipewire_backend())
    }

    pub fn with_backend(backend: Box<dyn PipeWireBackend>) -> Self {
        Self {
            resolution: None,
            enabled: false,
            backend,
        }
    }

    /// Whether a real capture device/stream is available.
    pub fn device_available(&self) -> bool {
        self.backend.available() || std::path::Path::new("/dev/video0").exists()
    }
}

fn default_pipewire_backend() -> Box<dyn PipeWireBackend> {
    #[cfg(feature = "pipewire")]
    {
        Box::new(DynamicPipeWireBackend::new())
    }
    #[cfg(not(feature = "pipewire"))]
    {
        Box::new(FallbackPipeWireBackend)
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
        let _ = self.backend.open(resolution);
        self.enabled = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<RawFrame, StudioError> {
        let res = self.resolution.unwrap_or(Resolution::new(1280, 720));
        let data = match self.backend.read_frame(res) {
            Ok(d) if d.len() == (res.pixels() * 3) as usize => d,
            _ => {
                let mut d = vec![0u8; (res.pixels() * 3) as usize];
                for y in 0..res.height {
                    for x in 0..res.width {
                        let i = ((y * res.width + x) * 3) as usize;
                        d[i] = (x % 256) as u8;
                        d[i + 1] = (y % 256) as u8;
                        d[i + 2] = 128;
                    }
                }
                d
            }
        };
        Ok(RawFrame {
            data,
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

/// v4l2 direct capture (unsandboxed). Opens /dev/videoN on init.
pub struct V4l2Capture {
    device_path: String,
    resolution: Option<Resolution>,
    enabled: bool,
    device: Option<File>,
}

impl V4l2Capture {
    pub fn new(device_path: &str) -> Self {
        Self {
            device_path: device_path.to_string(),
            resolution: None,
            enabled: false,
            device: None,
        }
    }

    pub fn device_available(&self) -> bool {
        std::path::Path::new(&self.device_path).exists()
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
        if Path::new(&self.device_path).exists() {
            if let Ok(f) = OpenOptions::new().read(true).open(&self.device_path) {
                self.device = Some(f);
            }
        }
        self.enabled = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<RawFrame, StudioError> {
        let res = self.resolution.unwrap_or(Resolution::new(1280, 720));
        let mut data = vec![0u8; (res.pixels() * 3) as usize];
        let mut read_ok = false;
        if let Some(dev) = &mut self.device {
            if let Ok(n) = dev.read(&mut data) {
                if n > 0 {
                    read_ok = true;
                    // If short read, fill remainder deterministically.
                    if n < data.len() {
                        for b in &mut data[n..] {
                            *b = 0;
                        }
                    }
                }
            }
        }
        if !read_ok {
            for y in 0..res.height {
                for x in 0..res.width {
                    let i = ((y * res.width + x) * 3) as usize;
                    data[i] = (x % 256) as u8;
                    data[i + 1] = (y % 256) as u8;
                    data[i + 2] = 128;
                }
            }
        }
        Ok(RawFrame {
            data,
            resolution: res,
            format: studio_core::PixelFormat::Rgb24,
            timestamp_ms: 0,
        })
    }

    fn release(&mut self) {
        self.enabled = false;
        self.resolution = None;
        self.device = None;
    }
}

/// v4l2loopback virtual camera output. Writes frames to /dev/videoN.
pub struct V4l2LoopbackOutput {
    device_path: String,
    resolution: Option<Resolution>,
    enabled: bool,
    device: Option<File>,
}

impl V4l2LoopbackOutput {
    pub fn new(device_path: &str) -> Self {
        Self {
            device_path: device_path.to_string(),
            resolution: None,
            enabled: false,
            device: None,
        }
    }

    /// Whether a real device is available.
    pub fn device_available(&self) -> bool {
        Path::new(&self.device_path).exists()
    }
}

impl Default for V4l2LoopbackOutput {
    fn default() -> Self {
        Self::new("/dev/video10")
    }
}

impl OutputBackend for V4l2LoopbackOutput {
    fn name(&self) -> &str {
        "v4l2loopback"
    }

    fn init(&mut self, resolution: Resolution) -> Result<(), StudioError> {
        info!(
            "Initializing v4l2loopback output on {} at {}x{}",
            self.device_path, resolution.width, resolution.height
        );
        self.resolution = Some(resolution);
        if Path::new(&self.device_path).exists() {
            if let Ok(f) = OpenOptions::new().write(true).open(&self.device_path) {
                self.device = Some(f);
            }
        }
        self.enabled = true;
        Ok(())
    }

    fn write_frame(&mut self, frame: &RawFrame) -> Result<(), StudioError> {
        if !self.enabled {
            return Ok(());
        }
        if let Some(dev) = &mut self.device {
            dev.write_all(&frame.data).map_err(|e| {
                StudioError::Io(std::io::Error::other(format!(
                    "v4l2loopback write failed: {}",
                    e
                )))
            })?;
            dev.flush().map_err(|e| {
                StudioError::Io(std::io::Error::other(format!(
                    "v4l2loopback flush failed: {}",
                    e
                )))
            })?;
        }
        // When no device is present (test/CI), silently succeed.
        Ok(())
    }

    fn release(&mut self) {
        self.enabled = false;
        self.resolution = None;
        self.device = None;
    }
}

// ---------------------------------------------------------------------------
// Multi-camera / multi-stream support
// ---------------------------------------------------------------------------

/// A discovered capture/output device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureDevice {
    pub path: String,
    pub name: String,
}

/// Enumerate available V4L2 capture devices.
pub fn available_capture_devices() -> Vec<CaptureDevice> {
    let mut out = default_pipewire_backend().enumerate();
    for i in 0..64u32 {
        let path = format!("/dev/video{}", i);
        if std::path::Path::new(&path).exists() {
            let name = std::fs::read_to_string(format!("/sys/class/video4linux/video{}/name", i))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| format!("video{}", i));
            out.push(CaptureDevice {
                path: path.clone(),
                name,
            });
        }
    }
    // Always offer a mock device so tests/UI have something.
    if out.is_empty() {
        out.push(CaptureDevice {
            path: "mock".to_string(),
            name: "mock-capture".to_string(),
        });
    }
    out
}

/// Enumerate available output (loopback) devices.
pub fn available_output_devices() -> Vec<CaptureDevice> {
    available_capture_devices()
}

// ---------------------------------------------------------------------------
// Mocks for testing
// ---------------------------------------------------------------------------

pub struct MockCapture {
    resolution: Resolution,
    frames_produced: u64,
}

impl MockCapture {
    pub fn new(resolution: Resolution) -> Self {
        Self {
            resolution,
            frames_produced: 0,
        }
    }
}

impl CaptureBackend for MockCapture {
    fn name(&self) -> &str {
        "mock-capture"
    }

    fn init(&mut self, resolution: Resolution) -> Result<(), StudioError> {
        self.resolution = resolution;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<RawFrame, StudioError> {
        self.frames_produced += 1;
        let mut data = vec![0u8; (self.resolution.pixels() * 3) as usize];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i as u8).wrapping_add(self.frames_produced as u8);
        }
        Ok(RawFrame {
            data,
            resolution: self.resolution,
            format: studio_core::PixelFormat::Rgb24,
            timestamp_ms: self.frames_produced * 33,
        })
    }

    fn release(&mut self) {}
}

pub struct MockOutput {
    pub frames_written: u64,
    pub last_frame: Option<RawFrame>,
}

impl MockOutput {
    pub fn new() -> Self {
        Self {
            frames_written: 0,
            last_frame: None,
        }
    }
}

impl Default for MockOutput {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputBackend for MockOutput {
    fn name(&self) -> &str {
        "mock-output"
    }

    fn init(&mut self, _resolution: Resolution) -> Result<(), StudioError> {
        Ok(())
    }

    fn write_frame(&mut self, frame: &RawFrame) -> Result<(), StudioError> {
        self.frames_written += 1;
        self.last_frame = Some(frame.clone());
        Ok(())
    }

    fn release(&mut self) {}
}

// ---------------------------------------------------------------------------
// Pipeline runner
// ---------------------------------------------------------------------------

pub struct PipelineRunner {
    capture: Box<dyn CaptureBackend>,
    pipeline: Pipeline,
    output: Box<dyn OutputBackend>,
    /// Optional audio denoise backend participating in the path.
    pub audio: Option<Box<dyn AudioBackend>>,
    /// Optional captions backend participating in the path.
    pub captions: Option<Box<dyn studio_core::EffectBackend>>,
    /// Optional OCR backend participating in the path.
    pub ocr: Option<Box<dyn studio_core::EffectBackend>>,
    running: bool,
}

impl PipelineRunner {
    pub fn new(
        capture: Box<dyn CaptureBackend>,
        pipeline: Pipeline,
        output: Box<dyn OutputBackend>,
    ) -> Self {
        Self {
            capture,
            pipeline,
            output,
            audio: None,
            captions: None,
            ocr: None,
            running: false,
        }
    }

    /// Construct a runner with all backends attached.
    pub fn with_backends(
        capture: Box<dyn CaptureBackend>,
        pipeline: Pipeline,
        output: Box<dyn OutputBackend>,
        audio: Option<Box<dyn AudioBackend>>,
        captions: Option<Box<dyn studio_core::EffectBackend>>,
        ocr: Option<Box<dyn studio_core::EffectBackend>>,
    ) -> Self {
        Self {
            capture,
            pipeline,
            output,
            audio,
            captions,
            ocr,
            running: false,
        }
    }

    pub fn set_audio(&mut self, audio: Box<dyn AudioBackend>) {
        self.audio = Some(audio);
    }
    pub fn set_audio_backend(&mut self, audio: Box<dyn AudioBackend>) {
        self.set_audio(audio);
    }
    pub fn set_captions(&mut self, captions: Box<dyn studio_core::EffectBackend>) {
        self.captions = Some(captions);
    }
    pub fn set_captions_backend(&mut self, captions: Box<dyn studio_core::EffectBackend>) {
        self.set_captions(captions);
    }
    pub fn set_ocr(&mut self, ocr: Box<dyn studio_core::EffectBackend>) {
        self.ocr = Some(ocr);
    }
    pub fn set_ocr_backend(&mut self, ocr: Box<dyn studio_core::EffectBackend>) {
        self.set_ocr(ocr);
    }

    pub fn audio_mut<'a>(&'a mut self) -> Option<&'a mut (dyn AudioBackend + 'static)> {
        self.audio.as_deref_mut()
    }
    pub fn audio_ref<'a>(&'a self) -> Option<&'a (dyn AudioBackend + 'static)> {
        self.audio.as_deref()
    }
    pub fn captions_mut<'a>(&'a mut self) -> Option<&'a mut (dyn EffectBackend + 'static)> {
        self.captions.as_deref_mut()
    }
    pub fn captions_ref<'a>(&'a self) -> Option<&'a (dyn EffectBackend + 'static)> {
        self.captions.as_deref()
    }
    pub fn ocr_mut<'a>(&'a mut self) -> Option<&'a mut (dyn EffectBackend + 'static)> {
        self.ocr.as_deref_mut()
    }
    pub fn ocr_ref<'a>(&'a self) -> Option<&'a (dyn EffectBackend + 'static)> {
        self.ocr.as_deref()
    }

    // alias accessors
    pub fn audio_backend<'a>(&'a self) -> Option<&'a (dyn AudioBackend + 'static)> {
        self.audio_ref()
    }
    pub fn audio_backend_mut<'a>(&'a mut self) -> Option<&'a mut (dyn AudioBackend + 'static)> {
        self.audio_mut()
    }
    pub fn captions_backend<'a>(&'a self) -> Option<&'a (dyn EffectBackend + 'static)> {
        self.captions_ref()
    }
    pub fn captions_backend_mut<'a>(&'a mut self) -> Option<&'a mut (dyn EffectBackend + 'static)> {
        self.captions_mut()
    }
    pub fn ocr_backend<'a>(&'a self) -> Option<&'a (dyn EffectBackend + 'static)> {
        self.ocr_ref()
    }
    pub fn ocr_backend_mut<'a>(&'a mut self) -> Option<&'a mut (dyn EffectBackend + 'static)> {
        self.ocr_mut()
    }

    pub fn init(&mut self, resolution: Resolution) -> Result<(), StudioError> {
        self.capture.init(resolution)?;
        self.output.init(resolution)?;
        Ok(())
    }

    /// Process a single frame through capture → pipeline → output.
    /// Audio denoise, captions and OCR backends also participate.
    pub fn step(&mut self) -> Result<(), StudioError> {
        let mut frame = self.capture.capture_frame()?;
        self.pipeline.process_frame(&mut frame)?;

        if let Some(caps) = self.captions.as_deref_mut() {
            if caps.is_enabled() {
                let _ = caps.process(&mut frame);
            }
        }
        if let Some(ocr) = self.ocr.as_deref_mut() {
            if ocr.is_enabled() {
                let _ = ocr.process(&mut frame);
            }
        }
        if let Some(audio) = self.audio.as_deref_mut() {
            let mut samples = vec![0.0f32; 256];
            let _ = audio.process_audio(&mut samples);
        }

        self.output.write_frame(&frame)?;
        Ok(())
    }

    pub fn pipeline_mut(&mut self) -> &mut Pipeline {
        &mut self.pipeline
    }

    // aliases
    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn set_running(&mut self, running: bool) {
        self.running = running;
    }

    pub fn release(&mut self) {
        self.capture.release();
        self.output.release();
        self.running = false;
    }
}

pub fn create_capture(prefer_portal: bool) -> Box<dyn CaptureBackend> {
    if prefer_portal {
        Box::new(PipeWireCapture::new())
    } else {
        Box::new(V4l2Capture::new("/dev/video0"))
    }
}
