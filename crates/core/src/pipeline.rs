use crate::types::{RawFrame, Resolution};
use crate::StudioError;

/// A trait for any effect backend that processes frames.
pub trait EffectBackend: Send + Sync {
    /// Human-readable name of this backend.
    fn name(&self) -> &str;

    /// Initialize the backend (load models, set up resources).
    fn init(&mut self) -> Result<(), StudioError>;

    /// Process a single frame in-place.
    fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError>;

    /// Whether this backend is currently enabled.
    fn is_enabled(&self) -> bool;

    /// Enable or disable this backend.
    fn set_enabled(&mut self, enabled: bool);

    /// Update intensity level (0.0–1.0).
    fn set_level(&mut self, level: f32);
}

/// A trait for capture backends.
pub trait CaptureBackend: Send {
    fn name(&self) -> &str;
    fn init(&mut self, resolution: Resolution) -> Result<(), StudioError>;
    fn capture_frame(&mut self) -> Result<RawFrame, StudioError>;
    fn release(&mut self);
}

/// A trait for output backends (virtual camera, etc.).
pub trait OutputBackend: Send {
    fn name(&self) -> &str;
    fn init(&mut self, resolution: Resolution) -> Result<(), StudioError>;
    fn write_frame(&mut self, frame: &RawFrame) -> Result<(), StudioError>;
    fn release(&mut self);
}

/// A trait for audio backends.
pub trait AudioBackend: Send {
    fn name(&self) -> &str;
    fn init(&mut self) -> Result<(), StudioError>;
    fn process_audio(&mut self, samples: &mut [f32]) -> Result<(), StudioError>;
    fn release(&mut self);
    fn is_enabled(&self) -> bool {
        true
    }
    fn set_enabled(&mut self, _enabled: bool) {}
    fn set_level(&mut self, _level: f32) {}
    fn set_vad_threshold(&mut self, _v: f32) {}
    fn set_echo_cancel(&mut self, _v: bool) {}
    fn set_echo_cancel_delay(&mut self, _v: usize) {}
}

/// Pipeline stage wrapper that tracks enabled state and level.
pub struct PipelineStage {
    pub backend: Box<dyn EffectBackend>,
    pub enabled: bool,
    pub level: f32,
}

impl PipelineStage {
    pub fn new(backend: Box<dyn EffectBackend>) -> Self {
        let enabled = backend.is_enabled();
        let level = 1.0;
        Self {
            backend,
            enabled,
            level,
        }
    }

    pub fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        if self.enabled {
            self.backend.set_level(self.level);
            self.backend.process(frame)
        } else {
            Ok(())
        }
    }
}

/// A processing pipeline that chains multiple stages.
pub struct Pipeline {
    pub stages: Vec<PipelineStage>,
}

impl Pipeline {
    pub fn new() -> Self {
        Self { stages: Vec::new() }
    }

    pub fn add_stage(&mut self, stage: PipelineStage) {
        self.stages.push(stage);
    }

    pub fn process_frame(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        for stage in &mut self.stages {
            stage.process(frame)?;
        }
        Ok(())
    }

    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}
