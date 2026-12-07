#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Manual P0 live-pairing check against a real secondary phone (spec §8
# "Integration"). Interactive: refuses to run without a TTY.
#
# Uses XDG_DATA_HOME=$HOME/.local/share/wap-live-smoke and
# XDG_CONFIG_HOME=$HOME/.config/wap-live-smoke, never the real profile.
# The app's data root inside that sandbox is
# $XDG_DATA_HOME/whatsapp-plasma (the app-id directory is only used under
# Flatpak).
set -uo pipefail
cd "$(dirname "$0")/.."

if [ ! -t 0 ]; then
    echo "live-smoke: refusing to run without a TTY (this check is interactive)" >&2
    exit 2
fi

for cmd in pgrep python3 timeout head; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "live-smoke: required command '$cmd' not found" >&2
        exit 2
    fi
done

cargo build --locked || exit 1
BIN="${CARGO_TARGET_DIR:-target}/debug/whatsapp-plasma"

SMOKE_DATA="$HOME/.local/share/wap-live-smoke"
SMOKE_CONFIG="$HOME/.config/wap-live-smoke"
export XDG_DATA_HOME="$SMOKE_DATA" XDG_CONFIG_HOME="$SMOKE_CONFIG"
mkdir -p "$SMOKE_DATA" "$SMOKE_CONFIG"
# data_root() on the host: $XDG_DATA_HOME/whatsapp-plasma.
ROOT="$SMOKE_DATA/whatsapp-plasma"

PASS=0
FAIL=0

pass() { PASS=$((PASS + 1)); echo "PASS: $1"; }
fail() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }

prompt() {
    printf '%s' "$1 "
    IFS= read -r _
}

confirm() {
    # confirm PROMPT -> 0 on yes, 1 on no. Empty answer counts as no.
    printf '%s [y/N] ' "$1"
    IFS= read -r ans
    [ "$ans" = "y" ] || [ "$ans" = "Y" ]
}

# account_id prints the single account id when the registry holds exactly one
# entry with paired=true; otherwise it prints nothing and returns 1.
account_id() {
    python3 -c '
import json, sys
reg = json.load(open(sys.argv[1]))
ids = [a["id"] for a in reg.get("accounts", []) if a.get("paired")]
if len(ids) == 1:
    print(ids[0])
else:
    sys.exit(1)
' "$ROOT/accounts.json" 2>/dev/null
}

# db_state FILE prints ENCRYPTED when the first 15 bytes differ from the
# plaintext SQLite magic, PLAINTEXT when they match, MISSING when absent.
db_state() {
    if [ ! -f "$1" ]; then
        echo "MISSING"
        return
    fi
    if [ "$(head -c 15 "$1")" = "SQLite format 3" ]; then
        echo "PLAINTEXT"
    else
        echo "ENCRYPTED"
    fi
}

check_pairing() {
    local id
    if id=$(account_id); then
        pass "accounts.json holds one entry with paired=true"
    else
        fail "accounts.json holds one entry with paired=true"
        return 1
    fi
    local failed=0
    for db in app.db whatsapp.db; do
        local f="$ROOT/accounts/$id/$db" state
        state=$(db_state "$f")
        # notes §H: both databases are SQLCipher-encrypted, so neither header
        # may read as plaintext SQLite.
        echo "  $db: $state"
        if [ "$state" = "ENCRYPTED" ]; then
            pass "$db header is not plaintext SQLite"
        else
            fail "$db header is not plaintext SQLite ($state)"
            failed=1
        fi
    done
    return "$failed"
}

launch() {
    # launch LOG -> starts the app in the background, echoing its pid.
    "$BIN" >>"$1" 2>&1 &
    echo $!
    sleep 2
    if ! kill -0 $! 2>/dev/null; then
        echo "live-smoke: app exited immediately; see $1" >&2
        return 1
    fi
}

wait_gone() {
    # wait_gone PID TIMEOUT_SECS -> 0 once the pid is gone.
    local pid=$1 left=${2:-60}
    while kill -0 "$pid" 2>/dev/null && [ "$left" -gt 0 ]; do
        sleep 1
        left=$((left - 1))
    done
    ! kill -0 "$pid" 2>/dev/null
}

LOG="$SMOKE_DATA/live-smoke.log"
: >"$LOG"

