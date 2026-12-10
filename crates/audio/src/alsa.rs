//! Real ALSA PCM endpoints, loaded at runtime with `libloading`.
//!
//! The crate builds on machines without ALSA development headers. At runtime
//! `libasound.so.2` is loaded; when it or the device is missing the caller gets
//! an honest error instead of silence. PipeWire and PulseAudio systems expose
//! their default source/sink through the ALSA plugin, so the same code path
//! works there.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_long, c_uint, c_ulong, c_void};

use studio_core::StudioError;

use crate::engine::{PcmSink, PcmSource};

const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_STREAM_CAPTURE: c_int = 1;
const SND_PCM_NONBLOCK: c_int = 1;
const SND_PCM_FORMAT_S16_LE: c_int = 2;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;
const EAGAIN: c_int = 11;

type SndPcm = c_void;

struct AlsaLib {
    _lib: libloading::Library,
    snd_pcm_open: unsafe extern "C" fn(*mut *mut SndPcm, *const c_char, c_int, c_int) -> c_int,
    snd_pcm_set_params:
        unsafe extern "C" fn(*mut SndPcm, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int,
    snd_pcm_readi: unsafe extern "C" fn(*mut SndPcm, *mut c_void, c_ulong) -> c_long,
    snd_pcm_writei: unsafe extern "C" fn(*mut SndPcm, *const c_void, c_ulong) -> c_long,
    snd_pcm_recover: unsafe extern "C" fn(*mut SndPcm, c_int, c_int) -> c_int,
    snd_pcm_wait: unsafe extern "C" fn(*mut SndPcm, c_int) -> c_int,
    snd_pcm_drop: unsafe extern "C" fn(*mut SndPcm) -> c_int,
    snd_pcm_close: unsafe extern "C" fn(*mut SndPcm) -> c_int,
    snd_strerror: unsafe extern "C" fn(c_int) -> *const c_char,
    snd_device_name_hint:
        unsafe extern "C" fn(c_int, *const c_char, *mut *mut *mut c_void) -> c_int,
    snd_device_name_get_hint: unsafe extern "C" fn(*const c_void, *const c_char) -> *mut c_char,
    snd_device_name_free_hint: unsafe extern "C" fn(*mut *mut c_void) -> c_int,
}

impl AlsaLib {
    fn load() -> Result<Self, StudioError> {
        let lib = unsafe { libloading::Library::new("libasound.so.2") }
            .or_else(|_| unsafe { libloading::Library::new("libasound.so") })
            .map_err(|e| StudioError::Audio(format!("libasound not found: {}", e)))?;

        macro_rules! sym {
            ($name:literal, $ty:ty) => {
                unsafe {
                    *lib.get::<$ty>($name).map_err(|e| {
                        StudioError::Audio(format!(
                            "libasound symbol {} missing: {}",
                            stringify!($name),
                            e
                        ))
                    })?
                }
            };
        }

        Ok(Self {
            snd_pcm_open: sym!(
                b"snd_pcm_open\0",
                unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int
            ),
            snd_pcm_set_params: sym!(
                b"snd_pcm_set_params\0",
                unsafe extern "C" fn(
                    *mut c_void,
                    c_int,
                    c_int,
                    c_uint,
                    c_uint,
                    c_int,
                    c_uint,
                ) -> c_int
            ),
            snd_pcm_readi: sym!(
                b"snd_pcm_readi\0",
                unsafe extern "C" fn(*mut c_void, *mut c_void, c_ulong) -> c_long
            ),
            snd_pcm_writei: sym!(
                b"snd_pcm_writei\0",
                unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> c_long
            ),
            snd_pcm_recover: sym!(
                b"snd_pcm_recover\0",
                unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int
            ),
            snd_pcm_wait: sym!(
                b"snd_pcm_wait\0",
                unsafe extern "C" fn(*mut c_void, c_int) -> c_int
            ),
            snd_pcm_drop: sym!(
                b"snd_pcm_drop\0",
                unsafe extern "C" fn(*mut c_void) -> c_int
            ),
            snd_pcm_close: sym!(
                b"snd_pcm_close\0",
                unsafe extern "C" fn(*mut c_void) -> c_int
            ),
            snd_strerror: sym!(
                b"snd_strerror\0",
                unsafe extern "C" fn(c_int) -> *const c_char
            ),
            snd_device_name_hint: sym!(
                b"snd_device_name_hint\0",
                unsafe extern "C" fn(c_int, *const c_char, *mut *mut *mut c_void) -> c_int
            ),
            snd_device_name_get_hint: sym!(
                b"snd_device_name_get_hint\0",
                unsafe extern "C" fn(*const c_void, *const c_char) -> *mut c_char
            ),
            snd_device_name_free_hint: sym!(
                b"snd_device_name_free_hint\0",
                unsafe extern "C" fn(*mut *mut c_void) -> c_int
            ),
            _lib: lib,
        })
    }

