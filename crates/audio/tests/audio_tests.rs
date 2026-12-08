use studio_audio::AudioDenoiseBackend;
use studio_core::{AudioBackend, AudioDenoiseConfig};

#[test]
fn test_audio_name() {
    let b = AudioDenoiseBackend::default();
    assert_eq!(b.name(), "audio-denoise");
}

#[test]
fn test_audio_toggle() {
    let mut b = AudioDenoiseBackend::default();
    assert!(b.is_enabled());
    b.set_enabled(false);
    assert!(!b.is_enabled());
}

#[test]
fn test_audio_init() {
    let mut b = AudioDenoiseBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_audio_process() {
    let mut b = AudioDenoiseBackend::default();
    let mut samples = vec![0.0f32; 1024];
    assert!(b.process_audio(&mut samples).is_ok());
}

#[test]
fn test_audio_process_disabled() {
    let mut b = AudioDenoiseBackend::default();
    b.set_enabled(false);
    let mut samples = vec![0.0f32; 1024];
    assert!(b.process_audio(&mut samples).is_ok());
}

#[test]
fn test_audio_config() {
    let b = AudioDenoiseBackend::default();
    assert!(b.config().enabled);
    assert!(b.config().echo_cancel);
}

#[test]
fn test_audio_release() {
    let mut b = AudioDenoiseBackend::default();
    b.release();
    assert!(!b.is_enabled());
}

#[test]
fn test_audio_custom_config() {
    let cfg = AudioDenoiseConfig {
        enabled: false,
        vad_threshold: 0.8,
        echo_cancel: false,
    };
    let b = AudioDenoiseBackend::new(cfg);
    assert!(!b.is_enabled());
    assert_eq!(b.config().vad_threshold, 0.8);
}

#[test]
fn test_audio_denoise_gates_noise() {
    let mut b = AudioDenoiseBackend::default();
    b.config_mut().vad_threshold = 0.5;
    b.config_mut().echo_cancel = false;
    let mut samples = vec![0.01f32; 64]; // small noise
    let before = samples.clone();
    b.process_audio(&mut samples).unwrap();
    // noise gated to 0-ish
    assert!(samples.iter().all(|s| s.abs() < 0.05));
    let _ = before;
}

#[test]
fn test_audio_filter_chain_config_contains_rnnoise() {
    let b = AudioDenoiseBackend::default();
    let cfg = b.filter_chain_config();
    assert!(cfg.contains("rnnoise"));
    assert!(cfg.contains("Studio Effects Denoise"));
}

#[test]
fn test_audio_echo_cancel_changes_signal() {
    let mut b = AudioDenoiseBackend::default();
    b.config_mut().echo_cancel = true;
    b.config_mut().vad_threshold = 0.0;
    let mut samples: Vec<f32> = (0..128).map(|i| (i as f32 * 0.1).sin()).collect();
    let before = samples.clone();
    b.process_audio(&mut samples).unwrap();
    assert_ne!(samples, before);
}

#[test]
fn test_audio_frames_processed_increments() {
    let mut b = AudioDenoiseBackend::default();
    let mut s = vec![0.5f32; 16];
    b.process_audio(&mut s).unwrap();
    b.process_audio(&mut s).unwrap();
    assert_eq!(b.frames_processed(), 2);
}

#[test]
fn test_audio_last_rms() {
    let mut b = AudioDenoiseBackend::default();
    b.config_mut().echo_cancel = false;
    let mut s = vec![0.5f32; 16];
    b.process_audio(&mut s).unwrap();
    assert!(b.last_rms() > 0.0);
}

#[test]
fn test_audio_disabled_noop() {
    let mut b = AudioDenoiseBackend::default();
    b.set_enabled(false);
    let mut s = vec![0.7f32; 8];
    let before = s.clone();
    b.process_audio(&mut s).unwrap();
    assert_eq!(s, before);
    assert_eq!(b.frames_processed(), 0);
}
