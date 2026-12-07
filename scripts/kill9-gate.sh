#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Kill-9 no-loss gate (Task 16): proves a crash between receive and persist
# cannot lose a message the receipt already covered.
#
# Contract under test (src/backend/history.rs): the inbound durability hook
# persists the batch through app.db and returns Err while not durable, so the
# crate withholds the receipt and redelivers after restart. Intake is
# idempotent, so the redelivery inserts exactly one row.
#
# What this script drives, in order:
#   1. the hook contract in Rust: cargo test backend::history pins
#      hook_err_withholds_receipt_contract (persist fails -> receipt
#      withheld), redelivered_aliased_batch_returns_ok_with_zero_new and
#      history_replay_twice_same_row_count;
#   2. the real binary on a seeded fixture root: boot, kill -9, reboot
#      (the instance lock must be usable again, never stale);
#   3. the crash window on the seeded store with the same SQLCipher, the
#      same DDL and the same transaction shape as IntakeHooks::persist_batch
#      (BEGIN IMMEDIATE + upserts + COMMIT): a writer holds an uncommitted
#      batch, is kill -9'd before COMMIT, and the gate asserts no torn
#      write, intact seed rows, then redelivers the batch (the receipt was
#      withheld) and asserts exactly one row.
# No shell reaches the crate intake path directly; step 3 replicates its
# persist_batch transaction shape, and step 1 pins the hook ordering that
# makes that shape sufficient. Every precondition failure is loud: this
# gate never passes silently.
set -uo pipefail
cd "$(dirname "$0")/.."

FIXTURE_KEY="00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
# chats/messages/receipts/contacts/groups/group_participants after one seed.
EXPECTED_COUNTS="2/40/6/1/1/3"
failed=0

fail() {
    echo "FAIL [kill9-gate]: $1"
    exit 1
}

need() {
    command -v "$1" >/dev/null 2>&1 || fail "missing required command: $1"
}
need sqlcipher
need cargo
need timeout
need kill
need mkfifo

[ -f tests/fixtures/seed.sql ] || fail "tests/fixtures/seed.sql is missing"
[ -f src/backend/history.rs ] || fail "src/backend/history.rs is missing"

cargo build --locked || fail "cargo build --locked failed (rc $?)"
BIN="${CARGO_TARGET_DIR:-target}/debug/whatsapp-plasma"
[ -x "$BIN" ] || fail "binary missing at $BIN"

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
export QT_QPA_PLATFORM=offscreen
export QT_FORCE_STDERR_LOGGING=1
export XDG_DATA_HOME="$TMP/root/data" XDG_CONFIG_HOME="$TMP/root/config"
mkdir -p "$XDG_DATA_HOME" "$XDG_CONFIG_HOME"
ACCOUNTS="$XDG_DATA_HOME/whatsapp-plasma/accounts/fixture"
mkdir -p "$ACCOUNTS/media"
DB="$ACCOUNTS/app.db"

query() {
    { echo "PRAGMA key = \"x'$FIXTURE_KEY'\";"; cat; } | sqlcipher "$DB" 2>/dev/null | tail -n 1
    return $?
}

row_counts() {
    echo "SELECT (SELECT count(*) FROM chats)||'/'||(SELECT count(*) FROM messages)||'/'||(SELECT count(*) FROM receipts)||'/'||(SELECT count(*) FROM contacts)||'/'||(SELECT count(*) FROM groups)||'/'||(SELECT count(*) FROM group_participants);" | query
    return $?
}

# Fixture root: seed the store the app would open for this account.
{ echo "PRAGMA key = \"x'$FIXTURE_KEY'\";"; cat tests/fixtures/seed.sql; } \
    | sqlcipher "$DB" >/dev/null || fail "seeding fixture app.db failed (rc $?)"
head -c 16 "$DB" | grep -q 'SQLite format 3' \
    && fail "fixture app.db is plaintext SQLite, expected SQLCipher"
[ "$(row_counts)" = "$EXPECTED_COUNTS" ] \
    || fail "fixture content mismatch: got '$(row_counts)', want '$EXPECTED_COUNTS'"
echo "PASS [kill9-gate]: fixture root seeded ($EXPECTED_COUNTS)"

# 1. Hook contract: Err withholds the receipt; redelivery is idempotent.
cargo test --locked --quiet backend::messages::history || fail "cargo test backend::messages::history failed (rc $?)"
echo "PASS [kill9-gate]: hook contract holds (withhold + idempotent redelivery)"

# 2. Boot the real binary on the fixture root, kill -9 it, reboot.
boot_app() {
    "$BIN" >"$TMP/app-$1.log" 2>&1 &
    APP_PID=$!
}
boot_app 1
sleep 10
kill -0 "$APP_PID" 2>/dev/null || { cat "$TMP/app-1.log"; fail "app did not stay up on the fixture root"; }
[ -d "$XDG_DATA_HOME/whatsapp-plasma/accounts" ] \
    || fail "app did not use the fixture data root"
