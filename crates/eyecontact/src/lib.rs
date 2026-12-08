//! Eye contact correction: redirect gaze to appear looking at camera.

use studio_core::{EffectBackend, EyeContactMode, RawFrame, StudioError};
use tracing::info;

pub struct EyeContactBackend {
    mode: EyeContactMode,
    enabled: bool,
    level: f32,
}

impl EyeContactBackend {
    pub fn new(mode: EyeContactMode) -> Self {
        let enabled = mode != EyeContactMode::Off;
        Self {
            mode,
            enabled,
            level: 0.5,
        }
    }
}

impl Default for EyeContactBackend {
    fn default() -> Self {
        Self::new(EyeContactMode::Off)
    }
}

impl EffectBackend for EyeContactBackend {
    fn name(&self) -> &str {
        "eyecontact"
    }

    fn init(&mut self) -> Result<(), StudioError> {
        info!("Initializing eye contact backend (mode: {:?})", self.mode);
        Ok(())
    }

    fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        if !self.enabled || self.level <= 0.0 || self.mode == EyeContactMode::Off {
            return Ok(());
        }
        // Deterministic placeholder: shift the upper-middle band (eye region)
        // horizontally toward center by an amount scaled by level.
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 {
            return Ok(());
        }
        let shift = (self.level * (w as f32 * 0.05)) as isize;
        let y_start = h / 3;
        let y_end = h / 2;
        let original = frame.data.clone();
        for y in y_start..y_end {
            for x in 0..w {
                let nx = (x as isize - shift).clamp(0, (w - 1) as isize) as usize;
                let idx = (y * w + x) * 3;
                let src = (y * w + nx) * 3;
                frame.data[idx..idx + 3].copy_from_slice(&original[src..src + 3]);
            }
        }
        let _ = self.mode;
        Ok(())
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.mode = EyeContactMode::Off;
        }
    }

    fn set_level(&mut self, level: f32) {
        self.level = level.clamp(0.0, 1.0);
    }
}

impl EyeContactBackend {
    pub fn mode(&self) -> EyeContactMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: EyeContactMode) {
        self.mode = mode;
        self.enabled = mode != EyeContactMode::Off;
    }
}
