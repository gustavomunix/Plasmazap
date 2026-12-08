// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 privacy/blocking cache (Task 29): writers and queries for the
//! `blocked` and `privacy_cache` tables (schema v5).
//!
//! Blocking also mirrors into the `contacts.blocked` flag (canonicalised
//! through `jid_alias`, like `contacts::upsert_contact`): the chat list,
//! the contact-info drawer and the open-chat header all read that flag,
//! so a block/unblock takes effect locally at once — store-only, with no
//! UI file knowing about blocking. Presence itself is ephemeral view
//! state (never stored); a blocked contact's open chat re-reads
//! `blocked = 1` and drops its presence label from that flag.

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

/// Mirror one JID's blocked state into `contacts.blocked` (canonical row).
fn sync_contact_blocked(conn: &Connection, jid: &str, blocked: bool) {
    let canon = super::chats::resolve_canonical(conn, jid);
    if let Err(e) = conn.execute(
        "UPDATE contacts SET blocked = ?1 WHERE jid = ?2",
        rusqlite::params![i64::from(blocked), canon],
    ) {
        log::warn!("sync_contact_blocked failed: {e}");
    }
}

/// Every blocked row, newest first (ties broken by JID for stability).
/// Read failures yield an empty list (models treat that as "no cache").
pub fn blocked_all(conn: &Connection) -> Vec<BlockedRow> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT jid, ts_ms FROM blocked ORDER BY ts_ms DESC, jid ASC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok(BlockedRow {
            jid: r.get(0)?,
            ts_ms: r.get(1)?,
        })
    }) else {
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
    sync_contact_blocked(conn, jid, blocked);
    Ok(())
}

/// Replace the whole blocklist with the server's current set (one
/// transaction): rows the server no longer reports go, new rows are
/// stamped now, retained rows keep their original timestamp. The
/// `contacts.blocked` mirrors follow the same diff.
pub fn replace_blocklist(conn: &Connection, jids: Vec<String>) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    let old: Vec<String> = blocked_all(&tx).into_iter().map(|r| r.jid).collect();
    let now = now_ms();
    for jid in &jids {
        tx.execute(
            "INSERT INTO blocked(jid, ts_ms) VALUES (?1, ?2) \
             ON CONFLICT(jid) DO NOTHING",
            rusqlite::params![jid, now],
        )?;
    }
    for jid in &old {
        if !jids.contains(jid) {
            tx.execute("DELETE FROM blocked WHERE jid = ?1", [jid])?;
        }
    }
    tx.commit()?;
    for jid in &old {
        if !jids.contains(jid) {
            sync_contact_blocked(conn, jid, false);
        }
    }
    for jid in &jids {
        if !old.contains(jid) {
            sync_contact_blocked(conn, jid, true);
        }
    }
    Ok(())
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

/// Every cached privacy setting as `(category, value)`, category-sorted.
pub fn privacy_all(conn: &Connection) -> Vec<(String, String)> {
    let Ok(mut stmt) =
        conn.prepare("SELECT category, value FROM privacy_cache ORDER BY category ASC")
    else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))) else {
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

    #[test]
    fn blocklist_persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        {
            let conn = crate::store::open_p1(&path, KEY).unwrap();
            set_blocked(&conn, JID, true).unwrap();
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
        // Unblock removes the row; replace_blocklist swaps the whole set.
        set_blocked(&conn, JID, false).unwrap();
        assert_eq!(blocked_all(&conn).len(), 1);
        replace_blocklist(
            &conn,
            vec![
                "5531777777777@s.whatsapp.net".to_string(),
                "5541666666666@s.whatsapp.net".to_string(),
            ],
        )
        .unwrap();
        let jids: Vec<String> = blocked_all(&conn).into_iter().map(|r| r.jid).collect();
        assert_eq!(
            jids,
            vec![
                "5531777777777@s.whatsapp.net".to_string(),
                "5541666666666@s.whatsapp.net".to_string(),
            ]
        );
    }
}
