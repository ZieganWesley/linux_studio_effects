//! Live camera upscaler: restore sharpness after digital zoom.

use studio_core::{EffectBackend, RawFrame, StudioError, UpscalerConfig};
use tracing::info;

pub struct UpscalerBackend {
    config: UpscalerConfig,
    pub enabled: bool,
    level: f32,
}

impl UpscalerBackend {
    pub fn new(config: UpscalerConfig) -> Self {
        let enabled = config.enabled;
        Self {
            config,
            enabled,
            level: 1.0,
        }
    }
}

impl Default for UpscalerBackend {
    fn default() -> Self {
        Self::new(UpscalerConfig::default())
    }
}

impl EffectBackend for UpscalerBackend {
    fn name(&self) -> &str {
        "upscaler"
    }

    fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing upscaler (scale={}, model={:?})",
            self.config.scale_factor, self.config.model
        );
        Ok(())
    }

    fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        if !self.enabled || self.level <= 0.0 {
            return Ok(());
        }
        // Stub: run ESRGAN-tiny/FSRCNN ONNX model on NPU, upscale frame.
        // Output resolution changes; caller must handle buffer resize.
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

impl UpscalerBackend {
    pub fn config(&self) -> &UpscalerConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut UpscalerConfig {
        &mut self.config
    }
}
