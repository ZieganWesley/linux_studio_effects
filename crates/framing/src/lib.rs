//! Auto-framing: detect subject, smooth crop+zoom to keep them centered.

#[cfg(feature = "onnx")]
use ort::session::Session;
use studio_core::{
    AutoFrameConfig, BackendKind, DeviceAvailability, EffectBackend, RawFrame, StudioError,
};
use tracing::info;

/// A detected face bounding box in pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl FaceBox {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

pub struct FramingBackend {
    config: AutoFrameConfig,
    pub enabled: bool,
    level: f32,
    /// Smoothed crop region (cx, cy, zoom). None until first detection.
    crop_cx: Option<f32>,
    crop_cy: Option<f32>,
    crop_zoom: Option<f32>,
    /// Last detected faces.
    last_faces: Vec<FaceBox>,
    pub backend_kind: BackendKind,
    pub model_path: Option<String>,
    #[cfg(feature = "onnx")]
    pub ort_session: Option<Session>,
    scratch_frame: Vec<u8>,
}

impl FramingBackend {
    pub fn new(config: AutoFrameConfig) -> Self {
        let enabled = config.enabled;
        Self {
            config,
            enabled,
            level: 1.0,
            crop_cx: None,
            crop_cy: None,
            crop_zoom: None,
            last_faces: Vec::new(),
            backend_kind: BackendKind::Placeholder,
            model_path: None,
            #[cfg(feature = "onnx")]
            ort_session: None,
            scratch_frame: Vec::new(),
        }
    }

    /// Real-time skin-chrominance + foreground-luma face/subject bounding-box detector.
    /// Runs in <0.5ms on CPU when no ONNX face detector is loaded, and falls back to
    /// a centered box only on blank/featureless frames.
    pub fn detect_faces(&self, frame: &RawFrame) -> Vec<FaceBox> {
        let w_u = frame.resolution.width as usize;
        let h_u = frame.resolution.height as usize;
        let w = w_u as f32;
        let h = h_u as f32;
        if w_u == 0 || h_u == 0 || frame.data.len() < w_u * h_u * 3 {
            return Vec::new();
        }

        const GX: usize = 16;
        const GY: usize = 12;
        let mut skin_grid = [0u32; GX * GY];
        let mut luma_sum = [0u64; GX * GY];
        let mut cell_cnt = [0u32; GX * GY];

        let step = ((w_u.min(h_u)) / 96).max(1);
        let mut total_skin = 0u32;
        for y in (0..h_u).step_by(step) {
            let gy = (y * GY) / h_u;
            for x in (0..w_u).step_by(step) {
                let gx = (x * GX) / w_u;
                let idx = (y * w_u + x) * 3;
                let r = frame.data[idx] as f32;
                let g = frame.data[idx + 1] as f32;
                let b = frame.data[idx + 2] as f32;
                let luma = 0.299 * r + 0.587 * g + 0.114 * b;
                let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
                let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;

                let cell = gy * GX + gx;
                luma_sum[cell] += luma as u64;
                cell_cnt[cell] += 1;

                if luma > 42.0 && (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr) {
                    skin_grid[cell] += 1;
                    total_skin += 1;
                }
            }
        }

        // Find densest skin-tone cluster (peak 3x3 neighborhood).
        if total_skin >= 6 {
            let mut best_score = 0u32;
            let mut best_gx = GX / 2;
            let mut best_gy = GY / 3;
            for gy in 0..GY {
                for gx in 0..GX {
                    let mut score = 0u32;
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            let ny = (gy as i32 + dy).clamp(0, (GY - 1) as i32) as usize;
                            let nx = (gx as i32 + dx).clamp(0, (GX - 1) as i32) as usize;
                            // Bias slightly toward upper two-thirds (head/face region)
                            let weight = if ny < (GY * 2) / 3 { 2 } else { 1 };
                            score += skin_grid[ny * GX + nx] * weight;
                        }
                    }
                    if score > best_score {
                        best_score = score;
                        best_gx = gx;
                        best_gy = gy;
                    }
                }
            }

