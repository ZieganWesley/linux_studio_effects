//! Core types, configuration, and trait definitions shared across all Studio Effects backends.

pub mod config;
pub mod error;
pub mod pipeline;
pub mod types;

pub use config::AppConfig;
pub use error::StudioError;
pub use pipeline::{
    AudioBackend, CaptureBackend, EffectBackend, OutputBackend, Pipeline, PipelineStage,
    QualityController,
};
pub use types::*;
