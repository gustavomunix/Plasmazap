#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the Flatpak on org.kde.Sdk//6.9 and runs the offscreen --smoke inside the sandbox.
# Same checks as tests/smoke.sh (duplicated; that file is not edited here).
set -uo pipefail
cd "$(dirname "$0")/.."

APP=io.github.whatsapp_plasma.WhatsAppPlasma
MIN_RUST=1.95

flatpak install --user --noninteractive flathub \
    org.kde.Platform//6.9 org.kde.Sdk//6.9 org.freedesktop.Sdk.Extension.rust-stable//24.08 || exit 1

rv=$(flatpak run --user --command=sh --filesystem=host:ro org.kde.Sdk//6.9 -c \
    '/usr/lib/sdk/rust-stable/bin/rustc --version' 2>/dev/null | awk '{print $2}')
echo "SDK rustc: ${rv:-unknown}"
if [ -z "$rv" ] || [ "$(printf '%s\n%s\n' "$MIN_RUST" "$rv" | sort -V | head -n1)" != "$MIN_RUST" ]; then
    echo "FAIL: rust-stable extension ${rv:-unknown} is older than $MIN_RUST (whatsapp-rust MSRV)" >&2
    exit 1
fi

flatpak-builder --user --install --force-clean build-dir "$APP.json" || exit 1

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
