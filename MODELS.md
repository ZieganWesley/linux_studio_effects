# AI Models & Runtime Backends

Effect crates run a deterministic CPU fallback by default and switch to neural inference when a compatible model file is present in the model directory (`$XDG_DATA_HOME/studio-effects/models` or `STUDIO_MODEL_DIR`) and the `onnx` feature is enabled (enabled by default in `studio-ui`).

## Model Selection & Validation

`studio-ui` includes a curated model catalog (`crates/ui/src/models.rs`) covering CPU, GPU, NPU, and Coral EdgeTPU targets. Downloaded models are validated before activation (minimum 1 KiB size, non-HTML/XML/JSON payload check, and `TFL3` header verification for `.tflite` models) and written atomically via `.part` staging.

Default model filenames resolved by `RealStudioBackend` when no catalog override is active:

| Crate | Default Filename | Input Tensor | Output Contract |
|---|---|---|---|
| `studio-segmentation` | `segmentation.onnx` | `[1, 3, H, W]` f32 RGB in `[0, 1]` | Mask (`H * W`, `[1, H, W]`, or `[1, 1, H, W]`) |
| `studio-framing` | `framing.onnx` | `[1, 3, H, W]` f32 RGB in `[0, 1]` | Flat f32 boxes (`x1, y1, x2, y2` stride 4) |
| `studio-eyecontact` | `eyecontact.onnx` | `[1, 3, H, W]` f32 RGB in `[0, 1]` | At least 4 f32 eye coordinates (`lx, ly, rx, ry`) |
| `studio-upscaler` | `upscaler.onnx` | `[1, 3, H, W]` f32 RGB in `[0, 1]` | `[1, 3, H*scale, W*scale]` f32 in `[0, 1]` |
| `studio-captions` | `captions.onnx` | `[1, N]` f32 PCM at 16 kHz | String tensor tokens |

## ONNX Runtime (`libonnxruntime`)

All ONNX-enabled crates use `ort` `2.0.0-rc.15` with `load-dynamic`. At runtime:

- Set `ORT_DYLIB_PATH` to the full path of `libonnxruntime.so`, or
- Install `libonnxruntime.so` in a standard linker path (`/usr/lib`, `/usr/local/lib`).

If `libonnxruntime.so` or a model file is absent, `init()` falls back to the CPU/GPU implementation cleanly without failing the pipeline.

## Hardware Accelerators

- **GPU (`wgpu` / Vulkan):** Used by `studio-upscaler` (`gpu` feature) with a cached `ComputePipeline` and reusable GPU buffers.
- **NPU (`/dev/accel`):** Probed via `/dev/accel*` and `/sys/class/accel` (Intel `ivpu`, AMD `amdxdna`, ARM Ethos).
- **EdgeTPU (Coral):** Probed via `/dev/apex_*`, USB IDs `1a6e`/`18d1`, `libedgetpu.so.1`, and `libtensorflowlite_c.so`.