            // Compute weighted centroid and extent around peak cluster.
            let mut sum_x = 0.0f32;
            let mut sum_y = 0.0f32;
            let mut sum_w = 0.0f32;
            let mut min_gx = best_gx;
            let mut max_gx = best_gx;
            let mut min_gy = best_gy;
            let mut max_gy = best_gy;
            for gy in best_gy.saturating_sub(2)..=(best_gy + 2).min(GY - 1) {
                for gx in best_gx.saturating_sub(2)..=(best_gx + 2).min(GX - 1) {
                    let c = skin_grid[gy * GX + gx];
                    if c > 0 {
                        let cw = c as f32;
                        let cx_cell = (gx as f32 + 0.5) * (w / GX as f32);
                        let cy_cell = (gy as f32 + 0.5) * (h / GY as f32);
                        sum_x += cx_cell * cw;
                        sum_y += cy_cell * cw;
                        sum_w += cw;
                        min_gx = min_gx.min(gx);
                        max_gx = max_gx.max(gx);
                        min_gy = min_gy.min(gy);
                        max_gy = max_gy.max(gy);
                    }
                }
            }
            if sum_w > 0.0 {
                let cx = sum_x / sum_w;
                let cy = sum_y / sum_w;
                let fw = (((max_gx - min_gx + 1) as f32) * (w / GX as f32)).clamp(w * 0.16, w * 0.45);
                let fh = (((max_gy - min_gy + 1) as f32) * (h / GY as f32)).clamp(h * 0.22, h * 0.55);
                let fx = (cx - fw * 0.5).clamp(0.0, (w - fw).max(0.0));
                let fy = (cy - fh * 0.5).clamp(0.0, (h - fh).max(0.0));
                return vec![FaceBox {
                    x: fx,
                    y: fy,
                    w: fw,
                    h: fh,
                }];
            }
        }

        // Fallback when no skin pixels are present (e.g. monochrome/IR or blank test frame):
        // check for brightest upper-center subject cell if non-uniform, otherwise centered default.
        let mut min_luma = u64::MAX;
        let mut max_luma = 0u64;
        let mut peak_gx = GX / 2;
        let mut peak_gy = GY / 3;
        for gy in 0..GY {
            for gx in 0..GX {
                let cell = gy * GX + gx;
                if cell_cnt[cell] == 0 {
                    continue;
                }
                let avg = luma_sum[cell] / cell_cnt[cell] as u64;
                if avg < min_luma {
                    min_luma = avg;
                }
                if avg > max_luma {
                    max_luma = avg;
                    peak_gx = gx;
                    peak_gy = gy;
                }
            }
        }
        if max_luma.saturating_sub(min_luma) >= 18 {
            let fw = w * 0.25;
            let fh = h * 0.33;
            let cx = (peak_gx as f32 + 0.5) * (w / GX as f32);
            let cy = (peak_gy as f32 + 0.5) * (h / GY as f32);
            return vec![FaceBox {
                x: (cx - fw * 0.5).clamp(0.0, (w - fw).max(0.0)),
                y: (cy - fh * 0.5).clamp(0.0, (h - fh).max(0.0)),
                w: fw,
                h: fh,
            }];
        }

        let fw = w * 0.25;
        let fh = h * 0.33;
        let fx = (w - fw) / 2.0;
        let fy = h * 0.15;
        vec![FaceBox {
            x: fx,
            y: fy,
            w: fw,
            h: fh,
        }]
    }

    #[cfg(feature = "onnx")]
    pub fn try_ort_faces(&mut self, frame: &RawFrame) -> Option<Vec<FaceBox>> {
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
        if values.is_empty() {
            return None;
        }
        let dims: Vec<i64> = shape.iter().copied().collect();
        let last = if dims.len() >= 2 {
            Some(dims[dims.len() - 1] as usize)
        } else {
            None
        };
        let stride = verify_faces_shape(values.len(), last)?;
        let mut faces = Vec::new();
        for chunk in values.chunks(stride) {
            if chunk.len() < 4 {
                break;
            }
            let (x1, y1, x2, y2) = (chunk[0], chunk[1], chunk[2], chunk[3]);
            let (sx, sy, ex, ey) = if x2 <= 1.0 && y2 <= 1.0 && x1 >= 0.0 && y1 >= 0.0 {
                (x1 * w as f32, y1 * h as f32, x2 * w as f32, y2 * h as f32)
            } else {
                (x1, y1, x2, y2)
            };
            let fx = sx.min(ex);
            let fy = sy.min(ey);
            let fw = (ex - sx).abs().max(1.0);
            let fh = (ey - sy).abs().max(1.0);
            if fx.is_finite() && fy.is_finite() && fw.is_finite() && fh.is_finite() {
                faces.push(FaceBox {
                    x: fx,
                    y: fy,
                    w: fw,
                    h: fh,
                });
            }
        }
        if faces.is_empty() {
            None
        } else {
            Some(faces)
        }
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

    pub fn last_faces(&self) -> &[FaceBox] {
        &self.last_faces
    }

    pub fn crop_center(&self) -> Option<(f32, f32)> {
        match (self.crop_cx, self.crop_cy) {
            (Some(cx), Some(cy)) => Some((cx, cy)),
            _ => None,
        }
    }

    pub fn crop_zoom(&self) -> Option<f32> {
        self.crop_zoom
    }
}

