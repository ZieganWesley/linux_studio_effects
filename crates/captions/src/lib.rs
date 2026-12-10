//! Auto captions: live STT overlay for video calls.

use studio_core::{
    BackendKind, CaptionConfig, CaptionPosition, DeviceAvailability, EffectBackend, RawFrame,
    StudioError,
};
use tracing::info;

/// A single caption segment with timing.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptionSegment {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

#[cfg(feature = "onnx")]
use ort::session::Session;

pub struct CaptionsBackend {
    config: CaptionConfig,
    pub enabled: bool,
    pub backend_kind: BackendKind,
    pub model_path: Option<String>,
    #[cfg(feature = "onnx")]
    pub ort_session: Option<Session>,
    segments: Vec<CaptionSegment>,
    current_text: String,
    next_id: u64,
}

impl CaptionsBackend {
    pub fn new(config: CaptionConfig) -> Self {
        let enabled = config.enabled;
        Self {
            config,
            enabled,
            backend_kind: BackendKind::Placeholder,
            model_path: None,
            #[cfg(feature = "onnx")]
            ort_session: None,
            segments: Vec::new(),
            current_text: String::new(),
            next_id: 0,
        }
    }

    #[cfg(feature = "onnx")]
    pub fn try_ort_transcribe(&mut self, samples: &[f32], start_ms: u64) -> Option<CaptionSegment> {
        use ndarray::Array2;
        let session = self.ort_session.as_mut()?;
        if samples.is_empty() {
            return None;
        }
        let n = samples.len();
        let input = Array2::from_shape_vec((1, n), samples.to_vec()).ok()?;
        let tensor = ort::value::TensorRef::from_array_view(input.view()).ok()?;
        let outputs = session.run(ort::inputs![tensor]).ok()?;
        let (_, out) = outputs.iter().next()?;
        let (shape, values) = out.try_extract_strings().ok()?;
        let dims: Vec<i64> = shape.iter().copied().collect();
        if !verify_caption_shape(&dims, values.len()) {
            return None;
        }
        let text = values
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let text = text.trim().to_string();
        if text.is_empty() {
            return None;
        }
        self.next_id += 1;
        let dur_ms = (samples.len() as u64 * 1000) / 16000;
        let dur_ms = dur_ms.max(500);
        let seg = CaptionSegment {
            text: text.clone(),
            start_ms,
            end_ms: start_ms + dur_ms,
        };
        self.segments.push(seg.clone());
        self.current_text = seg.text.clone();
        Some(seg)
    }

    /// Deterministic placeholder transcription (model-swappable for Whisper).
    /// Produces a caption segment based on audio energy.
    pub fn transcribe(&mut self, samples: &[f32], start_ms: u64) -> Option<CaptionSegment> {
        #[cfg(feature = "onnx")]
        {
            if self.ort_session.is_some() {
                if let Some(seg) = self.try_ort_transcribe(samples, start_ms) {
                    return Some(seg);
                }
            }
        }
        if samples.is_empty() {
            return None;
        }
        let rms: f32 = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        if rms < 0.01 {
            return None;
        }
        self.next_id += 1;
        let dur_ms = (samples.len() as u64 * 1000) / 16000; // assume 16kHz
        let dur_ms = dur_ms.max(500);
        let seg = CaptionSegment {
            text: format!("caption #{}", self.next_id),
            start_ms,
            end_ms: start_ms + dur_ms,
        };
        self.segments.push(seg.clone());
        self.current_text = seg.text.clone();
        Some(seg)
    }

    pub fn segments(&self) -> &[CaptionSegment] {
        &self.segments
    }

    pub fn current_text(&self) -> &str {
        &self.current_text
    }

    pub fn clear(&mut self) {
        self.segments.clear();
        self.current_text.clear();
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

    /// Render overlay text for the current caption at the configured position.
    pub fn overlay_text(&self) -> String {
        if self.current_text.is_empty() {
            return String::new();
        }
        match self.config.overlay_position {
            CaptionPosition::Bottom => format!("[bottom] {}", self.current_text),
            CaptionPosition::Top => format!("[top] {}", self.current_text),
        }
    }

    pub fn set_position(&mut self, pos: CaptionPosition) {
        self.config.overlay_position = pos;
    }
}

/// Pure shape verification for a captions ONNX output.
pub fn verify_caption_shape(dims: &[i64], value_count: usize) -> bool {
    let total: i64 = if dims.is_empty() {
        1
    } else {
        dims.iter().product()
    };
    total as usize == value_count
}

impl Default for CaptionsBackend {
    fn default() -> Self {
        Self::new(CaptionConfig::default())
    }
}

impl CaptionsBackend {
    pub fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing captions (lang={}, position={:?}, backend={:?})",
            self.config.language, self.config.overlay_position, self.backend_kind
        );
        if self.model_path.is_some() {
            self.backend_kind = BackendKind::OnnxCpu;
            let _ =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.init_inference()));
        }
        Ok(())
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.config.enabled = enabled;
    }

    pub fn config(&self) -> &CaptionConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut CaptionConfig {
        &mut self.config
    }
}

impl EffectBackend for CaptionsBackend {
    fn name(&self) -> &str {
        "captions"
    }

    fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing captions (lang={}, position={:?}, backend={:?})",
            self.config.language, self.config.overlay_position, self.backend_kind
        );
        if self.model_path.is_some() {
            self.backend_kind = BackendKind::OnnxCpu;
            let _ =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.init_inference()));
        }
        Ok(())
    }

    fn process(&mut self, _frame: &mut RawFrame) -> Result<(), StudioError> {
        Ok(())
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.config.enabled = enabled;
    }

    fn set_level(&mut self, _level: f32) {}
}
