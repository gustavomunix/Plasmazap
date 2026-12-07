#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Offscreen smoke: `tests/smoke.sh [page...]` runs --smoke, then --smoke-page=<page> for each page.
# Fails on a non-zero exit, a missing "SMOKE: window shown" line, or any QML warning on stderr.
# Only QML warnings fail the run, not arbitrary stderr (SQLCipher logs "ERROR CORE … hmac check failed"
# on deliberate wrong-key tests; notes §H).
set -uo pipefail
cd "$(dirname "$0")/.."

cargo build --locked || exit 1

BIN="${CARGO_TARGET_DIR:-target}/debug/whatsapp-plasma"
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