echo "== P0 live-pairing smoke =="
echo "Sandbox data root: $ROOT (real profile untouched)"
echo "App log: $LOG"
echo
echo "WARNING: this links a real WhatsApp account. Use a SECONDARY phone"
echo "number: unofficial clients can get the account banned."
if ! confirm "Accept the warning and continue?"; then
    echo "Aborted."
    exit 1
fi

echo
echo "--- Step 1: link with QR ---"
pid=$(launch "$LOG") || exit 1
echo "The app is running (pid $pid). Link it by scanning the QR code with"
echo "your SECONDARY phone. When the window shows 'Linked as', quit the app"
echo "from the tray so the next step starts clean."
prompt "Press Enter once linked and the app has fully exited..."
if wait_gone "$pid" 5; then
    pass "app exited after step 1"
else
    fail "app exited after step 1 (still running)"
    kill "$pid" 2>/dev/null
fi
check_pairing || true

echo
echo "--- Step 2: relaunch without QR ---"
pid=$(launch "$LOG") || exit 1
if confirm "Did it reach 'Linked as' without showing a QR?"; then
    pass "relaunch reached 'Linked as' without a QR"
else
    fail "relaunch reached 'Linked as' without a QR"
fi
prompt "Quit the app from the tray, then press Enter..."
if wait_gone "$pid" 30; then
    pass "app exited after step 2"
else
    fail "app exited after step 2 (still running)"
    kill "$pid" 2>/dev/null
fi

echo
echo "--- Step 3: close-to-tray ---"
pid=$(launch "$LOG") || exit 1
prompt "Close the window (do NOT quit), then press Enter..."
if pgrep -f "[w]hatsapp-plasma" >/dev/null; then
    pass "process still alive after closing the window (tray)"
else
    fail "process still alive after closing the window (tray)"
fi
prompt "Now Quit from the tray, then press Enter..."
if wait_gone "$pid" 30; then
    pass "tray quit exits the process"
else
    fail "tray quit exits the process (still running)"
    kill "$pid" 2>/dev/null
fi

echo
echo "--- Step 4: single instance ---"
pid=$(launch "$LOG") || exit 1
echo "First instance running (pid $pid). Starting the second..."
second_out=$(timeout 20 "$BIN" 2>&1)
second_rc=$?
if [ "$second_rc" -eq 0 ] && printf '%s' "$second_out" | grep -q "already running"; then
    pass "second instance exits 0 with 'already running'"
else
    fail "second instance exits 0 with 'already running' (rc=$second_rc)"
    echo "$second_out"
fi
prompt "Quit the first instance from the tray, then press Enter..."
if wait_gone "$pid" 30; then
    pass "first instance exited after step 4"
else
    fail "first instance exited after step 4 (still running)"
    kill "$pid" 2>/dev/null
fi

echo
echo "--- Step 5: log out ---"
pid=$(launch "$LOG") || exit 1
prompt "Log out from the app and quit it, then press Enter..."
wait_gone "$pid" 30 || kill "$pid" 2>/dev/null
leftovers=0
if [ -d "$ROOT/accounts" ] && [ -n "$(ls -A "$ROOT/accounts" 2>/dev/null)" ]; then
    fail "accounts/<id> is gone after logout"
    leftovers=1
else
    pass "accounts/<id> is gone after logout"
fi
if python3 -c '
import json, sys
reg = json.load(open(sys.argv[1]))
sys.exit(0 if not reg.get("accounts") else 1)
' "$ROOT/accounts.json" 2>/dev/null; then
    pass "accounts.json has no entries after logout"
else
    fail "accounts.json has no entries after logout"
    leftovers=1
fi
if [ "$leftovers" -ne 0 ]; then
    echo "  (logout left data behind; inspect $ROOT before step 6)"
fi

echo
echo "--- Step 6: link with phone number ---"
pid=$(launch "$LOG") || exit 1
echo "The app is running (pid $pid). Link it with 'Link with phone number'"
echo "using your SECONDARY phone. When the window shows 'Linked as', quit"
echo "the app from the tray."
prompt "Press Enter once linked and the app has fully exited..."
if wait_gone "$pid" 5; then
    pass "app exited after step 6"
else
    fail "app exited after step 6 (still running)"
    kill "$pid" 2>/dev/null
fi
check_pairing || true

echo
echo "== Summary: $PASS passed, $FAIL failed =="
[ "$FAIL" -eq 0 ]
