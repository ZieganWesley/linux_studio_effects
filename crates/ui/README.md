# `studio-ui`

Wayland-native Studio Effects UI crate built with `iced` 0.14 (`tiny-skia` software renderer), `ksni` (StatusNotifierItem tray), and `zbus` (XDG Desktop Portal theme, accent color, and text-scaling sync).

## Layout

```text
crates/ui/
├── Cargo.toml
├── README.md
├── examples/
│   └── standalone.rs          # Run UI with built-in MockBackend
├── src/
│   ├── main.rs                # Binary entrypoint (`studio-effects`)
│   ├── lib.rs                 # Public API: StudioBackend trait & run_ui()
│   ├── backend.rs             # Backend traits, hardware/pressure types & MockBackend
│   ├── real_backend.rs        # RealStudioBackend (video/audio workers, hardware probe, model download)
│   ├── models.rs              # Curated CPU/GPU/NPU/EdgeTPU model catalog & suitability scoring
│   ├── config.rs              # XDG config persistence & autostart .desktop helper
│   ├── diagnostics.rs         # Telemetry-free diagnostics archive export
│   ├── state.rs               # Application state machine, subscriptions & window lifecycle
│   ├── theme.rs               # XDG Desktop Portal dark/light, accent & text-scale live sync
│   ├── tray.rs                # StatusNotifierItem tray icon & SDF app icon renderer
│   └── views/
│       ├── mod.rs             # Root layout & 3-tab bottom bar (Video, Audio, Settings)
│       ├── style.rs           # Theme-aware WCAG-safe surface, border, and button tokens
│       ├── benchmark.rs       # First-run hardware & model benchmark screen
│       ├── video.rs           # Webcam & Captions sub-tabs + live preview
│       ├── audio.rs           # Audio Input (denoise, record/playback, waveform) & Audio Output
│       └── settings.rs        # Compute backend selectors, model catalog, pressure chart, autostart
└── tests/
    └── integration_tests.rs   # State-machine & lifecycle tests
```

## Integration & Verification

Implement `studio_ui::StudioBackend` and pass it to `studio_ui::run_ui(backend)`.

```sh
cargo test -p studio-ui
cargo run --release -p studio-ui --example standalone
```
