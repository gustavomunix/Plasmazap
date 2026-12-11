// SPDX-License-Identifier: GPL-3.0-or-later
//! `chats` rows, idempotent upserts and LID∼PN alias dedup at the store boundary.

use rusqlite::{Connection, OptionalExtension};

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
    /// Self-read watermark (V7c): inbound rows at or below it are read.
    pub read_boundary_ts: i64,
    /// Explicitly covered ids beyond the watermark, JSON-encoded (V7c).
    pub read_boundary_ids: Option<String>,
    /// Live mute write seen (V7c): snapshots must not clear `muted_until`.
    pub mute_seen: bool,
    /// Live archive write seen (V7c): snapshots must not clear `archived`.
    pub archive_seen: bool,
    /// Live read state seen (V7c): snapshots must not resurrect `unread`.
    pub unread_seen: bool,
    /// Manual mark-unread (V9): counts as one unread without inflating
    /// the counter; cleared by a read.
    pub unread_marked: bool,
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
    #[cfg(test)]
    super::test_count_query();
    conn.prepare_cached("SELECT canonical FROM jid_alias WHERE alias = ?1")?
        .query_row([alias], |r| r.get(0))
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })
}

/// Inclusive-exclusive range over one `user@` prefix (F2a item 4): every
/// alias/canonical JID with this user part sorts in `[lo, hi)`, so the
/// range scan touches only that user's rows through the `alias` PK (or the
/// V4 `jid_alias(canonical)` index) instead of the whole table.
fn user_prefix_range(user: &str) -> (String, String) {
    (format!("{user}@"), format!("{user}A"))
}

fn record_alias(conn: &Connection, alias: &str, canonical: &str) -> Result<(), rusqlite::Error> {
    #[cfg(test)]
    super::test_count_query();
    conn.execute(
        "INSERT INTO jid_alias(alias, canonical) VALUES (?1, ?2) ON CONFLICT(alias) DO NOTHING",
        [alias, canonical],
    )?;
    Ok(())
}

/// Normalize a typed new-chat target to a chat JID (F3.4): phone numbers
/// (spaces, dashes, parens and a leading `+` are ignored) become PN JIDs,
/// bare JIDs (anything with a non-empty domain) pass through. `None` for
/// empty or undialable input; the dialog shows its error state instead.
pub fn normalize_chat_jid(input: &str) -> Option<String> {
    let typed = input.trim();
    if typed.is_empty() {
        return None;
    }
    if let Some((_, domain)) = typed.split_once('@') {
        if domain.is_empty() {
            return None;
        }
        return Some(typed.to_string());
    }
    let digits: String = typed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    Some(format!("{digits}@s.whatsapp.net"))
}

/// Ensure the dm row for a started chat exists (F3.4: the local half of the
/// Kaidan `addContact` idiom; the server half lands with contact sync).
/// Idempotent: an existing row is never touched. A non-empty `saved_name`
/// fills an empty contact `saved_name` only, preserving every other contact
/// field. Returns the canonical JID, or `None` for undialable input.
pub fn ensure_dm_chat(conn: &Connection, input: &str, saved_name: &str) -> Option<String> {
    let jid = resolve_canonical(conn, normalize_chat_jid(input)?.as_str());
    if let Err(e) = conn.execute(
        "INSERT INTO chats(jid, kind) VALUES (?1, 'dm') ON CONFLICT(jid) DO NOTHING",
        [&jid],
    ) {
        log::warn!("ensure_dm_chat stub failed: {e}");
        return None;
    }
    let wanted = saved_name.trim();
    if !wanted.is_empty() {
        let stored: Option<String> = conn
            .query_row(
                "SELECT saved_name FROM contacts WHERE jid = ?1",
                [&jid],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or(None);
        if stored.as_deref().unwrap_or("").is_empty() {
            let mut contact = super::contacts::ContactRow {
                jid: jid.clone(),
                ..Default::default()
            };
            if let Some(row) = conn
                .query_row(
                    "SELECT push_name, business_name, about, avatar_id, blocked, is_on_wa, username
                     FROM contacts WHERE jid = ?1",
                    [&jid],
                    |r| {
                        Ok(super::contacts::ContactRow {
                            jid: jid.clone(),
                            push_name: r.get(0)?,
                            saved_name: String::new(),
                            business_name: r.get(1)?,
                            about: r.get(2)?,
                            avatar_id: r.get(3)?,
                            blocked: r.get(4)?,
                            is_on_wa: r.get(5)?,
                            username: r.get(6)?,
                        })
                    },
                )
                .optional()
                .unwrap_or(None)
            {
                contact = row;
            }
            contact.saved_name = wanted.to_string();
            super::contacts::upsert_contact(conn, &contact);
        }
    }
    Some(jid)
}

/// Insert or replace the chat row for `chat.jid` (after canonicalisation).
/// `last_ts`/`unread` only advance monotonically so an out-of-order replay
/// of an older snapshot can never regress them — except that a history
/// re-import carrying a stale unread count never resurrects a chat the user
/// already read (`unread = 0` at a watermark strictly newer than the replay:
/// the phone's read state wins over the stale snapshot). Strictly newer
/// (not equal): a count arriving at the same watermark is fresher phone
/// state (same-second traffic never advances the watermark) and still wins
/// by max — pinned by `plan_upsert_inserts_new_and_updates_known`. The chat `name`
/// never regresses either (a stored real name survives an empty or fallback
/// replay, mirroring the ranked name chain). Every other column stays
/// last-writer-wins. Storage errors are logged and swallowed so callers
/// never lose traffic.
pub fn upsert_chat(conn: &Connection, chat: &ChatRow) {
    let jid = resolve_canonical(conn, &chat.jid);
    let name = pick_chat_name(conn, &jid, &chat.name);
    // V7c seeding: a snapshot that reports the chat fully read
    // (`unread = 0`) seeds the watermark at its `last_ts`, so older
    // replay rows arriving afterwards stay read (the pre-V7c heuristic
    // only gated on the counter). Explicit struct watermarks win.
    let seed_boundary = if chat.unread == 0 { chat.last_ts } else { 0 };
    let boundary = chat.read_boundary_ts.max(seed_boundary);
    let r = conn.execute(
        "INSERT INTO chats(jid, kind, name, avatar_id, last_msg_key, last_ts,
            unread, unread_mention, pinned_ts, muted_until, archived, locked,
            favorite, ephemeral_secs, draft, parent_community, read_only, cleared_ts,
            read_boundary_ts, read_boundary_ids, mute_seen, archive_seen, unread_seen,
            unread_marked)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24)
         ON CONFLICT(jid) DO UPDATE SET
           kind = excluded.kind, name = excluded.name, avatar_id = excluded.avatar_id,
           last_msg_key = excluded.last_msg_key,
           last_ts = max(last_ts, excluded.last_ts),
           unread = CASE WHEN unread_seen THEN unread
                    WHEN last_ts > excluded.last_ts AND unread = 0
                    THEN 0 ELSE max(unread, excluded.unread) END,
           unread_mention = excluded.unread_mention,
           pinned_ts = excluded.pinned_ts,
           muted_until = CASE WHEN mute_seen THEN muted_until ELSE excluded.muted_until END,
           archived = CASE WHEN archive_seen THEN archived ELSE excluded.archived END,
           locked = excluded.locked,
           favorite = excluded.favorite, ephemeral_secs = excluded.ephemeral_secs,
           draft = excluded.draft, parent_community = excluded.parent_community,
           read_only = excluded.read_only, cleared_ts = excluded.cleared_ts,
           read_boundary_ts = max(read_boundary_ts, excluded.read_boundary_ts),
           read_boundary_ids = COALESCE(excluded.read_boundary_ids, read_boundary_ids),
           mute_seen = mute_seen OR excluded.mute_seen,
           archive_seen = archive_seen OR excluded.archive_seen,
           unread_seen = unread_seen OR excluded.unread_seen,
           unread_marked = unread_marked OR excluded.unread_marked",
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
            boundary,
            chat.read_boundary_ids,
            chat.mute_seen,
            chat.archive_seen,
            chat.unread_seen,
            chat.unread_marked,
        ],
    );
    if let Err(e) = r {
        log::warn!("upsert_chat failed: {e}");
        return;
    }
    // M-I3 (F5b): a genuine re-add clears any `deleted_chats` tombstone
    // so intake for the chat flows again (see `delete_chat_row`).
    if let Err(e) = conn.execute("DELETE FROM deleted_chats WHERE jid = ?1", [&jid]) {
        log::warn!("upsert_chat tombstone clear failed: {e}");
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
            log::warn!("resolve_canonical lookup failed: {e}");
            return jid.to_string();
        }
    }
    // F2a item 4: only aliases sharing the user part can match, so scan
    // the `user@` prefix range through the `alias` PK instead of the whole
    // table.
    let user = user_part(jid);
    let (lo, hi) = user_prefix_range(user);
    #[cfg(test)]
    super::test_count_query();
    let seen: Result<Vec<(String, String)>, _> = conn
        .prepare_cached("SELECT alias, canonical FROM jid_alias WHERE alias >= ?1 AND alias < ?2")
        .and_then(|mut q| {
            q.query_map([lo.as_str(), hi.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        });
    match seen {
        Ok(pairs) => {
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
                    log::warn!("resolve_canonical record failed: {e}");
                }
                return canonical.clone();
            }
            if let Err(e) = record_alias(conn, jid, jid) {
                log::warn!("resolve_canonical record failed: {e}");
            }
            jid.to_string()
        }
        Err(e) => {
            log::warn!("resolve_canonical scan failed: {e}");
            jid.to_string()
        }
    }
}

