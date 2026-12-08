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
        // Deterministic placeholder: treat a central ellipse as foreground,
        // apply a box blur to background pixels scaled by level.
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 {
            return Ok(());
        }
        let cx = w as f32 / 2.0;
        let cy = h as f32 / 2.0;
        let rx = w as f32 * 0.3;
        let ry = h as f32 * 0.35;
        let radius = (self.level * 4.0).max(1.0) as usize;
        let original = frame.data.clone();
        for y in 0..h {
            for x in 0..w {
                let dx = (x as f32 - cx) / rx;
                let dy = (y as f32 - cy) / ry;
                if dx * dx + dy * dy <= 1.0 {
                    continue; // foreground: keep sharp
                }
                // background: box blur
                let mut r = 0u32;
                let mut g = 0u32;
                let mut b = 0u32;
                let mut count = 0u32;
                for dy in 0..=(radius * 2) {
                    for dx in 0..=(radius * 2) {
                        let nx = x as isize + dx as isize - radius as isize;
                        let ny = y as isize + dy as isize - radius as isize;
                        if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                            let idx = (ny as usize * w + nx as usize) * 3;
                            r += original[idx] as u32;
                            g += original[idx + 1] as u32;
                            b += original[idx + 2] as u32;
                            count += 1;
                        }
                    }
                }
                if count > 0 {
                    let idx = (y * w + x) * 3;
                    frame.data[idx] = r.checked_div(count).unwrap_or(0) as u8;
                    frame.data[idx + 1] = g.checked_div(count).unwrap_or(0) as u8;
                    frame.data[idx + 2] = b.checked_div(count).unwrap_or(0) as u8;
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
    }

    fn set_level(&mut self, level: f32) {
        self.level = level.clamp(0.0, 1.0);
    }
}
