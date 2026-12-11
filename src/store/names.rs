// SPDX-License-Identifier: GPL-3.0-or-later
//! Display-name resolution (§6): one priority chain for chat names, sender
//! names and the new model roles.
//!
//! Priority, best to worst: group subject (50), contact full/first name (40),
//! push name (30), verified business name (25), formatted phone number (20).
//! A stored chat name is only ever overwritten by a candidate of
//! equal-or-better rank, never by a worse one, so a contact rename applies
//! but a stale push name cannot clobber it.
//!
//! [`resolve_display_name`] never returns an empty string: the chain bottoms
//! out at a formatted phone number for `@s.whatsapp.net` (via the LID∼PN
//! mapping for `@lid`), else the raw JID user part.

use rusqlite::Connection;

/// Group subject / group metadata.
pub const NAME_RANK_SUBJECT: i64 = 50;
/// Contact full/first name (app-state actions, `contacts.saved_name`).
pub const NAME_RANK_CONTACT: i64 = 40;
/// Push name (`MessageInfo.push_name`, history-sync pushnames).
pub const NAME_RANK_PUSH: i64 = 30;
/// Verified business name (business `verified_name` notifications): above the
/// phone fallback, below any push or contact name.
pub const NAME_RANK_BUSINESS: i64 = 25;
/// Formatted phone number derived from the JID user.
pub const NAME_RANK_PHONE: i64 = 20;

/// JID user part (before `@`).
pub fn user_part(jid: &str) -> &str {
    jid.split('@').next().unwrap_or(jid)
}

/// JID domain (after `@`); empty when the JID carries none.
pub fn domain_part(jid: &str) -> &str {
    jid.split('@').nth(1).unwrap_or("")
}

/// True for group/newsletter/status-style chats: anything that is not a
/// user-identity domain. Only a group subject may name these.
pub fn is_group_jid(jid: &str) -> bool {
    !matches!(domain_part(jid), "s.whatsapp.net" | "lid" | "")
}

/// Format a phone-number user part for display, e.g. `5511917765309` →
/// `+55 11 91776-5309`. Brazil (`55` + 2-digit area + 8/9-digit local) gets
/// its customary grouping; other all-digit users get a plain `+`-prefix;
/// anything else comes back unchanged (empty in, empty out).
pub fn format_phone(user: &str) -> String {
    if user.is_empty() || !user.bytes().all(|b| b.is_ascii_digit()) {
        return user.to_string();
    }
    if (user.len() == 12 || user.len() == 13)
        && let Some(rest) = user.strip_prefix("55")
        && (rest.len() == 10 || rest.len() == 11)
    {
        let (area, local) = rest.split_at(2);
        let (head, tail) = local.split_at(local.len() - 4);
        return format!("+55 {area} {head}-{tail}");
    }
    format!("+{user}")
}

/// True when `name` is just the JID itself (or its phone formatting): an
/// auto-derived fallback, not a real name. Any phone-looking name on a
/// user-domain chat counts as a fallback even when the digits no longer match
/// the JID user (re-mapped LIDs, changed numbers): nobody names a contact
/// `+…digits…`.
pub fn is_fallback_name(jid: &str, name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let user = user_part(jid);
    name == jid || name == user || name == format_phone(user).as_str() || looks_like_phone(name)
}

