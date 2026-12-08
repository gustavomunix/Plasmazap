// SPDX-License-Identifier: GPL-3.0-or-later
//! Group metadata + participants (Task 21, P4-1).
//!
//! Backs the `groups` / `group_participants` tables (schema v2 §6, already
//! migrated): subjects, descriptions and settings persist per group, and the
//! member list persists per group for the info drawer.

use rusqlite::{Connection, OptionalExtension};

/// One row of `groups`: subject/description plus the announce/locked flags
/// the settings page edits. `approval` is the membership-approval mode
/// (`"on"`/`"off"`); `add_mode` the member-add mode (`"admin_add"` /
/// `"all_member_add"`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GroupMeta {
    pub jid: String,
    pub subject: String,
    pub description: String,
    pub owner: Option<String>,
    pub created: i64,
    pub announce: bool,
    pub locked: bool,
    pub approval: String,
    pub add_mode: String,
}

/// One row of `group_participants`. `role` is the crate `ParticipantType`
/// wire string (`"member"`, `"admin"`, `"superadmin"`).
#[derive(Debug, Clone, PartialEq)]
pub struct GroupParticipant {
    pub member: String,
    pub role: String,
}

/// Insert or replace the metadata row for `meta.jid`. `true` on success.
pub fn upsert_group(conn: &Connection, meta: &GroupMeta) -> bool {
    conn.execute(
        "INSERT INTO groups(jid, subject, description, owner, created, announce, locked, approval, add_mode)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(jid) DO UPDATE SET
           subject = excluded.subject, description = excluded.description,
           owner = excluded.owner, created = excluded.created,
           announce = excluded.announce, locked = excluded.locked,
           approval = excluded.approval, add_mode = excluded.add_mode",
        rusqlite::params![
            meta.jid,
            meta.subject,
            meta.description,
            meta.owner,
            meta.created,
            meta.announce as i64,
            meta.locked as i64,
            meta.approval,
            meta.add_mode,
        ],
    )
    .is_ok()
}

/// Metadata row for `jid`, or `None` when the group was never stored.
pub fn get_group(conn: &Connection, jid: &str) -> Option<GroupMeta> {
    conn.query_row(
        "SELECT jid, subject, description, owner, created, announce, locked, approval, add_mode
         FROM groups WHERE jid = ?1",
        [jid],
        |r| {
            Ok(GroupMeta {
                jid: r.get(0)?,
                subject: r.get(1)?,
                description: r.get(2)?,
                owner: r.get(3)?,
                created: r.get(4)?,
                announce: r.get::<_, i64>(5)? != 0,
                locked: r.get::<_, i64>(6)? != 0,
                approval: r.get(7)?,
                add_mode: r.get(8)?,
            })
        },
    )
    .optional()
    .unwrap_or(None)
}

/// Replace the stored subject. `false` when no row exists for `jid`.
pub fn set_subject(conn: &Connection, jid: &str, subject: &str) -> bool {
    matches!(
        conn.execute(
            "UPDATE groups SET subject = ?1 WHERE jid = ?2",
            rusqlite::params![subject, jid],
        ),
        Ok(1)
    )
}

/// Replace the stored description. `false` when no row exists for `jid`.
pub fn set_description(conn: &Connection, jid: &str, description: &str) -> bool {
    matches!(
        conn.execute(
            "UPDATE groups SET description = ?1 WHERE jid = ?2",
            rusqlite::params![description, jid],
        ),
        Ok(1)
    )
}

/// Replace the announce/locked flags (`None` leaves that flag alone).
/// `false` when no row exists for `jid`.
pub fn set_flags(
    conn: &Connection,
    jid: &str,
    announce: Option<bool>,
    locked: Option<bool>,
) -> bool {
    if announce.is_none() && locked.is_none() {
        return false;
    }
    let mut ok = false;
    if let Some(a) = announce {
        ok |= matches!(
            conn.execute(
                "UPDATE groups SET announce = ?1 WHERE jid = ?2",
                rusqlite::params![a as i64, jid],
            ),
            Ok(1)
        );
    }
    if let Some(l) = locked {
        ok |= matches!(
            conn.execute(
                "UPDATE groups SET locked = ?1 WHERE jid = ?2",
                rusqlite::params![l as i64, jid],
            ),
            Ok(1)
        );
    }
    ok
}

/// Insert or replace one participant row. `true` on success.
pub fn upsert_participant(conn: &Connection, jid: &str, member: &str, role: &str) -> bool {
    conn.execute(
        "INSERT INTO group_participants(jid, member, role) VALUES (?1,?2,?3)
         ON CONFLICT(jid, member) DO UPDATE SET role = excluded.role",
        rusqlite::params![jid, member, role],
    )
    .is_ok()
}

/// Drop one participant row. `false` when the row did not exist.
pub fn remove_participant(conn: &Connection, jid: &str, member: &str) -> bool {
    matches!(
        conn.execute(
            "DELETE FROM group_participants WHERE jid = ?1 AND member = ?2",
            rusqlite::params![jid, member],
        ),
        Ok(1)
    )
}

