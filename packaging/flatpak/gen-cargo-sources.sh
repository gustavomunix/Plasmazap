#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Regenerates cargo-sources.json (Flatpak offline cargo sources) from Cargo.lock.
set -euo pipefail
cd "$(dirname "$0")/../.."

COMMIT=9d86d336a39b9af38b86f114b6ce5820fe260f91
SHA256=0a2db6be87d75910facef28ab46d4d6460802e8419ab850d0caa6a364d26b380
DIR=/tmp/opencode/flatpak-cargo-generator
GEN="$DIR/flatpak-cargo-generator.py"

mkdir -p "$DIR"
curl -fsSL "https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/$COMMIT/cargo/flatpak-cargo-generator.py" -o "$GEN"
echo "$SHA256  $GEN" | sha256sum -c - || { rm -f "$GEN"; echo "flatpak-cargo-generator.py checksum mismatch" >&2; exit 1; }

python3 "$GEN" Cargo.lock -o packaging/flatpak/cargo-sources.json
