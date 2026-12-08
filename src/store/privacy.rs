// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 privacy/blocking cache (Task 29): writers and queries for the
//! `blocked` and `privacy_cache` tables (schema v5).
//!
//! Blocking also mirrors into the `contacts.blocked` flag (canonicalised
//! through `jid_alias`, like `contacts::upsert_contact`), inside the
//! same transaction as the cache write: the chat list and the
//! contact-info drawer read that flag, so they reflect a
//! block/unblock at once. Presence itself is ephemeral view state
//! (never stored) and neither the flag nor this module clears it —
//! the backend clears open-chat presence by emitting presence-cleared
//! events after a successful block/unblock (see `backend::privacy`).
//! Known fragility: `contacts::upsert_contact` overwrites `blocked`
//! from the incoming row, so a later upsert carrying `false` can clear
//! the mirror while the `blocked` table still lists the JID; fixing
//! that belongs to the contacts lot, not this cache.

use rusqlite::Connection;

/// Table holding blocked JIDs.
pub const BLOCKED_TABLE: &str = "blocked";
/// Table holding cached privacy settings.
pub const PRIVACY_TABLE: &str = "privacy_cache";

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Mirror one JID's blocked state into `contacts.blocked` (canonical
/// row). Errors propagate so callers can run the mirror inside the
/// same transaction as the cache write instead of best-effort after it.
fn sync_contact_blocked(conn: &Connection, jid: &str, blocked: bool) -> rusqlite::Result<()> {
    let canon = super::chats::resolve_canonical(conn, jid);
    conn.execute(
        "UPDATE contacts SET blocked = ?1 WHERE jid = ?2",
        rusqlite::params![i64::from(blocked), canon],
    )?;
    Ok(())
}

/// Every blocked row, newest first (ties broken by JID for stability).
/// The brief's read shape returns a plain list, so a failed query logs
/// a warning (no values) and yields an empty list ("no cache").
pub fn blocked_all(conn: &Connection) -> Vec<BlockedRow> {
    let Ok(mut stmt) = conn.prepare("SELECT jid, ts_ms FROM blocked ORDER BY ts_ms DESC, jid ASC")
    else {
        log::warn!("blocked_all: prepare failed");
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok(BlockedRow {
            jid: r.get(0)?,
            ts_ms: r.get(1)?,
        })
    }) else {
        log::warn!("blocked_all: query failed");
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

/// Block (`true`) or unblock (`false`) one JID in the local cache, and
/// mirror the flag into `contacts`. Re-blocking an already blocked JID
/// keeps its original timestamp (the row is the block record).
pub fn set_blocked(conn: &Connection, jid: &str, blocked: bool) -> rusqlite::Result<()> {
    if blocked {
        conn.execute(
            "INSERT INTO blocked(jid, ts_ms) VALUES (?1, ?2) \
             ON CONFLICT(jid) DO NOTHING",
            rusqlite::params![jid, now_ms()],
        )?;
    } else {
        conn.execute("DELETE FROM blocked WHERE jid = ?1", [jid])?;
    }
    sync_contact_blocked(conn, jid, blocked)?;
    Ok(())
}

/// Replace the whole blocklist with the given JID set (one
/// transaction, mirrors included): rows no longer listed go, new rows
/// are stamped now, retained rows keep their original timestamp.
pub fn replace_blocklist(conn: &Connection, jids: Vec<String>) -> rusqlite::Result<()> {
    replace_blocklist_inner(
        conn,
        &jids.into_iter().map(|j| (j, None)).collect::<Vec<_>>(),
    )
}

/// Replace the whole blocklist with the server's current entries (one
/// transaction, mirrors included). A `Some(ts_ms)` wins for its row —
/// the server's block time is authoritative on refresh — while `None`
/// keeps the retained row's local stamp (or stamps now for new rows).
pub fn replace_blocklist_with_ts(
    conn: &Connection,
    entries: Vec<(String, Option<i64>)>,
) -> rusqlite::Result<()> {
    replace_blocklist_inner(conn, &entries)
}

fn replace_blocklist_inner(
    conn: &Connection,
    entries: &[(String, Option<i64>)],
) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    let old = blocked_all(&tx);
    let now = now_ms();
    for (jid, ts_ms) in entries {
        let ts = ts_ms.or_else(|| old.iter().find(|r| &r.jid == jid).map(|r| r.ts_ms));
        tx.execute(
            "INSERT INTO blocked(jid, ts_ms) VALUES (?1, ?2) \
             ON CONFLICT(jid) DO UPDATE SET ts_ms = excluded.ts_ms",
            rusqlite::params![jid, ts.unwrap_or(now)],
        )?;
    }
    for row in &old {
        if !entries.iter().any(|(j, _)| j == &row.jid) {
            tx.execute("DELETE FROM blocked WHERE jid = ?1", [&row.jid])?;
        }
    }
    for row in &old {
        if !entries.iter().any(|(j, _)| j == &row.jid) {
            sync_contact_blocked(&tx, &row.jid, false)?;
        }
    }
    for (jid, _) in entries {
        if !old.iter().any(|r| &r.jid == jid) {
            sync_contact_blocked(&tx, jid, true)?;
        }
    }
    tx.commit()
}

