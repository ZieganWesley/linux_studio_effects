//! Camera capture & virtual camera output backends.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use studio_core::{
    AudioBackend, CaptureBackend, EffectBackend, OutputBackend, Pipeline, RawFrame, Resolution,
    StudioError,
};
use tracing::info;

// SPA video format ids (spa_video_format).
pub const SPA_VIDEO_FORMAT_UNKNOWN: i32 = 0;
pub const SPA_VIDEO_FORMAT_I420: i32 = 2;
pub const SPA_VIDEO_FORMAT_YV12: i32 = 3;
pub const SPA_VIDEO_FORMAT_YUY2: i32 = 4;
pub const SPA_VIDEO_FORMAT_UYVY: i32 = 5;
pub const SPA_VIDEO_FORMAT_RGB: i32 = 15;
pub const SPA_VIDEO_FORMAT_BGR: i32 = 16;
pub const SPA_VIDEO_FORMAT_NV12: i32 = 23;
pub const SPA_VIDEO_FORMAT_NV21: i32 = 24;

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
    /// Negotiated pixel format (spa_video_format id), 0 if unknown.
    fn pixel_format(&self) -> i32 {
        0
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
    /// Negotiated pixel format (spa_video_format), 0 if unknown.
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
                    pixel_format: 0, // unknown until negotiated
                }
            }
            Err(_) => Self {
                available: false,
                _library: None,
                last_stride: None,
                pixel_format: 0,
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
        type PwMainLoopGetLoop = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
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
        let pw_main_loop_get_loop: Option<libloading::Symbol<PwMainLoopGetLoop>> =
            unsafe { lib.get(b"pw_main_loop_get_loop\0").ok() };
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
        let loop_ptr = match &pw_main_loop_get_loop {
            Some(f) => unsafe { f(main_loop) },
            None => main_loop,
        };
        let context = unsafe { pw_context_new(loop_ptr, std::ptr::null(), 0) };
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

        let mut hook: [usize; 4] = [0, 0, 0, 0]; // spa_hook: 2-ptr list + funcs + priv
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
                let width = res.width as usize;
                let height = res.height as usize;
                let pf = self.backend.pixel_format();
                let stride = match self.backend.last_stride() {
                    Some(s) if s > 0 => s,
                    _ => match pf {
                        SPA_VIDEO_FORMAT_YUY2 | SPA_VIDEO_FORMAT_UYVY => width * 2,
                        SPA_VIDEO_FORMAT_BGR | SPA_VIDEO_FORMAT_RGB => width * 3,
                        _ => width * 3,
                    },
                };
                let converted = convert_frame_to_rgb(&buf, width, height, stride, pf);
                let n = converted.len().min(data.len());
                data[..n].copy_from_slice(&converted[..n]);
                if n < data.len() {
                    for b in &mut data[n..] {
                        *b = 0;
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
// V4L2 capture (mmap + DQBUF/QBUF) with safe fallback
// ---------------------------------------------------------------------------

const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const V4L2_BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
const V4L2_MEMORY_MMAP: u32 = 1;
const V4L2_FIELD_ANY: u32 = 0;
const V4L2_PIX_FMT_RGB24: u32 = 0x33424752; // "RGB3"
const V4L2_PIX_FMT_BGR24: u32 = 0x33524742; // "BGR3"
const V4L2_PIX_FMT_YUYV: u32 = 0x56595559; // "YUYV"
const V4L2_PIX_FMT_UYVY: u32 = 0x59565955; // "UYVY"
const V4L2_PIX_FMT_NV12: u32 = 0x3231564E; // "NV12"

// ioctl numbers (x86_64)
const VIDIOC_QUERYCAP: libc::c_ulong = 0x80685600;
const VIDIOC_G_FMT: libc::c_ulong = 0xC0D05604;
const V4L2_CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
const V4L2_CAP_DEVICE_CAPS: u32 = 0x8000_0000;

#[repr(C)]
struct V4l2Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}
const VIDIOC_S_FMT: libc::c_ulong = 0xC0D05605;
const VIDIOC_REQBUFS: libc::c_ulong = 0xC0145608;
const VIDIOC_QUERYBUF: libc::c_ulong = 0xC0585609;
const VIDIOC_QBUF: libc::c_ulong = 0xC058560F;
const VIDIOC_DQBUF: libc::c_ulong = 0xC0585611;
const VIDIOC_STREAMON: libc::c_ulong = 0x40045612;
const VIDIOC_STREAMOFF: libc::c_ulong = 0x40045613;

#[repr(C)]
struct V4l2PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
struct V4l2Format {
    type_: u32,
    fmt: V4l2PixFormat,
    _pad: [u8; 208 - 4 - 48],
}

#[repr(C)]
struct V4l2RequestBuffers {
    count: u32,
    type_: u32,
    memory: u32,
    capabilities: u32,
    flags: u8,
    reserved: [u8; 3],
}

#[repr(C)]
struct V4l2Timeval {
    sec: libc::c_long,
    usec: libc::c_long,
}

#[repr(C)]
struct V4l2Buffer {
    index: u32,
    type_: u32,
    bytesused: u32,
    flags: u32,
    field: u32,
    timestamp: V4l2Timeval,
    timecode: [u8; 16],
    sequence: u32,
    memory: u32,
    m_offset: u64, // union: offset for MMAP
    length: u32,
    reserved2: u32,
    reserved: u32,
    _pad: [u8; 4],
}

struct MmapBuffer {
    ptr: *mut u8,
    length: usize,
}
unsafe impl Send for MmapBuffer {}

// Compile-time validation of V4L2 struct layouts and ioctl numbers against the
// encoding used by the kernel headers (sizes verified on this platform).
const _: () = assert!(std::mem::size_of::<V4l2Buffer>() == 88);
const _: () = assert!(std::mem::size_of::<V4l2Format>() == 208);
const _: () = assert!(std::mem::size_of::<V4l2RequestBuffers>() == 20);

const fn v4l2_ioc(dir: u32, ty: u8, nr: u8, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | (nr as u32)
}

const _: () = assert!(
    VIDIOC_QUERYBUF == v4l2_ioc(3, b'V', 9, std::mem::size_of::<V4l2Buffer>()) as libc::c_ulong
);
const _: () = assert!(
    VIDIOC_QBUF == v4l2_ioc(3, b'V', 15, std::mem::size_of::<V4l2Buffer>()) as libc::c_ulong
);
const _: () = assert!(
    VIDIOC_DQBUF == v4l2_ioc(3, b'V', 17, std::mem::size_of::<V4l2Buffer>()) as libc::c_ulong
);

pub struct V4l2Capture {
    device_path: String,
    resolution: Option<Resolution>,
    negotiated_resolution: Option<Resolution>,
    bytesperline: u32,
    last_good_frame: Option<Vec<u8>>,
    enabled: bool,
    // mmap path state
    fd: Option<i32>,
    buffers: Vec<MmapBuffer>,
    streaming: bool,
    // fallback file
    device: Option<File>,
    // negotiated pixel format
    pixel_format: u32,
}

impl V4l2Capture {
    pub fn new(device_path: &str) -> Self {
        Self {
            device_path: device_path.to_string(),
            resolution: None,
            negotiated_resolution: None,
            bytesperline: 0,
            last_good_frame: None,
            enabled: false,
            fd: None,
            buffers: Vec::new(),
            streaming: false,
            device: None,
            pixel_format: V4L2_PIX_FMT_RGB24,
        }
    }

    pub fn device_available(&self) -> bool {
        std::path::Path::new(&self.device_path).exists()
    }

    /// Try to set up mmap capture. Returns Ok(()) on success.
    fn setup_mmap(&mut self, resolution: Resolution) -> Result<(), StudioError> {
        let cpath = std::ffi::CString::new(self.device_path.as_str())
            .map_err(|_| StudioError::Io(std::io::Error::other("bad path")))?;
        let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK) };
        if fd < 0 {
            return Err(StudioError::Io(std::io::Error::last_os_error()));
        }
        self.fd = Some(fd);

        // Validate layouts at runtime as well (defensive).
        if std::mem::size_of::<V4l2Buffer>() != 88
            || std::mem::size_of::<V4l2Format>() != 208
            || std::mem::size_of::<V4l2RequestBuffers>() != 20
        {
            self.teardown_mmap();
            return Err(StudioError::Io(std::io::Error::other(
                "v4l2 layout mismatch",
            )));
        }

        // Try uncompressed formats in order: (res, YUYV) -> (res, RGB24) -> (640x480, YUYV)
        let is_supported_pixfmt = |pf: u32| {
            matches!(
                pf,
                V4L2_PIX_FMT_RGB24
                    | V4L2_PIX_FMT_BGR24
                    | V4L2_PIX_FMT_YUYV
                    | V4L2_PIX_FMT_UYVY
                    | V4L2_PIX_FMT_NV12
            )
        };
        let attempts = [
            (resolution.width, resolution.height, V4L2_PIX_FMT_YUYV),
            (resolution.width, resolution.height, V4L2_PIX_FMT_RGB24),
            (640, 480, V4L2_PIX_FMT_YUYV),
        ];
        let mut negotiated_fmt: Option<V4l2Format> = None;
        for (w, h, pf) in attempts {
            let mut fmt: V4l2Format = unsafe { std::mem::zeroed() };
            fmt.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
            fmt.fmt.width = w;
            fmt.fmt.height = h;
            fmt.fmt.pixelformat = pf;
            fmt.fmt.field = V4L2_FIELD_ANY;
            let r = unsafe { libc::ioctl(fd, VIDIOC_S_FMT, &mut fmt as *mut _) };
            if r >= 0 && is_supported_pixfmt(fmt.fmt.pixelformat) {
                negotiated_fmt = Some(fmt);
                break;
            }
        }
        let fmt = match negotiated_fmt {
            Some(f) => f,
            None => {
                self.teardown_mmap();
                return Err(StudioError::Io(std::io::Error::other(
                    "unsupported v4l2 pixel format (no YUYV/RGB24/NV12/UYVY mode)",
                )));
            }
        };
        let pixfmt = fmt.fmt.pixelformat;
        self.negotiated_resolution = Some(Resolution::new(
            fmt.fmt.width.max(1),
            fmt.fmt.height.max(1),
        ));
        self.bytesperline = fmt.fmt.bytesperline;

        // Request buffers
        let mut req: V4l2RequestBuffers = unsafe { std::mem::zeroed() };
        req.count = 4;
        req.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        req.memory = V4L2_MEMORY_MMAP;
        let r = unsafe { libc::ioctl(fd, VIDIOC_REQBUFS, &mut req as *mut _) };
        if r < 0 || req.count == 0 {
            self.teardown_mmap();
            return Err(StudioError::Io(std::io::Error::last_os_error()));
        }

        // Query + mmap + QBUF each buffer
        for i in 0..req.count {
            let mut buf: V4l2Buffer = unsafe { std::mem::zeroed() };
            buf.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
            buf.memory = V4L2_MEMORY_MMAP;
            buf.index = i;
            let r = unsafe { libc::ioctl(fd, VIDIOC_QUERYBUF, &mut buf as *mut _) };
            if r < 0 {
                self.teardown_mmap();
                return Err(StudioError::Io(std::io::Error::last_os_error()));
            }
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    buf.length as usize,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    fd,
                    buf.m_offset as libc::off_t,
                )
            };
            if ptr == libc::MAP_FAILED {
                self.teardown_mmap();
                return Err(StudioError::Io(std::io::Error::last_os_error()));
            }
            self.buffers.push(MmapBuffer {
                ptr: ptr as *mut u8,
                length: buf.length as usize,
            });

            // QBUF
            let mut q = buf;
            let rq = unsafe { libc::ioctl(fd, VIDIOC_QBUF, &mut q as *mut _) };
            if rq < 0 {
                self.teardown_mmap();
                return Err(StudioError::Io(std::io::Error::last_os_error()));
            }
        }

        // Stream on
        let mut typ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        let r = unsafe { libc::ioctl(fd, VIDIOC_STREAMON, &mut typ as *mut _) };
        if r < 0 {
            self.teardown_mmap();
            return Err(StudioError::Io(std::io::Error::last_os_error()));
        }
        self.streaming = true;
        self.pixel_format = pixfmt;
        Ok(())
    }

    fn teardown_mmap(&mut self) {
        if self.streaming {
            if let Some(fd) = self.fd {
                let mut typ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
                unsafe { libc::ioctl(fd, VIDIOC_STREAMOFF, &mut typ as *mut _) };
            }
            self.streaming = false;
        }
        for b in &self.buffers {
            if !b.ptr.is_null() && b.length > 0 {
                unsafe { libc::munmap(b.ptr as *mut _, b.length) };
            }
        }
        self.buffers.clear();
        if let Some(fd) = self.fd.take() {
            unsafe { libc::close(fd) };
        }
    }

    /// Capture a frame from mmap buffers; returns RGB24 data.
    fn capture_mmap_frame(&mut self, resolution: Resolution) -> Option<Vec<u8>> {
        let fd = self.fd?;
        let mut buf: V4l2Buffer = unsafe { std::mem::zeroed() };
        buf.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        buf.memory = V4L2_MEMORY_MMAP;
        let mut r = unsafe { libc::ioctl(fd, VIDIOC_DQBUF, &mut buf as *mut _) };
        if r < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EAGAIN) {
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let pr = unsafe { libc::poll(&mut pfd, 1, 50) };
                if pr > 0 && (pfd.revents & libc::POLLIN) != 0 {
                    buf = unsafe { std::mem::zeroed() };
                    buf.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
                    buf.memory = V4L2_MEMORY_MMAP;
                    r = unsafe { libc::ioctl(fd, VIDIOC_DQBUF, &mut buf as *mut _) };
                }
            }
            if r < 0 {
                return None;
            }
        }

        let idx = buf.index as usize;
        if idx >= self.buffers.len() {
            let mut q = buf;
            unsafe { libc::ioctl(fd, VIDIOC_QBUF, &mut q as *mut _) };
            return None;
        }

        let b = &self.buffers[idx];
        let used = (buf.bytesused as usize).min(b.length);
        let neg = self.negotiated_resolution.unwrap_or(resolution);
        let nw = neg.width as usize;
        let nh = neg.height as usize;

        let decoded = if b.ptr.is_null() || used == 0 || nw == 0 || nh == 0 {
            None
        } else {
            let src = unsafe { std::slice::from_raw_parts(b.ptr, used) };
            match self.pixel_format {
                V4L2_PIX_FMT_YUYV => {
                    let stride = (self.bytesperline as usize).max(nw * 2);
                    if src.len() >= nh * nw * 2 {
                        Some(yuy2_to_rgb(src, nw, nh, stride))
                    } else {
                        None
                    }
                }
                V4L2_PIX_FMT_UYVY => {
                    let stride = (self.bytesperline as usize).max(nw * 2);
                    if src.len() >= nh * nw * 2 {
                        Some(uyvy_to_rgb(src, nw, nh, stride))
                    } else {
                        None
                    }
                }
                V4L2_PIX_FMT_NV12 => {
                    let stride = (self.bytesperline as usize).max(nw);
                    if src.len() >= (nw * nh * 3) / 2 {
                        Some(nv12_to_rgb(src, nw, nh, stride))
                    } else {
                        None
                    }
                }
                V4L2_PIX_FMT_RGB24 => {
                    let stride = (self.bytesperline as usize).max(nw * 3);
                    if src.len() >= nh * nw * 3 {
                        Some(destride_rgb(src, nw, nh, stride))
                    } else {
                        None
                    }
                }
                V4L2_PIX_FMT_BGR24 => {
                    let stride = (self.bytesperline as usize).max(nw * 3);
                    if src.len() >= nh * nw * 3 {
                        Some(bgr_to_rgb(src, nw, nh, stride))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };

        // Re-queue buffer immediately.
        let mut q = buf;
        let _ = unsafe { libc::ioctl(fd, VIDIOC_QBUF, &mut q as *mut _) };

        let rgb = decoded?;
        if nw == resolution.width as usize && nh == resolution.height as usize {
            Some(rgb)
        } else {
            Some(rescale_rgb24(
                &rgb,
                nw,
                nh,
                resolution.width as usize,
                resolution.height as usize,
            ))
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
        // Try mmap path first.
        match self.setup_mmap(resolution) {
            Ok(()) => {
                self.enabled = true;
                return Ok(());
            }
            Err(e) => {
                if std::path::Path::new(&self.device_path).exists() {
                    tracing::warn!(
                        "V4L2 mmap setup failed on {}: {} (rejecting so caller can try next device/PipeWire)",
                        self.device_path,
                        e
                    );
                    return Err(e);
                }
            }
        }
        self.enabled = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<RawFrame, StudioError> {
        let res = self.resolution.unwrap_or(Resolution::new(1280, 720));
        let mut data = vec![0u8; (res.pixels() * 3) as usize];
        let mut read_ok = false;

        if self.streaming {
            if let Some(d) = self.capture_mmap_frame(res) {
                self.last_good_frame = Some(d.clone());
                data = d;
                read_ok = true;
            } else if let Some(cached) = &self.last_good_frame {
                data = cached.clone();
                read_ok = true;
            } else {
                return Err(StudioError::Io(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "camera frame not ready",
                )));
            }
        }

        if !read_ok {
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
        self.negotiated_resolution = None;
        self.last_good_frame = None;
        self.teardown_mmap();
        self.device = None;
    }
}

impl Drop for V4l2Capture {
    fn drop(&mut self) {
        self.release();
    }
}

pub struct V4l2LoopbackOutput {
    device_path: String,
    resolution: Option<Resolution>,
    enabled: bool,
    device: Option<File>,
    /// Driver accepted the RGB24 output format we write.
    format_negotiated: bool,
}

impl V4l2LoopbackOutput {
    pub fn new(device_path: &str) -> Self {
        Self {
            device_path: device_path.to_string(),
            resolution: None,
            enabled: false,
            device: None,
            format_negotiated: false,
        }
    }

    pub fn device_available(&self) -> bool {
        Path::new(&self.device_path).exists()
    }

    /// True when the virtual camera node is open and ready for frames.
    pub fn is_open(&self) -> bool {
        self.device.is_some()
    }

    pub fn device_path(&self) -> &str {
        &self.device_path
    }
}

/// Tell v4l2loopback which format we will write. Without this the node keeps
/// its default (YUYV) and consumers see a wrong-format stream.
fn set_v4l2_output_format(fd: i32, resolution: Resolution) -> Result<(), StudioError> {
    let mut fmt: V4l2Format = unsafe { std::mem::zeroed() };
    fmt.type_ = V4L2_BUF_TYPE_VIDEO_OUTPUT;
    fmt.fmt.width = resolution.width;
    fmt.fmt.height = resolution.height;
    fmt.fmt.pixelformat = V4L2_PIX_FMT_RGB24;
    fmt.fmt.field = V4L2_FIELD_ANY;
    fmt.fmt.bytesperline = resolution.width * 3;
    fmt.fmt.sizeimage = resolution.width * resolution.height * 3;
    let r = unsafe { libc::ioctl(fd, VIDIOC_S_FMT, &mut fmt as *mut _) };
    if r < 0 {
        return Err(StudioError::Io(std::io::Error::other(format!(
            "v4l2loopback set format failed: {}",
            std::io::Error::last_os_error()
        ))));
    }
    if fmt.fmt.pixelformat != V4L2_PIX_FMT_RGB24 {
        return Err(StudioError::Io(std::io::Error::other(format!(
            "v4l2loopback refused RGB24, got format 0x{:08x}",
            fmt.fmt.pixelformat
        ))));
    }
    Ok(())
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
            use std::os::unix::io::AsRawFd;
            let f = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&self.device_path)
                .map_err(|e| {
                    StudioError::Io(std::io::Error::other(format!(
                        "v4l2loopback open {} failed: {}",
                        self.device_path, e
                    )))
                })?;
            set_v4l2_output_format(f.as_raw_fd(), resolution)?;
            self.device = Some(f);
            self.format_negotiated = true;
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
            dev.sync_all().map_err(|e| {
                StudioError::Io(std::io::Error::other(format!(
                    "v4l2loopback sync failed: {}",
                    e
                )))
            })?;
        }
        Ok(())
    }

    fn release(&mut self) {
        if let Some(dev) = &mut self.device {
            let _ = dev.flush();
            let _ = dev.sync_all();
        }
        self.enabled = false;
        self.resolution = None;
        self.device = None;
        self.format_negotiated = false;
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

/// Read the kernel name of a video device from sysfs, if it exists.
fn sysfs_video_name(path: &str) -> Option<String> {
    let index = path.strip_prefix("/dev/video")?;
    if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    std::fs::read_to_string(format!("/sys/class/video4linux/video{}/name", index))
        .ok()
        .map(|s| s.trim().to_string())
}

/// True when the path is a v4l2loopback virtual camera, not a real camera.
pub fn is_loopback_device(path: &str) -> bool {
    sysfs_video_name(path)
        .map(|name| {
            let name = name.to_lowercase();
            name.contains("dummy video device")
                || name.contains("loopback")
                || name.contains("v4l2loopback")
        })
        .unwrap_or(false)
}

/// Every /dev/video* node present on the machine.
pub fn available_video_devices() -> Vec<CaptureDevice> {
    let mut out = Vec::new();
    for i in 0..64u32 {
        let path = format!("/dev/video{}", i);
        if std::path::Path::new(&path).exists() {
            let name = sysfs_video_name(&path).unwrap_or_else(|| format!("video{}", i));
            out.push(CaptureDevice { path, name });
        }
    }
    out
}

/// True when the V4L2 node advertises `V4L2_CAP_VIDEO_CAPTURE` (excludes metadata nodes).
pub fn is_v4l2_capture_capable(path: &str) -> bool {
    let Ok(cpath) = std::ffi::CString::new(path) else {
        return false;
    };
    let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) };
    if fd < 0 {
        return false;
    }
    let mut cap: V4l2Capability = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::ioctl(fd, VIDIOC_QUERYCAP, &mut cap as *mut _) };
    unsafe { libc::close(fd) };
    if r < 0 {
        return false;
    }
    let effective = if (cap.capabilities & V4L2_CAP_DEVICE_CAPS) != 0 {
        cap.device_caps
    } else {
        cap.capabilities
    };
    (effective & V4L2_CAP_VIDEO_CAPTURE) != 0
}

