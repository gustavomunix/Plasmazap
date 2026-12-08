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

/// JID domain (after `@`); empty when the JID carries none.
fn domain_part(jid: &str) -> &str {
    jid.split('@').nth(1).unwrap_or("")
}

/// True for the two user-identity domains whose numeric parts name the same
/// person across LID∼PN aliases. Every other domain (groups, newsletters,
/// status, …) is a different chat kind and must never alias into these.
fn is_user_domain(domain: &str) -> bool {
    matches!(domain, "s.whatsapp.net" | "lid")
}

/// True for direct-message chats (user-identity domains only). Used by the
/// sender-name fallback so a group's row never takes a member's push name.
pub fn is_dm_jid(jid: &str) -> bool {
    is_user_domain(domain_part(jid))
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
/// `last_ts`/`unread` only advance monotonically so an out-of-order replay
/// of an older snapshot can never regress them; the chat `name` never
/// regresses either (a stored real name survives an empty or fallback
/// replay, mirroring the ranked name chain). Every other column stays
/// last-writer-wins. Storage errors are logged and swallowed so callers
/// never lose traffic.
pub fn upsert_chat(conn: &Connection, chat: &ChatRow) {
    let jid = resolve_canonical(conn, &chat.jid);
    let name = pick_chat_name(conn, &jid, &chat.name);
    let r = conn.execute(
        "INSERT INTO chats(jid, kind, name, avatar_id, last_msg_key, last_ts,
            unread, unread_mention, pinned_ts, muted_until, archived, locked,
            favorite, ephemeral_secs, draft, parent_community, read_only, cleared_ts)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(jid) DO UPDATE SET
           kind = excluded.kind, name = excluded.name, avatar_id = excluded.avatar_id,
           last_msg_key = excluded.last_msg_key,
           last_ts = max(last_ts, excluded.last_ts),
           unread = max(unread, excluded.unread),
           unread_mention = excluded.unread_mention,
           pinned_ts = excluded.pinned_ts, muted_until = excluded.muted_until,
           archived = excluded.archived, locked = excluded.locked,
           favorite = excluded.favorite, ephemeral_secs = excluded.ephemeral_secs,
           draft = excluded.draft, parent_community = excluded.parent_community,
           read_only = excluded.read_only, cleared_ts = excluded.cleared_ts",
        rusqlite::params![
            jid,
            chat.kind,
            name,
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
/// Same user part under the other user-identity domain (LID∼PN) maps to
/// the first-seen canonical JID; unknown JIDs map to themselves. Merges
/// never cross chat kinds: a group (`g.us`) or any other non-user domain
/// only ever maps within its own domain. Never fails: on storage errors
/// the input is returned unchanged so traffic still persists.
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
            let domain = domain_part(jid);
            for (alias, canonical) in &pairs {
                if alias == jid || user_part(alias) != user {
                    continue;
                }
                // Kind guard: LID∼PN aliasing applies only within the
                // user-identity pair; every other domain merges only with
                // itself, so a group `N@g.us` never folds into a user
                // `N@s.whatsapp.net` sharing the numeric part.
                let alias_domain = domain_part(alias);
                let same_kind = if is_user_domain(domain) || is_user_domain(alias_domain) {
                    is_user_domain(domain) && is_user_domain(alias_domain)
                } else {
                    alias_domain == domain
                };
                if !same_kind {
                    continue;
                }
                if let Err(e) = record_alias(conn, jid, canonical) {
                    log::warn!("resolve_canonical record failed for {jid}: {e}");
                }
                return canonical.clone();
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

/// Record an explicit LID∼PN pair learned from the wire (contact actions,
/// history-sync mappings): `alias` (usually the `@lid` JID) names the same
/// person as `canonical` (usually the `@s.whatsapp.net` JID). Explicit pairs
/// overwrite first-seen guesses so a learned mapping always wins over a
/// coincidence. Storage errors are logged and swallowed like every other
/// store-boundary write.
pub fn link_alias(conn: &Connection, alias: &str, canonical: &str) {
    if alias.is_empty() || canonical.is_empty() || alias == canonical {
        return;
    }
    if let Err(e) = conn.execute(
        "INSERT INTO jid_alias(alias, canonical) VALUES (?1, ?2)
         ON CONFLICT(alias) DO UPDATE SET canonical = excluded.canonical",
        [alias, canonical],
    ) {
        log::warn!("link_alias failed for {alias}: {e}");
    }
}

/// Phone-number JID for a `@lid` JID via the learned LID∼PN mapping: exact
/// alias first, else the same-user entry under the phone domain. `None` when
/// unmapped, or when `jid` is not a `@lid` JID.
pub fn pn_for_lid(conn: &Connection, jid: &str) -> Option<String> {
    if domain_part(jid) != "lid" {
        return None;
    }
    match lookup_alias(conn, jid) {
        Ok(Some(canon)) if domain_part(&canon) == "s.whatsapp.net" => return Some(canon),
        Err(e) => {
            log::warn!("pn_for_lid lookup failed for {jid}: {e}");
            return None;
        }
        _ => {}
    }
    lid_counterpart(conn, jid)
}

/// Same-user phone JID for a LID, found by scanning learned pairs (covers
/// mappings learned under either direction before an exact alias existed).
fn lid_counterpart(conn: &Connection, jid: &str) -> Option<String> {
    let user = user_part(jid);
    let pairs: Vec<(String, String)> = conn
        .prepare("SELECT alias, canonical FROM jid_alias")
        .and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    pairs.into_iter().find_map(|(alias, canonical)| {
        if domain_part(&canonical) != "s.whatsapp.net" {
            return None;
        }
        (user_part(&alias) == user || user_part(&canonical) == user).then_some(canonical)
    })
}

/// LID JID for a phone-number JID via the learned mapping (reverse of
/// [`pn_for_lid`]): exact reverse alias first, else the same-user scan.
/// `None` when unmapped, or when `jid` is not a `@s.whatsapp.net` JID.
pub fn lid_for_pn(conn: &Connection, jid: &str) -> Option<String> {
    if domain_part(jid) != "s.whatsapp.net" {
        return None;
    }
    let pairs: Vec<(String, String)> = conn
        .prepare("SELECT alias, canonical FROM jid_alias")
        .and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    let user = user_part(jid);
    pairs.into_iter().find_map(|(alias, canonical)| {
        if domain_part(&alias) != "lid" || user_part(&canonical) != user {
            return None;
        }
        Some(alias)
    })
}

/// Incoming chat name for [`upsert_chat`]: the stored name wins when it is
/// real and the incoming one is empty or a mere fallback, so a replayed
/// older snapshot can never clobber a learned name; otherwise the incoming
/// (fresh snapshot) wins. Ranked writes should still go through
/// `store::names::set_chat_name`.
fn pick_chat_name(conn: &Connection, jid: &str, incoming: &str) -> String {
    if incoming.trim().is_empty() {
        let stored: String = conn
            .query_row("SELECT name FROM chats WHERE jid = ?1", [jid], |r| r.get(0))
            .unwrap_or_default();
        if !stored.trim().is_empty() {
            return stored;
        }
        return String::new();
    }
    // A fallback replay (raw JID / formatted phone) never beats a real name.
    // `names` is the ranking authority; a local fallback check here avoids a
    // module cycle (names depends on chats).
    let user = user_part(jid);
    let looks_fallback =
        incoming == jid || incoming == user || looks_like_phone_name(incoming);
    if looks_fallback {
        let stored: String = conn
            .query_row("SELECT name FROM chats WHERE jid = ?1", [jid], |r| r.get(0))
            .unwrap_or_default();
        if !stored.trim().is_empty() && !looks_like_phone_name(stored.trim()) && stored.trim() != jid {
            return stored;
        }
    }
    incoming.to_string()
}

/// A phone-looking display string (`+` plus digits/separators): an
/// auto-derived fallback, not a real name. Mirrors `names::is_fallback_name`
/// without the dependency.
fn looks_like_phone_name(name: &str) -> bool {
    let mut chars = name.chars();
    if chars.next() != Some('+') {
        return false;
    }
    let mut digits = 0;
    for c in chars {
        if c.is_ascii_digit() {
            digits += 1;
        } else if !matches!(c, ' ' | '-' | '(' | ')') {
            return false;
        }
    }
    digits > 0
}

/// Chat-list filter chips (§7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatFilter {
    All,
    Unread,
    Favorites,
    Groups,
    Archived,
}

/// `chats` columns in row-mapping order.
pub const CHAT_COLS: &str = "jid, kind, name, avatar_id, last_msg_key, last_ts,
    unread, unread_mention, pinned_ts, muted_until, archived, locked,
    favorite, ephemeral_secs, draft, parent_community, read_only, cleared_ts";

fn row_to_chat(r: &rusqlite::Row<'_>) -> Result<ChatRow, rusqlite::Error> {
    Ok(ChatRow {
        jid: r.get(0)?,
        kind: r.get(1)?,
        name: r.get(2)?,
        avatar_id: r.get(3)?,
        last_msg_key: r.get(4)?,
        last_ts: r.get(5)?,
        unread: r.get(6)?,
        unread_mention: r.get(7)?,
        pinned_ts: r.get(8)?,
        muted_until: r.get(9)?,
        archived: r.get(10)?,
        locked: r.get(11)?,
        favorite: r.get(12)?,
        ephemeral_secs: r.get(13)?,
        draft: r.get(14)?,
        parent_community: r.get(15)?,
        read_only: r.get(16)?,
        cleared_ts: r.get(17)?,
    })
}

/// Newest-relevant-first chat window for the list model (pinned first,
/// then by recency). Storage errors yield an empty window and a warning.
pub fn list_chats(conn: &Connection, filter: ChatFilter, limit: i64, offset: i64) -> Vec<ChatRow> {
    let predicate = match filter {
        ChatFilter::All => "1 = 1",
        ChatFilter::Unread => "unread > 0",
        ChatFilter::Favorites => "favorite = 1",
        ChatFilter::Groups => "kind IN ('group', 'community')",
        ChatFilter::Archived => "archived = 1",
    };
    let sql = format!(
        "SELECT {CHAT_COLS} FROM chats WHERE {predicate}
         ORDER BY (pinned_ts > 0) DESC, pinned_ts DESC, last_ts DESC
         LIMIT ?1 OFFSET ?2"
    );
    match conn.prepare(&sql).and_then(|mut q| {
        q.query_map([limit, offset], row_to_chat)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("list_chats failed: {e}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::messages::{MessageRow, upsert_message};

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
    fn alias_never_merges_group_and_user() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Same numeric part, different kinds: group first, then user.
        upsert_chat(&conn, &ChatRow {
            jid: "12345@g.us".to_string(),
            kind: "group".to_string(),
            ..ChatRow::default()
        });
        upsert_chat(&conn, &ChatRow {
            jid: "12345@s.whatsapp.net".to_string(),
            kind: "dm".to_string(),
            ..ChatRow::default()
        });
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 2);
        assert_eq!(resolve_canonical(&conn, "12345@g.us"), "12345@g.us");
        assert_eq!(
            resolve_canonical(&conn, "12345@s.whatsapp.net"),
            "12345@s.whatsapp.net"
        );
        // Reverse sighting order stays split too.
        upsert_chat(&conn, &ChatRow {
            jid: "67890@s.whatsapp.net".to_string(),
            kind: "dm".to_string(),
            ..ChatRow::default()
        });
        upsert_chat(&conn, &ChatRow {
            jid: "67890@g.us".to_string(),
            kind: "group".to_string(),
            ..ChatRow::default()
        });
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 4);
    }

    #[test]
    fn out_of_order_replay_does_not_regress_unread() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let row = |last_ts, unread| ChatRow {
            jid: "c@s.whatsapp.net".to_string(),
            last_ts,
            unread,
            ..ChatRow::default()
        };
        upsert_chat(&conn, &row(100, 5));
        // Stale replay of an older snapshot must not move the counters back.
        upsert_chat(&conn, &row(50, 2));
        let (last_ts, unread): (i64, i64) = conn
            .query_row("SELECT last_ts, unread FROM chats", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((last_ts, unread), (100, 5));
        // A newer snapshot still advances.
        upsert_chat(&conn, &row(120, 6));
        let (last_ts, unread): (i64, i64) = conn
            .query_row("SELECT last_ts, unread FROM chats", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((last_ts, unread), (120, 6));
    }

    #[test]
    fn list_chats_filter_unread() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for (jid, unread) in [("a@x", 5), ("b@x", 0), ("c@x", 0)] {
            upsert_chat(
                &conn,
                &ChatRow { jid: jid.to_string(), unread, ..ChatRow::default() },
            );
        }
        let got = list_chats(&conn, ChatFilter::Unread, 10, 0);
        assert_eq!(got.iter().map(|c| c.jid.clone()).collect::<Vec<_>>(), ["a@x"]);
        assert_eq!(list_chats(&conn, ChatFilter::All, 10, 0).len(), 3);
        assert!(list_chats(&conn, ChatFilter::Favorites, 10, 0).is_empty());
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
