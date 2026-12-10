//! Segmentation backend: foreground/background mask for portrait blur
//! and background replacement.
//!
//! The mask is produced by a deterministic placeholder that mimics the
//! output of an RVM/BiRefNet model. Real ONNX inference can be swapped
//! in by replacing `generate_mask()` without changing the public API.

#[cfg(feature = "onnx")]
use ort::session::Session;
use studio_core::{BackendKind, DeviceAvailability, EffectBackend, RawFrame, StudioError};
use tracing::info;

/// How the background is treated after segmentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SegmentationMode {
    #[default]
    /// Blur the background (portrait blur).
    Blur,
    /// Replace the background with a solid color.
    Replace,
    /// Disable background processing.
    Off,
}

pub struct SegmentationBackend {
    pub enabled: bool,
    level: f32,
    model_name: String,
    pub mode: SegmentationMode,
    /// Solid color used when mode == Replace.
    pub background_color: [u8; 3],
    /// Mask from the last process() call (0.0 = background, 1.0 = foreground).
    last_mask: Option<Vec<f32>>,
    /// Inference runtime preference.
    pub backend_kind: BackendKind,
    /// Optional path to an ONNX model file.
    pub model_path: Option<String>,
    /// Loaded ONNX session (feature-gated).
    #[cfg(feature = "onnx")]
    pub ort_session: Option<Session>,
    scratch_frame: Vec<u8>,
}

impl SegmentationBackend {
    pub fn new(model_name: &str) -> Self {
        Self {
            enabled: true,
            level: 1.0,
            model_name: model_name.to_string(),
            mode: SegmentationMode::Blur,
            background_color: [30, 60, 90],
            last_mask: None,
            backend_kind: BackendKind::Placeholder,
            model_path: None,
            #[cfg(feature = "onnx")]
            ort_session: None,
            scratch_frame: Vec::new(),
        }
    }

    /// Generate a foreground mask (0.0 background .. 1.0 foreground).
    /// Structured so a real model can replace this body.
    pub fn generate_mask(&self, frame: &RawFrame) -> Vec<f32> {
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 {
            return Vec::new();
        }
        let cx = w as f32 / 2.0;
        let cy = h as f32 / 2.0;
        let rx = w as f32 * 0.32;
        let ry = h as f32 * 0.38;
        let mut mask = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let dx = (x as f32 - cx) / rx;
                let dy = (y as f32 - cy) / ry;
                let d = dx * dx + dy * dy;
                // Soft edge via sigmoid-like falloff.
                let v = 1.0 / (1.0 + (d - 1.0) * 4.0).exp();
                mask[y * w + x] = v.clamp(0.0, 1.0);
            }
        }
        mask
    }

    #[cfg(feature = "onnx")]
    pub fn try_ort_mask(&mut self, frame: &RawFrame) -> Option<Vec<f32>> {
        use ndarray::Array4;
        let session = self.ort_session.as_mut()?;
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 || frame.data.len() < w * h * 3 {
            return None;
        }
        // Build NCHW input [1,3,h,w] normalized to [0,1].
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
        if !verify_mask_shape(values.len(), &dims, w, h) {
            return None;
        }
        Some(values.to_vec())
    }

    pub fn last_mask(&self) -> Option<&[f32]> {
        self.last_mask.as_deref()
    }

    pub fn set_mode(&mut self, mode: SegmentationMode) {
        self.mode = mode;
    }

    pub fn backend_kind(&self) -> BackendKind {
        self.backend_kind
    }

    pub fn set_backend_kind(&mut self, kind: BackendKind) {
        self.backend_kind = kind;
    }

    pub fn set_model_path(&mut self, path: Option<String>) {
        self.model_path = path;
    }

    /// Report which devices are available for inference. CPU fallback always available.
    pub fn device_availability(&self) -> DeviceAvailability {
        DeviceAvailability::cpu_only()
    }

    #[cfg(feature = "onnx")]
    pub fn has_ort_session(&self) -> bool {
        self.ort_session.is_some()
    }

    /// Initialize the inference runtime. Falls back to placeholder when ONNX
    /// model/runtime is unavailable.
    pub fn init_inference(&mut self) -> Result<BackendKind, StudioError> {
        match self.backend_kind {
            BackendKind::Placeholder => Ok(BackendKind::Placeholder),
            BackendKind::OnnxNpu | BackendKind::OnnxCpu => {
                #[cfg(feature = "onnx")]
                {
                    if let Some(path) = &self.model_path {
                        if studio_core::probe_onnx_runtime_dylib() {
                        match ort::init().build() {
                            Ok(env) => match Session::builder(&env) {
                                Ok(mut b) => match b.commit_from_file(path) {
                                    Ok(sess) => {
                                        self.ort_session = Some(sess);
                                        return Ok(self.backend_kind);
                                    }
                                    Err(e) => {
                                        tracing::warn!("ONNX load failed: {}", e);
                                    }
                                },
                                Err(e) => {
                                    tracing::warn!("ONNX builder failed: {}", e);
                                }
                            },
                            Err(e) => {
                                tracing::warn!("ORT init failed: {}", e);
                            }
                        }
                        }
                    }
                }
                // Fall back gracefully.
                self.backend_kind = BackendKind::Placeholder;
                Ok(BackendKind::Placeholder)
            }
        }
    }
}

