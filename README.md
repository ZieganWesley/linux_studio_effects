# Studio Effects

A Rust-native, Wayland-first virtual camera & audio effects application for Linux.
Offloads AI inference to the NPU (Intel Core Ultra / AMD Ryzen AI) with CPU/iGPU
fallback, exposing a virtual camera ("StudioCam") and a denoised virtual
microphone ("CleanMic") usable by Zoom, Google Meet, Teams, OBS, and any
V4L2/PipeWire-compatible app.

## Features

- **Portrait Blur / Background Replace** — segmentation-based (RVM/BiRefNet)
- **Auto-Framing + Tracking** — smooth crop & zoom to keep subject centered
- **Eye Contact Correction** — natural / gaze-lock modes
- **Live Camera Upscaler** — restore sharpness after digital zoom (ESRGAN-tiny)
- **Mic Denoise** — PipeWire filter-chain (RNNoise) + echo cancellation
- **Auto Captions** — NPU-accelerated Whisper (floating overlay)
- **OCR Hotkey** — region select → text extraction → clipboard

## Architecture

Cargo workspace with a shared `studio-core` crate defining backend traits
(`EffectBackend`, `CaptureBackend`, `OutputBackend`, `AudioBackend`) and one crate
per functionality:

| Crate | Trait | Purpose |
|---|---|---|
| `studio-core` | — | Types, config, traits, pipeline |
| `studio-capture` | `CaptureBackend` | PipeWire portal + v4l2 capture |
| `studio-segmentation` | `EffectBackend` | Portrait blur / bg replace |
| `studio-framing` | `EffectBackend` | Auto-frame + tracking |
| `studio-eyecontact` | `EffectBackend` | Eye contact correction |
| `studio-upscaler` | `EffectBackend` | Live camera upscaler |
| `studio-audio` | `AudioBackend` | Mic denoise (PipeWire) |
| `studio-captions` | `EffectBackend` | Auto captions overlay |
| `studio-ocr` | `EffectBackend` | OCR hotkey |
| `studio-ui` | — | egui minimal UI (binary `studio-effects`) |

## Build & Test (memory-capped)

All build/test commands must run under `ulimit -v 2343750`:

```sh
ulimit -v 2343750 && cargo build --workspace
ulimit -v 2343750 && cargo test --workspace
ulimit -v 2343750 && cargo clippy --workspace --all-targets -- -D warnings
ulimit -v 2343750 && cargo fmt --check
```

Or use the Makefile:

```sh
make build
make test
make check
```

## Requirements

- Linux 6.10+ (Intel ivpu 6.8+, AMD amdxdna 6.10+)
- Wayland compositor with xdg-desktop-portal
- PipeWire + WirePlumber
- Note: real PipeWire registry enumeration/stream capture is not implemented; the capture backend remains a graceful fallback because no PipeWire daemon/libraries are available for end-to-end verification in this environment.
- v4l2loopback (virtual camera)
- Rust toolchain (stable)

## Documentation

See the `docs/` folder for architecture, phases, and backend details.

## License

MIT
