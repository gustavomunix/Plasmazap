#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the Flatpak on org.kde.Sdk//6.11 and runs the offscreen --smoke inside the sandbox.
# Same checks as tests/smoke.sh (duplicated; that file is not edited here).
set -uo pipefail
cd "$(dirname "$0")/../.."

APP=io.github.whatsapp_plasma.WhatsAppPlasma
MANIFEST="packaging/flatpak/$APP.json"

flatpak install --user --noninteractive flathub \
    org.kde.Platform//6.11 org.kde.Sdk//6.11 || exit 1

# The toolchain (rustc 1.100.0) comes from the manifest's rust-toolchain module, not the runtime's rust-stable
# extension (1.98.1 on freedesktop 25.08, older than the whatsapp-rust MSRV and Cargo.toml rust-version).

# The nix-store fusermount3 is not setuid, so rofiles-fuse cannot mount.
flatpak-builder --disable-rofiles-fuse --user --install --force-clean build-dir "$MANIFEST" || exit 1

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
out="$TMP/out.log"; err="$TMP/err.log"
timeout 30 flatpak run --env=QT_QPA_PLATFORM=offscreen --env=QT_FORCE_STDERR_LOGGING=1 "$APP" --smoke >"$out" 2>"$err"
rc=$?
PATTERN='qml:|\.qml:[0-9]+|QML |ReferenceError|TypeError|is not installed|is not a type|Cannot assign'
bad=$(grep -E "$PATTERN" "$err" | grep -v 'SMOKE:')
if [ "$rc" -ne 0 ]; then
    echo "FAIL: exit $rc"; cat "$err"; exit 1
elif ! grep -q 'SMOKE: window shown' "$out" "$err"; then
    echo "FAIL: no 'SMOKE: window shown'"; cat "$err"; exit 1
elif [ -n "$bad" ]; then
    echo "FAIL: QML warnings:"; echo "$bad"; exit 1
fi
grep -h 'SMOKE:' "$out" "$err"
