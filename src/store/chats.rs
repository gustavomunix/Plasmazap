// SPDX-License-Identifier: GPL-3.0-or-later
//! `chats` rows, idempotent upserts and LID∼PN alias dedup at the store boundary.

use rusqlite::Connection;

/// One row of `chats` (§6). `Default` is the blank slate for tests and stub inserts.
#[derive(Debug, Clone, Default)]
pub struct ChatRow {
    pub jid: String,
    pub kind: String,
    pub name: String,
    pub avatar_id: Option<String>,
    pub last_msg_key: Option<String>,
    pub last_ts: i64,
    pub unread: i64,
    pub unread_mention: i64,
    pub pinned_ts: i64,
    pub muted_until: i64,
    pub archived: bool,
    pub locked: bool,
    pub favorite: bool,
    pub ephemeral_secs: Option<i64>,
    pub draft: String,
    pub parent_community: Option<String>,
    pub read_only: bool,
    pub cleared_ts: i64,
}

/// JID user part (before `@`); the LID∼PN signal used for store-boundary dedup.
fn user_part(jid: &str) -> &str {
    jid.split('@').next().unwrap_or(jid)
}

fn lookup_alias(conn: &Connection, alias: &str) -> Result<Option<String>, rusqlite::Error> {
    conn.query_row(
        "SELECT canonical FROM jid_alias WHERE alias = ?1",
        [alias],
        |r| r.get(0),
    )
    .map(Some)
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        other => Err(other),
    })
}

fn record_alias(conn: &Connection, alias: &str, canonical: &str) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO jid_alias(alias, canonical) VALUES (?1, ?2) ON CONFLICT(alias) DO NOTHING",
        [alias, canonical],
    )?;
    Ok(())
}

/// Insert or replace the chat row for `chat.jid` (after canonicalisation).
/// Storage errors are logged and swallowed so callers never lose traffic.
pub fn upsert_chat(conn: &Connection, chat: &ChatRow) {
    let jid = resolve_canonical(conn, &chat.jid);
    let r = conn.execute(
        "INSERT INTO chats(jid, kind, name, avatar_id, last_msg_key, last_ts,
            unread, unread_mention, pinned_ts, muted_until, archived, locked,
            favorite, ephemeral_secs, draft, parent_community, read_only, cleared_ts)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(jid) DO UPDATE SET
           kind = excluded.kind, name = excluded.name, avatar_id = excluded.avatar_id,
           last_msg_key = excluded.last_msg_key, last_ts = excluded.last_ts,
           unread = excluded.unread, unread_mention = excluded.unread_mention,
           pinned_ts = excluded.pinned_ts, muted_until = excluded.muted_until,
           archived = excluded.archived, locked = excluded.locked,
           favorite = excluded.favorite, ephemeral_secs = excluded.ephemeral_secs,
           draft = excluded.draft, parent_community = excluded.parent_community,
           read_only = excluded.read_only, cleared_ts = excluded.cleared_ts",
        rusqlite::params![
            jid,
            chat.kind,
            chat.name,
            chat.avatar_id,
            chat.last_msg_key,
            chat.last_ts,
            chat.unread,
            chat.unread_mention,
            chat.pinned_ts,
            chat.muted_until,
            chat.archived,
            chat.locked,
            chat.favorite,
            chat.ephemeral_secs,
            chat.draft,
            chat.parent_community,
            chat.read_only,
            chat.cleared_ts,
        ],
    );
    if let Err(e) = r {
        log::warn!("upsert_chat failed for {jid}: {e}");
    }
}

/// Canonical JID for `jid` via `jid_alias`, recording first sightings.
///
/// Same user part under another domain (LID∼PN) maps to the first-seen
/// canonical JID; unknown JIDs map to themselves. Never fails: on storage
/// errors the input is returned unchanged so traffic still persists.
pub fn resolve_canonical(conn: &Connection, jid: &str) -> String {
    match lookup_alias(conn, jid) {
        Ok(Some(canonical)) => return canonical,
        Ok(None) => {}
        Err(e) => {
            log::warn!("resolve_canonical lookup failed for {jid}: {e}");
            return jid.to_string();
        }
    }
    let seen: Result<Vec<(String, String)>, _> = conn
        .prepare("SELECT alias, canonical FROM jid_alias")
        .and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        });
    match seen {
        Ok(pairs) => {
            let user = user_part(jid);
            for (alias, canonical) in &pairs {
                if alias != jid && user_part(alias) == user {
                    if let Err(e) = record_alias(conn, jid, canonical) {
                        log::warn!("resolve_canonical record failed for {jid}: {e}");
                    }
                    return canonical.clone();
                }
            }
            if let Err(e) = record_alias(conn, jid, jid) {
                log::warn!("resolve_canonical record failed for {jid}: {e}");
            }
            jid.to_string()
        }
        Err(e) => {
            log::warn!("resolve_canonical scan failed for {jid}: {e}");
            jid.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::messages::{upsert_message, MessageRow};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn msg(chat: &str, id: &str, ts: i64) -> MessageRow {
        MessageRow {
            chat: chat.to_string(),
            id: id.to_string(),
            sender: chat.to_string(),
            ts,
            ..Default::default()
        }
    }

    #[test]
    fn lid_pn_alias_dedupes_chat() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Same person sighted first over LID, then over PN: one chat row.
        assert!(upsert_message(&conn, &msg("5511999999999@lid", "m1", 10)));
        assert!(upsert_message(&conn, &msg("5511999999999@s.whatsapp.net", "m2", 20)));
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 1);
        let aliases: i64 = conn
            .query_row(
                "SELECT count(*) FROM jid_alias WHERE alias != canonical",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(aliases, 1);
        // Both messages landed under the canonical (first-seen) chat.
        let canonical = resolve_canonical(&conn, "5511999999999@s.whatsapp.net");
        assert_eq!(canonical, "5511999999999@lid");
        let under_canonical: i64 = conn
            .query_row(
                "SELECT count(*) FROM messages WHERE chat = ?1",
                [&canonical],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(under_canonical, 2);
    }

    #[test]
    fn chats_table_exists() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'chats'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }
}
