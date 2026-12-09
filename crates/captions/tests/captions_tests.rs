use studio_captions::CaptionsBackend;
use studio_core::{CaptionConfig, CaptionPosition};

#[test]
fn test_captions_default_disabled() {
    let b = CaptionsBackend::default();
    assert!(!b.is_enabled());
}

#[test]
fn test_captions_toggle() {
    let mut b = CaptionsBackend::default();
    assert!(!b.is_enabled());
    b.set_enabled(true);
    assert!(b.is_enabled());
    b.set_enabled(false);
    assert!(!b.is_enabled());
}

#[test]
fn test_captions_init() {
    let mut b = CaptionsBackend::default();
    assert!(b.init().is_ok());
}

#[test]
fn test_captions_config() {
    let b = CaptionsBackend::default();
    assert_eq!(b.config().language, "en");
    assert_eq!(b.config().overlay_position, CaptionPosition::Bottom);
}

#[test]
fn test_captions_custom_config() {
    let cfg = CaptionConfig {
        enabled: true,
        language: "es".to_string(),
        overlay_position: CaptionPosition::Top,
    };
    let b = CaptionsBackend::new(cfg);
    assert!(b.is_enabled());
    assert_eq!(b.config().language, "es");
}

#[test]
fn test_captions_config_mut() {
    let mut b = CaptionsBackend::default();
    b.config_mut().language = "fr".to_string();
    assert_eq!(b.config().language, "fr");
}

use studio_core::EffectBackend;

#[test]
fn test_transcribe_produces_segment() {
    let mut b = CaptionsBackend::default();
    let samples = vec![0.5f32; 16000]; // 1s of audio
    let seg = b.transcribe(&samples, 0).unwrap();
    assert!(seg.text.starts_with("caption #"));
    assert_eq!(seg.start_ms, 0);
    assert!(seg.end_ms > 0);
    assert_eq!(b.segments().len(), 1);
    assert_eq!(b.current_text(), seg.text);
}

#[test]
fn test_transcribe_silence_returns_none() {
    let mut b = CaptionsBackend::default();
    let samples = vec![0.0f32; 1000];
    assert!(b.transcribe(&samples, 0).is_none());
    assert!(b.segments().is_empty());
}

#[test]
fn test_transcribe_empty_returns_none() {
    let mut b = CaptionsBackend::default();
    assert!(b.transcribe(&[], 0).is_none());
}

#[test]
fn test_overlay_text_bottom() {
    let mut b = CaptionsBackend::default();
    let samples = vec![0.5f32; 1600];
    b.transcribe(&samples, 0);
    let overlay = b.overlay_text();
    assert!(overlay.starts_with("[bottom]"));
}

#[test]
fn test_overlay_text_top() {
    let mut b = CaptionsBackend::default();
    b.set_position(studio_core::CaptionPosition::Top);
    let samples = vec![0.5f32; 1600];
    b.transcribe(&samples, 0);
    let overlay = b.overlay_text();
    assert!(overlay.starts_with("[top]"));
}

#[test]
fn test_overlay_empty_when_no_caption() {
    let b = CaptionsBackend::default();
    assert_eq!(b.overlay_text(), "");
}

#[test]
fn test_clear_segments() {
    let mut b = CaptionsBackend::default();
    let samples = vec![0.5f32; 1600];
    b.transcribe(&samples, 0);
    assert_eq!(b.segments().len(), 1);
    b.clear();
    assert!(b.segments().is_empty());
    assert_eq!(b.current_text(), "");
}

#[test]
fn test_multiple_transcriptions_increment() {
    let mut b = CaptionsBackend::default();
    let samples = vec![0.5f32; 1600];
    let s1 = b.transcribe(&samples, 0).unwrap();
    let s2 = b.transcribe(&samples, 2000).unwrap();
    assert_ne!(s1.text, s2.text);
    assert_eq!(b.segments().len(), 2);
}

#[test]
fn test_effect_backend_name() {
    let b = CaptionsBackend::default();
    assert_eq!(b.name(), "captions");
}

#[test]
fn test_captions_backend_kind_fallback() {
    use studio_core::BackendKind;
    let mut b = studio_captions::CaptionsBackend::default();
    b.set_backend_kind(BackendKind::OnnxNpu);
    assert_eq!(b.init_inference().unwrap(), BackendKind::Placeholder);
}

#[cfg(feature = "onnx")]
#[test]
fn test_captions_try_ort_transcribe_none_without_session() {
    let mut b = CaptionsBackend::default();
    let samples = vec![0.5f32; 1600];
    assert!(b.try_ort_transcribe(&samples, 0).is_none());
    assert!(!b.has_ort_session());
}

#[test]
fn test_verify_caption_shape_accepts_valid() {
    assert!(studio_captions::verify_caption_shape(&[2, 3], 6));
    assert!(studio_captions::verify_caption_shape(&[], 1));
}

#[test]
fn test_verify_caption_shape_rejects_invalid() {
    assert!(!studio_captions::verify_caption_shape(&[2, 3], 5));
    assert!(!studio_captions::verify_caption_shape(&[2, 3], 7));
}

#[cfg(feature = "onnx")]
#[test]
fn test_captions_try_ort_transcribe_loaded_session() {
    use studio_core::BackendKind;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = CaptionsBackend::default();
    b.set_backend_kind(BackendKind::OnnxCpu);
    b.set_model_path(Some(path.to_string()));
    assert_eq!(b.init_inference().unwrap(), BackendKind::OnnxCpu);
    assert!(b.has_ort_session());
    let samples = vec![0.5f32; 4];
    let r = b.try_ort_transcribe(&samples, 0);
    assert!(r.is_some());
}

#[cfg(feature = "onnx")]
#[test]
fn test_captions_init_loads_session() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = CaptionsBackend::default();
    b.set_model_path(Some(path.to_string()));
    b.init();
    assert!(b.has_ort_session());
}

#[cfg(feature = "onnx")]
#[test]
#[ignore = "requires libonnxruntime (set ORT_DYLIB_PATH)"]
fn test_onnx_path_runs() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/model.onnx");
    let mut b = studio_captions::CaptionsBackend::default();
    b.set_model_path(Some(path.to_string()));
    b.init();
    assert!(b.has_ort_session());
    let samples = vec![0.0f32; 16];
    let _ = b.transcribe(&samples, 0);
}
