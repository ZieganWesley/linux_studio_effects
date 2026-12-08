//! Segmentation backend: foreground/background mask for portrait blur.

use studio_core::{EffectBackend, RawFrame, StudioError};
use tracing::info;

pub struct SegmentationBackend {
    pub enabled: bool,
    level: f32,
    model_name: String,
}

impl SegmentationBackend {
    pub fn new(model_name: &str) -> Self {
        Self {
            enabled: true,
            level: 1.0,
            model_name: model_name.to_string(),
        }
    }
}

impl Default for SegmentationBackend {
    fn default() -> Self {
        Self::new("rvm")
    }
}

impl EffectBackend for SegmentationBackend {
    fn name(&self) -> &str {
        "segmentation"
    }

    fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing segmentation backend with model: {}",
            self.model_name
        );
        Ok(())
    }

    fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        if !self.enabled || self.level <= 0.0 {
            return Ok(());
        }
        // Stub: real impl runs ONNX segmentation model, produces mask,
        // then blurs background pixels based on level.
        // frame.data is modified in-place.
        let _ = frame;
        Ok(())
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    fn set_level(&mut self, level: f32) {
        self.level = level.clamp(0.0, 1.0);
    }
}
