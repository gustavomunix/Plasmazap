// SPDX-License-Identifier: GPL-3.0-or-later
//! `contacts` rows (§6). Queries land in Task 2.

use rusqlite::OptionalExtension;

/// One row of `contacts`.
#[derive(Debug, Clone, Default)]
pub struct ContactRow {
    pub jid: String,
    pub push_name: String,
    pub saved_name: String,
    pub business_name: String,
    pub about: String,
    pub avatar_id: Option<String>,
    pub blocked: bool,
    pub is_on_wa: bool,
}

/// Insert or replace the contact row for `contact.jid` (after
/// canonicalisation, so LID∼PN sightings of one person share a single row).
/// Storage errors are logged and swallowed so intake never loses traffic.
pub fn upsert_contact(conn: &rusqlite::Connection, contact: &ContactRow) {
    let jid = super::chats::resolve_canonical(conn, &contact.jid);
    if let Err(e) = conn.execute(
        "INSERT INTO contacts(jid, push_name, saved_name, business_name, about,
            avatar_id, blocked, is_on_wa)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(jid) DO UPDATE SET
           push_name = excluded.push_name, saved_name = excluded.saved_name,
           business_name = excluded.business_name, about = excluded.about,
           avatar_id = excluded.avatar_id, blocked = excluded.blocked,
           is_on_wa = excluded.is_on_wa",
        rusqlite::params![
            jid,
            contact.push_name,
            contact.saved_name,
            contact.business_name,
            contact.about,
            contact.avatar_id,
            contact.blocked,
            contact.is_on_wa,
        ],
    ) {
        log::warn!("upsert_contact failed for {}: {e}", contact.jid);
    }
}

fn row_from(r: &rusqlite::Row<'_>) -> rusqlite::Result<ContactRow> {
    Ok(ContactRow {
        jid: r.get(0)?,
        push_name: r.get(1)?,
        saved_name: r.get(2)?,
        business_name: r.get(3)?,
        about: r.get(4)?,
        avatar_id: r.get(5)?,
        blocked: r.get::<_, i64>(6)? != 0,
        is_on_wa: r.get::<_, i64>(7)? != 0,
    })
}

const CONTACT_COLS: &str =
    "jid, push_name, saved_name, business_name, about, avatar_id, blocked, is_on_wa";

/// One contact by JID (canonicalised), or `None` when unknown.
pub fn get_contact(conn: &rusqlite::Connection, jid: &str) -> Option<ContactRow> {
    let canon = super::chats::resolve_canonical(conn, jid);
    let sql = format!("SELECT {CONTACT_COLS} FROM contacts WHERE jid = ?1");
    conn.prepare_cached(&sql)
        .and_then(|mut q| q.query_row([&canon], row_from).optional())
        .unwrap_or(None)
}

