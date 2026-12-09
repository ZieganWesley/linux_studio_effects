# Video Implementation — Pending Work

## Independent audit (Dec 9, 2026)
- Re-grepped src, tests, and docs for TODO/FIXME/XXX/HACK/unimplemented!/todo!, stub, mock, simulated, pending, and plan-doc references. No additional application-level pending work found beyond items already listed.
- Searched for other real-hardware endpoint kinds (serial, USB, bluetooth, network sockets, TCP/UDP/HTTP). None are referenced anywhere in the codebase; the only hardware endpoints are camera/mic/audio/v4l2loopback/PipeWire/ONNX, all already wired.
- `docs/roadmap.md` lists future feature work (GPU acceleration, packaging, accessibility, etc.) that is not application-level hardware-endpoint wiring; those items are out of scope for this mission.
- `MODELS.md` documents the ONNX Runtime (`ORT_DYLIB_PATH`) requirement; `VIDEO_PENDING.md` also records it (see "ONNX Runtime" section).
- `MockCapture`/`MockOutput` exist only in `crates/capture/src/lib.rs` and are used by tests and the `bench`-feature-gated path; they are not application code.

## Independent verification (Dec 9, 2026)
- Re-enumerated TODO/FIXME/XXX/HACK/unimplemented!/todo! across Rust, TOML, MD, shell: none found.
- Remaining "placeholder"/"synthetic"/"mock" references are the documented CPU fallbacks and test mocks, not open work.
- cargo fmt --all --check: PASS
- cargo clippy --workspace --all-targets -- -D warnings: PASS
- cargo test --workspace: PASS (34 suites)
- cargo test --workspace --features onnx: PASS (all suites; real sessions load via ort 1.32.0)
- Hardware probe: no /dev/video*, no /dev/snd, no /dev/gpiochip*, no DISPLAY. Hardware-dependent items remain blocked.
- Git diff confirms substantive wiring in capture, audio, ui, ocr, core, and effect crates.

Branch: `video-work`

## Scope note

Code-level wiring for the application and hardware endpoints is complete: camera,
virtual camera, microphone and CleanMic sink, audio capture/playback, frame
pacing, teardown and device selection all go through the real configured paths
with graceful fallback. Items marked open below each need either a physical
device, a model file, or a display, and cannot be exercised in this sandbox.

## Audio pipeline (real hardware endpoints)
- [x] Persistent ALSA capture and playback streams on one audio worker thread (non-blocking reads with `snd_pcm_wait`, no per-block stream setup).
- [x] Effective source listed and selected in the Audio tab; system default when nothing is saved; monitor/loopback nodes excluded.
- [x] Sink (virtual mic) listed and selected in the Audio tab; saved in `AppConfig` as `audio_output_device`.
- [x] Captured PCM is converted to f32 once, denoised, and written back as i16 to the sink at 48 kHz; ALSA resamples the device once at stream setup.
- [x] Zero-sample stub removed from `PipelineRunner::step`.
- [x] Hardware-free test drives source -> denoise -> sink and checks the exact samples (`audio_path_tests`).
- [x] Sink resolution asks the sound server (`pactl list short sinks`) and, when CleanMic is missing, loads `module-null-sink sink_name=CleanMic sink_properties=device.description=CleanMic` (no `media.class`: PulseAudio rejects it), then waits for the node. The denoised signal goes to that node through a `libpulse-simple` stream, so it does not land on the default speakers.
- [x] With no reachable sound server, or when the module load fails, the app falls back to the ALSA sink list and puts the `pactl` error in the audio status. A module that loads but never produces a sink is unloaded again.
- [x] Live tests against a real server (`crates/audio/tests/cleanmic_live_tests.rs`, gated by `STUDIO_CLEANMIC_LIVE`, `STUDIO_CLEANMIC_DEAD_SERVER`, `STUDIO_CLEANMIC_FAKE_PACTL`).
- [x] Live capture -> denoise -> CleanMic path runs against a real PulseAudio server (ALSA capture through the `pulse` plugin, 48 kHz mono, `pulse` sink stream). Proven from system state: a sink-input on CleanMic and recorded `CleanMic.monitor` RMS 0.35 while running against 0.00 after stop (`crates/audio/tests/mic_live_tests.rs`, gated by `STUDIO_MIC_LIVE`).
- [x] Fixed `snd_pcm_set_params` argument order: ALSA wants channels before rate. The swapped order made every ALSA capture and playback open fail.
- [ ] Capture from a physical microphone on a machine that has `/dev/snd` (this sandbox has none; the live test used a real server source, `module-sine-source`, instead).
- [ ] Manual check that Stop closes both streams and a second Start succeeds without a busy-device error.

## Capture (PipeWire dynamic backend)
- [x] SPA video/raw format negotiation and stride handling (capture_tests).
- [x] Real-daemon integration test (gated) (pipewire_stub_tests).
- [ ] Verify `pw_stream_dequeue_buffer` returns non-empty data on a live daemon (hardware/env dependent).