/// A phone-looking display string: `+` followed only by digits, spaces,
/// dashes or parentheses.
fn looks_like_phone(name: &str) -> bool {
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

/// Inferred rank of an already-stored chat name: empty (0), fallback (20),
/// else the rank of the best current contact source that explains the value
/// (saved 40 / push 30 / business 25) — so a stored push-name-era row still
/// yields to a later contact sighting (and a stored business row to a later
/// push name), exactly as a fresh resolution would order them. A real name
/// no current source explains (e.g. a history-sync display name) keeps
/// contact rank (40): only a subject (50) or a contact rename (40, ties
/// rewrite) moves it. A stored group subject also infers 40 here — the
/// subject candidate (50) still beats it.
pub fn infer_stored_rank(conn: &Connection, jid: &str, stored: &str) -> i64 {
    if stored.trim().is_empty() {
        return 0;
    }
    if is_fallback_name(jid, stored) {
        return NAME_RANK_PHONE;
    }
    let stored = stored.trim();
    let (saved, push, business) = contact_names(conn, jid);
    if !saved.trim().is_empty() && stored == saved.trim() {
        return NAME_RANK_CONTACT;
    }
    if !push.trim().is_empty() && stored == push.trim() {
        return NAME_RANK_PUSH;
    }
    if !business.trim().is_empty() && stored == business.trim() {
        return NAME_RANK_BUSINESS;
    }
    NAME_RANK_CONTACT
}

/// Stored `chats.name` for the canonical row of `jid` (either alias side).
/// Empty when the row is missing or unnamed.
fn stored_chat_name(conn: &Connection, jid: &str) -> String {
    let canon = super::chats::resolve_canonical(conn, jid);
    let mut name: String = conn
        .query_row("SELECT name FROM chats WHERE jid = ?1", [&canon], |r| {
            r.get(0)
        })
        .unwrap_or_default();
    if name.trim().is_empty() {
        // The row may live under the other alias side (named before the
        // LID∼PN pair was learned): check the counterpart too.
        let counterpart = match domain_part(&canon) {
            "lid" => super::chats::pn_for_lid(conn, &canon),
            "s.whatsapp.net" => super::chats::lid_for_pn(conn, &canon),
            _ => None,
        };
        if let Some(other) = counterpart {
            name = conn
                .query_row("SELECT name FROM chats WHERE jid = ?1", [&other], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
        }
    }
    name
}

/// `(saved_name, push_name, business_name)` for `jid`, checking the
/// canonical contact row and then the counterpart alias side.
fn contact_names(conn: &Connection, jid: &str) -> (String, String, String) {
    let canon = super::chats::resolve_canonical(conn, jid);
    contact_names_for_canon(conn, &canon)
}

/// [`contact_names`] for an already-canonical JID (F2a item 4): the open
/// path resolves each distinct sender once and reuses it for every row.
pub fn contact_names_for_canon(conn: &Connection, canon: &str) -> (String, String, String) {
    let one = |key: &str| -> (String, String, String) {
        #[cfg(test)]
        crate::store::test_count_query();
        conn.prepare_cached(
            "SELECT saved_name, push_name, business_name FROM contacts WHERE jid = ?1",
        )
        .and_then(|mut q| q.query_row([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))))
        .unwrap_or_default()
    };
    let (mut saved, mut push, mut business) = one(canon);
    if saved.trim().is_empty() && push.trim().is_empty() && business.trim().is_empty() {
        let counterpart = match domain_part(canon) {
            "lid" => super::chats::pn_for_lid(conn, canon),
            "s.whatsapp.net" => super::chats::lid_for_pn(conn, canon),
            _ => None,
        };
        if let Some(other) = counterpart {
            (saved, push, business) = one(&other);
        }
    }
    (saved, push, business)
}

/// Best display name for `jid` from every local source, never empty.
/// Groups: subject → stored name → user part. DMs: stored real name →
/// contact name → push name → stored fallback → formatted phone (LID via the
/// LID∼PN mapping first) → raw user.
pub fn resolve_display_name(conn: &Connection, jid: &str) -> String {
    let canon = super::chats::resolve_canonical(conn, jid);
    if is_group_jid(&canon) {
        if let Ok(subject) =
            conn.query_row("SELECT subject FROM groups WHERE jid = ?1", [&canon], |r| {
                r.get::<_, String>(0)
            })
            && !subject.trim().is_empty()
        {
            return subject;
        }
        let stored = stored_chat_name(conn, &canon);
        if !stored.trim().is_empty() {
            return stored;
        }
        return user_part(&canon).to_string();
    }
    let stored = stored_chat_name(conn, &canon);
    if !stored.trim().is_empty() && !is_fallback_name(&canon, &stored) {
        return stored;
    }
    let (saved, push, business) = contact_names(conn, &canon);
    if !saved.trim().is_empty() {
        return saved;
    }
    if !push.trim().is_empty() {
        return push;
    }
    if !business.trim().is_empty() {
        return business;
    }
    if !stored.trim().is_empty() {
        return stored;
    }
    match domain_part(&canon) {
        "lid" => super::chats::pn_for_lid(conn, &canon)
            .map(|pn| format_phone(user_part(&pn)))
            .unwrap_or_else(|| user_part(&canon).to_string()),
        "s.whatsapp.net" => format_phone(user_part(&canon)),
        _ => user_part(&canon).to_string(),
    }
}

/// Display name for a message sender (group member or DM peer), never empty.
/// Same chain as [`resolve_display_name`] minus the chat row itself.
pub fn resolve_sender_name(conn: &Connection, sender_jid: &str) -> String {
    let canon = super::chats::resolve_canonical(conn, sender_jid);
    resolve_sender_name_canon(conn, &canon)
}

/// [`resolve_sender_name`] for an already-canonical sender (F2a item 4).
pub fn resolve_sender_name_canon(conn: &Connection, canon: &str) -> String {
    let (saved, push, business) = contact_names_for_canon(conn, canon);
    if !saved.trim().is_empty() {
        return saved;
    }
    if !push.trim().is_empty() {
        return push;
    }
    if !business.trim().is_empty() {
        return business;
    }
    match domain_part(canon) {
        "lid" => super::chats::pn_for_lid(conn, canon)
            .map(|pn| format_phone(user_part(&pn)))
            .unwrap_or_else(|| user_part(canon).to_string()),
        "s.whatsapp.net" => format_phone(user_part(canon)),
        _ => user_part(canon).to_string(),
    }
}

/// The latest message of `chat` for the `lastMessage*` roles: preview text,
/// `from_me`, sender JID. `None` only when the chat has no messages at all:
/// any existing message yields a non-empty preview (body, media/caption
/// label, deletion notice or a generic label), so the list never shows
/// "No messages yet" for a chat that has messages.
pub struct LatestPreview {
    pub text: String,
    pub from_me: bool,
    pub sender: String,
    /// T37: receipt status/kind of the preview row plus its media
    /// meta (voice seconds/ptt), parsed from the row blob here so
    /// bridges never re-query the messages table.
    pub status: String,
    pub kind: String,
    pub seconds: Option<u32>,
    pub ptt: bool,
    /// True when the preview text is a real caption/body (not a
    /// generated media label) — captions win over glyph labels.
    pub caption: bool,
}

fn preview_media_meta(blob: Option<&[u8]>) -> (Option<u32>, bool) {
    let Some(blob) = blob else {
        return (None, false);
    };
    let v: serde_json::Value = serde_json::from_slice(blob).unwrap_or(serde_json::Value::Null);
    (
        v.get("seconds")
            .and_then(|s| s.as_u64())
            .and_then(|s| u32::try_from(s).ok()),
        v.get("ptt").and_then(|b| b.as_bool()).unwrap_or(false),
    )
}

/// Collapse every whitespace run (newlines, tabs, multi-spaces) to single
/// spaces so previews render on one line and chat rows keep a constant
/// height.
pub fn one_line_preview(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Short label for a revoked (deleted) message.
pub const DELETED_LABEL: &str = "Message deleted";
/// Short label for message kinds with no dedicated preview.
pub const UNSUPPORTED_LABEL: &str = "Unsupported message";

/// Short label for an empty reaction (e.g. a removed reaction with no text).
pub const REACTION_LABEL: &str = "Reaction";
/// Short label for a poll with no question stored.
pub const POLL_LABEL: &str = "Poll";

/// Preview text for one message row, or `None` when the row is pure
/// protocol traffic (future types, call/system payloads) that must not
/// become the list preview while a displayable message exists.
fn display_preview(text: &str, kind: &str) -> Option<String> {
    let body = one_line_preview(text);
    if !body.trim().is_empty() {
        return Some(body);
    }
    match kind {
        "reaction" | "poll" => None,
        _ => media_preview(kind),
    }
}

/// Fallback label for the newest row when a chat holds no displayable
/// message at all, so the list never shows "No messages yet" for a chat
/// that has messages.
fn fallback_preview(kind: &str) -> String {
    match kind {
        "reaction" => REACTION_LABEL.to_string(),
        "poll" => POLL_LABEL.to_string(),
        _ => media_preview(kind).unwrap_or_else(|| UNSUPPORTED_LABEL.to_string()),
    }
}

pub fn latest_preview(conn: &Connection, chat: &str) -> Option<LatestPreview> {
    let canon = super::chats::resolve_canonical(conn, chat);
    // Window covers protocol bursts (call/system/future-type rows) so an older
    // real message still wins the preview; the scan stops at the first
    // displayable row, so wider chats cost one bounded query.
    type PreviewScanRow = (String, String, bool, String, bool, String, Option<Vec<u8>>);
    let rows: Vec<PreviewScanRow> = conn
        .prepare_cached(
            "SELECT body, kind, from_me, sender, revoked, status, content_blob FROM messages WHERE chat = ?1
             ORDER BY ts DESC, rowid DESC LIMIT 50",
        )
        .ok()?
        .query_map([&canon], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })
        .ok()?
        .collect::<Result<_, _>>()
        .ok()?;
    let newest = rows.first()?;
    // Newest displayable message wins; pure protocol rows are skipped so a
    // call/system/future-type row never hides real content behind
    // "Unsupported message".
    for (text, kind, from_me, sender, revoked, status, blob) in &rows {
        let (seconds, ptt) = preview_media_meta(blob.as_deref());
        if *revoked {
            return Some(LatestPreview {
                text: DELETED_LABEL.to_string(),
                from_me: *from_me,
                sender: sender.clone(),
                status: status.clone(),
                kind: kind.clone(),
                seconds,
                ptt,
                caption: false,
            });
        }
        if let Some(preview) = display_preview(text, kind) {
            return Some(LatestPreview {
                caption: !one_line_preview(text).trim().is_empty(),
                text: preview,
                from_me: *from_me,
                sender: sender.clone(),
                status: status.clone(),
                kind: kind.clone(),
                seconds,
                ptt,
            });
        }
    }
    let (seconds, ptt) = preview_media_meta(newest.6.as_deref());
    Some(LatestPreview {
        text: fallback_preview(&newest.1),
        from_me: newest.2,
        sender: newest.3.clone(),
        status: newest.5.clone(),
        kind: newest.1.clone(),
        seconds,
        ptt,
        caption: false,
    })
}

/// Emoji-prefixed preview for a media kind with no caption.
fn media_preview(kind: &str) -> Option<String> {
    let label = media_label(kind)?;
    let emoji = match kind {
        "image" => "📷 ",
        "video" => "🎬 ",
        "audio" => "🎵 ",
        "document" => "📄 ",
        _ => "",
    };
    Some(format!("{emoji}{label}"))
}

/// Localized-free kind label for media preview rows.
pub fn media_label(kind: &str) -> Option<&'static str> {
    match kind {
        "image" => Some("Photo"),
        "video" => Some("Video"),
        "audio" => Some("Audio"),
        "document" => Some("Document"),
        "sticker" => Some("Sticker"),
        _ => None,
    }
}