    fn error_text(&self, code: c_int) -> String {
        let ptr = unsafe { (self.snd_strerror)(code) };
        if ptr.is_null() {
            format!("ALSA error {}", code)
        } else {
            unsafe { CStr::from_ptr(ptr) }.to_string_lossy().to_string()
        }
    }
}

/// One PCM device reported by ALSA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_source: bool,
}

impl AudioDevice {
    fn system_default(is_source: bool) -> Self {
        Self {
            id: "default".to_string(),
            name: if is_source {
                "System default source".to_string()
            } else {
                "System default sink".to_string()
            },
            is_source,
        }
    }
}

/// True for monitor/loopback/void nodes that must not appear as microphones.
pub fn is_monitor_device(id: &str, description: &str) -> bool {
    let text = format!("{} {}", id, description).to_lowercase();
    let base_id = id.split(':').next().unwrap_or(id).to_ascii_lowercase();
    text.contains("monitor")
        || text.contains("loopback")
        || text.contains("dummy")
        || matches!(
            base_id.as_str(),
            "null" | "lavrate" | "samplerate" | "speexrate" | "upmix" | "vdownmix" | "oss" | "jack"
        )
}

fn hint_string(lib: &AlsaLib, hint: *const c_void, id: &CStr) -> Option<String> {
    let ptr = unsafe { (lib.snd_device_name_get_hint)(hint, id.as_ptr()) };
    if ptr.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().to_string();
    unsafe { libc::free(ptr as *mut c_void) };
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Enumerate PCM devices from the running system.
pub fn list_pcm_devices() -> Vec<AudioDevice> {
    let lib = match AlsaLib::load() {
        Ok(lib) => lib,
        Err(_) => return Vec::new(),
    };
    let iface = CString::new("pcm").unwrap_or_default();
    let name_key = CString::new("NAME").unwrap_or_default();
    let desc_key = CString::new("DESC").unwrap_or_default();
    let ioid_key = CString::new("IOID").unwrap_or_default();

    let mut hints: *mut *mut c_void = std::ptr::null_mut();
    let rc = unsafe { (lib.snd_device_name_hint)(-1, iface.as_ptr(), &mut hints) };
    if rc < 0 || hints.is_null() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut index = 0usize;
    loop {
        let hint = unsafe { *hints.add(index) };
        if hint.is_null() {
            break;
        }
        index += 1;
        let id = hint_string(&lib, hint, &name_key);
        let desc = hint_string(&lib, hint, &desc_key);
        let ioid = hint_string(&lib, hint, &ioid_key);
        let Some(id) = id else { continue };
        let desc = desc.unwrap_or_else(|| id.clone());
        let direction = ioid.as_deref().unwrap_or("Both");
        let has_source = direction.eq_ignore_ascii_case("Input") || direction == "Both";
        let has_sink = direction.eq_ignore_ascii_case("Output") || direction == "Both";
        if has_source && !is_monitor_device(&id, &desc) {
            out.push(AudioDevice {
                id: id.clone(),
                name: desc.clone(),
                is_source: true,
            });
        }
        if has_sink && !is_monitor_device(&id, &desc) {
            out.push(AudioDevice {
                id,
                name: desc,
                is_source: false,
            });
        }
    }
    unsafe { (lib.snd_device_name_free_hint)(hints) };
    out
}

/// Microphone sources present on the machine.
pub fn available_audio_sources() -> Vec<AudioDevice> {
    list_pcm_devices()
        .into_iter()
        .filter(|d| d.is_source)
        .collect()
}

/// Playback / virtual sink nodes present on the machine.
pub fn available_audio_sinks() -> Vec<AudioDevice> {
    list_pcm_devices()
        .into_iter()
        .filter(|d| !d.is_source)
        .collect()
}

/// Pick the capture device: the saved id when it is a real source, else
/// `"default"` (PipeWire/PulseAudio ALSA plugin) so we never grab an EBUSY raw `hw:` node.
pub fn resolve_audio_source(preferred: Option<&str>) -> AudioDevice {
    let sources = available_audio_sources();
    if let Some(id) = preferred.filter(|id| !id.is_empty()) {
        if let Some(d) = sources.iter().find(|d| d.id == id) {
            return d.clone();
        }
        if id == "default" {
            return AudioDevice::system_default(true);
        }
    }
    for cand in ["default", "pipewire", "pulse"] {
        if let Some(d) = sources.iter().find(|d| d.id == cand) {
            return d.clone();
        }
    }
    AudioDevice::system_default(true)
}

/// Pick the playback device: the saved id when present, else `"default"` / `"pipewire"` / `"pulse"`.
pub fn resolve_audio_sink(preferred: Option<&str>) -> AudioDevice {
    let sinks = available_audio_sinks();
    if let Some(id) = preferred.filter(|id| !id.is_empty()) {
        if let Some(d) = sinks.iter().find(|d| d.id == id) {
            return d.clone();
        }
        if id == "default" {
            return AudioDevice::system_default(false);
        }
    }
    for cand in ["default", "pipewire", "pulse"] {
        if let Some(d) = sinks.iter().find(|d| d.id == cand) {
            return d.clone();
        }
    }
    AudioDevice::system_default(false)
}

/// An open ALSA PCM stream (capture or playback), non-blocking with a wait.
pub struct AlsaStream {
    lib: AlsaLib,
    pcm: *mut SndPcm,
    channels: usize,
    name: String,
}

impl AlsaStream {
    fn open(
        name: &str,
        capture: bool,
        sample_rate: u32,
        channels: u16,
        latency_us: u32,
    ) -> Result<Self, StudioError> {
        let lib = AlsaLib::load()?;
        let cname = CString::new(name)
            .map_err(|e| StudioError::Audio(format!("bad device name {}: {}", name, e)))?;
        let mut pcm: *mut SndPcm = std::ptr::null_mut();
        let stream = if capture {
            SND_PCM_STREAM_CAPTURE
        } else {
            SND_PCM_STREAM_PLAYBACK
        };
        let rc = unsafe { (lib.snd_pcm_open)(&mut pcm, cname.as_ptr(), stream, SND_PCM_NONBLOCK) };
        if rc < 0 {
            return Err(StudioError::Audio(format!(
                "cannot open ALSA {} \"{}\": {}",
                if capture { "source" } else { "sink" },
                name,
                lib.error_text(rc)
            )));
        }
        // C order: format, access, channels, rate, soft_resample, latency.
        let rc = unsafe {
            (lib.snd_pcm_set_params)(
                pcm,
                SND_PCM_FORMAT_S16_LE,
                SND_PCM_ACCESS_RW_INTERLEAVED,
                channels as c_uint,
                sample_rate,
                1, // let ALSA resample once when the hardware rate differs
                latency_us,
            )
        };
        if rc < 0 {
            let message = lib.error_text(rc);
            unsafe { (lib.snd_pcm_close)(pcm) };
            return Err(StudioError::Audio(format!(
                "cannot set ALSA params on \"{}\" ({} Hz, {} ch): {}",
                name, sample_rate, channels, message
            )));
        }
        Ok(Self {
            lib,
            pcm,
            channels: channels as usize,
            name: name.to_string(),
        })
    }

    fn read(&mut self, out: &mut [i16]) -> Result<usize, StudioError> {
        if out.is_empty() {
            return Ok(0);
        }
        let frames = out.len() / self.channels;
        if frames == 0 {
            return Ok(0);
        }
        let mut empty_polls = 0;
        loop {
            let n = unsafe {
                (self.lib.snd_pcm_readi)(
                    self.pcm,
                    out.as_mut_ptr() as *mut c_void,
                    frames as c_ulong,
                )
            };
            if n >= 0 {
                return Ok(n as usize);
            }
            let code = n as c_int;
            if code == -EAGAIN {
                empty_polls += 1;
                if empty_polls > 20 {
                    return Ok(0);
                }
                let wrc = unsafe { (self.lib.snd_pcm_wait)(self.pcm, 100) };
                if wrc < 0 {
                    let rec = unsafe { (self.lib.snd_pcm_recover)(self.pcm, wrc, 1) };
                    if rec < 0 {
                        return Err(StudioError::Audio(format!(
                            "ALSA wait on \"{}\" failed: {}",
                            self.name,
                            self.lib.error_text(rec)
                        )));
                    }
                }
                continue;
            }
            let rc = unsafe { (self.lib.snd_pcm_recover)(self.pcm, code, 1) };
            if rc < 0 {
                return Err(StudioError::Audio(format!(
                    "ALSA read on \"{}\" failed: {}",
                    self.name,
                    self.lib.error_text(rc)
                )));
            }
        }
    }

    fn write(&mut self, data: &[i16]) -> Result<(), StudioError> {
        let mut offset = 0usize;
        let mut empty_polls = 0;
        while offset < data.len() {
            let frames = (data.len() - offset) / self.channels;
            if frames == 0 {
                break;
            }
            let n = unsafe {
                (self.lib.snd_pcm_writei)(
                    self.pcm,
                    data[offset..].as_ptr() as *const c_void,
                    frames as c_ulong,
                )
            };
            if n >= 0 {
                offset += n as usize * self.channels;
                empty_polls = 0;
                continue;
            }
            let code = n as c_int;
            if code == -EAGAIN {
                empty_polls += 1;
                if empty_polls > 50 {
                    return Err(StudioError::Audio(format!(
                        "ALSA sink \"{}\" does not accept data",
                        self.name
                    )));
                }
                let wrc = unsafe { (self.lib.snd_pcm_wait)(self.pcm, 20) };
                if wrc < 0 {
                    let rec = unsafe { (self.lib.snd_pcm_recover)(self.pcm, wrc, 1) };
                    if rec < 0 {
                        return Err(StudioError::Audio(format!(
                            "ALSA sink wait on \"{}\" failed: {}",
                            self.name,
                            self.lib.error_text(rec)
                        )));
                    }
                }
                continue;
            }
            let rc = unsafe { (self.lib.snd_pcm_recover)(self.pcm, code, 1) };
            if rc < 0 {
                return Err(StudioError::Audio(format!(
                    "ALSA write on \"{}\" failed: {}",
                    self.name,
                    self.lib.error_text(rc)
                )));
            }
        }
        Ok(())
    }
}

impl Drop for AlsaStream {
    fn drop(&mut self) {
        if !self.pcm.is_null() {
            unsafe {
                (self.lib.snd_pcm_drop)(self.pcm);
                (self.lib.snd_pcm_close)(self.pcm);
            }
            self.pcm = std::ptr::null_mut();
        }
    }
}

/// Microphone source backed by a real ALSA capture stream.
pub struct AlsaSource {
    stream: AlsaStream,
}

impl AlsaSource {
    pub fn open(name: &str, sample_rate: u32, channels: u16) -> Result<Self, StudioError> {
        Ok(Self {
            stream: AlsaStream::open(name, true, sample_rate, channels, 10_000)?,
        })
    }
}

impl PcmSource for AlsaSource {
    fn read(&mut self, out: &mut [i16]) -> Result<usize, StudioError> {
        self.stream.read(out)
    }
}

/// Virtual mic / playback node backed by a real ALSA playback stream.
pub struct AlsaSink {
    stream: AlsaStream,
}

impl AlsaSink {
    pub fn open(name: &str, sample_rate: u32, channels: u16) -> Result<Self, StudioError> {
        Ok(Self {
            stream: AlsaStream::open(name, false, sample_rate, channels, 10_000)?,
        })
    }
}

impl PcmSink for AlsaSink {
    fn write(&mut self, data: &[i16]) -> Result<(), StudioError> {
        self.stream.write(data)
    }
}
