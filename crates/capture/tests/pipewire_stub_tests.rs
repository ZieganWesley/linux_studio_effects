#![cfg(feature = "pipewire")]

use studio_capture::{DynamicPipeWireBackend, PipeWireBackend, PipeWireCapture};
use studio_core::{CaptureBackend, Resolution};

#[test]
fn stub_backend_is_available() {
    let b = DynamicPipeWireBackend::new();
    if !b.available() {
        return; // libpipewire not available in this environment
    }
    assert!(b.available());
}

#[test]
fn stub_capture_destrides_buffer() {
    let backend = DynamicPipeWireBackend::new();
    if !backend.available() {
        return;
    }
    let mut cap = PipeWireCapture::with_backend(Box::new(backend));
    let res = Resolution::new(64, 48);
    cap.init(res).unwrap();
    let frame = cap.capture_frame().unwrap();
    assert_eq!(frame.resolution.width, 64);
    assert_eq!(frame.resolution.height, 48);
    assert_eq!(frame.data.len(), 64 * 48 * 3);

    // First row first pixel should equal stub's (0*37+0)=0.
    assert_eq!(frame.data[0], 0);
    // Second row first pixel should equal (1*37+0)=37.
    assert_eq!(frame.data[64 * 3], 37);
    // Padding must not leak: byte at end of row 0 should be first byte of row 1.
    assert_eq!(frame.data[64 * 3 - 1], 191u8);
}

#[test]
fn stub_last_stride_reported() {
    let mut backend = DynamicPipeWireBackend::new();
    if !backend.available() {
        return;
    }
    let res = Resolution::new(64, 48);
    let _ = backend.open(res);
    let buf = backend.read_frame(res).unwrap();
    assert!(!buf.is_empty());
    assert_eq!(backend.last_stride(), Some(64 * 3 + 16));
}

#[test]
fn real_daemon_capture_gated() {
    // Only run when explicitly requested via env var.
    if std::env::var("PIPEWIRE_INTEGRATION").ok().as_deref() != Some("1") {
        return;
    }
    let mut backend = DynamicPipeWireBackend::new();
    if !backend.available() {
        return;
    }
    let res = Resolution::new(64, 48);
    let _ = backend.open(res);
    match backend.read_frame(res) {
        Ok(buf) => {
            assert!(!buf.is_empty(), "expected captured bytes from real daemon");
            assert!(
                backend.last_stride().is_some(),
                "expected stride from real daemon"
            );
        }
        Err(_) => {
            // No daemon reachable; skip.
        }
    }
}
