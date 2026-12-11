// SPDX-License-Identifier: GPL-3.0-or-later
//! app.db schema v1 (P1 chats): full DDL for the §6 tables.

/// v2 DDL: every table in one idempotent batch (plus `settings`, owned by `mod.rs`).
pub const V2_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS account(
  id TEXT PRIMARY KEY,
  pn TEXT,
  lid TEXT,
  push_name TEXT,
  about TEXT,
  avatar_path TEXT,
  paired_at INTEGER
);
CREATE TABLE IF NOT EXISTS chats(
  jid TEXT PRIMARY KEY,
  kind TEXT NOT NULL DEFAULT 'dm',
  name TEXT NOT NULL DEFAULT '',
  avatar_id TEXT,
  last_msg_key TEXT,
  last_ts INTEGER NOT NULL DEFAULT 0,
  unread INTEGER NOT NULL DEFAULT 0,
  unread_mention INTEGER NOT NULL DEFAULT 0,
  pinned_ts INTEGER NOT NULL DEFAULT 0,
  muted_until INTEGER NOT NULL DEFAULT 0,
  archived INTEGER NOT NULL DEFAULT 0,
  locked INTEGER NOT NULL DEFAULT 0,
  favorite INTEGER NOT NULL DEFAULT 0,
  ephemeral_secs INTEGER,
  draft TEXT NOT NULL DEFAULT '',
  parent_community TEXT,
  read_only INTEGER NOT NULL DEFAULT 0,
  cleared_ts INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_chats_last_ts ON chats(last_ts);
CREATE TABLE IF NOT EXISTS messages(
  chat TEXT NOT NULL REFERENCES chats(jid) ON DELETE CASCADE,
  id TEXT NOT NULL,
  sender TEXT NOT NULL DEFAULT '',
  from_me INTEGER NOT NULL DEFAULT 0,
  ts INTEGER NOT NULL DEFAULT 0,
  server_ts INTEGER NOT NULL DEFAULT 0,
  kind TEXT NOT NULL DEFAULT 'text',
  body TEXT NOT NULL DEFAULT '',
  content_blob BLOB,
  quoted_chat TEXT,
  quoted_id TEXT,
  edited_ts INTEGER,
  revoked INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT 'delivered',
  starred INTEGER NOT NULL DEFAULT 0,
  view_once INTEGER NOT NULL DEFAULT 0,
  expires_at INTEGER,
  media_id TEXT REFERENCES media(id) ON DELETE SET NULL,
  PRIMARY KEY(chat, id, from_me, sender)
);
CREATE INDEX IF NOT EXISTS idx_messages_chat_ts ON messages(chat, ts);
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(body);
CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, body) VALUES (new.rowid, new.body);
END;
CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
  DELETE FROM messages_fts WHERE rowid = old.rowid;
END;
CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE ON messages BEGIN
  DELETE FROM messages_fts WHERE rowid = old.rowid;
  INSERT INTO messages_fts(rowid, body) VALUES (new.rowid, new.body);
