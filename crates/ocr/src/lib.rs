//! OCR: hotkey → region select → text extraction → clipboard.

use studio_core::{
    BackendKind, DeviceAvailability, EffectBackend, OcrConfig, RawFrame, StudioError,
};
use tracing::info;

/// A selected screen region (x, y, width, height).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcrRegion {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl OcrRegion {
    pub fn area(&self) -> u32 {
        self.w * self.h
    }
}

pub struct OcrBackend {
    config: OcrConfig,
    pub enabled: bool,
    pub backend_kind: BackendKind,
    pub model_path: Option<String>,
    /// In-memory clipboard (system clipboard swap-in point).
    clipboard: String,
    last_region: Option<OcrRegion>,
    last_text: String,
    hotkey_registered: bool,
}

impl OcrBackend {
    pub fn new(config: OcrConfig) -> Self {
        let enabled = config.enabled;
        Self {
            config,
            enabled,
            backend_kind: BackendKind::Placeholder,
            model_path: None,
            clipboard: String::new(),
            last_region: None,
            last_text: String::new(),
            hotkey_registered: false,
        }
    }

    /// Register the global hotkey (stub; real impl uses platform hotkey API).
    pub fn register_hotkey(&mut self, _hotkey: &str) -> Result<(), StudioError> {
        self.hotkey_registered = true;
        Ok(())
    }

    pub fn hotkey_registered(&self) -> bool {
        self.hotkey_registered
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
    pub fn init_inference(&mut self) -> Result<BackendKind, StudioError> {
        if matches!(
            self.backend_kind,
            BackendKind::OnnxNpu | BackendKind::OnnxCpu
        ) {
            self.backend_kind = BackendKind::Placeholder;
        }
        Ok(self.backend_kind)
    }

    /// Extract text from a frame region (deterministic placeholder for
    /// RapidOCR; real impl runs ONNX OCR model).
    pub fn extract_text(
        &mut self,
        frame_data: &[u8],
        region: OcrRegion,
        frame_width: u32,
    ) -> Result<String, StudioError> {
        if frame_width == 0 {
            return Err(StudioError::Config("zero frame width".into()));
        }
        let needed = (region.y + region.h) as usize * frame_width as usize * 3;
        if frame_data.len() < needed {
            return Err(StudioError::Config("frame too small".into()));
        }
        // Deterministic placeholder: derive a token from region brightness.
        let mut sum: u64 = 0;
        let mut count: u64 = 0;
        for ry in 0..region.h {
            for rx in 0..region.w {
                let px = (region.x + rx) as usize;
                let py = (region.y + ry) as usize;
                let idx = (py * frame_width as usize + px) * 3;
                if idx + 2 < frame_data.len() {
                    sum += frame_data[idx] as u64
                        + frame_data[idx + 1] as u64
                        + frame_data[idx + 2] as u64;
                    count += 1;
                }
            }
        }
        let avg = if count > 0 { sum / (count * 3) } else { 0 };
        let text = format!("OCR:{}:{}", self.config.language, avg);
        self.last_region = Some(region);
        self.last_text = text.clone();
        Ok(text)
    }

    /// Copy text to the (in-memory) clipboard.
    pub fn copy_to_clipboard(&mut self, text: &str) {
        self.clipboard = text.to_string();
    }

    pub fn clipboard_text(&self) -> &str {
        &self.clipboard
    }

    pub fn last_region(&self) -> Option<OcrRegion> {
        self.last_region
    }

    pub fn last_text(&self) -> &str {
        &self.last_text
    }

    /// Full pipeline: region select → extract → clipboard.
    pub fn capture_and_copy(
        &mut self,
        frame_data: &[u8],
        region: OcrRegion,
        frame_width: u32,
    ) -> Result<String, StudioError> {
        let text = self.extract_text(frame_data, region, frame_width)?;
        self.copy_to_clipboard(&text);
        Ok(text)
    }
}

impl Default for OcrBackend {
    fn default() -> Self {
        Self::new(OcrConfig::default())
    }
}

impl OcrBackend {
    pub fn init(&mut self) -> Result<(), StudioError> {
        info!("Initializing OCR (lang={})", self.config.language);
        Ok(())
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.config.enabled = enabled;
    }

    pub fn config(&self) -> &OcrConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut OcrConfig {
        &mut self.config
    }
}

impl EffectBackend for OcrBackend {
    fn name(&self) -> &str {
        "ocr"
    }

    fn init(&mut self) -> Result<(), StudioError> {
        info!("Initializing OCR (lang={})", self.config.language);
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
