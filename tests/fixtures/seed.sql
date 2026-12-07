# SPDX-License-Identifier: GPL-3.0-or-later
-- P1 fixture seed (Task 16): 2 chats, 40 messages, 1 group receipt set,
-- 1 contact. Schema v1 shape, DDL copied verbatim from
-- src/store/schema.rs (V2_SCHEMA) for the touched tables only.
--
-- Usage (callers prepend the SQLCipher key; this file stays key-free):
--   { echo "PRAGMA key = \"x'$KEY'\";"; cat tests/fixtures/seed.sql; } \
--     | sqlcipher "$DB"
-- The file is idempotent: every DML row uses INSERT ... ON CONFLICT
-- DO NOTHING, so applying it twice leaves identical row counts
-- (proven by tests/smoke-p1.sh).
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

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
CREATE TABLE IF NOT EXISTS receipts(
  chat TEXT NOT NULL,
  msg_id TEXT NOT NULL,
  participant TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'delivered',
  ts INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat, msg_id, participant)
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

-- Chat 1/2: DM with Alice (2 unread).
INSERT INTO chats(jid, kind, name, last_ts, unread) VALUES
  ('alice@s.whatsapp.net', 'dm', 'Alice', 1700001140, 2)
  ON CONFLICT(jid) DO NOTHING;
-- Chat 2/2: group Team Plasma (1 unread).
INSERT INTO chats(jid, kind, name, last_ts, unread) VALUES
  ('team@g.us', 'group', 'Team Plasma', 1700002340, 1)
  ON CONFLICT(jid) DO NOTHING;
INSERT INTO groups(jid, subject, description, owner, created) VALUES
  ('team@g.us', 'Team Plasma', 'P1 fixture group', 'me@s.whatsapp.net', 1700000000)
  ON CONFLICT(jid) DO NOTHING;
INSERT INTO group_participants(jid, member, role) VALUES
  ('team@g.us', 'me@s.whatsapp.net', 'admin'),
  ('team@g.us', 'alice@s.whatsapp.net', 'member'),
  ('team@g.us', 'bob@s.whatsapp.net', 'member')
  ON CONFLICT(jid, member) DO NOTHING;

-- Contact 1/1.
INSERT INTO contacts(jid, push_name, saved_name, about, is_on_wa) VALUES
  ('alice@s.whatsapp.net', 'Alice', 'Alice A.', 'P1 fixture contact', 1)
  ON CONFLICT(jid) DO NOTHING;

-- Messages 1-20/40: DM thread (odd rows from me, even rows from Alice).
INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body, status) VALUES
  ('alice@s.whatsapp.net', 'm001', 'me@s.whatsapp.net', 1, 1700000060, 1700000060, 'text', 'Fixture DM 1 hello Alice', 'read'),
  ('alice@s.whatsapp.net', 'm002', 'alice@s.whatsapp.net', 0, 1700000120, 1700000120, 'text', 'Fixture DM 2 hi there', 'delivered'),
  ('alice@s.whatsapp.net', 'm003', 'me@s.whatsapp.net', 1, 1700000180, 1700000180, 'text', 'Fixture DM 3 how are you', 'read'),
  ('alice@s.whatsapp.net', 'm004', 'alice@s.whatsapp.net', 0, 1700000240, 1700000240, 'text', 'Fixture DM 4 doing well', 'delivered'),
  ('alice@s.whatsapp.net', 'm005', 'me@s.whatsapp.net', 1, 1700000300, 1700000300, 'text', 'Fixture DM 5 great to hear', 'read'),
  ('alice@s.whatsapp.net', 'm006', 'alice@s.whatsapp.net', 0, 1700000360, 1700000360, 'text', 'Fixture DM 6 weekend plans', 'delivered'),
  ('alice@s.whatsapp.net', 'm007', 'me@s.whatsapp.net', 1, 1700000420, 1700000420, 'text', 'Fixture DM 7 hiking maybe', 'read'),
  ('alice@s.whatsapp.net', 'm008', 'alice@s.whatsapp.net', 0, 1700000480, 1700000480, 'text', 'Fixture DM 8 count me in', 'delivered'),
  ('alice@s.whatsapp.net', 'm009', 'me@s.whatsapp.net', 1, 1700000540, 1700000540, 'text', 'Fixture DM 9 bring water', 'read'),
  ('alice@s.whatsapp.net', 'm010', 'alice@s.whatsapp.net', 0, 1700000600, 1700000600, 'text', 'Fixture DM 10 will do', 'delivered'),
  ('alice@s.whatsapp.net', 'm011', 'me@s.whatsapp.net', 1, 1700000660, 1700000660, 'text', 'Fixture DM 11 see you at eight', 'read'),
  ('alice@s.whatsapp.net', 'm012', 'alice@s.whatsapp.net', 0, 1700000720, 1700000720, 'text', 'Fixture DM 12 eight works', 'delivered'),
  ('alice@s.whatsapp.net', 'm013', 'me@s.whatsapp.net', 1, 1700000780, 1700000780, 'text', 'Fixture DM 13 trailhead north', 'read'),
  ('alice@s.whatsapp.net', 'm014', 'alice@s.whatsapp.net', 0, 1700000840, 1700000840, 'text', 'Fixture DM 14 got it', 'delivered'),
  ('alice@s.whatsapp.net', 'm015', 'me@s.whatsapp.net', 1, 1700000900, 1700000900, 'text', 'Fixture DM 15 weather looks fine', 'read'),
  ('alice@s.whatsapp.net', 'm016', 'alice@s.whatsapp.net', 0, 1700000960, 1700000960, 'text', 'Fixture DM 16 fingers crossed', 'delivered'),
  ('alice@s.whatsapp.net', 'm017', 'me@s.whatsapp.net', 1, 1700001020, 1700001020, 'text', 'Fixture DM 17 packing now', 'read'),
  ('alice@s.whatsapp.net', 'm018', 'alice@s.whatsapp.net', 0, 1700001080, 1700001080, 'text', 'Fixture DM 18 see you soon', 'delivered'),
  ('alice@s.whatsapp.net', 'm019', 'me@s.whatsapp.net', 1, 1700001100, 1700001100, 'text', 'Fixture DM 19 leaving now', 'sent'),
  ('alice@s.whatsapp.net', 'm020', 'alice@s.whatsapp.net', 0, 1700001140, 1700001140, 'text', 'Fixture DM 20 unread one', 'delivered')
  ON CONFLICT(chat, id, from_me, sender) DO NOTHING;

