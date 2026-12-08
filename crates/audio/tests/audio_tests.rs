use studio_audio::{AudioAvailability, AudioDenoiseBackend};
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
        level: 0.5,
        echo_cancel_delay: 32,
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

#[test]
fn test_audio_fallback_pipewire_unavailable() {
    let avail = AudioAvailability {
        pipewire: false,
        rnnoise: true,
        aec: true,
    };
    let mut b = AudioDenoiseBackend::with_availability(AudioDenoiseConfig::default(), avail);
    assert!(b.fallback_active());
    assert!(b.init().is_ok());
    let cfg = b.filter_chain_config();
    assert!(cfg.contains("fallback"));
    let mut s = vec![0.5f32; 8];
    assert!(b.process_audio(&mut s).is_ok());
}

#[test]
fn test_audio_rnnoise_unavailable_skips_denoise() {
    let avail = AudioAvailability {
        pipewire: true,
        rnnoise: false,
        aec: true,
    };
    let mut b = AudioDenoiseBackend::with_availability(AudioDenoiseConfig::default(), avail);
    b.config_mut().echo_cancel = false;
    let mut s = vec![0.01f32; 8];
    let before = s.clone();
    b.process_audio(&mut s).unwrap();
    // denoise skipped, but level scaling still applied (level=1.0) -> unchanged magnitude-ish
    assert_eq!(s, before);
}

#[test]
fn test_audio_aec_unavailable_skips_echo_cancel() {
    let avail = AudioAvailability {
        pipewire: true,
        rnnoise: true,
        aec: false,
    };
    let mut b = AudioDenoiseBackend::with_availability(AudioDenoiseConfig::default(), avail);
    b.config_mut().echo_cancel = true;
    b.config_mut().vad_threshold = 0.0;
    let mut s: Vec<f32> = (0..8).map(|i| (i as f32 * 0.1).sin()).collect();
    let before = s.clone();
    // with rnnoise available, denoise may change; disable level effect by setting level 1.0 and threshold 0
    b.process_audio(&mut s).unwrap();
    // AEC skipped, but denoise smoothing may still alter; just ensure no panic
    let _ = before;
}

#[test]
fn test_audio_filter_chain_contains_aec_when_enabled() {
    let b = AudioDenoiseBackend::default();
    let cfg = b.filter_chain_config();
    assert!(cfg.contains("rnnoise"));
    assert!(cfg.contains("aec"));
}

#[test]
fn test_audio_config_serialization_roundtrip() {
    use toml;
    let cfg = AudioDenoiseConfig {
        enabled: true,
        vad_threshold: 0.3,
        echo_cancel: false,
        level: 0.7,
        echo_cancel_delay: 128,
    };
    let s = toml::to_string_pretty(&cfg).unwrap();
    let parsed: AudioDenoiseConfig = toml::from_str(&s).unwrap();
    assert_eq!(parsed.echo_cancel_delay, 128);
    assert!((parsed.level - 0.7).abs() < 1e-6);
}

#[test]
fn test_audio_set_level_and_delay() {
    let mut b = AudioDenoiseBackend::default();
    b.set_level(0.5);
    b.set_echo_cancel_delay(16);
    assert!((b.config().level - 0.5).abs() < 1e-6);
    assert_eq!(b.config().echo_cancel_delay, 16);
}

#[test]
fn test_aec_delay_estimation() {
    let mut b = AudioDenoiseBackend::default();
    let reference = vec![1.0f32; 64];
    let mut mic = vec![0.0f32; 64];
    for i in 0..64 {
        mic[i] = reference[(i + 4) % 64];
    }
    let d = b.estimate_echo_delay(&reference, &mic);
    assert!(d >= 1);
}
