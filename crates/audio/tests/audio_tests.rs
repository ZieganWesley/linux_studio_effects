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
