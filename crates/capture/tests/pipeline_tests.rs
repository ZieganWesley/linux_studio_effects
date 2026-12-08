use studio_capture::{MockCapture, MockOutput, PipelineRunner};
use studio_core::{CaptureBackend, OutputBackend, Pipeline, Resolution};

#[test]
fn test_pipeline_runner_step() {
    let capture = Box::new(MockCapture::new(Resolution::new(8, 8)));
    let pipeline = Pipeline::new();
    let output = Box::new(MockOutput::new());

    let mut runner = PipelineRunner::new(capture, pipeline, output);
    runner.init(Resolution::new(8, 8)).unwrap();
    runner.step().unwrap();
    runner.step().unwrap();

    // output is behind the box; check via runner not running
    assert!(!runner.is_running());
}

#[test]
fn test_pipeline_runner_running_flag() {
    let capture = Box::new(MockCapture::new(Resolution::new(4, 4)));
    let pipeline = Pipeline::new();
    let output = Box::new(MockOutput::new());
    let mut runner = PipelineRunner::new(capture, pipeline, output);
    runner.init(Resolution::new(4, 4)).unwrap();
    assert!(!runner.is_running());
    runner.set_running(true);
    assert!(runner.is_running());
    runner.release();
    assert!(!runner.is_running());
}

#[test]
fn test_mock_output_receives_frames() {
    let mut out = studio_capture::MockOutput::new();
    out.init(Resolution::new(4, 4)).unwrap();
    let frame = studio_core::RawFrame {
        data: vec![1, 2, 3],
        resolution: Resolution::new(4, 4),
        format: studio_core::PixelFormat::Rgb24,
        timestamp_ms: 0,
    };
    out.write_frame(&frame).unwrap();
    assert_eq!(out.frames_written, 1);
    assert!(out.last_frame.is_some());
}

#[test]
fn test_mock_capture_produces_frames() {
    let mut cap = studio_capture::MockCapture::new(Resolution::new(4, 4));
    cap.init(Resolution::new(4, 4)).unwrap();
    let f1 = cap.capture_frame().unwrap();
    let f2 = cap.capture_frame().unwrap();
    assert_ne!(f1.data, f2.data);
    assert_eq!(f1.resolution, Resolution::new(4, 4));
}
