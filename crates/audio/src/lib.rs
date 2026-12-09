//! Audio denoise backend and the real capture -> denoise -> sink path.

use studio_core::{AudioBackend, AudioDenoiseConfig, StudioError};
use tracing::info;

pub mod alsa;
pub mod cleanmic;
pub mod engine;
pub mod pulse;
pub mod worker;

pub use alsa::{
    available_audio_sinks, available_audio_sources, is_monitor_device, list_pcm_devices,
    resolve_audio_sink, resolve_audio_source, AlsaSink, AlsaSource, AudioDevice,
};
pub use cleanmic::is_cleanmic_sink_name;
pub use engine::{
    apply_audio_settings, AudioEngine, AudioParams, AudioStatus, PcmSink, PcmSource,
    DEFAULT_BLOCK_FRAMES, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE,
};
pub use pulse::PulseSink;
pub use worker::{resolve_sink_or_create_cleanmic, AudioWorker, OutputTarget, SinkResolution};

/// Availability of optional PipeWire/RNNoise/AEC pieces for graceful fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioAvailability {
    pub pipewire: bool,
    pub rnnoise: bool,
    pub aec: bool,
}

impl Default for AudioAvailability {
    fn default() -> Self {
        Self {
            pipewire: true,
            rnnoise: true,
            aec: true,
        }
    }
}

impl AudioAvailability {
    pub fn from_env() -> Self {
        let pipewire = std::env::var("STUDIO_PIPEWIRE_AVAILABLE")
            .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
            .unwrap_or(true);
        let rnnoise = std::env::var("STUDIO_RNNOISE_AVAILABLE")
            .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
            .unwrap_or(true);
        let aec = std::env::var("STUDIO_AEC_AVAILABLE")
            .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
            .unwrap_or(true);
        Self {
            pipewire,
            rnnoise,
            aec,
        }
    }

    pub fn all_available(&self) -> bool {
        self.pipewire && self.rnnoise && self.aec
    }
}

pub struct AudioDenoiseBackend {
    config: AudioDenoiseConfig,
    pub enabled: bool,
    /// Adaptive filter weights for echo cancellation (NLMS).
    aec_weights: Vec<f32>,
    aec_delay_line: Vec<f32>,
    frames_processed: u64,
    last_rms: f32,
    double_talk: bool,
    last_delay_estimate: usize,
    prev_sample: f32,
    /// Availability of optional pieces.
    pub availability: AudioAvailability,
}

impl AudioDenoiseBackend {
    pub fn new(config: AudioDenoiseConfig) -> Self {
        Self::with_availability(config, AudioAvailability::default())
    }

    pub fn with_availability(config: AudioDenoiseConfig, availability: AudioAvailability) -> Self {
        let enabled = config.enabled;
        let delay = config.echo_cancel_delay.max(1);
        Self {
            config,
            enabled,
            aec_weights: vec![0.0; delay],
            aec_delay_line: vec![0.0; delay],
            frames_processed: 0,
            last_rms: 0.0,
            double_talk: false,
            last_delay_estimate: 0,
            prev_sample: 0.0,
            availability,
        }
    }

    pub fn fallback_active(&self) -> bool {
        !self.availability.all_available()
    }

    pub fn double_talk_active(&self) -> bool {
        self.double_talk
    }

    pub fn last_delay_estimate(&self) -> usize {
        self.last_delay_estimate
    }

    /// Cross-correlation based echo delay estimation.
    pub fn estimate_echo_delay(&mut self, reference: &[f32], mic: &[f32]) -> usize {
        if reference.is_empty() || mic.is_empty() {
            return self.config.echo_cancel_delay.max(1);
        }
        let max_delay = self
            .config
            .echo_cancel_delay
            .max(1)
            .min(reference.len())
            .min(mic.len());
        let mut best = 1usize;
        let mut best_corr = f32::MIN;
        for d in 1..=max_delay {
            let mut corr = 0.0f32;
            let n = reference.len().min(mic.len().saturating_sub(d));
            for i in 0..n {
                corr += reference[i] * mic[i + d];
            }
            if corr > best_corr {
                best_corr = corr;
                best = d;
            }
        }
        self.last_delay_estimate = best; // note: &self immutable issue
        best
    }

    /// Generate a PipeWire filter-chain config snippet for RNNoise (+ optional AEC).
    pub fn filter_chain_config(&self) -> String {
        if !self.availability.pipewire {
            return String::from("# PipeWire unavailable: software fallback mode active\n");
        }
        let mut nodes = String::from(
            "          { type = ladspa name = rnnoise plugin = librnnoise_ladspa label = noise_suppressor control = { \"VAD Threshold\" = VAD } }\n",
        )
        .replace("VAD", &self.config.vad_threshold.to_string());
        if self.config.echo_cancel && self.availability.aec {
            nodes.push_str(
                "          { type = ladspa name = aec plugin = libspeexdsp label = echo_cancel control = { \"Delay (ms)\" = DELAY } }\n",
            );
            nodes = nodes.replace("DELAY", &self.config.echo_cancel_delay.to_string());
        }
        format!(
            "context.modules = [\n  {{ name = libpipewire-module-filter-chain\n    args = {{\n      node.description = \"Studio Effects Denoise\"\n      media.name = \"Studio Effects Denoise\"\n      filter.graph = {{\n        nodes = [\n{nodes}        ]\n        inputs = [ \"rnnoise:Input\" ]\n        outputs = [ \"rnnoise:Output\" ]\n      }}\n      capture.props = {{ node.name = \"studio_denoise_capture\" }}\n      playback.props = {{ node.name = \"studio_denoise_playback\" }}\n    }}\n  }}\n]\n",
            nodes = nodes
        )
    }

