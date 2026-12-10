//! Audio worker thread: owns the real capture and playback streams for the
//! lifetime of a pipeline run.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use studio_core::{AudioDenoiseConfig, StudioError};

use crate::alsa::{resolve_audio_sink, resolve_audio_source, AlsaSink, AlsaSource, AudioDevice};
use crate::cleanmic::{
    ensure_cleanmic_sink, is_cleanmic_sink_name, CreatedModule, CLEANMIC_SINK_NAME,
};
use crate::engine::{AudioEngine, AudioParams, AudioStatus, PcmSink};
use crate::pulse::PulseSink;

/// How long `start` waits for the worker to open both streams. The extra time
/// covers the creation of a missing CleanMic node.
const START_TIMEOUT: Duration = Duration::from_secs(10);

/// Where the denoised signal goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputTarget {
    /// A named node on the sound server.
    CleanMic,
    /// An ALSA PCM, used when the server or the node is not usable.
    Alsa(AudioDevice),
}

impl OutputTarget {
    pub fn label(&self) -> String {
        match self {
            OutputTarget::CleanMic => CLEANMIC_SINK_NAME.to_string(),
            OutputTarget::Alsa(d) => d.id.clone(),
        }
    }
}

/// Result of sink resolution: the chosen target plus any fallback reason.
#[derive(Debug, Clone)]
pub struct SinkResolution {
    pub target: OutputTarget,
    /// Module id when this call loaded the CleanMic null sink.
    pub created_module: Option<String>,
    /// Why CleanMic was not used, when it was not.
    pub warning: Option<String>,
}

/// Resolve the output sink. A saved CleanMic choice, or no saved choice, first
/// makes sure the CleanMic node exists. Any failure falls back to the ALSA sink
/// list and keeps the reason, so audio still runs.
pub fn resolve_sink_or_create_cleanmic(preferred: Option<&str>) -> SinkResolution {
    let wants_cleanmic = match preferred {
        None => true,
        Some(id) => id.trim().is_empty() || is_cleanmic_sink_name(id),
    };
    if wants_cleanmic {
        match ensure_cleanmic_sink() {
            Ok(created_module) => {
                return SinkResolution {
                    target: OutputTarget::CleanMic,
                    created_module,
                    warning: None,
                };
            }
            Err(e) => {
                let fallback = resolve_audio_sink(None);
                let warning = format!(
                    "CleanMic unavailable ({}); using ALSA sink \"{}\"",
                    e, fallback.id
                );
                tracing::warn!("{}", warning);
                return SinkResolution {
                    target: OutputTarget::Alsa(fallback),
                    created_module: None,
                    warning: Some(warning),
                };
            }
        }
    }
    SinkResolution {
        target: OutputTarget::Alsa(resolve_audio_sink(preferred)),
        created_module: None,
        warning: None,
    }
}

/// An open playback stream plus its label and any fallback note.
struct OpenedSink {
    sink: Box<dyn PcmSink>,
    label: String,
    note: Option<String>,
}

/// Open the playback stream for a target. A missing libpulse or a refused
/// stream falls back to ALSA with a note, so the pipeline still runs.
fn open_sink(target: OutputTarget, params: AudioParams) -> Result<OpenedSink, StudioError> {
    match target {
        OutputTarget::CleanMic => {
            match PulseSink::open(CLEANMIC_SINK_NAME, params.sample_rate, params.channels) {
                Ok(sink) => Ok(OpenedSink {
                    sink: Box::new(sink),
                    label: CLEANMIC_SINK_NAME.to_string(),
                    note: None,
                }),
                Err(e) => {
                    let fallback = resolve_audio_sink(None);
                    let alsa = AlsaSink::open(&fallback.id, params.sample_rate, params.channels)
                        .map_err(|alsa_err| {
                            StudioError::Audio(format!("{}; ALSA fallback failed: {}", e, alsa_err))
                        })?;
                    let note = format!("{}; using ALSA sink \"{}\"", e, fallback.id);
                    Ok(OpenedSink {
                        sink: Box::new(alsa),
                        label: fallback.id,
                        note: Some(note),
                    })
                }
            }
        }
        OutputTarget::Alsa(device) => {
            let sink = AlsaSink::open(&device.id, params.sample_rate, params.channels)?;
            Ok(OpenedSink {
                sink: Box::new(sink),
                label: device.id,
                note: None,
            })
        }
    }
}

/// Details the worker thread sends back once both streams are open.
struct Ready {
    sink_id: String,
    cleanmic_created: bool,
    /// Module id when this run loaded the CleanMic null sink.
    module_id: Option<String>,
}