/// Cache one privacy setting (`category` is the wire name, e.g. `last`).
pub fn set_privacy(conn: &Connection, category: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO privacy_cache(category, value) VALUES (?1, ?2) \
         ON CONFLICT(category) DO UPDATE SET value = excluded.value",
        rusqlite::params![category, value],
    )?;
    Ok(())
}

/// Replace the whole cached settings map in one transaction (a
/// refresh returns the full server map; a mid-loop failure must not
/// leave a half-applied cache behind).
pub fn replace_privacy(conn: &Connection, settings: Vec<(String, String)>) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM privacy_cache", [])?;
    for (category, value) in &settings {
        tx.execute(
            "INSERT INTO privacy_cache(category, value) VALUES (?1, ?2)",
            rusqlite::params![category, value],
        )?;
    }
    tx.commit()
}

/// Every cached privacy setting as `(category, value)`, category-sorted.
/// Failed queries log a warning (no values) and yield an empty list.
pub fn privacy_all(conn: &Connection) -> Vec<(String, String)> {
    let Ok(mut stmt) =
        conn.prepare("SELECT category, value FROM privacy_cache ORDER BY category ASC")
    else {
        log::warn!("privacy_all: prepare failed");
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))) else {
        log::warn!("privacy_all: query failed");
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

/// One `blocked` row.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockedRow {
    pub jid: String,
    pub ts_ms: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const JID: &str = "5511999999999@s.whatsapp.net";

    fn contact_blocked(conn: &rusqlite::Connection, jid: &str) -> Option<i64> {
        conn.query_row("SELECT blocked FROM contacts WHERE jid = ?1", [jid], |r| {
            r.get(0)
        })
        .ok()
    }

    #[test]
    fn blocklist_persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        {
            let conn = crate::store::open_p1(&path, KEY).unwrap();
            crate::store::contacts::upsert_contact(
                &conn,
                &crate::store::contacts::ContactRow {
                    jid: JID.to_string(),
                    push_name: "Ann".to_string(),
                    ..crate::store::contacts::ContactRow::default()
                },
            );
            set_blocked(&conn, JID, true).unwrap();
            // The contacts.blocked mirror follows the blocklist.
            assert_eq!(contact_blocked(&conn, JID), Some(1));
            set_blocked(&conn, "5521888888888@s.whatsapp.net", true).unwrap();
            // Re-blocking keeps the original timestamp row (one row).
            set_blocked(&conn, JID, true).unwrap();
            set_privacy(&conn, "last", "contacts").unwrap();
            set_privacy(&conn, "readreceipts", "none").unwrap();
            // Updating a category replaces its value in place.
            set_privacy(&conn, "last", "all").unwrap();
            let rows = blocked_all(&conn);
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().any(|r| r.jid == JID && r.ts_ms > 0));
            assert_eq!(
                privacy_all(&conn),
                vec![
                    ("last".to_string(), "all".to_string()),
                    ("readreceipts".to_string(), "none".to_string()),
                ]
            );
        }
        // Reopen the same encrypted database: both caches survive.
        let conn = crate::store::open_p1(&path, KEY).unwrap();
        let rows = blocked_all(&conn);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|r| r.jid == JID));
        assert_eq!(privacy_all(&conn).len(), 2);
        // Unblock removes the row and clears the mirror.
        set_blocked(&conn, JID, false).unwrap();
        assert_eq!(blocked_all(&conn).len(), 1);
        assert_eq!(contact_blocked(&conn, JID), Some(0));
        replace_blocklist(
            &conn,
            vec![
                "5531777777777@s.whatsapp.net".to_string(),
                "5541666666666@s.whatsapp.net".to_string(),
            ],
        )
        .unwrap();
        let rows = blocked_all(&conn);
        let jids: Vec<String> = rows.iter().map(|r| r.jid.clone()).collect();
        assert_eq!(
            jids,
            vec![
                "5531777777777@s.whatsapp.net".to_string(),
                "5541666666666@s.whatsapp.net".to_string(),
            ]
        );
        // Retained rows keep their timestamp across a replace.
        let kept_ts = rows[0].ts_ms;
        replace_blocklist(&conn, vec!["5531777777777@s.whatsapp.net".to_string()]).unwrap();
        let rows = blocked_all(&conn);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].ts_ms, kept_ts);
        // Server timestamps from a refresh win for retained rows, and
        // `None` keeps the local stamp for rows the server leaves
        // timestamp-less.
        replace_blocklist_with_ts(
            &conn,
            vec![
                (
                    "5531777777777@s.whatsapp.net".to_string(),
                    Some(1_600_000_000_000),
                ),
                ("5551555555555@s.whatsapp.net".to_string(), None),
            ],
        )
        .unwrap();
        let rows = blocked_all(&conn);
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .any(|r| r.jid == "5531777777777@s.whatsapp.net" && r.ts_ms == 1_600_000_000_000)
        );
        assert!(
            rows.iter()
                .any(|r| r.jid == "5551555555555@s.whatsapp.net" && r.ts_ms > 0)
        );
        // replace_privacy swaps the whole cached map in one step.
        replace_privacy(&conn, vec![("online".to_string(), "all".to_string())]).unwrap();
        assert_eq!(
            privacy_all(&conn),
            [("online".to_string(), "all".to_string())]
        );
    }
}
