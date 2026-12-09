// SPDX-License-Identifier: GPL-3.0-or-later
//! `labels`, `chat_labels`, `message_labels` rows (§6), plus
//! `quick_replies` (Task 31, P5-5 backend).
//!
//! Every writer canonicalises chat JIDs first (events may carry the
//! `@lid` side), is idempotent on re-delivery and returns whether a row
//! moved. Storage errors are logged and swallowed like every other
//! store-boundary write (`store::chats` action writers). `color` is the
//! crate's palette index kept as decimal text (`"0"`..=`"21"`); the wire
//! conversion lives in `backend::labels` / `session.rs`.

use rusqlite::Connection;

/// One row of `labels`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelRow {
    pub id: String,
    pub name: String,
    pub color: String,
    pub deleted: bool,
}

/// One row of `quick_replies`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuickReplyRow {
    pub id: String,
    pub shortcut: String,
    pub body: String,
}

fn row_to_label(r: &rusqlite::Row<'_>) -> Result<LabelRow, rusqlite::Error> {
    Ok(LabelRow {
        id: r.get(0)?,
        name: r.get(1)?,
        color: r.get(2)?,
        deleted: r.get::<_, i64>(3)? != 0,
    })
}

/// Read one label by id (including soft-deleted rows).
pub fn get_label(conn: &Connection, id: &str) -> Option<LabelRow> {
    conn.query_row(
        "SELECT id, name, color, deleted FROM labels WHERE id = ?1",
        [id],
        row_to_label,
    )
    .ok()
}

/// Upsert one label definition (create-with-id updates: the crate's
/// `write_label` replaces the whole definition). Reports whether the
/// stored row changed, so replays converge silently.
pub fn upsert_label(conn: &Connection, row: &LabelRow) -> bool {
    if get_label(conn, &row.id).as_ref() == Some(row) {
        return false;
    }
    match conn.execute(
        "INSERT INTO labels(id, name, color, deleted) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name,
           color = excluded.color, deleted = excluded.deleted",
        rusqlite::params![row.id, row.name, row.color, row.deleted as i64],
    ) {
        Ok(_) => true,
        Err(e) => {
            log::warn!("label upsert failed for {}: {e}", row.id);
            false
        }
    }
}

/// Every non-deleted label, by name.
pub fn list_labels(conn: &Connection) -> Vec<LabelRow> {
    match conn.prepare_cached(
        "SELECT id, name, color, deleted FROM labels
         WHERE deleted = 0 ORDER BY name COLLATE NOCASE, id",
    ) {
        Ok(mut q) => match q.query_map([], row_to_label) {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(e) => {
                log::warn!("label list failed: {e}");
                Vec::new()
            }
        },
        Err(e) => {
            log::warn!("label list failed: {e}");
            Vec::new()
        }
    }
}

/// Soft-delete one label and prune its chat/message associations (the
/// wire keeps association rows after a delete; WA Web prunes locally).
/// Reports whether anything moved.
pub fn delete_label(conn: &Connection, id: &str) -> bool {
    let was_live = get_label(conn, id).is_some_and(|r| !r.deleted);
    let pruned = conn
        .execute("DELETE FROM chat_labels WHERE label = ?1", [id])
        .unwrap_or(0)
        + conn
            .execute("DELETE FROM message_labels WHERE label = ?1", [id])
            .unwrap_or(0);
    let _ = conn.execute("UPDATE labels SET deleted = 1 WHERE id = ?1", [id]);
    was_live || pruned > 0
}

/// Replace the whole label-id set associated with `jid`. Reports whether
/// the stored set changed.
pub fn set_chat_labels(conn: &Connection, jid: &str, label_ids: &[String]) -> bool {
    let jid = crate::store::chats::resolve_canonical(conn, jid);
    let current = chat_label_ids(conn, &jid);
    let mut desired: Vec<String> = Vec::with_capacity(label_ids.len());
    for id in label_ids {
        if !id.is_empty() && !desired.contains(id) {
            desired.push(id.clone());
        }
    }
    desired.sort();
    if current == desired {
        return false;
    }
    let mut moved = false;
    for id in &current {
        if !desired.contains(id)
            && conn
                .execute(
                    "DELETE FROM chat_labels WHERE chat = ?1 AND label = ?2",
                    rusqlite::params![jid, id],
                )
                .is_ok()
        {
            moved = true;
        }
    }
    for id in &desired {
        if !current.contains(id)
            && conn
                .execute(
                    "INSERT OR IGNORE INTO chat_labels(chat, label) VALUES (?1, ?2)",
                    rusqlite::params![jid, id],
                )
                .is_ok()
        {
            moved = true;
        }
    }
    moved
}

