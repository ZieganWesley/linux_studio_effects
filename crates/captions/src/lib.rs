//! Auto captions: live STT overlay for video calls.

use studio_core::{CaptionConfig, EffectBackend, RawFrame, StudioError};
use tracing::info;

pub struct CaptionsBackend {
    config: CaptionConfig,
    pub enabled: bool,
}

impl CaptionsBackend {
    pub fn new(config: CaptionConfig) -> Self {
        let enabled = config.enabled;
        Self { config, enabled }
    }
}

impl Default for CaptionsBackend {
    fn default() -> Self {
        Self::new(CaptionConfig::default())
    }
}

impl CaptionsBackend {
    pub fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing captions (lang={}, position={:?})",
            self.config.language, self.config.overlay_position
        );
        // Stub: set up PipeWire monitor capture + Whisper NPU pipeline + overlay.
        Ok(())
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.config.enabled = enabled;
    }

    pub fn config(&self) -> &CaptionConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut CaptionConfig {
        &mut self.config
    }
}

impl EffectBackend for CaptionsBackend {
    fn name(&self) -> &str {
        "captions"
    }

    fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing captions (lang={}, position={:?})",
            self.config.language, self.config.overlay_position
        );
        Ok(())
    }

    fn process(&mut self, _frame: &mut RawFrame) -> Result<(), StudioError> {
        Ok(())
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.config.enabled = enabled;
    }

    fn set_level(&mut self, _level: f32) {}
}
