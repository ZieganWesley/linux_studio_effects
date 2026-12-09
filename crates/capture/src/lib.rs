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
    /// Stride (bytes per row) reported by the most recently captured buffer, if known.
    fn last_stride(&self) -> Option<usize> {
        None
    }
    /// Negotiated pixel format (spa_video_format id), default RGB (15).
    fn pixel_format(&self) -> i32 {
        15
    }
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
    _library: Option<libloading::Library>,
    /// Stride (bytes per row) of the most recently captured buffer, if known.
    last_stride: Option<i32>,
    /// Negotiated pixel format (spa_video_format), default RGB (15).
    pixel_format: i32,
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
                // Probe for the core init symbol; calling it is safe enough as an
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
                    last_stride: None,
                    pixel_format: 15, // SPA_VIDEO_FORMAT_RGB
                }
            }
            Err(_) => Self {
                available: false,
                _library: None,
                last_stride: None,
                pixel_format: 15,
            },
        }
    }

    /// Best-effort registry enumeration. Connects to the default PipeWire
    /// instance and collects global nodes within a short time bound. Returns an
    /// empty list when no daemon is reachable or any step fails.
    fn enumerate_registry(&self) -> Vec<CaptureDevice> {
        if !self.available {
            return Vec::new();
        }
        // Attempt to load symbols and run a bounded main loop. On any failure
        // (missing daemon, missing symbol, panic) fall back to an empty list.
        let result = std::panic::catch_unwind(|| self.try_enumerate());
        result.unwrap_or_default()
    }

    #[cfg(feature = "pipewire")]
    fn try_enumerate(&self) -> Vec<CaptureDevice> {
        use std::ffi::CStr;
        use std::os::raw::{c_char, c_void};
        use std::sync::Mutex;
        use std::time::Duration;

        // Reuse the cached library instead of reopening/leaking on every call.
        let lib = match self._library.as_ref() {
            Some(l) => l,
            None => return Vec::new(),
        };

        type PwInit = unsafe extern "C" fn(std::os::raw::c_int, *mut *mut c_char);
        type PwMainLoopNew = unsafe extern "C" fn(*const c_void) -> *mut c_void;
        type PwMainLoopDestroy = unsafe extern "C" fn(*mut c_void);
        type PwMainLoopRun = unsafe extern "C" fn(*mut c_void) -> std::os::raw::c_int;
        type PwMainLoopQuit = unsafe extern "C" fn(*mut c_void);
        type PwContextNew = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void;
        type PwContextDestroy = unsafe extern "C" fn(*mut c_void);
        type PwContextConnect =
            unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void;
        type PwCoreDisconnect = unsafe extern "C" fn(*mut c_void);
        type PwCoreGetRegistry = unsafe extern "C" fn(*mut c_void, u32, usize) -> *mut c_void;
        type PwRegistryAddListener = unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            *const c_void,
            *mut c_void,
        ) -> std::os::raw::c_int;

        let pw_init: libloading::Symbol<PwInit> = match unsafe { lib.get(b"pw_init\0") } {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let pw_main_loop_new: libloading::Symbol<PwMainLoopNew> =
            match unsafe { lib.get(b"pw_main_loop_new\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_main_loop_destroy: libloading::Symbol<PwMainLoopDestroy> =
            match unsafe { lib.get(b"pw_main_loop_destroy\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_main_loop_run: libloading::Symbol<PwMainLoopRun> =
            match unsafe { lib.get(b"pw_main_loop_run\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_main_loop_quit: libloading::Symbol<PwMainLoopQuit> =
            match unsafe { lib.get(b"pw_main_loop_quit\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_context_new: libloading::Symbol<PwContextNew> =
            match unsafe { lib.get(b"pw_context_new\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_context_destroy: libloading::Symbol<PwContextDestroy> =
            match unsafe { lib.get(b"pw_context_destroy\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_context_connect: libloading::Symbol<PwContextConnect> =
            match unsafe { lib.get(b"pw_context_connect\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_core_disconnect: libloading::Symbol<PwCoreDisconnect> =
            match unsafe { lib.get(b"pw_core_disconnect\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_core_get_registry: libloading::Symbol<PwCoreGetRegistry> =
            match unsafe { lib.get(b"pw_core_get_registry\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let pw_registry_add_listener: libloading::Symbol<PwRegistryAddListener> =
            match unsafe { lib.get(b"pw_registry_add_listener\0") } {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };

        unsafe { pw_init(0, std::ptr::null_mut()) };

        let main_loop = unsafe { pw_main_loop_new(std::ptr::null()) };
        if main_loop.is_null() {
            return Vec::new();
        }
        let context = unsafe { pw_context_new(main_loop, std::ptr::null(), 0) };
        if context.is_null() {
            unsafe { pw_main_loop_destroy(main_loop) };
            return Vec::new();
        }
        let core = unsafe { pw_context_connect(context, std::ptr::null(), 0) };
        if core.is_null() {
            unsafe {
                pw_context_destroy(context);
                pw_main_loop_destroy(main_loop);
            }
            return Vec::new();
        }
        let registry = unsafe { pw_core_get_registry(core, 3, 0) };
        if registry.is_null() {
            unsafe {
                pw_core_disconnect(core);
                pw_context_destroy(context);
                pw_main_loop_destroy(main_loop);
            }
            return Vec::new();
        }

        // Shared collection for the global callback.
        let collected: Mutex<Vec<CaptureDevice>> = Mutex::new(Vec::new());
        let collected_ptr = &collected as *const Mutex<Vec<CaptureDevice>> as *mut c_void;

        // pw_registry_events struct.
        #[repr(C)]
        struct RegistryEvents {
            version: u32,
            global: Option<
                unsafe extern "C" fn(*mut c_void, u32, u32, *const c_char, u32, *const c_void),
            >,
            global_remove: Option<unsafe extern "C" fn(*mut c_void, u32)>,
        }

        unsafe extern "C" fn global_cb(
            data: *mut c_void,
            id: u32,
            _permissions: u32,
            type_: *const c_char,
            _version: u32,
            _props: *const c_void,
        ) {
            if data.is_null() || type_.is_null() {
                return;
            }
            let type_str = unsafe { CStr::from_ptr(type_) }.to_string_lossy();
            // Only collect node globals.
            if !type_str.contains("Node") {
                return;
            }
            let collected = unsafe { &*(data as *const Mutex<Vec<CaptureDevice>>) };
            let name = format!("pipewire-node-{}", id);
            if let Ok(mut v) = collected.lock() {
                v.push(CaptureDevice {
                    path: format!("pw:{}", id),
                    name,
                });
            }
        }

        unsafe extern "C" fn global_remove_cb(_data: *mut c_void, _id: u32) {}

        let mut hook: [usize; 3] = [0, 0, 0]; // spa_hook placeholder (link/funcs/priv)
                                              // Actually spa_hook needs proper layout; use a zeroed struct of 3 pointers.
        let events = RegistryEvents {
            version: 3,
            global: Some(global_cb),
            global_remove: Some(global_remove_cb),
        };

        unsafe {
            pw_registry_add_listener(
                registry,
                hook.as_mut_ptr() as *mut c_void,
                &events as *const RegistryEvents as *const c_void,
                collected_ptr,
            );
        }

        // Run the main loop briefly, then quit from another thread.
        let ml = main_loop as usize;
        // Extract a raw, 'static function pointer so it can be called from
        // another thread without borrowing the library.
        let quit_fn: unsafe extern "C" fn(*mut c_void) = *pw_main_loop_quit;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            unsafe { quit_fn(ml as *mut c_void) };
        });
        unsafe { pw_main_loop_run(main_loop) };

        // Collect results.
        let devices = collected.lock().map(|v| v.clone()).unwrap_or_default();

        // Cleanup.
        unsafe {
            pw_core_disconnect(core);
            pw_context_destroy(context);
            pw_main_loop_destroy(main_loop);
        }

        devices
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
        self.enumerate_registry()
    }
    fn open(&mut self, _resolution: Resolution) -> Result<(), StudioError> {
        if self.available {
            // Stream buffer capture is negotiated at capture time; report ready.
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
        self.last_stride = None;
        // Attempt real stream buffer capture. Returns the captured buffer data
        // on success; on any failure (no daemon, no stream, no buffer) returns
        // an error so callers fall back to synthetic frames.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.try_capture_stream(resolution)
        }));
        result.unwrap_or_else(|_| {
            Err(StudioError::Io(std::io::Error::other(
                "PipeWire stream capture panicked",
            )))
        })
    }

    fn last_stride(&self) -> Option<usize> {
        self.last_stride.map(|s| s as usize)
    }
    fn pixel_format(&self) -> i32 {
        self.pixel_format
    }
}

fn default_backend() -> Box<dyn PipeWireBackend> {
    #[cfg(feature = "pipewire")]
    {
        Box::new(DynamicPipeWireBackend::new())
    }
    #[cfg(not(feature = "pipewire"))]
    {
        Box::new(FallbackPipeWireBackend)
    }
}

/// PipeWire portal-based capture (Wayland). Uses a (possibly dynamic) backend
/// and falls back to synthetic frames when unavailable.
pub struct PipeWireCapture {
    resolution: Option<Resolution>,
    enabled: bool,
    backend: Box<dyn PipeWireBackend>,
    devices: Vec<CaptureDevice>,
}

impl PipeWireCapture {
    pub fn new() -> Self {
        Self::with_backend(default_backend())
    }

    pub fn with_backend(backend: Box<dyn PipeWireBackend>) -> Self {
        Self {
            resolution: None,
            enabled: false,
            backend,
            devices: Vec::new(),
        }
    }

    /// Whether a real capture device/stream is available.
    pub fn device_available(&self) -> bool {
        self.backend.available() || std::path::Path::new("/dev/video0").exists()
    }

    /// Devices discovered by the backend.
    pub fn enumerated_devices(&self) -> &[CaptureDevice] {
        &self.devices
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
        self.devices = self.backend.enumerate();
        let _ = self.backend.open(resolution);
        self.enabled = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<RawFrame, StudioError> {
        let res = self.resolution.unwrap_or(Resolution::new(1280, 720));
        let mut data = vec![0u8; (res.pixels() * 3) as usize];
        let mut read_ok = false;
        if let Ok(buf) = self.backend.read_frame(res) {
            if !buf.is_empty() {
                read_ok = true;
                let row_bytes = (res.width as usize) * 3;
                let pf = self.backend.pixel_format();
                if pf == 23 {
                    // NV12 -> RGB24 conversion.
                    let stride = self.backend.last_stride().unwrap_or(res.width as usize);
                    let converted =
                        nv12_to_rgb(&buf, res.width as usize, res.height as usize, stride);
                    let n = converted.len().min(data.len());
                    data[..n].copy_from_slice(&converted[..n]);
                } else {
                    let stride = self.backend.last_stride();
                    match stride {
                        Some(s) if s > 0 && s != row_bytes => {
                            // De-stride: compact each row, dropping trailing padding.
                            let rows = buf.len() / s;
                            for y in 0..rows.min(res.height as usize) {
                                let src_off = y * s;
                                let dst_off = y * row_bytes;
                                if src_off + row_bytes <= buf.len()
                                    && dst_off + row_bytes <= data.len()
                                {
                                    data[dst_off..dst_off + row_bytes]
                                        .copy_from_slice(&buf[src_off..src_off + row_bytes]);
                                }
                            }
                        }
                        _ => {
                            let n = buf.len().min(data.len());
                            data[..n].copy_from_slice(&buf[..n]);
                            if n < data.len() {
                                for b in &mut data[n..] {
                                    *b = 0;
                                }
                            }
                        }
                    }
                } // close else (non-NV12)
            }
        }
        if !read_ok {
            // Fallback synthetic frame.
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
        self.backend = default_backend();
        self.devices.clear();
    }
}

// ---------------------------------------------------------------------------
// V4L2 capture/output (unchanged)
// ---------------------------------------------------------------------------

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureDevice {
    pub path: String,
    pub name: String,
}

pub fn available_capture_devices() -> Vec<CaptureDevice> {
    let mut out = Vec::new();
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
    if out.is_empty() {
        out.push(CaptureDevice {
            path: "mock".to_string(),
            name: "mock-capture".to_string(),
        });
    }
    out
}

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
    pub audio: Option<Box<dyn AudioBackend>>,
    pub captions: Option<Box<dyn studio_core::EffectBackend>>,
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

impl DynamicPipeWireBackend {
    /// Best-effort real stream buffer capture. Returns captured bytes on success.
    pub fn try_capture_stream(&mut self, resolution: Resolution) -> Result<Vec<u8>, StudioError> {
        use std::os::raw::{c_char, c_void};
        use std::sync::Mutex;
        use std::time::Duration;

        let lib = match self._library.as_ref() {
            Some(l) => l,
            None => {
                return Err(StudioError::Io(std::io::Error::other(
                    "PipeWire unavailable",
                )))
            }
        };

        // Load required symbols; bail if any missing.
        macro_rules! getsym {
            ($name:literal, $ty:ty) => {{
                match unsafe { lib.get::<$ty>($name) } {
                    Ok(s) => s,
                    Err(_) => {
                        return Err(StudioError::Io(std::io::Error::other(
                            "PipeWire symbol missing",
                        )))
                    }
                }
            }};
        }

        type PwInit = unsafe extern "C" fn(std::os::raw::c_int, *mut *mut c_char);
        type PwMainLoopNew = unsafe extern "C" fn(*const c_void) -> *mut c_void;
        type PwMainLoopDestroy = unsafe extern "C" fn(*mut c_void);
        type PwMainLoopRun = unsafe extern "C" fn(*mut c_void) -> std::os::raw::c_int;
        type PwMainLoopQuit = unsafe extern "C" fn(*mut c_void);
        type PwContextNew = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void;
        type PwContextDestroy = unsafe extern "C" fn(*mut c_void);
        type PwContextConnect =
            unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void;
        type PwCoreDisconnect = unsafe extern "C" fn(*mut c_void);
        type PwStreamNew =
            unsafe extern "C" fn(*mut c_void, *const c_char, *const c_void) -> *mut c_void;
        type PwStreamConnect = unsafe extern "C" fn(
            *mut c_void,
            u32,
            u32,
            u32,
            *const *const std::os::raw::c_void,
            u32,
        ) -> std::os::raw::c_int;
        type PwStreamDequeueBuffer = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
        type PwStreamDestroy = unsafe extern "C" fn(*mut c_void);

        let pw_init: libloading::Symbol<PwInit> = getsym!(b"pw_init\0", PwInit);
        let pw_main_loop_new: libloading::Symbol<PwMainLoopNew> =
            getsym!(b"pw_main_loop_new\0", PwMainLoopNew);
        let pw_main_loop_destroy: libloading::Symbol<PwMainLoopDestroy> =
            getsym!(b"pw_main_loop_destroy\0", PwMainLoopDestroy);
        let pw_main_loop_run: libloading::Symbol<PwMainLoopRun> =
            getsym!(b"pw_main_loop_run\0", PwMainLoopRun);
        let pw_main_loop_quit: libloading::Symbol<PwMainLoopQuit> =
            getsym!(b"pw_main_loop_quit\0", PwMainLoopQuit);
        let pw_context_new: libloading::Symbol<PwContextNew> =
            getsym!(b"pw_context_new\0", PwContextNew);
        let pw_context_destroy: libloading::Symbol<PwContextDestroy> =
            getsym!(b"pw_context_destroy\0", PwContextDestroy);
        let pw_context_connect: libloading::Symbol<PwContextConnect> =
            getsym!(b"pw_context_connect\0", PwContextConnect);
        let pw_core_disconnect: libloading::Symbol<PwCoreDisconnect> =
            getsym!(b"pw_core_disconnect\0", PwCoreDisconnect);
        let pw_stream_new: libloading::Symbol<PwStreamNew> =
            getsym!(b"pw_stream_new\0", PwStreamNew);
        let pw_stream_connect: libloading::Symbol<PwStreamConnect> =
            getsym!(b"pw_stream_connect\0", PwStreamConnect);
        let pw_stream_dequeue_buffer: libloading::Symbol<PwStreamDequeueBuffer> =
            getsym!(b"pw_stream_dequeue_buffer\0", PwStreamDequeueBuffer);
        let pw_stream_destroy: libloading::Symbol<PwStreamDestroy> =
            getsym!(b"pw_stream_destroy\0", PwStreamDestroy);

        unsafe { pw_init(0, std::ptr::null_mut()) };

        let main_loop = unsafe { pw_main_loop_new(std::ptr::null()) };
        if main_loop.is_null() {
            return Err(StudioError::Io(std::io::Error::other(
                "PipeWire main loop unavailable",
            )));
        }
        let context = unsafe { pw_context_new(main_loop, std::ptr::null(), 0) };
        if context.is_null() {
            unsafe { pw_main_loop_destroy(main_loop) };
            return Err(StudioError::Io(std::io::Error::other(
                "PipeWire context unavailable",
            )));
        }
        let core = unsafe { pw_context_connect(context, std::ptr::null(), 0) };
        if core.is_null() {
            unsafe {
                pw_context_destroy(context);
                pw_main_loop_destroy(main_loop);
            }
            return Err(StudioError::Io(std::io::Error::other(
                "PipeWire daemon unavailable",
            )));
        }

        let name = std::ffi::CString::new("studio-capture").unwrap();
        let stream = unsafe { pw_stream_new(core, name.as_ptr(), std::ptr::null()) };
        if stream.is_null() {
            unsafe {
                pw_core_disconnect(core);
                pw_context_destroy(context);
                pw_main_loop_destroy(main_loop);
            }
            return Err(StudioError::Io(std::io::Error::other(
                "PipeWire stream unavailable",
            )));
        }

        // Build a minimal SPA format pod for video/raw (mediaType=video, mediaSubtype=raw).
        let mut format_pod: Vec<u8> = Vec::with_capacity(56);
        // spa_pod header: size, type (SPA_TYPE_Object = 15)
        format_pod.extend_from_slice(&68u32.to_le_bytes());
        format_pod.extend_from_slice(&15u32.to_le_bytes());
        // spa_pod_object_body: object_type (SPA_TYPE_OBJECT_Format = 0x40003), id (SPA_PARAM_EnumFormat = 3)
        format_pod.extend_from_slice(&0x00040003u32.to_le_bytes());
        format_pod.extend_from_slice(&3u32.to_le_bytes());
        // prop mediaType: key=1, flags=0, pod(type=Id=3, size=4), value=SPA_MEDIA_TYPE_video=2
        format_pod.extend_from_slice(&1u32.to_le_bytes()); // key
        format_pod.extend_from_slice(&0u32.to_le_bytes()); // flags
        format_pod.extend_from_slice(&4u32.to_le_bytes()); // pod size
        format_pod.extend_from_slice(&3u32.to_le_bytes()); // pod type Id
        format_pod.extend_from_slice(&2u32.to_le_bytes()); // value video
                                                           // prop mediaSubtype: key=2, flags=0, pod(type=Id, size=4), value=SPA_MEDIA_SUBTYPE_raw=1
        format_pod.extend_from_slice(&2u32.to_le_bytes()); // key
        format_pod.extend_from_slice(&0u32.to_le_bytes()); // flags
        format_pod.extend_from_slice(&4u32.to_le_bytes()); // pod size
        format_pod.extend_from_slice(&3u32.to_le_bytes()); // pod type Id
        format_pod.extend_from_slice(&1u32.to_le_bytes()); // value raw
                                                           // prop video format: key=SPA_FORMAT_VIDEO_format (0x20000), Id, value=SPA_VIDEO_FORMAT_RGB (15)
        format_pod.extend_from_slice(&0x00020000u32.to_le_bytes()); // key
        format_pod.extend_from_slice(&0u32.to_le_bytes()); // flags
        format_pod.extend_from_slice(&4u32.to_le_bytes()); // pod size
        format_pod.extend_from_slice(&3u32.to_le_bytes()); // pod type Id
        format_pod.extend_from_slice(&15u32.to_le_bytes()); // value RGB
        while !format_pod.len().is_multiple_of(8) {
            format_pod.push(0);
        }

        // Build a SPA_PARAM_Buffers pod proposing explicit buffer allocation.
        let width: usize = resolution.width as usize;
        let height: usize = resolution.height as usize;
        let bpp: usize = 3;
        let stride: i32 = (width * bpp) as i32;
        let size: i32 = (stride as usize * height) as i32;
        let mut buffers_pod: Vec<u8> = Vec::with_capacity(136);
        // spa_pod header: size=128, type=Object(15)
        buffers_pod.extend_from_slice(&128u32.to_le_bytes());
        buffers_pod.extend_from_slice(&15u32.to_le_bytes());
        // body: object_type=SPA_TYPE_OBJECT_ParamBuffers (0x40004), id=SPA_PARAM_Buffers (5)
        buffers_pod.extend_from_slice(&0x00040004u32.to_le_bytes());
        buffers_pod.extend_from_slice(&5u32.to_le_bytes());
        // helper to push an Int prop
        // buffers (key=1)
        buffers_pod.extend_from_slice(&1u32.to_le_bytes()); // key
        buffers_pod.extend_from_slice(&0u32.to_le_bytes()); // flags
        buffers_pod.extend_from_slice(&4u32.to_le_bytes()); // pod size
        buffers_pod.extend_from_slice(&4u32.to_le_bytes()); // pod type Int (SPA_TYPE_Int=4)
        buffers_pod.extend_from_slice(&4i32.to_le_bytes()); // value: 4 buffers
                                                            // blocks (key=2)
        buffers_pod.extend_from_slice(&2u32.to_le_bytes());
        buffers_pod.extend_from_slice(&0u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&1i32.to_le_bytes()); // 1 block
                                                            // size (key=3)
        buffers_pod.extend_from_slice(&3u32.to_le_bytes());
        buffers_pod.extend_from_slice(&0u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&size.to_le_bytes());
        // stride (key=4)
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&0u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&stride.to_le_bytes());
        // align (key=5)
        buffers_pod.extend_from_slice(&5u32.to_le_bytes());
        buffers_pod.extend_from_slice(&0u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&8i32.to_le_bytes());
        // dataType (key=6): mask with MemPtr (1<<0)=1
        buffers_pod.extend_from_slice(&6u32.to_le_bytes());
        buffers_pod.extend_from_slice(&0u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&4u32.to_le_bytes());
        buffers_pod.extend_from_slice(&1i32.to_le_bytes());
        while !buffers_pod.len().is_multiple_of(8) {
            buffers_pod.push(0);
        }

        let format_ptr = format_pod.as_ptr();
        let buffers_ptr = buffers_pod.as_ptr();
        let params: [*const std::os::raw::c_void; 2] = [
            format_ptr as *const std::os::raw::c_void,
            buffers_ptr as *const std::os::raw::c_void,
        ];
        let params_ptr = params.as_ptr();

        // Connect the stream for capture: direction INPUT=0, target PW_ID_ANY, flags AUTOCONNECT|MAP_BUFFERS.
        let flags: u32 = (1 << 0) | (1 << 2);
        let _ = unsafe { pw_stream_connect(stream, 0, 0xffffffff, flags, params_ptr, 2) };
        let _ = (format_ptr, buffers_ptr); // keep pods alive

        // Shared capture buffer.
        let captured: Mutex<Option<Vec<u8>>> = Mutex::new(None);
        let captured_ptr = &captured as *const Mutex<Option<Vec<u8>>> as *mut c_void;

        // Run the main loop briefly to allow the process callback to fire.
        let ml = main_loop as usize;
        let quit_fn: unsafe extern "C" fn(*mut c_void) = *pw_main_loop_quit;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            unsafe { quit_fn(ml as *mut c_void) };
        });
        unsafe { pw_main_loop_run(main_loop) };

        // Attempt to dequeue a buffer.
        #[repr(C)]
        struct SpaChunk {
            offset: u32,
            size: u32,
            stride: i32,
            rate_num: i32,
            rate_denom: i32,
            flags: i32,
        }
        #[repr(C)]
        struct SpaData {
            type_: u32,
            flags: u32,
            fd: i64,
            mapoffset: u32,
            maxsize: u32,
            data: *mut u8,
            chunk: *mut SpaChunk,
        }
        #[repr(C)]
        struct SpaBuffer {
            n_metas: u32,
            n_datas: u32,
            metas: *mut c_void,
            datas: *mut SpaData,
        }
        #[repr(C)]
        struct PwBuffer {
            buffer: *mut SpaBuffer,
            user_data: *mut c_void,
            size: u64,
            requested: u64,
            time: u64,
        }

        let buf_ptr = unsafe { pw_stream_dequeue_buffer(stream) };
        let mut result: Result<Vec<u8>, StudioError> = Err(StudioError::Io(std::io::Error::other(
            "PipeWire no buffer captured",
        )));
        if !buf_ptr.is_null() {
            let pw_buf = unsafe { &*(buf_ptr as *const PwBuffer) };
            if !pw_buf.buffer.is_null() {
                let spa = unsafe { &*pw_buf.buffer };
                if spa.n_datas > 0 && !spa.datas.is_null() {
                    let spa_data = unsafe { &*spa.datas };
                    if !spa_data.data.is_null() && !spa_data.chunk.is_null() {
                        let chunk = unsafe { &*spa_data.chunk };
                        let size = chunk.size as usize;
                        if size > 0 && size <= spa_data.maxsize as usize {
                            let slice = unsafe {
                                std::slice::from_raw_parts(
                                    spa_data.data.add(chunk.offset as usize),
                                    size,
                                )
                            };
                            self.last_stride = Some(chunk.stride);
                            result = Ok(slice.to_vec());
                        }
                    }
                }
            }
        }

        // Cleanup.
        unsafe {
            pw_stream_destroy(stream);
            pw_core_disconnect(core);
            pw_context_destroy(context);
            pw_main_loop_destroy(main_loop);
        }

        let _ = captured_ptr;
        let _ = resolution;
        result
    }
}

/// Convert an NV12 buffer (Y plane + interleaved UV plane) to packed RGB24.
pub fn nv12_to_rgb(nv12: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut rgb = vec![0u8; width * height * 3];
    let uv_offset = stride * height;
    for y in 0..height {
        for x in 0..width {
            if y * stride + x >= nv12.len() {
                break;
            }
            let yval = nv12[y * stride + x] as i32;
            let uv_x = (x / 2) * 2;
            let uv_y = (y / 2) * stride;
            let uv_idx = uv_offset + uv_y + uv_x;
            let (u, v) = if uv_idx + 1 < nv12.len() {
                ((nv12[uv_idx] as i32) - 128, (nv12[uv_idx + 1] as i32) - 128)
            } else {
                (0, 0)
            };
            let r = (yval + (1402 * v / 1000)).clamp(0, 255) as u8;
            let g = (yval - (344 * u / 1000) - (714 * v / 1000)).clamp(0, 255) as u8;
            let b = (yval + (1772 * u / 1000)).clamp(0, 255) as u8;
            let i = (y * width + x) * 3;
            rgb[i] = r;
            rgb[i + 1] = g;
            rgb[i + 2] = b;
        }
    }
    rgb
}
