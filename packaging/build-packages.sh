#!/usr/bin/env bash
# Build release binary and generate checksums + update channel manifest.
set -euo pipefail

cd "$(dirname "$0")/.."

ULIMIT="ulimit -v 2343750"
$ULIMIT && cargo build --release -p studio-ui

OUT_DIR="target/packages"
mkdir -p "$OUT_DIR"
cp target/release/studio-effects "$OUT_DIR/studio-effects"

# Generate SHA256 checksums
(cd "$OUT_DIR" && sha256sum studio-effects > SHA256SUMS)

# Update channel manifest
VERSION=$(grep -A3 '\[workspace.package\]' Cargo.toml | grep '^version' | head -1 | sed 's/.*= *"\(.*\)"/\1/')
cat > "$OUT_DIR/update-channel.json" <<JSON
{
  "channel": "stable",
  "version": "${VERSION}",
  "url": "https://example.com/studio-effects/${VERSION}/studio-effects",
  "sha256": "$(sha256sum "$OUT_DIR/studio-effects" | cut -d' ' -f1)"
}
JSON

echo "Built packages in $OUT_DIR"