/// Label ids associated with `jid`, sorted.
pub fn chat_label_ids(conn: &Connection, jid: &str) -> Vec<String> {
    let jid = crate::store::chats::resolve_canonical(conn, jid);
    match conn.prepare_cached("SELECT label FROM chat_labels WHERE chat = ?1 ORDER BY label") {
        Ok(mut q) => match q.query_map([&jid], |r| r.get::<_, String>(0)) {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(e) => {
                log::warn!("chat label list failed for {jid}: {e}");
                Vec::new()
            }
        },
        Err(e) => {
            log::warn!("chat label list failed for {jid}: {e}");
            Vec::new()
        }
    }
}

/// Non-deleted labels associated with `jid`, by name (the roster chips).
pub fn labels_for_chat(conn: &Connection, jid: &str) -> Vec<LabelRow> {
    let jid = crate::store::chats::resolve_canonical(conn, jid);
    match conn.prepare_cached(
        "SELECT l.id, l.name, l.color, l.deleted FROM labels l
         JOIN chat_labels c ON c.label = l.id
         WHERE c.chat = ?1 AND l.deleted = 0
         ORDER BY l.name COLLATE NOCASE, l.id",
    ) {
        Ok(mut q) => match q.query_map([&jid], row_to_label) {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(e) => {
                log::warn!("labels for chat failed for {jid}: {e}");
                Vec::new()
            }
        },
        Err(e) => {
            log::warn!("labels for chat failed for {jid}: {e}");
            Vec::new()
        }
    }
}

/// Non-deleted labels for many chats in chunked `IN` queries (M-I12/F5b;
/// the chat-list model used to pay one query per row on the GUI thread).
/// Keys are the canonical JIDs; every distinct input chat appears once,
/// with an empty vec when it has no labels. Per-chat order matches
/// [`labels_for_chat`] (by name). Storage errors are logged (generic)
/// and yield whatever chunks already landed.
pub fn labels_for_chats(
    conn: &Connection,
    jids: &[String],
) -> std::collections::HashMap<String, Vec<LabelRow>> {
    use std::collections::HashMap;
    let mut out: HashMap<String, Vec<LabelRow>> = HashMap::new();
    let mut canon_jids: Vec<String> = Vec::new();
    for jid in jids {
        let canon = crate::store::chats::resolve_canonical(conn, jid);
        if !canon_jids.contains(&canon) {
            canon_jids.push(canon);
        }
    }
    for jid in &canon_jids {
        out.insert(jid.clone(), Vec::new());
    }
    for chunk in canon_jids.chunks(500) {
        #[cfg(test)]
        crate::store::test_count_query();
        let marks = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT c.chat, l.id, l.name, l.color, l.deleted FROM labels l
             JOIN chat_labels c ON c.label = l.id
             WHERE c.chat IN ({marks}) AND l.deleted = 0
             ORDER BY c.chat, l.name COLLATE NOCASE, l.id"
        );
        let params: Vec<&dyn rusqlite::ToSql> =
            chunk.iter().map(|jid| jid as &dyn rusqlite::ToSql).collect();
        match conn.prepare(&sql) {
            Ok(mut q) => match q.query_map(params.as_slice(), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    LabelRow {
                        id: r.get(1)?,
                        name: r.get(2)?,
                        color: r.get(3)?,
                        deleted: r.get::<_, i64>(4)? != 0,
                    },
                ))
            }) {
                Ok(rows) => {
                    for row in rows.flatten() {
                        if let Some(labels) = out.get_mut(&row.0) {
                            labels.push(row.1);
                        }
                    }
                }
                Err(e) => log::warn!("labels for chats failed: {e}"),
            },
            Err(e) => log::warn!("labels for chats failed: {e}"),
        }
    }
    out
}

/// Add (`labeled`) or remove one message-label association. Reports
/// whether a row moved.
pub fn set_message_label(
    conn: &Connection,
    chat: &str,
    msg_id: &str,
    label: &str,
    labeled: bool,
) -> bool {
    let chat = crate::store::chats::resolve_canonical(conn, chat);
    let sql = if labeled {
        "INSERT OR IGNORE INTO message_labels(chat, msg_id, label) VALUES (?1, ?2, ?3)"
    } else {
        "DELETE FROM message_labels WHERE chat = ?1 AND msg_id = ?2 AND label = ?3"
    };
    match conn.execute(sql, rusqlite::params![chat, msg_id, label]) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("message label write failed for {chat}: {e}");
            false
        }
    }
}

