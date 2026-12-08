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
        // Stub: detect face landmarks, warp eye region toward camera.
        let _ = frame;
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
