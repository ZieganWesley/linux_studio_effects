//! Live camera upscaler: restore sharpness after digital zoom.

use studio_core::{
    BackendKind, DeviceAvailability, EffectBackend, RawFrame, StudioError, UpscalerConfig,
};
use tracing::info;

#[cfg(feature = "onnx")]
use ort::session::Session;

/// GPU compute accelerator (wgpu/vulkan). Probes for availability; falls
/// back to CPU when unavailable or disabled.
#[cfg(feature = "gpu")]
pub struct GpuAccelerator {
    pub enabled: bool,
    pub available: bool,
    device: Option<wgpu::Device>,
    queue: Option<wgpu::Queue>,
}

#[cfg(not(feature = "gpu"))]
pub struct GpuAccelerator {
    pub enabled: bool,
    pub available: bool,
}

#[cfg(feature = "gpu")]
impl GpuAccelerator {
    pub fn new(enabled: bool) -> Self {
        if !enabled {
            return Self {
                enabled,
                available: false,
                device: None,
                queue: None,
            };
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::default());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }));
        let adapter = match adapter {
            Some(a) => a,
            None => {
                return Self {
                    enabled,
                    available: false,
                    device: None,
                    queue: None,
                };
            }
        };
        let dev =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None));
        match dev {
            Ok((device, queue)) => Self {
                enabled,
                available: true,
                device: Some(device),
                queue: Some(queue),
            },
            Err(_) => Self {
                enabled,
                available: false,
                device: None,
                queue: None,
            },
        }
    }

    pub fn is_available(&self) -> bool {
        self.enabled && self.available
    }

    pub fn device_queue(&self) -> Option<(&wgpu::Device, &wgpu::Queue)> {
        match (&self.device, &self.queue) {
            (Some(d), Some(q)) => Some((d, q)),
            _ => None,
        }
    }
}

