//! Hardware-free proof that the audio path moves real PCM values:
//! synthetic source -> denoise backend -> sink.

use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use studio_audio::{
    is_monitor_device, resolve_audio_sink, resolve_audio_source, AudioAvailability,
    AudioDenoiseBackend, AudioEngine, AudioParams, PcmSink, PcmSource,
};
use studio_core::{AudioDenoiseConfig, StudioError};

struct VecSource {
    data: Vec<i16>,
    pos: usize,
    channels: usize,
}

impl VecSource {
    fn new(data: Vec<i16>, channels: usize) -> Self {
        Self {
            data,
            pos: 0,
            channels,
        }
    }
}

impl PcmSource for VecSource {
    fn read(&mut self, out: &mut [i16]) -> Result<usize, StudioError> {
        let want_frames = out.len() / self.channels;
        let left_frames = (self.data.len() - self.pos) / self.channels;
        let frames = left_frames.min(want_frames);
        let samples = frames * self.channels;
        out[..samples].copy_from_slice(&self.data[self.pos..self.pos + samples]);
        self.pos += samples;
        Ok(frames)
    }
}

#[derive(Default)]
struct CollectSink {
    data: Vec<i16>,
    writes: usize,
}

impl PcmSink for CollectSink {
    fn write(&mut self, data: &[i16]) -> Result<(), StudioError> {
        self.data.extend_from_slice(data);
        self.writes += 1;
        Ok(())
    }
}

/// Pass-through denoise backend: it is in the path but changes no samples, so
/// equality with the source data proves the path is lossless.
fn pass_through_backend() -> AudioDenoiseBackend {
    let cfg = AudioDenoiseConfig {
        enabled: true,
        vad_threshold: 0.0,
        echo_cancel: false,
        level: 1.0,
        echo_cancel_delay: 1,
    };
    AudioDenoiseBackend::with_availability(
        cfg,
        AudioAvailability {
            pipewire: true,
            rnnoise: false,
            aec: false,
        },
    )
}

fn ramp(frames: usize) -> Vec<i16> {
    (0..frames)
        .map(|i| ((i as i32 * 137) % 20_000 - 10_000) as i16)
        .collect()
}

#[test]
fn audio_path_carries_real_samples_mono() {
    let source_data = ramp(480);
    let params = AudioParams::new(48_000, 1, 480);
    let mut engine = AudioEngine::new(
        VecSource::new(source_data.clone(), 1),
        CollectSink::default(),
        pass_through_backend(),
        params,
    );

    let frames = engine.run_block().unwrap();
    assert_eq!(frames, 480);
    assert_eq!(engine.params().sample_rate, 48_000);
    assert_eq!(engine.params().channels, 1);

    let sink = engine.sink();
    assert_eq!(sink.writes, 1);
    assert_eq!(sink.data.len(), 480);
    assert_eq!(sink.data, source_data, "sink must receive the source PCM");
    assert!(
        sink.data.iter().any(|s| *s != 0),
        "samples must not be zero"
    );
    assert!(engine.peak() > 0.0);
}

#[test]
fn audio_path_respects_channels_and_block_size() {
    // Stereo, 240 frames per block -> 480 interleaved samples per block.
    let source_data = ramp(960);
    let params = AudioParams::new(48_000, 2, 240);
    let mut engine = AudioEngine::new(
        VecSource::new(source_data.clone(), 2),
        CollectSink::default(),
        pass_through_backend(),
        params,
    );

    assert_eq!(engine.run_block().unwrap(), 240);
    assert_eq!(engine.run_block().unwrap(), 240);
    assert_eq!(engine.run_block().unwrap(), 0);

    let sink = engine.sink();
    assert_eq!(sink.writes, 2);
    assert_eq!(sink.data.len(), 960);
    assert_eq!(sink.data, source_data);
}

#[test]
fn audio_engine_reports_real_frames() {
    let mut engine = AudioEngine::new(
        VecSource::new(ramp(960), 1),
        CollectSink::default(),
        pass_through_backend(),
        AudioParams::default(),
    );
    let stop = AtomicBool::new(false);
    let settings = Mutex::new(AudioDenoiseConfig::default());
    // One block, then stop so the run loop exits.
    engine.run_block().unwrap();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    engine.run(&stop, &settings, None).unwrap();
    assert_eq!(engine.frames(), 480);
    assert_eq!(engine.blocks(), 1);
}

#[test]
fn audio_source_defaults_to_system_default() {
    let source = resolve_audio_source(Some("/nonexistent"));
    assert_eq!(source.id, "default");
    let sink = resolve_audio_sink(Some("/nonexistent"));
    assert_eq!(sink.id, "default");
    assert!(!sink.is_source);
}

#[test]
fn monitor_nodes_are_not_sources() {
    assert!(is_monitor_device(
        "alsa_output.pci.monitor",
        "Monitor of Speakers"
    ));
    assert!(is_monitor_device("loopback", "Loopback device"));
    assert!(is_monitor_device("null", "Discard all samples"));
    assert!(!is_monitor_device("default", "Default device"));
    assert!(!is_monitor_device("hw:CARD=USB,DEV=0", "USB microphone"));
}
