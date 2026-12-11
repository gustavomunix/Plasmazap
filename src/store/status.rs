// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 status cache (Task 23): writers/queries for the `statuses` and
//! `status_mutes` tables (schema v5) plus the persisted status audience
//! (`settings_kv`). A status is active for 24h after `ts_ms`; revoked and
//! expired rows stay stored (revoke/seen history) but never list as active.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};

/// Table holding posted/received status items.
pub const TABLE: &str = "statuses";
/// Table holding muted status senders.
pub const MUTES_TABLE: &str = "status_mutes";
/// Status lifetime: posts vanish 24h after `ts_ms`.
pub const STATUS_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// `settings_kv` key for the audience mode (`contacts`/`allowlist`/`denylist`/…).
pub const AUDIENCE_MODE_KEY: &str = "status_privacy_mode";
/// `settings_kv` key for the audience list (comma-joined JIDs, may be empty).
pub const AUDIENCE_USERS_KEY: &str = "status_privacy_users";

/// One `statuses` row. `seen` and `recipients` live in columns added
/// idempotently by [`ensure_seen_column`]/[`ensure_recipients_column`]
/// (the frozen v5 DDL has neither; the schema file is owned by the
/// wave-4 core lot). `recipients` is the post-time encryption set
/// (comma-joined in the DB) a revoke must reuse verbatim; empty for
/// incoming statuses.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusRow {
    pub status_id: String,
    pub sender_jid: String,
    pub ts_ms: i64,
    pub kind: String,
    pub body: String,
    pub media_id: Option<String>,
    pub privacy: String,
    pub revoked: bool,
    pub expired: bool,
    pub seen: bool,
    pub recipients: Vec<String>,
    /// T40 text-status style (0 = unknown/not a text status).
    pub background_argb: u32,
    pub font: i32,
}

/// Per-sender rollup of the active statuses (Updates list sections).
#[derive(Debug, Clone, PartialEq)]
pub struct SenderSummary {
    pub sender_jid: String,
    pub latest_ts_ms: i64,
    pub count: i64,
    pub muted: bool,
    /// Active rows of this sender not yet marked seen.
    pub unseen: i64,
}

/// True when `ts_ms` is older than the 24h status lifetime at `now_ms`.
pub fn is_expired(ts_ms: i64, now_ms: i64) -> bool {
    now_ms.saturating_sub(ts_ms) >= STATUS_TTL_MS
}

/// Add the `seen` column when a pre-Task-23 database lacks it (idempotent;
/// checked through `pragma_table_info`, mirroring the v3/v4 delta style).
pub fn ensure_seen_column(conn: &Connection) {
    let has: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('statuses') WHERE name = 'seen')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if !has
        && let Err(e) = conn.execute(
            "ALTER TABLE statuses ADD COLUMN seen INTEGER NOT NULL DEFAULT 0",
            [],
        )
    {
        log::warn!("ensure_seen_column failed: {e}");
    }
}

/// Add the `recipients` column when a pre-fix database lacks it (same
/// idempotent pattern as [`ensure_seen_column`]).
pub fn ensure_recipients_column(conn: &Connection) {
    let has: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('statuses') WHERE name = 'recipients')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if !has
        && let Err(e) = conn.execute(
            "ALTER TABLE statuses ADD COLUMN recipients TEXT NOT NULL DEFAULT ''",
            [],
        )
    {
        log::warn!("ensure_recipients_column failed: {e}");
    }
}

fn ensure_status_columns(conn: &Connection) {
    ensure_seen_column(conn);
    ensure_recipients_column(conn);
    ensure_style_columns(conn);
}

/// T40: idempotent `background_argb`/`font` columns (same pattern).
pub fn ensure_style_columns(conn: &Connection) {
    for (name, ddl) in [
        (
            "background_argb",
            "ALTER TABLE statuses ADD COLUMN background_argb INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "font",
            "ALTER TABLE statuses ADD COLUMN font INTEGER NOT NULL DEFAULT 0",
        ),
    ] {
        let has: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('statuses') WHERE name = ?1)",
                [name],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if !has && let Err(e) = conn.execute(ddl, []) {
            log::warn!("ensure_style_columns({name}) failed: {e}");
        }
    }
}

