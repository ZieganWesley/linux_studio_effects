//! Telemetry-free local crash reporting and diagnostics export.

use crate::StudioError;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn crash_dump_dir() -> String {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    format!("{}/.local/share/studio-effects/crash-dumps", home)
}

pub fn write_crash_dump(message: &str) -> Result<String, StudioError> {
    let dir = crash_dump_dir();
    fs::create_dir_all(&dir).map_err(|e| StudioError::Config(e.to_string()))?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = format!("{}/crash-{}.txt", dir, ts);
    let contents = format!(
        "Studio Effects crash dump\nTimestamp: {}\n\n{}\n",
        ts, message
    );
    fs::write(&path, contents).map_err(|e| StudioError::Config(e.to_string()))?;
    Ok(path)
}

pub fn export_diagnostics(dest: &str) -> Result<(), StudioError> {
    let contents = format!(
        "Studio Effects diagnostics\nCPU: {}\n",
        std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("model name"))
                    .map(|l| l.to_string())
            })
            .unwrap_or_else(|| "unknown".to_string())
    );
    if let Some(parent) = std::path::Path::new(dest).parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(dest, contents).map_err(|e| StudioError::Config(e.to_string()))?;
    Ok(())
}

pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_crash_dump(&info.to_string());
        prev(info);
    }));
}