/// Label ids associated with one message, sorted.
pub fn message_label_ids(conn: &Connection, chat: &str, msg_id: &str) -> Vec<String> {
    let chat = crate::store::chats::resolve_canonical(conn, chat);
    match conn.prepare_cached(
        "SELECT label FROM message_labels WHERE chat = ?1 AND msg_id = ?2 ORDER BY label",
    ) {
        Ok(mut q) => {
            match q.query_map(rusqlite::params![chat, msg_id], |r| r.get::<_, String>(0)) {
                Ok(rows) => rows.filter_map(Result::ok).collect(),
                Err(e) => {
                    log::warn!("message label list failed for {chat}: {e}");
                    Vec::new()
                }
            }
        }
        Err(e) => {
            log::warn!("message label list failed for {chat}: {e}");
            Vec::new()
        }
    }
}

fn row_to_quick_reply(r: &rusqlite::Row<'_>) -> Result<QuickReplyRow, rusqlite::Error> {
    Ok(QuickReplyRow {
        id: r.get(0)?,
        shortcut: r.get(1)?,
        body: r.get(2)?,
    })
}

/// Read one quick reply by id.
pub fn quick_reply_get(conn: &Connection, id: &str) -> Option<QuickReplyRow> {
    conn.query_row(
        "SELECT id, shortcut, body FROM quick_replies WHERE id = ?1",
        [id],
        row_to_quick_reply,
    )
    .ok()
}

/// Upsert one quick reply (the crate's `set_quick_reply` is an upsert
/// keyed by id). Reports whether the stored row changed.
pub fn quick_reply_upsert(conn: &Connection, row: &QuickReplyRow) -> bool {
    if quick_reply_get(conn, &row.id).as_ref() == Some(row) {
        return false;
    }
    match conn.execute(
        "INSERT INTO quick_replies(id, shortcut, body) VALUES (?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET shortcut = excluded.shortcut,
           body = excluded.body",
        rusqlite::params![row.id, row.shortcut, row.body],
    ) {
        Ok(_) => true,
        Err(e) => {
            log::warn!("quick reply upsert failed for {}: {e}", row.id);
            false
        }
    }
}

/// Every quick reply, by shortcut (the composer expansion order).
pub fn quick_reply_list(conn: &Connection) -> Vec<QuickReplyRow> {
    match conn.prepare_cached("SELECT id, shortcut, body FROM quick_replies ORDER BY shortcut, id")
    {
        Ok(mut q) => match q.query_map([], row_to_quick_reply) {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(e) => {
                log::warn!("quick reply list failed: {e}");
                Vec::new()
            }
        },
        Err(e) => {
            log::warn!("quick reply list failed: {e}");
            Vec::new()
        }
    }
}