/// Record a push name: latest non-empty push name wins in `contacts`, other
/// columns untouched. Never creates a worse chat name: fills an empty or
/// fallback DM chat name only (rank [`NAME_RANK_PUSH`]).
pub fn note_push_name(conn: &Connection, jid: &str, push_name: &str) {
    let push = push_name.trim();
    if push.is_empty() {
        return;
    }
    let canon = super::chats::resolve_canonical(conn, jid);
    if let Err(e) = conn.execute(
        "INSERT INTO contacts(jid, push_name) VALUES (?1, ?2)
         ON CONFLICT(jid) DO UPDATE SET push_name = excluded.push_name",
        rusqlite::params![canon, push],
    ) {
        log::warn!("note_push_name contact failed: {e}");
    }
    set_chat_name(conn, &canon, push, NAME_RANK_PUSH);
}

/// Record a contact full/first name from an app-state contact action:
/// `full_name` wins when present, else `first_name` fills an empty slot.
/// Also links any `lid_jid`/`pn_jid` pair the action carries. Chat-name
/// update at rank [`NAME_RANK_CONTACT`].
pub fn note_contact_name(
    conn: &Connection,
    jid: &str,
    full_name: Option<&str>,
    first_name: Option<&str>,
    lid_jid: Option<&str>,
    pn_jid: Option<&str>,
) {
    let lid = lid_jid.map(str::trim).filter(|s| !s.is_empty());
    let pn = pn_jid.map(str::trim).filter(|s| !s.is_empty());
    if let (Some(l), Some(p)) = (lid, pn) {
        super::chats::link_alias(conn, l, p);
    }
    let canon = super::chats::resolve_canonical(conn, jid);
    let existing: String = conn
        .query_row(
            "SELECT saved_name FROM contacts WHERE jid = ?1",
            [&canon],
            |r| r.get(0),
        )
        .unwrap_or_default();
    let full = full_name.map(str::trim).filter(|s| !s.is_empty());
    let first = first_name.map(str::trim).filter(|s| !s.is_empty());
    // `full_name` always wins; a first name only fills an empty slot so a
    // later given-name sighting cannot clobber a fuller name.
    let saved = match (full, first) {
        (Some(f), _) => f.to_string(),
        (None, Some(f)) if existing.trim().is_empty() => f.to_string(),
        _ => existing,
    };
    if !saved.trim().is_empty() {
        if let Err(e) = conn.execute(
            "INSERT INTO contacts(jid, saved_name) VALUES (?1, ?2)
             ON CONFLICT(jid) DO UPDATE SET saved_name = excluded.saved_name",
            rusqlite::params![canon, saved],
        ) {
            log::warn!("note_contact_name contact failed: {e}");
        }
        // The materialized chat name follows the computed saved name (not the
        // raw sighting): ties rewrite the same value, never a stale one.
        set_chat_name(conn, &canon, &saved, NAME_RANK_CONTACT);
    }
}

