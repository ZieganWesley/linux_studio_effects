//! Capture -> denoise -> sink audio engine.
//!
//! The engine works on one fixed internal format (48 kHz by default, mono or
//! the configured channel count). ALSA converts the device rate once at stream
//! setup, so no per-block resampling happens here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use studio_core::{AudioBackend, AudioDenoiseConfig, StudioError};

use crate::AudioDenoiseBackend;

pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
pub const DEFAULT_CHANNELS: u16 = 1;
pub const DEFAULT_BLOCK_FRAMES: usize = 480;

/// A real or synthetic PCM capture endpoint.
pub trait PcmSource {
    /// Read interleaved i16 samples. Returns the number of frames read; 0 means
    /// "nothing available right now".
    fn read(&mut self, out: &mut [i16]) -> Result<usize, StudioError>;
}

/// A real or synthetic PCM output endpoint.
pub trait PcmSink {
    fn write(&mut self, data: &[i16]) -> Result<(), StudioError>;
}

impl<T: PcmSink + ?Sized> PcmSink for Box<T> {
    fn write(&mut self, data: &[i16]) -> Result<(), StudioError> {
        (**self).write(data)
    }
}

/// Fixed stream shape used for capture, denoise and playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioParams {
    pub sample_rate: u32,
    pub channels: u16,
    pub block_frames: usize,
}

impl AudioParams {
    pub fn new(sample_rate: u32, channels: u16, block_frames: usize) -> Self {
        Self {
            sample_rate,
            channels: channels.max(1),
            block_frames: block_frames.max(1),
        }
    }

    pub fn samples_per_block(&self) -> usize {
        self.block_frames * self.channels as usize
    }
}

impl Default for AudioParams {
    fn default() -> Self {
        Self::new(DEFAULT_SAMPLE_RATE, DEFAULT_CHANNELS, DEFAULT_BLOCK_FRAMES)
    }
}

/// Progress of a running audio path, shared with the UI.
#[derive(Debug, Clone, Default)]
pub struct AudioStatus {
    pub running: bool,
    pub frames: u64,
    pub blocks: u64,
    pub peak: f32,
    pub last_error: Option<String>,
    pub running_source: String,
    pub running_sink: String,
    /// Short note about the sink setup, e.g. a newly created CleanMic node.
    pub note: Option<String>,
}

/// Apply live UI settings to a denoise backend.
pub fn apply_audio_settings(backend: &mut impl AudioBackend, cfg: &AudioDenoiseConfig) {
    backend.set_enabled(cfg.enabled);
    backend.set_level(cfg.level);
    backend.set_vad_threshold(cfg.vad_threshold);
    backend.set_echo_cancel(cfg.echo_cancel);
    backend.set_echo_cancel_delay(cfg.echo_cancel_delay);
}

pub struct AudioEngine<S: PcmSource, K: PcmSink> {
    source: S,
    sink: K,
    backend: AudioDenoiseBackend,
    params: AudioParams,
    samples_in: Vec<i16>,
    mix: Vec<f32>,
    samples_out: Vec<i16>,
    frames: u64,
    blocks: u64,
    peak: f32,
}

impl<S: PcmSource, K: PcmSink> AudioEngine<S, K> {
    pub fn new(source: S, sink: K, backend: AudioDenoiseBackend, params: AudioParams) -> Self {
        let samples = params.samples_per_block();
        Self {
            source,
            sink,
            backend,
            params,
            samples_in: vec![0; samples],
            mix: vec![0.0; samples],
            samples_out: vec![0; samples],
            frames: 0,
            blocks: 0,
            peak: 0.0,
        }
    }

    pub fn params(&self) -> AudioParams {
        self.params
    }

    pub fn sink(&self) -> &K {
        &self.sink
    }

    pub fn backend(&self) -> &AudioDenoiseBackend {
        &self.backend
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    pub fn peak(&self) -> f32 {
        self.peak
    }

    /// Move one block: capture -> denoise -> sink. Returns the frame count.
    pub fn run_block(&mut self) -> Result<usize, StudioError> {
        let want = self.params.samples_per_block();
        let frames = self.source.read(&mut self.samples_in[..want])?;
        if frames == 0 {
            return Ok(0);
        }
        let channels = self.params.channels as usize;
        let samples = (frames * channels).min(want);

        for (dst, src) in self.mix[..samples]
            .iter_mut()
            .zip(&self.samples_in[..samples])
        {
            *dst = *src as f32 / 32768.0;
        }
        self.backend.process_audio(&mut self.mix[..samples])?;
        for (dst, src) in self.samples_out[..samples]
            .iter_mut()
            .zip(&self.mix[..samples])
        {
            *dst = (*src * 32768.0).clamp(-32768.0, 32767.0).round() as i16;
        }
        let block_peak = self.mix[..samples]
            .iter()
            .fold(0.0f32, |acc, s| acc.max(s.abs()));
        self.peak = block_peak;
        self.sink.write(&self.samples_out[..samples])?;

        self.frames += frames as u64;
        self.blocks += 1;
        Ok(frames)
    }

    /// Run until `stop` is set. `settings` is applied once per block so UI
    /// sliders take effect without reopening the stream.
    pub fn run(
        &mut self,
        stop: &AtomicBool,
        settings: &Mutex<AudioDenoiseConfig>,
        status: Option<&Arc<Mutex<AudioStatus>>>,
    ) -> Result<(), StudioError> {
        while !stop.load(Ordering::Relaxed) {
            if let Ok(cfg) = settings.lock() {
                apply_audio_settings(&mut self.backend, &cfg);
            }
            let frames = self.run_block()?;
            if frames == 0 {
                // Source has no data yet; do not busy-spin.
                std::thread::sleep(Duration::from_millis(2));
            }
            if let Some(status) = status {
                if let Ok(mut s) = status.lock() {
                    s.frames = self.frames;
                    s.blocks = self.blocks;
                    s.peak = self.peak;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct CountingSource {
        left: usize,
    }

    impl PcmSource for CountingSource {
        fn read(&mut self, out: &mut [i16]) -> Result<usize, StudioError> {
            let n = self.left.min(out.len() / 2);
            out[..n * 2].fill(1000);
            self.left -= n;
            Ok(n)
        }
    }

    struct NullSink;

    impl PcmSink for NullSink {
        fn write(&mut self, _data: &[i16]) -> Result<(), StudioError> {
            Ok(())
        }
    }

    #[test]
    fn samples_per_block_accounts_for_channels() {
        let p = AudioParams::new(48_000, 2, 480);
        assert_eq!(p.samples_per_block(), 960);
    }

    #[test]
    fn block_returns_frame_count() {
        let params = AudioParams::new(48_000, 2, 8);
        let source = CountingSource { left: 8 };
        let backend = AudioDenoiseBackend::default();
        let mut engine = AudioEngine::new(source, NullSink, backend, params);
        assert_eq!(engine.run_block().unwrap(), 8);
        assert_eq!(engine.frames(), 8);
        assert_eq!(engine.run_block().unwrap(), 0);
    }
}