/// Replace one participant's role. `false` when the row did not exist.
pub fn set_role(conn: &Connection, jid: &str, member: &str, role: &str) -> bool {
    matches!(
        conn.execute(
            "UPDATE group_participants SET role = ?1 WHERE jid = ?2 AND member = ?3",
            rusqlite::params![role, jid, member],
        ),
        Ok(1)
    )
}

/// Insert a default metadata row for `jid` when none exists (notification
/// intake for a group the history sync never listed). `true` on success.
pub fn ensure_group(conn: &Connection, jid: &str) -> bool {
    conn.execute(
        "INSERT INTO groups(jid) VALUES (?1) ON CONFLICT(jid) DO NOTHING",
        [jid],
    )
    .is_ok()
}

/// Replace the stored membership-approval mode (`"on"`/`"off"`).
/// `false` when no row exists for `jid`.
pub fn set_approval(conn: &Connection, jid: &str, approval: &str) -> bool {
    matches!(
        conn.execute(
            "UPDATE groups SET approval = ?1 WHERE jid = ?2",
            rusqlite::params![approval, jid],
        ),
        Ok(1)
    )
}

/// Replace the stored member-add mode (`"admin_add"`/`"all_member_add"`).
/// `false` when no row exists for `jid`.
pub fn set_add_mode(conn: &Connection, jid: &str, add_mode: &str) -> bool {
    matches!(
        conn.execute(
            "UPDATE groups SET add_mode = ?1 WHERE jid = ?2",
            rusqlite::params![add_mode, jid],
        ),
        Ok(1)
    )
}

/// Every stored participant of `jid`, ordered by member JID.
pub fn list_participants(conn: &Connection, jid: &str) -> Vec<GroupParticipant> {
    conn.prepare("SELECT member, role FROM group_participants WHERE jid = ?1 ORDER BY member")
        .and_then(|mut q| {
            q.query_map([jid], |r| {
                Ok(GroupParticipant {
                    member: r.get(0)?,
                    role: r.get(1)?,
                })
            })?
            .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const G: &str = "123@g.us";

    fn open_db() -> (tempfile::TempDir, rusqlite::Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, conn)
    }

    fn meta() -> GroupMeta {
        GroupMeta {
            jid: G.to_string(),
            subject: "Hiking club".to_string(),
            description: "weekend hikes".to_string(),
            owner: Some("owner@s.whatsapp.net".to_string()),
            created: 1_700_000_000,
            announce: false,
            locked: false,
            approval: "off".to_string(),
            add_mode: "all_member_add".to_string(),
        }
    }

    #[test]
    fn upsert_and_get_roundtrip() {
        let (_d, conn) = open_db();
        assert!(upsert_group(&conn, &meta()));
        let got = get_group(&conn, G).expect("group row");
        assert_eq!(got, meta());
    }

    #[test]
    fn subject_update_is_idempotent() {
        let (_d, conn) = open_db();
        assert!(upsert_group(&conn, &meta()));
        assert!(set_subject(&conn, G, "Hiking club"));
        assert!(set_subject(&conn, G, "Hiking club"));
        assert_eq!(get_group(&conn, G).unwrap().subject, "Hiking club");
        assert!(set_subject(&conn, G, "Alpine club"));
        assert_eq!(get_group(&conn, G).unwrap().subject, "Alpine club");
    }

    #[test]
    fn participants_add_promote_remove() {
        let (_d, conn) = open_db();
        assert!(upsert_group(&conn, &meta()));
        assert!(upsert_participant(&conn, G, "a@s.whatsapp.net", "member"));
        assert!(upsert_participant(&conn, G, "b@s.whatsapp.net", "member"));
        assert!(set_role(&conn, G, "a@s.whatsapp.net", "admin"));
        let members = list_participants(&conn, G);
        assert_eq!(members.len(), 2);
        assert!(
            members
                .iter()
                .any(|p| p.member == "a@s.whatsapp.net" && p.role == "admin")
        );
        assert!(remove_participant(&conn, G, "b@s.whatsapp.net"));
        assert!(!remove_participant(&conn, G, "b@s.whatsapp.net"));
        let members = list_participants(&conn, G);
        assert_eq!(members.len(), 1);
    }

    #[test]
    fn settings_flags_roundtrip() {
        let (_d, conn) = open_db();
        assert!(upsert_group(&conn, &meta()));
        assert!(set_flags(&conn, G, Some(true), Some(true)));
        let got = get_group(&conn, G).unwrap();
        assert!(got.announce);
        assert!(got.locked);
        // Partial update leaves the other flag alone.
        assert!(set_flags(&conn, G, Some(false), None));
        let got = get_group(&conn, G).unwrap();
        assert!(!got.announce);
        assert!(got.locked);
    }
}
