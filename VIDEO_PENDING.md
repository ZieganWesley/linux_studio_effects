# Video Implementation — Pending Work

Branch: `video-work`

## Capture (PipeWire dynamic backend)
- [ ] Verify SPA video/raw format pod against a real PipeWire daemon (end-to-end) and confirm `pw_stream_dequeue_buffer` returns non-empty data.
- [ ] Convert captured buffer bytes (which may have stride/pixel format differences) into `RawFrame` RGB24 instead of raw byte copy + zero-pad.
- [ ] Handle `spa_data` stride (`chunk.stride`) when copying buffer data.
- [ ] Allocate/manage buffers explicitly if the node does not auto-allocate (call `pw_stream_set_param` for `SPA_PARAM_Buffers`).
- [ ] Add a real-daemon integration test (gated) for capture.

## V4L2 capture/output
- [ ] Implement real V4L2 buffer dequeue (mmap/DQBUF) instead of `File::read`.
- [ ] Implement V4L2 loopback output with proper frame write + sync.

## Video effects (segmentation / framing / eye contact / upscaler)
- [ ] Replace placeholder mask/face/eye detection with real ONNX inference in production builds (models wired via `model_path`).
- [ ] End-to-end pipeline test: capture -> effects -> output on a synthetic frame.
- [ ] Performance: measure latency budget (33 ms) under `ulimit -v 2343750`.

## UI (video tab)
- [ ] Real-time preview rendering of with/without effects (currently toggle only).
- [ ] Preview button showing change with/without (up/down) for video effects (visual diff).
- [ ] Persist preview toggle state in config.

## General
- [ ] Drop OCR completely from benchmark and pipeline (done in UI; verify benchmark stage removal).
- [ ] Run full workspace build/test under ulimit and clippy clean.