/// Prefix search for new-chat lookup (Task 27): display names and JIDs
/// whose lowercase form starts with the trimmed, lowercased query.
/// `%`/`_` in the query are escaped so they match literally.
pub fn search_prefix(conn: &rusqlite::Connection, query: &str) -> Vec<ContactRow> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let pat = format!(
        "{}%",
        q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
    );
    let sql = format!(
        "SELECT {CONTACT_COLS} FROM contacts
         WHERE lower(saved_name) LIKE ?1 ESCAPE '\\'
            OR lower(push_name) LIKE ?1 ESCAPE '\\'
            OR lower(business_name) LIKE ?1 ESCAPE '\\'
            OR lower(jid) LIKE ?1 ESCAPE '\\'
         ORDER BY lower(jid)"
    );
    conn.prepare_cached(&sql)
        .and_then(|mut stmt| {
            stmt.query_map([&pat], row_from)?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

/// Own profile (`account` singleton row): push name and about. Writers
/// update the existing row when one exists (the paired account row),
/// else insert the singleton, so reads via `LIMIT 1` stay unambiguous.
fn set_self_field(conn: &rusqlite::Connection, column: &str, value: &str) {
    let sql = format!("UPDATE account SET {column} = ?1");
    if let Ok(n) = conn.execute(&sql, [value]) {
        if n > 0 {
            return;
        }
    } else {
        log::warn!("set_self_field failed for {column}");
        return;
    }
    let sql = format!("INSERT INTO account(id, {column}) VALUES ('self', ?1)");
    if let Err(e) = conn.execute(&sql, [value]) {
        log::warn!("set_self_profile insert failed for {column}: {e}");
    }
}

/// Persist the own push name locally (after the phone accepted it).
pub fn set_self_name(conn: &rusqlite::Connection, name: &str) {
    set_self_field(conn, "push_name", name);
}

/// Persist the own about/status text locally (after the phone accepted it).
pub fn set_self_about(conn: &rusqlite::Connection, about: &str) {
    set_self_field(conn, "about", about);
}

/// Stored own `(push_name, about)`; empty strings when unset.
pub fn get_self_profile(conn: &rusqlite::Connection) -> (String, String) {
    conn.query_row(
        "SELECT coalesce(push_name,''), coalesce(about,'') FROM account LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap_or_default()
}

/// Record an identity-change notice fingerprint for `jid` in
/// `settings_kv`. Returns `true` only the first time this exact
/// fingerprint is seen (re-delivery of the same event is a no-op), so
/// the intake emits one notice per identity change. Fingerprints are
/// hashes of key material — never the keys themselves.
pub fn record_identity_notice(
    conn: &rusqlite::Connection,
    jid: &str,
    fingerprint: &str,
) -> bool {
    let key = format!("identity_notice:{jid}");
    let current: Option<String> = conn
        .query_row("SELECT value FROM settings_kv WHERE key = ?1", [&key], |r| {
            r.get(0)
        })
        .optional()
        .unwrap_or(None);
    if current.as_deref() == Some(fingerprint) {
        return false;
    }
    if let Err(e) = conn.execute(
        "INSERT INTO settings_kv(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, fingerprint],
    ) {
        log::warn!("record_identity_notice failed: {e}");
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn contact_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "a@s.whatsapp.net".to_string(),
                push_name: "Ann".to_string(),
                ..ContactRow::default()
            },
        );
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "a@s.whatsapp.net".to_string(),
                push_name: "Ann Updated".to_string(),
                saved_name: "Annie".to_string(),
                ..ContactRow::default()
            },
        );
        let (n, push, saved): (i64, String, String) = conn
            .query_row(
                "SELECT count(*), push_name, saved_name FROM contacts",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (n, push.as_str(), saved.as_str()),
            (1, "Ann Updated", "Annie")
        );
        let _ = ContactRow::default();
    }

    #[test]
    fn contact_lid_pn_dedupes() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Same person sighted first over LID, then over PN: one contact row
        // kept under the first-seen canonical JID.
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "5511999999999@lid".to_string(),
                push_name: "Ann".to_string(),
                ..ContactRow::default()
            },
        );
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "5511999999999@s.whatsapp.net".to_string(),
                push_name: "Ann PN".to_string(),
                ..ContactRow::default()
            },
        );
        let (n, jid): (i64, String) = conn
            .query_row("SELECT count(*), jid FROM contacts", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(jid, "5511999999999@lid");
    }

    #[test]
    fn search_prefix_matches_names_and_jid_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "5511987654321@s.whatsapp.net".to_string(),
                push_name: "Ann Push".to_string(),
                saved_name: "Annie Saved".to_string(),
                ..ContactRow::default()
            },
        );
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "anton@x".to_string(),
                push_name: "Anton".to_string(),
                ..ContactRow::default()
            },
        );
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "beta@x".to_string(),
                push_name: "Beta".to_string(),
                ..ContactRow::default()
            },
        );
        let hits = search_prefix(&conn, "ann");
        let jids: Vec<&str> = hits.iter().map(|r| r.jid.as_str()).collect();
        assert_eq!(jids, ["5511987654321@s.whatsapp.net"]);
        let hits = search_prefix(&conn, "ANT");
        let jids: Vec<&str> = hits.iter().map(|r| r.jid.as_str()).collect();
        assert_eq!(jids, ["anton@x"]);
        let hits = search_prefix(&conn, "5511");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].saved_name, "Annie Saved");
        assert!(search_prefix(&conn, "zzz").is_empty());
        assert!(search_prefix(&conn, "  ").is_empty());
    }

    #[test]
    fn get_contact_reads_row_and_misses_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "a@s.whatsapp.net".to_string(),
                push_name: "Ann".to_string(),
                about: "hi".to_string(),
                is_on_wa: true,
                ..ContactRow::default()
            },
        );
        let row = get_contact(&conn, "a@s.whatsapp.net").expect("row");
        assert_eq!(row.push_name, "Ann");
        assert_eq!(row.about, "hi");
        assert!(row.is_on_wa);
        assert!(get_contact(&conn, "ghost@x").is_none());
    }

    #[test]
    fn self_profile_writers_upsert_single_account_row() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert_eq!(get_self_profile(&conn), (String::new(), String::new()));
        set_self_name(&conn, "Me Myself");
        set_self_about(&conn, "busy");
        assert_eq!(
            get_self_profile(&conn),
            ("Me Myself".to_string(), "busy".to_string())
        );
        set_self_name(&conn, "Renamed");
        assert_eq!(
            get_self_profile(&conn),
            ("Renamed".to_string(), "busy".to_string())
        );
        let n: i64 = conn
            .query_row("SELECT count(*) FROM account", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn identity_notice_records_once_per_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(record_identity_notice(&conn, "a@s.whatsapp.net", "fp1"));
        assert!(!record_identity_notice(&conn, "a@s.whatsapp.net", "fp1"));
        assert!(record_identity_notice(&conn, "a@s.whatsapp.net", "fp2"));
        assert!(!record_identity_notice(&conn, "a@s.whatsapp.net", "fp2"));
        assert!(record_identity_notice(&conn, "b@s.whatsapp.net", "fp1"));
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM settings_kv WHERE key LIKE 'identity_notice:%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn contacts_table_exists() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'contacts'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let _ = ContactRow::default();
    }
}