/// Pure shape verification for a segmentation ONNX output. Returns true only
/// when the value count equals `w*h` and any trailing spatial dims match.
pub fn verify_mask_shape(value_count: usize, dims: &[i64], w: usize, h: usize) -> bool {
    if value_count != w * h {
        return false;
    }
    if dims.len() >= 2 {
        let sh = dims[dims.len() - 2] as usize;
        let sw = dims[dims.len() - 1] as usize;
        if sh != h || sw != w {
            return false;
        }
    }
    true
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
            "Initializing segmentation backend with model: {} (mode={:?}, backend={:?})",
            self.model_name, self.mode, self.backend_kind
        );
        if self.model_path.is_some() {
            self.backend_kind = BackendKind::OnnxCpu;
            let _ =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.init_inference()));
        }
        Ok(())
    }

    fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        if !self.enabled || self.level <= 0.0 || self.mode == SegmentationMode::Off {
            return Ok(());
        }
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 || frame.data.len() < w * h * 3 {
            return Ok(());
        }
        #[cfg(feature = "onnx")]
        let mut mask = self
            .try_ort_mask(frame)
            .unwrap_or_else(|| self.generate_mask(frame));
        #[cfg(not(feature = "onnx"))]
        let mut mask = self.generate_mask(frame);
        // Temporal EMA smoothing prevents matte edge shimmer across frames.
        if let Some(prev) = self.last_mask.as_mut() {
            if prev.len() == mask.len() {
                for (m, p) in mask.iter_mut().zip(prev.iter_mut()) {
                    let smoothed = 0.70 * *m + 0.30 * *p;
                    *m = smoothed;
                    *p = smoothed;
                }
            } else {
                *prev = mask.clone();
            }
        } else {
            self.last_mask = Some(mask.clone());
        }

        let needed = w * h * 3;
        if self.scratch_frame.len() != needed {
            self.scratch_frame.resize(needed, 0);
        }
        self.scratch_frame.copy_from_slice(&frame.data[..needed]);
        let original = &self.scratch_frame;
        let radius = (self.level * 5.0).max(1.0) as usize;
        let bg = self.background_color;

        for y in 0..h {
            for x in 0..w {
                let m = mask[y * w + x];
                if m > 0.85 {
                    continue; // foreground: keep sharp
                }
                let idx = (y * w + x) * 3;
                match self.mode {
                    SegmentationMode::Blur => {
                        // Box blur background, strength scaled by (1-m) and level.
                        let mut r = 0u32;
                        let mut g = 0u32;
                        let mut b = 0u32;
                        let mut count = 0u32;
                        for dy in 0..=(radius * 2) {
                            for dx in 0..=(radius * 2) {
                                let nx = x as isize + dx as isize - radius as isize;
                                let ny = y as isize + dy as isize - radius as isize;
                                if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                                    let i = (ny as usize * w + nx as usize) * 3;
                                    r += original[i] as u32;
                                    g += original[i + 1] as u32;
                                    b += original[i + 2] as u32;
                                    count += 1;
                                }
                            }
                        }
                        if count > 0 {
                            let nr = r.checked_div(count).unwrap_or(0) as u8;
                            let ng = g.checked_div(count).unwrap_or(0) as u8;
                            let nb = b.checked_div(count).unwrap_or(0) as u8;
                            // Blend by mask so edges are soft.
                            let blend = (1.0 - m) * self.level;
                            frame.data[idx] =
                                (original[idx] as f32 * (1.0 - blend) + nr as f32 * blend)
                                    .clamp(0.0, 255.0) as u8;
                            frame.data[idx + 1] =
                                (original[idx + 1] as f32 * (1.0 - blend) + ng as f32 * blend)
                                    .clamp(0.0, 255.0) as u8;
                            frame.data[idx + 2] =
                                (original[idx + 2] as f32 * (1.0 - blend) + nb as f32 * blend)
                                    .clamp(0.0, 255.0) as u8;
                        }
                    }
                    SegmentationMode::Replace => {
                        let blend = (1.0 - m) * self.level;
                        frame.data[idx] = (original[idx] as f32 * (1.0 - blend)
                            + bg[0] as f32 * blend)
                            .clamp(0.0, 255.0) as u8;
                        frame.data[idx + 1] = (original[idx + 1] as f32 * (1.0 - blend)
                            + bg[1] as f32 * blend)
                            .clamp(0.0, 255.0) as u8;
                        frame.data[idx + 2] = (original[idx + 2] as f32 * (1.0 - blend)
                            + bg[2] as f32 * blend)
                            .clamp(0.0, 255.0) as u8;
                    }
                    SegmentationMode::Off => {}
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
