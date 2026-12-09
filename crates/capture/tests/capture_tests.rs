use studio_capture::{create_capture, PipeWireCapture, V4l2Capture};
use studio_core::{CaptureBackend, OutputBackend, Resolution};

#[test]
fn test_pipewire_capture_name() {
    let c = PipeWireCapture::new();
    assert_eq!(c.name(), "pipewire-portal");
}

#[test]
fn test_v4l2_capture_name() {
    let c = V4l2Capture::new("/dev/video0");
    assert_eq!(c.name(), "v4l2");
}

#[test]
fn test_pipewire_capture_init() {
    let mut c = PipeWireCapture::new();
    assert!(c.init(Resolution::new(1280, 720)).is_ok());
}

#[test]
fn test_v4l2_capture_init() {
    let mut c = V4l2Capture::new("/dev/video0");
    assert!(c.init(Resolution::new(1280, 720)).is_ok());
}

#[test]
fn test_pipewire_capture_frame() {
    let mut c = PipeWireCapture::new();
    c.init(Resolution::new(64, 64)).unwrap();
    let frame = c.capture_frame().unwrap();
    assert_eq!(frame.resolution.width, 64);
    assert_eq!(frame.resolution.height, 64);
    assert_eq!(frame.data.len(), 64 * 64 * 3);
}

#[test]
fn test_v4l2_capture_frame() {
    let mut c = V4l2Capture::new("/dev/video0");
    c.init(Resolution::new(32, 32)).unwrap();
    let frame = c.capture_frame().unwrap();
    assert_eq!(frame.data.len(), 32 * 32 * 3);
}

#[test]
fn test_create_capture_portal() {
    let c = create_capture(true);
    assert_eq!(c.name(), "pipewire-portal");
}

#[test]
fn test_create_capture_v4l2() {
    let c = create_capture(false);
    assert_eq!(c.name(), "v4l2");
}

#[test]
fn test_capture_release() {
    let mut c = PipeWireCapture::new();
    c.init(Resolution::new(64, 64)).unwrap();
    c.release();
    // After release, capture_frame still works with default resolution
    let frame = c.capture_frame().unwrap();
    assert!(!frame.data.is_empty());
}

#[test]
fn test_capture_graceful_fallback() {
    let mut c = PipeWireCapture::new();
    c.init(Resolution::new(16, 16)).unwrap();
    // Should succeed whether or not a real device exists.
    let frame = c.capture_frame().unwrap();
    assert_eq!(frame.data.len(), 16 * 16 * 3);
    let mut o = studio_capture::V4l2LoopbackOutput::default();
    o.init(Resolution::new(16, 16)).unwrap();
    assert!(o.write_frame(&frame).is_ok());
}

#[test]
fn test_available_devices_nonempty() {
    use studio_capture::available_capture_devices;
    let devs = available_capture_devices();
    assert!(!devs.is_empty());
}

#[test]
fn test_nv12_to_rgb_conversion() {
    use studio_capture::nv12_to_rgb;
    // 2x2 NV12: Y plane all 255 (white), UV plane (128,128) neutral.
    let stride = 2usize;
    let mut nv12 = vec![255u8; stride * 2]; // Y plane: 2 rows * 2
    nv12.extend_from_slice(&[128u8, 128u8, 128u8, 128u8]); // UV plane
    let rgb = nv12_to_rgb(&nv12, 2, 2, stride);
    assert_eq!(rgb.len(), 2 * 2 * 3);
    // All pixels should be ~white.
    for v in rgb.iter() {
        assert!(*v > 200, "expected white-ish, got {}", v);
    }
}

#[test]
fn test_nv21_to_rgb_conversion() {
    use studio_capture::nv21_to_rgb;
    // 2x2 NV21: Y plane all 255, UV plane V/U neutral (128,128).
    let stride = 2usize;
    let mut nv21 = vec![255u8; stride * 2];
    nv21.extend_from_slice(&[128u8, 128u8, 128u8, 128u8]);
    let rgb = nv21_to_rgb(&nv21, 2, 2, stride);
    assert_eq!(rgb.len(), 2 * 2 * 3);
    for v in rgb.iter() {
        assert!(*v > 200, "expected white-ish, got {}", v);
    }
}