/// Real capture devices (loopback and metadata-only nodes excluded).
pub fn available_capture_devices() -> Vec<CaptureDevice> {
    let mut out: Vec<CaptureDevice> = available_video_devices()
        .into_iter()
        .filter(|d| !is_loopback_device(&d.path) && is_v4l2_capture_capable(&d.path))
        .collect();
    if out.is_empty() {
        out.push(CaptureDevice {
            path: "mock".to_string(),
            name: "mock-capture".to_string(),
        });
    }
    out
}

/// v4l2loopback virtual camera nodes only.
pub fn available_loopback_devices() -> Vec<CaptureDevice> {
    available_video_devices()
        .into_iter()
        .filter(|d| is_loopback_device(&d.path))
        .collect()
}

pub fn available_output_devices() -> Vec<CaptureDevice> {
    available_loopback_devices()
}

/// Pick the camera to open: the configured path when it exists and is a real
/// camera, else the first real camera on the system. None means "no camera".
pub fn resolve_capture_device(preferred: Option<&str>) -> Option<CaptureDevice> {
    if let Some(p) = preferred {
        if std::path::Path::new(p).exists() && !is_loopback_device(p) {
            let name = sysfs_video_name(p).unwrap_or_else(|| p.to_string());
            return Some(CaptureDevice {
                path: p.to_string(),
                name,
            });
        }
    }
    available_video_devices()
        .into_iter()
        .find(|d| !is_loopback_device(&d.path) && is_v4l2_capture_capable(&d.path))
}

