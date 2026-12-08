use thiserror::Error;

#[derive(Error, Debug)]
pub enum StudioError {
    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Capture error: {0}")]
    Capture(String),

    #[error("Processing error: {0}")]
    Processing(String),

    #[error("Output error: {0}")]
    Output(String),

    #[error("Audio error: {0}")]
    Audio(String),

    #[error("Inference error: {0}")]
    Inference(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Device not available: {0}")]
    DeviceUnavailable(String),

    #[error("Model not found: {0}")]
    ModelNotFound(String),
}

pub type Result<T> = std::result::Result<T, StudioError>;
