# `studio-ui`

Lightweight, Wayland-native Studio Effects UI crate built with `iced` (`tiny-skia` software renderer), `ksni` (StatusNotifierItem tray), and `zbus` (XDG Desktop Portal theme sync).

## Folder Structure

```text
studio-ui/
├── Cargo.toml
├── README.md
├── examples/
│   └── standalone.rs          # Run with built-in MockBackend
├── src/
│   ├── lib.rs                 # Public API: StudioBackend trait & run_ui()
│   ├── backend.rs             # Hardware capability, pressure, preview & audio traits
│   ├── config.rs              # XDG config persistence & autostart .desktop helper
│   ├── state.rs               # Full state machine, tabs, & window lifecycle
│   ├── theme.rs               # Native XDG Desktop Portal dark/light + accent sync
│   ├── tray.rs                # Wayland StatusNotifierItem (active vs faded icon)
│   └── views/
│       ├── mod.rs             # Root layout & 3-tab bottom bar (Video, Audio, Settings)
│       ├── titlebar.rs        # Custom CSD header (Minimize & Close only)
│       ├── benchmark.rs       # First-run hardware benchmark screen
│       ├── video.rs           # Webcam & Captions sub-tabs + live preview
│       ├── audio.rs           # Audio Input (denoise + waveform) & Audio Output
│       └── settings.rs        # CPU/GPU/NPU selectors, pressure bar chart, autostart
└── tests/
    └── integration_tests.rs   # State-machine & lifecycle verification tests
```

## Integration

Implement `studio_ui::StudioBackend` in your host application and call `studio_ui::run_ui(your_backend)`.

## Verification & Release Build

```bash
cargo test
cargo run --release --example standalone
```
