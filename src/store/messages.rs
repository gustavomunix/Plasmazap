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
/// foreign key always holds. Every attempt also advances the chat row:
/// `last_ts` tracks the newest seen timestamp (monotonic `max`, so replays
/// are idempotent) and `unread` grows by one per newly inserted inbound
/// (non-`from_me`) message — duplicates never double-count.
pub fn upsert_message(conn: &Connection, msg: &MessageRow) -> bool {
    let chat = super::chats::resolve_canonical(conn, &msg.chat);
    let sender = super::chats::resolve_canonical(conn, &msg.sender);
    if let Err(e) = conn.execute(
        "INSERT INTO chats(jid) VALUES (?1) ON CONFLICT(jid) DO NOTHING",
        [&chat],
    ) {
        log::warn!("upsert_message stub chat failed for {chat}: {e}");
        return false;
    }
    let inserted = match conn.execute(
        "INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body,
            content_blob, quoted_chat, quoted_id, edited_ts, revoked, status,
            starred, view_once, expires_at, media_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(chat, id, from_me, sender) DO NOTHING",
        rusqlite::params![
            chat,
            msg.id,
            sender,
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
            return false;
        }
    };
    touch_chat_for_message(conn, &chat, msg.ts, inserted && !msg.from_me);
    inserted
}

/// Advance the chat row for one message intake: `last_ts` is the newest seen
/// timestamp, `unread` grows only for newly inserted inbound messages.
fn touch_chat_for_message(conn: &Connection, chat: &str, ts: i64, count_unread: bool) {
    if let Err(e) = conn.execute(
        "UPDATE chats SET last_ts = max(last_ts, ?2), unread = unread + ?3 WHERE jid = ?1",
        rusqlite::params![chat, ts, if count_unread { 1 } else { 0 }],
    ) {
        log::warn!("touch_chat_for_message failed for {chat}: {e}");
    }
}

/// Fill `chats.name` from a sender display name (push name) when it is still
/// empty, so the chat list does not show a raw JID while a name is known.
/// Only direct-message chats take the sender's name — group/newsletter chats
/// keep their subject (empty until history sync or a subject change provides
/// one). Never overwrites an existing name.
///
/// Delegates to the ranked name chain ([`super::names::note_push_name`]): an
/// empty or phone-fallback DM name takes the push name, a real name never
/// loses to it, and the push name is also recorded on the contact row.
pub fn ensure_chat_name(conn: &Connection, jid: &str, name: &str) {
    super::names::note_push_name(conn, jid, name);
}

/// `messages` columns in row-mapping order.
pub const MESSAGE_COLS: &str = "chat, id, sender, from_me, ts, server_ts, kind, body,
    content_blob, quoted_chat, quoted_id, edited_ts, revoked, status,
    starred, view_once, expires_at, media_id";

/// Same columns qualified for the `m` alias in FTS joins.
pub const MESSAGE_COLS_M: &str = "m.chat, m.id, m.sender, m.from_me, m.ts, m.server_ts,
    m.kind, m.body, m.content_blob, m.quoted_chat, m.quoted_id, m.edited_ts,
    m.revoked, m.status, m.starred, m.view_once, m.expires_at, m.media_id";

fn row_to_message(r: &rusqlite::Row<'_>) -> Result<MessageRow, rusqlite::Error> {
    Ok(MessageRow {
        chat: r.get(0)?,
        id: r.get(1)?,
        sender: r.get(2)?,
        from_me: r.get(3)?,
        ts: r.get(4)?,
        server_ts: r.get(5)?,
        kind: r.get(6)?,
        body: r.get(7)?,
        content_blob: r.get(8)?,
        quoted_chat: r.get(9)?,
        quoted_id: r.get(10)?,
        edited_ts: r.get(11)?,
        revoked: r.get(12)?,
        status: r.get(13)?,
        starred: r.get(14)?,
        view_once: r.get(15)?,
        expires_at: r.get(16)?,
        media_id: r.get(17)?,
    })
}

/// Newest-first message window ending before `before_ts` (exclusive).
/// Storage errors yield an empty window and a warning.
pub fn page_messages(conn: &Connection, chat: &str, before_ts: i64, limit: i64) -> Vec<MessageRow> {
    let sql = format!(
        "SELECT {MESSAGE_COLS} FROM messages WHERE chat = ?1 AND ts < ?2
         ORDER BY ts DESC, rowid DESC LIMIT ?3"
    );
    match conn.prepare(&sql).and_then(|mut q| {
        q.query_map((chat, before_ts, limit), row_to_message)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("page_messages failed for {chat}: {e}");
            Vec::new()
        }
    }
}

/// Record a delivery/read receipt; later writes for the same
/// `(chat, msg_id, participant)` overwrite earlier ones.
pub fn set_receipt(
    conn: &Connection,
    chat: &str,
    msg_id: &str,
    participant: &str,
    kind: &str,
    ts: i64,
) {
    if let Err(e) = conn.execute(
        "INSERT INTO receipts(chat, msg_id, participant, kind, ts)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(chat, msg_id, participant) DO UPDATE SET
           kind = excluded.kind, ts = excluded.ts",
        (chat, msg_id, participant, kind, ts),
    ) {
        log::warn!("set_receipt failed for {chat}:{msg_id}: {e}");
    }
}