/// Delete one quick reply. Reports whether a row moved.
pub fn quick_reply_delete(conn: &Connection, id: &str) -> bool {
    match conn.execute("DELETE FROM quick_replies WHERE id = ?1", [id]) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("quick reply delete failed for {id}: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn labels_tables_exist() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for t in ["labels", "chat_labels", "message_labels"] {
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [t],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "missing table {t}");
        }
        let _ = LabelRow::default();
    }

    fn open() -> (tempfile::TempDir, rusqlite::Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, conn)
    }

    fn label(id: &str, name: &str, color: &str) -> LabelRow {
        LabelRow {
            id: id.into(),
            name: name.into(),
            color: color.into(),
            deleted: false,
        }
    }

    #[test]
    fn label_upsert_list_and_delete_prunes_associations() {
        let (_dir, conn) = open();
        conn.execute("INSERT INTO chats(jid) VALUES ('a@s.whatsapp.net')", [])
            .unwrap();
        assert!(upsert_label(&conn, &label("1", "Work", "3")));
        // Idempotent re-delivery: same row again reports no move.
        assert!(!upsert_label(&conn, &label("1", "Work", "3")));
        // Rename/recolor through the same upsert (create-with-id updates).
        assert!(upsert_label(&conn, &label("1", "Job", "4")));
        assert_eq!(list_labels(&conn), [label("1", "Job", "4")]);
        assert!(set_chat_labels(&conn, "a@s.whatsapp.net", &["1".into()]));
        assert!(!set_chat_labels(&conn, "a@s.whatsapp.net", &["1".into()]));
        assert_eq!(chat_label_ids(&conn, "a@s.whatsapp.net"), ["1"]);
        assert_eq!(
            labels_for_chat(&conn, "a@s.whatsapp.net"),
            [label("1", "Job", "4")]
        );
        // Delete soft-deletes the label and prunes its associations.
        assert!(delete_label(&conn, "1"));
        assert!(!delete_label(&conn, "1"));
        assert!(list_labels(&conn).is_empty());
        assert!(chat_label_ids(&conn, "a@s.whatsapp.net").is_empty());
        assert!(labels_for_chat(&conn, "a@s.whatsapp.net").is_empty());
    }

    #[test]
    fn set_chat_labels_replaces_the_whole_set() {
        let (_dir, conn) = open();
        for id in ["1", "2"] {
            upsert_label(&conn, &label(id, id, "0"));
        }
        assert!(set_chat_labels(&conn, "a@s.whatsapp.net", &["1".into()]));
        assert!(set_chat_labels(
            &conn,
            "a@s.whatsapp.net",
            &["2".into(), "1".into()]
        ));
        assert_eq!(
            chat_label_ids(&conn, "a@s.whatsapp.net"),
            ["1".to_string(), "2".to_string()]
        );
        // An empty desired set clears every association.
        assert!(set_chat_labels(&conn, "a@s.whatsapp.net", &[]));
        assert!(chat_label_ids(&conn, "a@s.whatsapp.net").is_empty());
        assert!(!set_chat_labels(&conn, "a@s.whatsapp.net", &[]));
    }

    #[test]
    fn message_label_set_is_idempotent() {
        let (_dir, conn) = open();
        assert!(set_message_label(
            &conn,
            "a@s.whatsapp.net",
            "m1",
            "9",
            true
        ));
        assert!(!set_message_label(
            &conn,
            "a@s.whatsapp.net",
            "m1",
            "9",
            true
        ));
        assert_eq!(
            message_label_ids(&conn, "a@s.whatsapp.net", "m1"),
            ["9".to_string()]
        );
        assert!(set_message_label(
            &conn,
            "a@s.whatsapp.net",
            "m1",
            "9",
            false
        ));
        assert!(!set_message_label(
            &conn,
            "a@s.whatsapp.net",
            "m1",
            "9",
            false
        ));
        assert!(message_label_ids(&conn, "a@s.whatsapp.net", "m1").is_empty());
    }

    /// M-I12 (F5b): the batch query agrees with `labels_for_chat` per
    /// chat, includes empty entries for unlabelled/unknown chats, and
    /// handles empty input.
    #[test]
    fn labels_for_chats_matches_per_chat_results() {
        let (_dir, conn) = open();
        upsert_label(&conn, &label("1", "Alpha", "1"));
        upsert_label(&conn, &label("2", "Beta", "2"));
        upsert_label(
            &conn,
            &LabelRow {
                id: "3".into(),
                name: "Gone".into(),
                color: "3".into(),
                deleted: true,
            },
        );
        set_chat_labels(&conn, "a@s.whatsapp.net", &["1".into(), "2".into(), "3".into()]);
        set_chat_labels(&conn, "b@s.whatsapp.net", &["2".into()]);
        let jids = [
            "a@s.whatsapp.net".to_string(),
            "b@s.whatsapp.net".to_string(),
            "c@s.whatsapp.net".to_string(),
            "a@s.whatsapp.net".to_string(),
        ];
        let batch = labels_for_chats(&conn, &jids);
        assert_eq!(batch.len(), 3, "duplicate input must collapse");
        for jid in ["a@s.whatsapp.net", "b@s.whatsapp.net", "c@s.whatsapp.net"] {
            assert_eq!(
                batch.get(jid),
                Some(&labels_for_chat(&conn, jid)),
                "batch mismatch for {jid}"
            );
        }
        assert_eq!(
            batch["a@s.whatsapp.net"],
            [label("1", "Alpha", "1"), label("2", "Beta", "2")]
        );
        assert!(labels_for_chats(&conn, &Vec::new()).is_empty());
    }

    #[test]
    fn quick_reply_upsert_list_delete() {
        let (_dir, conn) = open();
        let row = QuickReplyRow {
            id: "7".into(),
            shortcut: "/hi".into(),
            body: "Hello there".into(),
        };
        assert!(quick_reply_upsert(&conn, &row));
        assert!(!quick_reply_upsert(&conn, &row));
        let edited = QuickReplyRow {
            body: "Hello!".into(),
            ..row.clone()
        };
        assert!(quick_reply_upsert(&conn, &edited));
        assert_eq!(quick_reply_list(&conn), [edited]);
        assert!(quick_reply_delete(&conn, "7"));
        assert!(!quick_reply_delete(&conn, "7"));
        assert!(quick_reply_list(&conn).is_empty());
    }
}