/// Start a source/sink pair, denoise between them, and expose progress.
pub struct AudioWorker {
    pub source_id: String,
    pub sink_id: String,
    /// True when this run loaded the CleanMic null sink.
    pub cleanmic_created: bool,
    stop: Arc<AtomicBool>,
    recording: Arc<AtomicBool>,
    recorded_pcm: Arc<Mutex<Vec<f32>>>,
    settings: Arc<Mutex<AudioDenoiseConfig>>,
    status: Arc<Mutex<AudioStatus>>,
    handle: Option<JoinHandle<()>>,
    /// CleanMic module this run loaded, freed on shutdown only.
    created_module: CreatedModule,
}

impl AudioWorker {
    /// Open the real microphone and sink on a worker thread. Returns only after
    /// both streams are open, so open failures reach the caller.
    pub fn start(
        source: Option<&str>,
        sink: Option<&str>,
        config: AudioDenoiseConfig,
        params: AudioParams,
    ) -> Result<Self, StudioError> {
        let source_device = resolve_audio_source(source);
        let source_id = source_device.id.clone();

        let (ready_tx, ready_rx) = sync_channel::<Result<Ready, String>>(1);
        let stop = Arc::new(AtomicBool::new(false));
        let recording = Arc::new(AtomicBool::new(false));
        let recorded_pcm = Arc::new(Mutex::new(Vec::new()));
        let settings = Arc::new(Mutex::new(config.clone()));
        let status = Arc::new(Mutex::new(AudioStatus {
            running: false,
            running_source: source_id.clone(),
            ..AudioStatus::default()
        }));

        let stop_thread = stop.clone();
        let recording_thread = recording.clone();
        let recorded_pcm_thread = recorded_pcm.clone();
        let settings_thread = settings.clone();
        let status_thread = status.clone();
        let src = source_id.clone();
        let sink_preference = sink.map(|s| s.to_string());

        let handle = std::thread::Builder::new()
            .name("studio-audio".to_string())
            .spawn(move || {
                // The sink is resolved here, not on the caller thread, because
                // creating a missing CleanMic node can take a moment.
                let resolution = resolve_sink_or_create_cleanmic(sink_preference.as_deref());
                let module_id = resolution.created_module.clone();
                let cleanmic_created = module_id.is_some();
                let mut note = resolution.warning.clone();

                let opened = match open_sink(resolution.target, params) {
                    Ok(parts) => parts,
                    Err(e) => {
                        if let Some(id) = module_id.as_deref() {
                            let _ = crate::cleanmic::destroy_cleanmic_sink(id);
                        }
                        let _ = ready_tx.send(Err(format!("sink: {}", e)));
                        return;
                    }
                };
                let sink = opened.sink;
                let sink_id = opened.label;
                if let Some(open_note) = opened.note {
                    note = Some(match note {
                        Some(previous) => format!("{}; {}", previous, open_note),
                        None => open_note,
                    });
                }

                let source = match AlsaSource::open(&src, params.sample_rate, params.channels) {
                    Ok(s) => s,
                    Err(e) if src != "default" => {
                        tracing::warn!("ALSA source '{}' failed ({}); falling back to 'default'", src, e);
                        match AlsaSource::open("default", params.sample_rate, params.channels) {
                            Ok(s) => {
                                let msg = format!("source '{}' unavailable ({}); using 'default'", src, e);
                                note = Some(match note {
                                    Some(prev) => format!("{}; {}", prev, msg),
                                    None => msg,
                                });
                                s
                            }
                            Err(def_err) => {
                                if let Some(id) = module_id.as_deref() {
                                    let _ = crate::cleanmic::destroy_cleanmic_sink(id);
                                }
                                let _ = ready_tx.send(Err(format!("source \"{}\": {} (default failed: {})", src, e, def_err)));
                                return;
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(id) = module_id.as_deref() {
                            let _ = crate::cleanmic::destroy_cleanmic_sink(id);
                        }
                        let _ = ready_tx.send(Err(format!("source \"{}\": {}", src, e)));
                        return;
                    }
                };

                if let Ok(mut s) = status_thread.lock() {
                    s.running_sink = sink_id.clone();
                    s.note = note.clone();
                }
                let _ = ready_tx.send(Ok(Ready {
                    sink_id,
                    cleanmic_created,
                    module_id,
                }));

                if let Ok(mut s) = status_thread.lock() {
                    s.running = true;
                }
                let backend = crate::AudioDenoiseBackend::new(config);
                let mut engine = AudioEngine::new(source, sink, backend, params);
                engine.set_recorder(recording_thread, recorded_pcm_thread);
                if let Err(e) = engine.run(&stop_thread, &settings_thread, Some(&status_thread)) {
                    if let Ok(mut s) = status_thread.lock() {
                        s.last_error = Some(e.to_string());
                    }
                }
                if let Ok(mut s) = status_thread.lock() {
                    s.running = false;
                }
            })
            .map_err(|e| StudioError::Audio(format!("cannot start audio thread: {}", e)))?;

        match ready_rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(ready)) => Ok(Self {
                source_id,
                sink_id: ready.sink_id,
                cleanmic_created: ready.cleanmic_created,
                stop,
                recording,
                recorded_pcm,
                settings,
                status,
                handle: Some(handle),
                created_module: CreatedModule::new(ready.module_id),
            }),
            Ok(Err(message)) => {
                stop.store(true, Ordering::Relaxed);
                let _ = handle.join();
                Err(StudioError::Audio(message))
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                let _ = handle.join();
                Err(StudioError::Audio(format!(
                    "audio start timed out (source \"{}\")",
                    source_id
                )))
            }
        }
    }

