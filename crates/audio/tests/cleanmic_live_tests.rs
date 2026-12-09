//! Live tests against a running sound server.
//!
//! They need a real PulseAudio or PipeWire server with `pactl` on PATH, so they
//! are gated by environment variables and skip otherwise:
//!
//! - `STUDIO_CLEANMIC_LIVE=1`: server reachable; create, then reuse CleanMic.
//! - `STUDIO_CLEANMIC_DEAD_SERVER=1`: `PULSE_SERVER` points at a dead socket;
//!   resolution must fall back to ALSA and keep the pactl error.
//! - `STUDIO_CLEANMIC_FAKE_PACTL=<dir>`: `<dir>/pactl` is a stub that answers
//!   the sink list but fails `load-module`; resolution must report the error
//!   and must not unload anything.

use std::process::Command;

use studio_audio::{resolve_sink_or_create_cleanmic, OutputTarget, PcmSink, PulseSink};

fn pactl_lines(args: &[&str]) -> Vec<String> {
    let out = Command::new("pactl")
        .args(args)
        .output()
        .expect("pactl must run");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| line.to_string())
        .collect()
}

fn pactl_sink_names() -> Vec<String> {
    pactl_lines(&["list", "short", "sinks"])
        .iter()
        .filter_map(|line| line.split('\t').nth(1).map(|s| s.trim().to_string()))
        .collect()
}

fn cleanmic_sink_index() -> String {
    pactl_lines(&["list", "short", "sinks"])
        .iter()
        .find(|line| line.split('\t').nth(1).map(|n| n.trim()) == Some("CleanMic"))
        .and_then(|line| line.split('\t').next().map(|s| s.trim().to_string()))
        .expect("CleanMic must be listed by pactl")
}

fn cleanmic_module_ids() -> Vec<String> {
    pactl_lines(&["list", "short", "modules"])
        .iter()
        .filter(|line| line.contains("module-null-sink") && line.contains("sink_name=CleanMic"))
        .filter_map(|line| line.split('\t').next().map(|s| s.trim().to_string()))
        .collect()
}

fn expect_alsa(resolution: &studio_audio::SinkResolution) -> String {
    match &resolution.target {
        OutputTarget::Alsa(device) => device.id.clone(),
        OutputTarget::CleanMic => panic!("expected the ALSA sink path"),
    }
}

#[test]
fn live_create_then_reuse_cleanmic() {
    if std::env::var("STUDIO_CLEANMIC_LIVE").ok().as_deref() != Some("1") {
        return;
    }
    // Start from a server without the node.
    for id in cleanmic_module_ids() {
        let _ = Command::new("pactl").args(["unload-module", &id]).status();
    }
    assert!(!pactl_sink_names().iter().any(|n| n == "CleanMic"));

    let first = resolve_sink_or_create_cleanmic(None);
    assert_eq!(first.target, OutputTarget::CleanMic, "{:?}", first.warning);
    assert!(
        first.created_module.is_some(),
        "first run must load the module"
    );

    let names = pactl_sink_names();
    println!("pactl list short sinks after resolve:\n{:?}", names);
    assert!(
        names.iter().any(|n| n == "CleanMic"),
        "pactl must list CleanMic, got {:?}",
        names
    );
    assert_eq!(cleanmic_module_ids().len(), 1);

    let second = resolve_sink_or_create_cleanmic(Some("CleanMic"));
    assert_eq!(
        second.target,
        OutputTarget::CleanMic,
        "{:?}",
        second.warning
    );
    assert!(
        second.created_module.is_none(),
        "second run must reuse the node"
    );
    assert_eq!(
        cleanmic_module_ids().len(),
        1,
        "must not load a duplicate module"
    );
}

#[test]
fn live_pulse_sink_writes_to_cleanmic_node() {
    if std::env::var("STUDIO_CLEANMIC_LIVE").ok().as_deref() != Some("1") {
        return;
    }
    let _ = resolve_sink_or_create_cleanmic(None);
    let index = cleanmic_sink_index();

    let mut sink = PulseSink::open("CleanMic", 48_000, 1).expect("CleanMic stream must open");
    sink.write(&vec![1000i16; 4_800])
        .expect("write must succeed");

    let inputs = pactl_lines(&["list", "short", "sink-inputs"]);
    println!("sink inputs: {:?} (CleanMic index {})", inputs, index);
    assert!(
        inputs
            .iter()
            .any(|line| line.split('\t').nth(1).map(|s| s.trim()) == Some(index.as_str())),
        "our stream must be attached to the CleanMic sink"
    );
}

#[test]
fn no_server_falls_back_to_alsa_and_reports_pactl_error() {
    if std::env::var("STUDIO_CLEANMIC_DEAD_SERVER").ok().as_deref() != Some("1") {
        return;
    }
    let resolution = resolve_sink_or_create_cleanmic(None);
    let alsa_id = expect_alsa(&resolution);
    assert!(!alsa_id.is_empty());
    let warning = resolution
        .warning
        .as_deref()
        .expect("fallback reason must be reported");
    println!("fallback warning: {}", warning);
    assert!(
        warning.contains("pactl") && warning.contains("CleanMic unavailable"),
        "warning must carry the pactl error: {}",
        warning
    );
    assert!(resolution.created_module.is_none());
}

#[test]
fn failed_module_load_reports_error_without_unload() {
    let Ok(dir) = std::env::var("STUDIO_CLEANMIC_FAKE_PACTL") else {
        return;
    };
    let log = format!("{}/calls.log", dir);
    let _ = std::fs::remove_file(&log);

    let resolution = resolve_sink_or_create_cleanmic(None);
    let _ = expect_alsa(&resolution);
    let warning = resolution.warning.as_deref().expect("reason must be kept");
    println!("load failure warning: {}", warning);
    assert!(
        warning.contains("Module initialization failed"),
        "warning must carry the server error: {}",
        warning
    );
    assert!(resolution.created_module.is_none());

    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(calls.contains("load-module"), "must try to load: {}", calls);
    assert!(
        !calls.contains("unload-module"),
        "failed load must not unload anything: {}",
        calls
    );
}