/// T40: record the received/posted text-status style for `status_id`.
pub fn set_status_style(
    conn: &Connection,
    status_id: &str,
    background_argb: u32,
    font: i32,
) -> bool {
    ensure_status_columns(conn);
    conn.execute(
        "UPDATE statuses SET background_argb = ?1, font = ?2 WHERE status_id = ?3",
        rusqlite::params![background_argb, font, status_id],
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

fn split_recipients(joined: &str) -> Vec<String> {
    joined
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn row_from(r: &rusqlite::Row<'_>) -> Result<StatusRow, rusqlite::Error> {
    Ok(StatusRow {
        status_id: r.get(0)?,
        sender_jid: r.get(1)?,
        ts_ms: r.get(2)?,
        kind: r.get(3)?,
        body: r.get(4)?,
        media_id: r.get(5)?,
        privacy: r.get(6)?,
        revoked: r.get::<_, i64>(7)? != 0,
        expired: r.get::<_, i64>(8)? != 0,
        seen: r.get::<_, i64>(9)? != 0,
        recipients: split_recipients(&r.get::<_, String>(10)?),
        background_argb: r.get::<_, i64>(11)? as u32,
        font: r.get::<_, i64>(12)? as i32,
    })
}

const STATUS_COLS: &str = "status_id, sender_jid, ts_ms, kind, body, media_id, privacy, revoked, expired, seen, recipients, background_argb, font";

/// Insert or refresh one status by id. `seen`, `revoked`, and `expired`
/// never regress on replay (a redelivered insert cannot un-see, un-expire,
/// or resurrect a revoked status); a non-empty `recipients` replaces the
/// stored post-time set, an empty one preserves it. Returns `false` only
/// on a storage failure (logged, never panics).
pub fn upsert_status(conn: &Connection, row: &StatusRow) -> bool {
    ensure_status_columns(conn);
    let out = conn.execute(
        &format!(
            "INSERT INTO statuses({STATUS_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(status_id) DO UPDATE SET
               sender_jid = excluded.sender_jid,
               ts_ms = excluded.ts_ms,
               kind = excluded.kind,
               body = excluded.body,
               media_id = excluded.media_id,
               privacy = excluded.privacy,
               revoked = MAX(statuses.revoked, excluded.revoked),
               expired = MAX(statuses.expired, excluded.expired),
               seen = MAX(statuses.seen, excluded.seen),
               recipients = CASE WHEN excluded.recipients <> ''
                                 THEN excluded.recipients
                                 ELSE statuses.recipients END,
               background_argb = CASE WHEN excluded.background_argb <> 0
                                 THEN excluded.background_argb
                                 ELSE statuses.background_argb END,
               font = CASE WHEN excluded.font <> 0
                                 THEN excluded.font
                                 ELSE statuses.font END"
        ),
        rusqlite::params![
            row.status_id,
            row.sender_jid,
            row.ts_ms,
            row.kind,
            row.body,
            row.media_id,
            row.privacy,
            row.revoked as i64,
            row.expired as i64,
            row.seen as i64,
            row.recipients.join(","),
            row.background_argb,
            row.font,
        ],
    );
    match out {
        Ok(_) => true,
        Err(e) => {
            log::warn!("upsert_status failed: {e}");
            false
        }
    }
}

/// One stored row by id (revoked/expired rows included), or `None`.
pub fn get_status(conn: &Connection, status_id: &str) -> Option<StatusRow> {
    ensure_status_columns(conn);
    conn.query_row(
        &format!("SELECT {STATUS_COLS} FROM statuses WHERE status_id = ?1"),
        [status_id],
        row_from,
    )
    .optional()
    .unwrap_or_else(|e| {
        log::warn!("get_status failed: {e}");
        None
    })
}

/// Mark one status revoked (delete-for-everyone applied locally). True
/// only when a live row flipped.
pub fn revoke_status(conn: &Connection, status_id: &str) -> bool {
    match conn.execute(
        "UPDATE statuses SET revoked = 1 WHERE status_id = ?1 AND revoked = 0",
        [status_id],
    ) {
        Ok(1) => true,
        Ok(_) => false,
        Err(e) => {
            log::warn!("revoke_status failed: {e}");
            false
        }
    }
}

/// Persist (or clear) a status mute for `jid`. Idempotent; `true` when the
/// write landed.
pub fn set_muted(conn: &Connection, jid: &str, muted: bool) -> bool {
    let out = if muted {
        conn.execute(
            "INSERT INTO status_mutes(jid) VALUES (?1) ON CONFLICT(jid) DO NOTHING",
            [jid],
        )
    } else {
        conn.execute("DELETE FROM status_mutes WHERE jid = ?1", [jid])
    };
    match out {
        Ok(_) => true,
        Err(e) => {
            log::warn!("set_muted failed: {e}");
            false
        }
    }
}

/// Whether `jid`'s statuses are muted locally.
pub fn is_muted(conn: &Connection, jid: &str) -> bool {
    match conn
        .query_row("SELECT 1 FROM status_mutes WHERE jid = ?1", [jid], |_| {
            Ok(())
        })
        .optional()
    {
        Ok(Some(())) => true,
        Ok(None) => false,
        Err(e) => {
            log::warn!("is_muted failed: {e}");
            false
        }
    }
}

fn muted_set(conn: &Connection) -> HashSet<String> {
    let Ok(mut stmt) = conn.prepare("SELECT jid FROM status_mutes") else {
        return HashSet::new();
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return HashSet::new();
    };
    rows.flatten().collect()
}

/// Active rows at `now_ms` (not revoked, not flagged expired, younger than
/// 24h), newest first.
pub fn list_statuses(conn: &Connection, now_ms: i64) -> Vec<StatusRow> {
    ensure_status_columns(conn);
    let cutoff = now_ms.saturating_sub(STATUS_TTL_MS);
    let Ok(mut stmt) = conn.prepare(&format!(
        "SELECT {STATUS_COLS} FROM statuses
         WHERE revoked = 0 AND expired = 0 AND ts_ms > ?1
         ORDER BY ts_ms DESC, status_id ASC"
    )) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([cutoff], row_from) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

/// Active senders at `now_ms`, latest status first (ties by JID).
pub fn list_active_senders(conn: &Connection, now_ms: i64) -> Vec<SenderSummary> {
    let muted = muted_set(conn);
    let mut by_sender: HashMap<String, SenderSummary> = HashMap::new();
    for row in list_statuses(conn, now_ms) {
        let entry = by_sender
            .entry(row.sender_jid.clone())
            .or_insert_with(|| SenderSummary {
                sender_jid: row.sender_jid.clone(),
                latest_ts_ms: row.ts_ms,
                count: 0,
                muted: muted.contains(&row.sender_jid),
                unseen: 0,
            });
        entry.count += 1;
        entry.latest_ts_ms = entry.latest_ts_ms.max(row.ts_ms);
        if !row.seen {
            entry.unseen += 1;
        }
    }
    let mut out: Vec<SenderSummary> = by_sender.into_values().collect();
    out.sort_by(|a, b| {
        b.latest_ts_ms
            .cmp(&a.latest_ts_ms)
            .then_with(|| a.sender_jid.cmp(&b.sender_jid))
    });
    out
}

/// Mark exactly the given segment ids seen (V9, Task 9v): status seen
/// is per segment, never per sender. Returns how many rows flipped.
pub fn mark_seen(conn: &Connection, status_ids: &[String]) -> usize {
    ensure_status_columns(conn);
    let mut flipped = 0usize;
    for id in status_ids {
        match conn.execute(
            "UPDATE statuses SET seen = 1 WHERE status_id = ?1 AND seen = 0",
            [id.as_str()],
        ) {
            Ok(n) => flipped += n,
            Err(e) => log::warn!("mark_seen failed: {e}"),
        }
    }
    flipped
}

/// Mark every stored status of `sender_jid` seen. True when the write landed.
pub fn mark_sender_seen(conn: &Connection, sender_jid: &str) -> bool {
    ensure_status_columns(conn);
    match conn.execute(
        "UPDATE statuses SET seen = 1 WHERE sender_jid = ?1 AND seen = 0",
        [sender_jid],
    ) {
        Ok(_) => true,
        Err(e) => {
            log::warn!("mark_sender_seen failed: {e}");
            false
        }
    }
}

/// Own account JIDs (PN and LID forms) from the `account` row; used to put
/// the self-status section first and to exclude self from recipients.
pub fn own_jids(conn: &Connection) -> Vec<String> {
    let Ok(mut stmt) = conn.prepare("SELECT pn, lid FROM account") else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?,
            r.get::<_, Option<String>>(1)?,
        ))
    }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows.flatten() {
        if let Some(pn) = row.0.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.push(if pn.contains('@') {
                pn.to_string()
            } else {
                format!("{pn}@s.whatsapp.net")
            });
        }
        if let Some(lid) = row.1.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.push(if lid.contains('@') {
                lid.to_string()
            } else {
                format!("{lid}@lid")
            });
        }
    }
    out
}