/// Record an explicit LID∼PN pair learned from the wire (contact actions,
/// history-sync mappings): `alias` (usually the `@lid` JID) names the same
/// person as `canonical` (usually the `@s.whatsapp.net` JID). Explicit pairs
/// overwrite first-seen guesses so a learned mapping always wins over a
/// coincidence. Rows already stored under the alias side converge onto the
/// canonical side ([`migrate_alias_data`]), so late-learned mappings cannot
/// split one person into two chats. Storage errors are logged and swallowed
/// like every other store-boundary write.
pub fn link_alias(conn: &Connection, alias: &str, canonical: &str) {
    if alias.is_empty() || canonical.is_empty() || alias == canonical {
        return;
    }
    if let Err(e) = conn.execute(
        "INSERT INTO jid_alias(alias, canonical) VALUES (?1, ?2)
         ON CONFLICT(alias) DO UPDATE SET canonical = excluded.canonical",
        [alias, canonical],
    ) {
        log::warn!("link_alias failed: {e}");
        return;
    }
    migrate_alias_data(conn, alias, canonical);
}

/// Move one column's alias-side references onto the canonical JID, dropping
/// rows that collide with an identical canonical row (true duplicates).
fn move_column(conn: &Connection, table: &str, column: &str, alias: &str, canonical: &str) {
    // Table/column are internal constants, never user input.
    let update = format!("UPDATE OR IGNORE {table} SET {column} = ?2 WHERE {column} = ?1");
    let delete = format!("DELETE FROM {table} WHERE {column} = ?1");
    if let Err(e) = conn.execute(&update, [alias, canonical]) {
        log::warn!("migrate {table}.{column} failed: {e}");
        return;
    }
    if let Err(e) = conn.execute(&delete, [alias]) {
        log::warn!("migrate {table}.{column} cleanup failed: {e}");
    }
}

/// True when `name` is derived from `jid` itself (empty, the JID/user, or a
/// phone-looking string): not a real name. Local twin of
/// `names::is_fallback_name` (that module depends on this one).
fn is_derived_name(jid: &str, name: &str) -> bool {
    let t = name.trim();
    t.is_empty() || t == jid || t == user_part(jid) || looks_like_phone_name(t)
}

/// Move every row stored under `alias` onto `canonical` after an explicit
/// link: chats merge (real names win, counters take the max, an
/// alias-derived fallback resets so resolution re-derives from the canonical
/// side), messages/receipts/reactions and the other per-chat tables move by
/// key with duplicates dropped, contacts merge field-wise. Plain moves use
/// `UPDATE` (no unread/counter inflation: no per-message touch runs).
pub fn migrate_alias_data(conn: &Connection, alias: &str, canonical: &str) {
    if alias.is_empty() || canonical.is_empty() || alias == canonical {
        return;
    }
    // No alias-side data, nothing to converge (the mapping itself is kept).
    let alias_used: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1)
             OR EXISTS(SELECT 1 FROM messages WHERE chat = ?1 OR sender = ?1)
             OR EXISTS(SELECT 1 FROM contacts WHERE jid = ?1)",
            [alias],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if !alias_used {
        return;
    }
    // A canonical chat row must exist before `messages.chat` moves onto it
    // (`messages.chat` references `chats(jid)`). Contacts merge without one,
    // so a contacts-only alias side creates no chat stub: address-book
    // entries are not chats. The chats merge below overwrites the stub.
    let need_parent: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1)
             OR EXISTS(SELECT 1 FROM messages WHERE chat = ?1)",
            [alias],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if need_parent
        && let Err(e) = conn.execute(
            "INSERT INTO chats(jid, kind) VALUES (?1, 'dm') ON CONFLICT(jid) DO NOTHING",
            [canonical],
        )
    {
        log::warn!("migrate canonical stub failed: {e}");
        return;
    }
    // Side tables move first: the chats merge below deletes the alias row,
    // and `messages.chat` references it `ON DELETE CASCADE`.
    move_column(conn, "messages", "chat", alias, canonical);
    move_column(conn, "messages", "sender", alias, canonical);
    move_column(conn, "receipts", "chat", alias, canonical);
    move_column(conn, "receipts", "participant", alias, canonical);
    move_column(conn, "reactions", "chat", alias, canonical);
    move_column(conn, "reactions", "reactor", alias, canonical);
    move_column(conn, "poll_votes", "chat", alias, canonical);
    move_column(conn, "poll_votes", "voter", alias, canonical);
    move_column(conn, "event_responses", "chat", alias, canonical);
    move_column(conn, "message_edits", "chat", alias, canonical);
    move_column(conn, "message_labels", "chat", alias, canonical);
    move_column(conn, "chat_labels", "chat", alias, canonical);
    move_column(conn, "group_participants", "member", alias, canonical);
    // Contacts: keep every non-empty field from either side.
    let alias_contact: Option<super::contacts::ContactRow> = conn
        .query_row(
            "SELECT jid, push_name, saved_name, business_name, about, avatar_id, blocked, is_on_wa, username
             FROM contacts WHERE jid = ?1",
            [alias],
            |r| {
                Ok(super::contacts::ContactRow {
                    jid: r.get(0)?,
                    push_name: r.get(1)?,
                    saved_name: r.get(2)?,
                    business_name: r.get(3)?,
                    about: r.get(4)?,
                    avatar_id: r.get(5)?,
                    blocked: r.get(6)?,
                    is_on_wa: r.get(7)?,
                    username: r.get(8)?,
                })
            },
        )
        .ok();
    if let Some(a) = alias_contact {
        let c: super::contacts::ContactRow = conn
            .query_row(
                "SELECT jid, push_name, saved_name, business_name, about, avatar_id, blocked, is_on_wa, username
                 FROM contacts WHERE jid = ?1",
                [canonical],
                |r| {
                    Ok(super::contacts::ContactRow {
                        jid: r.get(0)?,
                        push_name: r.get(1)?,
                        saved_name: r.get(2)?,
                        business_name: r.get(3)?,
                        about: r.get(4)?,
                        avatar_id: r.get(5)?,
                        blocked: r.get(6)?,
                        is_on_wa: r.get(7)?,
                        username: r.get(8)?,
                    })
                },
            )
            .unwrap_or_default();
        let non_empty = |x: &str, y: &str| {
            if !x.trim().is_empty() {
                x.to_string()
            } else {
                y.to_string()
            }
        };
        super::contacts::upsert_contact(
            conn,
            &super::contacts::ContactRow {
                jid: canonical.to_string(),
                push_name: non_empty(&c.push_name, &a.push_name),
                saved_name: non_empty(&c.saved_name, &a.saved_name),
                business_name: non_empty(&c.business_name, &a.business_name),
                about: non_empty(&c.about, &a.about),
                avatar_id: c.avatar_id.or(a.avatar_id),
                blocked: c.blocked || a.blocked,
                is_on_wa: c.is_on_wa || a.is_on_wa,
                username: non_empty(&c.username, &a.username),
            },
        );
        if let Err(e) = conn.execute("DELETE FROM contacts WHERE jid = ?1", [alias]) {
            log::warn!("migrate contacts cleanup failed: {e}");
        }
    }
    // Chats: merge into one canonical row. Without a canonical row the
    // alias row is renamed in place (nothing else to merge); with one, the
    // merged maxima overwrite it and the alias row is deleted.
    let alias_row: Option<ChatRow> = conn
        .query_row(
            &format!("SELECT {CHAT_COLS} FROM chats WHERE jid = ?1"),
            [alias],
            row_to_chat,
        )
        .ok();
    if let Some(a) = alias_row {
        let canon_row: Option<ChatRow> = conn
            .query_row(
                &format!("SELECT {CHAT_COLS} FROM chats WHERE jid = ?1"),
                [canonical],
                row_to_chat,
            )
            .ok();
        let name = if let Some(ref c) = canon_row
            && !is_derived_name(canonical, &c.name)
        {
            c.name.clone()
        } else if !is_derived_name(alias, &a.name) {
            a.name.clone()
        } else {
            String::new()
        };
        let merged = ChatRow {
            jid: canonical.to_string(),
            kind: canon_row
                .as_ref()
                .map(|c| c.kind.clone())
                .filter(|k| !k.is_empty())
                .unwrap_or(a.kind.clone()),
            name,
            avatar_id: canon_row
                .as_ref()
                .and_then(|c| c.avatar_id.clone())
                .or(a.avatar_id.clone()),
            last_msg_key: canon_row
                .as_ref()
                .and_then(|c| c.last_msg_key.clone())
                .or(a.last_msg_key.clone()),
            last_ts: canon_row
                .as_ref()
                .map(|c| c.last_ts)
                .unwrap_or(0)
                .max(a.last_ts),
            unread: canon_row
                .as_ref()
                .map(|c| c.unread)
                .unwrap_or(0)
                .max(a.unread),
            unread_mention: canon_row
                .as_ref()
                .map(|c| c.unread_mention)
                .unwrap_or(0)
                .max(a.unread_mention),
            pinned_ts: canon_row
                .as_ref()
                .map(|c| c.pinned_ts)
                .unwrap_or(0)
                .max(a.pinned_ts),
            muted_until: canon_row
                .as_ref()
                .map(|c| c.muted_until)
                .unwrap_or(0)
                .max(a.muted_until),
            archived: canon_row.as_ref().is_some_and(|c| c.archived) || a.archived,
            locked: canon_row.as_ref().is_some_and(|c| c.locked) || a.locked,
            favorite: canon_row.as_ref().is_some_and(|c| c.favorite) || a.favorite,
            ephemeral_secs: canon_row
                .as_ref()
                .and_then(|c| c.ephemeral_secs)
                .or(a.ephemeral_secs),
            draft: {
                let d = canon_row
                    .as_ref()
                    .map(|c| c.draft.clone())
                    .unwrap_or_default();
                if d.is_empty() { a.draft.clone() } else { d }
            },
            parent_community: canon_row
                .as_ref()
                .and_then(|c| c.parent_community.clone())
                .or(a.parent_community.clone()),
            read_only: canon_row.as_ref().is_some_and(|c| c.read_only) || a.read_only,
            cleared_ts: canon_row
                .as_ref()
                .map(|c| c.cleared_ts)
                .unwrap_or(0)
                .max(a.cleared_ts),
            read_boundary_ts: canon_row
                .as_ref()
                .map(|c| c.read_boundary_ts)
                .unwrap_or(0)
                .max(a.read_boundary_ts),
            read_boundary_ids: {
                let mut ids = decode_read_ids(
                    canon_row
                        .as_ref()
                        .and_then(|c| c.read_boundary_ids.as_deref()),
                );
                for id in decode_read_ids(a.read_boundary_ids.as_deref()) {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                encode_read_ids(&ids)
            },
            mute_seen: canon_row.as_ref().is_some_and(|c| c.mute_seen) || a.mute_seen,
            archive_seen: canon_row.as_ref().is_some_and(|c| c.archive_seen) || a.archive_seen,
            unread_seen: canon_row.as_ref().is_some_and(|c| c.unread_seen) || a.unread_seen,
            unread_marked: canon_row.as_ref().is_some_and(|c| c.unread_marked) || a.unread_marked,
        };
        // The merge wrote through: drop the alias row (its messages moved
        // first, so no `ON DELETE CASCADE` loss).
        if upsert_merged_chat(conn, &merged).is_ok()
            && let Err(e) = conn.execute("DELETE FROM chats WHERE jid = ?1", [alias])
        {
            log::warn!("migrate chats cleanup failed: {e}");
        }
    }
}

