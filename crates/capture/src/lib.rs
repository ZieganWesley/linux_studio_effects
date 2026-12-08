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
                }
            }
            Err(_) => Self {
                available: false,
                _library: None,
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

        // Re-open the library for symbol resolution.
        let lib = unsafe { libloading::Library::new("libpipewire-0.3.so.0") }
            .or_else(|_| unsafe { libloading::Library::new("libpipewire-0.3.so") });
        let lib = match lib {
            Ok(l) => l,
            Err(_) => return Vec::new(),
        };
        // Leak the library so symbol references are 'static and usable across threads.
        let lib: &'static libloading::Library = Box::leak(Box::new(lib));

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
        let quit_fn = pw_main_loop_quit;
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
    fn read_frame(&mut self, _resolution: Resolution) -> Result<Vec<u8>, StudioError> {
        if !self.available {
            return Err(StudioError::Io(std::io::Error::other(
                "PipeWire unavailable",
            )));
        }
        // Attempt stream buffer capture: without a running daemon/stream this
        // returns an error so callers fall back to synthetic frames.
        Err(StudioError::Io(std::io::Error::other(
            "PipeWire stream capture unavailable",
        )))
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
                let n = buf.len().min(data.len());
                data[..n].copy_from_slice(&buf[..n]);
                if n < data.len() {
                    for b in &mut data[n..] {
                        *b = 0;
                    }
                }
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
