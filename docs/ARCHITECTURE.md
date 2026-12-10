# Architecture

## Overview

Studio Effects processes live camera and microphone streams in Rust and exposes virtual endpoints (`v4l2loopback` virtual camera and PipeWire/PulseAudio `CleanMic` / `CleanMicSource`) for conferencing and streaming apps.

## Video Pipeline

```text
Capture (V4L2 mmap / PipeWire libpipewire-0.3)
  -> IR Fusion (optional secondary IR camera luminance blend)
  -> Video Denoise (spatial-temporal smoothing)
  -> Segmentation (temporal-smoothed portrait blur / background)
  -> Auto-Framing (deadband-stabilized face tracking + pan/zoom)
  -> Eye Contact (temporal-smoothed gaze correction)
  -> Upscaler (cached wgpu compute shader / ONNX / bilinear)
  -> Output (v4l2loopback RGB24 or YUYV) + UI Preview
```

- **Dynamic Hardware Ownership:** `RealStudioBackend` binds `/dev/video*` only while the live preview is visible or Master Enable is active with at least one video effect and a virtual camera target. Changing upscale output resolution reconfigures `V4l2LoopbackOutput` without stalling or reopening the physical capture device.
- **Disconnect & Aspect-Ratio Safety:** `V4l2Capture` detects consecutive `DQBUF` / `poll` (`POLLERR | POLLHUP | POLLNVAL`) failures and tears down cleanly; mismatched driver-negotiated dimensions are center-cropped to preserve aspect ratio.

## Audio Pipeline

```text
ALSA Capture (non-blocking snd_pcm_readi + snd_pcm_wait)
  -> f32 Conversion -> Try-Lock Recorder Tap (optional 48 kHz test clip)
  -> AudioDenoiseBackend (attack/release envelope gate + NLMS AEC)
  -> PulseSink / ALSA Sink (CleanMic null sink -> CleanMicSource remap source)
```

- **Real-Time Thread Discipline:** `AudioEngine::run` uses `try_lock()` for UI settings, status/waveform updates, and mic recording so the audio thread never blocks on the UI.
- **Non-Blocking Playback:** Recorded test clips play back on a tracked, cancellable background thread (`studio-audio-playback`) joined on replacement or shutdown.
- **CleanMic Lifecycle:** Missing `CleanMic` / `CleanMicSource` nodes are created via `pactl` on `AudioWorker::start`, cleaned up on any early open error, and unloaded on `AudioWorker::shutdown()`.

## UI & Desktop Integration

- **Iced 0.14 (`tiny-skia`):** Native Wayland window decorations (`studio-effects-ui`), `org.freedesktop.portal.Settings` live dark/light/accent/text-scale sync via `zbus`, and `ksni` tray lifecycle.
