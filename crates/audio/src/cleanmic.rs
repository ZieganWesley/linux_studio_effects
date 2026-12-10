//! The CleanMic virtual microphone node.
//!
//! The sound server (PulseAudio or PipeWire with `pipewire-pulse`) owns the
//! nodes. `pactl` is the source of truth for the sink list, because the ALSA
//! plugin shows only one "pulse" PCM and hides the node names. When the node is
//! missing the app asks the server to make it with `module-null-sink`.
//!
//! The node is left in place after stop so an app that already selected it
//! keeps a valid device.

use std::process::Command;
use std::time::{Duration, Instant};

use studio_core::StudioError;

/// Node name used by the sound server and by other apps.
pub const CLEANMIC_SINK_NAME: &str = "CleanMic";

/// How long to wait for a new node to show up in the server list.
const WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Exact node-name match for the sink list (`CleanMic`, `cleanmic`).
pub fn is_cleanmic_sink_name(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(CLEANMIC_SINK_NAME)
}

fn pactl_output(args: &[&str]) -> Result<String, StudioError> {
    let output = Command::new("pactl")
        .args(args)
        .output()
        .map_err(|e| StudioError::Audio(format!("cannot run pactl {}: {}", args.join(" "), e)))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            output.status.to_string()
        } else {
            stderr
        };
        return Err(StudioError::Audio(format!(
            "pactl {} failed: {}",
            args.join(" "),
            detail
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Parse `pactl list short sinks` rows: index, name, driver, spec, state.
fn parse_sink_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let name = line
                .split('\t')
                .nth(1)
                .or_else(|| line.split_whitespace().nth(1))?;
            let name = name.trim();
            if name.is_empty() {
                None
            } else {
                Some(name.to_string())
            }
        })
        .collect()
}

fn sink_present() -> Result<bool, StudioError> {
    let out = pactl_output(&["list", "short", "sinks"])?;
    Ok(parse_sink_names(&out)
        .iter()
        .any(|name| is_cleanmic_sink_name(name)))
}

fn load_module_args() -> Vec<String> {
    // PulseAudio rejects unknown arguments, so pass only what module-null-sink
    // defines. `media.class` is a PipeWire node property, not a module argument.
    vec![
        "load-module".to_string(),
        "module-null-sink".to_string(),
        format!("sink_name={}", CLEANMIC_SINK_NAME),
        format!("sink_properties=device.description={}", CLEANMIC_SINK_NAME),
    ]
}

/// First token of `pactl load-module` output is the module id.
fn parse_module_id(stdout: &str) -> Option<String> {
    let first = stdout.split_whitespace().next()?;
    if !first.is_empty() && first.chars().all(|c| c.is_ascii_digit()) {
        Some(first.to_string())
    } else {
        None
    }
}

fn create_cleanmic_sink() -> Result<Option<String>, StudioError> {
    let args = load_module_args();
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    Ok(parse_module_id(&pactl_output(&refs)?))
}

fn unload_module(id: &str) -> Result<(), StudioError> {
    pactl_output(&["unload-module", id]).map(|_| ())
}

