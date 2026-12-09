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

// ---- without-effects vs with-effects frame diff ----------------------------

use studio_core::{EffectBackend, PipelineStage, RawFrame, StudioError};

/// Test effect: adds a fixed value to every channel.
struct Brighten(u8);

impl EffectBackend for Brighten {
    fn name(&self) -> &str {
        "brighten"
    }
    fn init(&mut self) -> Result<(), StudioError> {
        Ok(())
    }
    fn process(&mut self, frame: &mut RawFrame) -> Result<(), StudioError> {
        for byte in &mut frame.data {
            *byte = byte.wrapping_add(self.0);
        }
        Ok(())
    }
    fn is_enabled(&self) -> bool {
        true
    }
    fn set_enabled(&mut self, _enabled: bool) {}
    fn set_level(&mut self, _level: f32) {}
}

#[test]
fn frame_diff_compares_one_capture_before_and_after_effects() {
    let mut pipeline = Pipeline::new();
    pipeline.add_stage(PipelineStage::new(Box::new(Brighten(10))));
    let mut runner = PipelineRunner::new(
        Box::new(MockCapture::new(Resolution::new(4, 4))),
        pipeline,
        Box::new(MockOutput::new()),
    );
    runner.init(Resolution::new(4, 4)).unwrap();
    runner.step().unwrap();

    let without = runner.last_input_frame().unwrap();
    let with = runner.last_output_frame().unwrap();
    assert_eq!(without.resolution, with.resolution);
    assert_eq!(without.data.len(), with.data.len());
    // The with-effects frame is the same capture, changed only by the stage.
    assert!(without
        .data
        .iter()
        .zip(&with.data)
        .all(|(a, b)| b.wrapping_sub(*a) == 10));

    let diff = studio_core::mean_frame_diff(without, with).unwrap();
    assert!((diff - 10.0 / 255.0).abs() < 1e-6, "diff = {diff}");
}

#[test]
fn passthrough_pipeline_has_zero_frame_diff() {
    let mut runner = PipelineRunner::new(
        Box::new(MockCapture::new(Resolution::new(4, 4))),
        Pipeline::new(),
        Box::new(MockOutput::new()),
    );
    runner.init(Resolution::new(4, 4)).unwrap();
    runner.step().unwrap();
    runner.step().unwrap();

    let without = runner.last_input_frame().unwrap();
    let with = runner.last_output_frame().unwrap();
    assert_eq!(without.data, with.data);
    assert_eq!(studio_core::mean_frame_diff(without, with), Some(0.0));
}