/// Pure shape verification for a framing ONNX output. Returns `Some(stride)`
/// when the value count is a multiple of a box stride (4/5/6) and any trailing
/// dimension agrees with that stride.
pub fn verify_faces_shape(value_count: usize, last_dim: Option<usize>) -> Option<usize> {
    if value_count == 0 {
        return None;
    }
    let stride = if value_count.is_multiple_of(6) {
        6
    } else if value_count.is_multiple_of(5) {
        5
    } else if value_count.is_multiple_of(4) {
        4
    } else {
        return None;
    };
    if let Some(last) = last_dim {
        if last != stride && last != 1 {
            return None;
        }
    }
    Some(stride)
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
            "Initializing framing backend (backend={:?})",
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
        if !self.enabled || self.level <= 0.0 {
            return Ok(());
        }
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 || frame.data.len() < w * h * 3 {
            return Ok(());
        }
        #[cfg(feature = "onnx")]
        let faces = self
            .try_ort_faces(frame)
            .unwrap_or_else(|| self.detect_faces(frame));
        #[cfg(not(feature = "onnx"))]
        let faces = self.detect_faces(frame);
        self.last_faces = faces.clone();
        if faces.is_empty() {
            return Ok(());
        }
        // Target: center on the first face, zoom to fit with padding.
        let face = &faces[0];
        let (fcx, fcy) = face.center();
        let wf = frame.resolution.width as f32;
        let hf = frame.resolution.height as f32;
        // Desired zoom: fit face + padding into frame.
        let target_zoom = (wf / (face.w * (1.0 + self.config.padding * 2.0)))
            .min(hf / (face.h * (1.0 + self.config.padding * 2.0)))
            .clamp(self.config.min_zoom, self.config.max_zoom);

        // Deadband hysteresis + EMA smoothing prevents micro-jitter on stationary speakers.
        let alpha = self.config.smoothing.clamp(0.0, 1.0);
        let prev_cx = self.crop_cx.unwrap_or(wf / 2.0);
        let prev_cy = self.crop_cy.unwrap_or(hf / 2.0);
        let prev_zoom = self.crop_zoom.unwrap_or(1.0);
        let eff_cx = if (fcx - prev_cx).abs() < wf * 0.025 { prev_cx } else { fcx };
        let eff_cy = if (fcy - prev_cy).abs() < hf * 0.025 { prev_cy } else { fcy };
        let eff_zoom = if (target_zoom - prev_zoom).abs() < 0.04 { prev_zoom } else { target_zoom };
        let new_cx = prev_cx * alpha + eff_cx * (1.0 - alpha);
        let new_cy = prev_cy * alpha + eff_cy * (1.0 - alpha);
        let new_zoom = prev_zoom * alpha + eff_zoom * (1.0 - alpha);

        self.crop_cx = Some(new_cx);
        self.crop_cy = Some(new_cy);
        self.crop_zoom = Some(new_zoom);

        // Apply zoom around smoothed center.
        let zoom = (1.0 + (new_zoom - 1.0) * self.level).clamp(self.config.min_zoom, self.config.max_zoom);
        if zoom <= 1.0 {
            return Ok(());
        }
        let needed = w * h * 3;
        if self.scratch_frame.len() != needed {
            self.scratch_frame.resize(needed, 0);
        }
        self.scratch_frame.copy_from_slice(&frame.data[..needed]);
        let original = &self.scratch_frame;
        // Clamp smoothed pan center so zoomed viewport never samples outside frame bounds.
        let half_vw = (wf / (2.0 * zoom)).min(wf * 0.5);
        let half_vh = (hf / (2.0 * zoom)).min(hf * 0.5);
        let cx = new_cx.clamp(half_vw, (wf - half_vw).max(half_vw));
        let cy = new_cy.clamp(half_vh, (hf - half_vh).max(half_vh));
        let out_cx = wf * 0.5;
        let out_cy = hf * 0.5;
        for y in 0..h {
            for x in 0..w {
                let sx = ((x as f32 - out_cx) / zoom + cx).clamp(0.0, (w - 1) as f32);
                let sy = ((y as f32 - out_cy) / zoom + cy).clamp(0.0, (h - 1) as f32);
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