-- Messages 21-40/40: group thread.
INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body, status) VALUES
  ('team@g.us', 'g001', 'alice@s.whatsapp.net', 0, 1700001200, 1700001200, 'text', 'Fixture group 1 kickoff', 'delivered'),
  ('team@g.us', 'g002', 'bob@s.whatsapp.net', 0, 1700001260, 1700001260, 'text', 'Fixture group 2 agenda', 'delivered'),
  ('team@g.us', 'g003', 'me@s.whatsapp.net', 1, 1700001320, 1700001320, 'text', 'Fixture group 3 notes link', 'read'),
  ('team@g.us', 'g004', 'alice@s.whatsapp.net', 0, 1700001380, 1700001380, 'text', 'Fixture group 4 reviewed', 'delivered'),
  ('team@g.us', 'g005', 'bob@s.whatsapp.net', 0, 1700001440, 1700001440, 'text', 'Fixture group 5 one question', 'delivered'),
  ('team@g.us', 'g006', 'me@s.whatsapp.net', 1, 1700001500, 1700001500, 'text', 'Fixture group 6 shoot', 'read'),
  ('team@g.us', 'g007', 'alice@s.whatsapp.net', 0, 1700001560, 1700001560, 'text', 'Fixture group 7 timeline', 'delivered'),
  ('team@g.us', 'g008', 'bob@s.whatsapp.net', 0, 1700001620, 1700001620, 'text', 'Fixture group 8 friday works', 'delivered'),
  ('team@g.us', 'g009', 'me@s.whatsapp.net', 1, 1700001680, 1700001680, 'text', 'Fixture group 9 locking friday', 'read'),
  ('team@g.us', 'g010', 'alice@s.whatsapp.net', 0, 1700001740, 1700001740, 'text', 'Fixture group 10 plus one', 'delivered'),
  ('team@g.us', 'g011', 'bob@s.whatsapp.net', 0, 1700001800, 1700001800, 'text', 'Fixture group 11 catering', 'delivered'),
  ('team@g.us', 'g012', 'me@s.whatsapp.net', 1, 1700001860, 1700001860, 'text', 'Fixture group 12 veggie option', 'read'),
  ('team@g.us', 'g013', 'alice@s.whatsapp.net', 0, 1700001920, 1700001920, 'text', 'Fixture group 13 noted', 'delivered'),
  ('team@g.us', 'g014', 'bob@s.whatsapp.net', 0, 1700001980, 1700001980, 'text', 'Fixture group 14 parking', 'delivered'),
  ('team@g.us', 'g015', 'me@s.whatsapp.net', 1, 1700002040, 1700002040, 'text', 'Fixture group 15 garage open', 'read'),
  ('team@g.us', 'g016', 'alice@s.whatsapp.net', 0, 1700002100, 1700002100, 'text', 'Fixture group 16 slides done', 'delivered'),
  ('team@g.us', 'g017', 'bob@s.whatsapp.net', 0, 1700002160, 1700002160, 'text', 'Fixture group 17 rehearsal', 'delivered'),
  ('team@g.us', 'g018', 'me@s.whatsapp.net', 1, 1700002220, 1700002220, 'text', 'Fixture group 18 ten am', 'read'),
  ('team@g.us', 'g019', 'alice@s.whatsapp.net', 0, 1700002280, 1700002280, 'text', 'Fixture group 19 see you there', 'delivered'),
  ('team@g.us', 'g020', 'bob@s.whatsapp.net', 0, 1700002340, 1700002340, 'text', 'Fixture group 20 unread one', 'delivered')
  ON CONFLICT(chat, id, from_me, sender) DO NOTHING;

-- Receipt set 1/1: group delivery/read marks on the first group messages.
INSERT INTO receipts(chat, msg_id, participant, kind, ts) VALUES
  ('team@g.us', 'g001', 'alice@s.whatsapp.net', 'delivered', 1700001210),
  ('team@g.us', 'g001', 'bob@s.whatsapp.net', 'delivered', 1700001215),
  ('team@g.us', 'g002', 'alice@s.whatsapp.net', 'read', 1700001270),
  ('team@g.us', 'g002', 'bob@s.whatsapp.net', 'read', 1700001275),
  ('team@g.us', 'g003', 'alice@s.whatsapp.net', 'delivered', 1700001330),
  ('team@g.us', 'g003', 'bob@s.whatsapp.net', 'delivered', 1700001335)
  ON CONFLICT(chat, msg_id, participant) DO NOTHING;