/// Pick the virtual camera to write to: the configured path when it exists,
/// else the first v4l2loopback node on the system.
pub fn resolve_output_device(preferred: Option<&str>) -> Option<CaptureDevice> {
    if let Some(p) = preferred {
        if std::path::Path::new(p).exists() {
            let name = sysfs_video_name(p).unwrap_or_else(|| p.to_string());
            return Some(CaptureDevice {
                path: p.to_string(),
                name,
            });
        }
    }
    available_loopback_devices().into_iter().next()
}


/// Query the actual native output resolution of the physical camera via V4L2 `VIDIOC_G_FMT`.
/// Falls back to 1280x720 only when no physical camera is available.
pub fn probe_camera_native_resolution(preferred: Option<&str>) -> Resolution {
    if let Some(dev) = resolve_capture_device(preferred) {
        if dev.path.starts_with('/') {
            if let Ok(cpath) = std::ffi::CString::new(dev.path.as_str()) {
                let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) };
                if fd >= 0 {
                    let mut fmt: V4l2Format = unsafe { std::mem::zeroed() };
                    fmt.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
                    let r = unsafe { libc::ioctl(fd, VIDIOC_G_FMT, &mut fmt as *mut _) };
                    unsafe { libc::close(fd) };
                    if r >= 0 && fmt.fmt.width >= 160 && fmt.fmt.height >= 120 {
                        return Resolution::new(fmt.fmt.width, fmt.fmt.height);
                    }
                }
            }
        }
    }
    Resolution::new(1280, 720)
}

