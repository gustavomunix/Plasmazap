#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# P1 fixture smoke (Task 16): seeds a temp data root from
# tests/fixtures/seed.sql, proves the history-replay invariant (same seed
# applied twice leaves identical row counts), then loads every P1 page with
# the same stdout/stderr checks as tests/smoke.sh (zero QML warnings).
#
# Page loads are backend-less empty-state loads, exactly like tests/smoke.sh:
# they prove the QML tree instantiates warning-free, not that models bind.
# Store-shape coverage comes from the fixture replay proof below plus the
# repo's own suite (notably backend::history::history_replay_twice_same_row_count).
set -uo pipefail
cd "$(dirname "$0")/.."

FIXTURE_KEY="00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
# chats/messages/receipts/contacts/groups/group_participants after one seed.
EXPECTED_COUNTS="2/40/6/1/1/3"
failed=0

fail() {
    echo "FAIL [smoke-p1]: $1"
    failed=1
}

need() {
    command -v "$1" >/dev/null 2>&1 || { fail "missing required command: $1"; return 1; }
}
need sqlcipher || exit 1
need cargo || exit 1
need timeout || exit 1
[ "$failed" -ne 0 ] && exit 1

[ -f tests/fixtures/seed.sql ] || { fail "tests/fixtures/seed.sql is missing"; exit 1; }
[ -f src/store/schema.rs ] || { fail "src/store/schema.rs is missing"; exit 1; }

# Every table the fixture creates must be a schema v1 table, or the seed has
# drifted from src/store/schema.rs (V2_TABLES).
for t in $(grep -oE 'CREATE TABLE IF NOT EXISTS [a-z_]+' tests/fixtures/seed.sql | awk '{print $NF}'); do
    grep -q "\"$t\"" src/store/schema.rs || { fail "fixture table '$t' is not in schema v1 (V2_TABLES)"; }
done
[ "$failed" -ne 0 ] && exit 1
echo "PASS [smoke-p1]: fixture tables match schema v1"

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
DB="$TMP/app.db"

apply_seed() {
    { echo "PRAGMA key = \"x'$FIXTURE_KEY'\";"; cat tests/fixtures/seed.sql; } \
        | sqlcipher "$DB" >/dev/null
    return $?
}

row_counts() {
    { echo "PRAGMA key = \"x'$FIXTURE_KEY'\";";
      echo "SELECT (SELECT count(*) FROM chats)||'/'||(SELECT count(*) FROM messages)||'/'||(SELECT count(*) FROM receipts)||'/'||(SELECT count(*) FROM contacts)||'/'||(SELECT count(*) FROM groups)||'/'||(SELECT count(*) FROM group_participants);"; } \
        | sqlcipher "$DB" 2>/dev/null | tail -n 1
    return $?
}

apply_seed || { fail "first seed apply failed (rc $?)"; exit 1; }
FIRST=$(row_counts) || { fail "count query failed after first apply (rc $?)"; exit 1; }
[ "$FIRST" = "$EXPECTED_COUNTS" ] \
    || { fail "unexpected fixture content: got '$FIRST', want '$EXPECTED_COUNTS'"; exit 1; }
apply_seed || { fail "second seed apply failed (rc $?)"; exit 1; }
SECOND=$(row_counts) || { fail "count query failed after second apply (rc $?)"; exit 1; }
[ "$FIRST" = "$SECOND" ] \
    || { fail "replay diverged: first '$FIRST' vs second '$SECOND'"; exit 1; }
echo "PASS [smoke-p1]: replay twice leaves identical counts ($SECOND)"

cargo build --locked || { fail "cargo build --locked failed (rc $?)"; exit 1; }

BIN="${CARGO_TARGET_DIR:-target}/debug/whatsapp-plasma"
[ -x "$BIN" ] || { fail "binary missing at $BIN"; exit 1; }
export QT_QPA_PLATFORM=offscreen
export QT_FORCE_STDERR_LOGGING=1   # otherwise Qt may log to journald and the checks see nothing
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config"
mkdir -p "$XDG_DATA_HOME" "$XDG_CONFIG_HOME"

PATTERN='qml:|\.qml:[0-9]+|QML |ReferenceError|TypeError|is not installed|is not a type|Cannot assign'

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

# NOTE: only pushable pages are listed. The components (ChatDelegate,
# ChatContextMenu, MessageDelegate, Composer, ReferencedMessage) cannot load
# standalone by design (Menu root / required delegate properties); they are
# compiled and instantiated in context by the pages that own them
# (ChatListPage owns ChatDelegate + ChatContextMenu, ChatPage owns
# MessageDelegate + Composer), so a page load covers them.
PAGES=(
    nav/NavRail
    chats/ChatListPage
    chat/ChatPage
    chat/EmptyChatPage
    settings/SettingsPage
    settings/GeneralPage
    settings/AccountPage
    settings/PrivacyPage
    settings/NotificationsPage
    settings/StoragePage
    settings/AboutPage
    info/ContactInfoDrawer
    info/GroupInfoDrawer
    info/MediaGrid
    calls/CallsPage
    communities/CommunitiesPage
    updates/UpdatesPage
    media/MediaPage
    system/Notifier
)
for page in "${PAGES[@]}"; do
    [ -f "src/qml/$page.qml" ] || { fail "page missing: src/qml/$page.qml"; continue; }
done
[ "$failed" -ne 0 ] && exit 1

run main --smoke
for page in "${PAGES[@]}"; do
    run "$page" "--smoke-page=$page"
done
[ "$failed" -ne 0 ] && exit 1
echo "PASS [smoke-p1]: ${#PAGES[@]} P1 pages + main, zero QML warnings"
exit 0
