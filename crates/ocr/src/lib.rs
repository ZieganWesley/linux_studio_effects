//! OCR: hotkey → region select → text extraction → clipboard.

use studio_core::{EffectBackend, OcrConfig, RawFrame, StudioError};
use tracing::info;

pub struct OcrBackend {
    config: OcrConfig,
    pub enabled: bool,
}

impl OcrBackend {
    pub fn new(config: OcrConfig) -> Self {
        let enabled = config.enabled;
        Self { config, enabled }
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
        // Stub: register global hotkey, portal region select, RapidOCR pipeline.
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

    /// Extract text from a frame region (stub).
    pub fn extract_text(
        &self,
        _frame_data: &[u8],
        _region: (u32, u32, u32, u32),
    ) -> Result<String, StudioError> {
        Ok(String::new())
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
