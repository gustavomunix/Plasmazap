// SPDX-License-Identifier: GPL-3.0-or-later
//! `contacts` rows (§6). Queries land in Task 2.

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
