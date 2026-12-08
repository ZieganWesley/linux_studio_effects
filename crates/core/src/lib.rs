//! Core types, configuration, and trait definitions shared across all Studio Effects backends.

pub mod config;
pub mod crash;
pub mod error;
pub mod i18n;
pub mod pipeline;
pub mod types;

pub use config::AppConfig;
pub use crash::{export_diagnostics, install_panic_hook, write_crash_dump};
pub use error::StudioError;
pub use i18n::{parse_locale, Locale, Translator};
pub use pipeline::{
    AudioBackend, CaptureBackend, EffectBackend, OutputBackend, Pipeline, PipelineStage,
    QualityController,
};
pub use types::*;
