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
        // Deterministic placeholder: unsharp-mask sharpening scaled by level.
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w < 3 || h < 3 {
            return Ok(());
        }
        let original = frame.data.clone();
        let amount = self.level;
        for y in 1..(h - 1) {
            for x in 1..(w - 1) {
                for c in 0..3usize {
                    let idx = (y * w + x) * 3 + c;
                    let center = original[idx] as f32;
                    let up = original[((y - 1) * w + x) * 3 + c] as f32;
                    let down = original[((y + 1) * w + x) * 3 + c] as f32;
                    let left = original[(y * w + (x - 1)) * 3 + c] as f32;
                    let right = original[(y * w + (x + 1)) * 3 + c] as f32;
                    let laplacian = 4.0 * center - (up + down + left + right);
                    let val = center + amount * laplacian;
                    frame.data[idx] = val.clamp(0.0, 255.0) as u8;
                }
            }
        }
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
