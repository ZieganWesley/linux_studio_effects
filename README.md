# Studio Effects

A Rust-native, Wayland-first virtual camera and audio effects suite for Linux. Runs real-time video and audio pipelines across CPU, GPU (`wgpu` / Vulkan), NPU (`/dev/accel` via ONNX Runtime), and Coral EdgeTPU, exposing a `v4l2loopback` virtual camera and a denoised PipeWire/PulseAudio virtual microphone (`CleanMic` / `CleanMicSource`) for Zoom, Google Meet, Teams, OBS, and any V4L2/PipeWire-compatible app.

## Features

- **Background Blur & Portrait Mode** — temporal-smoothed ONNX/CPU segmentation (`studio-segmentation`)
- **Auto-Framing + Tracking** — deadband-stabilized face tracking with smooth pan/zoom (`studio-framing`)
- **Eye Contact Correction** — natural gaze correction with temporal landmark smoothing (`studio-eyecontact`)
- **Live Camera Upscaler & Sharpening** — cached `wgpu` compute shader + ONNX/bilinear pipeline (`studio-upscaler`)
- **Video Denoise & IR Fusion** — spatial-temporal smoothing with optional secondary IR camera luminance blending (`studio-ui` / `studio-capture`)
- **Mic Denoise & Echo Cancellation** — envelope-smoothed noise suppression, VAD gating, NLMS AEC, and `CleanMic` virtual mic routing (`studio-audio`)
- **Auto Captions** — Whisper/ONNX speech-to-text captioning (`studio-captions`)
- **Native Wayland UI & System Tray** — `iced` 0.14 (`tiny-skia`), XDG Desktop Portal theme/accent/text-scale sync (`zbus`), `ksni` StatusNotifierItem tray, model catalog & hardware benchmark (`studio-ui`)

## Workspace Crates

| Crate | Role |
|---|---|
| `studio-core` | Shared types (`RawFrame`, `Resolution`), config, error types, and backend traits |
| `studio-capture` | V4L2 (`mmap` + `poll`) & PipeWire (`libpipewire-0.3`) capture, `v4l2loopback` output (RGB24/YUYV), `PipelineRunner` |
| `studio-segmentation` | Portrait blur / background segmentation (`EffectBackend`) |
| `studio-framing` | Face detection & auto-framing crop/zoom (`EffectBackend`) |
| `studio-eyecontact` | Gaze correction (`EffectBackend`) |
| `studio-upscaler` | `wgpu` GPU compute + ONNX/CPU upscaler (`EffectBackend`) |
| `studio-audio` | ALSA capture, PulseAudio/PipeWire `CleanMic` sink/source routing, `AudioEngine`, `AudioWorker` |
| `studio-captions` | Speech-to-text captions (`EffectBackend`) |
| `studio-ui` | Wayland-native Iced 0.14 UI (`studio-effects` binary), `RealStudioBackend`, model manager, diagnostics |

## Build & Test

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

Or using the `Makefile`:

```sh
make build
make test
make check
```

## Runtime Requirements

- Linux kernel with V4L2 (`/dev/video*`) and `v4l2loopback` for virtual camera output
- PipeWire / PulseAudio (`pactl`, `libpipewire-0.3.so.0`, `libpulse-simple.so.0`, `libasound.so.2`)
- Wayland compositor with `xdg-desktop-portal` (optional `StatusNotifierWatcher` for tray)
- Optional: `libonnxruntime.so` (`ORT_DYLIB_PATH`), Vulkan-capable GPU, Intel/AMD NPU (`/dev/accel`), or Coral EdgeTPU (`libedgetpu.so.1` + `libtensorflowlite_c.so`)

## Documentation

- [MODELS.md](MODELS.md) — ONNX/TFLite model catalog, tensor contracts, and `ORT_DYLIB_PATH` setup
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — end-to-end A/V pipeline, hardware ownership, and thread model
- [docs/BACKENDS.md](docs/BACKENDS.md) — `studio-core` traits and backend integration guide
- [crates/ui/README.md](crates/ui/README.md) — `studio-ui` module layout and standalone example

## License

MIT