/// Record a verified business name (business `verified_name` notification):
/// the latest non-empty sighting wins in `contacts`, other columns
/// untouched. Chat-name update at rank [`NAME_RANK_BUSINESS`]: above the
/// phone fallback, below any push or contact name, so it fills nameless rows
/// without ever clobbering a better name.
pub fn note_business_name(conn: &Connection, jid: &str, verified_name: &str) {
    let name = verified_name.trim();
    if name.is_empty() {
        return;
    }
    let canon = super::chats::resolve_canonical(conn, jid);
    if let Err(e) = conn.execute(
        "INSERT INTO contacts(jid, business_name) VALUES (?1, ?2)
         ON CONFLICT(jid) DO UPDATE SET business_name = excluded.business_name",
        rusqlite::params![canon, name],
    ) {
        log::warn!("note_business_name contact failed: {e}");
    }
    set_chat_name(conn, &canon, name, NAME_RANK_BUSINESS);
}

/// Ranked chat-name write: stores `candidate` when it is non-empty and its
/// rank beats (or ties) the stored name's inferred rank. Group chats only
/// accept subjects; DM chats accept anything ranked.
pub fn set_chat_name(conn: &Connection, jid: &str, candidate: &str, rank: i64) {
    let candidate = candidate.trim();
    if candidate.is_empty() {
        return;
    }
    let canon = super::chats::resolve_canonical(conn, jid);
    if is_group_jid(&canon) && rank < NAME_RANK_SUBJECT {
        return;
    }
    let stored: String = conn
        .query_row("SELECT name FROM chats WHERE jid = ?1", [&canon], |r| {
            r.get(0)
        })
        .unwrap_or_default();
    if rank < infer_stored_rank(conn, &canon, &stored) {
        return;
    }
    if let Err(e) = conn.execute(
        "UPDATE chats SET name = ?2 WHERE jid = ?1",
        rusqlite::params![canon, candidate],
    ) {
        log::warn!("set_chat_name failed: {e}");
    }
}

/// Stored group subject for `jid` (canonical row), or empty when unknown.
pub fn group_subject(conn: &Connection, jid: &str) -> String {
    let canon = super::chats::resolve_canonical(conn, jid);
    conn.query_row("SELECT subject FROM groups WHERE jid = ?1", [&canon], |r| {
        r.get(0)
    })
    .unwrap_or_default()
}