    /// Simple RNNoise-like noise gate + smoothing (deterministic placeholder
    /// structured for real RNNoise swap-in).
    fn denoise(&mut self, samples: &mut [f32]) {
        if !self.availability.rnnoise {
            return;
        }
        let threshold = self.config.vad_threshold;
        let level = self.config.level.clamp(0.0, 1.0);
        for s in samples.iter_mut() {
            let raw = *s;
            let mag = raw.abs();
            let denoised = if mag < threshold * 0.05 {
                self.prev_sample *= 0.5;
                0.0
            } else {
                let smoothed = self.prev_sample * 0.2 + raw * 0.8;
                self.prev_sample = smoothed;
                smoothed
            };
            *s = raw * (1.0 - level) + denoised * level;
        }
    }

    /// NLMS echo cancellation.
    fn echo_cancel(&mut self, samples: &mut [f32]) {
        if !self.config.echo_cancel || !self.availability.aec {
            return;
        }
        // resize buffers to configured delay
        let delay = self.config.echo_cancel_delay.max(1);
        if self.aec_weights.len() != delay {
            self.aec_weights = vec![0.0; delay];
            self.aec_delay_line = vec![0.0; delay];
        }
        let delay_energy: f32 = self.aec_delay_line.iter().map(|d| d * d).sum();
        let mic_energy: f32 = samples.iter().map(|s| s * s).sum();
        self.double_talk = delay_energy > 1e-6 && mic_energy > 4.0 * delay_energy;
        let mu = 0.05f32;
        let eps = 1e-6f32;
        for s in samples.iter_mut() {
            let x = *s;
            for j in (1..self.aec_delay_line.len()).rev() {
                self.aec_delay_line[j] = self.aec_delay_line[j - 1];
            }
            self.aec_delay_line[0] = x;
            let mut y_hat = 0.0f32;
            for (w, d) in self.aec_weights.iter().zip(self.aec_delay_line.iter()) {
                y_hat += w * d;
            }
            let e = x - y_hat;
            if !self.double_talk {
                let norm: f32 = self.aec_delay_line.iter().map(|d| d * d).sum::<f32>() + eps;
                for (w, d) in self.aec_weights.iter_mut().zip(self.aec_delay_line.iter()) {
                    *w += mu * e * d / norm;
                }
            }
            *s = e;
        }
    }

    pub fn frames_processed(&self) -> u64 {
        self.frames_processed
    }

    pub fn last_rms(&self) -> f32 {
        self.last_rms
    }
}

impl Default for AudioDenoiseBackend {
    fn default() -> Self {
        Self::new(AudioDenoiseConfig::default())
    }
}

impl AudioBackend for AudioDenoiseBackend {
    fn name(&self) -> &str {
        "audio-denoise"
    }

    fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing audio denoise (vad_threshold={}, echo_cancel={}, pipewire={}, rnnoise={}, aec={})",
            self.config.vad_threshold,
            self.config.echo_cancel,
            self.availability.pipewire,
            self.availability.rnnoise,
            self.availability.aec
        );
        if !self.availability.pipewire {
            info!("PipeWire unavailable: running in software fallback mode");
        }
        Ok(())
    }

    fn process_audio(&mut self, samples: &mut [f32]) -> Result<(), StudioError> {
        if !self.enabled {
            return Ok(());
        }
        // If PipeWire unavailable, still apply software fallback denoise/AEC.
        self.denoise(samples);
        self.echo_cancel(samples);
        if !samples.is_empty() {
            let sq: f32 = samples.iter().map(|s| s * s).sum();
            self.last_rms = (sq / samples.len() as f32).sqrt();
        }
        self.frames_processed += 1;
        Ok(())
    }

    fn release(&mut self) {
        self.enabled = false;
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.config.enabled = enabled;
    }

    fn set_level(&mut self, level: f32) {
        self.config.level = level.clamp(0.0, 1.0);
    }

    fn set_vad_threshold(&mut self, v: f32) {
        self.config.vad_threshold = v;
    }

    fn set_echo_cancel(&mut self, v: bool) {
        self.config.echo_cancel = v;
    }

    fn set_echo_cancel_delay(&mut self, v: usize) {
        self.config.echo_cancel_delay = v.max(1);
    }
}

impl AudioDenoiseBackend {
    pub fn config(&self) -> &AudioDenoiseConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut AudioDenoiseConfig {
        &mut self.config
    }
}
