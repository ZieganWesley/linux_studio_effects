//! Live microphone path test against a running sound server.
//!
//! Gated by `STUDIO_MIC_LIVE=1`. It needs:
//! - a real PulseAudio/PipeWire server with a non-silent default source,
//! - `pactl` and `parec` on PATH,
//! - ALSA capture configured to reach that server (the "pulse" plugin).
//!
//! It starts the real worker, lets it capture -> denoise -> CleanMic, then
//! proves the result from system state: a sink-input on the CleanMic node and
//! recorded signal from `CleanMic.monitor` that is louder than the silence
//! recorded after stop.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

use studio_audio::{AudioParams, AudioWorker};
use studio_core::AudioDenoiseConfig;

fn pactl(args: &[&str]) -> String {
    let out = Command::new("pactl")
        .args(args)
        .output()
        .expect("pactl must run");
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn cleanmic_sink_index() -> String {
    pactl(&["list", "short", "sinks"])
        .lines()
        .find(|line| line.split('\t').nth(1).map(|n| n.trim()) == Some("CleanMic"))
        .and_then(|line| line.split('\t').next().map(|s| s.trim().to_string()))
        .expect("CleanMic must be listed by pactl")
}

fn sink_inputs_on(sink_index: &str) -> usize {
    pactl(&["list", "short", "sink-inputs"])
        .lines()
        .filter(|line| line.split('\t').nth(1).map(|s| s.trim()) == Some(sink_index))
        .count()
}

/// Root-mean-square of 16-bit samples from a short `parec` recording.
fn recorded_rms(seconds: &str) -> f64 {
    let mut child = Command::new("parec")
        .args([
            "--raw",
            "--device=CleanMic.monitor",
            "--format=s16le",
            "--rate=48000",
            "--channels=1",
            "--latency-msec=20",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("parec must start");

    let mut stdout = child.stdout.take().expect("parec stdout");
    let mut samples = Vec::new();
    let mut buf = [0u8; 65536];
    let deadline = std::time::Instant::now()
        + Duration::from_secs_f64(seconds.parse::<f64>().expect("valid seconds"));
    while std::time::Instant::now() < deadline {
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => samples.extend_from_slice(&buf[..n]),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();

    if samples.len() < 2 {
        return 0.0;
    }
    let values: Vec<f64> = samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| i16::from_le_bytes(*c) as f64 / 32768.0)
        .collect();
    (values.iter().map(|v| v * v).sum::<f64>() / values.len() as f64).sqrt()
}

#[test]
fn live_microphone_feeds_cleanmic() {
    if std::env::var("STUDIO_MIC_LIVE").ok().as_deref() != Some("1") {
        return;
    }

    let config = AudioDenoiseConfig {
        enabled: true,
        vad_threshold: 0.0,
        echo_cancel: false,
        level: 1.0,
        echo_cancel_delay: 1,
    };

    let mut worker = AudioWorker::start(None, None, config, AudioParams::default())
        .expect("the real capture -> denoise -> CleanMic path must start");
    println!(
        "worker source {:?} -> sink {:?}",
        worker.source_id, worker.sink_id
    );
    assert_eq!(worker.sink_id, "CleanMic");

    // Let real audio flow through the worker.
    std::thread::sleep(Duration::from_millis(1200));

    let status = worker.status();
    println!(
        "status: running={} frames={} blocks={} peak={:.4} error={:?}",
        status.running, status.frames, status.blocks, status.peak, status.last_error
    );
    assert!(
        status.running,
        "worker must be running: {:?}",
        status.last_error
    );
    assert!(status.frames > 0, "capture must produce frames");
    assert!(
        status.peak > 0.01,
        "denoised signal must not be silence: peak {}",
        status.peak
    );

    let index = cleanmic_sink_index();
    let inputs = pactl(&["list", "short", "sink-inputs"]);
    println!("CleanMic index {} sink-inputs:\n{}", index, inputs);
    assert!(
        sink_inputs_on(&index) > 0,
        "the worker stream must be attached to the CleanMic sink {}",
        index
    );

    let loud = recorded_rms("0.6");
    println!("CleanMic.monitor rms while running: {:.5}", loud);

    worker.stop();
    std::thread::sleep(Duration::from_millis(400));
    let silent = recorded_rms("0.4");
    println!("CleanMic.monitor rms after stop: {:.5}", silent);

    assert!(loud > 0.01, "CleanMic must carry real signal, rms {}", loud);
    assert!(
        loud > silent * 4.0 + 0.005,
        "signal ({:.5}) must stand well above the silent capture ({:.5})",
        loud,
        silent
    );
}
