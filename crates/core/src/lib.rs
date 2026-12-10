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

/// Probes whether `libonnxruntime.so` (or a versioned `libonnxruntime.so.1*` in
/// standard Linux library paths / `ORT_DYLIB_PATH`) exists on disk so `ort`
/// dynamic loading never panics when ONNX Runtime is not installed.
fn is_compatible_ort_so(path: &std::path::Path) -> bool {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = resolved
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(ver) = name.strip_prefix("libonnxruntime.so.") {
        let mut parts = ver.split('.').filter_map(|s| s.parse::<u32>().ok());
        let major = parts.next().unwrap_or(0);
        let minor = parts.next().unwrap_or(0);
        // ort 2.0.0-rc.15 requires ONNX Runtime >= 1.31.x (panics on 1.26.0, etc.)
        return major > 1 || (major == 1 && minor >= 31);
    }
    false
}

/// Probes whether a compatible `libonnxruntime.so` (>= 1.31.x) exists so `ort`
/// dynamic loading never panics when ONNX Runtime is missing or too old.
pub fn probe_onnx_runtime_dylib() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        if let Ok(p) = std::env::var("ORT_DYLIB_PATH") {
            let path = std::path::Path::new(&p);
            if !p.trim().is_empty() && path.exists() && is_compatible_ort_so(path) {
                return true;
            }
        }
        let mut search_dirs: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(ld) = std::env::var("LD_LIBRARY_PATH") {
            for part in ld.split(':').filter(|s| !s.is_empty()) {
                search_dirs.push(std::path::PathBuf::from(part));
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            search_dirs.push(std::path::PathBuf::from(home).join(".local/share/studio-effects"));
        }
        for d in [
            "/usr/lib64",
            "/usr/lib",
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/local/lib64",
            "/usr/local/lib",
            "/opt/onnxruntime/lib",
        ] {
            search_dirs.push(std::path::PathBuf::from(d));
        }
        for dir in search_dirs {
            let exact = dir.join("libonnxruntime.so");
            if exact.exists() && is_compatible_ort_so(&exact) {
                std::env::set_var("ORT_DYLIB_PATH", &exact);
                return true;
            }
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with("libonnxruntime.so.1") && is_compatible_ort_so(&entry.path()) {
                        let p = entry.path();
                        std::env::set_var("ORT_DYLIB_PATH", &p);
                        return true;
                    }
                }
            }
        }
        false
    })
}
