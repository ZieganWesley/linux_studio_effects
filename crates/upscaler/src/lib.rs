//! Live camera upscaler: restore sharpness after digital zoom.

use studio_core::{EffectBackend, RawFrame, StudioError, UpscalerConfig};
use tracing::info;

/// GPU compute accelerator (wgpu/vulkan). Probes for availability; falls
/// back to CPU when unavailable or disabled.
pub struct GpuAccelerator {
    pub enabled: bool,
    pub available: bool,
}

impl GpuAccelerator {
    pub fn new(enabled: bool) -> Self {
        let available = enabled
            && (std::path::Path::new("/dev/dri").exists() || std::env::var("WGPU_BACKEND").is_ok());
        Self { enabled, available }
    }

    pub fn is_available(&self) -> bool {
        self.enabled && self.available
    }
}

pub struct UpscalerBackend {
    config: UpscalerConfig,
    pub enabled: bool,
    level: f32,
    pub gpu: GpuAccelerator,
    last_input: Option<(u32, u32)>,
    last_output: Option<(u32, u32)>,
}

impl UpscalerBackend {
    pub fn new(config: UpscalerConfig) -> Self {
        let enabled = config.enabled;
        Self {
            config: config.clone(),
            enabled,
            level: 1.0,
            gpu: GpuAccelerator::new(config.use_gpu),
            last_input: None,
            last_output: None,
        }
    }

    /// Bilinear upscale of a frame by config.scale_factor. Structured so a
    /// real ONNX model (ESRGAN/FSRCNN) can replace this body.
    pub fn upscale(&mut self, frame: &RawFrame) -> RawFrame {
        let scale = self.config.scale_factor.max(1);
        let w = frame.resolution.width as usize;
        let h = frame.resolution.height as usize;
        if w == 0 || h == 0 || frame.data.len() < w * h * 3 {
            return frame.clone();
        }
        let ow = w * scale as usize;
        let oh = h * scale as usize;
        let mut out = vec![0u8; ow * oh * 3];
        for oy in 0..oh {
            for ox in 0..ow {
                let src_x = ox as f32 / scale as f32;
                let src_y = oy as f32 / scale as f32;
                let x0 = src_x.floor() as usize;
                let y0 = src_y.floor() as usize;
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let fx = src_x - x0 as f32;
                let fy = src_y - y0 as f32;
                let di = (oy * ow + ox) * 3;
                for c in 0..3usize {
                    let v00 = frame.data[(y0 * w + x0) * 3 + c] as f32;
                    let v10 = frame.data[(y0 * w + x1) * 3 + c] as f32;
                    let v01 = frame.data[(y1 * w + x0) * 3 + c] as f32;
                    let v11 = frame.data[(y1 * w + x1) * 3 + c] as f32;
                    let val = v00 * (1.0 - fx) * (1.0 - fy)
                        + v10 * fx * (1.0 - fy)
                        + v01 * (1.0 - fx) * fy
                        + v11 * fx * fy;
                    out[di + c] = val.clamp(0.0, 255.0) as u8;
                }
            }
        }
        // Post-sharpen proportional to level.
        if self.level > 0.0 {
            let amount = self.level * 0.5;
            let orig = out.clone();
            for y in 1..(oh - 1) {
                for x in 1..(ow - 1) {
                    for c in 0..3usize {
                        let idx = (y * ow + x) * 3 + c;
                        let center = orig[idx] as f32;
                        let up = orig[((y - 1) * ow + x) * 3 + c] as f32;
                        let down = orig[((y + 1) * ow + x) * 3 + c] as f32;
                        let left = orig[(y * ow + (x - 1)) * 3 + c] as f32;
                        let right = orig[(y * ow + (x + 1)) * 3 + c] as f32;
                        let laplacian = 4.0 * center - (up + down + left + right);
                        out[idx] = (center + amount * laplacian).clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        self.last_input = Some((frame.resolution.width, frame.resolution.height));
        self.last_output = Some((ow as u32, oh as u32));
        RawFrame {
            data: out,
            resolution: studio_core::Resolution::new(ow as u32, oh as u32),
            format: frame.format,
            timestamp_ms: frame.timestamp_ms,
        }
    }

    pub fn last_input(&self) -> Option<(u32, u32)> {
        self.last_input
    }

    pub fn last_output(&self) -> Option<(u32, u32)> {
        self.last_output
    }

    pub fn gpu_available(&self) -> bool {
        self.gpu.is_available()
    }

    pub fn set_use_gpu(&mut self, use_gpu: bool) {
        self.config.use_gpu = use_gpu;
        self.gpu = GpuAccelerator::new(use_gpu);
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
        // In-place sharpening for pipeline compatibility.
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
