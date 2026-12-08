# Architecture

## Overview

Studio Effects is a Rust workspace that processes a webcam feed in real time and
exposes it as a virtual camera, while also creating a denoised virtual
microphone. All AI inference is offloaded to the NPU (Intel/AMD) with
CPU/iGPU fallback.

## Pipeline

```
Camera (PipeWire portal / v4l2)
  → Segmentation (portrait blur / bg replace)
  → Auto-Frame + Tracking (crop + zoom)
  → Eye Contact (gaze warp)
  → Live Upscaler (sharpness restore)
  → Captions (STT overlay)
  → OCR (region → text → clipboard)
  → Virtual Camera (v4l2loopback + PipeWire node)
```

Audio path: Mic → PipeWire filter-chain (RNNoise) + NLMS echo-cancel → CleanMic source.

`PipelineRunner` (studio-capture) wires `CaptureBackend` → `Pipeline` (segmentation,
framing, eye-contact, upscaler) plus optional audio/captions/OCR backends →
`OutputBackend`, syncing effect levels from UI controls each frame.

## Backend Traits (studio-core)

- `EffectBackend` — process a `RawFrame` in place; toggle/level control.
- `CaptureBackend` — capture frames from a device.
- `OutputBackend` — write frames to a virtual camera.
- `AudioBackend` — process audio samples.

## Wayland Capture

Uses `xdg-desktop-portal` ScreenCast/Camera over D-Bus + PipeWire streams.
One code path for GNOME/KDE/wlroots. Restore tokens skip the permission dialog.

## NPU Fallback Chain

Per effect: NPU → iGPU → CPU. Selected at runtime by probing available
ONNX Runtime execution providers (OpenVINO EP for Intel, VitisAI EP for AMD).

## Phase 2 — Capture → Output Path

`PipelineRunner` (in `studio-capture`) wires `CaptureBackend` → `Pipeline` →
`OutputBackend`. Real backends probe `/dev/video*` and gracefully no-op when
absent; `MockCapture`/`MockOutput` enable deterministic tests without devices.
Effect `process()` bodies perform deterministic placeholder transforms
(blur, zoom, gaze-shift, sharpen, audio gate) structured for model swap-in.
