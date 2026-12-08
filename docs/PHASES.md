# Implementation Phases

Ordered simple → complex. Each phase is committed after verification
(build + test under ulimit).

## Phase 1 — UI Shell & Settings ✅
egui minimal UI with effect toggles, level sliders, device selector,
settings persistence. Status: **Complete**.

## Phase 2 — Camera Capture + Virtual Camera Output ✅
PipeWire portal capture → v4l2loopback virtual camera. Real `PipelineRunner`
connects capture → effect pipeline → output. Mock source/sink for tests;
real device code path guarded by device availability. Minimal UI now has
Start/Stop controls driving the path with live effect-level sync. Status: **Complete**.

## Phase 3 — Segmentation-Based Portrait Blur ✅
RVM/BiRefNet-style mask (deterministic placeholder) with blur + background
replace modes, soft edges, and mask exposure. Status: **Complete**.

## Phase 4 — Auto-Framing + Tracking ✅
Deterministic face detection (structured for model swap-in) with smoothed
crop/zoom tracking, padding, and state exposure. Status: **Complete**.

## Phase 5 — Eye Contact Correction ✅
Landmark detection (model-swappable) with natural/gaze-lock gaze warp. Status: **Complete**.

## Phase 6 — Live Camera Upscaler ✅
Bilinear upscaling with configurable scale factor + sharpening, model-swappable.
Status: **Complete**.

## Phase 7 — Mic Denoise Source (PipeWire) ✅
RNNoise filter-chain config generation + noise gate/smoothing + NLMS echo
 cancellation, with graceful fallback when PipeWire/RNNoise/AEC are unavailable,
 configurable VAD threshold, level, and AEC delay, plus availability-aware
 filter-chain construction. Status: **Complete**.

## Phase 8 — Auto Captions Overlay ✅
STT transcription (model-swappable) producing timed segments + position-aware
overlay text rendering. Status: **Complete**.

## Phase 9 — OCR Hotkey ✅
Region select → text extraction → clipboard, with hotkey registration.
Status: **Complete**.

## Phase 10 — Packaging & Distribution ✅
install script, desktop entry, deb/rpm/pacman packaging files, Makefile
package target. Status: **Complete**.

## Pipeline Backend Extension ✅
`PipelineRunner` now carries optional audio/captions/OCR backends that
participate in the capture→process→output path, with per-frame level sync
from UI controls. Status: **Complete**.