#[test]
fn test_i420_to_rgb_conversion() {
    use studio_capture::i420_to_rgb;
    let width = 2usize;
    let height = 2usize;
    let stride = width;
    let mut buf = vec![255u8; stride * height];
    buf.extend_from_slice(&vec![128u8; (stride / 2) * (height / 2)]);
    buf.extend_from_slice(&vec![128u8; (stride / 2) * (height / 2)]);
    let rgb = i420_to_rgb(&buf, width, height, stride);
    assert_eq!(rgb.len(), width * height * 3);
    for v in rgb.iter() {
        assert!(*v > 200, "expected white-ish, got {}", v);
    }
}

#[test]
fn test_yuy2_to_rgb_conversion() {
    use studio_capture::yuy2_to_rgb;
    // YUY2: Y=255, U=128, V=128 for all.
    let width = 2usize;
    let height = 2usize;
    let stride = width * 2;
    let mut buf = Vec::new();
    for _ in 0..(width * height / 2) {
        buf.extend_from_slice(&[255u8, 128u8, 255u8, 128u8]);
    }
    let rgb = yuy2_to_rgb(&buf, width, height, stride);
    assert_eq!(rgb.len(), width * height * 3);
    for v in rgb.iter() {
        assert!(*v > 200, "expected white-ish, got {}", v);
    }
}

#[test]
fn test_convert_frame_fallback() {
    use studio_capture::{convert_frame_to_rgb, SPA_VIDEO_FORMAT_UNKNOWN};
    let buf = vec![10u8, 20u8, 30u8, 40u8, 50u8, 60u8];
    let out = convert_frame_to_rgb(&buf, 2, 1, 6, SPA_VIDEO_FORMAT_UNKNOWN);
    // Unknown format falls back to RGB destride: first pixel preserved.
    assert_eq!(out[0], 10);
    assert_eq!(out[1], 20);
    assert_eq!(out[2], 30);
}

#[test]
fn test_v4l2_capture_fallback_synthetic() {
    let mut c = studio_capture::V4l2Capture::new("/dev/nonexistent-video-device");
    c.init(Resolution::new(8, 8)).unwrap();
    let frame = c.capture_frame().unwrap();
    assert_eq!(frame.data.len(), 8 * 8 * 3);
    // synthetic fallback fills non-zero pattern
    assert!(frame.data.iter().any(|&b| b != 0));
}

#[test]
fn test_synthetic_e2e_pipeline() {
    use std::time::Instant;
    use studio_core::{Pipeline, PipelineStage, Resolution};
    use studio_segmentation::SegmentationBackend;

    let res = Resolution::new(16, 16);
    let mut capture = studio_capture::MockCapture::new(res);
    capture.init(res).unwrap();
    let mut output = studio_capture::MockOutput::new();
    output.init(res).unwrap();

    let mut pipeline = Pipeline::new();
    pipeline.add_stage(PipelineStage::new(Box::new(SegmentationBackend::default())));

    let t0 = Instant::now();
    let mut frame = capture.capture_frame().unwrap();
    pipeline.process_frame(&mut frame).unwrap();
    output.write_frame(&frame).unwrap();
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let out = output.last_frame.unwrap();
    assert_eq!(out.resolution, res);
    assert_eq!(out.data.len(), res.pixels() as usize * 3);
    assert!(out.data.iter().any(|&b| b != 0));
    assert!(
        elapsed_ms < 33.0,
        "latency {} ms exceeds budget",
        elapsed_ms
    );
    assert_eq!(output.frames_written, 1);
}

#[test]
fn test_v4l2_loopback_output_fallback() {
    let mut out = studio_capture::V4l2LoopbackOutput::new("/dev/nonexistent-loopback");
    out.init(Resolution::new(4, 4)).unwrap();
    let frame = studio_core::RawFrame {
        data: vec![1, 2, 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    assert!(out.write_frame(&frame).is_ok());
    out.release();
}

#[test]
fn test_v4l2_yuyv_to_rgb_conversion() {
    // YUYV: Y0 U Y1 V
    let src = [100u8, 150u8, 200u8, 100u8];
    let rgb = studio_capture::v4l2_yuyv_to_rgb(&src, 2, 1);
    assert_eq!(rgb.len(), 6);
    // Exact expected RGB values from the YUYV->RGB conversion.
    assert_eq!(rgb, vec![61u8, 112, 138, 161, 212, 238]);
}

#[test]
fn test_v4l2_apply_offset() {
    let buf = [0u8, 1, 2, 3, 4, 5];
    let sliced = studio_capture::v4l2_apply_offset(&buf, 2, 3);
    assert_eq!(sliced, &[2, 3, 4]);
    let empty = studio_capture::v4l2_apply_offset(&buf, 10, 2);
    assert!(empty.is_empty());
}