/// Write the merged chat row directly (bypassing the replay guards in
/// [`upsert_chat`]: the inputs are already merged maxima, and the name was
/// ranked by [`migrate_alias_data`]).
fn upsert_merged_chat(conn: &Connection, chat: &ChatRow) -> Result<(), rusqlite::Error> {
    let r = conn.execute(
        "INSERT INTO chats(jid, kind, name, avatar_id, last_msg_key, last_ts,
            unread, unread_mention, pinned_ts, muted_until, archived, locked,
            favorite, ephemeral_secs, draft, parent_community, read_only, cleared_ts,
            read_boundary_ts, read_boundary_ids, mute_seen, archive_seen, unread_seen,
            unread_marked)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24)
         ON CONFLICT(jid) DO UPDATE SET
           kind = excluded.kind, name = excluded.name, avatar_id = excluded.avatar_id,
           last_msg_key = excluded.last_msg_key, last_ts = excluded.last_ts,
           unread = excluded.unread, unread_mention = excluded.unread_mention,
           pinned_ts = excluded.pinned_ts, muted_until = excluded.muted_until,
           archived = excluded.archived, locked = excluded.locked,
           favorite = excluded.favorite, ephemeral_secs = excluded.ephemeral_secs,
           draft = excluded.draft, parent_community = excluded.parent_community,
           read_only = excluded.read_only, cleared_ts = excluded.cleared_ts,
           read_boundary_ts = excluded.read_boundary_ts,
           read_boundary_ids = excluded.read_boundary_ids,
           mute_seen = excluded.mute_seen, archive_seen = excluded.archive_seen,
           unread_seen = excluded.unread_seen,
           unread_marked = excluded.unread_marked",
        rusqlite::params![
            chat.jid,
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
            chat.read_boundary_ts,
            chat.read_boundary_ids,
            chat.mute_seen,
            chat.archive_seen,
            chat.unread_seen,
            chat.unread_marked,
        ],
    );
    if let Err(e) = &r {
        log::warn!("upsert_merged_chat failed: {e}");
    }
    r.map(|_| ())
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
            log::warn!("pn_for_lid lookup failed: {e}");
            return None;
        }
        _ => {}
    }
    lid_counterpart(conn, jid)
}

