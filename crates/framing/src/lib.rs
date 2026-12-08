//! Auto-framing: smooth crop+zoom to keep subject centered.

use studio_core::{AutoFrameConfig, EffectBackend, RawFrame, StudioError};
use tracing::info;

pub struct FramingBackend {
    config: AutoFrameConfig,
    pub enabled: bool,
    level: f32,
}

impl FramingBackend {
    pub fn new(config: AutoFrameConfig) -> Self {
        let enabled = config.enabled;
        Self {
            config,
            enabled,
            level: 1.0,
        }
    }
}

impl Default for FramingBackend {
    fn default() -> Self {
        Self::new(AutoFrameConfig::default())
    }
}

impl EffectBackend for FramingBackend {
    fn name(&self) -> &str {
        "framing"
    }

    fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing framing backend (min_zoom={}, max_zoom={})",
            self.config.min_zoom, self.config.max_zoom
        );
        Ok(())
    }

    fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        if !self.enabled || self.level <= 0.0 {
            return Ok(());
        }
        // Stub: detect face, compute crop region with smoothing, apply digital zoom.
        let _ = frame;
        Ok(())
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.config.enabled = enabled;
    }

    fn set_level(&mut self, level: f32) {
        self.level = level.clamp(0.0, 1.0);
    }
}

impl FramingBackend {
    pub fn config(&self) -> &AutoFrameConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut AutoFrameConfig {
        &mut self.config
    }
}
