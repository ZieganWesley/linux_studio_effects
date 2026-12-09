#!/usr/bin/env bash
# Install Studio Effects binary and desktop entry.
# Usage: ./packaging/install.sh [prefix]
set -euo pipefail

PREFIX="${1:-/usr/local}"
BIN_DIR="$PREFIX/bin"
APP_DIR="$PREFIX/share/applications"
ICON_DIR="$PREFIX/share/icons/hicolor/256x256/apps"

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"

# Build release binary
cargo build --release -p studio-ui

install -m 0755 "target/release/studio-effects" "$BIN_DIR/studio-effects"
install -m 0644 packaging/studio-effects.desktop "$APP_DIR/studio-effects.desktop"

echo "Installed studio-effects to $BIN_DIR"
echo "Run 'studio-effects' to launch."