/// Same-user phone JID for a LID, found in the user's prefix range
/// (F2a item 4: indexed range through the V4 `jid_alias(canonical)` index,
/// not a table scan). Covers mappings learned under either direction
/// before an exact alias existed.
fn lid_counterpart(conn: &Connection, jid: &str) -> Option<String> {
    let user = user_part(jid);
    let (lo, hi) = user_prefix_range(user);
    #[cfg(test)]
    super::test_count_query();
    let pairs: Vec<(String, String)> = conn
        .prepare_cached(
            "SELECT alias, canonical FROM jid_alias WHERE canonical >= ?1 AND canonical < ?2",
        )
        .and_then(|mut q| {
            q.query_map([lo.as_str(), hi.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?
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
/// [`pn_for_lid`]): exact reverse alias first, else the same-user range
/// scan (F2a item 4: indexed, not a table scan).
/// `None` when unmapped, or when `jid` is not a `@s.whatsapp.net` JID.
pub fn lid_for_pn(conn: &Connection, jid: &str) -> Option<String> {
    if domain_part(jid) != "s.whatsapp.net" {
        return None;
    }
    let user = user_part(jid);
    let (lo, hi) = user_prefix_range(user);
    #[cfg(test)]
    super::test_count_query();
    let pairs: Vec<(String, String)> = conn
        .prepare_cached(
            "SELECT alias, canonical FROM jid_alias WHERE canonical >= ?1 AND canonical < ?2",
        )
        .and_then(|mut q| {
            q.query_map([lo.as_str(), hi.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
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
    let looks_fallback = incoming == jid || incoming == user || looks_like_phone_name(incoming);
    if looks_fallback {
        let stored: String = conn
            .query_row("SELECT name FROM chats WHERE jid = ?1", [jid], |r| r.get(0))
            .unwrap_or_default();
        if !stored.trim().is_empty()
            && !looks_like_phone_name(stored.trim())
            && stored.trim() != jid
        {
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
    /// T37: pinned chats only (`pinned_ts > 0`, never archived).
    Pinned,
}

/// `chats` columns in row-mapping order.
pub const CHAT_COLS: &str = "jid, kind, name, avatar_id, last_msg_key, last_ts,
    unread, unread_mention, pinned_ts, muted_until, archived, locked,
    favorite, ephemeral_secs, draft, parent_community, read_only, cleared_ts,
    read_boundary_ts, read_boundary_ids, mute_seen, archive_seen, unread_seen,
    unread_marked";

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
        read_boundary_ts: r.get(18)?,
        read_boundary_ids: r.get(19)?,
        mute_seen: r.get(20)?,
        archive_seen: r.get(21)?,
        unread_seen: r.get(22)?,
        unread_marked: r.get(23)?,
    })
}

/// Newest-relevant-first chat window for the list model (pinned first,
/// then by recency). Storage errors yield an empty window and a warning.
pub fn list_chats(conn: &Connection, filter: ChatFilter, limit: i64, offset: i64) -> Vec<ChatRow> {
    // V9 (Task 9i): archived chats surface only in Archived.
    let predicate = match filter {
        ChatFilter::All => "archived = 0",
        ChatFilter::Unread => "archived = 0 AND (unread > 0 OR unread_marked = 1)",
        ChatFilter::Favorites => "archived = 0 AND favorite = 1",
        ChatFilter::Groups => "archived = 0 AND kind IN ('group', 'community')",
        ChatFilter::Archived => "archived = 1",
        ChatFilter::Pinned => "archived = 0 AND pinned_ts > 0",
    };
    let sql = format!(
        "SELECT {CHAT_COLS} FROM chats WHERE {predicate}
         ORDER BY (pinned_ts > 0) DESC, pinned_ts DESC, last_ts DESC, jid DESC
         LIMIT ?1 OFFSET ?2"
    );
    match conn.prepare_cached(&sql).and_then(|mut q| {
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

/// T62/W18: child chats of one community (`parent_community` set),
/// newest first. The hierarchy is store truth for the roster toggle:
/// collapsing a community hides exactly these children.
pub fn community_children(conn: &Connection, parent_jid: &str) -> Vec<ChatRow> {
    let canon = resolve_canonical(conn, parent_jid);
    let sql = format!(
        "SELECT {CHAT_COLS} FROM chats WHERE parent_community = ?1
         ORDER BY last_ts DESC, jid DESC"
    );
    match conn.prepare_cached(&sql).and_then(|mut q| {
        q.query_map([canon.as_str()], row_to_chat)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("community_children failed: {e}");
            Vec::new()
        }
    }
}

/// Chat-action writers (Task 13, both directions): outgoing commands apply
/// here after the link accepts the mutation; incoming app-state events apply
/// here idempotently on re-delivery. Every writer canonicalises the JID
/// first (events may carry the `@lid` side), updates an existing row only
/// (history sync owns row creation, so a stray event never plants a stub),
/// and returns whether a row moved. Storage errors are logged and swallowed
/// like every other store-boundary write.
///
/// Indefinite mute is `i64::MAX` (far-future expiry); `0` means unmuted.
fn update_one(conn: &Connection, sql: &str, jid: &str, value: i64) -> bool {
    match conn.execute(sql, rusqlite::params![value, jid]) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("chat action write failed: {e}");
            false
        }
    }
}

/// Set `archived` on an existing chat row (V7c: a live write, so the
/// seen-flag sticks and stale snapshots cannot clear it).
pub fn set_archived(conn: &Connection, jid: &str, archived: bool) -> bool {
    let jid = resolve_canonical(conn, jid);
    update_one(
        conn,
        "UPDATE chats SET archived = ?1, archive_seen = 1 WHERE jid = ?2",
        &jid,
        archived as i64,
    )
}

/// Pin (`pinned_ts = now_ts`) or unpin (`pinned_ts = 0`) an existing row.
pub fn set_pinned(conn: &Connection, jid: &str, pinned: bool, now_ts: i64) -> bool {
    let jid = resolve_canonical(conn, jid);
    let ts = if pinned { now_ts } else { 0 };
    update_one(
        conn,
        "UPDATE chats SET pinned_ts = ?1 WHERE jid = ?2",
        &jid,
        ts,
    )
}

/// Set `favorite` on an existing chat row (F2a item 3: local-only, there
/// is no server-side favorite in this client). Like the other action
/// writers, unknown chats stay untouched.
pub fn set_favorite(conn: &Connection, jid: &str, favorite: bool) -> bool {
    let jid = resolve_canonical(conn, jid);
    update_one(
        conn,
        "UPDATE chats SET favorite = ?1 WHERE jid = ?2",
        &jid,
        favorite as i64,
    )
}

/// Set the mute expiry (epoch seconds; `i64::MAX` = indefinite, `0` = off).
/// V7c: a live write, so the seen-flag sticks against stale snapshots.
pub fn set_muted_until(conn: &Connection, jid: &str, until_secs: i64) -> bool {
    let jid = resolve_canonical(conn, jid);
    update_one(
        conn,
        "UPDATE chats SET muted_until = ?1, mute_seen = 1 WHERE jid = ?2",
        &jid,
        until_secs,
    )
}

/// Set `locked` on an existing chat row.
pub fn set_locked(conn: &Connection, jid: &str, locked: bool) -> bool {
    let jid = resolve_canonical(conn, jid);
    update_one(
        conn,
        "UPDATE chats SET locked = ?1 WHERE jid = ?2",
        &jid,
        locked as i64,
    )
}

/// Extra read-boundary ids kept per chat (WN `READ_EXTRA_IDS_CAP`);
/// overflow drops the oldest entries.
pub const READ_EXTRA_IDS_CAP: usize = 256;

/// Decode the stored `read_boundary_ids` JSON (`NULL`/corrupt = none).
fn decode_read_ids(raw: Option<&str>) -> Vec<String> {
    raw.and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default()
}

/// Encode kept ids for storage; an empty list is stored as `NULL`.
fn encode_read_ids(ids: &[String]) -> Option<String> {
    (!ids.is_empty()).then(|| serde_json::to_string(ids).ok())?
}

/// The chat's materialised read state (V7c, WN `read_state`): rows at or
/// below `read_boundary_ts`, plus rows whose id is in `extra_ids`, are
/// read. Unknown chats read as `(0, [])`.
pub fn read_state_values(conn: &Connection, chat: &str) -> (i64, Vec<String>) {
    let canon = resolve_canonical(conn, chat);
    let row: Option<(i64, Option<String>)> = conn
        .query_row(
            "SELECT read_boundary_ts, read_boundary_ids FROM chats WHERE jid = ?1",
            [&canon],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    match row {
        Some((ts, ids)) => (ts, decode_read_ids(ids.as_deref())),
        None => (0, Vec::new()),
    }
}

/// Fold a read into the chat's monotonic watermark (V7c, WN
/// `advance_read_state`): the boundary only moves forward, covered ids
/// merge (capped, oldest dropped; ids fully implied by the new boundary
/// are pruned), and `unread` is recounted as the inbound rows no part
/// of the state covers. Returns `true` when the state changed.
pub fn advance_read_state(
    conn: &Connection,
    chat: &str,
    boundary_ts: i64,
    covered_ids: &[String],
) -> bool {
    let canon = resolve_canonical(conn, chat);
    let (old_boundary, mut ids) = read_state_values(conn, &canon);
    let new_boundary = old_boundary.max(boundary_ts);
    for id in covered_ids {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    // Prune ids implied by the watermark: every inbound row under the id
    // sits at or below it (a same-id row above keeps the id necessary).
    if !ids.is_empty() && new_boundary > 0 {
        ids.retain(|id| {
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE chat = ?1 AND id = ?2 AND from_me = 0 AND ts > ?3)",
                rusqlite::params![canon, id, new_boundary],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(false)
                || !conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM messages WHERE chat = ?1 AND id = ?2 AND from_me = 0 AND ts <= ?3)",
                        rusqlite::params![canon, id, new_boundary],
                        |r| r.get::<_, bool>(0),
                    )
                    .unwrap_or(false)
        });
    }
    if ids.len() > READ_EXTRA_IDS_CAP {
        let overflow = ids.len() - READ_EXTRA_IDS_CAP;
        ids.drain(..overflow);
    }
    let (_, old_ids) = read_state_values(conn, &canon);
    if new_boundary == old_boundary && ids == old_ids {
        return false;
    }
    let unread = count_uncovered_inbound(conn, &canon, new_boundary, &ids);
    match conn.execute(
        "UPDATE chats SET read_boundary_ts = ?1, read_boundary_ids = ?2,
           unread = ?3, unread_seen = 1, unread_marked = 0 WHERE jid = ?4",
        rusqlite::params![new_boundary, encode_read_ids(&ids), unread, canon],
    ) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("advance_read_state failed: {e}");
            false
        }
    }
}

/// Inbound rows not covered by `(boundary, ids)` — the WN recount.
fn count_uncovered_inbound(conn: &Connection, canon: &str, boundary: i64, ids: &[String]) -> i64 {
    let rows: Vec<(String, i64)> = conn
        .prepare_cached("SELECT id, ts FROM messages WHERE chat = ?1 AND from_me = 0")
        .and_then(|mut q| {
            q.query_map([canon], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    rows.iter()
        .filter(|(id, ts)| *ts > boundary && !ids.iter().any(|x| x == id))
        .count() as i64
}

/// Mark read (`unread = 0`, watermark advanced to `last_ts`, seen-flag
/// set — V7c) or unread (`unread` raised to at least 1, never inflated
/// past what is there) on an existing chat row.
pub fn set_chat_read(conn: &Connection, jid: &str, read: bool) -> bool {
    let jid = resolve_canonical(conn, jid);
    if !read {
        match conn.execute(
            "UPDATE chats SET unread_marked = 1 WHERE jid = ?2",
            rusqlite::params![0, jid],
        ) {
            Ok(n) => n > 0,
            Err(e) => {
                log::warn!("set_chat_read failed: {e}");
                false
            }
        }
    } else {
        let last_ts: i64 = conn
            .query_row("SELECT last_ts FROM chats WHERE jid = ?1", [&jid], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        advance_read_state(conn, &jid, last_ts, &[]);
        match conn.execute(
            "UPDATE chats SET unread = 0, unread_mention = 0, unread_seen = 1, unread_marked = 0 WHERE jid = ?1",
            [&jid],
        ) {
            Ok(n) => n > 0,
            Err(e) => {
                log::warn!("set_chat_read failed: {e}");
                false
            }
        }
    }
}

/// Atomically replace a chat's composer draft (V9, Task 9iv): one
/// UPDATE on the existing row, canonicalised like every writer.
/// Returns whether a row moved.
pub fn set_draft(conn: &Connection, jid: &str, draft: &str) -> bool {
    let jid = resolve_canonical(conn, jid);
    match conn.execute(
        "UPDATE chats SET draft = ?1 WHERE jid = ?2",
        rusqlite::params![draft, jid],
    ) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("set_draft failed: {e}");
            false
        }
    }
}

/// The chat's composer draft, or empty when unknown (V9, Task 9iv).
pub fn get_draft(conn: &Connection, jid: &str) -> String {
    let canon = resolve_canonical(conn, jid);
    conn.query_row("SELECT draft FROM chats WHERE jid = ?1", [&canon], |r| {
        r.get(0)
    })
    .unwrap_or_default()
}

/// Delete a chat row; its messages follow (`ON DELETE CASCADE`). Returns
/// whether a row existed. Also writes a `deleted_chats` tombstone stamped
/// with the current wall-clock second (M-I3/F5b): stale intake replayed
/// afterwards (history sync) must not resurrect the chat. The tombstone
/// is written even when no row existed — the delete intent is what
/// matters — and is cleared by a genuine re-add via [`upsert_chat`].
pub fn delete_chat_row(conn: &Connection, jid: &str) -> bool {
    let jid = resolve_canonical(conn, jid);
    let existed = match conn.execute("DELETE FROM chats WHERE jid = ?1", [jid.as_str()]) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("delete_chat_row failed: {e}");
            return false;
        }
    };
    let now_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if let Err(e) = conn.execute(
        "INSERT INTO deleted_chats(jid, deleted_ts) VALUES (?1, ?2)
         ON CONFLICT(jid) DO UPDATE SET deleted_ts = excluded.deleted_ts",
        rusqlite::params![jid, now_ts],
    ) {
        log::warn!("delete_chat_row tombstone failed: {e}");
    }
    existed
}

/// Whether message intake for `chat` at `ts` must be skipped because the
/// user already cleared or deleted the chat at or after `ts`
/// (M-I3/F5b): `ts <= cleared_ts` on a cleared chat row, or
/// `ts <= deleted_ts` on a `deleted_chats` tombstone. A never-cleared
/// chat has `cleared_ts = 0` (the column default) and blocks nothing.
/// Storage errors fail open (not blocked) so traffic still persists,
/// matching the store-wide swallow-and-continue convention; F5a's
/// history path consults this before replaying old chunks.
pub fn chat_intake_blocked(conn: &Connection, chat: &str, ts: i64) -> bool {
    let canon = resolve_canonical(conn, chat);
    let cleared_ts: Option<i64> = conn
        .query_row(
            "SELECT cleared_ts FROM chats WHERE jid = ?1",
            [&canon],
            |r| r.get(0),
        )
        .ok();
    if let Some(cleared) = cleared_ts
        && cleared > 0
        && ts <= cleared
    {
        return true;
    }
    let deleted_ts: Option<i64> = conn
        .query_row(
            "SELECT deleted_ts FROM deleted_chats WHERE jid = ?1",
            [&canon],
            |r| r.get(0),
        )
        .ok();
    deleted_ts.is_some_and(|deleted| ts <= deleted)
}

/// Clear a chat's messages but keep the row: counters reset, `cleared_ts`
/// records when. Idempotent: an empty chat still reports success so
/// re-delivery converges.
pub fn clear_chat_row(conn: &Connection, jid: &str, now_ts: i64) -> bool {
    let jid = resolve_canonical(conn, jid);
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1)",
            [jid.as_str()],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if !exists {
        return false;
    }
    if let Err(e) = conn.execute("DELETE FROM messages WHERE chat = ?1", [jid.as_str()]) {
        log::warn!("clear_chat_row messages failed: {e}");
        return false;
    }
    match conn.execute(
        "UPDATE chats SET unread = 0, unread_mention = 0, cleared_ts = ?1 WHERE jid = ?2",
        rusqlite::params![now_ts, jid],
    ) {
        Ok(_) => true,
        Err(e) => {
            log::warn!("clear_chat_row counters failed: {e}");
            false
        }
    }
}

/// Mute/lock flags for notification suppression: muted while `muted_until`
/// lies in the future; unknown chats are neither muted nor locked.
pub fn notify_flags(conn: &Connection, jid: &str, now_secs: i64) -> (bool, bool) {
    let row: Option<(i64, bool)> = conn
        .query_row(
            "SELECT muted_until, locked FROM chats WHERE jid = ?1",
            [jid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    match row {
        Some((until, locked)) => (until > now_secs, locked),
        None => (false, false),
    }
}

/// Global unread sum across every chat row, ignoring list filters: the tray
/// badge (P1-2) must not drop when the user filters the list.
pub fn total_unread(conn: &Connection) -> i64 {
    match conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN unread > 0 THEN unread WHEN unread_marked = 1 THEN 1 ELSE 0 END), 0) FROM chats",
        [],
        |r| r.get(0),
    ) {
        Ok(total) => total,
        Err(e) => {
            log::warn!("total_unread failed: {e}");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::messages::{MessageRow, upsert_message};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    /// F2a item 3: `set_favorite` flips the flag on an existing row only
    /// (no stub for unknown chats), and the Favorites filter follows it.
    #[test]
    fn set_favorite_round_trip_and_filter() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "c@s.whatsapp.net".to_string(),
                ..ChatRow::default()
            },
        );
        assert!(set_favorite(&conn, "c@s.whatsapp.net", true));
        let fav: bool = conn
            .query_row(
                "SELECT favorite FROM chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(fav);
        assert_eq!(list_chats(&conn, ChatFilter::Favorites, 10, 0).len(), 1);
        assert!(set_favorite(&conn, "c@s.whatsapp.net", false));
        assert!(list_chats(&conn, ChatFilter::Favorites, 10, 0).is_empty());
        // Unknown chats stay untouched: no row planted, `false` returned.
        assert!(!set_favorite(&conn, "ghost@s.whatsapp.net", true));
        let n: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    /// T62/W18: community hierarchy in the store — children carry
    /// `parent_community`, the parent and unrelated chats do not leak.
    #[test]
    fn t62_community_children_hierarchy() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let community = ChatRow {
            jid: "comm@g.us".into(),
            kind: "community".into(),
            name: "Bairro".into(),
            ..ChatRow::default()
        };
        upsert_chat(&conn, &community);
        for (jid, ts) in [("g1@g.us", 10), ("g2@g.us", 20)] {
            let child = ChatRow {
                jid: jid.into(),
                kind: "group".into(),
                parent_community: Some("comm@g.us".into()),
                last_ts: ts,
                ..ChatRow::default()
            };
            upsert_chat(&conn, &child);
        }
        let other = ChatRow {
            jid: "solo@g.us".into(),
            kind: "group".into(),
            ..ChatRow::default()
        };
        upsert_chat(&conn, &other);
        let children = community_children(&conn, "comm@g.us");
        assert_eq!(
            children.iter().map(|c| c.jid.as_str()).collect::<Vec<_>>(),
            ["g2@g.us", "g1@g.us"]
        );
        assert!(
            children
                .iter()
                .all(|c| c.parent_community.as_deref() == Some("comm@g.us"))
        );
        assert!(community_children(&conn, "solo@g.us").is_empty());
    }

    #[test]
    fn total_unread_sums_all_rows() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert_eq!(total_unread(&conn), 0);
        for (jid, unread) in [("a@x", 3), ("b@x", 0), ("c@x", 7)] {
            upsert_chat(
                &conn,
                &ChatRow {
                    jid: jid.into(),
                    unread,
                    ..ChatRow::default()
                },
            );
        }
        assert_eq!(total_unread(&conn), 10);
    }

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
        assert!(upsert_message(
            &conn,
            &msg("5511999999999@s.whatsapp.net", "m2", 20)
        ));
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
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "12345@g.us".to_string(),
                kind: "group".to_string(),
                ..ChatRow::default()
            },
        );
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "12345@s.whatsapp.net".to_string(),
                kind: "dm".to_string(),
                ..ChatRow::default()
            },
        );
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
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "67890@s.whatsapp.net".to_string(),
                kind: "dm".to_string(),
                ..ChatRow::default()
            },
        );
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "67890@g.us".to_string(),
                kind: "group".to_string(),
                ..ChatRow::default()
            },
        );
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
    fn history_reimport_does_not_resurrect_read_chat() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let row = |last_ts, unread| ChatRow {
            jid: "c@s.whatsapp.net".to_string(),
            last_ts,
            unread,
            ..ChatRow::default()
        };
        // The user read the chat (counters zeroed at the newest watermark).
        upsert_chat(&conn, &row(200, 0));
        // A stale history replay (older snapshot, stale unread count) must
        // neither re-inflate the counter nor regress the watermark.
        upsert_chat(&conn, &row(100, 5));
        let (last_ts, unread): (i64, i64) = conn
            .query_row("SELECT last_ts, unread FROM chats", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((last_ts, unread), (200, 0));
        // A newer snapshot (fresher phone state) still advances both.
        upsert_chat(&conn, &row(300, 2));
        let (last_ts, unread): (i64, i64) = conn
            .query_row("SELECT last_ts, unread FROM chats", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((last_ts, unread), (300, 2));
        // Same watermark, new count: fresher phone state (same-second
        // traffic never advances the watermark) still wins by max — this is
        // the `plan_upsert_inserts_new_and_updates_known` contract, so the
        // guard is strictly-newer only.
        upsert_chat(&conn, &row(300, 7));
        let unread: i64 = conn
            .query_row("SELECT unread FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(unread, 7);
        // And a first sync over a fresh row still takes the phone's count.
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "fresh@s.whatsapp.net".to_string(),
                last_ts: 400,
                unread: 3,
                ..ChatRow::default()
            },
        );
        let fresh: i64 = conn
            .query_row(
                "SELECT unread FROM chats WHERE jid = 'fresh@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fresh, 3);
    }

    #[test]
    fn stale_replay_messages_do_not_bump_read_chat() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let inbound = |id: &str, ts: i64| MessageRow {
            chat: "c@s.whatsapp.net".to_string(),
            id: id.to_string(),
            sender: "c@s.whatsapp.net".to_string(),
            ts,
            ..Default::default()
        };
        // The user read the chat at watermark 200.
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "c@s.whatsapp.net".to_string(),
                last_ts: 200,
                unread: 0,
                ..ChatRow::default()
            },
        );
        // A stale replay (rows new to the store, but older than the
        // watermark) lands without touching the counter or the watermark.
        assert!(upsert_message(&conn, &inbound("m1", 50)));
        assert!(upsert_message(&conn, &inbound("m2", 100)));
        let (last_ts, unread): (i64, i64) = conn
            .query_row("SELECT last_ts, unread FROM chats", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((last_ts, unread), (200, 0));
        // Live traffic newer than the watermark still counts.
        assert!(upsert_message(&conn, &inbound("m3", 250)));
        let (last_ts, unread): (i64, i64) = conn
            .query_row("SELECT last_ts, unread FROM chats", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((last_ts, unread), (250, 1));
    }

    #[test]
    fn migrate_alias_merges_rows_without_unread_inflation() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Same person split across LID (history era) and PN (new traffic):
        // the LID side holds the name and one inbound message, the PN side
        // a newer message already read.
        conn.execute(
            "INSERT INTO chats(jid, kind, name, last_ts, unread) VALUES ('1@lid','dm','Ann',100,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO chats(jid, kind, last_ts, unread) VALUES ('5511999999999@s.whatsapp.net','dm',200,0)",
            [],
        )
        .unwrap();
        for (chat, id, sender, ts) in [
            ("1@lid", "m1", "1@lid", 100),
            (
                "5511999999999@s.whatsapp.net",
                "m2",
                "5511999999999@s.whatsapp.net",
                200,
            ),
        ] {
            let ts = ts.to_string();
            conn.execute(
                "INSERT INTO messages(chat, id, sender, ts, server_ts, kind, body, status)
                 VALUES (?1,?2,?3,?4,?4,'text','hi','delivered')",
                [chat, id, sender, ts.as_str()],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO contacts(jid, push_name) VALUES ('1@lid','Annie')",
            [],
        )
        .unwrap();
        link_alias(&conn, "1@lid", "5511999999999@s.whatsapp.net");
        // Rows converge on the canonical side: one chat, both messages,
        // contact merged, counters merged by max (no per-message inflation).
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 1);
        let (jid, name, last_ts, unread): (String, String, i64, i64) = conn
            .query_row("SELECT jid, name, last_ts, unread FROM chats", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap();
        assert_eq!(jid, "5511999999999@s.whatsapp.net");
        assert_eq!(name, "Ann");
        assert_eq!(last_ts, 200);
        assert_eq!(unread, 1);
        let msgs: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(msgs, 2);
        let push: String = conn
            .query_row(
                "SELECT push_name FROM contacts WHERE jid = '5511999999999@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(push, "Annie");
    }

    #[test]
    fn migrate_alias_without_canonical_row_moves_and_clears_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Only the alias side exists (history era, no phone-side traffic yet).
        conn.execute(
            "INSERT INTO chats(jid, kind, name, last_ts, unread) VALUES ('1@lid','dm','+1',100,2)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages(chat, id, sender, ts, server_ts, kind, body, status)
             VALUES ('1@lid','m1','1@lid',100,100,'text','hi','delivered')",
            [],
        )
        .unwrap();
        link_alias(&conn, "1@lid", "5511999999999@s.whatsapp.net");
        // One row, on the canonical side, with the alias fallback cleared so
        // the next resolution pass re-derives the mapped phone number; the
        // message and counters moved without inflation.
        let rows: Vec<(String, String, i64, i64)> = conn
            .prepare("SELECT jid, name, last_ts, unread FROM chats")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            rows,
            [(
                "5511999999999@s.whatsapp.net".to_string(),
                String::new(),
                100,
                2
            )]
        );
        let msg_chat: String = conn
            .query_row("SELECT chat FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(msg_chat, "5511999999999@s.whatsapp.net");
        // The repair pass then fills the mapped phone number.
        let changed = crate::store::names::backfill_chat_names(&conn);
        assert_eq!(changed, ["5511999999999@s.whatsapp.net".to_string()]);
        let name: String = conn
            .query_row("SELECT name FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "+55 11 99999-9999");
    }

    #[test]
    fn list_chats_filter_unread() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for (jid, unread) in [("a@x", 5), ("b@x", 0), ("c@x", 0)] {
            upsert_chat(
                &conn,
                &ChatRow {
                    jid: jid.to_string(),
                    unread,
                    ..ChatRow::default()
                },
            );
        }
        let got = list_chats(&conn, ChatFilter::Unread, 10, 0);
        assert_eq!(
            got.iter().map(|c| c.jid.clone()).collect::<Vec<_>>(),
            ["a@x"]
        );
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

    fn action_row(jid: &str) -> ChatRow {
        ChatRow {
            jid: jid.into(),
            kind: "dm".into(),
            unread: 3,
            ..ChatRow::default()
        }
    }

    fn flag(conn: &Connection, jid: &str, col: &str) -> i64 {
        let sql = format!("SELECT {col} FROM chats WHERE jid = ?1");
        conn.query_row(&sql, [jid], |r| r.get(0)).unwrap()
    }

    #[test]
    fn archive_sets_and_clears_flag_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        assert!(set_archived(&conn, "a@s.whatsapp.net", true));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "archived"), 1);
        // Re-delivery converges: same flag, no error.
        assert!(set_archived(&conn, "a@s.whatsapp.net", true));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "archived"), 1);
        assert!(set_archived(&conn, "a@s.whatsapp.net", false));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "archived"), 0);
    }

    #[test]
    fn pin_sets_ts_and_clears_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        assert!(set_pinned(&conn, "a@s.whatsapp.net", true, 1_700_000_000));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "pinned_ts"), 1_700_000_000);
        assert!(set_pinned(&conn, "a@s.whatsapp.net", true, 1_700_000_000));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "pinned_ts"), 1_700_000_000);
        assert!(set_pinned(&conn, "a@s.whatsapp.net", false, 1_700_000_001));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "pinned_ts"), 0);
    }

    #[test]
    fn mute_sets_until_and_unmute_clears() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        assert!(set_muted_until(&conn, "a@s.whatsapp.net", 1_800_000_000));
        assert_eq!(
            flag(&conn, "a@s.whatsapp.net", "muted_until"),
            1_800_000_000
        );
        assert!(set_muted_until(&conn, "a@s.whatsapp.net", i64::MAX));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "muted_until"), i64::MAX);
        assert!(set_muted_until(&conn, "a@s.whatsapp.net", 0));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "muted_until"), 0);
    }

    #[test]
    fn lock_sets_and_clears_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        assert!(set_locked(&conn, "a@s.whatsapp.net", true));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "locked"), 1);
        assert!(set_locked(&conn, "a@s.whatsapp.net", true));
        assert!(set_locked(&conn, "a@s.whatsapp.net", false));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "locked"), 0);
    }

    #[test]
    fn mark_read_clears_and_mark_unread_raises_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        assert!(set_chat_read(&conn, "a@s.whatsapp.net", true));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread"), 0);
        assert!(set_chat_read(&conn, "a@s.whatsapp.net", true));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread"), 0);
        assert!(set_chat_read(&conn, "a@s.whatsapp.net", false));
        // V9: marking unread sets the flag, never inflates the counter.
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread"), 0);
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread_marked"), 1);
        // Re-delivery converges: still marked, counter still zero.
        assert!(set_chat_read(&conn, "a@s.whatsapp.net", false));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread"), 0);
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread_marked"), 1);
    }

    #[test]
    fn delete_removes_row_and_cascades_messages() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        conn.execute(
            "INSERT INTO messages(chat, id, sender, ts, server_ts, kind, body, status)
             VALUES ('a@s.whatsapp.net','m1','a@s.whatsapp.net',1,1,'text','hi','delivered')",
            [],
        )
        .unwrap();
        assert!(delete_chat_row(&conn, "a@s.whatsapp.net"));
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 0);
        let msgs: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(msgs, 0);
        // Re-delivery is a no-op, never an error.
        assert!(!delete_chat_row(&conn, "a@s.whatsapp.net"));
    }

    #[test]
    fn clear_removes_messages_keeps_row_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        conn.execute(
            "INSERT INTO messages(chat, id, sender, ts, server_ts, kind, body, status)
             VALUES ('a@s.whatsapp.net','m1','a@s.whatsapp.net',1,1,'text','hi','delivered')",
            [],
        )
        .unwrap();
        assert!(clear_chat_row(&conn, "a@s.whatsapp.net", 1_700_000_000));
        let msgs: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(msgs, 0);
        let (unread, cleared): (i64, i64) = conn
            .query_row("SELECT unread, cleared_ts FROM chats", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((unread, cleared), (0, 1_700_000_000));
        // Re-delivery converges on the same row.
        assert!(clear_chat_row(&conn, "a@s.whatsapp.net", 1_700_000_000));
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 1);
    }

    #[test]
    fn writers_ignore_unknown_chats_without_creating_rows() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(!set_archived(&conn, "ghost@s.whatsapp.net", true));
        assert!(!set_pinned(&conn, "ghost@s.whatsapp.net", true, 1));
        assert!(!set_muted_until(&conn, "ghost@s.whatsapp.net", 1));
        assert!(!set_locked(&conn, "ghost@s.whatsapp.net", true));
        assert!(!set_chat_read(&conn, "ghost@s.whatsapp.net", true));
        assert!(!clear_chat_row(&conn, "ghost@s.whatsapp.net", 1));
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 0);
    }

    #[test]
    fn normalize_chat_jid_accepts_phones_and_bare_jids() {
        // F3.4: typed phone numbers become PN JIDs; bare JIDs pass through.
        assert_eq!(
            normalize_chat_jid("+55 11 99999-0000"),
            Some("5511999990000@s.whatsapp.net".to_string())
        );
        assert_eq!(
            normalize_chat_jid("  (11) 99999-0000 "),
            Some("11999990000@s.whatsapp.net".to_string())
        );
        assert_eq!(normalize_chat_jid("1@lid"), Some("1@lid".to_string()));
        assert_eq!(normalize_chat_jid(""), None);
        assert_eq!(normalize_chat_jid("   "), None);
        assert_eq!(normalize_chat_jid("not a number!!"), None);
        assert_eq!(normalize_chat_jid("abc@"), None);
    }

    #[test]
    fn ensure_dm_chat_creates_stub_and_keeps_saved_name() {
        // F3.4: starting a new chat creates a dm row (idempotent) and stores
        // the typed name without clobbering existing contact fields.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        conn.execute(
            "INSERT INTO contacts(jid, push_name, saved_name) VALUES ('5511999990000@s.whatsapp.net','PhoneName','')",
            [],
        )
        .unwrap();
        let jid = ensure_dm_chat(&conn, "5511999990000@s.whatsapp.net", "Ann").unwrap();
        assert_eq!(jid, "5511999990000@s.whatsapp.net");
        // Idempotent: a second start keeps the single row.
        assert_eq!(
            ensure_dm_chat(&conn, "+55 11 99999-0000", ""),
            Some(jid.clone())
        );
        assert_eq!(ensure_dm_chat(&conn, "not a number!!", ""), None);
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 1);
        let kind: String = conn
            .query_row(
                "SELECT kind FROM chats WHERE jid = '5511999990000@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kind, "dm");
        let (push, saved): (String, String) = conn
            .query_row(
                "SELECT push_name, saved_name FROM contacts WHERE jid = '5511999990000@s.whatsapp.net'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((push.as_str(), saved.as_str()), ("PhoneName", "Ann"));
    }

    /// M-I3 (F5b): after a clear at T, intake at or before T reports
    /// blocked; strictly newer intake is allowed. A never-cleared chat
    /// (`cleared_ts = 0`, the column default) blocks nothing.
    #[test]
    fn intake_blocked_after_clear() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "c@s.whatsapp.net".to_string(),
                ..ChatRow::default()
            },
        );
        assert!(!chat_intake_blocked(&conn, "c@s.whatsapp.net", 0));
        assert!(clear_chat_row(&conn, "c@s.whatsapp.net", 5000));
        assert!(chat_intake_blocked(&conn, "c@s.whatsapp.net", 4000));
        assert!(chat_intake_blocked(&conn, "c@s.whatsapp.net", 5000));
        assert!(!chat_intake_blocked(&conn, "c@s.whatsapp.net", 5001));
    }

    /// M-I3 (F5b): deleting a chat writes a tombstone that blocks intake
    /// at or before the deletion; rows newer than the tombstone still
    /// land, and a genuine re-add (`upsert_chat`) clears the tombstone.
    #[test]
    fn delete_writes_tombstone_and_readd_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "c@s.whatsapp.net".to_string(),
                ..ChatRow::default()
            },
        );
        assert!(delete_chat_row(&conn, "c@s.whatsapp.net"));
        let deleted_ts: i64 = conn
            .query_row(
                "SELECT deleted_ts FROM deleted_chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(deleted_ts > 0);
        assert!(chat_intake_blocked(&conn, "c@s.whatsapp.net", 1000));
        assert!(chat_intake_blocked(&conn, "c@s.whatsapp.net", deleted_ts));
        assert!(!chat_intake_blocked(
            &conn,
            "c@s.whatsapp.net",
            deleted_ts + 1_000_000
        ));
        // Deleting an unknown chat still tombstones it (stale history
        // sync must not resurrect a chat the user removed), but reports
        // that no row existed.
        assert!(!delete_chat_row(&conn, "ghost@s.whatsapp.net"));
        assert!(chat_intake_blocked(&conn, "ghost@s.whatsapp.net", 1000));
        // A genuine re-add clears the tombstone.
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "c@s.whatsapp.net".to_string(),
                ..ChatRow::default()
            },
        );
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM deleted_chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
        assert!(!chat_intake_blocked(&conn, "c@s.whatsapp.net", 1000));
    }

    /// V7c (Task 7, WN `read_boundary_ms`/`read_boundary_ids`): a read at
    /// boundary 99 naming only sibling `m1` leaves same-second sibling
    /// `m2` unread; later arrivals at/below the boundary stay read.
    #[test]
    fn watermark_with_ids_covers_same_ts_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let inbound = |id: &str, ts: i64| MessageRow {
            chat: "c@s.whatsapp.net".to_string(),
            id: id.to_string(),
            sender: "c@s.whatsapp.net".to_string(),
            ts,
            ..Default::default()
        };
        assert!(upsert_message(&conn, &inbound("m1", 100)));
        assert!(upsert_message(&conn, &inbound("m2", 100)));
        assert_eq!(flag(&conn, "c@s.whatsapp.net", "unread"), 2);
        assert!(advance_read_state(
            &conn,
            "c@s.whatsapp.net",
            99,
            &["m1".to_string()]
        ));
        assert_eq!(flag(&conn, "c@s.whatsapp.net", "unread"), 1);
        // New arrival at the boundary second, unnamed: unread grows.
        assert!(upsert_message(&conn, &inbound("m3", 100)));
        assert_eq!(flag(&conn, "c@s.whatsapp.net", "unread"), 2);
        // Arrival below the watermark: covered, no growth.
        assert!(upsert_message(&conn, &inbound("m0", 50)));
        assert_eq!(flag(&conn, "c@s.whatsapp.net", "unread"), 2);
        // Stale replay of the same advance changes nothing.
        assert!(!advance_read_state(
            &conn,
            "c@s.whatsapp.net",
            99,
            &["m1".to_string()]
        ));
        assert_eq!(flag(&conn, "c@s.whatsapp.net", "unread"), 2);
    }

    /// V7c (Task 7): after a live read, an old replay neither resurrects
    /// unread via message intake nor via a stale chat snapshot.
    #[test]
    fn old_replay_does_not_resurrect_unread_after_read() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let jid = "c@s.whatsapp.net";
        upsert_chat(
            &conn,
            &ChatRow {
                jid: jid.to_string(),
                last_ts: 200,
                unread: 0,
                ..ChatRow::default()
            },
        );
        assert!(set_chat_read(&conn, jid, true));
        let inbound = |id: &str, ts: i64| MessageRow {
            chat: jid.to_string(),
            id: id.to_string(),
            sender: jid.to_string(),
            ts,
            ..Default::default()
        };
        // Old replay row (new id, old ts): covered by the watermark.
        assert!(upsert_message(&conn, &inbound("old", 50)));
        assert_eq!(flag(&conn, jid, "unread"), 0);
        // Live traffic counts again.
        assert!(upsert_message(&conn, &inbound("live", 250)));
        assert_eq!(flag(&conn, jid, "unread"), 1);
        // Stale snapshot with inflated unread loses to the seen read state.
        upsert_chat(
            &conn,
            &ChatRow {
                jid: jid.to_string(),
                last_ts: 200,
                unread: 9,
                ..ChatRow::default()
            },
        );
        assert_eq!(flag(&conn, jid, "unread"), 1);
    }

    /// V7c (Task 7): live mute/archive writes are seen-flagged, so an old
    /// history snapshot (`overwrite:false` in WN) cannot clear them.
    #[test]
    fn live_mute_and_archive_survive_old_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let jid = "c@s.whatsapp.net";
        upsert_chat(
            &conn,
            &ChatRow {
                jid: jid.to_string(),
                ..ChatRow::default()
            },
        );
        assert!(set_muted_until(&conn, jid, 1_900_000_000));
        assert!(set_archived(&conn, jid, true));
        // Stale chunk replay carrying the pre-live values.
        upsert_chat(
            &conn,
            &ChatRow {
                jid: jid.to_string(),
                muted_until: 0,
                archived: false,
                ..ChatRow::default()
            },
        );
        assert_eq!(flag(&conn, jid, "muted_until"), 1_900_000_000);
        assert_eq!(flag(&conn, jid, "archived"), 1);
    }

    /// V9 (Task 9i): archived chats appear only in the Archived filter —
    /// All/Unread/Favorites/Groups all carry `archived = 0` at the store.
    #[test]
    fn archived_chats_only_in_archived_filter() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let seed = |jid: &str, archived: bool, unread: i64, kind: &str, favorite: bool| {
            upsert_chat(
                &conn,
                &ChatRow {
                    jid: jid.to_string(),
                    kind: kind.to_string(),
                    unread,
                    favorite,
                    ..ChatRow::default()
                },
            );
            if archived {
                assert!(set_archived(&conn, jid, true));
            }
        };
        seed("live@s.whatsapp.net", false, 2, "dm", true);
        seed("arch@s.whatsapp.net", true, 5, "group", true);
        let jids = |f: ChatFilter| {
            list_chats(&conn, f, 10, 0)
                .iter()
                .map(|c| c.jid.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(jids(ChatFilter::All), ["live@s.whatsapp.net"]);
        assert_eq!(jids(ChatFilter::Unread), ["live@s.whatsapp.net"]);
        assert_eq!(jids(ChatFilter::Favorites), ["live@s.whatsapp.net"]);
        assert!(jids(ChatFilter::Groups).is_empty());
        assert_eq!(jids(ChatFilter::Archived), ["arch@s.whatsapp.net"]);
    }

    /// V9 (Task 9iii): manual mark-unread is a flag, not `unread = 1`;
    /// the Unread filter and badge count it, a read clears it.
    #[test]
    fn unread_marked_is_separate_from_counter() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        assert!(set_chat_read(&conn, "a@s.whatsapp.net", true));
        assert!(set_chat_read(&conn, "a@s.whatsapp.net", false));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread"), 0);
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread_marked"), 1);
        assert_eq!(list_chats(&conn, ChatFilter::Unread, 10, 0).len(), 1);
        assert_eq!(total_unread(&conn), 1);
        assert!(set_chat_read(&conn, "a@s.whatsapp.net", true));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread_marked"), 0);
        assert_eq!(total_unread(&conn), 0);
    }

    /// V9 (Task 9iv): draft round-trips atomically through the store.
    #[test]
    fn draft_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_chat(&conn, &action_row("a@s.whatsapp.net"));
        assert_eq!(get_draft(&conn, "a@s.whatsapp.net"), "");
        assert!(set_draft(&conn, "a@s.whatsapp.net", "hello draft"));
        assert_eq!(get_draft(&conn, "a@s.whatsapp.net"), "hello draft");
        assert!(set_draft(&conn, "a@s.whatsapp.net", ""));
        assert_eq!(get_draft(&conn, "a@s.whatsapp.net"), "");
        assert!(!set_draft(&conn, "ghost@s.whatsapp.net", "x"));
    }
}
