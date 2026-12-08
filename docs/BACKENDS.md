# Backend Traits & Crates

## Core Traits (`studio-core/src/pipeline.rs`)

- `EffectBackend` — `name()`, `init()`, `process(&mut RawFrame)`, `is_enabled()`,
  `set_enabled()`, `set_level()`
- `CaptureBackend` — `name()`, `init(Resolution)`, `capture_frame()`, `release()`
- `OutputBackend` — `name()`, `init(Resolution)`, `write_frame()`, `release()`
- `AudioBackend` — `name()`, `init()`, `process_audio(&mut [f32])`, `release()`,
  `is_enabled()`, `set_enabled()`, `set_level()`, `set_vad_threshold()`,
  `set_echo_cancel()`, `set_echo_cancel_delay()`

## Crate → Trait Mapping

| Crate | Trait | Key Types |
|---|---|---|
| studio-capture | `CaptureBackend`, `OutputBackend` | `PipeWireCapture`, `V4l2Capture`, `V4l2LoopbackOutput`, `MockCapture`, `MockOutput`, `PipelineRunner` (with optional audio/captions/OCR backends) |
| studio-segmentation | `EffectBackend` | `SegmentationBackend` |
| studio-framing | `EffectBackend` | `FramingBackend` |
| studio-eyecontact | `EffectBackend` | `EyeContactBackend` |
| studio-upscaler | `EffectBackend` | `UpscalerBackend` |
| studio-audio | `AudioBackend` | `AudioDenoiseBackend` |
| studio-captions | `EffectBackend` | `CaptionsBackend` |
| studio-ocr | `EffectBackend` | `OcrBackend` |

## Adding a New Backend

1. Create crate under `crates/<name>/`.
2. Add to workspace `members` in root `Cargo.toml`.
3. Add workspace dependency entry.
4. Implement the relevant trait from `studio-core`.
5. Add tests in `crates/<name>/tests/`.
6. Add UI control in `crates/ui/src/main.rs`.
