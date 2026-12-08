//! Audio denoise backend: PipeWire filter-chain (RNNoise) + echo cancel.

use studio_core::{AudioBackend, AudioDenoiseConfig, StudioError};
use tracing::info;

pub struct AudioDenoiseBackend {
    config: AudioDenoiseConfig,
    pub enabled: bool,
}

impl AudioDenoiseBackend {
    pub fn new(config: AudioDenoiseConfig) -> Self {
        let enabled = config.enabled;
        Self { config, enabled }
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
        // Stub: write PipeWire filter-chain config, reload PipeWire.
        Ok(())
    }

    fn process_audio(&mut self, samples: &mut [f32]) -> Result<(), StudioError> {
        if !self.enabled {
            return Ok(());
        }
        // Stub: apply RNNoise denoising to samples.
        let _ = samples;
        Ok(())
    }

    fn release(&mut self) {
        self.enabled = false;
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
