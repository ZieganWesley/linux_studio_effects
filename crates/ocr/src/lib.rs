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

/// A parsed global hotkey binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    pub modifiers: Vec<String>,
    pub key: String,
}

impl Hotkey {
    pub fn parse(s: &str) -> Option<Self> {
        let parts: Vec<&str> = s.split('+').map(|p| p.trim()).collect();
        if parts.is_empty() {
            return None;
        }
        let key = parts[parts.len() - 1].to_string();
        let modifiers = parts[..parts.len() - 1]
            .iter()
            .map(|p| p.to_string())
            .collect();
        Some(Self { modifiers, key })
    }

    pub fn display(&self) -> String {
        if self.modifiers.is_empty() {
            self.key.clone()
        } else {
            format!("{}+{}", self.modifiers.join("+"), self.key)
        }
    }
}

/// Draggable region selector state for OCR/caption region selection.
#[derive(Debug, Clone, Copy, Default)]
pub struct RegionSelector {
    pub start: Option<(i32, i32)>,
    pub end: Option<(i32, i32)>,
    pub dragging: bool,
}

impl RegionSelector {
    pub fn begin(&mut self, x: i32, y: i32) {
        self.start = Some((x, y));
        self.end = Some((x, y));
        self.dragging = true;
    }

    pub fn update(&mut self, x: i32, y: i32) {
        if self.dragging {
            self.end = Some((x, y));
        }
    }

    pub fn finish(&mut self) -> Option<OcrRegion> {
        self.dragging = false;
        match (self.start, self.end) {
            (Some((x0, y0)), Some((x1, y1))) => {
                let x = x0.min(x1).max(0) as u32;
                let y = y0.min(y1).max(0) as u32;
                let w = (x0 - x1).unsigned_abs();
                let h = (y0 - y1).unsigned_abs();
                if w == 0 || h == 0 {
                    None
                } else {
                    Some(OcrRegion { x, y, w, h })
                }
            }
            _ => None,
        }
    }
}

#[cfg(feature = "onnx")]
use ort::session::Session;

pub struct OcrBackend {
    config: OcrConfig,
    pub enabled: bool,
    pub backend_kind: BackendKind,
    pub model_path: Option<String>,
    #[cfg(feature = "onnx")]
    pub ort_session: Option<Session>,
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
            #[cfg(feature = "onnx")]
            ort_session: None,
            clipboard: String::new(),
            last_region: None,
            last_text: String::new(),
            hotkey_registered: false,
        }
    }

    /// Register the global hotkey. With the `x11-hotkey` feature this attempts a
    /// real X11 grab (requires a running X server and the `DISPLAY` env var);
    /// without it, or when the platform call fails, it keeps an in-memory
    /// registration so callers and tests still work. A full global hotkey that
    /// invokes a callback needs a platform hotkey crate (none is available in
    /// this workspace) and an event loop, so callback dispatch is not wired.
    pub fn register_hotkey(&mut self, _hotkey: &str) -> Result<(), StudioError> {
        #[cfg(feature = "x11-hotkey")]
        {
            if std::env::var("DISPLAY").is_err() {
                return Err(StudioError::Config(
                    "x11-hotkey: DISPLAY is not set; cannot register a global hotkey".into(),
                ));
            }
            // Real X11 global-hotkey registration is not implemented here: it
            // needs XGrabKey plus a long-lived event loop, and no hotkey crate
            // is available in this workspace. Report the blocker instead of
            // silently succeeding.
            return Err(StudioError::Config(
                "x11-hotkey: real X11 global hotkey registration is not implemented (no hotkey crate available)".into(),
            ));
        }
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

    #[cfg(feature = "onnx")]
    pub fn try_ort_extract_text(
        &mut self,
        frame_data: &[u8],
        region: OcrRegion,
        frame_width: u32,
    ) -> Option<String> {
        use ndarray::Array4;
        let session = self.ort_session.as_mut()?;
        if frame_width == 0 {
            return None;
        }
        let w = region.w as usize;
        let h = region.h as usize;
        if w == 0 || h == 0 {
            return None;
        }
        let needed = (region.y + region.h) as usize * frame_width as usize * 3;
        if frame_data.len() < needed {
            return None;
        }
        let mut data = vec![0.0f32; 3 * h * w];
        for ry in 0..h {
            for rx in 0..w {
                let px = (region.x + rx as u32) as usize;
                let py = (region.y + ry as u32) as usize;
                let i = (py * frame_width as usize + px) * 3;
                if i + 2 >= frame_data.len() {
                    return None;
                }
                data[ry * w + rx] = frame_data[i] as f32 / 255.0;
                data[h * w + ry * w + rx] = frame_data[i + 1] as f32 / 255.0;
                data[2 * h * w + ry * w + rx] = frame_data[i + 2] as f32 / 255.0;
            }
        }
        let input = Array4::from_shape_vec((1, 3, h, w), data).ok()?;
        let tensor = ort::value::TensorRef::from_array_view(input.view()).ok()?;
        let outputs = session.run(ort::inputs![tensor]).ok()?;
        let (_, out) = outputs.iter().next()?;
        let (shape, values) = out.try_extract_strings().ok()?;
        let dims: Vec<i64> = shape.iter().copied().collect();
        if !verify_ocr_shape(&dims, values.len()) {
            return None;
        }
        let text = values
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let text = text.trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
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

        #[cfg(feature = "onnx")]
        {
            if self.ort_session.is_some() {
                if let Some(text) = self.try_ort_extract_text(frame_data, region, frame_width) {
                    self.last_region = Some(region);
                    self.last_text = text.clone();
                    return Ok(text);
                }
            }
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

    /// Copy text to the clipboard. The system clipboard is used when the
    /// `clipboard` feature is enabled and the platform API succeeds; the
    /// in-memory copy is always kept as a fallback.
    pub fn copy_to_clipboard(&mut self, text: &str) {
        self.clipboard = text.to_string();
        #[cfg(feature = "clipboard")]
        {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(text.to_string());
            }
        }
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

/// Pure shape verification for an OCR ONNX output.
pub fn verify_ocr_shape(dims: &[i64], value_count: usize) -> bool {
    let total: i64 = if dims.is_empty() {
        1
    } else {
        dims.iter().product()
    };
    total as usize == value_count
}

impl Default for OcrBackend {
    fn default() -> Self {
        Self::new(OcrConfig::default())
    }
}

impl OcrBackend {
    pub fn init(&mut self) -> Result<(), StudioError> {
        info!(
            "Initializing OCR (lang={}, backend={:?})",
            self.config.language, self.backend_kind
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
        info!(
            "Initializing OCR (lang={}, backend={:?})",
            self.config.language, self.backend_kind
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