END;
CREATE TABLE IF NOT EXISTS message_edits(
  chat TEXT NOT NULL,
  id TEXT NOT NULL,
  ts INTEGER NOT NULL DEFAULT 0,
  body TEXT NOT NULL DEFAULT '',
  PRIMARY KEY(chat, id, ts)
);
CREATE TABLE IF NOT EXISTS reactions(
  chat TEXT NOT NULL,
  msg_id TEXT NOT NULL,
  reactor TEXT NOT NULL,
  emoji TEXT NOT NULL DEFAULT '',
  ts INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat, msg_id, reactor)
);
CREATE TABLE IF NOT EXISTS receipts(
  chat TEXT NOT NULL,
  msg_id TEXT NOT NULL,
  participant TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'delivered',
  ts INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat, msg_id, participant)
);
CREATE TABLE IF NOT EXISTS poll_votes(
  chat TEXT NOT NULL,
  poll_id TEXT NOT NULL,
  voter TEXT NOT NULL,
  options_hash TEXT NOT NULL DEFAULT '',
  ts INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat, poll_id, voter)
);
CREATE TABLE IF NOT EXISTS event_responses(
  chat TEXT NOT NULL,
  event_id TEXT NOT NULL,
  participant TEXT NOT NULL,
  response TEXT NOT NULL DEFAULT '',
  ts INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat, event_id, participant)
);
CREATE TABLE IF NOT EXISTS media(
  id TEXT PRIMARY KEY,
  mime TEXT NOT NULL DEFAULT '',
  size INTEGER NOT NULL DEFAULT 0,
  sha256 BLOB,
  enc_sha256 BLOB,
  direct_path TEXT,
  media_key BLOB,
  local_path TEXT,
  thumb_blob BLOB,
  duration INTEGER,
  width INTEGER,
  height INTEGER,
  waveform BLOB,
  state TEXT NOT NULL DEFAULT 'pending'
);
CREATE TABLE IF NOT EXISTS contacts(
  jid TEXT PRIMARY KEY,
  push_name TEXT NOT NULL DEFAULT '',
  saved_name TEXT NOT NULL DEFAULT '',
  business_name TEXT NOT NULL DEFAULT '',
  about TEXT NOT NULL DEFAULT '',
  avatar_id TEXT,
  blocked INTEGER NOT NULL DEFAULT 0,
  is_on_wa INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS jid_alias(
  alias TEXT PRIMARY KEY,
  canonical TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS groups(
  jid TEXT PRIMARY KEY,
  subject TEXT NOT NULL DEFAULT '',
  description TEXT NOT NULL DEFAULT '',
  owner TEXT,
  created INTEGER NOT NULL DEFAULT 0,
  announce INTEGER NOT NULL DEFAULT 0,
  locked INTEGER NOT NULL DEFAULT 0,
  approval TEXT NOT NULL DEFAULT '',
  add_mode TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS group_participants(
  jid TEXT NOT NULL,
  member TEXT NOT NULL,
  role TEXT NOT NULL DEFAULT '',
  PRIMARY KEY(jid, member)
);
CREATE TABLE IF NOT EXISTS labels(
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL DEFAULT '',
  color TEXT NOT NULL DEFAULT '',
  deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS chat_labels(
  chat TEXT NOT NULL,
  label TEXT NOT NULL,
  PRIMARY KEY(chat, label)
);
CREATE TABLE IF NOT EXISTS message_labels(
  chat TEXT NOT NULL,
  msg_id TEXT NOT NULL,
  label TEXT NOT NULL,
  PRIMARY KEY(chat, msg_id, label)
);
CREATE TABLE IF NOT EXISTS status_items(
  id TEXT PRIMARY KEY,
  author TEXT NOT NULL DEFAULT '',
  ts INTEGER NOT NULL DEFAULT 0,
  expires INTEGER NOT NULL DEFAULT 0,
  media_id TEXT REFERENCES media(id) ON DELETE SET NULL,
  viewed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS newsletters(
  jid TEXT PRIMARY KEY,
  name TEXT NOT NULL DEFAULT '',
  role TEXT NOT NULL DEFAULT '',
  muted INTEGER NOT NULL DEFAULT 0,
  subscribers INTEGER NOT NULL DEFAULT 0,
  description TEXT NOT NULL DEFAULT '',
  avatar_id TEXT
);
CREATE TABLE IF NOT EXISTS calls(
  id TEXT PRIMARY KEY,
  peer TEXT NOT NULL DEFAULT '',
  \"group\" TEXT,
  video INTEGER NOT NULL DEFAULT 0,
  direction TEXT NOT NULL DEFAULT '',
  outcome TEXT NOT NULL DEFAULT '',
  started INTEGER NOT NULL DEFAULT 0,
  duration INTEGER NOT NULL DEFAULT 0
);
";

/// v3 delta: cached profile-picture paths beside the server picture ids
/// (Task 5). Applied once by the migration runner; `V2_SCHEMA` stays frozen
/// for the v2 table-shape test above.
pub const V3_DELTA: &str = "
ALTER TABLE chats ADD COLUMN avatar_path TEXT;
ALTER TABLE contacts ADD COLUMN avatar_path TEXT;
";

/// v4 delta (F2a item 4, open-chat performance): the Starred page's
/// `starred = 1` filter gets a partial index (it used to full-scan
/// `messages`), and `jid_alias(canonical)` gets an index for the
/// LID∼PN reverse lookups. `IF NOT EXISTS` keeps re-runs idempotent.
pub const V4_DELTA: &str = "
CREATE INDEX IF NOT EXISTS idx_messages_starred ON messages(ts DESC) WHERE starred = 1;
CREATE INDEX IF NOT EXISTS idx_jid_alias_canonical ON jid_alias(canonical);
";

/// v5 delta (Task 22, wave-4 core): status/newsletter/privacy/scheduled/
/// business caches for the wave-4 domains. Newsletter messages reuse the
/// existing `chats`/`messages` tables (chat `kind = 'newsletter'`); the
/// `newsletters` table itself pre-dates v5, so only its new columns land
/// here as `ALTER`s. Every statement is idempotent under the version gate.
pub const V5_DELTA: &str = "
CREATE TABLE IF NOT EXISTS statuses(
  status_id TEXT PRIMARY KEY,
  sender_jid TEXT NOT NULL DEFAULT '',
  ts_ms INTEGER NOT NULL DEFAULT 0,
  kind TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL DEFAULT '',
  media_id TEXT,
  privacy TEXT NOT NULL DEFAULT '',
  revoked INTEGER NOT NULL DEFAULT 0,
  expired INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS status_mutes(
  jid TEXT PRIMARY KEY
);
ALTER TABLE newsletters ADD COLUMN invite_code TEXT;
ALTER TABLE newsletters ADD COLUMN picture_id TEXT;
CREATE TABLE IF NOT EXISTS blocked(
  jid TEXT PRIMARY KEY,
  ts_ms INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS privacy_cache(
  category TEXT PRIMARY KEY,
  value TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS scheduled_local(
  id TEXT PRIMARY KEY,
  chat TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL DEFAULT '',
  quoted_id TEXT,
  due_ts_ms INTEGER NOT NULL DEFAULT 0,
  done INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS quick_replies(
  id TEXT PRIMARY KEY,
  shortcut TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS business_profiles(
  jid TEXT PRIMARY KEY,
  name TEXT NOT NULL DEFAULT '',
  description TEXT NOT NULL DEFAULT '',
  cover_id TEXT
);
CREATE TABLE IF NOT EXISTS catalog_products(
  id TEXT PRIMARY KEY,
  jid TEXT NOT NULL DEFAULT '',
  title TEXT NOT NULL DEFAULT '',
  price_text TEXT NOT NULL DEFAULT '',
  image_url TEXT
);
CREATE TABLE IF NOT EXISTS settings_kv(
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL DEFAULT ''
);
";

/// v6 delta (M-I3/F5b intake tombstones): chats the user deleted stay
/// remembered so a stale history-sync replay cannot resurrect them.
/// `deleted_ts` is the wall-clock second of [`super::chats::delete_chat_row`];
/// intake rows at or before it are skipped (see `chat_intake_blocked`).
/// `CREATE TABLE IF NOT EXISTS` keeps re-runs idempotent.
pub const V6_DELTA: &str = "
CREATE TABLE IF NOT EXISTS deleted_chats(
  jid TEXT PRIMARY KEY,
  deleted_ts INTEGER NOT NULL DEFAULT 0
);
";

/// V7a delta (Task 5, WN `message_receipts`): receipts are per
/// `(chat, msg_id, participant, kind)` — `sent`/`delivered`/`read`/
/// `played` no longer overwrite each other — and `ts` keeps the
/// earliest sighting (`MIN(ts)`) so a late replay cannot erase the
/// delivered instant. The rebuild copies every v6 row (grouped by the
/// new key with `MIN(ts)`), so no receipt is lost.
pub const V7A_DELTA: &str = "
CREATE TABLE receipts_v7(
  chat TEXT NOT NULL,
  msg_id TEXT NOT NULL,
  participant TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'delivered',
  ts INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat, msg_id, participant, kind)
);
INSERT OR IGNORE INTO receipts_v7(chat, msg_id, participant, kind, ts)
  SELECT chat, msg_id, participant, kind, MIN(ts) FROM receipts
  GROUP BY chat, msg_id, participant, kind;
DROP TABLE receipts;
ALTER TABLE receipts_v7 RENAME TO receipts;
";

/// V7b delta (Task 6, WN `offline_receipts`/`audio_played_pending`):
/// durable evidence for a receipt (or a played observation) that lands
/// before its message row exists. Applied by the insert that creates
/// the row; pruned at 7 days / a 4096-row cap (see `messages.rs`).
pub const V7B_DELTA: &str = "
CREATE TABLE IF NOT EXISTS offline_receipts(
  chat TEXT NOT NULL,
  msg_id TEXT NOT NULL,
  participant TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'delivered',
  ts INTEGER NOT NULL DEFAULT 0,
  received_ts INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat, msg_id, participant, kind)
);
CREATE TABLE IF NOT EXISTS audio_played_pending(
  chat TEXT NOT NULL,
  msg_id TEXT NOT NULL,
  author TEXT NOT NULL DEFAULT '',
  received_ts INTEGER NOT NULL DEFAULT 0,
  ambiguous INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat, msg_id, author)
);
";

/// V7c delta (Task 7, WN `read_boundary_ms`/`read_boundary_ids` +
/// seen-flags): the self-read watermark and its explicit extra ids,
/// plus `*_seen` flags recording that mute/archive/unread state came
/// from a live write, so a stale history snapshot replaying later
/// (`overwrite:false` in WN) never overwrites it.
pub const V7C_DELTA: &str = "
ALTER TABLE chats ADD COLUMN read_boundary_ts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chats ADD COLUMN read_boundary_ids TEXT;
ALTER TABLE chats ADD COLUMN mute_seen INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chats ADD COLUMN archive_seen INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chats ADD COLUMN unread_seen INTEGER NOT NULL DEFAULT 0;
";

/// V8 delta (Task 8, WN `fts.rs`): a persisted `arrival_id` per message
/// (copied from `rowid` at insert by the combined insert trigger) gives
/// stable pagination order that survives `VACUUM`, which rewrites
/// rowids. The FTS index is rebuilt as external content keyed by
/// `arrival_id` (`content_rowid='arrival_id'`), so the mapping is the
/// persisted column itself and a VACUUM keeps it valid; the insert
/// trigger assigns `arrival_id` and indexes the row in one body, the
/// update trigger is `UPDATE OF body` only (the arrival assignment
/// must not fire it), and deletes use the FTS5 `'delete'` command.
pub const V8_DELTA: &str = "
ALTER TABLE messages ADD COLUMN arrival_id INTEGER;
DROP TRIGGER IF EXISTS messages_ai;
DROP TRIGGER IF EXISTS messages_ad;
DROP TRIGGER IF EXISTS messages_au;
UPDATE messages SET arrival_id = rowid;
CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_arrival_id ON messages(arrival_id);
DROP TABLE IF EXISTS messages_fts;
CREATE VIRTUAL TABLE messages_fts USING fts5(body, content='messages', content_rowid='arrival_id');
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
  UPDATE messages SET arrival_id = new.rowid WHERE rowid = new.rowid;
  INSERT INTO messages_fts(rowid, body) SELECT arrival_id, body FROM messages WHERE rowid = new.rowid;
END;
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, body) VALUES ('delete', old.arrival_id, old.body);
END;
CREATE TRIGGER messages_au AFTER UPDATE OF body ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, body) VALUES ('delete', old.arrival_id, old.body);
  INSERT INTO messages_fts(rowid, body) VALUES (new.arrival_id, new.body);
END;
INSERT INTO messages_fts(messages_fts) VALUES ('rebuild');
";

/// V9 delta (Task 9): list-store primitives — manual unread marker
/// flag, per-message pin timestamp (30-day cap enforced on read in
/// `messages::pinned_messages`), business collection grouping, and a
/// `calls(started)` index for history windows.
pub const V9_DELTA: &str = "
ALTER TABLE chats ADD COLUMN unread_marked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN pinned_ts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE catalog_products ADD COLUMN collection TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS idx_calls_started ON calls(started DESC);
CREATE INDEX IF NOT EXISTS idx_messages_pinned ON messages(pinned_ts DESC) WHERE pinned_ts > 0;
";

/// V10 delta (T30): the peer's Meta username on `contacts`
/// (reported by `get_user_info`; empty = unknown/cleared).
pub const V10_DELTA: &str = "
ALTER TABLE contacts ADD COLUMN username TEXT NOT NULL DEFAULT '';
";

/// Every table `V2_SCHEMA` must create (checked by `schema_v1_creates_all_tables`).
pub const V2_TABLES: &[&str] = &[
    "account",
    "chats",
    "messages",
    "messages_fts",
    "message_edits",
    "reactions",
    "receipts",
    "poll_votes",
    "event_responses",
    "media",
    "contacts",
    "jid_alias",
    "groups",
    "group_participants",
    "labels",
    "chat_labels",
    "message_labels",
    "status_items",
    "newsletters",
    "calls",
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn messages_update_delete_keeps_fts_consistent() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        conn.execute("INSERT INTO chats(jid) VALUES ('c@s.whatsapp.net')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO messages(chat, id, sender, from_me, body) VALUES ('c@s.whatsapp.net', 'm1', 's', 0, 'hello zebra world')",
            [],
        )
        .unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM messages_fts WHERE messages_fts MATCH 'zebra'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        conn.execute(
            "UPDATE messages SET body = 'goodbye world' WHERE chat = 'c@s.whatsapp.net' AND id = 'm1'",
            [],
        )
        .unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM messages_fts WHERE messages_fts MATCH 'zebra'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM messages_fts WHERE messages_fts MATCH 'goodbye'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        conn.execute(
            "DELETE FROM messages WHERE chat = 'c@s.whatsapp.net' AND id = 'm1'",
            [],
        )
        .unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM messages_fts WHERE messages_fts MATCH 'goodbye'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn schema_v1_creates_all_tables() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let names: HashSet<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for t in V2_TABLES {
            assert!(names.contains(*t), "missing table {t}");
        }
    }
}