## Application wiring (real hardware endpoints)
- [x] Camera auto-detect: first real `/dev/video*` (loopback nodes excluded), else PipeWire portal.
- [x] Camera and virtual-camera selection in the UI, saved in config.
- [x] Virtual camera auto-detect: first v4l2loopback node, else `/dev/video10`.
- [x] v4l2loopback output sets RGB24 via `VIDIOC_S_FMT` instead of relying on the default YUYV format.
- [x] Start status shows the active camera and virtual-camera paths.
- [x] Real microphone endpoint: `StudioApp::start_audio` opens the audio worker, which owns real source and sink streams and runs capture -> denoise -> playback on its own thread. It no longer processes an empty buffer each frame.
- [ ] Validate on a machine with a real camera and a loaded v4l2loopback module.

## V4L2 capture/output
- [x] Real V4L2 buffer dequeue (mmap/DQBUF) with RGB24/YUYV conversion and fallback (capture_tests).
- [x] V4L2 loopback output with frame write + flush + sync and fallback (capture_tests).
- [ ] Hardware validation on a real V4L2 device (no `/dev/video*` in this environment).

## Video effects (segmentation / framing / eye contact / upscaler)
- [x] ONNX session loading wired in `init()` when `model_path` is set (tests with --features onnx).
- [x] End-to-end synthetic pipeline test (capture -> effects -> output) (capture_tests).
- [x] Latency budget check under ulimit (capture_tests / benchmark).
- [ ] Performance measurement on target hardware.
- [x] ONNX inference is wired in every effect crate behind the `onnx` feature (`try_ort_*` invoked from `process`/`upscale`/`transcribe`/`extract_text`, with CPU fallback). Required model files and tensor specs are documented in `MODELS.md`. No model files ship with the app; the CPU fallback remains the default.

## UI (video tab)
- [x] Real-time preview rendering of with/without effects (live frame-diff).
- [x] The live frame-diff area shows a real comparison, not a fixed zero. `studio_core::mean_frame_diff` gives the mean absolute change per colour channel in 0..=1. `PipelineRunner::step` keeps the captured frame as `last_input_frame` before the effects and the processed frame as `last_output_frame`, so the UI compares one without-effects frame with the with-effects frame from the same tick. The field is cleared on Start and Stop.
- [x] `mean_frame_diff` returns `None` for frames with a different pixel format, resolution, data length or empty data, so a changed frame size shows "not available" instead of a stale value.
- [x] Unit tests pin the contract: identical frames give 0, a 51/255 delta gives 0.20, black against white gives 1.0, and size, resolution and pixel-format mismatches give `None` (`crates/core/tests/core_tests.rs`). A pipeline test checks the with/without pair comes from one capture (`crates/capture/tests/pipeline_tests.rs`).
- [x] The up/down indicator is built from real frame brightness, not from the preview toggle. `brightness_delta_from_frames` takes the with-effects and without-effects frames from the same capture, `brightness_indicator` turns the delta into `▲ brighter` / `▼ darker` / `= same brightness` / `— no frame yet`, and the field is cleared on Start and Stop. The earlier duplicate toggle-based labels are gone.
- [x] Unit tests build `RawFrame` values directly and check the arrow, the percentage, the equal-mean state, the sub-threshold state and the empty-frame state (`crates/ui/src/main.rs`).
- [x] Preview toggle persisted in config (ui tests).
- [x] Synthetic before/after preview rendering.
- [ ] View the frame-difference text and the brightness indicator in a running UI on a machine with a display (this sandbox has none).

## Remaining application work (not hardware or model work)
- [x] OCR clipboard: `copy_to_clipboard` now tries the system clipboard via `arboard` (feature `clipboard`, on by default) and keeps the in-memory copy as a fallback. `capture_and_copy` uses it.
- [ ] OCR global hotkey registration remains a stub: no global-hotkey crate is available in this workspace, and a real implementation needs XGrabKey plus a long-lived event loop (and `DISPLAY`). `register_hotkey` returns a documented error when the `x11-hotkey` feature is enabled without a display, and keeps the in-memory flag otherwise.
- [x] Config schema versioning/migration and corrupt-config repair: `AppConfig` now carries `schema_version` (current = 1), `load()` returns defaults for a missing file, runs `migrate()` when an older version is read, and backs up + recovers from a corrupt file.

## ONNX Runtime (libonnxruntime)
- The `onnx` feature uses ONNX Runtime via `load-dynamic`. Set `ORT_DYLIB_PATH` to `libonnxruntime.so`, or install it in a standard location (`/usr/lib`, `/usr/local/lib`). Without it, `init()` returns an error and every effect falls back to its CPU implementation; onnx-gated tests skip gracefully. See `MODELS.md`.
- Vendored `ort-lib/` and `.cargo/config.toml` were removed to keep the repo clean; no 100 MB binary is tracked.

## General
- [x] OCR removed from benchmark backend list.
- [x] Full workspace build/test and clippy clean under ulimit.