/// Full-text search over message bodies (FTS5), newest first, capped at 50.
/// `query` is passed to FTS5 `MATCH` verbatim (plain tokens from the UI).
pub fn search_messages(conn: &Connection, query: &str) -> Vec<MessageRow> {
    let sql = format!(
        "SELECT {MESSAGE_COLS_M} FROM messages_fts
         JOIN messages m ON m.rowid = messages_fts.rowid
         WHERE messages_fts MATCH ?1 ORDER BY rank LIMIT 50"
    );
    match conn.prepare(&sql).and_then(|mut q| {
        q.query_map([query], row_to_message)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("search_messages failed: {e}");
            Vec::new()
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

    fn chat_meta(conn: &Connection, jid: &str) -> (i64, i64, String) {
        conn.query_row(
            "SELECT last_ts, unread, name FROM chats WHERE jid = ?1",
            [jid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    #[test]
    fn upsert_message_advances_last_ts_and_unread() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Inbound message: last_ts set, unread grows.
        let mut m1 = msg("m1");
        m1.ts = 100;
        assert!(upsert_message(&conn, &m1));
        assert_eq!(
            chat_meta(&conn, "chat1@s.whatsapp.net"),
            (100, 1, String::new())
        );
        // Own message: last_ts advances, unread does not.
        let mut m2 = msg("m2");
        m2.ts = 200;
        m2.from_me = true;
        assert!(upsert_message(&conn, &m2));
        assert_eq!(
            chat_meta(&conn, "chat1@s.whatsapp.net"),
            (200, 1, String::new())
        );
        // Redelivered duplicate: nothing moves (idempotent intake).
        assert!(!upsert_message(&conn, &m1));
        assert_eq!(
            chat_meta(&conn, "chat1@s.whatsapp.net"),
            (200, 1, String::new())
        );
        // Older message: unread still grows, last_ts stays at the max.
        let mut m3 = msg("m3");
        m3.ts = 50;
        assert!(upsert_message(&conn, &m3));
        assert_eq!(
            chat_meta(&conn, "chat1@s.whatsapp.net"),
            (200, 2, String::new())
        );
    }

    #[test]
    fn ensure_chat_name_fills_empty_dm_only() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(&conn, &msg("m1")));
        // Empty DM name takes the sender's push name…
        super::ensure_chat_name(&conn, "chat1@s.whatsapp.net", "Ann");
        assert_eq!(chat_meta(&conn, "chat1@s.whatsapp.net").2, "Ann");
        // …but an existing name is never overwritten.
        super::ensure_chat_name(&conn, "chat1@s.whatsapp.net", "Annie");
        assert_eq!(chat_meta(&conn, "chat1@s.whatsapp.net").2, "Ann");
        // Group rows never take a member's push name.
        let mut g = msg("g1");
        g.chat = "group@g.us".to_string();
        g.sender = "member@s.whatsapp.net".to_string();
        assert!(upsert_message(&conn, &g));
        super::ensure_chat_name(&conn, "group@g.us", "Bob");
        assert_eq!(chat_meta(&conn, "group@g.us").2, "");
        // Blank names change nothing and create no chat row.
        super::ensure_chat_name(&conn, "nobody@s.whatsapp.net", "   ");
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM chats WHERE jid = 'nobody@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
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
    fn page_messages_windows() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for ts in 1..=30 {
            let mut m = msg("m");
            m.id = format!("m{ts}");
            m.ts = ts;
            assert!(upsert_message(&conn, &m));
        }
        let first = page_messages(&conn, "chat1@s.whatsapp.net", i64::MAX, 20);
        assert_eq!(first.len(), 20);
        assert_eq!(first[0].ts, 30);
        assert_eq!(first[19].ts, 11);
        let second = page_messages(&conn, "chat1@s.whatsapp.net", 11, 20);
        assert_eq!(second.len(), 10);
        assert_eq!(second[0].ts, 10);
        assert_eq!(second[9].ts, 1);
        let ids: std::collections::HashSet<&str> =
            first.iter().chain(&second).map(|m| m.id.as_str()).collect();
        assert_eq!(ids.len(), 30);
    }

    #[test]
    fn fts_finds_body() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for (id, body) in [
            ("m1", "see you at noon"),
            ("m2", "pineapple pizza debate"),
            ("m3", "noon meeting moved"),
        ] {
            let mut m = msg(id);
            m.body = body.to_string();
            m.ts = 1;
            assert!(upsert_message(&conn, &m));
        }
        let mut got = search_messages(&conn, "noon");
        got.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(
            got.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
            ["m1", "m3"]
        );
        assert!(
            search_messages(&conn, "pineapple")
                .iter()
                .any(|m| m.id == "m2")
        );
        assert!(search_messages(&conn, "zebra").is_empty());
    }

    #[test]
    fn receipt_upsert_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(&conn, &msg("m1")));
        set_receipt(&conn, "chat1@s.whatsapp.net", "m1", "peer", "delivered", 10);
        set_receipt(&conn, "chat1@s.whatsapp.net", "m1", "peer", "read", 20);
        let (n, kind, ts): (i64, String, i64) = conn
            .query_row("SELECT count(*), kind, ts FROM receipts", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!((n, kind.as_str(), ts), (1, "read", 20));
    }

    #[test]
    fn sender_stored_canonical() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // First sighting over LID fixes the canonical form; a later PN
        // sender naming the same person is stored canonicalised.
        let mut first = msg("m1");
        first.sender = "5511999999999@lid".to_string();
        assert!(upsert_message(&conn, &first));
        let mut second = msg("m2");
        second.sender = "5511999999999@s.whatsapp.net".to_string();
        assert!(upsert_message(&conn, &second));
        let mut senders: Vec<String> = conn
            .prepare("SELECT DISTINCT sender FROM messages")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        senders.sort();
        assert_eq!(senders, ["5511999999999@lid"]);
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
