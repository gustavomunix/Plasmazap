// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 scheduled-message cache (Task 22 stub): row shape for the
//! `scheduled_local` table (schema v5). Writers/queries land with the
//! scheduled lot.

use rusqlite::Connection;

/// Table holding locally scheduled messages.
pub const TABLE: &str = "scheduled_local";

/// One `scheduled_local` row.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledRow {
    pub id: String,
    pub chat: String,
    pub body: String,
    pub quoted_id: Option<String>,
    pub due_ts_ms: i64,
    pub done: bool,
}

fn row_to_scheduled(r: &rusqlite::Row<'_>) -> Result<ScheduledRow, rusqlite::Error> {
    Ok(ScheduledRow {
        id: r.get(0)?,
        chat: r.get(1)?,
        body: r.get(2)?,
        quoted_id: r.get(3)?,
        due_ts_ms: r.get(4)?,
        done: r.get::<_, i64>(5)? != 0,
    })
}

const COLS: &str = "id, chat, body, quoted_id, due_ts_ms, done";

/// Insert (or replace) one scheduled row. Reports whether a row moved.
/// Bodies are user content: failures log only the row id.
pub fn insert_scheduled(conn: &Connection, row: &ScheduledRow) -> bool {
    let chat = crate::store::chats::resolve_canonical(conn, &row.chat);
    match conn.execute(
        "INSERT INTO scheduled_local(id, chat, body, quoted_id, due_ts_ms, done)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET chat = excluded.chat,
           body = excluded.body, quoted_id = excluded.quoted_id,
           due_ts_ms = excluded.due_ts_ms, done = excluded.done",
        rusqlite::params![
            row.id,
            chat,
            row.body,
            row.quoted_id,
            row.due_ts_ms,
            row.done as i64
        ],
    ) {
        Ok(_) => true,
        Err(e) => {
            log::warn!("scheduled insert failed for {}: {e}", row.id);
            false
        }
    }
}

/// Read one row by id (pending or done).
pub fn get_scheduled(conn: &Connection, id: &str) -> Option<ScheduledRow> {
    conn.query_row(
        &format!("SELECT {COLS} FROM scheduled_local WHERE id = ?1"),
        [id],
        row_to_scheduled,
    )
    .ok()
}

/// Pending rows only, due-ordered; `chat = Some(..)` scopes to one chat
/// (canonicalised), `None` lists every chat.
pub fn list_pending(conn: &Connection, chat: Option<&str>) -> Vec<ScheduledRow> {
    let sql = match chat {
        Some(_) => format!(
            "SELECT {COLS} FROM scheduled_local
             WHERE done = 0 AND chat = ?1 ORDER BY due_ts_ms, id"
        ),
        None => format!(
            "SELECT {COLS} FROM scheduled_local
             WHERE done = 0 ORDER BY due_ts_ms, id"
        ),
    };
    let canon;
    let params: &[&dyn rusqlite::ToSql] = match chat {
        Some(c) => {
            canon = crate::store::chats::resolve_canonical(conn, c);
            &[&canon]
        }
        None => &[],
    };
    match conn.prepare_cached(&sql) {
        Ok(mut q) => match q.query_map(params, row_to_scheduled) {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(e) => {
                log::warn!("scheduled list failed: {e}");
                Vec::new()
            }
        },
        Err(e) => {
            log::warn!("scheduled list failed: {e}");
            Vec::new()
        }
    }
}

/// Pending rows due at or before `now_ms`, due-ordered (the sweep input;
/// overdue rows from a previous run are included, so a closed app sends
/// them on the next launch sweep).
pub fn due_rows(conn: &Connection, now_ms: i64) -> Vec<ScheduledRow> {
    match conn.prepare_cached(&format!(
        "SELECT {COLS} FROM scheduled_local
             WHERE done = 0 AND due_ts_ms <= ?1 ORDER BY due_ts_ms, id"
    )) {
        Ok(mut q) => match q.query_map([now_ms], row_to_scheduled) {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(e) => {
                log::warn!("scheduled due list failed: {e}");
                Vec::new()
            }
        },
        Err(e) => {
            log::warn!("scheduled due list failed: {e}");
            Vec::new()
        }
    }
}

/// Delete one pending row (cancel). Done rows stay (history of sends);
/// reports whether a row moved.
pub fn delete_pending(conn: &Connection, id: &str) -> bool {
    match conn.execute(
        "DELETE FROM scheduled_local WHERE id = ?1 AND done = 0",
        [id],
    ) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("scheduled delete failed for {id}: {e}");
            false
        }
    }
}

/// Mark one row done (the sweep fired it). Reports whether a row moved.
pub fn mark_done(conn: &Connection, id: &str) -> bool {
    match conn.execute(
        "UPDATE scheduled_local SET done = 1 WHERE id = ?1 AND done = 0",
        [id],
    ) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("scheduled mark-done failed for {id}: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn open() -> (tempfile::TempDir, rusqlite::Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, conn)
    }

    fn row(id: &str, chat: &str, due_ts_ms: i64) -> ScheduledRow {
        ScheduledRow {
            id: id.into(),
            chat: chat.into(),
            body: "hi".into(),
            quoted_id: None,
            due_ts_ms,
            done: false,
        }
    }

    #[test]
    fn scheduled_insert_list_due_delete_done() {
        let (_dir, conn) = open();
        conn.execute("INSERT INTO chats(jid) VALUES ('a@s.whatsapp.net')", [])
            .unwrap();
        conn.execute("INSERT INTO chats(jid) VALUES ('b@s.whatsapp.net')", [])
            .unwrap();
        assert!(insert_scheduled(
            &conn,
            &row("s2", "a@s.whatsapp.net", 2000)
        ));
        assert!(insert_scheduled(
            &conn,
            &row("s1", "a@s.whatsapp.net", 1000)
        ));
        assert!(insert_scheduled(
            &conn,
            &row("s3", "b@s.whatsapp.net", 1500)
        ));
        // Pending lists are due-ordered, globally and per chat.
        let all = list_pending(&conn, None);
        assert_eq!(
            all.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["s1", "s3", "s2"]
        );
        assert_eq!(list_pending(&conn, Some("a@s.whatsapp.net")).len(), 2);
        assert_eq!(get_scheduled(&conn, "s3").unwrap().chat, "b@s.whatsapp.net");
        assert!(get_scheduled(&conn, "nope").is_none());
        // Due rows: pending and due_ts_ms <= now, due-ordered.
        assert_eq!(
            due_rows(&conn, 1500)
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["s1", "s3"]
        );
        // Mark done: leaves pending/due, cannot be cancelled.
        assert!(mark_done(&conn, "s1"));
        assert!(!mark_done(&conn, "s1"));
        assert!(!delete_pending(&conn, "s1"));
        // Cancel deletes a pending row exactly once.
        assert!(delete_pending(&conn, "s2"));
        assert!(!delete_pending(&conn, "s2"));
        assert_eq!(
            list_pending(&conn, None)
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["s3"]
        );
        assert!(due_rows(&conn, 999).is_empty());
    }
}
