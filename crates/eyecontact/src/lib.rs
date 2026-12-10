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
    scratch_frame: Vec<u8>,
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
            scratch_frame: Vec::new(),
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
        use ndarray::Array4;
        let session = self.ort_session.as_mut()?;
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 || frame.data.len() < w * h * 3 {
            return None;
        }
        let mut data = vec![0.0f32; 3 * h * w];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                data[y * w + x] = frame.data[i] as f32 / 255.0;
                data[h * w + y * w + x] = frame.data[i + 1] as f32 / 255.0;
                data[2 * h * w + y * w + x] = frame.data[i + 2] as f32 / 255.0;
            }
        }
        let input = Array4::from_shape_vec((1, 3, h, w), data).ok()?;
        let tensor = ort::value::TensorRef::from_array_view(input.view()).ok()?;
        let outputs = session.run(ort::inputs![tensor]).ok()?;
        let (_, out) = outputs.iter().next()?;
        let (shape, values) = out.try_extract_tensor::<f32>().ok()?;
        let dims: Vec<i64> = shape.iter().copied().collect();
        let last = if dims.len() >= 2 {
            Some(dims[dims.len() - 1] as usize)
        } else {
            None
        };
        if !verify_eyes_shape(values.len(), last) {
            return None;
        }
        let (lx, ly, rx, ry) = (values[0], values[1], values[2], values[3]);
        let (lx, ly, rx, ry) = if lx <= 1.0 && ly <= 1.0 && rx <= 1.0 && ry <= 1.0 {
            (lx * w as f32, ly * h as f32, rx * w as f32, ry * h as f32)
        } else {
            (lx, ly, rx, ry)
        };
        if !lx.is_finite() || !ly.is_finite() || !rx.is_finite() || !ry.is_finite() {
            return None;
        }
        let eye_w = w as f32 * 0.12;
        let eye_h = h as f32 * 0.08;
        let left = EyeRegion {
            left: Landmark {
                x: lx - eye_w / 2.0,
                y: ly,
            },
            right: Landmark {
                x: lx + eye_w / 2.0,
                y: ly,
            },
            top: ly - eye_h / 2.0,
            bottom: ly + eye_h / 2.0,
        };
        let right = EyeRegion {
            left: Landmark {
                x: rx - eye_w / 2.0,
                y: ry,
            },
            right: Landmark {
                x: rx + eye_w / 2.0,
                y: ry,
            },
            top: ry - eye_h / 2.0,
            bottom: ry + eye_h / 2.0,
        };
        Some((Some(left), Some(right)))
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
                    if studio_core::probe_onnx_runtime_dylib() {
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

/// Pure shape verification for an eye-contact ONNX output.
pub fn verify_eyes_shape(value_count: usize, last_dim: Option<usize>) -> bool {
    if value_count < 4 {
        return false;
    }
    if let Some(last) = last_dim {
        if last != 1 && last < 4 {
            return false;
        }
    }
    true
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
        info!(
            "Initializing eye-contact backend (backend={:?})",
            self.backend_kind
        );
        if self.model_path.is_some() {
            self.backend_kind = BackendKind::OnnxCpu;
            let _ =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.init_inference()));
        }
        Ok(())
    }

    fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        if !self.enabled || self.level <= 0.0 || self.mode == EyeContactMode::Off {
            return Ok(());
        }
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 || frame.data.len() < w * h * 3 {
            return Ok(());
        }
        #[cfg(feature = "onnx")]
        let (left_eye, right_eye) = self
            .try_ort_eyes(frame)
            .unwrap_or_else(|| self.detect_eyes(frame));
        #[cfg(not(feature = "onnx"))]
        let (left_eye, right_eye) = self.detect_eyes(frame);
        let smooth_eye = |prev: Option<EyeRegion>, curr: Option<EyeRegion>| -> Option<EyeRegion> {
            match (prev, curr) {
                (Some(p), Some(c)) => Some(EyeRegion {
                    left: Landmark {
                        x: 0.55 * p.left.x + 0.45 * c.left.x,
                        y: 0.55 * p.left.y + 0.45 * c.left.y,
                    },
                    right: Landmark {
                        x: 0.55 * p.right.x + 0.45 * c.right.x,
                        y: 0.55 * p.right.y + 0.45 * c.right.y,
                    },
                    top: 0.55 * p.top + 0.45 * c.top,
                    bottom: 0.55 * p.bottom + 0.45 * c.bottom,
                }),
                (_, c) => c,
            }
        };
        let left_eye = smooth_eye(self.last_left_eye, left_eye);
        let right_eye = smooth_eye(self.last_right_eye, right_eye);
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
        let needed = w * h * 3;
        if self.scratch_frame.len() != needed {
            self.scratch_frame.resize(needed, 0);
        }
        self.scratch_frame.copy_from_slice(&frame.data[..needed]);
        let original = &self.scratch_frame;

        for eye in [left_eye, right_eye].iter().flatten() {
            let y_start = eye.top as usize;
            let y_end = (eye.bottom as usize).min(h);
            let x_start = (eye.left.x as usize).min(w);
            let x_end = (eye.right.x as usize).min(w);
            let box_w = (x_end.saturating_sub(x_start)).max(1) as f32;
            let box_h = (y_end.saturating_sub(y_start)).max(1) as f32;
            for y in y_start..y_end {
                let vy = (y - y_start) as f32 / box_h;
                let fy = (vy * std::f32::consts::PI).sin().clamp(0.0, 1.0);
                for x in x_start..x_end {
                    let vx = (x - x_start) as f32 / box_w;
                    let fx = (vx * std::f32::consts::PI).sin().clamp(0.0, 1.0);
                    let feather = fx * fy;
                    let nx = (x as isize - shift_px).clamp(0, (w - 1) as isize) as usize;
                    let ny = if self.mode == EyeContactMode::GazeLock {
                        (y as isize - (strength * 2.0) as isize).clamp(0, (h - 1) as isize) as usize
                    } else {
                        y
                    };
                    let idx = (y * w + x) * 3;
                    let src = (ny * w + nx) * 3;
                    for c in 0..3 {
                        let orig_v = original[idx + c] as f32;
                        let new_v = original[src + c] as f32;
                        frame.data[idx + c] = (orig_v * (1.0 - feather) + new_v * feather).clamp(0.0, 255.0) as u8;
                    }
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
