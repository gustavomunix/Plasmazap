// SPDX-License-Identifier: GPL-3.0-or-later
//! Newsletter cache (Task 25): rows for the `newsletters` table
//! (schema v2, extended by v5). Newsletter *messages* reuse the
//! `chats`/`messages` tables (chat `kind = 'newsletter'`); the backend
//! (`backend::newsletter`) owns their translation.

use rusqlite::Connection;

/// Table holding followed/owned newsletters.
pub const TABLE: &str = "newsletters";

/// One `newsletters` row.
#[derive(Debug, Clone, PartialEq)]
pub struct NewsletterRow {
    pub jid: String,
    pub name: String,
    pub description: String,
    pub invite_code: Option<String>,
    pub subscribers: i64,
    pub picture_id: Option<String>,
    pub role: String,
}

fn row_to_newsletter(r: &rusqlite::Row<'_>) -> rusqlite::Result<NewsletterRow> {
    Ok(NewsletterRow {
        jid: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        invite_code: r.get(3)?,
        subscribers: r.get(4)?,
        picture_id: r.get(5)?,
        role: r.get(6)?,
    })
}

const NEWSLETTER_COLS: &str = "jid, name, description, invite_code, subscribers, picture_id, role";

/// Insert or refresh one `newsletters` row. Only the cache row moves;
/// the matching `chats` row is [`ensure_newsletter_chat`]'s job.
pub fn upsert_newsletter(conn: &Connection, row: &NewsletterRow) {
    let out = conn.execute(
        "INSERT INTO newsletters(jid, name, description, invite_code, subscribers, picture_id, role)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(jid) DO UPDATE SET
           name = excluded.name,
           description = excluded.description,
           invite_code = excluded.invite_code,
           subscribers = excluded.subscribers,
           picture_id = excluded.picture_id,
           role = excluded.role",
        rusqlite::params![
            row.jid,
            row.name,
            row.description,
            row.invite_code,
            row.subscribers,
            row.picture_id,
            row.role,
        ],
    );
    if let Err(e) = out {
        log::warn!("upsert_newsletter failed for {}: {e}", row.jid);
    }
}

/// One cached newsletter by (canonical) JID, when known.
pub fn get_newsletter(conn: &Connection, jid: &str) -> Option<NewsletterRow> {
    let canon = super::chats::resolve_canonical(conn, jid);
    conn.query_row(
        &format!("SELECT {NEWSLETTER_COLS} FROM newsletters WHERE jid = ?1"),
        [&canon],
        row_to_newsletter,
    )
    .ok()
}

/// Every cached newsletter, name-sorted (case-insensitive) so the bridge
/// model's reload and this query agree on a default order.
pub fn list_newsletters(conn: &Connection) -> Vec<NewsletterRow> {
    let sql = format!(
        "SELECT {NEWSLETTER_COLS} FROM newsletters ORDER BY name COLLATE NOCASE ASC, jid ASC"
    );
    match conn.prepare_cached(&sql).and_then(|mut q| {
        q.query_map([], row_to_newsletter)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("list_newsletters failed: {e}");
            Vec::new()
        }
    }
}

/// Remove a newsletter everywhere: cache row, timeline messages and the
/// `chats` row (the chat-list entry goes with the unfollow). Returns
/// `true` when a cache row existed. Messages go first so no row ever
/// references a missing chat even without FK enforcement.
pub fn delete_newsletter(conn: &Connection, jid: &str) -> bool {
    let canon = super::chats::resolve_canonical(conn, jid);
    let existed = matches!(
        conn.query_row(
            "SELECT 1 FROM newsletters WHERE jid = ?1",
            [&canon],
            |_| Ok(())
        ),
        Ok(())
    );
    for sql in [
        "DELETE FROM messages WHERE chat = ?1",
        "DELETE FROM newsletters WHERE jid = ?1",
        "DELETE FROM chats WHERE jid = ?1",
    ] {
        if let Err(e) = conn.execute(sql, [&canon]) {
            log::warn!("delete_newsletter {sql} failed for {canon}: {e}");
        }
    }
    existed
}