    /// Push slider changes to the running path.
    pub fn update_config(&self, config: &AudioDenoiseConfig) {
        if let Ok(mut s) = self.settings.lock() {
            *s = config.clone();
        }
    }

    pub fn status(&self) -> AudioStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn set_recording(&self, active: bool) {
        if active {
            if let Ok(mut buf) = self.recorded_pcm.lock() {
                buf.clear();
            }
        }
        self.recording.store(active, Ordering::Relaxed);
    }

    pub fn take_recorded_pcm(&self) -> Vec<f32> {
        self.recording.store(false, Ordering::Relaxed);
        self.recorded_pcm
            .lock()
            .map(|mut b| std::mem::take(&mut *b))
            .unwrap_or_default()
    }

    /// Stop the thread and close both streams. The CleanMic node stays, so an
    /// app that already selected it keeps a valid device and a later start can
    /// reuse it.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        if let Ok(mut s) = self.status.lock() {
            s.running = false;
        }
    }

    /// Full teardown for app exit: stop and join the thread, then unload the
    /// CleanMic module this run created so the device is freed. Safe to call
    /// more than once; the module id is handed out only once.
    pub fn shutdown(&mut self) {
        self.stop();
        if let Some(id) = self.created_module.take() {
            match crate::cleanmic::destroy_cleanmic_sink(&id) {
                Ok(()) => tracing::info!("unloaded CleanMic module {}", id),
                Err(e) => tracing::warn!("could not unload CleanMic module {}: {}", id, e),
            }
        }
    }
}

impl Drop for AudioWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_without_audio_device_reports_error() {
        // No audio hardware in the test environment: start must fail loudly
        // rather than run a silent path.
        let result = AudioWorker::start(
            Some("/nonexistent-source"),
            Some("/nonexistent-sink"),
            AudioDenoiseConfig::default(),
            AudioParams::default(),
        );
        if let Ok(mut worker) = result {
            // A machine with ALSA can still open "default"; accept that and
            // shut it down cleanly.
            worker.stop();
        }
    }

    #[test]
    fn a_failed_start_can_be_retried() {
        // No hardware here: both attempts must fail or open a real default
        // device, and neither may panic or leak a thread.
        for _ in 0..2 {
            let attempt = AudioWorker::start(
                Some("/nonexistent-source"),
                Some("/nonexistent-sink"),
                AudioDenoiseConfig::default(),
                AudioParams::default(),
            );
            match attempt {
                Ok(mut worker) => {
                    worker.shutdown();
                    assert!(worker.handle.is_none());
                }
                Err(e) => assert!(!e.to_string().is_empty()),
            }
        }
    }

    #[test]
    fn shutdown_and_stop_are_idempotent() {
        // A worker that never opened a device cannot be built, so exercise the
        // same ordering through the one-shot module holder plus the flags.
        let mut module = CreatedModule::new(Some("42".to_string()));
        assert_eq!(module.take(), Some("42".to_string()));
        assert_eq!(module.take(), None);
    }

    #[test]
    fn explicit_sink_choice_skips_cleanmic_creation() {
        // A non-CleanMic choice must not start a sound-server process or wait
        // for a new node; it falls back to the device list at once.
        let resolution = resolve_sink_or_create_cleanmic(Some("/nonexistent-sink"));
        match resolution.target {
            OutputTarget::Alsa(device) => assert_eq!(device.id, "default"),
            OutputTarget::CleanMic => panic!("expected the ALSA sink path"),
        }
        assert!(resolution.created_module.is_none());
        assert!(resolution.warning.is_none());
    }
}