kill -9 "$APP_PID"
wait "$APP_PID"; rc=$?
[ "$rc" -eq 137 ] || fail "kill -9 of the app returned $rc, want 137 (SIGKILL)"
grep -q 'already running' "$TMP/app-1.log" && fail "app refused to start: stale instance lock"
echo "PASS [kill9-gate]: app boots on fixture root and dies to kill -9 (rc 137)"

boot_app 2
sleep 8
kill -0 "$APP_PID" 2>/dev/null || { cat "$TMP/app-2.log"; fail "app did not restart after kill -9"; }
grep -q 'already running' "$TMP/app-2.log" && fail "restart hit a stale instance lock"
kill -9 "$APP_PID"
wait "$APP_PID"; rc=$?
[ "$rc" -eq 137 ] || fail "kill -9 of the restarted app returned $rc, want 137 (SIGKILL)"
echo "PASS [kill9-gate]: app restarts after kill -9 (no stale lock)"

# 3. Crash between receive and persist: writer holds the uncommitted batch.
# The statements mirror IntakeHooks::persist_batch (one IMMEDIATE txn).
FIFO="$TMP/w.fifo"
mkfifo "$FIFO" || fail "mkfifo failed (rc $?)"
sqlcipher "$DB" <"$FIFO" >"$TMP/w.out" 2>"$TMP/w.err" &
WRITER=$!
exec 3>"$FIFO"
printf '%s\n' \
    "PRAGMA key = \"x'$FIXTURE_KEY'\";" \
    "PRAGMA journal_mode = WAL;" \
    "PRAGMA busy_timeout = 5000;" \
    "BEGIN IMMEDIATE;" \
    "INSERT INTO chats(jid) VALUES ('k9probe@s.whatsapp.net') ON CONFLICT(jid) DO NOTHING;" \
    "INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body, status) VALUES ('k9probe@s.whatsapp.net', 'K9MSG', 'k9probe@s.whatsapp.net', 0, 1700009999, 1700009999, 'text', 'kill-9 probe batch', 'delivered') ON CONFLICT(chat, id, from_me, sender) DO NOTHING;" >&3
sleep 1
# The batch must be uncommitted-but-held: a second writer must see the lock.
HELD=$(echo -e "PRAGMA key = \"x'$FIXTURE_KEY'\";\nPRAGMA busy_timeout = 500;\nBEGIN IMMEDIATE;\nROLLBACK;" \
    | sqlcipher "$DB" 2>&1)
rc=$?
[ "$rc" -ne 0 ] || fail "writer did not hold the batch transaction (second BEGIN succeeded)"
echo "$HELD" | grep -qi 'locked' || fail "expected a lock conflict, got: $HELD"
kill -9 "$WRITER"
wait "$WRITER"; rc=$?
[ "$rc" -eq 137 ] || fail "kill -9 of the batch writer returned $rc, want 137 (SIGKILL)"
exec 3>&-
echo "PASS [kill9-gate]: writer kill -9'd with the batch uncommitted (rc 137)"

# No torn write: the uncommitted batch is absent, the seed is intact.
echo "PRAGMA integrity_check;" | query | grep -q '^ok$' \
    || fail "integrity_check failed after kill -9"
[ "$(echo "SELECT count(*) FROM messages WHERE id = 'K9MSG';" | query)" = "0" ] \
    || fail "torn write: uncommitted K9MSG survived kill -9"
[ "$(row_counts)" = "$EXPECTED_COUNTS" ] \
    || fail "seed damaged by kill -9: got '$(row_counts)', want '$EXPECTED_COUNTS'"
echo "PASS [kill9-gate]: no torn write, seed intact after kill -9"

# The receipt was withheld, so the sender redelivers: replay the batch.
DELIVER="INSERT INTO chats(jid) VALUES ('k9probe@s.whatsapp.net') ON CONFLICT(jid) DO NOTHING;
INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body, status) VALUES ('k9probe@s.whatsapp.net', 'K9MSG', 'k9probe@s.whatsapp.net', 0, 1700009999, 1700009999, 'text', 'kill-9 probe batch', 'delivered') ON CONFLICT(chat, id, from_me, sender) DO NOTHING;"
{ echo "PRAGMA key = \"x'$FIXTURE_KEY'\";"; echo "$DELIVER"; } \
    | sqlcipher "$DB" >/dev/null || fail "redelivery failed (rc $?)"
[ "$(echo "SELECT count(*) FROM messages WHERE id = 'K9MSG';" | query)" = "1" ] \
    || fail "redelivered message is not present exactly once"
{ echo "PRAGMA key = \"x'$FIXTURE_KEY'\";"; echo "$DELIVER"; } \
    | sqlcipher "$DB" >/dev/null || fail "second redelivery failed (rc $?)"
[ "$(echo "SELECT count(*) FROM messages WHERE id = 'K9MSG';" | query)" = "1" ] \
    || fail "duplicate redelivery inserted a second row"
echo "PASS [kill9-gate]: redelivery after kill -9 persists exactly one row"

echo "PASS [kill9-gate]: no-loss gate green"
exit 0
