// SPDX-License-Identifier: GPL-3.0-or-later
//! `messages` rows and idempotent keyed inserts.

use rusqlite::{Connection, OptionalExtension};

/// One row of `messages` (§6). Key: `(chat, id, from_me, sender)`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MessageRow {
    pub chat: String,
    pub id: String,
    pub sender: String,
    pub from_me: bool,
    pub ts: i64,
    pub server_ts: i64,
    pub kind: String,
    pub body: String,
    pub content_blob: Option<Vec<u8>>,
    pub quoted_chat: Option<String>,
    pub quoted_id: Option<String>,
    pub edited_ts: Option<i64>,
    pub revoked: bool,
    pub status: String,
    pub starred: bool,
    pub view_once: bool,
    pub expires_at: Option<i64>,
    pub media_id: Option<String>,
}

/// Insert `msg` under its canonical chat; `true` = inserted, `false` =
/// duplicate key (or, on unexpected storage errors, not persisted).
/// The parent chat row is created as a stub when missing so the `chats`
/// foreign key always holds. Every attempt also advances the chat row:
/// `last_ts` tracks the newest seen timestamp (monotonic `max`, so replays
/// are idempotent) and `unread` grows by one per newly inserted inbound
/// (non-`from_me`) message at or past the chat watermark — older replays
/// against a zeroed counter never re-inflate it, and duplicates never
/// double-count (see `touch_chat_for_message`).
///
/// Thin bool wrapper over [`try_upsert_message`] for non-critical
/// callers; storage failures degrade to `false` (and a warning).
pub fn upsert_message(conn: &Connection, msg: &MessageRow) -> bool {
    match try_upsert_message(conn, msg) {
        Ok(inserted) => inserted,
        Err(e) => {
            log::warn!("upsert_message failed: {e}");
            false
        }
    }
}

/// Checked form of [`upsert_message`] (M-C2/F5b): `Ok(true)` = inserted,
/// `Ok(false)` = duplicate key or intake skipped by a clear/delete
/// tombstone (M-I3, see [`super::chats::chat_intake_blocked`]), and
/// `Err` = storage failure, so critical callers (history ingest) can
/// tell a real failure from a duplicate and roll back instead of ACK-ing
/// a chunk that never landed. The blocked check reads the chat row on
/// this same connection before the stub insert, so a skipped row never
/// resurrects a cleared/deleted chat.
///
/// Expiry stamping (M-I4/F5b): when the chat row carries
/// `ephemeral_secs` and the caller left `expires_at` unset, the row is
/// stored with `expires_at = ts + ephemeral_secs` so
/// [`sweep_expired`] can purge it. Intake `ts` is the documented
/// approximation of the read time (the true read receipt lands later,
/// if at all); an explicit caller-provided `expires_at` always wins.
pub fn try_upsert_message(conn: &Connection, msg: &MessageRow) -> Result<bool, rusqlite::Error> {
    let chat = super::chats::resolve_canonical(conn, &msg.chat);
    let sender = super::chats::resolve_canonical(conn, &msg.sender);
    if super::chats::chat_intake_blocked(conn, &chat, msg.ts) {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO chats(jid) VALUES (?1) ON CONFLICT(jid) DO NOTHING",
        [&chat],
    )?;
    // The `media_id` FK requires the index row first: stub a `pending`
    // entry when the transfer lot has not indexed this id yet, so intake
    // never drops a media row (dangling ids used to fail the insert and —
    // on the hook path — roll back the whole batch). Existing index rows
    // are never touched (`DO NOTHING` keeps their CDN columns intact).
    if let Some(media_id) = msg.media_id.as_deref() {
        conn.execute(
            "INSERT INTO media(id, state) VALUES (?1, 'pending') ON CONFLICT(id) DO NOTHING",
            [media_id],
        )?;
    }
    // Signal traffic (`poll_vote`/`event_response` rows from translate):
    // fold the ballot/response into its table and keep no timeline row, so
    // every intake path (live + history sync) stays clean with no actor
    // changes. The parent id rides `body`, the voter is `sender`.
    if msg.kind == "poll_vote" {
        // T25: open the sealed ballot with the creation secret (stored
        // in the parent row's blob); any failure (no parent/secret,
        // wrong addressing) stays sealed `""` — counted in the total
        // only, never on a guessed option. Checked recorder (review
        // r0): a storage failure propagates as Err.
        let hash = open_sealed_poll_ballot(conn, &chat, &msg.body, &sender, msg);
        let changed = try_record_poll_vote(conn, &chat, &msg.body, &sender, &hash, msg.ts)?;
        touch_chat_for_message(conn, &chat, &msg.id, msg.ts, changed && !msg.from_me);
        return Ok(changed);
    }
    if msg.kind == "event_response" {
        let response = open_sealed_event_response(conn, &chat, &msg.body, &sender, msg);
        let changed =
            try_record_event_response(conn, &chat, &msg.body, &sender, &response, msg.ts)?;
        touch_chat_for_message(conn, &chat, &msg.id, msg.ts, changed && !msg.from_me);
        return Ok(changed);
    }
    // M-I4 (F5b): stamp the disappearing-timer deadline from the chat
    // row when the caller did not provide one (see the fn doc).
    let expires_at = msg.expires_at.or_else(|| {
        let ephemeral_secs: Option<i64> = conn
            .query_row(
                "SELECT ephemeral_secs FROM chats WHERE jid = ?1",
                [&chat],
                |r| r.get(0),
            )
            .ok()
            .flatten();
        ephemeral_secs
            .filter(|secs| *secs > 0)
            .map(|secs| msg.ts + secs)
    });
    let inserted = conn.execute(
        "INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body,
            content_blob, quoted_chat, quoted_id, edited_ts, revoked, status,
            starred, view_once, expires_at, media_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(chat, id, from_me, sender) DO NOTHING",
        rusqlite::params![
            chat,
            msg.id,
            sender,
            msg.from_me,
            msg.ts,
            msg.server_ts,
            msg.kind,
            msg.body,
            msg.content_blob,
            msg.quoted_chat,
            msg.quoted_id,
            msg.edited_ts,
            msg.revoked,
            msg.status,
            msg.starred,
            msg.view_once,
            expires_at,
            msg.media_id,
        ],
    )? == 1;
    touch_chat_for_message(conn, &chat, &msg.id, msg.ts, inserted && !msg.from_me);
    if inserted {
        apply_pending_for_message(conn, &chat, &msg.id, &sender, msg.view_once);
    }
    Ok(inserted)
}

/// Max retained offline receipts / played observations (WN cap).
pub const OFFLINE_MAX_PENDING: i64 = 4096;
/// Offline-receipt retention: 7 days (WN), in epoch seconds.
pub const OFFLINE_RETENTION_SECS: i64 = 7 * 24 * 60 * 60;

/// Wall-clock epoch seconds for `received_ts` stamps.
fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// True when a `messages` row owns `(chat, msg_id)`.
fn message_exists(conn: &Connection, chat_canon: &str, msg_id: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE chat = ?1 AND id = ?2)",
        rusqlite::params![chat_canon, msg_id],
        |r| r.get(0),
    )
    .unwrap_or(false)
}

/// Retain one receipt whose message row does not exist yet (V7b, WN
/// `offline_receipts::retain`): `MIN(ts)` per key, `received_ts` taken
/// from the latest sighting. Applied by the insert that creates the row.
pub fn retain_offline_receipt(
    conn: &Connection,
    chat: &str,
    msg_id: &str,
    participant: &str,
    kind: &str,
    ts: i64,
    received_ts: i64,
) {
    let canon = super::chats::resolve_canonical(conn, chat);
    if let Err(e) = conn.execute(
        "INSERT INTO offline_receipts(chat, msg_id, participant, kind, ts, received_ts)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(chat, msg_id, participant, kind) DO UPDATE SET
           ts = min(ts, excluded.ts), received_ts = excluded.received_ts",
        rusqlite::params![canon, msg_id, participant, kind, ts, received_ts],
    ) {
        log::warn!("retain_offline_receipt failed: {e}");
    }
}

/// Prune orphaned offline receipts at `now_ts`: older than 7 days, or
/// beyond the newest [`OFFLINE_MAX_PENDING`] rows (WN `prune`).
pub fn prune_offline_receipts(conn: &Connection, now_ts: i64) {
    if let Err(e) = conn.execute(
        "DELETE FROM offline_receipts WHERE received_ts < ?1
           OR rowid IN (SELECT rowid FROM offline_receipts
                        ORDER BY received_ts DESC, rowid DESC
                        LIMIT -1 OFFSET ?2)",
        rusqlite::params![now_ts - OFFLINE_RETENTION_SECS, OFFLINE_MAX_PENDING],
    ) {
        log::warn!("prune_offline_receipts failed: {e}");
    }
}

/// Note one played observation whose message row may not exist yet
/// (V7b, WN `audio_played::observe`): first sighting wins, then the
/// account cap prunes the oldest beyond [`OFFLINE_MAX_PENDING`].
pub fn note_played_pending(
    conn: &Connection,
    chat: &str,
    msg_id: &str,
    author: &str,
    received_ts: i64,
) {
    let canon = super::chats::resolve_canonical(conn, chat);
    if let Err(e) = conn.execute(
        "INSERT INTO audio_played_pending(chat, msg_id, author, received_ts)
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(chat, msg_id, author) DO NOTHING",
        rusqlite::params![canon, msg_id, author, received_ts],
    ) {
        log::warn!("note_played_pending failed: {e}");
        return;
    }
    prune_played_pending(conn);
}

/// Cap-only prune for played observations (WN: no TTL, cap eviction).
pub fn prune_played_pending(conn: &Connection) {
    if let Err(e) = conn.execute(
        "DELETE FROM audio_played_pending WHERE rowid IN
           (SELECT rowid FROM audio_played_pending
            ORDER BY received_ts DESC, rowid DESC LIMIT -1 OFFSET ?1)",
        [OFFLINE_MAX_PENDING],
    ) {
        log::warn!("prune_played_pending failed: {e}");
    }
}

