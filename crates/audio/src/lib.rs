//! Audio denoise backend: PipeWire filter-chain (RNNoise) + echo cancel.

use studio_core::{AudioBackend, AudioDenoiseConfig, StudioError};
use tracing::info;

pub struct AudioDenoiseBackend {
    config: AudioDenoiseConfig,
    pub enabled: bool,
    /// Adaptive filter weights for echo cancellation (NLMS).
    aec_weights: Vec<f32>,
    aec_delay_line: Vec<f32>,
    frames_processed: u64,
    last_rms: f32,
}

impl AudioDenoiseBackend {
    pub fn new(config: AudioDenoiseConfig) -> Self {
        let enabled = config.enabled;
        Self {
            config,
            enabled,
            aec_weights: vec![0.0; 64],
            aec_delay_line: vec![0.0; 64],
            frames_processed: 0,
            last_rms: 0.0,
        }
    }

    /// Generate a PipeWire filter-chain config snippet for RNNoise.
    pub fn filter_chain_config(&self) -> String {
        format!(
            "context.modules = [\n  {{ name = libpipewire-module-filter-chain\n    args = {{\n      node.description = \"Studio Effects Denoise\"\n      media.name = \"Studio Effects Denoise\"\n      filter.graph = {{\n        nodes = [\n          {{ type = ladspa name = rnnoise plugin = librnnoise_ladspa label = noise_suppressor control = {{ \"VAD Threshold\" = {} }} }}\n        ]\n        inputs = [ \"rnnoise:Input\" ]\n        outputs = [ \"rnnoise:Output\" ]\n      }}\n      capture.props = {{ node.name = \"studio_denoise_capture\" }}\n      playback.props = {{ node.name = \"studio_denoise_playback\" }}\n    }}\n  }}\n]\n",
            self.config.vad_threshold
        )
    }

    /// Simple RNNoise-like noise gate + smoothing (deterministic placeholder
    /// structured for real RNNoise swap-in).
    fn denoise(&self, samples: &mut [f32]) {
        let threshold = self.config.vad_threshold;
        let mut prev = 0.0f32;
        for s in samples.iter_mut() {
            let mag = s.abs();
            if mag < threshold * 0.05 {
                *s = 0.0;
            } else {
                let v = *s;
                *s = prev * 0.2 + v * 0.8;
                prev = *s;
            }
        }
    }

    /// NLMS echo cancellation.
    fn echo_cancel(&mut self, samples: &mut [f32]) {
        if !self.config.echo_cancel {
            return;
        }
        let mu = 0.05f32;
        let eps = 1e-6f32;
        for s in samples.iter_mut() {
            let x = *s;
            // push new sample into delay line
            for j in (1..self.aec_delay_line.len()).rev() {
                self.aec_delay_line[j] = self.aec_delay_line[j - 1];
            }
            self.aec_delay_line[0] = x;
            // estimate echo
            let mut y_hat = 0.0f32;
            for (w, d) in self.aec_weights.iter().zip(self.aec_delay_line.iter()) {
                y_hat += w * d;
            }
            let e = x - y_hat;
            // update weights
            let norm: f32 = self.aec_delay_line.iter().map(|d| d * d).sum::<f32>() + eps;
            for (w, d) in self.aec_weights.iter_mut().zip(self.aec_delay_line.iter()) {
                *w += mu * e * d / norm;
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
            "Initializing audio denoise (vad_threshold={}, echo_cancel={})",
            self.config.vad_threshold, self.config.echo_cancel
        );
        // Write PipeWire filter-chain config (represented in-memory).
        Ok(())
    }

    fn process_audio(&mut self, samples: &mut [f32]) -> Result<(), StudioError> {
        if !self.enabled {
            return Ok(());
        }
        self.denoise(samples);
        self.echo_cancel(samples);
        // compute RMS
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

    fn set_level(&mut self, _level: f32) {}

    fn set_vad_threshold(&mut self, v: f32) {
        self.config.vad_threshold = v;
    }

    fn set_echo_cancel(&mut self, v: bool) {
        self.config.echo_cancel = v;
    }
}

impl AudioDenoiseBackend {
    pub fn config(&self) -> &AudioDenoiseConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut AudioDenoiseConfig {
        &mut self.config
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.config.enabled = enabled;
    }
}
