# Studio Effects Roadmap

This roadmap tracks the high-value follow-up work for Studio Effects. Items are
ordered by expected impact and implementation risk. The baseline workspace
already contains initial implementations for all twelve feature areas; statuses
below distinguish landed, partial, scaffolded, and blocked work.

## Baseline

- Rust workspace with `studio-core` traits (`EffectBackend`, `CaptureBackend`,
  `OutputBackend`, `AudioBackend`) and one crate per functionality.
- `PipelineRunner` connects capture, effect processing, optional
  audio/captions/OCR backends, and output.
- Mock capture/output backends support deterministic tests without devices.
- All build, test, clippy, and formatting commands run under
  `ulimit -v 2343750`.

## Status Legend

- ✅ **Landed**: Initial implementation is present and verified.
- 🟡 **Partial**: Core behavior exists, but production hardening remains.
- 🟠 **Scaffold**: Structure/files exist, but functionality is incomplete.
- 🔴 **Blocked**: Cannot be completed in the current environment.

## Summary

| # | Feature | Status | Primary crates |
|---|---|---|---|
| 1 | Real NPU swap-in via ONNX Runtime | 🟡 Partial | `studio-segmentation`, `studio-framing`, `studio-eyecontact`, `studio-upscaler`, `studio-captions`, `studio-ocr` |
| 2 | End-to-end latency budget and profiling harness | ✅ Landed | `studio-ui` |
| 3 | Real PipeWire capture + v4l2loopback output | 🟡 Partial / 🔴 PipeWire blocked | `studio-capture` |
| 4 | GPU acceleration path | 🟡 Partial | `studio-upscaler`, `studio-segmentation`, and related effect crates |
| 5 | Adaptive quality / frame-drop controller | ✅ Landed (initial) | `studio-core`, `studio-ui` |
| 6 | Config persistence + profiles | ✅ Landed (initial) | `studio-core`, `studio-ui` |
| 7 | Hotkey system + region-select UX polish | ✅ Landed (initial) | `studio-ui`, `studio-ocr`, `studio-captions` |
| 8 | Multi-camera / multi-stream support | ✅ Landed (initial) | `studio-capture`, `studio-ui` |
| 9 | Audio AEC quality improvements | ✅ Landed (initial) | `studio-audio` |
| 10 | Signed packaging + auto-update | 🟠 Scaffold | `packaging/` |
| 11 | Telemetry-free crash reporting | ✅ Landed (initial) | `studio-ui` and diagnostics support |
| 12 | Accessibility + localization | ✅ Landed (initial) | `studio-ui` |

## Detailed Roadmap

### 1. Real NPU Swap-in via ONNX Runtime (ort)

**Status:** 🟡 Partial (graceful fallback)

**Goal:** Replace deterministic placeholder transforms in segmentation, face
detection, OCR, and captions with real model inference while preserving the
existing trait boundaries and CPU fallback.

**Current state:** ONNX Runtime availability and graceful fallback scaffolding
are present. Effect backends retain deterministic placeholder behavior
structured for model swap-in.

**Pending work:**

- Add `ort` behind an optional feature flag and document required runtime
  libraries.
- Implement execution-provider probing for OpenVINO, VitisAI, DirectML, and
  CPU fallback.
- Add model asset discovery, validation, and version handling.
- Replace placeholder segmentation with a real portrait/background model.
- Replace placeholder framing/eye-contact detection with model-backed
  detection.
- Replace placeholder OCR and caption transcription with real inference.
- Add model-load error reporting and fallback telemetry-free diagnostics.

**Key files:** `crates/*/src/lib.rs`, `crates/*/Cargo.toml`, `docs/BACKENDS.md`

**Risks:** Large model downloads, NPU driver availability, memory limits under
the 2.3 GB cap.

**Acceptance criteria:** Effects use real models when available, fall back
cleanly to CPU behavior when unavailable, and tests pass with and without model
assets.

### 2. End-to-end Latency Budget and Profiling Harness

**Status:** ✅ Landed

**Goal:** Report per-stage latency for capture, processing, and output, plus a
pass/fail verdict against a 33 ms target.

**Current state:** `--bench` runs a reusable benchmark runner and emits both
human-readable summary output and a machine-readable `BENCH_JSON` line. Unit
tests cover threshold logic and the profiling path.

**Pending work:**

- Integrate the harness into CI and track regressions over time.
- Add configurable cycle count, resolution, and budget.
- Persist benchmark results as an artifact for comparison.
- Add an explicit non-zero exit code when the budget fails, if desired for CI.

**Key files:** `crates/ui/src/main.rs`

**Acceptance criteria:** `--bench` reports capture/process/output latency and a
PASS/FAIL verdict; threshold and profiling tests pass.

### 3. Real PipeWire Capture + v4l2loopback Output

**Status:** 🟡 Partial; real PipeWire capture 🔴 Blocked

**Goal:** Move from mock and placeholder device I/O to real PipeWire capture and
v4l2loopback output with graceful fallback.

**Current state:** v4l2 capture/output performs real open/read/write operations
and propagates write/flush errors. `PipeWireCapture` remains a graceful
fallback. Real PipeWire registry enumeration and stream buffer capture are not
implemented because no usable PipeWire daemon/libraries are available for
end-to-end verification in this environment.

**Pending work:**

- Implement PipeWire registry enumeration.
- Implement stream buffer capture and format negotiation.
- Harden v4l2loopback output error handling and device selection.
- Add real-device integration tests behind an environment gate.
- Document setup requirements for PipeWire and v4l2loopback.

**Blocked by:** No usable PipeWire daemon/libraries for end-to-end verification
in the current environment.

**Acceptance criteria:** Real devices are used when available, mock/fallback
paths remain tested, and failures degrade gracefully.

