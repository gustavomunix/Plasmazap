// SPDX-License-Identifier: GPL-3.0-or-later
//! `messages` rows and idempotent keyed inserts.

use rusqlite::Connection;

/// One row of `messages` (§6). Key: `(chat, id, from_me, sender)`.
#[derive(Debug, Clone, Default)]
pub struct MessageRow {
    pub chat: String,
    pub id: String,
    pub sender: String,
    pub from_me: bool,
    pub ts: i64,
    pub server_ts: i64,
    pub kind: String,
    pub body: String,
    pub content_blob: Option<Vec<u8>>,
    pub quoted_chat: Option<String>,
    pub quoted_id: Option<String>,
    pub edited_ts: Option<i64>,
    pub revoked: bool,
    pub status: String,
    pub starred: bool,
    pub view_once: bool,
    pub expires_at: Option<i64>,
    pub media_id: Option<String>,
}

/// Insert `msg` under its canonical chat; `true` = inserted, `false` =
/// duplicate key (or, on unexpected storage errors, not persisted).
/// The parent chat row is created as a stub when missing so the `chats`
/// foreign key always holds.
pub fn upsert_message(conn: &Connection, msg: &MessageRow) -> bool {
    let chat = super::chats::resolve_canonical(conn, &msg.chat);
    if let Err(e) =
        conn.execute("INSERT INTO chats(jid) VALUES (?1) ON CONFLICT(jid) DO NOTHING", [&chat])
    {
        log::warn!("upsert_message stub chat failed for {chat}: {e}");
        return false;
    }
    match conn.execute(
        "INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body,
            content_blob, quoted_chat, quoted_id, edited_ts, revoked, status,
            starred, view_once, expires_at, media_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(chat, id, from_me, sender) DO NOTHING",
        rusqlite::params![
            chat,
            msg.id,
            msg.sender,
            msg.from_me,
            msg.ts,
            msg.server_ts,
            msg.kind,
            msg.body,
            msg.content_blob,
            msg.quoted_chat,
            msg.quoted_id,
            msg.edited_ts,
            msg.revoked,
            msg.status,
            msg.starred,
            msg.view_once,
            msg.expires_at,
            msg.media_id,
        ],
    ) {
        Ok(n) => n == 1,
        Err(e) => {
            log::warn!("upsert_message failed for {}:{}: {e}", chat, msg.id);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn msg(id: &str) -> MessageRow {
        MessageRow {
            chat: "chat1@s.whatsapp.net".to_string(),
            id: id.to_string(),
            sender: "other@s.whatsapp.net".to_string(),
            ts: 1,
            ..Default::default()
        }
    }

    #[test]
    fn upsert_message_twice_inserts_once() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(&conn, &msg("m1")));
        assert!(!upsert_message(&conn, &msg("m1")));
        let n: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn messages_table_exists() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'messages'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }
}
