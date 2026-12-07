#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Gate step 5 (spec §8.6): `nix build .#default`, then run the offscreen
# --smoke of ./result/bin/whatsapp-plasma, applying the same stdout/stderr
# checks as tests/smoke.sh for `--smoke` plus each `--smoke-page=<page>` given
# on the command line (duplicated; that file is owned by L0b).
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
failed=0

run() {
    local label=$1; shift
    local out="$TMP/out.log" err="$TMP/err.log"
    timeout 20 "$BIN" "$@" >"$out" 2>"$err"
    local rc=$?
    local bad
    bad=$(grep -E "$PATTERN" "$err" | grep -v 'SMOKE:')
    if [ "$rc" -ne 0 ]; then
        echo "FAIL [$label]: exit $rc"; cat "$err"; failed=1
    elif ! grep -q 'SMOKE: window shown' "$out" "$err"; then
        echo "FAIL [$label]: no 'SMOKE: window shown'"; cat "$err"; failed=1
    elif [ -n "$bad" ]; then
        echo "FAIL [$label]: QML warnings:"; echo "$bad"; failed=1
    else
        grep -h 'SMOKE:' "$out" "$err"
    fi
}

run main --smoke
for page in "$@"; do
    run "$page" "--smoke-page=$page"
done
exit $failed
