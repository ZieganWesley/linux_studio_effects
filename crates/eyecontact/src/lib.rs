//! Eye contact correction: redirect gaze to appear looking at camera.

use studio_core::{
    BackendKind, DeviceAvailability, EffectBackend, EyeContactMode, RawFrame, StudioError,
};
use tracing::info;

/// A detected facial landmark point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landmark {
    pub x: f32,
    pub y: f32,
}

/// Eye region bounding box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeRegion {
    pub left: Landmark,
    pub right: Landmark,
    pub top: f32,
    pub bottom: f32,
}

#[cfg(feature = "onnx")]
use ort::session::Session;

pub struct EyeContactBackend {
    mode: EyeContactMode,
    enabled: bool,
    level: f32,
    pub backend_kind: BackendKind,
    pub model_path: Option<String>,
    #[cfg(feature = "onnx")]
    pub ort_session: Option<Session>,
    /// Last detected eye regions (left, right).
    last_left_eye: Option<EyeRegion>,
    last_right_eye: Option<EyeRegion>,
}

impl EyeContactBackend {
    pub fn new(mode: EyeContactMode) -> Self {
        let enabled = mode != EyeContactMode::Off;
        Self {
            mode,
            enabled,
            level: 0.5,
            backend_kind: BackendKind::Placeholder,
            model_path: None,
            #[cfg(feature = "onnx")]
            ort_session: None,
            last_left_eye: None,
            last_right_eye: None,
        }
    }

    /// Deterministic placeholder landmark detection (model-swappable).
    pub fn detect_eyes(&self, frame: &RawFrame) -> (Option<EyeRegion>, Option<EyeRegion>) {
        let w = frame.resolution.width as f32;
        let h = frame.resolution.height as f32;
        if w == 0.0 || h == 0.0 {
            return (None, None);
        }
        let eye_y = h * 0.35;
        let eye_h = h * 0.08;
        let eye_w = w * 0.12;
        let left = EyeRegion {
            left: Landmark {
                x: w * 0.35 - eye_w / 2.0,
                y: eye_y,
            },
            right: Landmark {
                x: w * 0.35 + eye_w / 2.0,
                y: eye_y,
            },
            top: eye_y - eye_h / 2.0,
            bottom: eye_y + eye_h / 2.0,
        };
        let right = EyeRegion {
            left: Landmark {
                x: w * 0.65 - eye_w / 2.0,
                y: eye_y,
            },
            right: Landmark {
                x: w * 0.65 + eye_w / 2.0,
                y: eye_y,
            },
            top: eye_y - eye_h / 2.0,
            bottom: eye_y + eye_h / 2.0,
        };
        (Some(left), Some(right))
    }

    #[cfg(feature = "onnx")]
    pub fn try_ort_eyes(
        &mut self,
        frame: &RawFrame,
    ) -> Option<(Option<EyeRegion>, Option<EyeRegion>)> {
        // Model output shapes cannot be verified without a real model; fall back.
        let _ = self.ort_session.as_mut()?;
        let _ = frame;
        None
    }

    pub fn last_left_eye(&self) -> Option<EyeRegion> {
        self.last_left_eye
    }

    pub fn last_right_eye(&self) -> Option<EyeRegion> {
        self.last_right_eye
    }

    pub fn backend_kind(&self) -> BackendKind {
        self.backend_kind
    }
    pub fn set_backend_kind(&mut self, k: BackendKind) {
        self.backend_kind = k;
    }
    pub fn set_model_path(&mut self, p: Option<String>) {
        self.model_path = p;
    }
    pub fn device_availability(&self) -> DeviceAvailability {
        DeviceAvailability::cpu_only()
    }
    #[cfg(feature = "onnx")]
    pub fn has_ort_session(&self) -> bool {
        self.ort_session.is_some()
    }

    pub fn init_inference(&mut self) -> Result<BackendKind, StudioError> {
        if matches!(
            self.backend_kind,
            BackendKind::OnnxNpu | BackendKind::OnnxCpu
        ) {
            #[cfg(feature = "onnx")]
            {
                if let Some(path) = &self.model_path {
                    if let Ok(env) = ort::init().build() {
                        if let Ok(mut b) = Session::builder(&env) {
                            if let Ok(sess) = b.commit_from_file(path) {
                                self.ort_session = Some(sess);
                                return Ok(self.backend_kind);
                            }
                        }
                    }
                }
            }
            self.backend_kind = BackendKind::Placeholder;
        }
        Ok(self.backend_kind)
    }

    /// Warp strength multiplier per mode.
    fn mode_strength(&self) -> f32 {
        match self.mode {
            EyeContactMode::Natural => 0.6,
            EyeContactMode::GazeLock => 1.0,
            EyeContactMode::Off => 0.0,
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
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 {
            return Ok(());
        }
        let (left_eye, right_eye) = self.detect_eyes(frame);
        self.last_left_eye = left_eye;
        self.last_right_eye = right_eye;

        let strength = self.mode_strength() * self.level;
        // Horizontal shift toward center for each eye band.
        let shift_px = (strength * w as f32 * 0.04).round() as isize;
        let shift_px = if shift_px == 0 && strength > 0.0 {
            1
        } else {
            shift_px
        };
        let original = frame.data.clone();

        for eye in [left_eye, right_eye].iter().flatten() {
            let y_start = eye.top as usize;
            let y_end = (eye.bottom as usize).min(h);
            let x_start = (eye.left.x as usize).min(w);
            let x_end = (eye.right.x as usize).min(w);
            for y in y_start..y_end {
                for x in x_start..x_end {
                    let nx = (x as isize - shift_px).clamp(0, (w - 1) as isize) as usize;
                    // gaze-lock also nudges vertically toward center slightly
                    let ny = if self.mode == EyeContactMode::GazeLock {
                        (y as isize - (strength * 2.0) as isize).clamp(0, (h - 1) as isize) as usize
                    } else {
                        y
                    };
                    let idx = (y * w + x) * 3;
                    let src = (ny * w + nx) * 3;
                    frame.data[idx..idx + 3].copy_from_slice(&original[src..src + 3]);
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