fn wait_for_sink(timeout: Duration) -> Result<bool, StudioError> {
    let start = Instant::now();
    loop {
        if sink_present()? {
            return Ok(true);
        }
        if start.elapsed() >= timeout {
            return Ok(false);
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// Unload the module that provides the CleanMic node, so the device is freed.
/// Used on app exit. The caller owns the id, so this is not called for a node
/// that the app did not create.
pub fn destroy_cleanmic_sink(module_id: &str) -> Result<(), StudioError> {
    let ids: Vec<&str> = module_id
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        return Err(StudioError::Audio(
            "no CleanMic module id to unload".to_string(),
        ));
    }
    let mut last_err = None;
    for id in ids.into_iter().rev() {
        if let Err(e) = unload_module(id) {
            last_err = Some(e);
        }
    }
    match last_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The module id this run created, handed out once so a second teardown cannot
/// unload the module twice.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CreatedModule(Option<String>);

impl CreatedModule {
    pub fn new(module_id: Option<String>) -> Self {
        Self(module_id.filter(|id| !id.trim().is_empty()))
    }

    pub fn is_some(&self) -> bool {
        self.0.is_some()
    }

    pub fn take(&mut self) -> Option<String> {
        self.0.take()
    }
}

/// Make sure the CleanMic node exists. Returns the module id when this call
/// loaded it, so the caller can report that it made a new node.
fn create_cleanmic_virtual_source() -> Option<String> {
    let master = format!("master={}.monitor", CLEANMIC_SINK_NAME);
    let src_name = format!("source_name={}Source", CLEANMIC_SINK_NAME);
    let props = format!(
        "source_properties=device.description=\"Studio {}\"",
        CLEANMIC_SINK_NAME
    );
    pactl_output(&["load-module", "module-remap-source", &master, &src_name, &props])
        .ok()
        .and_then(|out| parse_module_id(&out))
}

pub fn ensure_cleanmic_sink() -> Result<Option<String>, StudioError> {
    if sink_present()? {
        return Ok(None);
    }
    let module = create_cleanmic_sink()?;
    if wait_for_sink(WAIT_TIMEOUT)? {
        let combined = match (module, create_cleanmic_virtual_source()) {
            (Some(sink_id), Some(src_id)) => Some(format!("{sink_id},{src_id}")),
            (sink_id, _) => sink_id,
        };
        return Ok(combined);
    }
    if let Some(id) = &module {
        // Do not leak a module that loaded but produced no usable sink.
        unload_module(id)?;
    }
    Err(StudioError::Audio(format!(
        "{} was created but did not appear in the sink list within {:?}",
        CLEANMIC_SINK_NAME, WAIT_TIMEOUT
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sink_name_match_is_exact_and_case_insensitive() {
        assert!(is_cleanmic_sink_name("CleanMic"));
        assert!(is_cleanmic_sink_name("cleanmic"));
        assert!(is_cleanmic_sink_name(" CleanMic "));
        assert!(!is_cleanmic_sink_name("CleanMic-monitor"));
        assert!(!is_cleanmic_sink_name("MyCleanMic"));
        assert!(!is_cleanmic_sink_name("NativeSink"));
    }

    #[test]
    fn load_arguments_are_valid_for_module_null_sink() {
        let args = load_module_args();
        assert_eq!(args[0], "load-module");
        assert_eq!(args[1], "module-null-sink");
        assert!(args.iter().any(|a| a == "sink_name=CleanMic"));
        assert!(args
            .iter()
            .any(|a| a == "sink_properties=device.description=CleanMic"));
        // PulseAudio rejects media.class on module-null-sink.
        assert!(!args.iter().any(|a| a.starts_with("media.class=")));
    }

    #[test]
    fn parses_short_sink_rows() {
        let text = "0\tNativeSink\tmodule-null-sink.c\ts16le 2ch 44100Hz\tIDLE\n1\tCleanMic\tmodule-null-sink.c\ts16le 1ch 48000Hz\tIDLE\n";
        assert_eq!(parse_sink_names(text), vec!["NativeSink", "CleanMic"]);
        assert_eq!(parse_sink_names("0 CleanMic x y\n"), vec!["CleanMic"]);
        assert!(parse_sink_names("").is_empty());
    }

    #[test]
    fn created_module_hands_out_the_id_once() {
        let mut module = CreatedModule::new(Some("528".to_string()));
        assert!(module.is_some());
        assert_eq!(module.take(), Some("528".to_string()));
        // A second teardown must not unload the same module again.
        assert_eq!(module.take(), None);
        assert!(!module.is_some());
    }

    #[test]
    fn created_module_ignores_an_empty_id() {
        assert!(!CreatedModule::new(None).is_some());
        assert!(!CreatedModule::new(Some("  ".to_string())).is_some());
    }

    #[test]
    fn destroy_rejects_an_empty_module_id() {
        assert!(destroy_cleanmic_sink("   ").is_err());
    }

    #[test]
    fn module_id_comes_from_the_first_number() {
        assert_eq!(parse_module_id("528\n"), Some("528".to_string()));
        assert_eq!(parse_module_id("  17  "), Some("17".to_string()));
        assert_eq!(parse_module_id("Failure: no server"), None);
        assert_eq!(parse_module_id(""), None);
    }
}
