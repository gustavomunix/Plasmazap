#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Gate step 5 (spec §8.6): `nix build .#default`, then run the offscreen
# --smoke of ./result/bin/whatsapp-plasma, applying the same stdout/stderr
# checks as tests/smoke.sh (duplicated; that file is owned by L0b).
set -uo pipefail
cd "$(dirname "$0")/.."

nix build .#default || exit 1

BIN="./result/bin/whatsapp-plasma"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
export QT_QPA_PLATFORM=offscreen
export QT_FORCE_STDERR_LOGGING=1   # otherwise Qt may log to journald and the checks see nothing
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config"
mkdir -p "$XDG_DATA_HOME" "$XDG_CONFIG_HOME"

PATTERN='qml:|\.qml:[0-9]+|QML |ReferenceError|TypeError|is not installed|is not a type|Cannot assign'

out="$TMP/out.log"; err="$TMP/err.log"
timeout 20 "$BIN" --smoke >"$out" 2>"$err"
rc=$?
bad=$(grep -E "$PATTERN" "$err" | grep -v 'SMOKE:')
if [ "$rc" -ne 0 ]; then
    echo "FAIL: exit $rc"; cat "$err"; exit 1
elif ! grep -q 'SMOKE: window shown' "$out" "$err"; then
    echo "FAIL: no 'SMOKE: window shown'"; cat "$err"; exit 1
elif [ -n "$bad" ]; then
    echo "FAIL: QML warnings:"; echo "$bad"; exit 1
fi
grep -h 'SMOKE:' "$out" "$err"