/// Ensure the `chats` row for a newsletter exists with
/// `kind = 'newsletter'`: created when missing, kind-corrected when a
/// stub landed first (a live message can arrive before any metadata),
/// and renamed only from a non-empty `name`. Activity columns
/// (`last_ts`, `unread`, …) are never touched.
pub fn ensure_newsletter_chat(conn: &Connection, jid: &str, name: &str) {
    let canon = super::chats::resolve_canonical(conn, jid);
    let out = conn.execute(
        "INSERT INTO chats(jid, kind, name) VALUES (?1, 'newsletter', ?2)
         ON CONFLICT(jid) DO UPDATE SET
           kind = 'newsletter',
           name = CASE WHEN excluded.name <> '' THEN excluded.name ELSE chats.name END",
        rusqlite::params![canon, name],
    );
    if let Err(e) = out {
        log::warn!("ensure_newsletter_chat failed for {canon}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn open() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, conn)
    }

    fn row(jid: &str) -> NewsletterRow {
        NewsletterRow {
            jid: jid.into(),
            name: "Daily Wire".into(),
            description: "News channel".into(),
            invite_code: Some("AbCdEf".into()),
            subscribers: 42,
            picture_id: Some("/v/t61.0-24/pic.enc".into()),
            role: "subscriber".into(),
        }
    }

    #[test]
    fn upsert_get_list_roundtrip_and_update() {
        let (_dir, conn) = open();
        upsert_newsletter(&conn, &row("111@newsletter"));
        let got = get_newsletter(&conn, "111@newsletter").expect("row");
        assert_eq!(got.name, "Daily Wire");
        assert_eq!(got.description, "News channel");
        assert_eq!(got.invite_code.as_deref(), Some("AbCdEf"));
        assert_eq!(got.subscribers, 42);
        assert_eq!(got.picture_id.as_deref(), Some("/v/t61.0-24/pic.enc"));
        assert_eq!(got.role, "subscriber");

        // Re-upsert updates in place (no duplicate, fields move).
        let mut newer = row("111@newsletter");
        newer.name = "Daily Wire XL".into();
        newer.subscribers = 100;
        newer.role = "admin".into();
        upsert_newsletter(&conn, &newer);
        let all = list_newsletters(&conn);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "Daily Wire XL");
        assert_eq!(all[0].subscribers, 100);
        assert_eq!(all[0].role, "admin");

        assert!(get_newsletter(&conn, "404@newsletter").is_none());
    }

    #[test]
    fn ensure_newsletter_chat_kinds_and_preserves_activity() {
        let (_dir, conn) = open();
        ensure_newsletter_chat(&conn, "111@newsletter", "Daily Wire");
        let (kind, name): (String, String) = conn
            .query_row(
                "SELECT kind, name FROM chats WHERE jid = '111@newsletter'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(kind, "newsletter");
        assert_eq!(name, "Daily Wire");

        // Activity recorded after ensure survives a later re-ensure, and an
        // empty name never blanks the known one.
        conn.execute(
            "UPDATE chats SET last_ts = 77, unread = 3 WHERE jid = '111@newsletter'",
            [],
        )
        .unwrap();
        ensure_newsletter_chat(&conn, "111@newsletter", "");
        let (kind, name, last_ts, unread): (String, String, i64, i64) = conn
            .query_row(
                "SELECT kind, name, last_ts, unread FROM chats WHERE jid = '111@newsletter'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(kind, "newsletter");
        assert_eq!(name, "Daily Wire");
        assert_eq!(last_ts, 77);
        assert_eq!(unread, 3);
    }

    #[test]
    fn ensure_kind_corrects_preexisting_dm_stub() {
        let (_dir, conn) = open();
        // A stub landed by ordinary message intake before any follow.
        conn.execute(
            "INSERT INTO chats(jid, kind, name, last_ts) VALUES ('111@newsletter', 'dm', '', 55)",
            [],
        )
        .unwrap();
        ensure_newsletter_chat(&conn, "111@newsletter", "Daily Wire");
        let (kind, name, last_ts): (String, String, i64) = conn
            .query_row(
                "SELECT kind, name, last_ts FROM chats WHERE jid = '111@newsletter'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(kind, "newsletter");
        assert_eq!(name, "Daily Wire");
        assert_eq!(last_ts, 55);
    }

    #[test]
    fn delete_removes_newsletter_chat_and_messages() {
        let (_dir, conn) = open();
        upsert_newsletter(&conn, &row("111@newsletter"));
        ensure_newsletter_chat(&conn, "111@newsletter", "Daily Wire");
        conn.execute(
            "INSERT INTO messages(chat, id, sender, ts, kind, body)
             VALUES ('111@newsletter', '7', '111@newsletter', 10, 'text', 'hello')",
            [],
        )
        .unwrap();

        assert!(delete_newsletter(&conn, "111@newsletter"));
        assert!(get_newsletter(&conn, "111@newsletter").is_none());
        let chats: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM chats WHERE jid = '111@newsletter'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let msgs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE chat = '111@newsletter'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(chats, 0);
        assert_eq!(msgs, 0);
        // Second delete is a no-op report, not an error.
        assert!(!delete_newsletter(&conn, "111@newsletter"));
    }
}
