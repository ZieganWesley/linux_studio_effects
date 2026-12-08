Name:           studio-effects
Version:        0.1.0
Release:        1%{?dist}
Summary:        Live camera and mic effects for video calls
License:        MIT
BuildRequires:  rust, cargo
Requires:       pipewire, v4l2loopback

%description
Studio Effects provides live camera upscaling, portrait blur, auto-framing,
eye contact correction, mic denoise, auto captions, and OCR for video calls.

%build
cargo build --release -p studio-ui

%install
install -Dm755 target/release/studio-effects %{buildroot}/usr/bin/studio-effects
install -Dm644 packaging/studio-effects.desktop %{buildroot}/usr/share/applications/studio-effects.desktop

%files
/usr/bin/studio-effects
/usr/share/applications/studio-effects.desktop