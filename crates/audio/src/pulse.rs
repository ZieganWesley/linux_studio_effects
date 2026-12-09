//! PulseAudio / PipeWire playback stream for a named sink node.
//!
//! ALSA cannot address a single PulseAudio node: the ALSA plugin always uses
//! the server default sink. This module loads `libpulse-simple` at runtime and
//! opens a playback stream on the node by name, so the app writes to CleanMic
//! and not to the speakers. When the library is missing the caller gets an
//! honest error and can fall back to ALSA.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use studio_core::StudioError;

use crate::engine::PcmSink;

const PA_STREAM_PLAYBACK: c_int = 1;
const PA_SAMPLE_S16LE: c_int = 3;

/// C layout of `pa_sample_spec`.
#[repr(C)]
struct PaSampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

struct PulseLib {
    _lib: libloading::Library,
    pa_simple_new: unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        c_int,
        *const c_char,
        *const c_char,
        *const PaSampleSpec,
        *const c_void,
        *const c_void,
        *mut c_int,
    ) -> *mut c_void,
    pa_simple_write: unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int,
    pa_simple_drain: unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int,
    pa_simple_free: unsafe extern "C" fn(*mut c_void),
    pa_strerror: Option<unsafe extern "C" fn(c_int) -> *const c_char>,
}

impl PulseLib {
    fn load() -> Result<Self, StudioError> {
        let lib = unsafe { libloading::Library::new("libpulse-simple.so.0") }
            .or_else(|_| unsafe { libloading::Library::new("libpulse-simple.so") })
            .map_err(|e| StudioError::Audio(format!("libpulse-simple not found: {}", e)))?;

        macro_rules! sym {
            ($name:literal, $ty:ty) => {
                unsafe {
                    *lib.get::<$ty>($name).map_err(|e| {
                        StudioError::Audio(format!(
                            "libpulse-simple symbol {} missing: {}",
                            stringify!($name),
                            e
                        ))
                    })?
                }
            };
        }

        // pa_strerror lives in libpulse; dlsym on the simple library finds it
        // through its dependency list when the linker exposed it.
        let pa_strerror =
            unsafe { lib.get::<unsafe extern "C" fn(c_int) -> *const c_char>(b"pa_strerror\0") }
                .ok()
                .map(|s| *s);

        Ok(Self {
            pa_simple_new: sym!(
                b"pa_simple_new\0",
                unsafe extern "C" fn(
                    *const c_char,
                    *const c_char,
                    c_int,
                    *const c_char,
                    *const c_char,
                    *const PaSampleSpec,
                    *const c_void,
                    *const c_void,
                    *mut c_int,
                ) -> *mut c_void
            ),
            pa_simple_write: sym!(
                b"pa_simple_write\0",
                unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int
            ),
            pa_simple_drain: sym!(
                b"pa_simple_drain\0",
                unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int
            ),
            pa_simple_free: sym!(b"pa_simple_free\0", unsafe extern "C" fn(*mut c_void)),
            pa_strerror,
            _lib: lib,
        })
    }

    fn error_text(&self, code: c_int) -> String {
        match self.pa_strerror {
            Some(f) => {
                let ptr = unsafe { f(code) };
                if ptr.is_null() {
                    format!("PulseAudio error {}", code)
                } else {
                    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().to_string()
                }
            }
            None => format!("PulseAudio error {}", code),
        }
    }
}

/// Playback endpoint that writes to one named PulseAudio/PipeWire sink.
pub struct PulseSink {
    lib: PulseLib,
    stream: *mut c_void,
    device: String,
}

impl PulseSink {
    pub fn open(device: &str, sample_rate: u32, channels: u16) -> Result<Self, StudioError> {
        if device.is_empty() {
            return Err(StudioError::Audio(
                "PulseAudio sink name is empty".to_string(),
            ));
        }
        let lib = PulseLib::load()?;
        let cdevice = CString::new(device)
            .map_err(|e| StudioError::Audio(format!("bad sink name {}: {}", device, e)))?;
        let app = CString::new("Studio Effects").unwrap_or_default();
        let stream_name = CString::new("CleanMic output").unwrap_or_default();
        let spec = PaSampleSpec {
            format: PA_SAMPLE_S16LE,
            rate: sample_rate,
            channels: channels.min(255) as u8,
        };
        let mut error: c_int = 0;
        let stream = unsafe {
            (lib.pa_simple_new)(
                std::ptr::null(),
                app.as_ptr(),
                PA_STREAM_PLAYBACK,
                cdevice.as_ptr(),
                stream_name.as_ptr(),
                &spec,
                std::ptr::null(),
                std::ptr::null(),
                &mut error,
            )
        };
        if stream.is_null() {
            return Err(StudioError::Audio(format!(
                "cannot open PulseAudio sink \"{}\": {}",
                device,
                lib.error_text(error)
            )));
        }
        Ok(Self {
            lib,
            stream,
            device: device.to_string(),
        })
    }
}

impl PcmSink for PulseSink {
    fn write(&mut self, data: &[i16]) -> Result<(), StudioError> {
        if data.is_empty() {
            return Ok(());
        }
        let mut error: c_int = 0;
        let bytes = std::mem::size_of_val(data);
        let rc = unsafe {
            (self.lib.pa_simple_write)(
                self.stream,
                data.as_ptr() as *const c_void,
                bytes,
                &mut error,
            )
        };
        if rc < 0 {
            return Err(StudioError::Audio(format!(
                "PulseAudio write to \"{}\" failed: {}",
                self.device,
                self.lib.error_text(error)
            )));
        }
        Ok(())
    }
}

impl Drop for PulseSink {
    fn drop(&mut self) {
        if !self.stream.is_null() {
            let mut error: c_int = 0;
            unsafe {
                (self.lib.pa_simple_drain)(self.stream, &mut error);
                (self.lib.pa_simple_free)(self.stream);
            }
            self.stream = std::ptr::null_mut();
        }
    }
}