### 4. GPU Acceleration Path

**Status:** 🟡 Partial (optional wgpu)

**Goal:** Add optional wgpu/Vulkan compute for upscale, sharpen, and blur to
avoid CPU bottlenecks at 1080p and above.

**Current state:** Optional wgpu compute path exists. CPU-only behavior remains
the default fallback.

**Pending work:**

- Expand GPU kernels to all heavy effect stages.
- Add adapter probing and capability reporting.
- Maintain CPU/GPU output parity tests.
- Benchmark GPU vs CPU paths in `--bench`.
- Document feature flags and runtime requirements.

**Acceptance criteria:** GPU acceleration is optional, automatically falls back
to CPU, and produces equivalent output within tolerance.

### 5. Adaptive Quality / Frame-drop Controller

**Status:** ✅ Landed (initial)

**Goal:** Dynamically reduce resolution and effects when latency exceeds the
budget to prevent stutter under load.

**Current state:** Initial adaptive quality/frame-drop controller is present.

**Pending work:**

- Tune thresholds using benchmark data.
- Add user-facing quality presets.
- Expose dropped-frame and quality metrics in the UI.
- Add tests for controller decisions under simulated load.

**Acceptance criteria:** The controller reduces work under load and restores
quality when headroom returns.

### 6. Config Persistence + Profiles

**Status:** ✅ Landed (initial)

**Goal:** Save per-user effect levels and presets to disk instead of keeping
settings in memory.

**Current state:** Initial config persistence is present.

**Pending work:**

- Add named profiles and profile switching.
- Add schema versioning and migration.
- Add import/export support.
- Validate and repair corrupt config files.

**Acceptance criteria:** Settings and profiles survive restarts and invalid
files fail gracefully.

### 7. Hotkey System + Region-select UX Polish

**Status:** ✅ Landed (initial)

**Goal:** Add global shortcuts and a draggable OCR/caption region selector.

**Current state:** Initial hotkey and region-select support is present.

**Pending work:**

- Improve Wayland global shortcut integration.
- Polish draggable region selection and resize handles.
- Add keyboard navigation and focus indicators.
- Add tests for hotkey registration and region bounds.

**Acceptance criteria:** Hotkeys work across supported compositors and region
selection is accurate and accessible.

### 8. Multi-camera / Multi-stream Support

**Status:** ✅ Landed (initial)

**Goal:** Support selecting input/output devices and mirroring preview for
OBS-style workflows.

**Current state:** Initial multi-camera/multi-stream support is present.

**Pending work:**

- Add device enumeration and selection UI.
- Support mirrored preview.
- Handle concurrent stream resource limits.
- Add tests for device selection and fallback.

**Acceptance criteria:** Users can select devices and preview streams without
breaking the default path.

### 9. Audio AEC Quality Improvements

**Status:** ✅ Landed (initial)

**Goal:** Improve delay estimation, double-talk detection, and integrate real
RNNoise LADSPA processing instead of placeholder gating.

**Current state:** Initial AEC and denoise improvements are present.

**Pending work:**

- Improve NLMS delay estimation.
- Add double-talk detection.
- Integrate real RNNoise LADSPA filter chains.
- Add audio quality tests and latency measurements.

**Acceptance criteria:** Echo cancellation remains stable during double-talk
and denoise quality is measurable.

### 10. Signed Packaging + Auto-update

**Status:** 🟠 Scaffold

**Goal:** Provide signed deb/rpm/AppImage packages with checksums and an update
channel.

**Current state:** Packaging scripts and desktop entry scaffolding exist.

**Pending work:**

- Add package signing.
- Publish checksums.
- Implement update channel metadata and verification.
- Add rollback support.
- Document release process.

**Acceptance criteria:** Packages are signed, verifiable, and installable on
supported distributions.

### 11. Telemetry-free Crash Reporting (Opt-in)

**Status:** ✅ Landed (initial)

**Goal:** Store local crash dumps and export diagnostics without collecting
telemetry.

**Current state:** Initial crash reporting support is present.

**Pending work:**

- Add opt-in toggle and clear privacy documentation.
- Improve crash dump symbolication.
- Add diagnostics export bundle.
- Test dump creation and redaction.

**Acceptance criteria:** Crash data stays local unless explicitly exported by
the user.

### 12. Accessibility + Localization

**Status:** ✅ Landed (initial)

**Goal:** Improve keyboard navigation, screen-reader labels, and i18n support.

**Current state:** Initial accessibility and localization support is present.

**Pending work:**

- Complete keyboard navigation for all controls.
- Add screen-reader labels and roles.
- Add translation files and loading.
- Establish a translation contribution workflow.

**Acceptance criteria:** The UI is operable without a mouse and supports at
least one non-English locale.

## Cross-cutting Quality Gates

Every change must satisfy:

- `ulimit -v 2343750 && cargo fmt --check`
- `ulimit -v 2343750 && cargo clippy --workspace --all-targets -- -D warnings`
- `ulimit -v 2343750 && cargo test --workspace`
- Graceful fallback for unavailable devices, models, and GPU adapters
- No secrets or credentials in source or logs

## Recommended Sequencing

1. Unblock real PipeWire capture in a suitable Linux environment.
2. Complete ONNX model swap-in and provider selection.
3. Expand GPU acceleration to all heavy stages.
4. Integrate latency gating into CI.
5. Finish packaging signing and update channels.
6. Complete accessibility and localization polish.

## Verification Commands

```sh
ulimit -v 2343750 && cargo build --workspace
ulimit -v 2343750 && cargo test --workspace
ulimit -v 2343750 && cargo clippy --workspace --all-targets -- -D warnings
ulimit -v 2343750 && cargo fmt --check
```