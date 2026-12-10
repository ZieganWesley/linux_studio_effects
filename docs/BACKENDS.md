# Backend Traits & Crates

## Core Traits (`crates/core/src/pipeline.rs`)

- `EffectBackend` — `name()`, `init()`, `process(&mut RawFrame)`, `is_enabled()`, `set_enabled()`, `set_level()`
- `CaptureBackend` — `name()`, `init(Resolution)`, `capture_frame()`, `release()`
- `OutputBackend` — `name()`, `init(Resolution)`, `write_frame()`, `release()`
- `AudioBackend` — `name()`, `init()`, `process_audio(&mut [f32])`, `release()`, `is_enabled()`, `set_enabled()`, `set_level()`, `set_vad_threshold()`, `set_echo_cancel()`, `set_echo_cancel_delay()`

## Crate Mapping

| Crate | Trait(s) | Key Types |
|---|---|---|
| `studio-capture` | `CaptureBackend`, `OutputBackend` | `V4l2Capture`, `PipeWireCapture`, `V4l2LoopbackOutput`, `MockCapture`, `MockOutput`, `PipelineRunner` |
| `studio-segmentation` | `EffectBackend` | `SegmentationBackend` |
| `studio-framing` | `EffectBackend` | `FramingBackend` |
| `studio-eyecontact` | `EffectBackend` | `EyeContactBackend` |
| `studio-upscaler` | `EffectBackend` | `UpscalerBackend`, `GpuAccelerator` |
| `studio-audio` | `AudioBackend`, `PcmSource`, `PcmSink` | `AudioDenoiseBackend`, `AlsaSource`, `AlsaSink`, `PulseSink`, `AudioEngine`, `AudioWorker` |
| `studio-captions` | `EffectBackend` | `CaptionsBackend` |
| `studio-ui` | `StudioBackend` | `RealStudioBackend`, `MockBackend`, `StudioState` |

## Adding a New Backend

1. Create a crate under `crates/<name>/` and add it to workspace `members` and `[workspace.dependencies]` in `Cargo.toml`.
2. Implement the relevant trait from `studio-core`.
3. Add unit/integration tests under `crates/<name>/tests/`.
4. Wire configuration and controls into `crates/ui/src/real_backend.rs`, `crates/ui/src/state.rs`, and `crates/ui/src/views/`.