/// Apply retained evidence for a freshly inserted row: offline receipts
/// move into `receipts` (MIN semantics, then consumed); played
/// observations become a `played` receipt — never for view-once rows
/// (D9). Cheap existence probes keep the hot insert path at two SELECTs.
fn apply_pending_for_message(
    conn: &Connection,
    chat_canon: &str,
    msg_id: &str,
    sender: &str,
    view_once: bool,
) {
    let has_offline: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM offline_receipts WHERE chat = ?1 AND msg_id = ?2)",
            rusqlite::params![chat_canon, msg_id],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if has_offline {
        if let Err(e) = conn.execute(
            "INSERT INTO receipts(chat, msg_id, participant, kind, ts)
             SELECT chat, msg_id, participant, kind, ts FROM offline_receipts
             WHERE chat = ?1 AND msg_id = ?2
             ON CONFLICT(chat, msg_id, participant, kind) DO UPDATE SET
               ts = min(ts, excluded.ts)",
            rusqlite::params![chat_canon, msg_id],
        ) {
            log::warn!("apply offline receipts failed: {e}");
        }
        if let Err(e) = conn.execute(
            "DELETE FROM offline_receipts WHERE chat = ?1 AND msg_id = ?2",
            rusqlite::params![chat_canon, msg_id],
        ) {
            log::warn!("consume offline receipts failed: {e}");
        }
    }
    if view_once {
        return;
    }
    let played: Vec<(String, i64, i64)> = conn
        .prepare_cached(
            "SELECT author, received_ts, ambiguous FROM audio_played_pending
             WHERE chat = ?1 AND msg_id = ?2",
        )
        .and_then(|mut q| {
            q.query_map(rusqlite::params![chat_canon, msg_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    for (author, received_ts, ambiguous) in played {
        if ambiguous != 0 {
            continue;
        }
        // An empty author matches any sender (DM key carries none); a
        // named author must be the row's sender (canonicalised at insert).
        if !author.is_empty() && author != sender {
            continue;
        }
        let participant = if author.is_empty() {
            sender.to_string()
        } else {
            author.clone()
        };
        if let Err(e) = conn.execute(
            "INSERT INTO receipts(chat, msg_id, participant, kind, ts)
             VALUES (?1, ?2, ?3, 'played', ?4)
             ON CONFLICT(chat, msg_id, participant, kind) DO UPDATE SET
               ts = min(ts, excluded.ts)",
            rusqlite::params![chat_canon, msg_id, participant, received_ts],
        ) {
            log::warn!("apply played pending failed: {e}");
        }
        if let Err(e) = conn.execute(
            "DELETE FROM audio_played_pending WHERE chat = ?1 AND msg_id = ?2 AND author = ?3",
            rusqlite::params![chat_canon, msg_id, author],
        ) {
            log::warn!("consume played pending failed: {e}");
        }
    }
}

/// Advance the chat row for one message intake (V7c, Task 7): `last_ts`
/// is the newest seen timestamp; `unread` grows for a newly inserted
/// inbound message the read watermark does not cover (`ts` above
/// `read_boundary_ts` and id outside `read_boundary_ids` — WN
/// `ReadState::covers`). This replaces the pre-V7c
/// `(ts >= last_ts OR unread > 0)` heuristic: a replay older than the
/// watermark never resurrects a read chat, while rows newer than the
/// watermark always count, same-second siblings included.
/// (`unread` is listed before `last_ts` so the comparisons always see
/// the pre-update row, regardless of per-column evaluation order.)
fn touch_chat_for_message(
    conn: &Connection,
    chat: &str,
    msg_id: &str,
    ts: i64,
    count_unread: bool,
) {
    let covered = if count_unread {
        let (boundary, ids) = super::chats::read_state_values(conn, chat);
        ts <= boundary || ids.iter().any(|id| id == msg_id)
    } else {
        false
    };
    if let Err(e) = conn.execute(
        "UPDATE chats SET
            unread = unread + CASE WHEN ?3 = 1 THEN 1 ELSE 0 END,
            last_ts = max(last_ts, ?2)
         WHERE jid = ?1",
        rusqlite::params![chat, ts, if count_unread && !covered { 1 } else { 0 }],
    ) {
        log::warn!("touch_chat_for_message failed: {e}");
    }
}

/// Fill `chats.name` from a sender display name (push name) when it is still
/// empty, so the chat list does not show a raw JID while a name is known.
/// Only direct-message chats take the sender's name — group/newsletter chats
/// keep their subject (empty until history sync or a subject change provides
/// one). Never overwrites an existing name.
///
/// Delegates to the ranked name chain ([`super::names::note_push_name`]): an
/// empty or phone-fallback DM name takes the push name, a real name never
/// loses to it, and the push name is also recorded on the contact row.
pub fn ensure_chat_name(conn: &Connection, jid: &str, name: &str) {
    super::names::note_push_name(conn, jid, name);
}

/// `messages` columns in row-mapping order.
pub const MESSAGE_COLS: &str = "chat, id, sender, from_me, ts, server_ts, kind, body,
    content_blob, quoted_chat, quoted_id, edited_ts, revoked, status,
    starred, view_once, expires_at, media_id";

/// Same columns qualified for the `m` alias in FTS joins.
pub const MESSAGE_COLS_M: &str = "m.chat, m.id, m.sender, m.from_me, m.ts, m.server_ts,
    m.kind, m.body, m.content_blob, m.quoted_chat, m.quoted_id, m.edited_ts,
    m.revoked, m.status, m.starred, m.view_once, m.expires_at, m.media_id";

pub fn row_to_message_pub(r: &rusqlite::Row<'_>) -> Result<MessageRow, rusqlite::Error> {
    row_to_message(r)
}

fn row_to_message(r: &rusqlite::Row<'_>) -> Result<MessageRow, rusqlite::Error> {
    Ok(MessageRow {
        chat: r.get(0)?,
        id: r.get(1)?,
        sender: r.get(2)?,
        from_me: r.get(3)?,
        ts: r.get(4)?,
        server_ts: r.get(5)?,
        kind: r.get(6)?,
        body: r.get(7)?,
        content_blob: r.get(8)?,
        quoted_chat: r.get(9)?,
        quoted_id: r.get(10)?,
        edited_ts: r.get(11)?,
        revoked: r.get(12)?,
        status: r.get(13)?,
        starred: r.get(14)?,
        view_once: r.get(15)?,
        expires_at: r.get(16)?,
        media_id: r.get(17)?,
    })
}

/// Newest-first message window ending before `before_ts` (exclusive).
/// Storage errors yield an empty window and a warning.
pub fn page_messages(conn: &Connection, chat: &str, before_ts: i64, limit: i64) -> Vec<MessageRow> {
    #[cfg(test)]
    crate::store::test_count_query();
    let sql = format!(
        "SELECT {MESSAGE_COLS} FROM messages WHERE chat = ?1 AND ts < ?2
         ORDER BY ts DESC, rowid DESC LIMIT ?3"
    );
    match conn.prepare_cached(&sql).and_then(|mut q| {
        q.query_map((chat, before_ts, limit), row_to_message)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("page_messages failed: {e}");
            Vec::new()
        }
    }
}

/// T51: media rows for one chat, newest first (gallery source).
/// View-once rows are excluded: they never enter the persistent
/// gallery (the viewer shows them single-shot only).
pub fn media_messages(conn: &Connection, chat: &str, limit: i64) -> Vec<MessageRow> {
    let canon = super::chats::resolve_canonical(conn, chat);
    #[cfg(test)]
    crate::store::test_count_query();
    let sql = format!(
        "SELECT {MESSAGE_COLS} FROM messages
         WHERE chat = ?1 AND media_id IS NOT NULL AND view_once = 0
         ORDER BY ts DESC, rowid DESC LIMIT ?2"
    );
    match conn.prepare_cached(&sql).and_then(|mut q| {
        q.query_map((canon, limit), row_to_message)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("media_messages failed: {e}");
            Vec::new()
        }
    }
}

/// Record one poll ballot; later ballots from the same voter replace earlier
/// ones (last-vote-wins, mirroring the crate's `aggregate_votes`). Returns
/// `true` when the table learned something new (new voter or changed hash).
/// `options_hash` is `""` while the ballot is still sealed (decryption needs
/// the creation secret, owned by the tally lot); sealed ballots count toward
/// the total but toward no option.
pub fn record_poll_vote(
    conn: &Connection,
    chat: &str,
    poll_id: &str,
    voter: &str,
    options_hash: &str,
    ts: i64,
) -> bool {
    match try_record_poll_vote(conn, chat, poll_id, voter, options_hash, ts) {
        Ok(changed) => changed,
        Err(e) => {
            log::warn!("record_poll_vote failed: {e}");
            false
        }
    }
}

/// Checked form of [`record_poll_vote`] (review r0): storage failures
/// surface as `Err` instead of a duplicate-looking `false`, so
/// [`try_upsert_message`]'s signal branch keeps the checked contract.
pub fn try_record_poll_vote(
    conn: &Connection,
    chat: &str,
    poll_id: &str,
    voter: &str,
    options_hash: &str,
    ts: i64,
) -> Result<bool, rusqlite::Error> {
    let chat = super::chats::resolve_canonical(conn, chat);
    let voter = super::chats::resolve_canonical(conn, voter);
    let new = conn.execute(
        "INSERT INTO poll_votes(chat, poll_id, voter, options_hash, ts)
         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(chat, poll_id, voter) DO NOTHING",
        rusqlite::params![chat, poll_id, voter, options_hash, ts],
    )? == 1;
    if new {
        return Ok(true);
    }
    Ok(conn.execute(
        "UPDATE poll_votes SET options_hash = ?4, ts = ?5
         WHERE chat = ?1 AND poll_id = ?2 AND voter = ?3
           AND options_hash != ?4",
        rusqlite::params![chat, poll_id, voter, options_hash, ts],
    )? == 1)
}

/// T25: decrypt one sealed ballot signal row against its creation
/// row (secret in the parent blob, creator = parent sender). Returns
/// comma-joined option hashes, or `""` when still sealed/unopenable.
fn open_sealed_poll_ballot(
    conn: &Connection,
    chat: &str,
    poll_id: &str,
    voter: &str,
    msg: &MessageRow,
) -> String {
    let sealed = crate::backend::structured::parse_sealed_poll_blob(msg.content_blob.as_deref());
    let parent = message_by_id(conn, chat, poll_id);
    let opened = (|| {
        let (payload, iv) = sealed?;
        let parent = parent.as_ref()?;
        let secret =
            crate::backend::structured::poll_creation_secret(parent.content_blob.as_deref())?;
        crate::backend::structured::open_poll_ballot(
            &payload,
            &iv,
            &secret,
            poll_id,
            &parent.sender,
            voter,
        )
        .ok()
    })();
    opened.map(|h| h.join(",")).unwrap_or_default()
}

/// T25: decrypt one sealed RSVP signal row against its creation row.
fn open_sealed_event_response(
    conn: &Connection,
    chat: &str,
    event_id: &str,
    participant: &str,
    msg: &MessageRow,
) -> String {
    let sealed = crate::backend::structured::parse_sealed_event_blob(msg.content_blob.as_deref());
    let parent = message_by_id(conn, chat, event_id);
    let opened = (|| {
        let (payload, iv) = sealed?;
        let parent = parent.as_ref()?;
        let secret =
            crate::backend::structured::event_creation_secret(parent.content_blob.as_deref())?;
        crate::backend::structured::open_event_response(
            &payload,
            &iv,
            &secret,
            event_id,
            &parent.sender,
            participant,
        )
        .ok()
    })();
    opened.unwrap_or_default()
}

/// One voter's stored ballot (`""` = sealed or no ballot; `None` = no row).
pub fn poll_vote_of(conn: &Connection, chat: &str, poll_id: &str, voter: &str) -> Option<String> {
    conn.query_row(
        "SELECT options_hash FROM poll_votes WHERE chat = ?1 AND poll_id = ?2 AND voter = ?3",
        rusqlite::params![chat, poll_id, voter],
        |r| r.get(0),
    )
    .optional()
    .unwrap_or(None)
}

/// Drop one voter's ballot row (T26 rollback of a failed vote send).
pub fn delete_poll_vote(conn: &Connection, chat: &str, poll_id: &str, voter: &str) -> bool {
    let chat = super::chats::resolve_canonical(conn, chat);
    let voter = super::chats::resolve_canonical(conn, voter);
    conn.execute(
        "DELETE FROM poll_votes WHERE chat = ?1 AND poll_id = ?2 AND voter = ?3",
        rusqlite::params![chat, poll_id, voter],
    )
    .unwrap_or(0)
        == 1
}

/// Drop one participant's RSVP row (T26 rollback).
pub fn delete_event_response(
    conn: &Connection,
    chat: &str,
    event_id: &str,
    participant: &str,
) -> bool {
    let chat = super::chats::resolve_canonical(conn, chat);
    let participant = super::chats::resolve_canonical(conn, participant);
    conn.execute(
        "DELETE FROM event_responses WHERE chat = ?1 AND event_id = ?2 AND participant = ?3",
        rusqlite::params![chat, event_id, participant],
    )
    .unwrap_or(0)
        == 1
}

/// One participant's stored RSVP word (`None` = no row).
pub fn event_response_of(
    conn: &Connection,
    chat: &str,
    event_id: &str,
    participant: &str,
) -> Option<String> {
    let chat = super::chats::resolve_canonical(conn, chat);
    let participant = super::chats::resolve_canonical(conn, participant);
    conn.query_row(
        "SELECT response FROM event_responses \
         WHERE chat = ?1 AND event_id = ?2 AND participant = ?3",
        rusqlite::params![chat, event_id, participant],
        |r| r.get(0),
    )
    .optional()
    .unwrap_or(None)
}

/// `(options_hash, ballots)` per hash for one poll, sealed `""` included.
pub fn poll_vote_counts(conn: &Connection, chat: &str, poll_id: &str) -> Vec<(String, i64)> {
    match conn.prepare_cached(
        "SELECT options_hash, count(*) FROM poll_votes
         WHERE chat = ?1 AND poll_id = ?2 GROUP BY options_hash",
    ) {
        Ok(mut q) => q
            .query_map(rusqlite::params![chat, poll_id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map(|rows| rows.collect::<Result<Vec<_>, _>>().unwrap_or_default())
            .unwrap_or_default(),
        Err(e) => {
            log::warn!("poll_vote_counts failed: {e}");
            Vec::new()
        }
    }
}

/// Record one event RSVP; later responses from the same participant replace
/// earlier ones. Empty `response` means sealed (payload decrypts with the
/// creation secret). Returns `true` when the table learned something new.
pub fn record_event_response(
    conn: &Connection,
    chat: &str,
    event_id: &str,
    participant: &str,
    response: &str,
    ts: i64,
) -> bool {
    match try_record_event_response(conn, chat, event_id, participant, response, ts) {
        Ok(changed) => changed,
        Err(e) => {
            log::warn!("record_event_response failed: {e}");
            false
        }
    }
}

/// Checked form of [`record_event_response`] (review r0): storage
/// failures surface as `Err` instead of a duplicate-looking `false`.
pub fn try_record_event_response(
    conn: &Connection,
    chat: &str,
    event_id: &str,
    participant: &str,
    response: &str,
    ts: i64,
) -> Result<bool, rusqlite::Error> {
    let chat = super::chats::resolve_canonical(conn, chat);
    let participant = super::chats::resolve_canonical(conn, participant);
    let new = conn.execute(
        "INSERT INTO event_responses(chat, event_id, participant, response, ts)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(chat, event_id, participant) DO NOTHING",
        rusqlite::params![chat, event_id, participant, response, ts],
    )? == 1;
    if new {
        return Ok(true);
    }
    Ok(conn.execute(
        "UPDATE event_responses SET response = ?4, ts = ?5
         WHERE chat = ?1 AND event_id = ?2 AND participant = ?3
           AND response != ?4",
        rusqlite::params![chat, event_id, participant, response, ts],
    )? == 1)
}

/// Per-participant RSVP rows for one event (T46 remainder):
/// `(participant, response, ts)` oldest first — the guest list
/// reads the same `event_responses` table the counts aggregate.
pub fn event_guests(conn: &Connection, chat: &str, event_id: &str) -> Vec<(String, String, i64)> {
    let canon = super::chats::resolve_canonical(conn, chat);
    conn.prepare_cached(
        "SELECT participant, response, ts FROM event_responses
         WHERE chat = ?1 AND event_id = ?2 ORDER BY ts ASC",
    )
    .and_then(|mut q| {
        q.query_map(rusqlite::params![canon, event_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
    })
    .unwrap_or_default()
}

/// `(response, count)` per response string for one event.
pub fn event_response_counts(conn: &Connection, chat: &str, event_id: &str) -> Vec<(String, i64)> {
    match conn.prepare_cached(
        "SELECT response, count(*) FROM event_responses
         WHERE chat = ?1 AND event_id = ?2 GROUP BY response",
    ) {
        Ok(mut q) => q
            .query_map(rusqlite::params![chat, event_id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map(|rows| rows.collect::<Result<Vec<_>, _>>().unwrap_or_default())
            .unwrap_or_default(),
        Err(e) => {
            log::warn!("event_response_counts failed: {e}");
            Vec::new()
        }
    }
}

/// Open a view-once row exactly once: returns its `(body, media_id)` and
/// clears both so the row renders the "Opened" placeholder afterwards.
/// Returns `None` when the row is absent, is not view-once, or was already
/// opened (never yields the bytes twice).
pub fn consume_view_once(
    conn: &Connection,
    chat: &str,
    id: &str,
) -> Option<(String, Option<String>)> {
    let (view_once, body, media_id): (bool, String, Option<String>) = conn
        .query_row(
            "SELECT view_once, body, media_id FROM messages WHERE chat = ?1 AND id = ?2",
            rusqlite::params![chat, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok()?;
    if !view_once || (body.is_empty() && media_id.is_none()) {
        return None;
    }
    if let Err(e) = conn.execute(
        "UPDATE messages SET body = '', media_id = NULL WHERE chat = ?1 AND id = ?2",
        rusqlite::params![chat, id],
    ) {
        log::warn!("consume_view_once failed: {e}");
        return None;
    }
    Some((body, media_id))
}

/// Delete rows past their disappearing-timer deadline; returns the number
/// purged. Rows without `expires_at` are never touched.
pub fn sweep_expired(conn: &Connection, now: i64) -> usize {
    match conn.execute(
        "DELETE FROM messages WHERE expires_at IS NOT NULL AND expires_at <= ?1",
        [now],
    ) {
        Ok(n) => n,
        Err(e) => {
            log::warn!("sweep_expired failed: {e}");
            0
        }
    }
}

/// Set a chat's disappearing-message timer (`chats.ephemeral_secs`); `None`
/// (or `0`) disables it. Creates the chat row as a stub when missing.
pub fn set_ephemeral_secs(conn: &Connection, chat: &str, secs: Option<i64>) {
    let chat = super::chats::resolve_canonical(conn, chat);
    let secs = match secs {
        Some(s) if s > 0 => Some(s),
        _ => None,
    };
    if let Err(e) = conn.execute(
        "INSERT INTO chats(jid) VALUES (?1) ON CONFLICT(jid) DO NOTHING",
        [&chat],
    ) {
        log::warn!("set_ephemeral_secs stub failed: {e}");
        return;
    }
    if let Err(e) = conn.execute(
        "UPDATE chats SET ephemeral_secs = ?2 WHERE jid = ?1",
        rusqlite::params![chat, secs],
    ) {
        log::warn!("set_ephemeral_secs failed: {e}");
    }
}

/// Record one receipt state (`sent`/`delivered`/`read`/`played`) for a
/// participant (V7a, Task 5). States are independent rows keyed by
/// `(chat, msg_id, participant, kind)` and `ts` keeps the earliest
/// sighting (`MIN(ts)`): a replay can correct a timestamp backwards but
/// never erases an earlier state or inflates a later one. When the
/// message row does not exist yet the receipt is retained offline
/// instead (V7b, Task 6) and applied by the insert that creates it.
pub fn set_receipt(
    conn: &Connection,
    chat: &str,
    msg_id: &str,
    participant: &str,
    kind: &str,
    ts: i64,
) {
    let canon = super::chats::resolve_canonical(conn, chat);
    if !message_exists(conn, &canon, msg_id) {
        retain_offline_receipt(conn, &canon, msg_id, participant, kind, ts, now_secs());
        return;
    }
    if let Err(e) = conn.execute(
        "INSERT INTO receipts(chat, msg_id, participant, kind, ts)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(chat, msg_id, participant, kind) DO UPDATE SET
           ts = min(ts, excluded.ts)",
        (canon, msg_id, participant, kind, ts),
    ) {
        log::warn!("set_receipt failed: {e}");
    }
}

/// Every receipt row for one message as `(participant, kind, ts)`,
/// ordered by participant then kind (V7a read-back for bubbles/tests).
pub fn receipts_for(conn: &Connection, chat: &str, msg_id: &str) -> Vec<(String, String, i64)> {
    let canon = super::chats::resolve_canonical(conn, chat);
    conn.prepare_cached(
        "SELECT participant, kind, ts FROM receipts
         WHERE chat = ?1 AND msg_id = ?2 ORDER BY participant, kind",
    )
    .and_then(|mut q| {
        q.query_map((canon, msg_id), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
    })
    .unwrap_or_default()
}

/// Unreceipted inbound rows of `chat` at or before `up_to_ts`, oldest
/// first, as `(sender, id)` pairs — the read-receipt watermark query
/// (M-I9/F5b). A row counts as receipted once any `receipts` row exists
/// for `(chat, id)` (anti-join), so re-running `mark_read` only re-sends
/// what the phone has not acknowledged yet; F5a batches the sends.
/// Storage errors surface as `Err` (never a fake empty watermark).
pub fn unreceipted_inbound(
    conn: &Connection,
    chat: &str,
    up_to_ts: i64,
) -> Result<Vec<(String, String)>, rusqlite::Error> {
    let canon = super::chats::resolve_canonical(conn, chat);
    let mut stmt = conn.prepare_cached(
        "SELECT sender, id FROM messages
         WHERE chat = ?1 AND from_me = 0 AND ts <= ?2
           AND NOT EXISTS (
             SELECT 1 FROM receipts r
             WHERE r.chat = messages.chat AND r.msg_id = messages.id)
         ORDER BY ts, rowid",
    )?;
    let rows = stmt.query_map((canon, up_to_ts), |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    rows.collect()
}

/// One message row by `(chat, id)` (Task 19: the message-ops target
/// lookup). The chat canonicalises like `upsert_message`, so alias-side
/// ids resolve to the stored row. `None` when no row carries the id.
pub fn message_by_id(conn: &Connection, chat: &str, id: &str) -> Option<MessageRow> {
    let canon = super::chats::resolve_canonical(conn, chat);
    message_by_id_canon(conn, &canon, id)
}

/// [`message_by_id`] for an already-canonical chat (F2a item 4): the open
/// path resolves the window's chat once and reuses it for every row.
pub fn message_by_id_canon(conn: &Connection, chat_canon: &str, id: &str) -> Option<MessageRow> {
    #[cfg(test)]
    crate::store::test_count_query();
    let sql = format!("SELECT {MESSAGE_COLS} FROM messages WHERE chat = ?1 AND id = ?2 LIMIT 1");
    conn.prepare_cached(&sql)
        .and_then(|mut q| {
            q.query_map((chat_canon, id), row_to_message)?
                .collect::<Result<Vec<_>, _>>()
        })
        .ok()
        .and_then(|mut rows| rows.pop())
}

/// Quoted rows for one window in a single query (F2a item 4), keyed by
/// message id. Missing ids (deleted rows) are simply absent.
pub fn messages_for_ids(
    conn: &Connection,
    chat_canon: &str,
    ids: &[String],
) -> std::collections::HashMap<String, MessageRow> {
    use std::collections::HashMap;
    let mut out = HashMap::new();
    if ids.is_empty() {
        return out;
    }
    #[cfg(test)]
    crate::store::test_count_query();
    let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!("SELECT {MESSAGE_COLS} FROM messages WHERE chat = ?1 AND id IN ({marks})");
    let params: Vec<&dyn rusqlite::ToSql> = std::iter::once(&chat_canon as &dyn rusqlite::ToSql)
        .chain(ids.iter().map(|id| id as &dyn rusqlite::ToSql))
        .collect();
    if let Ok(mut q) = conn.prepare(&sql)
        && let Ok(rows) = q.query_map(params.as_slice(), row_to_message)
    {
        for row in rows.flatten() {
            out.insert(row.id.clone(), row);
        }
    }
    out
}

/// Apply an edit to its target row (Task 19): rewrites body/kind and stamps
/// `edited_ts` when `ts` is at least the current stamp, so same-ts
/// redelivery converges and older edits never regress a newer body. The
/// replacement is also recorded in `message_edits` history (best-effort).
/// Returns `true` when the target row exists (applied or already current).
pub fn apply_edit(
    conn: &Connection,
    chat: &str,
    target_id: &str,
    body: &str,
    kind: &str,
    ts: i64,
) -> bool {
    let canon = super::chats::resolve_canonical(conn, chat);
    if let Err(e) = conn.execute(
        "UPDATE messages SET body = ?3, kind = ?4, edited_ts = ?5
         WHERE chat = ?1 AND id = ?2 AND (edited_ts IS NULL OR edited_ts <= ?5)",
        rusqlite::params![canon, target_id, body, kind, ts],
    ) {
        log::warn!("apply_edit failed: {e}");
        return false;
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO message_edits(chat, id, ts, body) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![canon, target_id, ts, body],
    );
    message_by_id(conn, &canon, target_id).is_some()
}

/// Mark a message revoked (Task 19): `kind` becomes `revoked` so the
/// timeline renders the placeholder; the body stays for forensics.
/// Idempotent: re-delivery rewrites the same state. Returns target exists.
pub fn apply_revoke(conn: &Connection, chat: &str, target_id: &str) -> bool {
    let canon = super::chats::resolve_canonical(conn, chat);
    if let Err(e) = conn.execute(
        "UPDATE messages SET revoked = 1, kind = 'revoked' WHERE chat = ?1 AND id = ?2",
        rusqlite::params![canon, target_id],
    ) {
        log::warn!("apply_revoke failed: {e}");
        return false;
    }
    message_by_id(conn, &canon, target_id).is_some()
}

/// Record one reactor's emoji on a message (Task 19): upsert keyed on
/// `(chat, msg_id, reactor)` so re-reacting replaces their emoji, and an
/// empty emoji removes it (WA Web's empty-text reaction == sender-revoke).
/// Always converges (the reactions table holds no foreign keys).
pub fn set_reaction(
    conn: &Connection,
    chat: &str,
    msg_id: &str,
    reactor: &str,
    emoji: &str,
    ts: i64,
) {
    let canon = super::chats::resolve_canonical(conn, chat);
    let reactor_canon = super::chats::resolve_canonical(conn, reactor);
    let out = if emoji.trim().is_empty() {
        conn.execute(
            "DELETE FROM reactions WHERE chat = ?1 AND msg_id = ?2 AND reactor = ?3",
            rusqlite::params![canon, msg_id, reactor_canon],
        )
        .map(|_| ())
    } else {
        conn.execute(
            "INSERT INTO reactions(chat, msg_id, reactor, emoji, ts)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(chat, msg_id, reactor) DO UPDATE SET emoji = excluded.emoji, ts = excluded.ts",
            rusqlite::params![canon, msg_id, reactor_canon, emoji, ts],
        )
        .map(|_| ())
    };
    if let Err(e) = out {
        log::warn!("set_reaction failed: {e}");
    }
}

/// Aggregated reactions for one message (Task 19): `(emoji, count)` by
/// count desc, then first-seen — the bubble pill shows the top emojis.
pub fn reactions_for(conn: &Connection, chat: &str, msg_id: &str) -> Vec<(String, i64)> {
    let canon = super::chats::resolve_canonical(conn, chat);
    reactions_for_canon(conn, &canon, msg_id)
}

/// [`reactions_for`] for an already-canonical chat (F2a item 4).
pub fn reactions_for_canon(
    conn: &Connection,
    chat_canon: &str,
    msg_id: &str,
) -> Vec<(String, i64)> {
    #[cfg(test)]
    crate::store::test_count_query();
    conn.prepare_cached(
        "SELECT emoji, count(*), min(ts) FROM reactions
         WHERE chat = ?1 AND msg_id = ?2 GROUP BY emoji
         ORDER BY count(*) DESC, min(ts) ASC",
    )
    .and_then(|mut q| {
        q.query_map(rusqlite::params![chat_canon, msg_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()
    })
    .unwrap_or_default()
}

/// Per-reactor reaction detail for one message (T46 remainder):
/// `(reactor, emoji, ts)` oldest first — the store keeps one row per
/// reactor, so the "who reacted" sheet needs no new schema.
pub fn reactions_detail(conn: &Connection, chat: &str, msg_id: &str) -> Vec<(String, String, i64)> {
    let canon = super::chats::resolve_canonical(conn, chat);
    conn.prepare_cached(
        "SELECT reactor, emoji, ts FROM reactions
         WHERE chat = ?1 AND msg_id = ?2 ORDER BY ts ASC",
    )
    .and_then(|mut q| {
        q.query_map(rusqlite::params![canon, msg_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
    })
    .unwrap_or_default()
}

/// Aggregated reactions for a whole window in one query (F2a item 4):
/// `msg_id -> [(emoji, count)]`, each list in pill order (count desc,
/// then first-seen).
pub fn reactions_for_many(
    conn: &Connection,
    chat_canon: &str,
    msg_ids: &[String],
) -> std::collections::HashMap<String, Vec<(String, i64)>> {
    use std::collections::HashMap;
    let mut out: HashMap<String, Vec<(String, i64)>> = HashMap::new();
    if msg_ids.is_empty() {
        return out;
    }
    #[cfg(test)]
    crate::store::test_count_query();
    let marks = msg_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT msg_id, emoji, count(*), min(ts) FROM reactions
         WHERE chat = ?1 AND msg_id IN ({marks})
         GROUP BY msg_id, emoji ORDER BY msg_id, count(*) DESC, min(ts) ASC"
    );
    let params: Vec<&dyn rusqlite::ToSql> = std::iter::once(&chat_canon as &dyn rusqlite::ToSql)
        .chain(msg_ids.iter().map(|id| id as &dyn rusqlite::ToSql))
        .collect();
    if let Ok(mut q) = conn.prepare(&sql)
        && let Ok(rows) = q.query_map(params.as_slice(), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
    {
        for (msg_id, emoji, count) in rows.flatten() {
            out.entry(msg_id).or_default().push((emoji, count));
        }
    }
    out
}

/// Pin age cap (V9, Task 9ii): pins older than 30 days expire.
pub const PIN_MAX_AGE_SECS: i64 = 30 * 24 * 60 * 60;

/// Pin (`pinned_ts = now_ts`) or unpin (`pinned_ts = 0`) one message row
/// (V9, Task 9ii; WN `pinned_messages`). Idempotent; returns target exists.
pub fn set_message_pinned(
    conn: &Connection,
    chat: &str,
    msg_id: &str,
    pinned: bool,
    now_ts: i64,
) -> bool {
    let canon = super::chats::resolve_canonical(conn, chat);
    let ts = if pinned { now_ts } else { 0 };
    match conn.execute(
        "UPDATE messages SET pinned_ts = ?3 WHERE chat = ?1 AND id = ?2",
        rusqlite::params![canon, msg_id, ts],
    ) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("set_message_pinned failed: {e}");
            false
        }
    }
}

/// Pinned messages across every chat, newest pin first, capped at
/// `limit` (V9, Task 9ii): pins at or past the 30-day cap at `now_ts`
/// are expired and never list.
pub fn pinned_messages(conn: &Connection, limit: i64, now_ts: i64) -> Vec<MessageRow> {
    let cutoff = now_ts - PIN_MAX_AGE_SECS;
    let sql = format!(
        "SELECT {MESSAGE_COLS} FROM messages
         WHERE pinned_ts > 0 AND pinned_ts >= ?2
         ORDER BY pinned_ts DESC, ts DESC LIMIT ?1"
    );
    conn.prepare_cached(&sql)
        .and_then(|mut q| {
            q.query_map(rusqlite::params![limit, cutoff], row_to_message)?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

/// Star or unstar one message row (Task 19). Idempotent; returns target exists.
pub fn set_starred(conn: &Connection, chat: &str, msg_id: &str, starred: bool) -> bool {
    let canon = super::chats::resolve_canonical(conn, chat);
    if let Err(e) = conn.execute(
        "UPDATE messages SET starred = ?3 WHERE chat = ?1 AND id = ?2",
        rusqlite::params![canon, msg_id, starred],
    ) {
        log::warn!("set_starred failed: {e}");
        return false;
    }
    message_by_id(conn, &canon, msg_id).is_some()
}

/// All starred messages, newest first, capped at `limit` (Task 19 Starred page).
pub fn starred_messages(conn: &Connection, limit: i64) -> Vec<MessageRow> {
    let sql = format!(
        "SELECT {MESSAGE_COLS} FROM messages WHERE starred = 1
         ORDER BY ts DESC, rowid DESC LIMIT ?1"
    );
    conn.prepare_cached(&sql)
        .and_then(|mut q| {
            q.query_map([limit], row_to_message)?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

/// Delete one message row locally (Task 19 delete-for-me): the FTS delete
/// trigger cleans the index. Returns `true` when a row was removed.
pub fn delete_message_local(conn: &Connection, chat: &str, msg_id: &str) -> bool {
    let canon = super::chats::resolve_canonical(conn, chat);
    match conn.execute(
        "DELETE FROM messages WHERE chat = ?1 AND id = ?2",
        rusqlite::params![canon, msg_id],
    ) {
        Ok(n) => n > 0,
        Err(e) => {
            log::warn!("delete_message_local failed: {e}");
            false
        }
    }
}

/// Turn free text into an FTS5 query (V8, Task 8; WN `build_match_query`):
/// each whitespace token carrying a term becomes a quoted prefix term
/// (`"tok"*`), AND-combined. FTS5 operator syntax (`AND`/`OR`/`NOT`,
/// quotes, parens, `-`) is neutralised by the quoting, so user input can
/// never produce a MATCH syntax error. `None` when no token is a term.
pub fn build_match_query(input: &str) -> Option<String> {
    let mut query = String::with_capacity(input.len() + 8);
    for token in input.split_whitespace() {
        if !token.chars().any(char::is_alphanumeric) {
            continue;
        }
        if !query.is_empty() {
            query.push(' ');
        }
        query.push('"');
        for ch in token.chars() {
            if ch == '"' {
                query.push('"');
            }
            query.push(ch);
        }
        query.push_str("\"*");
    }
    (!query.is_empty()).then_some(query)
}

/// Shortest token that still earns relevance ranking (WN
/// `MIN_RANKED_TERM_LEN`): below it, order by arrival instead of rank.
const MIN_RANKED_TERM_LEN: usize = 3;

/// Full-text search over message bodies (FTS5), capped at 50 (V8,
/// Task 8). The query is sanitised by [`build_match_query`] — never
/// passed to `MATCH` verbatim. Terms shorter than
/// [`MIN_RANKED_TERM_LEN`] order by arrival (newest first) instead of
/// rank; term-less input falls back to the newest messages.
pub fn search_messages(conn: &Connection, query: &str) -> Vec<MessageRow> {
    let Some(match_query) = build_match_query(query) else {
        let sql = format!(
            "SELECT {MESSAGE_COLS} FROM messages
             ORDER BY arrival_id DESC LIMIT 50"
        );
        return conn
            .prepare_cached(&sql)
            .and_then(|mut q| {
                q.query_map([], row_to_message)?
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_default();
    };
    let ranked = query
        .split_whitespace()
        .filter(|token| token.chars().any(char::is_alphanumeric))
        .all(|token| token.chars().count() >= MIN_RANKED_TERM_LEN);
    let order = if ranked {
        "rank, m.arrival_id DESC"
    } else {
        "m.arrival_id DESC"
    };
    let sql = format!(
        "SELECT {MESSAGE_COLS_M} FROM messages_fts
         JOIN messages m ON m.arrival_id = messages_fts.rowid
         WHERE messages_fts MATCH ?1 ORDER BY {order} LIMIT 50"
    );
    match conn.prepare_cached(&sql).and_then(|mut q| {
        q.query_map([match_query.as_str()], row_to_message)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("search_messages failed: {e}");
            Vec::new()
        }
    }
}

/// T56/W17: one global-search hit (WN `search_messages` shape).
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub chat: String,
    pub id: String,
    pub snippet: String,
    pub sender: String,
    pub ts: i64,
}

/// T56: global gallery filter over message `kind` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFilter {
    All,
    Image,
    Video,
    Audio,
    Document,
    Sticker,
}

impl MediaFilter {
    pub fn parse(s: &str) -> Self {
        match s {
            "image" => Self::Image,
            "video" => Self::Video,
            "audio" => Self::Audio,
            "document" | "doc" => Self::Document,
            "sticker" => Self::Sticker,
            _ => Self::All,
        }
    }
    fn kind_predicate(self) -> &'static str {
        match self {
            Self::All => "1 = 1",
            Self::Image => "m.kind IN ('image')",
            Self::Video => "m.kind IN ('video','ptv','gif')",
            Self::Audio => "m.kind IN ('audio','ptt','voice')",
            Self::Document => "m.kind IN ('document','file','doc')",
            Self::Sticker => "m.kind IN ('sticker')",
        }
    }
}

fn snippet_for(body: &str, query: &str) -> String {
    let lower = body.to_lowercase();
    let pos = query
        .split_whitespace()
        .find_map(|t| lower.find(&t.to_lowercase()));
    let Some(pos) = pos else {
        return body.chars().take(160).collect();
    };
    let start = body[..pos].chars().count().saturating_sub(40);
    let text: String = body.chars().skip(start).take(160).collect();
    if start > 0 {
        format!("…{text}")
    } else {
        text
    }
}

/// T56: global FTS hits; locked chats never leak (no name/preview).
pub fn search_hits(
    conn: &Connection,
    query: &str,
    chat: Option<&str>,
    has_media: bool,
    limit: i64,
) -> Vec<SearchHit> {
    let limit = limit.clamp(1, 200);
    let mut rows = search_messages(conn, query);
    if let Some(chat) = chat.filter(|c| !c.is_empty()) {
        let canon = crate::store::chats::resolve_canonical(conn, chat);
        rows.retain(|r| r.chat == canon || r.chat == chat);
    }
    if has_media {
        rows.retain(|r| r.media_id.is_some());
    }
    // Locked exclusion: drop rows whose chat is locked.
    let is_locked = |jid: &str| -> bool {
        conn.query_row("SELECT locked FROM chats WHERE jid = ?1", [jid], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0)
            != 0
    };
    rows.retain(|r| !is_locked(&r.chat));
    rows.truncate(limit as usize);
    rows.into_iter()
        .map(|r| SearchHit {
            snippet: snippet_for(&r.body, query),
            sender: crate::store::names::resolve_sender_name(conn, &r.sender),
            chat: r.chat,
            id: r.id,
            ts: r.ts,
        })
        .collect()
}

/// T56: global media gallery rows (newest first, view-once excluded,
/// locked chats excluded).
pub fn global_media_messages(
    conn: &Connection,
    filter: MediaFilter,
    limit: i64,
) -> Vec<MessageRow> {
    let pred = filter.kind_predicate();
    let sql = format!(
        "SELECT {MESSAGE_COLS_M} FROM messages m JOIN chats c ON c.jid = m.chat
         WHERE m.media_id IS NOT NULL AND m.view_once = 0 AND COALESCE(c.locked,0) = 0 AND {pred}
         ORDER BY m.ts DESC, m.rowid DESC LIMIT ?1"
    );
    // MESSAGE_COLS_M is alias-prefixed for the FTS join x; for the global
    // query the alias is m. — verify column list matches.
    match conn.prepare_cached(&sql).and_then(|mut q| {
        q.query_map([limit.clamp(1, 500)], row_to_message)?
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("global_media_messages failed: {e}");
            Vec::new()
        }
    }
}

/// T56: extract http(s) links from a body (trailing punctuation trimmed).
pub fn extract_links(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in body.split_whitespace() {
        if let Some(start) = token.find("http://").or_else(|| token.find("https://")) {
            let link = token[start..]
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\''])
                .to_string();
            if link.len() > "https://".len() && !out.contains(&link) {
                out.push(link);
            }
        }
    }
    out
}

/// One stable arrival-order page: rows with `arrival_id > after_id`,
/// oldest arrival first (V8, Task 8). `arrival_id` is persisted at
/// insert, so pages stay stable across `VACUUM` (which rewrites
/// rowids) — unlike `rowid`-keyed pagination.
pub fn messages_after_arrival(
    conn: &Connection,
    after_id: i64,
    limit: i64,
) -> Vec<(i64, MessageRow)> {
    let sql = format!(
        "SELECT arrival_id, {MESSAGE_COLS} FROM messages
         WHERE arrival_id > ?1 ORDER BY arrival_id ASC LIMIT ?2"
    );
    conn.prepare_cached(&sql)
        .and_then(|mut q| {
            q.query_map(rusqlite::params![after_id, limit], |r| {
                Ok((r.get::<_, i64>(0)?, row_to_message_at(r, 1)?))
            })?
            .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

/// [`row_to_message`] with a column offset (arrival page selects
/// `arrival_id` first).
fn row_to_message_at(r: &rusqlite::Row<'_>, off: usize) -> Result<MessageRow, rusqlite::Error> {
    Ok(MessageRow {
        chat: r.get(off)?,
        id: r.get(off + 1)?,
        sender: r.get(off + 2)?,
        from_me: r.get(off + 3)?,
        ts: r.get(off + 4)?,
        server_ts: r.get(off + 5)?,
        kind: r.get(off + 6)?,
        body: r.get(off + 7)?,
        content_blob: r.get(off + 8)?,
        quoted_chat: r.get(off + 9)?,
        quoted_id: r.get(off + 10)?,
        edited_ts: r.get(off + 11)?,
        revoked: r.get(off + 12)?,
        status: r.get(off + 13)?,
        starred: r.get(off + 14)?,
        view_once: r.get(off + 15)?,
        expires_at: r.get(off + 16)?,
        media_id: r.get(off + 17)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn msg(id: &str) -> MessageRow {
        MessageRow {
            chat: "chat1@s.whatsapp.net".to_string(),
            id: id.to_string(),
            sender: "other@s.whatsapp.net".to_string(),
            ts: 1,
            ..Default::default()
        }
    }

    fn chat_meta(conn: &Connection, jid: &str) -> (i64, i64, String) {
        conn.query_row(
            "SELECT last_ts, unread, name FROM chats WHERE jid = ?1",
            [jid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    #[test]
    fn upsert_message_advances_last_ts_and_unread() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Inbound message: last_ts set, unread grows.
        let mut m1 = msg("m1");
        m1.ts = 100;
        assert!(upsert_message(&conn, &m1));
        assert_eq!(
            chat_meta(&conn, "chat1@s.whatsapp.net"),
            (100, 1, String::new())
        );
        // Own message: last_ts advances, unread does not.
        let mut m2 = msg("m2");
        m2.ts = 200;
        m2.from_me = true;
        assert!(upsert_message(&conn, &m2));
        assert_eq!(
            chat_meta(&conn, "chat1@s.whatsapp.net"),
            (200, 1, String::new())
        );
        // Redelivered duplicate: nothing moves (idempotent intake).
        assert!(!upsert_message(&conn, &m1));
        assert_eq!(
            chat_meta(&conn, "chat1@s.whatsapp.net"),
            (200, 1, String::new())
        );
        // Older message: unread still grows, last_ts stays at the max.
        let mut m3 = msg("m3");
        m3.ts = 50;
        assert!(upsert_message(&conn, &m3));
        assert_eq!(
            chat_meta(&conn, "chat1@s.whatsapp.net"),
            (200, 2, String::new())
        );
    }

    #[test]
    fn ensure_chat_name_fills_empty_dm_only() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(&conn, &msg("m1")));
        // Empty DM name takes the sender's push name…
        super::ensure_chat_name(&conn, "chat1@s.whatsapp.net", "Ann");
        assert_eq!(chat_meta(&conn, "chat1@s.whatsapp.net").2, "Ann");
        // …but an existing name is never overwritten.
        super::ensure_chat_name(&conn, "chat1@s.whatsapp.net", "Annie");
        assert_eq!(chat_meta(&conn, "chat1@s.whatsapp.net").2, "Ann");
        // Group rows never take a member's push name.
        let mut g = msg("g1");
        g.chat = "group@g.us".to_string();
        g.sender = "member@s.whatsapp.net".to_string();
        assert!(upsert_message(&conn, &g));
        super::ensure_chat_name(&conn, "group@g.us", "Bob");
        assert_eq!(chat_meta(&conn, "group@g.us").2, "");
        // Blank names change nothing and create no chat row.
        super::ensure_chat_name(&conn, "nobody@s.whatsapp.net", "   ");
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM chats WHERE jid = 'nobody@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn upsert_message_twice_inserts_once() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(&conn, &msg("m1")));
        assert!(!upsert_message(&conn, &msg("m1")));
        let n: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn page_messages_windows() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for ts in 1..=30 {
            let mut m = msg("m");
            m.id = format!("m{ts}");
            m.ts = ts;
            assert!(upsert_message(&conn, &m));
        }
        let first = page_messages(&conn, "chat1@s.whatsapp.net", i64::MAX, 20);
        assert_eq!(first.len(), 20);
        assert_eq!(first[0].ts, 30);
        assert_eq!(first[19].ts, 11);
        let second = page_messages(&conn, "chat1@s.whatsapp.net", 11, 20);
        assert_eq!(second.len(), 10);
        assert_eq!(second[0].ts, 10);
        assert_eq!(second[9].ts, 1);
        let ids: std::collections::HashSet<&str> =
            first.iter().chain(&second).map(|m| m.id.as_str()).collect();
        assert_eq!(ids.len(), 30);
    }

    #[test]
    fn fts_finds_body() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for (id, body) in [
            ("m1", "see you at noon"),
            ("m2", "pineapple pizza debate"),
            ("m3", "noon meeting moved"),
        ] {
            let mut m = msg(id);
            m.body = body.to_string();
            m.ts = 1;
            assert!(upsert_message(&conn, &m));
        }
        let mut got = search_messages(&conn, "noon");
        got.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(
            got.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
            ["m1", "m3"]
        );
        assert!(
            search_messages(&conn, "pineapple")
                .iter()
                .any(|m| m.id == "m2")
        );
        assert!(search_messages(&conn, "zebra").is_empty());
    }

    #[test]
    fn t56_search_hits_media_filter_links_and_locked() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut m1 = msg("m1");
        m1.body = "meet at noon https://example.com/x".into();
        m1.ts = 10;
        assert!(upsert_message(&conn, &m1));
        let mut m2 = msg("m2");
        m2.body = "noon photo".into();
        m2.kind = "image".into();
        m2.media_id = Some("media2".into());
        m2.ts = 20;
        assert!(upsert_message(&conn, &m2));
        let mut m3 = msg("m3");
        m3.body = "report.pdf".into();
        m3.kind = "document".into();
        m3.media_id = Some("media3".into());
        m3.ts = 30;
        assert!(upsert_message(&conn, &m3));
        let hits = search_hits(&conn, "noon", None, false, 50);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|h| h.snippet.contains("noon")));
        assert!(
            hits.iter()
                .all(|h| !h.sender.is_empty() || h.chat.contains("chat1"))
        );
        let media_only = search_hits(&conn, "noon", None, true, 50);
        assert_eq!(media_only.len(), 1);
        assert_eq!(media_only[0].id, "m2");
        let scoped = search_hits(&conn, "noon", Some("chat1@s.whatsapp.net"), false, 50);
        assert_eq!(scoped.len(), 2);
        let docs = global_media_messages(&conn, MediaFilter::Document, 50);
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].id, "m3");
        let all_media = global_media_messages(&conn, MediaFilter::All, 50);
        assert_eq!(all_media.len(), 2);
        assert_eq!(
            extract_links("see https://a.b/c and http://x.y/z."),
            ["https://a.b/c", "http://x.y/z"]
        );
        // Locked chat never leaks into global hits.
        conn.execute(
            "UPDATE chats SET locked = 1 WHERE jid = 'chat1@s.whatsapp.net'",
            [],
        )
        .unwrap();
        assert!(search_hits(&conn, "noon", None, false, 50).is_empty());
        assert!(global_media_messages(&conn, MediaFilter::All, 50).is_empty());
    }

    #[test]
    fn receipts_are_per_type_with_min_ts() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(&conn, &msg("m1")));
        set_receipt(&conn, "chat1@s.whatsapp.net", "m1", "peer", "delivered", 10);
        set_receipt(&conn, "chat1@s.whatsapp.net", "m1", "peer", "read", 20);
        let got = receipts_for(&conn, "chat1@s.whatsapp.net", "m1");
        assert_eq!(
            got,
            vec![
                ("peer".to_string(), "delivered".to_string(), 10),
                ("peer".to_string(), "read".to_string(), 20),
            ]
        );
        // Replay with an earlier ts corrects in place (MIN), no duplicate.
        set_receipt(&conn, "chat1@s.whatsapp.net", "m1", "peer", "delivered", 5);
        set_receipt(&conn, "chat1@s.whatsapp.net", "m1", "peer", "read", 25);
        let got = receipts_for(&conn, "chat1@s.whatsapp.net", "m1");
        assert_eq!(
            got,
            vec![
                ("peer".to_string(), "delivered".to_string(), 5),
                ("peer".to_string(), "read".to_string(), 20),
            ]
        );
    }

    #[test]
    fn sender_stored_canonical() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // First sighting over LID fixes the canonical form; a later PN
        // sender naming the same person is stored canonicalised.
        let mut first = msg("m1");
        first.sender = "5511999999999@lid".to_string();
        assert!(upsert_message(&conn, &first));
        let mut second = msg("m2");
        second.sender = "5511999999999@s.whatsapp.net".to_string();
        assert!(upsert_message(&conn, &second));
        let mut senders: Vec<String> = conn
            .prepare("SELECT DISTINCT sender FROM messages")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        senders.sort();
        assert_eq!(senders, ["5511999999999@lid"]);
    }

    // Task 19: message ops — edits, revokes, reactions, stars, delete-for-me.
    fn seed_text(conn: &Connection, id: &str, body: &str, ts: i64) {
        let mut m = msg(id);
        m.body = body.to_string();
        m.kind = "text".to_string();
        m.ts = ts;
        m.server_ts = ts;
        assert!(upsert_message(conn, &m));
    }

    #[test]
    fn apply_edit_rewrites_body_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_text(&conn, "m1", "v1", 100);
        assert!(apply_edit(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "v2",
            "text",
            200
        ));
        let row = message_by_id(&conn, "chat1@s.whatsapp.net", "m1").unwrap();
        assert_eq!(row.body, "v2");
        assert_eq!(row.edited_ts, Some(200));
        // Redelivery converges (same ts rewrites, never duplicates history).
        assert!(apply_edit(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "v2",
            "text",
            200
        ));
        // Older edits never regress a newer body.
        assert!(apply_edit(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "v1",
            "text",
            100
        ));
        let row = message_by_id(&conn, "chat1@s.whatsapp.net", "m1").unwrap();
        assert_eq!(row.body, "v2");
        assert_eq!(row.edited_ts, Some(200));
        // Missing target: nothing to converge.
        assert!(!apply_edit(
            &conn,
            "chat1@s.whatsapp.net",
            "nope",
            "v2",
            "text",
            200
        ));
    }

    #[test]
    fn apply_revoke_marks_row_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_text(&conn, "m1", "hello", 100);
        assert!(apply_revoke(&conn, "chat1@s.whatsapp.net", "m1"));
        let row = message_by_id(&conn, "chat1@s.whatsapp.net", "m1").unwrap();
        assert!(row.revoked);
        assert_eq!(row.kind, "revoked");
        assert!(apply_revoke(&conn, "chat1@s.whatsapp.net", "m1"));
        assert!(!apply_revoke(&conn, "chat1@s.whatsapp.net", "nope"));
    }

    #[test]
    fn reactions_upsert_remove_and_aggregate() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_text(&conn, "m1", "hello", 100);
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "a@s.whatsapp.net",
            "👍",
            110,
        );
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "b@s.whatsapp.net",
            "👍",
            111,
        );
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "c@s.whatsapp.net",
            "❤️",
            112,
        );
        // Same reactor re-reacting replaces their emoji, never duplicates.
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "a@s.whatsapp.net",
            "❤️",
            113,
        );
        let agg = reactions_for(&conn, "chat1@s.whatsapp.net", "m1");
        assert_eq!(agg, vec![("❤️".to_string(), 2), ("👍".to_string(), 1)]);
        // Empty emoji removes that reactor's reaction.
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "b@s.whatsapp.net",
            "",
            114,
        );
        let agg = reactions_for(&conn, "chat1@s.whatsapp.net", "m1");
        assert_eq!(agg, vec![("❤️".to_string(), 2)]);
    }

    #[test]
    fn reactions_detail_and_event_guests_list_rows() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_text(&conn, "m1", "hello", 100);
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "b@s.whatsapp.net",
            "❤️",
            112,
        );
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "a@s.whatsapp.net",
            "👍",
            110,
        );
        let detail = reactions_detail(&conn, "chat1@s.whatsapp.net", "m1");
        assert_eq!(
            detail,
            vec![
                ("a@s.whatsapp.net".to_string(), "👍".to_string(), 110),
                ("b@s.whatsapp.net".to_string(), "❤️".to_string(), 112),
            ]
        );
        assert!(reactions_detail(&conn, "chat1@s.whatsapp.net", "nope").is_empty());
        assert!(record_event_response(
            &conn,
            "chat1@s.whatsapp.net",
            "ev1",
            "a@s.whatsapp.net",
            "going",
            10
        ));
        assert!(record_event_response(
            &conn,
            "chat1@s.whatsapp.net",
            "ev1",
            "b@s.whatsapp.net",
            "declined",
            11
        ));
        let guests = event_guests(&conn, "chat1@s.whatsapp.net", "ev1");
        assert_eq!(
            guests,
            vec![
                ("a@s.whatsapp.net".to_string(), "going".to_string(), 10),
                ("b@s.whatsapp.net".to_string(), "declined".to_string(), 11),
            ]
        );
        assert!(event_guests(&conn, "chat1@s.whatsapp.net", "nope").is_empty());
    }

    #[test]
    fn media_messages_excludes_view_once_and_text() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_text(&conn, "m1", "hello", 100);
        let mut img = msg("img1");
        img.kind = "image".to_string();
        img.media_id = Some("media-1".to_string());
        img.ts = 200;
        assert!(try_upsert_message(&conn, &img).unwrap());
        let mut vo = msg("vo1");
        vo.kind = "image".to_string();
        vo.media_id = Some("media-vo".to_string());
        vo.view_once = true;
        vo.ts = 300;
        assert!(try_upsert_message(&conn, &vo).unwrap());
        let rows = media_messages(&conn, "chat1@s.whatsapp.net", 50);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "img1");
    }

    #[test]
    fn starred_flag_and_starred_query() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_text(&conn, "m1", "keep", 100);
        seed_text(&conn, "m2", "skip", 200);
        assert!(starred_messages(&conn, 50).is_empty());
        assert!(set_starred(&conn, "chat1@s.whatsapp.net", "m1", true));
        assert!(!set_starred(&conn, "chat1@s.whatsapp.net", "nope", true));
        let starred = starred_messages(&conn, 50);
        assert_eq!(starred.len(), 1);
        assert_eq!(starred[0].id, "m1");
        assert!(starred[0].starred);
        assert!(set_starred(&conn, "chat1@s.whatsapp.net", "m1", false));
        assert!(starred_messages(&conn, 50).is_empty());
    }

    #[test]
    fn delete_message_local_removes_row() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_text(&conn, "m1", "bye", 100);
        assert!(delete_message_local(&conn, "chat1@s.whatsapp.net", "m1"));
        assert!(message_by_id(&conn, "chat1@s.whatsapp.net", "m1").is_none());
        assert!(!delete_message_local(&conn, "chat1@s.whatsapp.net", "m1"));
    }

    #[test]
    fn messages_table_exists() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'messages'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    // -- Task 20: rich writers ------------------------------------------

    fn vote_msg(poll_id: &str, voter: &str, id: &str) -> MessageRow {
        MessageRow {
            chat: "chat1@s.whatsapp.net".to_string(),
            id: id.to_string(),
            sender: voter.to_string(),
            ts: 100,
            kind: "poll_vote".to_string(),
            body: poll_id.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn poll_vote_last_wins_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(record_poll_vote(&conn, "c", "p1", "a", "h1", 10));
        assert!(record_poll_vote(&conn, "c", "p1", "b", "h2", 11));
        // Redelivery of the same ballot learns nothing.
        assert!(!record_poll_vote(&conn, "c", "p1", "a", "h1", 12));
        // A changed ballot replaces the earlier one…
        assert!(record_poll_vote(&conn, "c", "p1", "a", "h2", 13));
        let mut counts = poll_vote_counts(&conn, "c", "p1");
        counts.sort();
        assert_eq!(counts, vec![("h2".to_string(), 2)]);
        // …and sealed ballots (empty hash) count toward the total only.
        assert!(record_poll_vote(&conn, "c", "p1", "c", "", 14));
        let total: i64 = poll_vote_counts(&conn, "c", "p1")
            .iter()
            .map(|(_, n)| n)
            .sum();
        assert_eq!(total, 3);
    }

    #[test]
    fn event_response_last_wins() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(record_event_response(&conn, "c", "e1", "a", "going", 10));
        assert!(!record_event_response(&conn, "c", "e1", "a", "going", 11));
        assert!(record_event_response(&conn, "c", "e1", "a", "maybe", 12));
        let counts = event_response_counts(&conn, "c", "e1");
        assert_eq!(counts, vec![("maybe".to_string(), 1)]);
    }

    #[test]
    fn signal_rows_fold_without_timeline_rows() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(
            &conn,
            &vote_msg("p1", "v@s.whatsapp.net", "v1")
        ));
        // No timeline row kept…
        let n: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        // …but the ballot landed and inbound activity bumped unread.
        assert_eq!(
            poll_vote_counts(&conn, "chat1@s.whatsapp.net", "p1").len(),
            1
        );
        let unread: i64 = conn
            .query_row(
                "SELECT unread FROM chats WHERE jid = 'chat1@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 1);
        // Duplicate signal delivery learns nothing and bumps nothing.
        assert!(!upsert_message(
            &conn,
            &vote_msg("p1", "v@s.whatsapp.net", "v2")
        ));
        let unread: i64 = conn
            .query_row(
                "SELECT unread FROM chats WHERE jid = 'chat1@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 1);
    }

    #[test]
    fn view_once_opens_exactly_once() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut m = msg("m1");
        m.view_once = true;
        m.body = "secret".to_string();
        m.media_id = Some("deadbeef".to_string());
        assert!(upsert_message(&conn, &m));
        // First open yields the bytes and clears the row…
        assert_eq!(
            consume_view_once(&conn, "chat1@s.whatsapp.net", "m1"),
            Some(("secret".to_string(), Some("deadbeef".to_string())))
        );
        let (body, media): (String, Option<String>) = conn
            .query_row(
                "SELECT body, media_id FROM messages WHERE chat = 'chat1@s.whatsapp.net' AND id = 'm1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((body.as_str(), media), ("", None));
        // …second open yields nothing (purge semantics).
        assert_eq!(consume_view_once(&conn, "chat1@s.whatsapp.net", "m1"), None);
        // Plain rows are never consumable.
        assert!(upsert_message(&conn, &msg("m2")));
        assert_eq!(consume_view_once(&conn, "chat1@s.whatsapp.net", "m2"), None);
        // Unknown rows are never consumable.
        assert_eq!(
            consume_view_once(&conn, "chat1@s.whatsapp.net", "nope"),
            None
        );
    }

    #[test]
    fn upsert_stubs_missing_media_index_row() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // A media row landing before its index entry used to fail the FK
        // and — on the hook path — roll back the whole intake batch.
        let mut m = msg("img1");
        m.kind = "image".to_string();
        m.media_id = Some("fresh-sha".to_string());
        assert!(upsert_message(&conn, &m));
        let state: String = conn
            .query_row("SELECT state FROM media WHERE id = 'fresh-sha'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(state, "pending");
    }

    #[test]
    fn expiry_sweep_purges_only_past_deadlines() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut past = msg("past");
        past.expires_at = Some(100);
        let mut future = msg("future");
        future.expires_at = Some(300);
        let mut plain = msg("plain");
        plain.ts = 50;
        assert!(upsert_message(&conn, &past));
        assert!(upsert_message(&conn, &future));
        assert!(upsert_message(&conn, &plain));
        assert_eq!(sweep_expired(&conn, 200), 1);
        let mut ids: Vec<String> = conn
            .prepare("SELECT id FROM messages")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        ids.sort();
        assert_eq!(ids, vec!["future".to_string(), "plain".to_string()]);
        assert_eq!(sweep_expired(&conn, 200), 0);
    }

    /// F2a item 4: the window batches resolve quotes, reactions and canon
    /// lookups in one query each; the single-row helpers agree with them.
    #[test]
    fn batch_lookups_agree_with_single_row_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for id in ["m1", "m2", "m3"] {
            assert!(upsert_message(&conn, &msg(id)));
        }
        // Canon threading: the `_canon` variants see the same rows without
        // re-resolving.
        let canon = crate::store::chats::resolve_canonical(&conn, "chat1@s.whatsapp.net");
        assert_eq!(
            message_by_id_canon(&conn, &canon, "m1").map(|r| r.id),
            Some("m1".to_string())
        );
        assert_eq!(
            messages_for_ids(&conn, &canon, &["m1".into(), "m9".into()])
                .keys()
                .collect::<Vec<_>>(),
            [&"m1".to_string()]
        );
        assert!(messages_for_ids(&conn, &canon, &[]).is_empty());
        // Reactions: one batched query for the window, same pills per row.
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "a@s.whatsapp.net",
            "👍",
            2,
        );
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            "b@s.whatsapp.net",
            "👍",
            3,
        );
        set_reaction(
            &conn,
            "chat1@s.whatsapp.net",
            "m2",
            "a@s.whatsapp.net",
            "❤️",
            4,
        );
        assert_eq!(
            reactions_for_canon(&conn, &canon, "m1"),
            [("👍".to_string(), 2)]
        );
        let many = reactions_for_many(&conn, &canon, &["m1".into(), "m2".into(), "m3".into()]);
        assert_eq!(many.get("m1"), Some(&vec![("👍".to_string(), 2)]));
        assert_eq!(many.get("m2"), Some(&vec![("❤️".to_string(), 1)]));
        assert_eq!(many.get("m3"), None);
        assert!(reactions_for_many(&conn, &canon, &[]).is_empty());
    }

    #[test]
    fn ephemeral_timer_sets_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        set_ephemeral_secs(&conn, "chat1@s.whatsapp.net", Some(86400));
        let v: Option<i64> = conn
            .query_row(
                "SELECT ephemeral_secs FROM chats WHERE jid = 'chat1@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, Some(86400));
        // Zero disables (NULL), like the crate's `set_ephemeral` with 0.
        set_ephemeral_secs(&conn, "chat1@s.whatsapp.net", Some(0));
        let v: Option<i64> = conn
            .query_row(
                "SELECT ephemeral_secs FROM chats WHERE jid = 'chat1@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, None);
    }

    /// M-C2 (F5b): the checked upsert distinguishes inserted / duplicate /
    /// storage failure; the bool wrapper keeps the old contract.
    #[test]
    fn try_upsert_distinguishes_insert_duplicate_and_error() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut m = msg("checked1");
        m.ts = 100;
        assert!(try_upsert_message(&conn, &m).unwrap());
        assert!(!try_upsert_message(&conn, &m).unwrap());
        assert!(!upsert_message(&conn, &m));
        // Storage failure surfaces as Err (never a fake duplicate) and
        // the wrapper degrades to false.
        conn.execute_batch("DROP TABLE messages").unwrap();
        let mut broken = msg("checked2");
        broken.ts = 200;
        assert!(try_upsert_message(&conn, &broken).is_err());
        assert!(!upsert_message(&conn, &broken));
    }

    /// Review r0 (M-C2 remainder): signal kinds (`poll_vote` /
    /// `event_response`) must surface storage failures as `Err` from the
    /// checked upsert, never fake a duplicate `Ok(false)`.
    #[test]
    fn try_upsert_signal_kinds_propagate_storage_failure() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Happy path + duplicate ballot still distinguishable.
        let mut ballot = msg("ballot1");
        ballot.kind = "poll_vote".to_string();
        ballot.body = "poll1".to_string();
        ballot.ts = 100;
        assert!(try_upsert_message(&conn, &ballot).unwrap());
        assert!(!try_upsert_message(&conn, &ballot).unwrap());
        // Storage failure on the signal table must be Err, not Ok(false).
        conn.execute_batch("DROP TABLE poll_votes").unwrap();
        let mut ballot2 = msg("ballot2");
        ballot2.kind = "poll_vote".to_string();
        ballot2.body = "poll1".to_string();
        ballot2.ts = 200;
        assert!(try_upsert_message(&conn, &ballot2).is_err());
        assert!(!upsert_message(&conn, &ballot2));
        assert!(try_record_poll_vote(&conn, "chat1@s.whatsapp.net", "poll1", "v", "", 1).is_err());
        assert!(!record_poll_vote(
            &conn,
            "chat1@s.whatsapp.net",
            "poll1",
            "v",
            "",
            1
        ));

        // Same contract for event responses.
        let mut rsvp = msg("rsvp1");
        rsvp.kind = "event_response".to_string();
        rsvp.body = "event1".to_string();
        rsvp.ts = 100;
        assert!(try_upsert_message(&conn, &rsvp).unwrap());
        assert!(!try_upsert_message(&conn, &rsvp).unwrap());
        conn.execute_batch("DROP TABLE event_responses").unwrap();
        let mut rsvp2 = msg("rsvp2");
        rsvp2.kind = "event_response".to_string();
        rsvp2.body = "event1".to_string();
        rsvp2.ts = 200;
        assert!(try_upsert_message(&conn, &rsvp2).is_err());
        assert!(!upsert_message(&conn, &rsvp2));
        assert!(
            try_record_event_response(&conn, "chat1@s.whatsapp.net", "event1", "v", "", 1).is_err()
        );
        assert!(!record_event_response(
            &conn,
            "chat1@s.whatsapp.net",
            "event1",
            "v",
            "",
            1
        ));
    }

    /// M-I3 (F5b): intake at or before a clear (or delete tombstone) is
    /// skipped without resurrecting the chat or its counters; fresh rows
    /// land, and a re-added chat accepts rows again.
    #[test]
    fn upsert_skips_cleared_and_deleted_intake() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let chat = "chat1@s.whatsapp.net";
        let mut first = msg("m1");
        first.ts = 1000;
        assert!(upsert_message(&conn, &first));
        assert!(crate::store::chats::clear_chat_row(&conn, chat, 5000));
        for (id, ts) in [("stale", 4000), ("boundary", 5000)] {
            let mut m = msg(id);
            m.ts = ts;
            assert!(
                !try_upsert_message(&conn, &m).unwrap(),
                "{id} at {ts} must be skipped"
            );
            assert!(message_by_id(&conn, chat, id).is_none());
        }
        // Skipped rows never advanced the counters the clear zeroed.
        assert_eq!(chat_meta(&conn, chat).1, 0);
        let mut fresh = msg("fresh");
        fresh.ts = 5001;
        assert!(try_upsert_message(&conn, &fresh).unwrap());
        assert!(message_by_id(&conn, chat, "fresh").is_some());
        // Delete: stale rows stay out and the chat row is not resurrected
        // by the stub insert.
        assert!(crate::store::chats::delete_chat_row(&conn, chat));
        let mut stale2 = msg("stale2");
        stale2.ts = 1000;
        assert!(!try_upsert_message(&conn, &stale2).unwrap());
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 0);
        // Re-add clears the tombstone; new rows land again.
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: chat.to_string(),
                ..Default::default()
            },
        );
        let mut after = msg("after-readd");
        after.ts = 6000;
        assert!(try_upsert_message(&conn, &after).unwrap());
    }

    /// M-I9 (F5b): the watermark query returns only unreceipted inbound
    /// rows at or before `up_to_ts`, oldest first; storage errors surface.
    #[test]
    fn unreceipted_inbound_excludes_receipted_and_future_rows() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let chat = "chat1@s.whatsapp.net";
        for (id, ts, from_me) in [
            ("m1", 100, false),
            ("m2", 200, false),
            ("m3", 300, false),
            ("m4", 150, true),
        ] {
            let mut m = msg(id);
            m.ts = ts;
            m.from_me = from_me;
            assert!(upsert_message(&conn, &m));
        }
        set_receipt(&conn, chat, "m2", "other@s.whatsapp.net", "read", 250);
        assert_eq!(
            unreceipted_inbound(&conn, chat, 250).unwrap(),
            [("other@s.whatsapp.net".to_string(), "m1".to_string())]
        );
        assert_eq!(
            unreceipted_inbound(&conn, chat, 300).unwrap(),
            [
                ("other@s.whatsapp.net".to_string(), "m1".to_string()),
                ("other@s.whatsapp.net".to_string(), "m3".to_string()),
            ]
        );
        set_receipt(&conn, chat, "m1", "other@s.whatsapp.net", "read", 400);
        set_receipt(&conn, chat, "m3", "other@s.whatsapp.net", "read", 400);
        assert!(unreceipted_inbound(&conn, chat, 300).unwrap().is_empty());
        conn.execute_batch("DROP TABLE receipts").unwrap();
        assert!(unreceipted_inbound(&conn, chat, 300).is_err());
    }

    /// M-I4 (F5b): intake stamps `expires_at = ts + ephemeral_secs` from
    /// the chat row; chats without a timer store NULL, and an explicit
    /// caller-provided deadline is respected.
    #[test]
    fn expires_at_stamped_from_chat_timer() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        set_ephemeral_secs(&conn, "chat1@s.whatsapp.net", Some(60));
        let mut timed = msg("timed");
        timed.ts = 1000;
        assert!(upsert_message(&conn, &timed));
        assert_eq!(
            message_by_id(&conn, "chat1@s.whatsapp.net", "timed")
                .unwrap()
                .expires_at,
            Some(1060)
        );
        let mut explicit = msg("explicit");
        explicit.ts = 1000;
        explicit.expires_at = Some(9999);
        assert!(upsert_message(&conn, &explicit));
        assert_eq!(
            message_by_id(&conn, "chat1@s.whatsapp.net", "explicit")
                .unwrap()
                .expires_at,
            Some(9999)
        );
        // No timer on this chat: expires_at stays NULL.
        let mut plain = msg("plain");
        plain.chat = "plain@s.whatsapp.net".to_string();
        plain.ts = 1000;
        assert!(upsert_message(&conn, &plain));
        assert_eq!(
            message_by_id(&conn, "plain@s.whatsapp.net", "plain")
                .unwrap()
                .expires_at,
            None
        );
    }

    /// V7b (Task 6): a receipt that lands before its message row is
    /// retained offline and applied by the insert; a history replay of
    /// the same insert never duplicates it.
    #[test]
    fn offline_receipt_before_row_applies_on_insert() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        set_receipt(&conn, "chat1@s.whatsapp.net", "m1", "peer", "read", 20);
        assert!(receipts_for(&conn, "chat1@s.whatsapp.net", "m1").is_empty());
        let pending: i64 = conn
            .query_row("SELECT count(*) FROM offline_receipts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(pending, 1);
        assert!(upsert_message(&conn, &msg("m1")));
        assert_eq!(
            receipts_for(&conn, "chat1@s.whatsapp.net", "m1"),
            vec![("peer".to_string(), "read".to_string(), 20)]
        );
        let pending: i64 = conn
            .query_row("SELECT count(*) FROM offline_receipts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(pending, 0);
        // History replay: duplicate insert keeps exactly one receipt row.
        assert!(!upsert_message(&conn, &msg("m1")));
        assert_eq!(receipts_for(&conn, "chat1@s.whatsapp.net", "m1").len(), 1);
    }

    /// V7b (Task 6): orphans prune at 7 days and at the 4096 cap,
    /// keeping the newest rows.
    #[test]
    fn offline_receipts_prune_at_7d_and_cap() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let now = 1_800_000_000i64;
        retain_offline_receipt(&conn, "c@x", "old", "p", "read", 10, now - 8 * 86_400);
        retain_offline_receipt(&conn, "c@x", "fresh", "p", "read", 10, now - 86_400);
        prune_offline_receipts(&conn, now);
        let ids: Vec<String> = conn
            .prepare("SELECT msg_id FROM offline_receipts ORDER BY msg_id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(ids, ["fresh"]);
        // Cap: newest 4096 survive.
        conn.execute_batch("DELETE FROM offline_receipts").unwrap();
        for n in 0..4097 {
            retain_offline_receipt(&conn, "c@x", &format!("m{n}"), "p", "read", 10, now + n);
        }
        prune_offline_receipts(&conn, now + 5000);
        let (n, oldest): (i64, String) = conn
            .query_row(
                "SELECT count(*), min(msg_id) FROM offline_receipts",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(n, 4096);
        assert_eq!(oldest, "m1");
    }

    /// V7b (Task 6) + D9: a played observation before its row materialises
    /// as a `played` receipt on insert — except for view-once rows, which
    /// never emit `played`.
    #[test]
    fn played_pending_applies_on_insert_but_not_view_once() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        note_played_pending(
            &conn,
            "chat1@s.whatsapp.net",
            "a1",
            "other@s.whatsapp.net",
            15,
        );
        let mut audio = msg("a1");
        audio.kind = "audio".to_string();
        assert!(upsert_message(&conn, &audio));
        assert_eq!(
            receipts_for(&conn, "chat1@s.whatsapp.net", "a1"),
            vec![("other@s.whatsapp.net".to_string(), "played".to_string(), 15)]
        );
        note_played_pending(
            &conn,
            "chat1@s.whatsapp.net",
            "v1",
            "other@s.whatsapp.net",
            16,
        );
        let mut view_once = msg("v1");
        view_once.view_once = true;
        assert!(upsert_message(&conn, &view_once));
        assert!(
            receipts_for(&conn, "chat1@s.whatsapp.net", "v1").is_empty(),
            "view-once must never emit played (D9)"
        );
    }

    /// V8 (Task 8, WN `build_match_query`): FTS5 operator characters in
    /// user input never error; terms prefix-match (`noon` finds
    /// `noonday`); term-less input falls back to recency.
    #[test]
    fn fts_sanitizes_operator_input_and_prefix_matches() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for (id, body) in [("m1", "see you at noon"), ("m2", "noonday special")] {
            let mut m = msg(id);
            m.body = body.to_string();
            assert!(upsert_message(&conn, &m));
        }
        for q in ["\"", "-", "NOT", "(", "AND", "noon* OR zebra"] {
            let _ = search_messages(&conn, q); // must not error/panic
        }
        let mut got: Vec<String> = search_messages(&conn, "noon")
            .iter()
            .map(|m| m.id.clone())
            .collect();
        got.sort();
        assert_eq!(got, ["m1", "m2"]);
        assert!(search_messages(&conn, "NOT").is_empty());
        // No term at all: recency fallback returns the newest rows.
        assert_eq!(search_messages(&conn, "\"").len(), 2);
    }

    /// V8 (Task 8): `arrival_id` persists insertion order across a
    /// VACUUM (which rewrites rowids), and FTS search still works after.
    #[test]
    fn arrival_order_survives_vacuum() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for id in ["m1", "m2", "m3"] {
            let mut m = msg(id);
            m.body = format!("body {id}");
            assert!(upsert_message(&conn, &m));
        }
        let before: Vec<String> = messages_after_arrival(&conn, 0, 10)
            .iter()
            .map(|(_, m)| m.id.clone())
            .collect();
        assert_eq!(before, ["m1", "m2", "m3"]);
        conn.execute_batch("VACUUM").unwrap();
        let after: Vec<String> = messages_after_arrival(&conn, 0, 10)
            .iter()
            .map(|(_, m)| m.id.clone())
            .collect();
        assert_eq!(after, ["m1", "m2", "m3"]);
        assert_eq!(search_messages(&conn, "body").len(), 3);
    }

    /// V9 (Task 9ii): message pins carry a timestamp with a 30-day cap.
    #[test]
    fn message_pin_timestamp_and_30d_cap() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(&conn, &msg("m1")));
        assert!(upsert_message(&conn, &msg("m2")));
        let now = 1_800_000_000i64;
        assert!(set_message_pinned(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            true,
            now
        ));
        assert!(set_message_pinned(
            &conn,
            "chat1@s.whatsapp.net",
            "m2",
            true,
            now - 31 * 86_400
        ));
        let pinned = pinned_messages(&conn, 10, now);
        assert_eq!(
            pinned.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["m1"]
        );
        assert!(set_message_pinned(
            &conn,
            "chat1@s.whatsapp.net",
            "m1",
            false,
            now
        ));
        assert!(pinned_messages(&conn, 10, now).is_empty());
    }

    /// V8 (Task 8): connections open with `synchronous=FULL` (pragma 2).
    #[test]
    fn synchronous_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let v: i64 = conn
            .pragma_query_value(None, "synchronous", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 2);
    }
}
