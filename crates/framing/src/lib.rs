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
        // Deterministic placeholder: center-zoom the frame by a factor derived
        // from level and auto_frame config.
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 {
            return Ok(());
        }
        let zoom =
            1.0 + (self.level * (self.config.max_zoom - 1.0)).min(self.config.max_zoom - 1.0);
        if zoom <= 1.0 {
            return Ok(());
        }
        let original = frame.data.clone();
        let cx = w as f32 / 2.0;
        let cy = h as f32 / 2.0;
        for y in 0..h {
            for x in 0..w {
                let sx = ((x as f32 - cx) / zoom + cx).clamp(0.0, (w - 1) as f32);
                let sy = ((y as f32 - cy) / zoom + cy).clamp(0.0, (h - 1) as f32);
                let x0 = sx.floor() as usize;
                let y0 = sy.floor() as usize;
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let fx = sx - x0 as f32;
                let fy = sy - y0 as f32;
                let idx = (y * w + x) * 3;
                for c in 0..3usize {
                    let v00 = original[(y0 * w + x0) * 3 + c] as f32;
                    let v10 = original[(y0 * w + x1) * 3 + c] as f32;
                    let v01 = original[(y1 * w + x0) * 3 + c] as f32;
                    let v11 = original[(y1 * w + x1) * 3 + c] as f32;
                    let val = v00 * (1.0 - fx) * (1.0 - fy)
                        + v10 * fx * (1.0 - fy)
                        + v01 * (1.0 - fx) * fy
                        + v11 * fx * fy;
                    frame.data[idx + c] = val.clamp(0.0, 255.0) as u8;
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

impl FramingBackend {
    pub fn config(&self) -> &AutoFrameConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut AutoFrameConfig {
        &mut self.config
    }
}