/// Build the capture backend for a device path. Paths under /dev open a real
/// V4L2 camera; anything else uses the PipeWire portal backend.
pub fn create_capture_from_device(device: Option<&str>) -> Box<dyn CaptureBackend> {
    match device {
        Some(p) if p.starts_with('/') => Box::new(V4l2Capture::new(p)),
        _ => create_capture(true),
    }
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
    running: bool,
    last_input_frame: Option<studio_core::RawFrame>,
    last_output_frame: Option<studio_core::RawFrame>,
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
            running: false,
            last_input_frame: None,
            last_output_frame: None,
        }
    }

    pub fn with_backends(
        capture: Box<dyn CaptureBackend>,
        pipeline: Pipeline,
        output: Box<dyn OutputBackend>,
        audio: Option<Box<dyn AudioBackend>>,
        captions: Option<Box<dyn studio_core::EffectBackend>>,
    ) -> Self {
        Self {
            capture,
            pipeline,
            output,
            audio,
            captions,
            running: false,
            last_input_frame: None,
            last_output_frame: None,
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

    pub fn init(&mut self, resolution: Resolution) -> Result<(), StudioError> {
        self.capture.init(resolution)?;
        self.output.init(resolution)?;
        Ok(())
    }

    pub fn step(&mut self) -> Result<(), StudioError> {
        let mut frame = self.capture.capture_frame()?;
        self.last_input_frame = Some(frame.clone());
        self.pipeline.process_frame(&mut frame)?;

        if let Some(caps) = self.captions.as_deref_mut() {
            if caps.is_enabled() {
                let _ = caps.process(&mut frame);
            }
        }
        // Audio runs on its own worker thread (studio_audio::AudioWorker) so
        // it never blocks the video path.

        self.output.write_frame(&frame)?;
        self.last_output_frame = Some(frame);
        Ok(())
    }

    pub fn pipeline_mut(&mut self) -> &mut Pipeline {
        &mut self.pipeline
    }

    pub fn capture_name(&self) -> &str {
        self.capture.name()
    }

    pub fn output_name(&self) -> &str {
        self.output.name()
    }

    pub fn last_input_frame(&self) -> Option<&studio_core::RawFrame> {
        self.last_input_frame.as_ref()
    }

    pub fn last_output_frame(&self) -> Option<&studio_core::RawFrame> {
        self.last_output_frame.as_ref()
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
        type PwMainLoopGetLoop = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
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
        type PwStreamAddListener =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, *mut c_void);

        let pw_init: libloading::Symbol<PwInit> = getsym!(b"pw_init\0", PwInit);
        let pw_main_loop_new: libloading::Symbol<PwMainLoopNew> =
            getsym!(b"pw_main_loop_new\0", PwMainLoopNew);
        let pw_main_loop_destroy: libloading::Symbol<PwMainLoopDestroy> =
            getsym!(b"pw_main_loop_destroy\0", PwMainLoopDestroy);
        let pw_main_loop_run: libloading::Symbol<PwMainLoopRun> =
            getsym!(b"pw_main_loop_run\0", PwMainLoopRun);
        let pw_main_loop_quit: libloading::Symbol<PwMainLoopQuit> =
            getsym!(b"pw_main_loop_quit\0", PwMainLoopQuit);
        let pw_main_loop_get_loop: Option<libloading::Symbol<PwMainLoopGetLoop>> =
            unsafe { lib.get(b"pw_main_loop_get_loop\0").ok() };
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
        let pw_stream_add_listener: Option<libloading::Symbol<PwStreamAddListener>> =
            unsafe { lib.get(b"pw_stream_add_listener\0").ok() };

        unsafe { pw_init(0, std::ptr::null_mut()) };

        let main_loop = unsafe { pw_main_loop_new(std::ptr::null()) };
        if main_loop.is_null() {
            return Err(StudioError::Io(std::io::Error::other(
                "PipeWire main loop unavailable",
            )));
        }
        let loop_ptr = match &pw_main_loop_get_loop {
            Some(f) => unsafe { f(main_loop) },
            None => main_loop,
        };
        let context = unsafe { pw_context_new(loop_ptr, std::ptr::null(), 0) };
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

        // Shared detected pixel format from the negotiated SPA_PARAM_Format event.
        let mut detected_pf: i32 = 0;

        // Register a stream listener (when available) so the negotiated format
        // is detected instead of assumed.
        #[repr(C)]
        struct SpaList {
            next: *mut c_void,
            prev: *mut c_void,
        }
        #[repr(C)]
        struct SpaCallbacks {
            funcs: *const c_void,
            data: *mut c_void,
        }
        #[repr(C)]
        struct SpaHook {
            link: SpaList,
            cb: SpaCallbacks,
            removed: Option<unsafe extern "C" fn(*mut c_void)>,
            priv_: *mut c_void,
        }
        #[repr(C)]
        struct PwStreamEvents {
            version: u32,
            destroy: Option<unsafe extern "C" fn(*mut c_void)>,
            state_changed: Option<unsafe extern "C" fn(*mut c_void, i32, i32, *const c_char)>,
            control_info: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_void)>,
            io_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32)>,
            param_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_void)>,
            add_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
            remove_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
            process: Option<unsafe extern "C" fn(*mut c_void)>,
            drained: Option<unsafe extern "C" fn(*mut c_void)>,
            command: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
            trigger_done: Option<unsafe extern "C" fn(*mut c_void)>,
        }

        unsafe extern "C" fn param_changed_cb(data: *mut c_void, id: u32, param: *const c_void) {
            if id != 4 {
                return;
            } // SPA_PARAM_Format
            if param.is_null() {
                return;
            }
            let base = param as *const u8;
            let size = u32::from_le_bytes([*base.add(0), *base.add(1), *base.add(2), *base.add(3)])
                as usize;
            let typ = u32::from_le_bytes([*base.add(4), *base.add(5), *base.add(6), *base.add(7)]);
            if typ != 15 {
                return;
            } // SPA_TYPE_Object
            let end = 8 + size;
            let mut off = 16usize;
            while off + 16 <= end {
                let key = u32::from_le_bytes([
                    *base.add(off),
                    *base.add(off + 1),
                    *base.add(off + 2),
                    *base.add(off + 3),
                ]);
                let val_size = u32::from_le_bytes([
                    *base.add(off + 8),
                    *base.add(off + 9),
                    *base.add(off + 10),
                    *base.add(off + 11),
                ]) as usize;
                let val_type = u32::from_le_bytes([
                    *base.add(off + 12),
                    *base.add(off + 13),
                    *base.add(off + 14),
                    *base.add(off + 15),
                ]);
                if key == 0x00020000 {
                    // SPA_FORMAT_VIDEO_format
                    if val_type == 3 && val_size >= 4 && off + 20 <= end {
                        let val = u32::from_le_bytes([
                            *base.add(off + 16),
                            *base.add(off + 17),
                            *base.add(off + 18),
                            *base.add(off + 19),
                        ]);
                        if !data.is_null() {
                            *(data as *mut i32) = val as i32;
                        }
                    }
                    return;
                }
                let val_total = 8 + val_size;
                let padded = (val_total + 7) & !7;
                if padded == 0 {
                    break;
                }
                off += 8 + padded;
            }
        }

        let mut listener: SpaHook = SpaHook {
            link: SpaList {
                next: std::ptr::null_mut(),
                prev: std::ptr::null_mut(),
            },
            cb: SpaCallbacks {
                funcs: std::ptr::null(),
                data: std::ptr::null_mut(),
            },
            removed: None,
            priv_: std::ptr::null_mut(),
        };
        let events = PwStreamEvents {
            version: 2,
            destroy: None,
            state_changed: None,
            control_info: None,
            io_changed: None,
            param_changed: Some(param_changed_cb),
            add_buffer: None,
            remove_buffer: None,
            process: None,
            drained: None,
            command: None,
            trigger_done: None,
        };
        if let Some(add) = &pw_stream_add_listener {
            unsafe {
                add(
                    stream,
                    &mut listener as *mut SpaHook as *mut c_void,
                    &events as *const PwStreamEvents as *const c_void,
                    &mut detected_pf as *mut i32 as *mut c_void,
                );
            }
        }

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

        // Record the negotiated pixel format detected from SPA_PARAM_Format.
        self.pixel_format = detected_pf;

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
                        if size > 0 && (chunk.offset as usize).saturating_add(size) <= spa_data.maxsize as usize {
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

/// Convert NV21 (Y + VU) to packed RGB24.
pub fn nv21_to_rgb(nv21: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut rgb = vec![0u8; width * height * 3];
    let uv_offset = stride * height;
    for y in 0..height {
        for x in 0..width {
            if y * stride + x >= nv21.len() {
                break;
            }
            let yval = nv21[y * stride + x] as i32;
            let uv_x = (x / 2) * 2;
            let uv_y = (y / 2) * stride;
            let uv_idx = uv_offset + uv_y + uv_x;
            let (v, u) = if uv_idx + 1 < nv21.len() {
                ((nv21[uv_idx] as i32) - 128, (nv21[uv_idx + 1] as i32) - 128)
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

/// Convert I420 (planar Y, U, V) to packed RGB24.
pub fn i420_to_rgb(buf: &[u8], width: usize, height: usize, y_stride: usize) -> Vec<u8> {
    let mut rgb = vec![0u8; width * height * 3];
    let uv_stride = (y_stride / 2).max(1);
    let uv_height = height / 2;
    let y_plane_size = y_stride * height;
    let u_offset = y_plane_size;
    let v_offset = y_plane_size + uv_stride * uv_height;
    for y in 0..height {
        for x in 0..width {
            if y * y_stride + x >= buf.len() {
                break;
            }
            let yval = buf[y * y_stride + x] as i32;
            let ui = (y / 2) * uv_stride + (x / 2);
            let vi = ui;
            let u = if u_offset + ui < buf.len() {
                buf[u_offset + ui] as i32 - 128
            } else {
                0
            };
            let v = if v_offset + vi < buf.len() {
                buf[v_offset + vi] as i32 - 128
            } else {
                0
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

/// Convert YV12 (planar Y, V, U) to packed RGB24.
pub fn yv12_to_rgb(buf: &[u8], width: usize, height: usize, y_stride: usize) -> Vec<u8> {
    let mut rgb = vec![0u8; width * height * 3];
    let uv_stride = (y_stride / 2).max(1);
    let uv_height = height / 2;
    let y_plane_size = y_stride * height;
    let v_offset = y_plane_size;
    let u_offset = y_plane_size + uv_stride * uv_height;
    for y in 0..height {
        for x in 0..width {
            if y * y_stride + x >= buf.len() {
                break;
            }
            let yval = buf[y * y_stride + x] as i32;
            let ui = (y / 2) * uv_stride + (x / 2);
            let u = if u_offset + ui < buf.len() {
                buf[u_offset + ui] as i32 - 128
            } else {
                0
            };
            let v = if v_offset + ui < buf.len() {
                buf[v_offset + ui] as i32 - 128
            } else {
                0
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

/// Convert packed YUY2 (Y U Y V) to packed RGB24.
pub fn yuy2_to_rgb(buf: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut rgb = vec![0u8; width * height * 3];
    for y in 0..height {
        for x in (0..width).step_by(2) {
            let idx = y * stride + x * 2;
            if idx + 3 >= buf.len() {
                break;
            }
            let y0 = buf[idx] as i32;
            let u = buf[idx + 1] as i32 - 128;
            let y1 = buf[idx + 2] as i32;
            let v = buf[idx + 3] as i32 - 128;
            for (xx, yy) in [(x, y0), (x + 1, y1)] {
                if xx >= width {
                    continue;
                }
                let r = (yy + (1402 * v / 1000)).clamp(0, 255) as u8;
                let g = (yy - (344 * u / 1000) - (714 * v / 1000)).clamp(0, 255) as u8;
                let b = (yy + (1772 * u / 1000)).clamp(0, 255) as u8;
                let i = (y * width + xx) * 3;
                rgb[i] = r;
                rgb[i + 1] = g;
                rgb[i + 2] = b;
            }
        }
    }
    rgb
}

/// Convert packed UYVY (U Y V Y) to packed RGB24.
pub fn uyvy_to_rgb(buf: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut rgb = vec![0u8; width * height * 3];
    for y in 0..height {
        for x in (0..width).step_by(2) {
            let idx = y * stride + x * 2;
            if idx + 3 >= buf.len() {
                break;
            }
            let u = buf[idx] as i32 - 128;
            let y0 = buf[idx + 1] as i32;
            let v = buf[idx + 2] as i32 - 128;
            let y1 = buf[idx + 3] as i32;
            for (xx, yy) in [(x, y0), (x + 1, y1)] {
                if xx >= width {
                    continue;
                }
                let r = (yy + (1402 * v / 1000)).clamp(0, 255) as u8;
                let g = (yy - (344 * u / 1000) - (714 * v / 1000)).clamp(0, 255) as u8;
                let b = (yy + (1772 * u / 1000)).clamp(0, 255) as u8;
                let i = (y * width + xx) * 3;
                rgb[i] = r;
                rgb[i + 1] = g;
                rgb[i + 2] = b;
            }
        }
    }
    rgb
}

/// Convert BGR24 to RGB24 (destride).
pub fn bgr_to_rgb(buf: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let row_bytes = width * 3;
    let mut rgb = vec![0u8; width * height * 3];
    for y in 0..height {
        let src_off = y * stride;
        let dst_off = y * row_bytes;
        for x in 0..width {
            if src_off + x * 3 + 2 >= buf.len() || dst_off + x * 3 + 2 >= rgb.len() {
                break;
            }
            rgb[dst_off + x * 3] = buf[src_off + x * 3 + 2];
            rgb[dst_off + x * 3 + 1] = buf[src_off + x * 3 + 1];
            rgb[dst_off + x * 3 + 2] = buf[src_off + x * 3];
        }
    }
    rgb
}

/// De-stride a packed RGB24 buffer.
pub fn destride_rgb(buf: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let row_bytes = width * 3;
    let mut out = vec![0u8; width * height * 3];
    for y in 0..height {
        let src_off = y * stride;
        let dst_off = y * row_bytes;
        if src_off + row_bytes <= buf.len() && dst_off + row_bytes <= out.len() {
            out[dst_off..dst_off + row_bytes].copy_from_slice(&buf[src_off..src_off + row_bytes]);
        }
    }
    out
}

/// Convert a captured buffer to packed RGB24 based on negotiated pixel format.
/// Returns RGB24 data; falls back to RGB destride for unknown formats.
pub fn convert_frame_to_rgb(
    buf: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    format: i32,
) -> Vec<u8> {
    match format {
        SPA_VIDEO_FORMAT_NV12 => nv12_to_rgb(buf, width, height, stride),
        SPA_VIDEO_FORMAT_NV21 => nv21_to_rgb(buf, width, height, stride),
        SPA_VIDEO_FORMAT_I420 => i420_to_rgb(buf, width, height, stride),
        SPA_VIDEO_FORMAT_YV12 => yv12_to_rgb(buf, width, height, stride),
        SPA_VIDEO_FORMAT_YUY2 => yuy2_to_rgb(buf, width, height, stride),
        SPA_VIDEO_FORMAT_UYVY => uyvy_to_rgb(buf, width, height, stride),
        SPA_VIDEO_FORMAT_BGR => bgr_to_rgb(buf, width, height, stride),
        _ => destride_rgb(buf, width, height, stride),
    }
}

/// Convert a YUYV (YUY2) packed buffer to RGB24. Public for testing.
pub fn v4l2_yuyv_to_rgb(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut data = vec![0u8; width * height * 3];
    for y in 0..height {
        for x in (0..width).step_by(2) {
            let i = y * width * 2 + x * 2;
            if i + 3 >= src.len() {
                break;
            }
            let y0 = src[i] as i32;
            let u = src[i + 1] as i32 - 128;
            let y1 = src[i + 2] as i32;
            let v = src[i + 3] as i32 - 128;
            for (xx, yy) in [(x, y0), (x + 1, y1)] {
                if xx >= width {
                    continue;
                }
                let r = (yy + (1402 * v / 1000)).clamp(0, 255) as u8;
                let g = (yy - (344 * u / 1000) - (714 * v / 1000)).clamp(0, 255) as u8;
                let b = (yy + (1772 * u / 1000)).clamp(0, 255) as u8;
                let di = (y * width + xx) * 3;
                data[di] = r;
                data[di + 1] = g;
                data[di + 2] = b;
            }
        }
    }
    data
}

/// Apply a byte offset into a buffer, returning the sliced region (for mmap offset handling).
pub fn v4l2_apply_offset(buf: &[u8], offset: usize, len: usize) -> &[u8] {
    if offset + len <= buf.len() {
        &buf[offset..offset + len]
    } else {
        &[]
    }
}

fn rescale_rgb24(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 3];
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src.len() < sw * sh * 3 {
        return out;
    }
    for y in 0..dh {
        let sy = (y * sh) / dh;
        for x in 0..dw {
            let sx = (x * sw) / dw;
            let si = (sy * sw + sx) * 3;
            let di = (y * dw + x) * 3;
            out[di] = src[si];
            out[di + 1] = src[si + 1];
            out[di + 2] = src[si + 2];
        }
    }
    out
}