/// Persist the status audience (mode + explicit user list) in `settings_kv`.
pub fn set_audience(conn: &Connection, mode: &str, user_jids: &[String]) -> bool {
    let users = user_jids.join(",");
    let stmt = "INSERT INTO settings_kv(key, value) VALUES (?1, ?2)
                ON CONFLICT(key) DO UPDATE SET value = excluded.value";
    conn.execute(stmt, rusqlite::params![AUDIENCE_MODE_KEY, mode])
        .and_then(|_| conn.execute(stmt, rusqlite::params![AUDIENCE_USERS_KEY, users]))
        .map(|_| true)
        .unwrap_or_else(|e| {
            log::warn!("set_audience failed: {e}");
            false
        })
}

/// The persisted audience: `(mode, user_jids)`, defaulting to
/// `("contacts", [])` before any `StatusPrivacyUpdate` lands. Unknown
/// modes are preserved verbatim (never silently widened to contacts).
pub fn audience(conn: &Connection) -> (String, Vec<String>) {
    let get = |key: &str| -> Option<String> {
        conn.query_row("SELECT value FROM settings_kv WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()
        .ok()
        .flatten()
    };
    let mode = get(AUDIENCE_MODE_KEY)
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| "contacts".to_string());
    let users = get(AUDIENCE_USERS_KEY)
        .map(|v| {
            v.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    (mode, users)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const NOW_MS: i64 = 1_800_000_000_000;

    fn row(id: &str, sender: &str, ts_ms: i64) -> StatusRow {
        StatusRow {
            status_id: id.into(),
            sender_jid: sender.into(),
            ts_ms,
            kind: "text".into(),
            body: "hello".into(),
            media_id: None,
            privacy: "contacts".into(),
            revoked: false,
            expired: false,
            seen: false,
            recipients: Vec::new(),
            ..Default::default()
        }
    }

    fn open() -> rusqlite::Connection {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Keep the tempdir alive for the connection's lifetime in tests by
        // leaking via a static is unnecessary: the db file lives under the
        // process temp dir and the connection holds it open.
        std::mem::forget(dir);
        conn
    }

    #[test]
    fn status_expired_rows_excluded() {
        let conn = open();
        let hour = 3_600_000i64;
        assert!(upsert_status(
            &conn,
            &row("fresh", "a@s.whatsapp.net", NOW_MS - hour)
        ));
        assert!(upsert_status(
            &conn,
            &row("old", "b@s.whatsapp.net", NOW_MS - 25 * hour)
        ));
        let active = list_statuses(&conn, NOW_MS);
        assert_eq!(active.len(), 1, "expired row must be excluded: {active:?}");
        assert_eq!(active[0].status_id, "fresh");
        let senders = list_active_senders(&conn, NOW_MS);
        assert_eq!(senders.len(), 1);
        assert_eq!(senders[0].sender_jid, "a@s.whatsapp.net");
        assert_eq!(senders[0].count, 1);
        assert!(!senders[0].muted);
    }

    #[test]
    fn status_mute_persists() {
        let conn = open();
        assert!(set_muted(&conn, "a@s.whatsapp.net", true));
        assert!(is_muted(&conn, "a@s.whatsapp.net"));
        // Idempotent re-mute, then unmute.
        assert!(set_muted(&conn, "a@s.whatsapp.net", true));
        assert!(is_muted(&conn, "a@s.whatsapp.net"));
        assert!(set_muted(&conn, "a@s.whatsapp.net", false));
        assert!(!is_muted(&conn, "a@s.whatsapp.net"));
    }

    #[test]
    fn status_revoke_sets_flag_and_hides_row() {
        let conn = open();
        assert!(upsert_status(&conn, &row("s1", "a@s.whatsapp.net", NOW_MS)));
        assert!(revoke_status(&conn, "s1"));
        let stored = get_status(&conn, "s1").expect("revoked row stays stored");
        assert!(stored.revoked);
        assert!(list_statuses(&conn, NOW_MS).is_empty());
        // Revoking an unknown id changes nothing.
        assert!(!revoke_status(&conn, "missing"));
    }

    #[test]
    fn status_replayed_insert_does_not_resurrect_revoked() {
        let conn = open();
        assert!(upsert_status(&conn, &row("s1", "a@s.whatsapp.net", NOW_MS)));
        assert!(revoke_status(&conn, "s1"));
        // Redelivery of the original insert must not flip revoked back.
        assert!(upsert_status(&conn, &row("s1", "a@s.whatsapp.net", NOW_MS)));
        let stored = get_status(&conn, "s1").expect("row still stored");
        assert!(stored.revoked, "revoked must survive replay: {stored:?}");
        assert!(list_statuses(&conn, NOW_MS).is_empty());
    }

    #[test]
    fn status_recipients_roundtrip_and_survive_empty_replay() {
        let conn = open();
        let mut with_recipients = row("s1", "me@s.whatsapp.net", NOW_MS);
        with_recipients.recipients = vec!["a@s.whatsapp.net".into(), "b@s.whatsapp.net".into()];
        assert!(upsert_status(&conn, &with_recipients));
        let stored = get_status(&conn, "s1").expect("row stored");
        assert_eq!(
            stored.recipients,
            vec![
                "a@s.whatsapp.net".to_string(),
                "b@s.whatsapp.net".to_string()
            ]
        );
        // An incoming-style replay carrying no recipients preserves the set.
        assert!(upsert_status(
            &conn,
            &row("s1", "me@s.whatsapp.net", NOW_MS)
        ));
        let stored = get_status(&conn, "s1").expect("row still stored");
        assert_eq!(stored.recipients.len(), 2);
    }

    /// V9 (Task 9v): seen is marked per segment id, not per sender —
    /// marking 1 of 3 segments leaves the sender with 2 unseen.
    #[test]
    fn mark_seen_by_segment_ids_only() {
        let conn = open();
        for id in ["s1", "s2", "s3"] {
            assert!(upsert_status(&conn, &row(id, "a@s.whatsapp.net", NOW_MS)));
        }
        assert_eq!(mark_seen(&conn, &["s2".to_string()]), 1);
        assert!(get_status(&conn, "s2").unwrap().seen);
        assert!(!get_status(&conn, "s1").unwrap().seen);
        let senders = list_active_senders(&conn, NOW_MS);
        assert_eq!(senders.len(), 1);
        assert_eq!(senders[0].unseen, 2);
        // Re-marking is a no-op count.
        assert_eq!(mark_seen(&conn, &["s2".to_string()]), 0);
    }
}