#[cfg(not(feature = "gpu"))]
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
    /// Inference runtime preference.
    pub backend_kind: BackendKind,
    /// Optional path to an ONNX model file.
    pub model_path: Option<String>,
    /// Loaded ONNX session (feature-gated).
    #[cfg(feature = "onnx")]
    pub ort_session: Option<Session>,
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
            backend_kind: BackendKind::Placeholder,
            model_path: None,
            #[cfg(feature = "onnx")]
            ort_session: None,
        }
    }

    /// Bilinear upscale of a frame by config.scale_factor. Structured so a
    /// real ONNX model (ESRGAN/FSRCNN) can replace this body.
    pub fn upscale(&mut self, frame: &RawFrame) -> RawFrame {
        #[cfg(feature = "gpu")]
        {
            if self.gpu.is_available() {
                if let Some((device, queue)) = self.gpu.device_queue() {
                    if let Some(out) = gpu_upscale(
                        device,
                        queue,
                        frame,
                        self.config.scale_factor.max(1),
                        self.level,
                    ) {
                        self.last_input = Some((frame.resolution.width, frame.resolution.height));
                        self.last_output = Some((out.resolution.width, out.resolution.height));
                        return out;
                    }
                }
            }
        }
        // ONNX path (when a model is loaded): keep CPU fallback otherwise.
        #[cfg(feature = "onnx")]
        {
            if self.ort_session.is_some() {
                if let Some(out) = self.try_ort_upscale(frame) {
                    self.last_input = Some((frame.resolution.width, frame.resolution.height));
                    self.last_output = Some((out.resolution.width, out.resolution.height));
                    return out;
                }
            }
        }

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

    /// Attempt ONNX-based upscaling. Returns `None` when no session is loaded
    /// or inference fails, so the caller falls back to the CPU path.
    #[cfg(feature = "onnx")]
    pub fn try_ort_upscale(&mut self, frame: &RawFrame) -> Option<RawFrame> {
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
        let scale = self.config.scale_factor.max(1) as usize;
        let ow = w * scale;
        let oh = h * scale;
        if values.len() != 3 * oh * ow {
            return None;
        }
        if dims.len() >= 2 {
            let sh = dims[dims.len() - 2] as usize;
            let sw = dims[dims.len() - 1] as usize;
            if sh != oh || sw != ow {
                return None;
            }
        }
        let mut out_data = vec![0u8; ow * oh * 3];
        let plane = ow * oh;
        for p in 0..plane {
            let di = p * 3;
            out_data[di] = (values[p].clamp(0.0, 1.0) * 255.0) as u8;
            out_data[di + 1] = (values[plane + p].clamp(0.0, 1.0) * 255.0) as u8;
            out_data[di + 2] = (values[2 * plane + p].clamp(0.0, 1.0) * 255.0) as u8;
        }
        Some(RawFrame {
            data: out_data,
            resolution: studio_core::Resolution::new(ow as u32, oh as u32),
            format: frame.format,
            timestamp_ms: frame.timestamp_ms,
        })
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

    pub fn backend_kind(&self) -> BackendKind {
        self.backend_kind
    }

    pub fn set_backend_kind(&mut self, kind: BackendKind) {
        self.backend_kind = kind;
    }

    pub fn set_model_path(&mut self, path: Option<String>) {
        self.model_path = path;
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
            "Initializing upscaler (scale={}, model={:?}, backend={:?})",
            self.config.scale_factor, self.config.model, self.backend_kind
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

#[cfg(feature = "gpu")]
fn gpu_upscale(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame: &RawFrame,
    scale: u32,
    level: f32,
) -> Option<RawFrame> {
    use wgpu::util::DeviceExt;
    let w = frame.resolution.width as usize;
    let h = frame.resolution.height as usize;
    if w == 0 || h == 0 || frame.data.len() < w * h * 3 {
        return None;
    }
    let scale = scale.max(1) as usize;
    let ow = w * scale;
    let oh = h * scale;
    // Prepare f32 src [w*h*3].
    let mut src = vec![0.0f32; w * h * 3];
    for i in 0..(w * h * 3) {
        src[i] = frame.data[i] as f32 / 255.0;
    }
    let src_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("src"),
        contents: bytemuck::cast_slice(&src),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let dst_size = (ow * oh * 3 * 4) as u64;
    let dst_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("dst"),
        size: dst_size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let params = [w as u32, h as u32, ow as u32, oh as u32, scale as u32];
    let params_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("params"),
        contents: bytemuck::cast_slice(&params),
        usage: wgpu::BufferUsages::UNIFORM,
    });

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("upscale"),
        source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(SHADER)),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: Some(&pipeline_layout),
        module: &shader,
        entry_point: "main",
        compilation_options: Default::default(),
        cache: None,
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: params_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: src_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: dst_buf.as_entire_binding(),
            },
        ],
    });
    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: None,
            timestamp_writes: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups((ow as u32).div_ceil(8), (oh as u32).div_ceil(8), 1);
    }
    // readback
    let read_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size: dst_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(&dst_buf, 0, &read_buf, 0, dst_size);
    queue.submit(Some(encoder.finish()));
    // map
    let slice = read_buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::Maintain::Wait);
    if rx.recv().ok()?.is_err() {
        return None;
    }
    let data = slice.get_mapped_range();
    let floats: &[f32] = bytemuck::cast_slice(&data);
    let mut out_data = vec![0u8; ow * oh * 3];
    for i in 0..(ow * oh * 3) {
        out_data[i] = (floats[i].clamp(0.0, 1.0) * 255.0) as u8;
    }
    drop(data);
    read_buf.unmap();

    // sharpen on CPU if level>0 (reuse original logic)
    if level > 0.0 {
        let amount = level * 0.5;
        let orig = out_data.clone();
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
                    out_data[idx] = (center + amount * laplacian).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    Some(RawFrame {
        data: out_data,
        resolution: studio_core::Resolution::new(ow as u32, oh as u32),
        format: frame.format,
        timestamp_ms: frame.timestamp_ms,
    })
}

#[cfg(feature = "gpu")]
const SHADER: &str = r#"
struct Params { w: u32, h: u32, ow: u32, oh: u32, scale: u32 };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(8,8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let ox = gid.x;
    let oy = gid.y;
    if (ox >= params.ow || oy >= params.oh) { return; }
    let scale = f32(params.scale);
    let src_x = f32(ox) / scale;
    let src_y = f32(oy) / scale;
    var x0 = u32(floor(src_x));
    var y0 = u32(floor(src_y));
    if (x0 > params.w - 1u) { x0 = params.w - 1u; }
    if (y0 > params.h - 1u) { y0 = params.h - 1u; }
    var x1 = x0 + 1u;
    var y1 = y0 + 1u;
    if (x1 > params.w - 1u) { x1 = params.w - 1u; }
    if (y1 > params.h - 1u) { y1 = params.h - 1u; }
    let fx = src_x - f32(x0);
    let fy = src_y - f32(y0);
    let w = params.w;
    for (var c: u32 = 0u; c < 3u; c = c + 1u) {
        let v00 = src[(y0 * w + x0) * 3u + c];
        let v10 = src[(y0 * w + x1) * 3u + c];
        let v01 = src[(y1 * w + x0) * 3u + c];
        let v11 = src[(y1 * w + x1) * 3u + c];
        let val = v00 * (1.0 - fx) * (1.0 - fy)
               + v10 * fx * (1.0 - fy)
               + v01 * (1.0 - fx) * fy
               + v11 * fx * fy;
        dst[(oy * params.ow + ox) * 3u + c] = val;
    }
}
"#;