/// Record a group subject (history sync, subject-change notification, or a
/// one-time group-info fetch): stored in `groups` (insert or overwrite) and
/// applied to the chat row at rank [`NAME_RANK_SUBJECT`], which beats any
/// member name. Group chats only; blank subjects change nothing.
pub fn note_group_subject(conn: &Connection, jid: &str, subject: &str) {
    let subject = subject.trim();
    if subject.is_empty() {
        return;
    }
    let canon = super::chats::resolve_canonical(conn, jid);
    if !is_group_jid(&canon) {
        return;
    }
    if let Err(e) = conn.execute(
        "INSERT INTO groups(jid, subject) VALUES (?1, ?2)
         ON CONFLICT(jid) DO UPDATE SET subject = excluded.subject",
        rusqlite::params![canon, subject],
    ) {
        log::warn!("note_group_subject failed: {e}");
    }
    set_chat_name(conn, &canon, subject, NAME_RANK_SUBJECT);
}

/// Repair pass over stored chat names: every row with an empty or fallback
/// (phone-derived) name gets the current best display name, so
/// already-imported chats gain names without re-pairing. Runs at startup
/// and again whenever new name sources land (history-sync names, contact
/// actions, learned LID∼PN mappings): a stored fallback only ever loses to a
/// fresh resolution that differs, never to an equal-or-worse repeat, so the
/// pass converges. Returns the JIDs whose names changed, so callers can
/// refresh exactly those list rows.
pub fn backfill_chat_names(conn: &Connection) -> Vec<String> {
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT jid, name FROM chats")
        .and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    let mut changed = Vec::new();
    for (jid, stored) in rows {
        let needs = stored.trim().is_empty() || is_fallback_name(&jid, &stored);
        if !needs {
            continue;
        }
        let best = resolve_display_name(conn, &jid);
        if best.trim().is_empty() || best == stored {
            continue;
        }
        match conn.execute(
            "UPDATE chats SET name = ?2 WHERE jid = ?1",
            rusqlite::params![jid, best],
        ) {
            Ok(1) => changed.push(jid),
            Ok(_) => {}
            Err(e) => log::warn!("backfill_chat_names failed: {e}"),
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::chats::{ChatRow, upsert_chat};
    use crate::store::contacts::{ContactRow, upsert_contact};
    use crate::store::messages::MessageRow;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, conn)
    }

    fn dm(jid: &str) -> ChatRow {
        ChatRow {
            jid: jid.to_string(),
            kind: "dm".to_string(),
            ..ChatRow::default()
        }
    }

    #[test]
    fn format_phone_brazil_mobile_and_landline() {
        assert_eq!(format_phone("5511917765309"), "+55 11 91776-5309");
        assert_eq!(format_phone("553131111111"), "+55 31 3111-1111");
    }

    #[test]
    fn format_phone_generic_and_passthrough() {
        assert_eq!(format_phone("15551234567"), "+15551234567");
        assert_eq!(format_phone(""), "");
        assert_eq!(format_phone("not-a-number"), "not-a-number");
    }

    #[test]
    fn priority_chain_subject_beats_contact_beats_push_beats_phone() {
        let (_d, conn) = db();
        let chat = "5511917765309@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        // Phone fallback first.
        set_chat_name(&conn, chat, &format_phone("5511917765309"), NAME_RANK_PHONE);
        assert_eq!(resolve_display_name(&conn, chat), "+55 11 91776-5309");
        // Push name beats the phone fallback.
        note_push_name(&conn, chat, "Ann");
        assert_eq!(resolve_display_name(&conn, chat), "Ann");
        // Contact full name beats the push name…
        note_contact_name(&conn, chat, Some("Ann Doe"), Some("Ann"), None, None);
        assert_eq!(resolve_display_name(&conn, chat), "Ann Doe");
        // …and a stale push name never clobbers it back.
        note_push_name(&conn, chat, "Annie");
        assert_eq!(resolve_display_name(&conn, chat), "Ann Doe");
        assert_eq!(
            conn.query_row(
                "SELECT push_name FROM contacts WHERE jid = ?1",
                [chat],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "Annie"
        );
    }

    #[test]
    fn first_name_fills_empty_saved_name_only() {
        let (_d, conn) = db();
        let chat = "a@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        note_contact_name(&conn, chat, None, Some("Bob"), None, None);
        assert_eq!(resolve_display_name(&conn, chat), "Bob");
        // A later first-name-only sighting keeps the fuller name.
        note_contact_name(&conn, chat, Some("Bob Smith"), None, None, None);
        note_contact_name(&conn, chat, None, Some("Bobby"), None, None);
        assert_eq!(resolve_display_name(&conn, chat), "Bob Smith");
    }

    #[test]
    fn empty_candidate_never_overwrites() {
        let (_d, conn) = db();
        let chat = "a@s.whatsapp.net";
        let mut row = dm(chat);
        row.name = "Ann".to_string();
        upsert_chat(&conn, &row);
        set_chat_name(&conn, chat, "", NAME_RANK_CONTACT);
        set_chat_name(&conn, chat, "   ", NAME_RANK_CONTACT);
        assert_eq!(resolve_display_name(&conn, chat), "Ann");
    }

    #[test]
    fn group_subject_wins_and_members_do_not_leak() {
        let (_d, conn) = db();
        conn.execute(
            "INSERT INTO groups(jid, subject) VALUES ('g@g.us', 'Family')",
            [],
        )
        .unwrap();
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "g@g.us".to_string(),
                kind: "group".to_string(),
                ..ChatRow::default()
            },
        );
        // A member push name must never become the group name.
        set_chat_name(&conn, "g@g.us", "Bob", NAME_RANK_PUSH);
        assert_eq!(resolve_display_name(&conn, "g@g.us"), "Family");
        // …but the member still resolves as a sender name (non-numeric
        // users pass through rather than gaining a fake `+` prefix).
        assert_eq!(resolve_sender_name(&conn, "m@s.whatsapp.net"), "m");
    }

    #[test]
    fn lid_resolves_via_mapping_before_formatting() {
        let (_d, conn) = db();
        // Mapping learned (e.g. from a contact action or the client cache).
        crate::store::chats::link_alias(&conn, "12345@lid", "5511917765309@s.whatsapp.net");
        upsert_chat(&conn, &dm("12345@lid"));
        assert_eq!(
            resolve_display_name(&conn, "12345@lid"),
            "+55 11 91776-5309"
        );
        // Unmapped LIDs fall back to the raw user, never empty, never a
        // fake phone number.
        upsert_chat(&conn, &dm("99999@lid"));
        assert_eq!(resolve_display_name(&conn, "99999@lid"), "99999");
    }

    #[test]
    fn contact_action_links_lid_pn_pair() {
        let (_d, conn) = db();
        note_contact_name(
            &conn,
            "5511917765309@s.whatsapp.net",
            Some("Ann"),
            None,
            Some("12345@lid"),
            Some("5511917765309@s.whatsapp.net"),
        );
        assert_eq!(
            crate::store::chats::pn_for_lid(&conn, "12345@lid"),
            Some("5511917765309@s.whatsapp.net".to_string())
        );
    }

    #[test]
    fn contact_action_name_resolves_across_lid_mapping() {
        let (_d, conn) = db();
        // Contact action arrives on the PN side carrying the LID∼PN pair:
        // the LID chat shows the contact name, never raw LID digits — and a
        // LID chat with only the mapping (no name anywhere) shows the mapped
        // phone number instead of the LID user part.
        note_contact_name(
            &conn,
            "5511917765309@s.whatsapp.net",
            Some("Ann Doe"),
            Some("Ann"),
            Some("12345@lid"),
            Some("5511917765309@s.whatsapp.net"),
        );
        upsert_chat(&conn, &dm("12345@lid"));
        assert_eq!(resolve_display_name(&conn, "12345@lid"), "Ann Doe");
        assert_eq!(
            resolve_display_name(&conn, "5511917765309@s.whatsapp.net"),
            "Ann Doe"
        );
        crate::store::chats::link_alias(&conn, "99999@lid", "15551234567@s.whatsapp.net");
        upsert_chat(&conn, &dm("99999@lid"));
        assert_eq!(resolve_display_name(&conn, "99999@lid"), "+15551234567");
    }

    #[test]
    fn backfill_fills_empty_names_from_every_source() {
        let (_d, conn) = db();
        // DM with only a contact row.
        upsert_chat(&conn, &dm("a@s.whatsapp.net"));
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "a@s.whatsapp.net".to_string(),
                saved_name: "Alice".to_string(),
                ..ContactRow::default()
            },
        );
        // DM with nothing: phone fallback.
        upsert_chat(&conn, &dm("5511917765309@s.whatsapp.net"));
        // Group with a subject.
        conn.execute(
            "INSERT INTO groups(jid, subject) VALUES ('g@g.us', 'Family')",
            [],
        )
        .unwrap();
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "g@g.us".to_string(),
                kind: "group".to_string(),
                ..ChatRow::default()
            },
        );
        // DM with a real name already: untouched.
        let mut named = dm("b@s.whatsapp.net");
        named.name = "Bob".to_string();
        upsert_chat(&conn, &named);
        let changed = backfill_chat_names(&conn);
        assert_eq!(changed.len(), 3);
        let name = |jid: &str| -> String {
            conn.query_row("SELECT name FROM chats WHERE jid = ?1", [jid], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(name("a@s.whatsapp.net"), "Alice");
        assert_eq!(name("5511917765309@s.whatsapp.net"), "+55 11 91776-5309");
        assert_eq!(name("g@g.us"), "Family");
        assert_eq!(name("b@s.whatsapp.net"), "Bob");
        // Second run is a no-op.
        assert!(backfill_chat_names(&conn).is_empty());
    }

    #[test]
    fn backfill_refills_fallback_names_and_reports_changed() {
        let (_d, conn) = db();
        // Contact known before the chat row exists (history-sync arrival
        // order): the fresh row stores a phone fallback, and the repair
        // pass replaces it — reporting the change so the list model can
        // refresh it.
        note_contact_name(
            &conn,
            "5511917765309@s.whatsapp.net",
            Some("Ann Doe"),
            None,
            None,
            None,
        );
        let mut row = dm("5511917765309@s.whatsapp.net");
        row.name = "+55 11 91776-5309".to_string();
        upsert_chat(&conn, &row);
        let changed = backfill_chat_names(&conn);
        assert_eq!(changed, vec!["5511917765309@s.whatsapp.net".to_string()]);
        let name: String = conn
            .query_row(
                "SELECT name FROM chats WHERE jid = '5511917765309@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(name, "Ann Doe");
        // Second run is a no-op once nothing improves.
        assert!(backfill_chat_names(&conn).is_empty());
    }

    #[test]
    fn name_chain_contact_beats_push_beats_business_beats_phone() {
        let (_d, conn) = db();
        let chat = "5511917765309@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        // Phone fallback bottoms out the chain.
        assert_eq!(resolve_display_name(&conn, chat), "+55 11 91776-5309");
        // A verified business name beats the phone fallback.
        note_business_name(&conn, chat, "Acme Inc");
        assert_eq!(resolve_display_name(&conn, chat), "Acme Inc");
        // A push name beats the verified business name.
        note_push_name(&conn, chat, "Annie");
        assert_eq!(resolve_display_name(&conn, chat), "Annie");
        // A contact full name beats everything below it…
        note_contact_name(&conn, chat, Some("Ann Doe"), Some("Ann"), None, None);
        assert_eq!(resolve_display_name(&conn, chat), "Ann Doe");
        // …and a later business sighting never clobbers it back.
        note_business_name(&conn, chat, "Acme Corp");
        assert_eq!(resolve_display_name(&conn, chat), "Ann Doe");
        // Sender names follow the same chain.
        assert_eq!(resolve_sender_name(&conn, chat), "Ann Doe");
        // The business column kept the latest sighting for the record.
        let business: String = conn
            .query_row(
                "SELECT business_name FROM contacts WHERE jid = ?1",
                [chat],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(business, "Acme Corp");
    }

    #[test]
    fn business_name_empty_never_overwrites() {
        let (_d, conn) = db();
        let chat = "a@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        note_business_name(&conn, chat, "   ");
        note_business_name(&conn, chat, "");
        assert_eq!(resolve_display_name(&conn, chat), "a");
        note_push_name(&conn, chat, "Annie");
        note_business_name(&conn, chat, "");
        assert_eq!(resolve_display_name(&conn, chat), "Annie");
    }

    #[test]
    fn one_line_preview_collapses_newlines() {
        assert_eq!(
            one_line_preview("line1\nline2\r\nline3"),
            "line1 line2 line3"
        );
        assert_eq!(one_line_preview("a\n\n\nb"), "a b");
        assert_eq!(one_line_preview("tab\there"), "tab here");
    }

    #[test]
    fn one_line_preview_trims() {
        assert_eq!(one_line_preview("  padded  "), "padded");
        assert_eq!(one_line_preview("\n  spaced out \t\n"), "spaced out");
        assert_eq!(one_line_preview(""), "");
        assert_eq!(one_line_preview("   "), "");
    }

    #[test]
    fn latest_preview_skips_unsupported_rows_for_newest_displayable() {
        let (_d, conn) = db();
        let chat = "a@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: chat.to_string(),
                id: "m1".to_string(),
                sender: chat.to_string(),
                kind: "text".to_string(),
                body: "hello".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        // A newer protocol/future-type row must not hide the newest
        // displayable message behind "Unsupported message".
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: chat.to_string(),
                id: "m2".to_string(),
                sender: chat.to_string(),
                kind: "unsupported".to_string(),
                ts: 20,
                ..MessageRow::default()
            },
        );
        let p = latest_preview(&conn, chat).unwrap();
        assert_eq!((p.text.as_str(), p.from_me), ("hello", false));
    }

    #[test]
    fn latest_preview_skips_deep_protocol_stack() {
        let (_d, conn) = db();
        let chat = "a@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: chat.to_string(),
                id: "m0".to_string(),
                sender: chat.to_string(),
                kind: "text".to_string(),
                body: "hello".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        // A burst of protocol/future-type rows (call/system payloads) must
        // not hide the older real message behind the fallback label.
        for i in 1..=12 {
            crate::store::messages::upsert_message(
                &conn,
                &MessageRow {
                    chat: chat.to_string(),
                    id: format!("p{i}"),
                    sender: chat.to_string(),
                    kind: "unsupported".to_string(),
                    ts: 10 + i,
                    ..MessageRow::default()
                },
            );
        }
        assert_eq!(latest_preview(&conn, chat).unwrap().text, "hello");
    }

    #[test]
    fn latest_preview_passes_through_reaction_and_poll_bodies() {
        let (_d, conn) = db();
        upsert_chat(&conn, &dm("a@s.whatsapp.net"));
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: "a@s.whatsapp.net".to_string(),
                id: "m1".to_string(),
                sender: "a@s.whatsapp.net".to_string(),
                kind: "reaction".to_string(),
                body: "👍".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        assert_eq!(
            latest_preview(&conn, "a@s.whatsapp.net").unwrap().text,
            "👍"
        );
        upsert_chat(&conn, &dm("b@s.whatsapp.net"));
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: "b@s.whatsapp.net".to_string(),
                id: "m1".to_string(),
                sender: "b@s.whatsapp.net".to_string(),
                kind: "poll".to_string(),
                body: "Lunch?".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        assert_eq!(
            latest_preview(&conn, "b@s.whatsapp.net").unwrap().text,
            "Lunch?"
        );
    }

    #[test]
    fn latest_preview_revoked_newest_wins_over_older_text() {
        let (_d, conn) = db();
        let chat = "a@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: chat.to_string(),
                id: "m1".to_string(),
                sender: chat.to_string(),
                kind: "text".to_string(),
                body: "hello".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        // The newest row deleted its message: the preview names the deletion
        // instead of showing the older text.
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: chat.to_string(),
                id: "m2".to_string(),
                sender: chat.to_string(),
                kind: "text".to_string(),
                revoked: true,
                ts: 20,
                ..MessageRow::default()
            },
        );
        assert_eq!(latest_preview(&conn, chat).unwrap().text, "Message deleted");
    }

    #[test]
    fn latest_preview_labels_lone_protocol_rows() {
        let (_d, conn) = db();
        // Only protocol rows: the newest still gets a label so the list
        // never shows "No messages yet" for a chat that has messages.
        upsert_chat(&conn, &dm("a@s.whatsapp.net"));
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: "a@s.whatsapp.net".to_string(),
                id: "m1".to_string(),
                sender: "a@s.whatsapp.net".to_string(),
                kind: "unsupported".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        assert_eq!(
            latest_preview(&conn, "a@s.whatsapp.net").unwrap().text,
            "Unsupported message"
        );
        // Empty reactions/polls name what they are instead of "Unsupported".
        upsert_chat(&conn, &dm("b@s.whatsapp.net"));
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: "b@s.whatsapp.net".to_string(),
                id: "m1".to_string(),
                sender: "b@s.whatsapp.net".to_string(),
                kind: "reaction".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        assert_eq!(
            latest_preview(&conn, "b@s.whatsapp.net").unwrap().text,
            "Reaction"
        );
        upsert_chat(&conn, &dm("c@s.whatsapp.net"));
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: "c@s.whatsapp.net".to_string(),
                id: "m1".to_string(),
                sender: "c@s.whatsapp.net".to_string(),
                kind: "poll".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        assert_eq!(
            latest_preview(&conn, "c@s.whatsapp.net").unwrap().text,
            "Poll"
        );
    }

    #[test]
    fn latest_preview_text_and_media_labels() {
        let (_d, conn) = db();
        let chat = "a@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        assert!(latest_preview(&conn, chat).is_none());
        let mut m = MessageRow {
            chat: chat.to_string(),
            id: "m1".to_string(),
            sender: chat.to_string(),
            ts: 10,
            kind: "text".to_string(),
            body: "hello".to_string(),
            ..MessageRow::default()
        };
        crate::store::messages::upsert_message(&conn, &m);
        let p = latest_preview(&conn, chat).unwrap();
        assert_eq!((p.text.as_str(), p.from_me), ("hello", false));
        m.id = "m2".to_string();
        m.ts = 20;
        m.kind = "image".to_string();
        m.body = String::new();
        crate::store::messages::upsert_message(&conn, &m);
        let p = latest_preview(&conn, chat).unwrap();
        assert_eq!(p.text, "📷 Photo");
        assert_eq!(media_label("video"), Some("Video"));
        assert_eq!(media_label("audio"), Some("Audio"));
        assert_eq!(media_label("document"), Some("Document"));
        assert_eq!(media_label("sticker"), Some("Sticker"));
        assert_eq!(media_label("text"), None);
    }

    #[test]
    fn latest_preview_never_empty_when_messages_exist() {
        let (_d, conn) = db();
        let chat = "a@s.whatsapp.net";
        upsert_chat(&conn, &dm(chat));
        // Unsupported payloads (protocol messages, future types) get a
        // short label instead of an empty preview: the list must not show
        // "No messages yet" for a chat that has messages.
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: chat.to_string(),
                id: "m1".to_string(),
                sender: chat.to_string(),
                kind: "unsupported".to_string(),
                ts: 10,
                ..MessageRow::default()
            },
        );
        assert_eq!(
            latest_preview(&conn, chat).unwrap().text,
            "Unsupported message"
        );
        // Revoked (deleted) messages name what happened.
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: chat.to_string(),
                id: "m2".to_string(),
                sender: chat.to_string(),
                kind: "text".to_string(),
                revoked: true,
                ts: 20,
                ..MessageRow::default()
            },
        );
        assert_eq!(latest_preview(&conn, chat).unwrap().text, "Message deleted");
        // Multi-line bodies collapse to one line; rows keep constant height.
        crate::store::messages::upsert_message(
            &conn,
            &MessageRow {
                chat: chat.to_string(),
                id: "m3".to_string(),
                sender: chat.to_string(),
                kind: "text".to_string(),
                body: "line one\nline two\r\nline three".to_string(),
                ts: 30,
                ..MessageRow::default()
            },
        );
        assert_eq!(
            latest_preview(&conn, chat).unwrap().text,
            "line one line two line three"
        );
    }
}
