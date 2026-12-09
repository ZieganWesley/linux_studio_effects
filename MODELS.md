# Required ONNX Model Files

The studio effect crates load an ONNX model only when `model_path` is set
in their config (`UpscalerConfig`, `OcrConfig`, etc.) and the `onnx`
feature is enabled. Without a model, each crate runs its deterministic CPU
fallback, so the app works without any model files.

Set `model_dir` in `AppConfig` (or each crate's `model_path`) to a
directory containing the files below. Inputs are RGB24 frames converted to
NCHW `f32` in `[0, 1]`.

## studio-segmentation

- File: `segmentation.onnx`
- Input: `[1, 3, H, W]` f32 (RGB, normalized).
- Output: mask tensor, total elements `H * W` (or `[1, H, W]` / `[1, 1, H, W]`);
  verified by `verify_mask_shape`.
- Used in: `SegmentationBackend::process` -> `try_ort_mask`.

## studio-framing

- File: `framing.onnx`
- Input: `[1, 3, H, W]` f32.
- Output: flat f32, stride 4 (x1, y1, x2, y2) per face; normalized or pixel
  coords both accepted.
- Used in: `FramingBackend::process` -> `try_ort_faces`.

## studio-eyecontact

- File: `eyecontact.onnx`
- Input: `[1, 3, H, W]` f32.
- Output: at least 4 f32 (left eye x/y, right eye x/y); normalized or pixel.
- Used in: `EyeContactBackend::process` -> `try_ort_eyes`.

## studio-upscaler

- File: `upscaler.onnx` (ESRGAN-tiny / FSRCNN style).
- Input: `[1, 3, H, W]` f32.
- Output: `[1, 3, H*scale, W*scale]` f32 in `[0, 1]`, where `scale` is
  `UpscalerConfig::scale_factor`.
- Used in: `UpscalerBackend::upscale` -> `try_ort_upscale`; falls back to
  bilinear, then GPU if available.

## studio-captions

- File: `captions.onnx` (Whisper-style encoder/decoder is not supported;
  a single model that takes a 1-D PCM f32 vector and returns string tokens).
- Input: `[1, N]` f32 PCM at 16 kHz.
- Output: string tensor tokens joined with spaces.
- Used in: `CaptionBackend::transcribe` -> `try_ort_transcribe`.

## studio-ocr

- File: `ocr.onnx`.
- Input: `[1, 3, H, W]` f32 (cropped region).
- Output: string tensor tokens joined with spaces.
- Used in: `OcrBackend::extract_text` -> `try_ort_extract_text`.

## ONNX Runtime (libonnxruntime)

The `onnx` feature uses ONNX Runtime via `load-dynamic`. The shared library
must be available at runtime:

- Set `ORT_DYLIB_PATH` to the path of `libonnxruntime.so`, or
- Install it in a standard location (`/usr/lib`, `/usr/local/lib`) so the
dynamic loader finds it.

Without the library, `init()` returns an error and every effect falls back
to its CPU implementation; the onnx-gated tests skip gracefully.

## Notes

- No model files ship with the application. The CPU fallback (placeholder
  transforms, bilinear upscale, software denoise) keeps every effect usable.
- Models must be ONNX opset compatible with ONNX Runtime 2.0.0-rc.15.
- The `onnx` feature must be enabled at build time (`--features onnx`).