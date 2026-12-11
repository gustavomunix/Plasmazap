// SPDX-License-Identifier: GPL-3.0-or-later
//! `MessageModel`: one open chat's windowed message list, fed by `ModelDelta`s.
//!
//! Same Qt face as `chat_list_model` (notes §A/§B/§E). Steady-state updates use
//! only `begin_insert_rows` (new head rows, older pages) and `data_changed`
//! (receipt ticks); opening another chat or (un)locking reloads via reset.
//! Paging delegates to `store::messages::page_messages` (`PAGE_SIZE` rows per
//! window); rows already held are never duplicated.

use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString};
use rusqlite::Connection;

use crate::backend::messages::{
    Command, DomainEvent, EventSink, Hub, ModelDelta, hub, next_req_id,
};
use crate::bridge::chat_list_model::{
    COALESCE_WINDOW, Cell, ModelOp, SinkGate, cell_to_variant, report_send_failed, send_or_report,
};
use crate::store::{CachedConn, chats, messages};

/// Rows per window (matches the plan's 20 + 10 paging shape).
pub const PAGE_SIZE: i64 = 50; // T44: aligned with the WN window size (decision in Task 44).
/// Starred list cap (Task 19 Starred page): no paging, one window.
pub const STARRED_LIMIT: i64 = 200;

pub const ROLE_ID: i32 = 256;
pub const ROLE_SENDER: i32 = 257;
pub const ROLE_FROM_ME: i32 = 258;
pub const ROLE_TS: i32 = 259;
pub const ROLE_KIND: i32 = 260;
pub const ROLE_BODY: i32 = 261;
pub const ROLE_STATUS: i32 = 262;
pub const ROLE_TICKS: i32 = 263;
pub const ROLE_MEDIA_ID: i32 = 264;
pub const ROLE_QUOTED_ID: i32 = 265;
pub const ROLE_SENDER_NAME: i32 = 266;
/// Cached profile picture (`file://` URL, empty when unknown) of the sender
/// (Task 5).
pub const ROLE_AVATAR_URL: i32 = 267;
/// Decrypted local copy (`file://` URL, empty until `MediaReady`) of this
/// row's media (P2-1).
pub const ROLE_MEDIA_URL: i32 = 268;
/// Bubble thumbnail as a `data:image/jpeg;base64,…` URL from `thumb_blob`,
/// empty when the index carries none (P2-1).
pub const ROLE_THUMBNAIL: i32 = 269;
/// Thumbnails beyond this blob size never become `data:` URLs (F2a item
/// 4): real JPEG thumbs are tens of KB, so anything larger is corrupt or
/// wasteful to base64 on the GUI thread.
pub const THUMB_BLOB_CAP: usize = 48 * 1024;
/// Integer percent of the in-flight transfer (`received`/`total` from the
/// latest `MediaProgress`), `-1` when no transfer is tracked (P2-1).
pub const ROLE_MEDIA_PROGRESS: i32 = 270;
/// Media byte size from the index (`size`, 0 when unknown) for file chips
/// (P2-4).
pub const ROLE_MEDIA_SIZE: i32 = 271;
/// Media play length in seconds from the index (`duration`, 0 when unknown)
/// for audio/video rows (P2-4).
pub const ROLE_MEDIA_DURATION: i32 = 272;
/// Row was edited after sending (`edited_ts` set): the bubble shows an
/// "edited" marker (Task 19).
pub const ROLE_EDITED: i32 = 273;
/// Row was revoked (`revoked` set): the bubble renders the placeholder
/// "This message was deleted" (Task 19).
pub const ROLE_REVOKED: i32 = 274;
/// Row is starred by the user (Task 19 Starred page + star indicator).
pub const ROLE_STARRED: i32 = 275;
/// Aggregated reactions (`"👍 2"` per emoji, most-reacted first) for the
/// bubble pill (Task 19).
pub const ROLE_REACTIONS: i32 = 276;
/// Quoted sender display name for the reply strip (Task 19); empty when the
/// message is no reply or the quoted row is gone.
pub const ROLE_QUOTED_SENDER: i32 = 277;
/// Quoted snippet body for the reply strip (Task 19); falls back to the
/// quoted id when the row is gone.
pub const ROLE_QUOTED_BODY: i32 = 278;
/// Chat JID of the row: the open chat in timeline mode, the message's own
/// chat in Starred mode (Task 19).
pub const ROLE_CHAT: i32 = 279;
// Task 20: structured rich payload (`options`/`counts` for polls, event
// details + RSVP counts, location coords, vCard phones, view-once state)
// as JSON, computed at row load from `content_blob` plus the vote/response
// tables (`backend::structured::rich_data_json`).
pub const ROLE_RICH_DATA: i32 = 290;
/// Task 34 order card id (`OrderMessage.orderId`), empty for non-order rows.
pub const ROLE_ORDER_ID: i32 = 291;
/// Task 34 order status (`INQUIRY`/`ACCEPTED`/`DECLINED`), empty otherwise.
pub const ROLE_ORDER_STATUS: i32 = 292;
/// M-I21: this row starts a new local day versus the row above it
/// (newest-first list: index-1 is the newer neighbour; row 0 always
/// begins its day). Drives the date pill, replacing the QML-side
/// side-effectful day maps.
pub const ROLE_DAY_BREAK: i32 = 293;
/// M-I21: this row starts a new sender group (sender, side or day
/// changed versus the row above; row 0 always begins its group).
/// Drives bubble tails and run spacing.
pub const ROLE_GROUP_BEGIN: i32 = 294;
/// T39: server accepted (`server_ack`) distinct from `sent`.
pub const ROLE_SERVER_ACK: i32 = 295;
/// T39: played (voice listened) distinct from `read`.
pub const ROLE_PLAYED: i32 = 296;
/// T39: tick icon name for QML (`clock`/`single`/`double`/`blue`/...).
pub const ROLE_TICK_ICON: i32 = 297;
/// T39: tick accessible label (`Sent`/`Listened`/…).
pub const ROLE_TICK_LABEL: i32 = 298;
/// T39: media transfer state (`failed`/`missing`/`ready`/empty).
pub const ROLE_MEDIA_STATE: i32 = 299;
/// T39: message is pinned.
pub const ROLE_PINNED: i32 = 300;
/// T47: voice-note waveform bytes as a JSON array string (64 points).
pub const ROLE_WAVEFORM: i32 = 301;
/// T47: animated-media flag (GIF/sticker) from the media meta blob.
pub const ROLE_ANIMATED: i32 = 302;

/// Plain-data message row, newest-first in the model.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageView {
    pub id: String,
    /// Chat JID of the row (the open chat in timeline mode; the message's
    /// own chat in Starred mode).
    pub chat: String,
    pub sender: String,
    pub from_me: bool,
    pub ts: i64,
    pub kind: String,
    pub body: String,
    pub status: String,
    pub media_id: Option<String>,
    pub quoted_id: Option<String>,
    /// Quoted sender display name (empty when no quote or row gone).
    pub quoted_sender: String,
    /// Quoted snippet body (quoted id fallback when the row is gone).
    pub quoted_body: String,
    /// Row was edited after sending (`edited_ts` set).
    pub edited: bool,
    /// Row was revoked for everyone.
    pub revoked: bool,
    /// Row is starred by the user.
    pub starred: bool,
    /// Aggregated reactions (`"👍 2"` per emoji, most-reacted first).
    pub reactions: Vec<String>,
    /// Resolved sender display name, never empty (same chain as the chat
    /// list: contact → push → formatted phone → raw user).
    pub sender_name: String,
    /// Cached profile picture (`file://` URL or empty) of the sender
    /// (Task 5).
    pub avatar_url: String,
    /// Decrypted local copy (`file://` URL or empty) of this row's media
    /// (P2-1; empty until the `MediaReady` delta refreshes the row).
    pub media_url: String,
    /// Bubble thumbnail (`data:` URL or empty) from the index `thumb_blob`
    /// (P2-1).
    pub thumbnail: String,
    /// Media byte size from the index for file chips (P2-4).
    pub media_size: i64,
    /// Media play length in seconds from the index (P2-4).
    pub media_duration: i64,
    /// Task 20 rich payload JSON (`richData` role; "{}" for plain rows).
    pub rich_data: String,
    /// Task 34 order id/status for `kind == "order"` rows (empty otherwise).
    pub order_id: String,
    pub order_status: String,
    /// M-I21 grouping flags, recomputed over the whole held window on
    /// every structural change (`recompute_breaks`): `day_break` when
    /// the row above starts a different local day, `group_begin` when
    /// sender/side/day changed versus the row above.
    pub day_break: bool,
    pub group_begin: bool,
    /// T39: pinned_ts > 0 (batched at enrich time).
    pub pinned: bool,
    /// T47: waveform bytes from the media index (empty when unknown).
    pub waveform: Vec<u8>,
    /// T47: animated flag from the row's media meta blob.
    pub animated: bool,
}

impl From<&messages::MessageRow> for MessageView {
    fn from(r: &messages::MessageRow) -> Self {
        Self {
            id: r.id.clone(),
            chat: r.chat.clone(),
            sender: r.sender.clone(),
            from_me: r.from_me,
            ts: r.ts,
            kind: r.kind.clone(),
            body: r.body.clone(),
            status: r.status.clone(),
            media_id: r.media_id.clone(),
            quoted_id: r.quoted_id.clone(),
            quoted_sender: String::new(),
            quoted_body: r.quoted_id.clone().unwrap_or_default(),
            edited: r.edited_ts.is_some(),
            revoked: r.revoked,
            starred: r.starred,
            reactions: Vec::new(),
            sender_name: r.sender.clone(),
            avatar_url: String::new(),
            media_url: String::new(),
            thumbnail: String::new(),
            media_size: 0,
            media_duration: 0,
            rich_data: String::new(),
            order_id: String::new(),
            order_status: String::new(),
            day_break: false,
            group_begin: false,
            pinned: false,
            waveform: crate::backend::messages::translate::parse_media_meta(
                r.content_blob.as_deref(),
            )
            .waveform
            .unwrap_or_default(),
            animated: crate::backend::messages::translate::parse_media_meta(
                r.content_blob.as_deref(),
            )
            .animated,
        }
    }
}

/// One aggregated reaction pill label: the emoji alone, or `"👍 2"` when
/// more than one reactor chose it.
fn reaction_label(emoji: &str, count: i64) -> String {
    if count > 1 {
        format!("{emoji} {count}")
    } else {
        emoji.to_string()
    }
}

/// Per-window memo for timeline enrichment (F2a item 4: one chat's 20
/// rows repeat a few senders, so the name/avatar chain resolves once per
/// sender, not once per row; reactions, media and quoted rows arrive in
/// one query per window, not one per row).
#[derive(Default)]
pub struct RowEnrichCache {
    sender: HashMap<String, (String, String)>,
    /// Canonical JID per seen JID: `resolve_canonical` (alias-prefix range)
    /// runs once per distinct JID, not once per row per lookup.
    canon: HashMap<String, String>,
    /// Window batches (F2a item 4; r0 fix: reactions and quoted rows are
    /// keyed by `(chat, id)` — message ids repeat across chats, so a
    /// window-wide id key would attach one chat's reactions or quoted
    /// preview to another chat's row. Media ids are the `media` table PK
    /// (globally unique), so the media batch stays id-keyed).
    reactions: HashMap<String, HashMap<String, Vec<(String, i64)>>>,
    media: HashMap<String, crate::store::media::MediaRow>,
    quoted: HashMap<String, HashMap<String, messages::MessageRow>>,
    /// Chats whose three batches already ran in this window. A row from a
    /// covered chat takes the batch result (possibly empty) with no
    /// single-row fallback query; uncovered chats (single-row `enrich`,
    /// `refresh_row`) still use the fallbacks.
    batched: HashSet<String>,
    /// T39 pinned ids per canonical chat (batched in `enrich_window`).
    pinned: HashMap<String, HashSet<String>>,
}

/// Canonical JID through the window memo (F2a item 4).
fn canon_of(conn: &Connection, cache: &mut RowEnrichCache, jid: &str) -> String {
    cache
        .canon
        .entry(jid.to_string())
        .or_insert_with(|| chats::resolve_canonical(conn, jid))
        .clone()
}

/// `(display name, avatar URL)` for a sender through the window memo.
fn sender_of(conn: &Connection, cache: &mut RowEnrichCache, sender_jid: &str) -> (String, String) {
    let canon = canon_of(conn, cache, sender_jid);
    cache
        .sender
        .entry(sender_jid.to_string())
        .or_insert_with(|| {
            let name = crate::store::names::resolve_sender_name_canon(conn, &canon);
            let avatar = crate::store::avatars::avatar_url_for(
                conn,
                crate::store::avatars::AvatarOwner::Contact,
                &canon,
            );
            (name, avatar)
        })
        .clone()
}

/// Enrich a whole window with batched lookups (F2a item 4): one
/// reactions query, one media query and one quoted-rows query per
/// distinct chat, sharing sender/canon memos across every row.
fn enrich_window(
    conn: &Connection,
    rows: &[messages::MessageRow],
    cache: &mut RowEnrichCache,
) -> Vec<MessageView> {
    let canons: Vec<String> = rows
        .iter()
        .map(|r| canon_of(conn, cache, &r.chat))
        .collect();
    let mut distinct: Vec<String> = canons.clone();
    distinct.sort();
    distinct.dedup();
    for chat_canon in &distinct {
        let ids: Vec<String> = rows
            .iter()
            .zip(canons.iter())
            .filter(|(_, c)| *c == chat_canon)
            .map(|(r, _)| r.id.clone())
            .collect();
        cache.reactions.insert(
            chat_canon.clone(),
            messages::reactions_for_many(conn, chat_canon, &ids),
        );
        let media_ids: Vec<String> = rows
            .iter()
            .zip(canons.iter())
            .filter(|(_, c)| *c == chat_canon)
            .filter_map(|(r, _)| r.media_id.clone())
            .filter(|id| !id.is_empty())
            .collect();
        cache
            .media
            .extend(crate::store::media::get_media_many(conn, &media_ids));
        let quoted_ids: Vec<String> = rows
            .iter()
            .zip(canons.iter())
            .filter(|(_, c)| *c == chat_canon)
            .filter_map(|(r, _)| r.quoted_id.clone())
            .filter(|id| !id.is_empty())
            .collect();
        cache.quoted.insert(
            chat_canon.clone(),
            messages::messages_for_ids(conn, chat_canon, &quoted_ids),
        );
        cache.batched.insert(chat_canon.clone());
        let pinned_ids: HashSet<String> = conn
            .prepare_cached("SELECT id FROM messages WHERE chat = ?1 AND pinned_ts > 0")
            .and_then(|mut q| {
                q.query_map([chat_canon], |r| r.get::<_, String>(0))
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default();
        cache.pinned.insert(chat_canon.clone(), pinned_ids);
    }
    rows.iter()
        .zip(canons.iter())
        .map(|(r, c)| MessageView::enrich_cached(conn, r, c, cache))
        .collect()
}

impl MessageView {
    /// Fill the resolved sender name, avatar, media URLs, quoted preview
    /// and aggregated reactions from the store.
    fn enrich(conn: &Connection, row: &messages::MessageRow) -> Self {
        let chat_canon = chats::resolve_canonical(conn, &row.chat);
        Self::enrich_cached(conn, row, &chat_canon, &mut RowEnrichCache::default())
    }

    /// Same enrichment, sharing sender lookups across one window through
    /// `cache` (F2a item 4: `chat_canon` is resolved once per window by
    /// [`enrich_window`], and reactions/media/quoted rows come from the
    /// window batches with single-row fallbacks).
    fn enrich_cached(
        conn: &Connection,
        row: &messages::MessageRow,
        chat_canon: &str,
        cache: &mut RowEnrichCache,
    ) -> Self {
        let mut v = MessageView::from(row);
        let (name, avatar) = sender_of(conn, cache, &row.sender);
        v.sender_name = name;
        v.avatar_url = avatar;
        if let Some(id) = row.media_id.as_deref().filter(|s| !s.is_empty()) {
            if let Some(m) = cache.media.get(id) {
                let (url, thumb, size, duration, wave) = media_cells_from_row(m, &v.kind);
                v.media_url = url;
                v.thumbnail = thumb;
                v.media_size = size;
                v.media_duration = duration;
                v.waveform = wave;
            } else if !cache.batched.contains(chat_canon) {
                // Uncovered chat (single-row path): re-read directly. A
                // covered chat already proved the id unknown — stay empty.
                v.refresh_media(conn);
            }
        }
        if let Some(qid) = row.quoted_id.as_deref().filter(|s| !s.is_empty()) {
            let quoted = cache
                .quoted
                .get(chat_canon)
                .and_then(|m| m.get(qid))
                .cloned()
                .or_else(|| {
                    (!cache.batched.contains(chat_canon))
                        .then(|| messages::message_by_id_canon(conn, chat_canon, qid))
                        .flatten()
                });
            if let Some(q) = quoted {
                let (qsender, _) = sender_of(conn, cache, &q.sender);
                v.quoted_sender = qsender;
                v.quoted_body = q.body.clone();
            }
        }
        let reactions: Vec<(String, i64)> =
            match cache.reactions.get(chat_canon).and_then(|m| m.get(&row.id)) {
                Some(list) => list.clone(),
                // Covered chat, no entry: genuinely reaction-free.
                None if cache.batched.contains(chat_canon) => Vec::new(),
                // Uncovered chat (single-row path): look it up directly.
                None => messages::reactions_for_canon(conn, chat_canon, &row.id),
            };
        v.reactions = reactions
            .iter()
            .map(|(emoji, count)| reaction_label(emoji, *count))
            .collect();
        v.pinned = match cache.pinned.get(chat_canon) {
            Some(ids) => ids.contains(&row.id),
            None => conn
                .query_row(
                    "SELECT pinned_ts FROM messages WHERE chat = ?1 AND id = ?2",
                    rusqlite::params![chat_canon, row.id],
                    |r| r.get::<_, i64>(0),
                )
                .map(|ts| ts > 0)
                .unwrap_or(false),
        };
        v.rich_data = crate::backend::structured::rich_data_json_for(conn, row, &own_id_for(conn));
        // Task 34: order rows carry their card in `content_blob` (the
        // token stays in the blob only; `richData` never exposes it).
        if v.kind == "order"
            && let Some(card) =
                crate::backend::business::parse_order_blob(row.content_blob.as_deref())
        {
            v.order_id = card.order_id.clone();
            v.order_status = card.status.clone();
            v.rich_data = serde_json::json!({
                "type": "order",
                "orderId": card.order_id,
                "orderStatus": card.status,
                "title": card.title,
                "message": card.message,
                "itemCount": card.item_count,
                "totalText": card.total_text,
            })
            .to_string();
        }
        v
    }

    /// Re-read this row's media URLs from the index (P2-1 `MediaReady`).
    fn refresh_media(&mut self, conn: &Connection) {
        let (url, thumb, size, duration, wave) =
            media_cells(conn, self.media_id.as_deref(), &self.kind);
        self.media_url = url;
        self.thumbnail = thumb;
        self.media_size = size;
        self.media_duration = duration;
        self.waveform = wave;
    }
}

/// (`mediaUrl`, thumbnail, size, duration) for one timeline media id: the
/// `file://` local copy when indexed, plus the `data:` thumbnail for visual
/// kinds only (both empty pre-cache); size/duration are 0 when unknown
/// (P2-4). Thumbnails beyond `THUMB_BLOB_CAP` stay empty (F1b item 7.3).
fn media_cells(
    conn: &Connection,
    media_id: Option<&str>,
    kind: &str,
) -> (String, String, i64, i64, Vec<u8>) {
    let Some(id) = media_id.filter(|s| !s.is_empty()) else {
        return (String::new(), String::new(), 0, 0, Vec::new());
    };
    let Some(row) = crate::store::media::get_media(conn, id) else {
        return (String::new(), String::new(), 0, 0, Vec::new());
    };
    media_cells_from_row(&row, kind)
}

/// Render the (`mediaUrl`, thumbnail, size, duration) cells from an
/// already-fetched index row (F2a item 4: the window batch fetches once).
fn media_cells_from_row(
    row: &crate::store::media::MediaRow,
    kind: &str,
) -> (String, String, i64, i64, Vec<u8>) {
    let url = row
        .local_path
        .clone()
        .filter(|p| !p.is_empty())
        .map(|p| format!("file://{p}"))
        .unwrap_or_default();
    let visual = matches!(kind, "image" | "video" | "sticker");
    let thumb = match &row.thumb_blob {
        Some(b) if visual && b.len() <= THUMB_BLOB_CAP => {
            format!("data:image/jpeg;base64,{}", base64_encode(b))
        }
        _ => String::new(),
    };
    (
        url,
        thumb,
        row.size,
        row.duration.unwrap_or(0),
        row.waveform.clone().unwrap_or_default(),
    )
}

/// Minimal RFC 4648 base-64 encoder (no new dependency: `--locked` gate).
/// The thumbnail `data:` URL is the only consumer.
fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Identity of the LOCAL calendar day containing `ts` (unix seconds,
/// M-I21): `(year, yearday)` from `localtime_r` folded into one
/// integer (372 > max yearday, so distinct days never collide). Falls
/// back to the UTC day number when the local conversion fails.
fn local_day(ts: i64) -> i64 {
    let time = ts as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: `localtime_r` writes through `tm` (sized for it) and
    // returns null on failure without touching the result.
    if unsafe { libc::localtime_r(&time, &mut tm) }.is_null() {
        return ts.div_euclid(86_400);
    }
    i64::from(tm.tm_year) * 372 + i64::from(tm.tm_yday)
}

/// Delivery rank for ticks: pending/failed 0, sent 1, server_ack 2,
/// delivered 3, read/played 4. `failed` never upgrades (needs retry, L1f).
fn status_rank(s: &str) -> i64 {
    match s {
        "read" | "played" => 4,
        "delivered" => 3,
        "server_ack" => 2,
        "sent" => 1,
        _ => 0,
    }
}

/// Receipt wire kinds (`receipt_to_store`, Task 4) fold into the same ranks.
fn receipt_rank(kind: &str) -> i64 {
    let k = kind.to_lowercase();
    if k.contains("read") || k.contains("play") {
        4
    } else if k.contains("deliver") {
        3
    } else if k.contains("server") {
        2
    } else if k.contains("sent") {
        1
    } else {
        0
    }
}

fn rank_to_status(rank: i64) -> &'static str {
    match rank {
        4 => "read",
        3 => "delivered",
        2 => "server_ack",
        1 => "sent",
        _ => "sent",
    }
}

/// Own JID for `rich_data_json_for` stamps (account pn, else lid).
fn own_id_for(conn: &Connection) -> String {
    conn.query_row(
        "SELECT COALESCE(pn,''), COALESCE(lid,'') FROM account ORDER BY id LIMIT 1",
        [],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    )
    .map(|(pn, lid)| {
        let raw = if pn.is_empty() { lid } else { pn };
        if raw.contains('@') || raw.is_empty() {
            raw
        } else {
            format!("{raw}@s.whatsapp.net")
        }
    })
    .unwrap_or_default()
}

/// T39 tick icon per receipt status (sent != server_ack, read != played).
pub fn tick_icon(status: &str) -> &'static str {
    match status {
        "pending" => "clock",
        "sent" => "single",
        "server_ack" => "server",
        "delivered" => "double",
        "read" => "blue-double",
        "played" => "blue-double",
        "failed" => "alert",
        _ => "none",
    }
}

/// T39 tick accessible label per receipt status.
pub fn tick_label(status: &str) -> &'static str {
    match status {
        "pending" => "Sending",
        "sent" => "Sent",
        "server_ack" => "Received by server",
        "delivered" => "Delivered",
        "read" => "Read",
        "played" => "Listened",
        "failed" => "Failed",
        _ => "",
    }
}

/// T39 media transfer state for the retry affordance.
pub fn media_state_for(status: &str, has_media: bool, media_missing: bool) -> &'static str {
    if status == "failed" && has_media {
        "failed"
    } else if has_media && media_missing {
        "missing"
    } else if has_media {
        "ready"
    } else {
        ""
    }
}

pub const AUDIO_RATES: [i32; 6] = [50, 75, 100, 125, 150, 200];
pub const AUDIO_RATE_KEY: &str = "ui.audio_rate_percent";

pub fn snap_audio_rate(v: i32) -> i32 {
    *AUDIO_RATES
        .iter()
        .min_by_key(|r| (*r - v).abs())
        .unwrap_or(&100)
}

pub fn load_audio_rate_percent(conn: &Connection) -> i32 {
    conn.query_row(
        "SELECT value FROM settings_kv WHERE key = ?1",
        [AUDIO_RATE_KEY],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|v| v.parse::<i32>().ok())
    .map(snap_audio_rate)
    .unwrap_or(100)
}

pub fn store_audio_rate_percent(conn: &Connection, v: i32) -> bool {
    conn.execute(
        "INSERT INTO settings_kv(key, value) VALUES(?1, ?2)          ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (AUDIO_RATE_KEY, snap_audio_rate(v).to_string()),
    )
    .is_ok()
}

/// Recompute the M-I21 grouping flags over a newest-first window: each
/// row compares against index-1 (its newer neighbour, the row above in
/// the BottomToTop timeline); row 0 always begins its day and group.
fn compute_breaks(rows: &mut [MessageView]) {
    let mut prev: Option<(String, bool, i64)> = None;
    for row in rows.iter_mut() {
        let day = local_day(row.ts);
        let (day_break, group_begin) = match &prev {
            None => (true, true),
            Some((sender, from_me, prev_day)) => {
                let day_break = day != *prev_day;
                (
                    day_break,
                    day_break || *from_me != row.from_me || *sender != row.sender,
                )
            }
        };
        row.day_break = day_break;
        row.group_begin = group_begin;
        prev = Some((row.sender.clone(), row.from_me, day));
    }
}

/// One chat window loaded off the GUI thread (PERF-3): everything
/// [`MessageState::open`] used to compute inline, as plain `Send` data
/// a reader thread can hand back. `locked` means rows are withheld
/// (chat locked and not in the authed set); `mark_read` is the
/// open-time mark-read command (already `None` for locked chats).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedWindow {
    pub canon: String,
    pub rows: Vec<MessageView>,
    pub has_more: bool,
    pub locked: bool,
    pub mark_read: Option<Command>,
}

pub struct MessageState {
    chat: String,
    rows: Vec<MessageView>,
    has_more: bool,
    peer_typing: bool,
    /// T41: live peer presence for the open 1:1 chat (online flag +
    /// last-seen epoch seconds, 0 unknown), fed by `PresenceChanged`.
    peer_online: bool,
    peer_last_seen: i64,
    /// T44: live typists for the open chat, keyed by sender JID
    /// (WN PresenceRegistry shape); expired entries prune on read.
    typists: std::collections::HashMap<String, crate::backend::messages::TypingState>,
    authed: HashSet<String>,
    /// PERF-3: monotonically increasing open generation. `begin_open`
    /// bumps it; a `finish_open` carrying an older generation is a
    /// stale worker result (the user switched chats, starred, or
    /// logged out meanwhile) and drops without touching state.
    generation: u64,
    /// PERF-3: a `begin_open` whose window has not been installed yet.
    /// Timeline backlog events hold while this is set (see
    /// `flush_backlog` in the Qt face).
    loading: bool,
    /// Starred mode (Starred page): rows span chats, loaded once off
    /// `starred_messages` instead of a chat window (Task 19).
    starred_only: bool,
    ops: Vec<ModelOp>,
    /// Latest `(received, total)` per in-flight media id (P2-1).
    media_progress: std::collections::HashMap<String, (u64, u64)>,
    /// Oldest message id already asked from the phone (PDO history-sync
    /// on-demand). `loadOlder` fires at most one request per oldest row, so a
    /// phone with nothing older does not get spammed.
    requested_older_for: Option<String>,
    /// T39 single-player coordinator: media id currently playing.
    playing: Option<String>,
    /// T39 persisted playback rate percent (snapped to AUDIO_RATES).
    audio_rate: i32,
}

impl Default for MessageState {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageState {
    pub fn new() -> Self {
        Self {
            chat: String::new(),
            rows: Vec::new(),
            has_more: false,
            peer_typing: false,
            peer_online: false,
            peer_last_seen: 0,
            typists: std::collections::HashMap::new(),
            authed: HashSet::new(),
            generation: 0,
            loading: false,
            starred_only: false,
            ops: Vec::new(),
            media_progress: std::collections::HashMap::new(),
            requested_older_for: None,
            playing: None,
            audio_rate: 100,
        }
    }

    /// Drop the open chat and all rows (logout/account wipe). Bumps the
    /// generation so an in-flight worker load drops on arrival.
    pub fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.chat.clear();
        self.rows.clear();
        self.has_more = false;
        self.peer_typing = false;
        self.authed.clear();
        self.starred_only = false;
        self.peer_online = false;
        self.peer_last_seen = 0;
        self.typists.clear();
        self.ops.clear();
        self.media_progress.clear();
        self.requested_older_for = None;
        self.playing = None;
    }

    /// Whether the model currently shows the starred list (Starred page).
    pub fn is_starred_only(&self) -> bool {
        self.starred_only
    }

    pub fn chat(&self) -> &str {
        &self.chat
    }

    pub fn rows(&self) -> &[MessageView] {
        &self.rows
    }

    pub fn has_more(&self) -> bool {
        self.has_more
    }

    pub fn peer_typing(&self) -> bool {
        self.peer_typing
    }

    pub fn peer_online(&self) -> bool {
        self.peer_online
    }

    pub fn peer_last_seen(&self) -> i64 {
        self.peer_last_seen
    }

    /// T41: record a `PresenceChanged` for the open chat; returns false
    /// (no change) when the event names another chat. JID variants
    /// (lid vs pn, device suffix) match on the bare user part.
    pub fn apply_peer_presence(&mut self, jid: &str, online: bool, last_seen: Option<i64>) -> bool {
        let same = self.chat == jid
            || (!self.chat.is_empty()
                && crate::store::names::user_part(&self.chat)
                    == crate::store::names::user_part(jid));
        if !same {
            return false;
        }
        self.peer_online = online;
        self.peer_last_seen = last_seen.unwrap_or(0);
        true
    }

    /// Current open generation (PERF-3): the value `begin_open`
    /// returned for the latest open, bumped again by `clear`.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether a `begin_open` window is still waiting to be installed
    /// by `finish_open` (PERF-3).
    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn set_typing(&mut self, typing: bool) {
        self.peer_typing = typing;
    }

    /// T44: apply one composing notice for the open chat. `Some`
    /// records/renews the sender; `None` is the paused signal, which
    /// carries no sender — it clears the registry (the timeline then
    /// re-derives from the next notice).
    pub fn apply_typing(
        &mut self,
        state: Option<&crate::backend::messages::TypingState>,
        now: i64,
    ) {
        match state {
            Some(ts) => {
                self.typists.retain(|_, v| v.is_live(now));
                self.typists.insert(ts.sender.clone(), ts.clone());
            }
            None => self.typists.clear(),
        }
        self.peer_typing = !self.typists.is_empty();
    }

    /// Live typists sorted by display name (stable for the bubble).
    pub fn live_typists(&self, now: i64) -> Vec<crate::backend::messages::TypingState> {
        let mut live: Vec<_> = self
            .typists
            .values()
            .filter(|t| t.is_live(now))
            .cloned()
            .collect();
        live.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.sender.cmp(&b.sender)));
        live
    }

    /// T44 summary for QML: (names joined ", ", kind, count).
    pub fn typing_summary(&self, now: i64) -> (String, String, i32) {
        let live = self.live_typists(now);
        let names = live
            .iter()
            .map(|t| {
                if t.name.trim().is_empty() {
                    crate::store::names::user_part(&t.sender).to_string()
                } else {
                    t.name.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let kind = if live
            .iter()
            .any(|t| t.kind == crate::backend::messages::TypingKind::Audio)
        {
            "recording"
        } else if live.is_empty() {
            ""
        } else {
            "typing"
        };
        (names, kind.to_string(), live.len() as i32)
    }

    /// T39: start playing `media_id`; returns the previously playing
    /// id (to pause) when a different bubble was playing.
    pub fn play_audio(&mut self, media_id: &str) -> Option<String> {
        if media_id.is_empty() {
            return None;
        }
        let prev = self.playing.take();
        self.playing = Some(media_id.to_string());
        prev.filter(|p| p != media_id)
    }

    pub fn stop_audio(&mut self, media_id: &str) {
        if self.playing.as_deref() == Some(media_id) {
            self.playing = None;
        }
    }

    pub fn playing_id(&self) -> Option<&str> {
        self.playing.as_deref()
    }

    pub fn audio_rate(&self) -> i32 {
        self.audio_rate
    }

    pub fn set_audio_rate(&mut self, v: i32) {
        self.audio_rate = snap_audio_rate(v);
    }

    /// T39: held-row index for `id` (jump-to-message), if loaded.
    pub fn jump_to_id(&self, id: &str) -> Option<usize> {
        self.rows.iter().position(|r| r.id == id)
    }

    /// T56 correction: jump outside the loaded window by paging older
    /// local history (at most `max_pages` pages of `plan_older`).
    /// Returns `None` only when history is exhausted (or the page cap
    /// hits first) — callers surface that honestly instead of a
    /// silent -1. Pages committed here queue `BeginInsertRows` ops
    /// for the invokable layer to emit, exactly like `loadOlder`.
    pub fn jump_with_paging(
        &mut self,
        conn: &Connection,
        id: &str,
        max_pages: usize,
    ) -> Option<usize> {
        if let Some(idx) = self.jump_to_id(id) {
            return Some(idx);
        }
        for _ in 0..max_pages {
            let plan = self.plan_older(conn);
            if plan.is_empty() {
                let _ = self.commit_older(plan);
                break;
            }
            let _ = self.commit_older(plan);
            if let Some(idx) = self.jump_to_id(id) {
                return Some(idx);
            }
        }
        self.jump_to_id(id)
    }

    /// T60: OS-auth unlock (see ChatListState::unlock); proof core
    /// is [`Self::unlock_with_proof`], relock forgets the session.
    pub fn unlock(&mut self, jid: &str) -> bool {
        self.unlock_with_proof(
            jid,
            crate::bridge::chat_list_model::os_authenticate_unlock(),
        )
    }

    pub fn unlock_with_proof(&mut self, jid: &str, proof_valid: bool) -> bool {
        if proof_valid {
            self.authed.insert(jid.to_string());
            true
        } else {
            false
        }
    }

    pub fn relock_all(&mut self) {
        self.authed.clear();
    }

    fn is_locked(conn: &Connection, chat: &str) -> bool {
        #[cfg(test)]
        crate::store::test_count_query();
        conn.query_row("SELECT locked FROM chats WHERE jid = ?1", [chat], |r| {
            r.get::<_, bool>(0)
        })
        .unwrap_or(false)
    }

    /// Oldest held row for an on-demand history fetch, at most once per
    /// oldest id. `None` when there is nothing to ask for (no rows) or the
    /// current oldest was already asked for.
    pub fn older_fetch(&mut self) -> Option<(String, bool, i64)> {
        let oldest = self.rows.last()?;
        if self.requested_older_for.as_deref() == Some(oldest.id.as_str()) {
            return None;
        }
        self.requested_older_for = Some(oldest.id.clone());
        Some((oldest.id.clone(), oldest.from_me, oldest.ts))
    }

    /// Begin opening a chat (PERF-3 GUI-thread half): clear the held
    /// window and bump the generation, returning it for the matching
    /// `load_window`/`finish_open` pair. No store access: `chat` holds
    /// the raw `jid` until `finish_open` installs the canonical JID
    /// from the loaded window.
    pub fn begin_open(&mut self, jid: &str) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.chat = jid.to_string();
        self.starred_only = false;
        self.rows.clear();
        self.has_more = false;
        self.peer_typing = false;
        self.peer_online = false;
        self.peer_last_seen = 0;
        self.typists.clear();
        self.media_progress.clear();
        self.requested_older_for = None;
        self.loading = true;
        self.generation
    }

    /// Install a worker-loaded window (PERF-3): `false` and no change
    /// at all when `generation` is stale (a newer `begin_open`, an
    /// `open_starred`, or a `clear` already superseded it).
    pub fn finish_open(&mut self, generation: u64, window: LoadedWindow) -> bool {
        if generation != self.generation {
            return false;
        }
        self.chat = window.canon;
        self.rows = window.rows;
        self.has_more = window.has_more;
        self.recompute_breaks();
        self.loading = false;
        true
    }

    /// Open (or re-open) a chat synchronously: `begin_open` +
    /// [`load_window`] + `finish_open`. The Qt face loads on a reader
    /// thread instead (PERF-3); this wrapper stays for tests and the
    /// synchronous fallback.
    pub fn open(&mut self, conn: &Connection, jid: &str) {
        let generation = self.begin_open(jid);
        let window = load_window(conn, jid, &self.authed);
        let _ = self.finish_open(generation, window);
    }

    /// Open the starred list (Task 19 Starred page): all starred messages,
    /// newest first. No paging (capped at `STARRED_LIMIT`); refresh deltas
    /// re-read held rows in place.
    pub fn open_starred(&mut self, conn: &Connection) {
        // Supersede any in-flight chat load (PERF-3 generation): its
        // late result must not overwrite the starred list.
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.chat.clear();
        self.starred_only = true;
        self.rows.clear();
        self.peer_typing = false;
        self.peer_online = false;
        self.peer_last_seen = 0;
        self.typists.clear();
        self.media_progress.clear();
        self.requested_older_for = None;
        self.has_more = false;
        let rows = messages::starred_messages(conn, STARRED_LIMIT);
        self.rows = enrich_window(conn, &rows, &mut RowEnrichCache::default());
        self.recompute_breaks();
    }

    /// Recompute the M-I21 grouping flags over the held window:
    /// newest-first, so each row compares against index-1 (its newer
    /// neighbour, the row above in the BottomToTop timeline). Row 0
    /// always begins its day and group — the exact semantics the old
    /// QML `isDayBreak`/`isGroupBegin` computed side-effectfully.
    fn recompute_breaks(&mut self) {
        compute_breaks(&mut self.rows);
    }

    /// Re-read one held row from the store (Task 19 edits, revokes,
    /// reactions, stars): the row keeps its position, so exactly one
    /// `dataChanged` range covers it. Returns `None` when the id is not
    /// held or the store no longer holds it (the caller then drops the row
    /// via [`remove_row`]). Starred mode drops unstarred rows the same way.
    pub fn refresh_row(&mut self, conn: &Connection, msg_id: &str) -> Option<ModelOp> {
        let idx = self.rows.iter().position(|r| r.id == msg_id)? as i32;
        let chat = self.rows[idx as usize].chat.clone();
        let canon = chats::resolve_canonical(conn, &chat);
        let row = messages::message_by_id_canon(conn, &canon, msg_id)?;
        let view = MessageView::enrich(conn, &row);
        if self.starred_only && !view.starred {
            return None;
        }
        self.rows[idx as usize] = view;
        self.recompute_breaks();
        let op = ModelOp::DataChanged {
            first: idx,
            last: idx,
        };
        self.ops.push(op);
        Some(op)
    }

    /// Drop one held row (Task 19 delete-for-me): exactly one remove range.
    /// Returns `None` when the id is not held.
    pub fn remove_row(&mut self, msg_id: &str) -> Option<(i32, i32)> {
        let idx = self.rows.iter().position(|r| r.id == msg_id)? as i32;
        self.rows.remove(idx as usize);
        self.recompute_breaks();
        Some((idx, idx))
    }

    pub fn is_open_locked(&self, conn: &Connection) -> bool {
        !self.chat.is_empty()
            && Self::is_locked(conn, &self.chat)
            && !self.authed.contains(&self.chat)
    }

    fn known_ids(&self) -> HashSet<&str> {
        self.rows.iter().map(|r| r.id.as_str()).collect()
    }

    /// Plan the next older window without mutating (wrapper brackets commit).
    /// Already-held ids are filtered so redelivered batches never duplicate.
    pub fn plan_older(&self, conn: &Connection) -> Vec<MessageView> {
        if !self.has_more || self.rows.is_empty() {
            return Vec::new();
        }
        let before = self.rows.last().map(|r| r.ts).unwrap_or(i64::MAX);
        let known = self.known_ids();
        let page = messages::page_messages(conn, &self.chat, before, PAGE_SIZE);
        enrich_window(conn, &page, &mut RowEnrichCache::default())
            .into_iter()
            .filter(|r| !known.contains(r.id.as_str()))
            .collect()
    }

    /// Commit an older window; exactly one Qt primitive (or none).
    pub fn commit_older(&mut self, rows: Vec<MessageView>) -> Option<ModelOp> {
        if rows.is_empty() {
            self.has_more = false;
            return None;
        }
        // `page_messages` returns newest-first; appending keeps the order.
        let first = self.rows.len() as i32;
        self.rows.extend(rows);
        self.recompute_breaks();
        let last = self.rows.len() as i32 - 1;
        let op = ModelOp::BeginInsertRows { first, last };
        self.ops.push(op);
        Some(op)
    }

    /// Plan prepending the `n` newest rows (delta heads), minus known ids.
    pub fn plan_head(&self, conn: &Connection, n: usize) -> Vec<MessageView> {
        if self.chat.is_empty() || n == 0 {
            return Vec::new();
        }
        let known = self.known_ids();
        let page = messages::page_messages(conn, &self.chat, i64::MAX, n as i64);
        enrich_window(conn, &page, &mut RowEnrichCache::default())
            .into_iter()
            .filter(|r| !known.contains(r.id.as_str()))
            .collect()
    }

    /// Commit a head plan; exactly one insert pair (or none when redelivered).
    pub fn commit_head(&mut self, rows: Vec<MessageView>) -> Option<ModelOp> {
        if rows.is_empty() {
            return None;
        }
        let k = rows.len() as i32;
        let mut head = rows;
        head.append(&mut self.rows);
        self.rows = head;
        self.recompute_breaks();
        let op = ModelOp::BeginInsertRows {
            first: 0,
            last: k - 1,
        };
        self.ops.push(op);
        Some(op)
    }

    /// Re-resolve the sender avatar of every held row from `jid` (Task 5,
    /// F1b item 7.3); one `dataChanged` range when anything changed, so a
    /// finished picture fetch refreshes the visible senders without
    /// reopening the chat. Rows from other senders are untouched.
    pub fn refresh_avatars_for(&mut self, conn: &Connection, jid: &str) -> Option<ModelOp> {
        let mut changed: Option<(i32, i32)> = None;
        for (idx, row) in self.rows.iter_mut().enumerate() {
            if row.sender != jid && chats::resolve_canonical(conn, &row.sender) != jid {
                continue;
            }
            let canon = chats::resolve_canonical(conn, &row.sender);
            let url = crate::store::avatars::avatar_url_for(
                conn,
                crate::store::avatars::AvatarOwner::Contact,
                &canon,
            );
            if row.avatar_url != url {
                row.avatar_url = url;
                let i = idx as i32;
                changed = Some(match changed {
                    Some((a, b)) => (a.min(i), b.max(i)),
                    None => (i, i),
                });
            }
        }
        changed.map(|(first, last)| {
            let op = ModelOp::DataChanged { first, last };
            self.ops.push(op);
            op
        })
    }

    /// Fold the `receipts` table into row statuses; one `dataChanged` range.
    /// Own rows only (F1b item 7.3): ticks render fromMe-only, so inbound
    /// rows keep the `delivered` status intake stored.
    pub fn refresh_ticks(&mut self, conn: &Connection) -> Option<ModelOp> {
        // M-I17: scope the receipts read to the held own-row ids
        // (`msg_id IN (…)`, chunked) instead of the whole chat's
        // receipt table on every receipt event.
        let held: Vec<String> = self
            .rows
            .iter()
            .filter(|r| r.from_me)
            .map(|r| r.id.clone())
            .collect();
        let mut ranks: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        for chunk in held.chunks(500) {
            #[cfg(test)]
            crate::store::test_count_query();
            let marks = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT msg_id, kind FROM receipts WHERE chat = ?1 AND msg_id IN ({marks})"
            );
            let mut params: Vec<&dyn rusqlite::ToSql> = vec![&self.chat];
            for id in chunk {
                params.push(id);
            }
            if let Ok(mut q) = conn.prepare(&sql)
                && let Ok(list) = q.query_map(params.as_slice(), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
            {
                for row in list.flatten() {
                    let e = ranks.entry(row.0).or_insert(0);
                    *e = (*e).max(receipt_rank(&row.1));
                }
            }
        }
        let mut changed: Option<(i32, i32)> = None;
        for (idx, row) in self.rows.iter_mut().enumerate() {
            if !row.from_me {
                continue;
            }
            let Some(&rank) = ranks.get(&row.id) else {
                continue;
            };
            if row.status != "failed" && rank > status_rank(&row.status) {
                row.status = rank_to_status(rank).to_string();
                let i = idx as i32;
                changed = Some(match changed {
                    Some((a, b)) => (a.min(i), b.max(i)),
                    None => (i, i),
                });
            }
        }
        changed.map(|(first, last)| {
            let op = ModelOp::DataChanged { first, last };
            self.ops.push(op);
            op
        })
    }

    pub fn take_ops(&mut self) -> Vec<ModelOp> {
        std::mem::take(&mut self.ops)
    }

    /// Record one `MediaProgress` delta: rows carrying `media_id` tick.
    /// Completed transfers clear their entry on `MediaReady` (the row then
    /// exposes the cached `file://` URL instead of a stale 100%).
    pub fn apply_media_progress(
        &mut self,
        media_id: &str,
        received: u64,
        total: u64,
    ) -> Option<ModelOp> {
        self.media_progress
            .insert(media_id.to_string(), (received, total));
        self.media_rows(media_id)
    }

    /// Re-read cached URLs for every row carrying `media_id` (P2-1
    /// `MediaReady`) and drop its progress entry; one `dataChanged` range.
    pub fn apply_media_ready(&mut self, conn: &Connection, media_id: &str) -> Option<ModelOp> {
        self.media_progress.remove(media_id);
        let mut changed: Option<(i32, i32)> = None;
        for (idx, row) in self.rows.iter_mut().enumerate() {
            if row.media_id.as_deref() != Some(media_id) {
                continue;
            }
            row.refresh_media(conn);
            let i = idx as i32;
            changed = Some(match changed {
                Some((a, b)) => (a.min(i), b.max(i)),
                None => (i, i),
            });
        }
        changed.map(|(first, last)| {
            let op = ModelOp::DataChanged { first, last };
            self.ops.push(op);
            op
        })
    }

    /// Qt row range carrying `media_id` (one insert pair for progress ticks).
    fn media_rows(&mut self, media_id: &str) -> Option<ModelOp> {
        let mut changed: Option<(i32, i32)> = None;
        for (idx, row) in self.rows.iter().enumerate() {
            if row.media_id.as_deref() != Some(media_id) {
                continue;
            }
            let i = idx as i32;
            changed = Some(match changed {
                Some((a, b)) => (a.min(i), b.max(i)),
                None => (i, i),
            });
        }
        changed.map(|(first, last)| {
            let op = ModelOp::DataChanged { first, last };
            self.ops.push(op);
            op
        })
    }

    /// Integer percent for `cell(ROLE_MEDIA_PROGRESS)`, `-1` when untracked.
    fn media_percent(&self, media_id: Option<&str>) -> i64 {
        match media_id.and_then(|id| self.media_progress.get(id)) {
            Some((received, total)) => crate::backend::media::progress_percent(*received, *total),
            None => -1,
        }
    }

    pub fn cell(&self, idx: usize, role: i32) -> Cell {
        let Some(r) = self.rows.get(idx) else {
            return Cell::Text(String::new());
        };
        match role {
            ROLE_ID => Cell::Text(r.id.clone()),
            ROLE_SENDER => Cell::Text(r.sender.clone()),
            ROLE_FROM_ME => Cell::Bool(r.from_me),
            ROLE_TS => Cell::Int(r.ts),
            ROLE_KIND => Cell::Text(r.kind.clone()),
            ROLE_BODY => Cell::Text(r.body.clone()),
            ROLE_STATUS => Cell::Text(r.status.clone()),
            ROLE_TICKS => Cell::Int(status_rank(&r.status)),
            ROLE_MEDIA_ID => Cell::Text(r.media_id.clone().unwrap_or_default()),
            ROLE_QUOTED_ID => Cell::Text(r.quoted_id.clone().unwrap_or_default()),
            ROLE_SENDER_NAME => Cell::Text(r.sender_name.clone()),
            ROLE_AVATAR_URL => Cell::Text(r.avatar_url.clone()),
            ROLE_MEDIA_URL => Cell::Text(r.media_url.clone()),
            ROLE_THUMBNAIL => Cell::Text(r.thumbnail.clone()),
            ROLE_MEDIA_PROGRESS => Cell::Int(self.media_percent(r.media_id.as_deref())),
            ROLE_MEDIA_SIZE => Cell::Int(r.media_size),
            ROLE_MEDIA_DURATION => Cell::Int(r.media_duration),
            ROLE_EDITED => Cell::Bool(r.edited),
            ROLE_REVOKED => Cell::Bool(r.revoked),
            ROLE_STARRED => Cell::Bool(r.starred),
            ROLE_REACTIONS => Cell::List(r.reactions.clone()),
            ROLE_QUOTED_SENDER => Cell::Text(r.quoted_sender.clone()),
            ROLE_QUOTED_BODY => Cell::Text(r.quoted_body.clone()),
            ROLE_CHAT => Cell::Text(r.chat.clone()),
            ROLE_RICH_DATA => Cell::Text(r.rich_data.clone()),
            ROLE_ORDER_ID => Cell::Text(r.order_id.clone()),
            ROLE_ORDER_STATUS => Cell::Text(r.order_status.clone()),
            ROLE_DAY_BREAK => Cell::Bool(r.day_break),
            ROLE_GROUP_BEGIN => Cell::Bool(r.group_begin),
            ROLE_SERVER_ACK => Cell::Bool(r.status == "server_ack"),
            ROLE_PLAYED => Cell::Bool(r.status == "played"),
            ROLE_TICK_ICON => Cell::Text(tick_icon(&r.status).to_string()),
            ROLE_TICK_LABEL => Cell::Text(tick_label(&r.status).to_string()),
            ROLE_MEDIA_STATE => Cell::Text(
                media_state_for(
                    &r.status,
                    r.media_id.as_deref().is_some_and(|m| !m.is_empty()),
                    r.media_url.is_empty(),
                )
                .to_string(),
            ),
            ROLE_PINNED => Cell::Bool(r.pinned),
            ROLE_WAVEFORM => {
                Cell::Text(serde_json::to_string(&r.waveform).unwrap_or_else(|_| "[]".to_string()))
            }
            ROLE_ANIMATED => Cell::Bool(r.animated),
            _ => Cell::Text(String::new()),
        }
    }
}

/// Load one chat window on any thread (PERF-3): canonicalise, lock
/// check, head page (`PAGE_SIZE`), enrichment, grouping flags, and
/// the open-time mark-read command — everything the old synchronous
/// `MessageState::open` + `open_chat` tail computed, as `Send` data.
/// Pure over `conn`: run it on the reader thread with that thread's
/// own connection, never the GUI thread's.
pub fn load_window(conn: &Connection, jid: &str, authed: &HashSet<String>) -> LoadedWindow {
    let canon = chats::resolve_canonical(conn, jid);
    // One statement for both gate inputs (locked + unread): the same
    // count the old `is_locked` + mark-read pair spent on the lock.
    #[cfg(test)]
    crate::store::test_count_query();
    let (locked_db, unread): (bool, i64) = conn
        .query_row(
            "SELECT locked, unread FROM chats WHERE jid = ?1",
            [&canon],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((false, 0));
    let mark_read = mark_read_command_for(&canon, locked_db, unread);
    let locked = locked_db && !authed.contains(&canon);
    if locked {
        return LoadedWindow {
            canon,
            rows: Vec::new(),
            has_more: false,
            locked,
            mark_read,
        };
    }
    let page = messages::page_messages(conn, &canon, i64::MAX, PAGE_SIZE);
    let has_more = page.len() as i64 == PAGE_SIZE;
    let mut rows = enrich_window(conn, &page, &mut RowEnrichCache::default());
    compute_breaks(&mut rows);
    LoadedWindow {
        canon,
        rows,
        has_more,
        locked,
        mark_read,
    }
}

/// The mark-read command for an opened chat, or `None` when opening
/// must not clear anything (locked in the store, or nothing unread).
/// `i64::MAX` covers every inbound row (the actor filters by
/// `ts <= up_to_ts`).
fn mark_read_command_for(canon: &str, locked: bool, unread: i64) -> Option<Command> {
    if locked || unread <= 0 {
        return None;
    }
    Some(Command::MarkRead {
        chat: canon.to_string(),
        up_to_ts: i64::MAX,
    })
}

/// Build the send for the composer, or `None` when the body carries
/// nothing: blank sends never reach the hub (mirrors the notifier
/// `reply_command` rule). An empty `quoted_id` means no quote.
pub fn send_command(
    chat: &str,
    body: &str,
    quoted_id: &str,
    mentioned_csv: &str,
) -> Option<Command> {
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    Some(Command::SendText {
        req_id: next_req_id(),
        chat: chat.to_string(),
        body: body.to_string(),
        quoted_id: (!quoted_id.is_empty()).then(|| quoted_id.to_string()),
        mentioned_jids: mentioned_csv
            .split(',')
            .map(str::trim)
            .filter(|j| !j.is_empty())
            .map(str::to_string)
            .collect(),
    })
}

/// Composer send against an explicit hub (M-I14): `false` when the body
/// carries nothing or the hub drops the command, so QML only clears the
/// composer after a send the backend actually accepted.
pub fn try_send_text(
    h: &Hub,
    chat: &str,
    body: &str,
    quoted_id: &str,
    mentioned_csv: &str,
) -> bool {
    match send_command(chat, body, quoted_id, mentioned_csv) {
        Some(cmd) => send_or_report(h, cmd),
        None => false,
    }
}

/// Build the edit for one own message (Task 19; `req_id` from the shared
/// process-global counter, M-I13).
pub fn edit_command(chat: &str, target_id: &str, body: &str) -> Command {
    Command::EditMessage {
        req_id: next_req_id(),
        chat: chat.to_string(),
        target_id: target_id.to_string(),
        body: body.to_string(),
    }
}

/// Build the forward of `target_id` from `from_chat` to `to_chat`
/// (Task 19; `req_id` from the shared process-global counter, M-I13).
pub fn forward_command(to_chat: &str, from_chat: &str, target_id: &str) -> Command {
    Command::ForwardMessage {
        req_id: next_req_id(),
        to_chat: to_chat.to_string(),
        from_chat: from_chat.to_string(),
        target_id: target_id.to_string(),
    }
}

/// Build the on-demand download for one media id (M-C1), or `None` for
/// an empty id.
pub fn download_media_command(media_id: &str) -> Option<Command> {
    let media_id = media_id.trim();
    (!media_id.is_empty()).then(|| Command::DownloadMedia {
        media_id: media_id.to_string(),
    })
}

/// Build the view-once consume for one row (M-C1), or `None` when either
/// half of the row key is empty.
pub fn open_view_once_command(chat: &str, msg_id: &str) -> Option<Command> {
    (!chat.trim().is_empty() && !msg_id.trim().is_empty()).then(|| Command::ConsumeViewOnce {
        chat: chat.to_string(),
        msg_id: msg_id.to_string(),
    })
}

/// Build the retry of one failed outbound row (M-C1), or `None` when
/// either half of the row key is empty.
pub fn retry_message_command(chat: &str, msg_id: &str) -> Option<Command> {
    (!chat.trim().is_empty() && !msg_id.trim().is_empty()).then(|| Command::RetryMessage {
        chat: chat.to_string(),
        msg_id: msg_id.to_string(),
    })
}

/// Build the order-card fetch for one row (M-C1), or `None` when either
/// half of the row key is empty.
pub fn fetch_order_command(chat: &str, msg_id: &str) -> Option<Command> {
    (!chat.trim().is_empty() && !msg_id.trim().is_empty()).then(|| Command::FetchOrder {
        chat: chat.to_string(),
        msg_id: msg_id.to_string(),
    })
}

/// T39: pin/unpin one message.
pub fn pin_command(chat: &str, target_id: &str, pinned: bool) -> Command {
    Command::PinMessage {
        chat: chat.to_string(),
        target_id: target_id.to_string(),
        pinned,
    }
}

/// T39/W5: cast a poll vote.
pub fn vote_poll_command(chat: &str, poll_id: &str, option: &str) -> Command {
    Command::VotePoll {
        chat: chat.to_string(),
        poll_id: poll_id.to_string(),
        option: option.to_string(),
    }
}

/// T39/W5: RSVP (`extra_guests < 0` sends none).
pub fn respond_event_command(
    chat: &str,
    event_id: &str,
    response: &str,
    extra_guests: i32,
) -> Command {
    Command::RespondEvent {
        chat: chat.to_string(),
        event_id: event_id.to_string(),
        response: response.to_string(),
        extra_guests: (extra_guests >= 0).then_some(extra_guests),
    }
}

/// T39/W5: create a poll from comma-separated options.
pub fn create_poll_command(
    chat: &str,
    question: &str,
    options_csv: &str,
    selectable_count: u32,
) -> Option<Command> {
    let options: Vec<String> = options_csv
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    (!chat.trim().is_empty() && !question.trim().is_empty() && options.len() >= 2).then(|| {
        Command::CreatePoll {
            chat: chat.to_string(),
            question: question.trim().to_string(),
            options,
            selectable_count: selectable_count.max(1),
        }
    })
}

/// T39/W5: create an event (0 ms/coords = unset).
#[allow(clippy::too_many_arguments)]
pub fn create_event_command(
    chat: &str,
    name: &str,
    description: &str,
    start_ms: i64,
    end_ms: i64,
    location_name: &str,
    join_link: &str,
    lat: Option<f64>,
    lng: Option<f64>,
    scheduled_call: bool,
    extra_guests_allowed: bool,
) -> Option<Command> {
    (!chat.trim().is_empty() && !name.trim().is_empty()).then(|| Command::CreateEvent {
        chat: chat.to_string(),
        name: name.trim().to_string(),
        description: (!description.is_empty()).then(|| description.to_string()),
        start_ms: (start_ms > 0).then_some(start_ms),
        end_ms: (end_ms > 0).then_some(end_ms),
        location_name: (!location_name.is_empty()).then_some(location_name.to_string()),
        join_link: (!join_link.is_empty()).then_some(join_link.to_string()),
        lat,
        lng,
        scheduled_call: Some(scheduled_call),
        extra_guests_allowed: Some(extra_guests_allowed),
    })
}

/// T39/W5: send a static location (non-finite coords refused).
pub fn send_location_command(
    chat: &str,
    lat: f64,
    lng: f64,
    name: &str,
    address: &str,
) -> Option<Command> {
    (!chat.trim().is_empty() && lat.is_finite() && lng.is_finite()).then(|| Command::SendLocation {
        req_id: next_req_id(),
        chat: chat.to_string(),
        lat,
        lng,
        name: name.to_string(),
        address: address.to_string(),
    })
}

/// T39: ids in `chat` matching `query` (FTS search scoped to the chat).
pub fn search_in_chat(conn: &Connection, chat: &str, query: &str) -> Vec<String> {
    let canon = chats::resolve_canonical(conn, chat);
    messages::search_messages(conn, query)
        .into_iter()
        .filter(|r| r.chat == canon)
        .map(|r| r.id)
        .collect()
}

/// T56: global search JSON (`[{chat,id,snippet,sender,ts}]`).
pub fn global_search_json(
    conn: &Connection,
    query: &str,
    chat: &str,
    has_media: bool,
    limit: i64,
) -> String {
    let hits = messages::search_hits(conn, query, Some(chat), has_media, limit);
    serde_json::json!(
        hits.iter()
            .map(|h| serde_json::json!({
                "chat": h.chat, "id": h.id, "snippet": h.snippet, "sender": h.sender, "ts": h.ts
            }))
            .collect::<Vec<_>>()
    )
    .to_string()
}

/// T56 correction: pinned panel JSON (`[{chat,id,snippet,sender,ts}]`,
/// same shape as search hits so the overlay jumps identically). Rows
/// come from the store `pinned_messages` (30-day cap at `now_ts`);
/// locked chats are dropped like in `search_hits`.
pub fn pinned_json(conn: &Connection, limit: i64, now_ts: i64) -> String {
    let is_locked = |jid: &str| -> bool {
        conn.query_row("SELECT locked FROM chats WHERE jid = ?1", [jid], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0)
            != 0
    };
    let rows = messages::pinned_messages(conn, limit.clamp(1, 200), now_ts);
    serde_json::json!(
        rows.iter()
            .filter(|r| !is_locked(&r.chat))
            .map(|r| serde_json::json!({
                "chat": r.chat, "id": r.id, "snippet": r.body,
                "sender": crate::store::names::resolve_sender_name(conn, &r.sender),
                "ts": r.ts,
            }))
            .collect::<Vec<_>>()
    )
    .to_string()
}

/// T56: global gallery JSON (`[{msgId,chat,kind,mediaUrl,caption,senderName,tsMs}]`).
pub fn global_media_json(conn: &Connection, filter: &str, limit: i64) -> String {
    let rows = messages::global_media_messages(conn, messages::MediaFilter::parse(filter), limit);
    serde_json::json!(
        rows.iter()
            .map(|row| {
                let v = MessageView::enrich(conn, row);
                serde_json::json!({
                    "msgId": row.id, "chat": row.chat, "kind": row.kind, "mediaUrl": v.media_url,
                    "caption": row.body,
                    "senderName": crate::store::names::resolve_sender_name(conn, &row.sender),
                    "tsMs": row.ts.saturating_mul(1000),
                })
            })
            .collect::<Vec<_>>()
    )
    .to_string()
}

/// T56: per-chat extracted links JSON (`[{chat,id,link,ts}]`, locked excluded).
pub fn chat_links_json(conn: &Connection, chat: &str, limit: i64) -> String {
    let canon = chats::resolve_canonical(conn, chat);
    let locked = conn
        .query_row("SELECT locked FROM chats WHERE jid = ?1", [&canon], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0);
    if locked != 0 {
        return "[]".to_string();
    }
    let rows = messages::page_messages(conn, &canon, i64::MAX, limit.clamp(1, 500));
    let mut out = Vec::new();
    for row in &rows {
        for link in messages::extract_links(&row.body) {
            out.push(
                serde_json::json!({"chat": row.chat, "id": row.id, "link": link, "ts": row.ts}),
            );
        }
    }
    serde_json::Value::Array(out).to_string()
}

/// T46 remainder: per-reactor reaction detail JSON
/// (`[{reactor, emoji, ts}]`, oldest first) for the who-reacted
/// sheet. The store keeps one row per reactor, so this is a read.
pub fn reactions_detail_json(conn: &Connection, chat: &str, msg_id: &str) -> String {
    let rows: Vec<serde_json::Value> = messages::reactions_detail(conn, chat, msg_id)
        .into_iter()
        .map(|(reactor, emoji, ts)| serde_json::json!({"reactor": reactor, "emoji": emoji, "ts": ts}))
        .collect();
    serde_json::Value::Array(rows).to_string()
}

/// T46 remainder: event guest list JSON
/// (`[{participant, response, ts}]`, oldest first) over the same
/// `event_responses` rows the RSVP counts aggregate.
pub fn event_guests_json(conn: &Connection, chat: &str, event_id: &str) -> String {
    let rows: Vec<serde_json::Value> = messages::event_guests(conn, chat, event_id)
        .into_iter()
        .map(|(participant, response, ts)| {
            serde_json::json!({"participant": participant, "response": response, "ts": ts})
        })
        .collect();
    serde_json::Value::Array(rows).to_string()
}

/// T51: gallery JSON for one chat (`[{msgId, kind, mediaUrl,
/// caption, senderName, tsMs}]`, newest first, view-once excluded,
/// uncached rows without a local URL skipped).
pub fn chat_media_json(conn: &Connection, chat: &str) -> String {
    let rows: Vec<serde_json::Value> = messages::media_messages(conn, chat, 100)
        .iter()
        .filter_map(|row| {
            let v = MessageView::enrich(conn, row);
            if v.media_url.is_empty() {
                return None;
            }
            Some(serde_json::json!({
                "msgId": row.id,
                "kind": row.kind,
                "mediaUrl": v.media_url,
                "caption": row.body,
                "senderName": crate::store::names::resolve_sender_name(conn, &row.sender),
                "tsMs": row.ts.saturating_mul(1000),
            }))
        })
        .collect();
    serde_json::Value::Array(rows).to_string()
}

/// T51: anti-traversal download name (WN `safe_name` pattern): only
/// the final path component survives, unsafe bytes become `_`,
/// leading dots are stripped, empty falls back to `media`.
pub fn safe_download_name(file_url: &str) -> Option<String> {
    let path = file_url_to_path(file_url)?;
    let name = std::path::Path::new(&path)
        .file_name()?
        .to_string_lossy()
        .to_string();
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_start_matches('.');
    if cleaned.is_empty() {
        Some("media".to_string())
    } else {
        Some(cleaned.to_string())
    }
}

/// T51: copy a cached media file into `dir` under its safe name;
/// returns the saved file name on success.
pub fn save_media_to_downloads_in(file_url: &str, dir: &std::path::Path) -> Option<String> {
    let src = file_url_to_path(file_url)?;
    let name = safe_download_name(file_url)?;
    std::fs::create_dir_all(dir).ok()?;
    std::fs::copy(&src, dir.join(&name)).ok()?;
    Some(name)
}

/// The user's Downloads directory (XDG_DOWNLOAD_DIR, else
/// `~/Downloads`).
pub fn downloads_dir() -> Option<std::path::PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_DOWNLOAD_DIR")
        && !xdg.trim().is_empty()
    {
        return Some(std::path::PathBuf::from(xdg));
    }
    let home = std::env::var("HOME").ok()?;
    Some(std::path::PathBuf::from(home).join("Downloads"))
}

/// T39: view-once payload JSON for the viewer, read WITHOUT consuming
/// the row (the consume lands when the viewer closes). `None` once the
/// row was opened (body/media cleared) or is not view-once.
pub fn view_once_payload_json(conn: &Connection, chat: &str, msg_id: &str) -> Option<String> {
    let canon = chats::resolve_canonical(conn, chat);
    let row = messages::message_by_id_canon(conn, &canon, msg_id)?;
    if !row.view_once {
        return None;
    }
    let media_id = row.media_id.clone().unwrap_or_default();
    if row.body.is_empty() && media_id.is_empty() {
        return None;
    }
    let v = MessageView::enrich(conn, &row);
    Some(
        serde_json::json!({
            "id": row.id,
            "kind": row.kind,
            "mediaId": media_id,
            "mediaUrl": v.media_url,
            "body": row.body,
        })
        .to_string(),
    )
}

/// Decode a QML `file://` URL to a local path (M-C1): percent-decoded,
/// absolute. Non-file URLs (http:, data:, bare paths) build nothing —
/// the picker only ever hands us local files.
fn file_url_to_path(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("file://")?;
    if rest.is_empty() {
        return None;
    }
    // `file:///abs/path` is already absolute; the two-slash form
    // (`file://tmp/x`) collapses to the same absolute path.
    let raw = if rest.starts_with('/') {
        rest.to_string()
    } else {
        format!("/{rest}")
    };
    let path = percent_decode(&raw);
    (!path.trim().is_empty()).then_some(path)
}

/// Percent-decode one URL path segment string (`%XX` bytes; invalid
/// escapes ride through literally).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Content type for a picked file, from its extension (M-C1: the
/// `sendMedia` invokable carries no mime argument, so the bridge derives
/// it). Unknown extensions ride as octet-stream; the backend stat+cap
/// still gates the upload.
fn mime_for_path(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "3gp" => "video/3gpp",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// Build the media send for a picked file (M-C1): upload + send in one
/// backend command. `file_url` must be a local `file://` URL; anything
/// else (http:, empty, blank chat/kind) builds nothing.
pub fn send_media_command(
    chat: &str,
    kind: &str,
    file_url: &str,
    caption: &str,
    view_once: bool,
) -> Option<Command> {
    if chat.trim().is_empty() || kind.trim().is_empty() {
        return None;
    }
    let path = file_url_to_path(file_url)?;
    Some(Command::SendMedia {
        req_id: next_req_id(),
        chat: chat.to_string(),
        mime: mime_for_path(&path).to_string(),
        path,
        kind: kind.to_string(),
        caption: caption.to_string(),
        view_once,
    })
}

/// T48: build the typing-out command for `chat`; a blank chat
/// builds nothing (the composer renews frequently and must stay
/// silent instead of surfacing failures).
pub fn typing_out_command(chat: &str, typing: bool) -> Option<Command> {
    (!chat.trim().is_empty()).then(|| Command::SetTyping {
        chat: chat.to_string(),
        typing,
    })
}

/// T49: build the voice-note send for a captured PCM WAV file URL;
/// non-file URLs and blank chats build nothing.
pub fn send_voice_note_command(chat: &str, file_url: &str) -> Option<Command> {
    if chat.trim().is_empty() {
        return None;
    }
    let path = file_url_to_path(file_url)?;
    Some(Command::SendVoiceNote {
        req_id: next_req_id(),
        chat: chat.to_string(),
        path,
    })
}

/// Build the mark-read for an opened chat, or `None` when opening must not
/// clear anything: unknown chats, chats with nothing unread, and locked
/// chats (opening never loads their rows) stay silent. `i64::MAX` covers
/// every inbound row (the actor filters by `ts <= up_to_ts`).
pub fn open_mark_read_command(conn: &Connection, jid: &str) -> Option<Command> {
    let canon = chats::resolve_canonical(conn, jid);
    let (unread, locked): (i64, bool) = conn
        .query_row(
            "SELECT unread, locked FROM chats WHERE jid = ?1",
            [&canon],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()?;
    mark_read_command_for(&canon, locked, unread)
}

/// Build the presence subscription for an opened chat (M-I5), or `None`
/// for a blank chat. The caller passes the canonical chat the state
/// opened, so no store round-trip is needed here.
pub fn presence_command(chat: &str) -> Option<Command> {
    (!chat.trim().is_empty()).then(|| Command::SubscribePresence {
        chat: chat.to_string(),
    })
}

// Qt face: notes §B/§E, same shape as `chat_list_model`.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        type QAbstractListModel;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QString, chat_jid)]
        #[qproperty(bool, has_more)]
        #[qproperty(bool, peer_typing)]
        #[qproperty(bool, peer_online)]
        #[qproperty(i64, peer_last_seen)]
        /// T44 typing summary for the open chat (see `typing_summary`).
        #[qproperty(QString, typing_names)]
        #[qproperty(QString, typing_kind)]
        #[qproperty(i32, typing_count)]
        #[qproperty(bool, locked)]
        #[qproperty(bool, loading)]
        type MessageModel = super::MessageModelRust;

        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut MessageModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut MessageModel>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut MessageModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut MessageModel>);
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut MessageModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut MessageModel>);
        #[inherit]
        #[cxx_name = "index"]
        unsafe fn index(
            self: &MessageModel,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;
        #[inherit]
        #[cxx_name = "dataChanged"]
        unsafe fn data_changed(
            self: Pin<&mut MessageModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
        );

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &MessageModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &MessageModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &MessageModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_name = "openDatabase"]
        fn open_database(self: Pin<&mut MessageModel>, path: &QString, key_hex: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "openChat"]
        fn open_chat(self: Pin<&mut MessageModel>, jid: &QString);
        /// Composer send (F1b; F1c calls `timelineModel.sendText(...)`):
        /// blank bodies are ignored, otherwise one `Command::SendText`.
        /// Returns false when nothing was dispatched (blank body or a
        /// dropped hub send, M-I14) so QML keeps the composer text.
        #[qinvokable]
        #[cxx_name = "sendText"]
        fn send_text(
            self: Pin<&mut MessageModel>,
            chat_jid: &QString,
            body: &QString,
            quoted_id: &QString,
            mentioned_jids: &QString,
        ) -> bool;
        /// Mark `chat` read up to the newest row (F1b).
        #[qinvokable]
        #[cxx_name = "markChatRead"]
        fn mark_chat_read(self: Pin<&mut MessageModel>, chat_jid: &QString);
        #[qinvokable]
        #[cxx_name = "loadOlder"]
        fn load_older(self: Pin<&mut MessageModel>);
        #[qinvokable]
        #[cxx_name = "unlockChat"]
        fn unlock_chat(self: Pin<&mut MessageModel>, jid: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "refreshNow"]
        fn refresh_now(self: Pin<&mut MessageModel>);
        /// Task 19: load all starred messages (newest first) for the
        /// Starred page. Refresh deltas re-read held rows in place.
        #[qinvokable]
        #[cxx_name = "openStarred"]
        fn open_starred(self: Pin<&mut MessageModel>);
        /// Task 19 outgoing ops: each sends one `Command` to the backend
        /// (the store moves only after the phone accepts it).
        #[qinvokable]
        #[cxx_name = "editMessage"]
        fn edit_message(
            self: &MessageModel,
            chat_jid: &QString,
            target_id: &QString,
            body: &QString,
        );
        #[qinvokable]
        #[cxx_name = "revokeMessage"]
        fn revoke_message(self: &MessageModel, chat_jid: &QString, target_id: &QString);
        #[qinvokable]
        #[cxx_name = "deleteMessageForMe"]
        fn delete_message_for_me(self: &MessageModel, chat_jid: &QString, target_id: &QString);
        #[qinvokable]
        #[cxx_name = "reactToMessage"]
        fn react_to_message(
            self: &MessageModel,
            chat_jid: &QString,
            target_id: &QString,
            emoji: &QString,
        );
        #[qinvokable]
        #[cxx_name = "starMessage"]
        fn star_message(
            self: &MessageModel,
            chat_jid: &QString,
            target_id: &QString,
            starred: bool,
        );
        #[qinvokable]
        #[cxx_name = "forwardMessage"]
        fn forward_message(
            self: &MessageModel,
            to_chat_jid: &QString,
            from_chat_jid: &QString,
            target_id: &QString,
        ) -> bool;
        /// M-C1 (F5c→F5d contract): media/retry/view-once/order sends.
        /// Each returns the hub result; a refused build (blank ids, a
        /// non-file URL) reports through the shared error surface and
        /// returns false without enqueueing anything.
        #[qinvokable]
        #[cxx_name = "downloadMedia"]
        fn download_media(self: &MessageModel, media_id: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "sendMedia"]
        fn send_media(
            self: &MessageModel,
            chat_jid: &QString,
            kind: &QString,
            file_url: &QString,
            caption: &QString,
            view_once: bool,
        ) -> bool;
        /// T48: typing-out for the open chat (`true` = composing;
        /// the actor auto-pauses after 2.5 s). Blank chat builds
        /// nothing and stays silent (renewals are frequent).
        #[qinvokable]
        #[cxx_name = "setTypingOut"]
        fn set_typing_out(self: &MessageModel, chat_jid: &QString, typing: bool) -> bool;
        /// T49: send a captured voice note (PCM WAV file URL) as PTT.
        #[qinvokable]
        #[cxx_name = "sendVoiceNote"]
        fn send_voice_note(self: &MessageModel, chat_jid: &QString, file_url: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "openViewOnce"]
        fn open_view_once(
            self: Pin<&mut MessageModel>,
            chat_jid: &QString,
            msg_id: &QString,
        ) -> QString;
        #[qinvokable]
        #[cxx_name = "consumeViewOnce"]
        fn consume_view_once(self: &MessageModel, chat_jid: &QString, msg_id: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "pinMessage"]
        fn pin_message(
            self: &MessageModel,
            chat_jid: &QString,
            target_id: &QString,
            pinned: bool,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "votePoll"]
        fn vote_poll(
            self: &MessageModel,
            chat_jid: &QString,
            poll_id: &QString,
            option: &QString,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "respondEvent"]
        fn respond_event(
            self: &MessageModel,
            chat_jid: &QString,
            event_id: &QString,
            response: &QString,
            extra_guests: i32,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "createPoll"]
        fn create_poll(
            self: &MessageModel,
            chat_jid: &QString,
            question: &QString,
            options_csv: &QString,
            selectable_count: i32,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "sendLocation"]
        fn send_location(
            self: &MessageModel,
            chat_jid: &QString,
            lat: f64,
            lng: f64,
            name: &QString,
            address: &QString,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "playAudio"]
        fn play_audio(self: Pin<&mut MessageModel>, media_id: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "pauseAudio"]
        fn pause_audio(self: Pin<&mut MessageModel>, media_id: &QString);
        #[qinvokable]
        #[cxx_name = "setAudioRate"]
        fn set_audio_rate(self: Pin<&mut MessageModel>, percent: i32);
        /// T47: emit the played receipt for a voice note the user
        /// actually played (bridge guards blank ids; backend dedupes
        /// and excludes view-once, D9).
        #[qinvokable]
        #[cxx_name = "markPlayed"]
        fn mark_played(self: Pin<&mut MessageModel>, chat_jid: &QString, msg_id: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "searchInChat"]
        fn search_in_chat(
            self: Pin<&mut MessageModel>,
            chat_jid: &QString,
            query: &QString,
        ) -> QString;
        #[qinvokable]
        #[cxx_name = "jumpToId"]
        fn jump_to_id(self: Pin<&mut MessageModel>, msg_id: &QString) -> i32;
        /// T56: global FTS search JSON (`[]` without an open database).
        #[qinvokable]
        #[cxx_name = "globalSearch"]
        fn global_search(
            self: Pin<&mut MessageModel>,
            query: &QString,
            chat_jid: &QString,
            has_media: bool,
            limit: i32,
        ) -> QString;
        /// T56 correction: pinned panel JSON (`[]` without a db).
        #[qinvokable]
        #[cxx_name = "globalPinned"]
        fn global_pinned(self: Pin<&mut MessageModel>, limit: i32) -> QString;
        /// T56: global media gallery JSON (`[]` without a db).
        #[qinvokable]
        #[cxx_name = "globalMedia"]
        fn global_media(self: Pin<&mut MessageModel>, filter: &QString, limit: i32) -> QString;
        /// T56: per-chat extracted-links JSON (`[]` without a db).
        #[qinvokable]
        #[cxx_name = "chatLinks"]
        fn chat_links(self: Pin<&mut MessageModel>, chat_jid: &QString, limit: i32) -> QString;
        /// T46 remainder: per-reactor reaction detail JSON for the
        /// who-reacted sheet (`[]` without an open database).
        #[qinvokable]
        #[cxx_name = "reactionDetail"]
        fn reaction_detail(
            self: Pin<&mut MessageModel>,
            chat_jid: &QString,
            msg_id: &QString,
        ) -> QString;
        /// T46 remainder: event guest list JSON for the RSVP sheet
        /// (`[]` without an open database).
        #[qinvokable]
        #[cxx_name = "eventGuests"]
        fn event_guests(
            self: Pin<&mut MessageModel>,
            chat_jid: &QString,
            event_msg_id: &QString,
        ) -> QString;
        /// T51: gallery JSON for the open chat (`[]` without a db).
        #[qinvokable]
        #[cxx_name = "chatMedia"]
        fn chat_media(self: Pin<&mut MessageModel>, chat_jid: &QString) -> QString;
        /// T51: copy a cached file into Downloads under a safe name;
        /// returns the saved name, or "" on failure.
        #[qinvokable]
        #[cxx_name = "saveMediaToDownloads"]
        fn save_media_to_downloads(self: &MessageModel, file_url: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "retryMessage"]
        fn retry_message(self: &MessageModel, chat_jid: &QString, msg_id: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "fetchOrder"]
        fn fetch_order(self: &MessageModel, chat_jid: &QString, msg_id: &QString) -> bool;

        /// PERF-3: the reader thread's window for the latest `openChat`
        /// has been installed (`loading` flipped false first). QML
        /// positions the timeline here instead of right after the call.
        #[qsignal]
        #[cxx_name = "chatLoaded"]
        fn chat_loaded(self: Pin<&mut MessageModel>);
    }

    impl cxx_qt::Threading for MessageModel {}
    impl cxx_qt::Initialize for MessageModel {}
}

pub struct MessageModelRust {
    chat_jid: QString,
    has_more: bool,
    peer_typing: bool,
    peer_online: bool,
    peer_last_seen: i64,
    typing_names: QString,
    typing_kind: QString,
    typing_count: i32,
    locked: bool,
    /// PERF-3: mirrored from `state.loading()` by `sync_props`; QML
    /// reads it verbatim like the sibling snake_case properties.
    loading: bool,
    /// PERF-3: sender half of the lazily-started reader thread's
    /// channel; `None` until the first `openChat` spawns it (the
    /// thread exits when this sender drops with the model).
    reader_tx: Option<std::sync::mpsc::Sender<LoadRequest>>,
    state: MessageState,
    /// Lazily-opened, reused handle: `open_p1` (key KDF + migrations) runs
    /// once, not on every flush/open/load (F1b item 7.1).
    db: CachedConn,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for MessageModelRust {
    fn default() -> Self {
        Self {
            chat_jid: QString::default(),
            has_more: false,
            peer_typing: false,
            peer_online: false,
            peer_last_seen: 0,
            typing_names: QString::default(),
            typing_kind: QString::default(),
            typing_count: 0,
            locked: false,
            loading: false,
            reader_tx: None,
            state: MessageState::new(),
            db: CachedConn::new(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl qobject::MessageModel {
    /// Raw cached handle for one call sequence. SAFETY (all uses below):
    /// the handle is only replaced by `db.set` (`open_database`,
    /// `try_auto_open`) or dropped by `db.clear` (`forget_db`); no method
    /// holding the derived `&Connection` calls those before it is done.
    fn db_ptr(mut self: Pin<&mut Self>) -> Option<*const Connection> {
        self.as_mut().rust_mut().db.ptr()
    }

    fn sync_props(mut self: Pin<&mut Self>) {
        let (has_more, typing, chat, loading, online, last_seen, t_names, t_kind, t_count) = {
            let st = &self.as_mut().rust_mut().state;
            let (n, k, c) = st.typing_summary(super::chat_list_model::now_secs());
            (
                st.has_more(),
                st.peer_typing(),
                st.chat().to_string(),
                st.loading(),
                st.peer_online(),
                st.peer_last_seen(),
                n,
                k,
                c,
            )
        };
        self.as_mut().set_has_more(has_more);
        self.as_mut().set_peer_typing(typing);
        self.as_mut().set_peer_online(online);
        self.as_mut().set_peer_last_seen(last_seen);
        self.as_mut().set_typing_names(QString::from(&t_names));
        self.as_mut().set_typing_kind(QString::from(&t_kind));
        self.as_mut().set_typing_count(t_count);
        self.as_mut().set_loading(loading);
        self.as_mut().set_chat_jid(QString::from(&chat));
        let locked = match self.as_mut().db_ptr() {
            // SAFETY: `ptr` is this model's cached handle; `is_open_locked`
            // never calls `db.set`/`db.clear`.
            Some(ptr) => {
                let conn: &Connection = unsafe { &*ptr };
                self.as_mut().rust_mut().state.is_open_locked(conn)
            }
            None => false,
        };
        self.as_mut().set_locked(locked);
    }

    fn emit_data_changed(mut self: Pin<&mut Self>, first: i32, last: i32) {
        let invalid = QModelIndex::default();
        unsafe {
            let top = self.as_mut().index(first, 0, &invalid);
            let bottom = self.as_mut().index(last, 0, &invalid);
            self.as_mut().data_changed(&top, &bottom);
        }
    }

    /// Apply one Task 19 row mutation: re-read the held row in place, or
    /// drop it when the store no longer holds it (delete-for-me) or it left
    /// the starred list. Exactly one Qt primitive (or none).
    fn apply_message_changed(mut self: Pin<&mut Self>, conn: &Connection, msg_id: &str) {
        let op = self.as_mut().rust_mut().state.refresh_row(conn, msg_id);
        let _ = self.as_mut().rust_mut().state.take_ops();
        if let Some(ModelOp::DataChanged { first, last }) = op {
            self.as_mut().emit_data_changed(first, last);
            return;
        }
        let Some((first, last)) = self.as_mut().rust_mut().state.remove_row(msg_id) else {
            return;
        };
        let invalid = QModelIndex::default();
        unsafe {
            self.as_mut().begin_remove_rows(&invalid, first, last);
        }
        unsafe {
            self.as_mut().end_remove_rows();
        }
    }

    /// Apply one backlog event (plan → begin → commit → end for inserts).
    fn apply_one(mut self: Pin<&mut Self>, conn: &Connection, ev: &DomainEvent) {
        let (open, starred_only) = {
            let st = &self.as_mut().rust_mut().state;
            (st.chat().to_string(), st.is_starred_only())
        };
        // Starred mode spans chats (its state chat is empty); timeline mode
        // needs an open chat.
        if open.is_empty() && !starred_only {
            return;
        }
        match ev {
            // Task 19: in-place row mutation — re-read the row (or drop it
            // when the store no longer holds it, e.g. delete-for-me, or when
            // it left the starred list). Starred mode refreshes any chat.
            DomainEvent::Delta(ModelDelta::MessageChanged { chat, msg_id })
                if starred_only || *chat == open =>
            {
                self.as_mut().apply_message_changed(conn, msg_id);
            }
            DomainEvent::MessageStarred { msg_id, .. }
            | DomainEvent::MessageDeleted { msg_id, .. } => {
                self.as_mut().apply_message_changed(conn, msg_id);
            }
            DomainEvent::Delta(ModelDelta::MessagesInserted { chat, rows }) => {
                if *chat != open {
                    return;
                }
                let plan = self.as_mut().rust_mut().state.plan_head(conn, *rows);
                if plan.is_empty() {
                    return;
                }
                let invalid = QModelIndex::default();
                let last = plan.len() as i32 - 1;
                unsafe {
                    self.as_mut().begin_insert_rows(&invalid, 0, last);
                }
                let op = self.as_mut().rust_mut().state.commit_head(plan);
                debug_assert!(matches!(op, Some(ModelOp::BeginInsertRows { .. })));
                let _ = self.as_mut().rust_mut().state.take_ops();
                unsafe {
                    self.as_mut().end_insert_rows();
                }
            }
            DomainEvent::MessageReceived { messages } => {
                let n = messages.iter().filter(|m| m.chat == open).count();
                if n == 0 {
                    return;
                }
                let plan = self.as_mut().rust_mut().state.plan_head(conn, n);
                if plan.is_empty() {
                    return;
                }
                let invalid = QModelIndex::default();
                let last = plan.len() as i32 - 1;
                unsafe {
                    self.as_mut().begin_insert_rows(&invalid, 0, last);
                }
                let _ = self.as_mut().rust_mut().state.commit_head(plan);
                let _ = self.as_mut().rust_mut().state.take_ops();
                unsafe {
                    self.as_mut().end_insert_rows();
                }
            }
            DomainEvent::Delta(ModelDelta::AvatarChanged { jid }) => {
                let op = self
                    .as_mut()
                    .rust_mut()
                    .state
                    .refresh_avatars_for(conn, jid);
                let _ = self.as_mut().rust_mut().state.take_ops();
                if let Some(ModelOp::DataChanged { first, last }) = op {
                    self.as_mut().emit_data_changed(first, last);
                }
            }
            DomainEvent::Delta(ModelDelta::MediaProgress {
                media_id,
                received,
                total,
            }) => {
                let op = self
                    .as_mut()
                    .rust_mut()
                    .state
                    .apply_media_progress(media_id, *received, *total);
                let _ = self.as_mut().rust_mut().state.take_ops();
                if let Some(ModelOp::DataChanged { first, last }) = op {
                    self.as_mut().emit_data_changed(first, last);
                }
            }
            // Task 34: fetched order detail rewrote the row blob; refresh
            // it in place (never drop the row).
            DomainEvent::Delta(ModelDelta::OrderReady { chat, msg_id })
                if starred_only || *chat == open =>
            {
                let op = self.as_mut().rust_mut().state.refresh_row(conn, msg_id);
                let _ = self.as_mut().rust_mut().state.take_ops();
                if let Some(ModelOp::DataChanged { first, last }) = op {
                    self.as_mut().emit_data_changed(first, last);
                }
            }
            DomainEvent::Delta(ModelDelta::MediaReady { media_id }) => {
                let op = self
                    .as_mut()
                    .rust_mut()
                    .state
                    .apply_media_ready(conn, media_id);
                let _ = self.as_mut().rust_mut().state.take_ops();
                if let Some(ModelOp::DataChanged { first, last }) = op {
                    self.as_mut().emit_data_changed(first, last);
                }
            }
            DomainEvent::Delta(ModelDelta::ReceiptChanged { .. })
            | DomainEvent::ReceiptChanged { .. }
                if chat_or_first(ev) == open =>
            {
                let op = self.as_mut().rust_mut().state.refresh_ticks(conn);
                let _ = self.as_mut().rust_mut().state.take_ops();
                if let Some(ModelOp::DataChanged { first, last }) = op {
                    self.as_mut().emit_data_changed(first, last);
                }
            }
            DomainEvent::PresenceChanged {
                jid,
                online,
                last_seen,
            } => {
                // T41: live presence for the open chat (header subtitle);
                // events for other chats belong to the roster dot.
                let applied = self
                    .as_mut()
                    .rust_mut()
                    .state
                    .apply_peer_presence(jid, *online, *last_seen);
                if applied {
                    let (on, seen) = {
                        let st = &self.as_mut().rust_mut().state;
                        (st.peer_online(), st.peer_last_seen())
                    };
                    self.as_mut().set_peer_online(on);
                    self.as_mut().set_peer_last_seen(seen);
                }
            }
            DomainEvent::ChatPresenceChanged { chat, state } => {
                if *chat != open {
                    return;
                }
                // T44: the unified TypingState feeds the registry; the
                // bool plus names/kind/count summary drive the bubble.
                let now = super::chat_list_model::now_secs();
                self.as_mut()
                    .rust_mut()
                    .state
                    .apply_typing(state.as_ref(), now);
                let ((n, k, c), typing) = {
                    let st = &self.as_mut().rust_mut().state;
                    (st.typing_summary(now), st.peer_typing())
                };
                self.as_mut().set_peer_typing(typing);
                self.as_mut().set_typing_names(QString::from(&n));
                self.as_mut().set_typing_kind(QString::from(&k));
                self.as_mut().set_typing_count(c);
            }
            _ => {}
        }
    }

    /// Claim the actor-published database when this model has none yet
    /// (mirrors `ChatListModel::try_auto_open`; explicit `openDatabase`
    /// calls always win). No reload here: rows load on `openChat`.
    fn try_auto_open(mut self: Pin<&mut Self>) -> bool {
        if self.as_mut().rust_mut().db.is_configured() {
            return false;
        }
        let Some((path, key)) = crate::store::active_db::active_db() else {
            return false;
        };
        self.as_mut()
            .rust_mut()
            .db
            .set(&path.to_string_lossy(), &key);
        if self.as_mut().db_ptr().is_none() {
            self.as_mut().rust_mut().db.clear();
            return false;
        }
        true
    }

    /// Forget the database (logout/account wipe) and empty the timeline.
    fn forget_db(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().db.clear();
        let empty = {
            let st = &self.as_mut().rust_mut().state;
            st.rows().is_empty() && st.chat().is_empty()
        };
        if empty {
            return;
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.clear();
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().sync_props();
    }

    fn flush_backlog(mut self: Pin<&mut Self>) {
        self.as_mut().try_auto_open();
        // PERF-3: while a chat window loads on the reader thread,
        // timeline events stay queued — applying them to the empty
        // pre-load rows would lose or duplicate them. Logout and
        // needs-onboarding still act immediately (and `clear` bumps
        // the generation, dropping the in-flight result).
        {
            let rust = self.as_mut().rust_mut();
            let held = rust.backlog.lock().unwrap_or_else(|e| e.into_inner());
            if backlog_must_hold(rust.state.loading(), &held) {
                return;
            }
        }
        let events = self
            .as_mut()
            .rust_mut()
            .backlog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect::<Vec<_>>();
        if events.is_empty() {
            return;
        }
        if events.iter().any(|ev| {
            matches!(
                ev,
                DomainEvent::LoggedOut { .. } | DomainEvent::NeedsOnboarding
            )
        }) {
            self.as_mut().forget_db();
            return;
        }
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; the apply path
        // never calls `db.set`/`db.clear` (only `forget_db` does, and it
        // already returned above).
        let conn: &Connection = unsafe { &*ptr };
        for ev in &events {
            self.as_mut().apply_one(conn, ev);
        }
        self.as_mut().sync_props();
    }

    fn open_database(mut self: Pin<&mut Self>, path: &QString, key_hex: &QString) -> bool {
        self.as_mut()
            .rust_mut()
            .db
            .set(&path.to_string(), &key_hex.to_string());
        self.as_mut().db_ptr().is_some()
    }

    fn open_chat(mut self: Pin<&mut Self>, jid: &QString) {
        self.as_mut().flush_backlog();
        let jid = jid.to_string();
        // The reader thread opens its own connection at the configured
        // (path, key); reading the strings is not a store access. An
        // unconfigured database keeps today's behaviour (no-op).
        let (path, key_hex) = {
            let db = &self.as_mut().rust_mut().db;
            (db.path().to_string(), db.key_hex().to_string())
        };
        if path.is_empty() {
            log_timeline_fallback_once(
                "timeline: openChat with no database configured; chat not opened",
            );
            return;
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        let generation = self.as_mut().rust_mut().state.begin_open(&jid);
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().sync_props();
        // No window SQL on this thread (PERF-3): the reader loads it
        // and queues `apply_loaded` back; events arriving meanwhile
        // hold in the backlog (see `flush_backlog`).
        let request = LoadRequest {
            generation,
            jid: jid.clone(),
            authed: self.as_mut().rust_mut().state.authed.clone(),
            path,
            key_hex,
        };
        let sent = self
            .as_mut()
            .ensure_reader()
            .is_some_and(|tx| tx.send(request).is_ok());
        if sent {
            return;
        }
        // The reader thread is unavailable: today's synchronous load
        // on this thread (same window, same commands via apply_loaded).
        log_timeline_fallback_once(
            "timeline: reader thread unavailable; loading chat synchronously",
        );
        match self.as_mut().db_ptr() {
            // SAFETY: `ptr` is this model's cached handle; the load
            // never calls `db.set`/`db.clear`, and the owned window
            // drops the derived reference before `apply_loaded`.
            Some(ptr) => {
                let authed = self.as_mut().rust_mut().state.authed.clone();
                let window = load_window(unsafe { &*ptr }, &jid, &authed);
                self.as_mut().apply_loaded(generation, window);
            }
            None => self.as_mut().apply_load_failed(generation),
        }
    }

    /// Lazily spawn the PERF-3 reader thread (one per model): it owns
    /// its own connection and queues windows back via `qt_thread()`
    /// (verified against cxx-qt 0.8 Threading, `newsletter_model`
    /// pattern). Returns the request sender.
    fn ensure_reader(mut self: Pin<&mut Self>) -> Option<std::sync::mpsc::Sender<LoadRequest>> {
        if let Some(tx) = self.as_mut().rust_mut().reader_tx.clone() {
            return Some(tx);
        }
        let (tx, rx) = std::sync::mpsc::channel::<LoadRequest>();
        let thread = self.as_mut().qt_thread();
        std::thread::spawn(move || reader_loop(rx, thread));
        self.as_mut().rust_mut().reader_tx = Some(tx.clone());
        Some(tx)
    }

    /// Install a reader-loaded window on the GUI thread (PERF-3):
    /// drop stale generations; otherwise reset-install, sync the
    /// properties, fire the open-time commands (mark-read built by
    /// the worker, presence for the canonical chat), emit
    /// `chatLoaded`, then drain the backlog held during the load.
    fn apply_loaded(mut self: Pin<&mut Self>, generation: u64, window: LoadedWindow) {
        if generation != self.as_mut().rust_mut().state.generation() {
            return;
        }
        let mark_read = window.mark_read.clone();
        unsafe {
            self.as_mut().begin_reset_model();
        }
        let installed = self
            .as_mut()
            .rust_mut()
            .state
            .finish_open(generation, window);
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_reset_model();
        }
        if !installed {
            return;
        }
        self.as_mut().sync_props();
        // Opening shows every row, so the unread count the roster captured
        // earlier is now stale: mark read (fire-and-forget) when the chat
        // has unread rows and is not locked.
        if let Some(cmd) = mark_read {
            send_or_report(hub(), cmd);
        }
        // M-I5: presence for the canonical chat just opened (typing /
        // online state rides it), alongside the mark-read above.
        let canon = self.as_mut().rust_mut().state.chat().to_string();
        if let Some(cmd) = presence_command(&canon) {
            send_or_report(hub(), cmd);
        }
        self.as_mut().chat_loaded();
        self.as_mut().flush_backlog();
    }

    /// The reader thread could not open the database (PERF-3
    /// fallback): reload synchronously on the GUI thread through the
    /// model's own handle, or install an empty window when even that
    /// is gone so `loading` never sticks.
    fn apply_load_failed(mut self: Pin<&mut Self>, generation: u64) {
        if generation != self.as_mut().rust_mut().state.generation() {
            return;
        }
        log_timeline_fallback_once(
            "timeline: reader could not open the database; loading synchronously",
        );
        let jid = self.as_mut().rust_mut().state.chat().to_string();
        match self.as_mut().db_ptr() {
            // SAFETY: as in `open_chat`'s fallback — owned window, no
            // `db.set`/`db.clear` while the reference is live.
            Some(ptr) => {
                let authed = self.as_mut().rust_mut().state.authed.clone();
                let window = load_window(unsafe { &*ptr }, &jid, &authed);
                self.as_mut().apply_loaded(generation, window);
            }
            None => {
                let empty = LoadedWindow {
                    canon: jid,
                    rows: Vec::new(),
                    has_more: false,
                    locked: false,
                    mark_read: None,
                };
                self.as_mut().apply_loaded(generation, empty);
            }
        }
    }

    fn send_text(
        mut self: Pin<&mut Self>,
        chat_jid: &QString,
        body: &QString,
        quoted_id: &QString,
        mentioned_jids: &QString,
    ) -> bool {
        let sent = try_send_text(
            hub(),
            &chat_jid.to_string(),
            &body.to_string(),
            &quoted_id.to_string(),
            &mentioned_jids.to_string(),
        );
        self.as_mut().flush_backlog();
        sent
    }

    fn mark_chat_read(mut self: Pin<&mut Self>, chat_jid: &QString) {
        send_or_report(
            hub(),
            Command::MarkRead {
                chat: chat_jid.to_string(),
                up_to_ts: i64::MAX,
            },
        );
        self.as_mut().flush_backlog();
    }

    fn load_older(mut self: Pin<&mut Self>) {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; paging never calls
        // `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        let plan = self.as_mut().rust_mut().state.plan_older(conn);
        if plan.is_empty() {
            // Local DB exhausted: ask the phone for older history once per
            // oldest row (PDO history-sync on-demand). The answer re-enters
            // as ordinary HistorySync events through the import path, which
            // emits the deltas the timeline applies.
            let fetch = self.as_mut().rust_mut().state.older_fetch();
            let Some((oldest_id, from_me, ts)) = fetch else {
                self.as_mut().rust_mut().state.has_more = false;
                self.as_mut().set_has_more(false);
                return;
            };
            let chat = self.as_mut().rust_mut().state.chat().to_string();
            send_or_report(
                hub(),
                Command::FetchOlderHistory {
                    chat,
                    oldest_msg_id: oldest_id,
                    from_me,
                    ts_ms: ts.saturating_mul(1000),
                    count: PAGE_SIZE as i32,
                },
            );
            return;
        }
        let first = self.as_mut().rust().state.rows().len() as i32;
        let last = first + plan.len() as i32 - 1;
        let invalid = QModelIndex::default();
        unsafe {
            self.as_mut().begin_insert_rows(&invalid, first, last);
        }
        let _ = self.as_mut().rust_mut().state.commit_older(plan);
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_insert_rows();
        }
        let has_more = self.as_mut().rust_mut().state.has_more();
        self.as_mut().set_has_more(has_more);
    }

    fn unlock_chat(mut self: Pin<&mut Self>, jid: &QString) -> bool {
        let jid = jid.to_string();
        if !self.as_mut().rust_mut().state.unlock(&jid) {
            return false;
        }
        self.as_mut().open_chat(&QString::from(&jid));
        true
    }

    fn refresh_now(mut self: Pin<&mut Self>) {
        self.as_mut().flush_backlog();
    }

    fn open_starred(mut self: Pin<&mut Self>) {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; opening never calls
        // `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.open_starred(conn);
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().sync_props();
    }

    fn edit_message(&self, chat_jid: &QString, target_id: &QString, body: &QString) {
        send_or_report(
            hub(),
            edit_command(
                &chat_jid.to_string(),
                &target_id.to_string(),
                &body.to_string(),
            ),
        );
    }

    fn revoke_message(&self, chat_jid: &QString, target_id: &QString) {
        send_or_report(
            hub(),
            Command::RevokeMessage {
                chat: chat_jid.to_string(),
                target_id: target_id.to_string(),
            },
        );
    }

    fn delete_message_for_me(&self, chat_jid: &QString, target_id: &QString) {
        send_or_report(
            hub(),
            Command::DeleteMessageForMe {
                chat: chat_jid.to_string(),
                target_id: target_id.to_string(),
            },
        );
    }

    fn react_to_message(&self, chat_jid: &QString, target_id: &QString, emoji: &QString) {
        send_or_report(
            hub(),
            Command::ReactToMessage {
                chat: chat_jid.to_string(),
                target_id: target_id.to_string(),
                emoji: emoji.to_string(),
            },
        );
    }

    fn star_message(&self, chat_jid: &QString, target_id: &QString, starred: bool) {
        send_or_report(
            hub(),
            Command::StarMessage {
                chat: chat_jid.to_string(),
                target_id: target_id.to_string(),
                starred,
            },
        );
    }

    fn forward_message(
        &self,
        to_chat_jid: &QString,
        from_chat_jid: &QString,
        target_id: &QString,
    ) -> bool {
        send_or_report(
            hub(),
            forward_command(
                &to_chat_jid.to_string(),
                &from_chat_jid.to_string(),
                &target_id.to_string(),
            ),
        )
    }

    fn download_media(&self, media_id: &QString) -> bool {
        match download_media_command(&media_id.to_string()) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => report_send_failed(hub()),
        }
    }

    fn send_media(
        &self,
        chat_jid: &QString,
        kind: &QString,
        file_url: &QString,
        caption: &QString,
        view_once: bool,
    ) -> bool {
        match send_media_command(
            &chat_jid.to_string(),
            &kind.to_string(),
            &file_url.to_string(),
            &caption.to_string(),
            view_once,
        ) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => report_send_failed(hub()),
        }
    }

    fn set_typing_out(&self, chat_jid: &QString, typing: bool) -> bool {
        match typing_out_command(&chat_jid.to_string(), typing) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => false,
        }
    }

    fn send_voice_note(&self, chat_jid: &QString, file_url: &QString) -> bool {
        match send_voice_note_command(&chat_jid.to_string(), &file_url.to_string()) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => false,
        }
    }

    fn open_view_once(mut self: Pin<&mut Self>, chat_jid: &QString, msg_id: &QString) -> QString {
        // T39: expose the payload BEFORE consuming; the consume lands
        // in `consumeViewOnce` when the viewer closes.
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::default();
        };
        // SAFETY: same cached-handle contract as other invokables.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(
            view_once_payload_json(conn, &chat_jid.to_string(), &msg_id.to_string())
                .unwrap_or_default()
                .as_str(),
        )
    }

    fn consume_view_once(&self, chat_jid: &QString, msg_id: &QString) -> bool {
        match open_view_once_command(&chat_jid.to_string(), &msg_id.to_string()) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => report_send_failed(hub()),
        }
    }

    fn pin_message(&self, chat_jid: &QString, target_id: &QString, pinned: bool) -> bool {
        send_or_report(
            hub(),
            pin_command(&chat_jid.to_string(), &target_id.to_string(), pinned),
        )
    }

    fn vote_poll(&self, chat_jid: &QString, poll_id: &QString, option: &QString) -> bool {
        send_or_report(
            hub(),
            vote_poll_command(
                &chat_jid.to_string(),
                &poll_id.to_string(),
                &option.to_string(),
            ),
        )
    }

    fn respond_event(
        &self,
        chat_jid: &QString,
        event_id: &QString,
        response: &QString,
        extra_guests: i32,
    ) -> bool {
        send_or_report(
            hub(),
            respond_event_command(
                &chat_jid.to_string(),
                &event_id.to_string(),
                &response.to_string(),
                extra_guests,
            ),
        )
    }

    fn create_poll(
        &self,
        chat_jid: &QString,
        question: &QString,
        options_csv: &QString,
        selectable_count: i32,
    ) -> bool {
        match create_poll_command(
            &chat_jid.to_string(),
            &question.to_string(),
            &options_csv.to_string(),
            selectable_count.max(0) as u32,
        ) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => report_send_failed(hub()),
        }
    }

    fn send_location(
        &self,
        chat_jid: &QString,
        lat: f64,
        lng: f64,
        name: &QString,
        address: &QString,
    ) -> bool {
        match send_location_command(
            &chat_jid.to_string(),
            lat,
            lng,
            &name.to_string(),
            &address.to_string(),
        ) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => report_send_failed(hub()),
        }
    }

    fn play_audio(mut self: Pin<&mut Self>, media_id: &QString) -> QString {
        let prev = self
            .as_mut()
            .rust_mut()
            .state
            .play_audio(&media_id.to_string());
        QString::from(prev.unwrap_or_default().as_str())
    }

    fn pause_audio(mut self: Pin<&mut Self>, media_id: &QString) {
        self.as_mut()
            .rust_mut()
            .state
            .stop_audio(&media_id.to_string());
    }

    fn mark_played(self: Pin<&mut Self>, chat_jid: &QString, msg_id: &QString) -> bool {
        let chat = chat_jid.to_string();
        let msg = msg_id.to_string();
        if chat.trim().is_empty() || msg.trim().is_empty() {
            return false;
        }
        send_or_report(hub(), Command::MarkAsPlayed { chat, msg_id: msg })
    }

    fn set_audio_rate(mut self: Pin<&mut Self>, percent: i32) {
        self.as_mut().rust_mut().state.set_audio_rate(percent);
        self.as_mut().flush_backlog();
        if let Some(ptr) = self.as_mut().db_ptr() {
            // SAFETY: same cached-handle contract as other invokables.
            let conn: &Connection = unsafe { &*ptr };
            let _ = store_audio_rate_percent(conn, percent);
        }
    }

    fn search_in_chat(mut self: Pin<&mut Self>, chat_jid: &QString, query: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        // SAFETY: same cached-handle contract as other invokables.
        let conn: &Connection = unsafe { &*ptr };
        let ids = search_in_chat(conn, &chat_jid.to_string(), &query.to_string());
        QString::from(serde_json::json!(ids).to_string().as_str())
    }

    fn reaction_detail(mut self: Pin<&mut Self>, chat_jid: &QString, msg_id: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        // SAFETY: same cached-handle contract as other invokables.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(
            reactions_detail_json(conn, &chat_jid.to_string(), &msg_id.to_string()).as_str(),
        )
    }

    fn event_guests(
        mut self: Pin<&mut Self>,
        chat_jid: &QString,
        event_msg_id: &QString,
    ) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        // SAFETY: same cached-handle contract as other invokables.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(
            event_guests_json(conn, &chat_jid.to_string(), &event_msg_id.to_string()).as_str(),
        )
    }

    fn chat_media(mut self: Pin<&mut Self>, chat_jid: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        // SAFETY: same cached-handle contract as other invokables.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(chat_media_json(conn, &chat_jid.to_string()).as_str())
    }

    fn save_media_to_downloads(&self, file_url: &QString) -> QString {
        let saved =
            downloads_dir().and_then(|dir| save_media_to_downloads_in(&file_url.to_string(), &dir));
        QString::from(saved.unwrap_or_default().as_str())
    }

    fn jump_to_id(mut self: Pin<&mut Self>, msg_id: &QString) -> i32 {
        // T56 correction: page older local history until the id loads
        // (bounded), emitting insert rows per page like loadOlder.
        // -1 now means "not in the loaded history" and QML shows it.
        let id = msg_id.to_string();
        let found = self.as_mut().rust_mut().state.jump_to_id(&id);
        if found.is_none() {
            self.as_mut().flush_backlog();
            if let Some(ptr) = self.as_mut().db_ptr() {
                let conn: &Connection = unsafe { &*ptr };
                for _ in 0..100 {
                    let plan = self.as_mut().rust_mut().state.plan_older(conn);
                    if plan.is_empty() {
                        let _ = self.as_mut().rust_mut().state.commit_older(plan);
                        let _ = self.as_mut().rust_mut().state.take_ops();
                        break;
                    }
                    let first = self.as_mut().rust().state.rows().len() as i32;
                    let last = first + plan.len() as i32 - 1;
                    let invalid = QModelIndex::default();
                    unsafe {
                        self.as_mut().begin_insert_rows(&invalid, first, last);
                    }
                    let _ = self.as_mut().rust_mut().state.commit_older(plan);
                    let _ = self.as_mut().rust_mut().state.take_ops();
                    unsafe {
                        self.as_mut().end_insert_rows();
                    }
                    if self.as_mut().rust_mut().state.jump_to_id(&id).is_some() {
                        break;
                    }
                }
                let has_more = self.as_mut().rust().state.has_more();
                self.as_mut().set_has_more(has_more);
            }
        }
        self.as_mut()
            .rust_mut()
            .state
            .jump_to_id(&id)
            .map(|i| i32::try_from(i).unwrap_or(i32::MAX))
            .unwrap_or(-1)
    }

    fn global_search(
        mut self: Pin<&mut Self>,
        query: &QString,
        chat_jid: &QString,
        has_media: bool,
        limit: i32,
    ) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        let conn: &Connection = unsafe { &*ptr };
        QString::from(
            global_search_json(
                conn,
                &query.to_string(),
                &chat_jid.to_string(),
                has_media,
                i64::from(limit),
            )
            .as_str(),
        )
    }

    fn global_pinned(mut self: Pin<&mut Self>, limit: i32) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        let conn: &Connection = unsafe { &*ptr };
        let now_ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        QString::from(pinned_json(conn, i64::from(limit), now_ts).as_str())
    }

    fn global_media(mut self: Pin<&mut Self>, filter: &QString, limit: i32) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        let conn: &Connection = unsafe { &*ptr };
        QString::from(global_media_json(conn, &filter.to_string(), i64::from(limit)).as_str())
    }

    fn chat_links(mut self: Pin<&mut Self>, chat_jid: &QString, limit: i32) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        let conn: &Connection = unsafe { &*ptr };
        QString::from(chat_links_json(conn, &chat_jid.to_string(), i64::from(limit)).as_str())
    }

    fn retry_message(&self, chat_jid: &QString, msg_id: &QString) -> bool {
        match retry_message_command(&chat_jid.to_string(), &msg_id.to_string()) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => report_send_failed(hub()),
        }
    }

    fn fetch_order(&self, chat_jid: &QString, msg_id: &QString) -> bool {
        match fetch_order_command(&chat_jid.to_string(), &msg_id.to_string()) {
            Some(cmd) => send_or_report(hub(), cmd),
            None => report_send_failed(hub()),
        }
    }

    fn row_count(&self, _parent: &qobject::QModelIndex) -> i32 {
        i32::try_from(self.rust().state.rows().len()).unwrap_or(i32::MAX)
    }

    fn data(&self, index: &qobject::QModelIndex, role: i32) -> qobject::QVariant {
        cell_to_variant(self.rust().state.cell(index.row() as usize, role))
    }

    fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut h = QHash::<QHashPair_i32_QByteArray>::default();
        h.insert(ROLE_ID, QByteArray::from("msgId"));
        h.insert(ROLE_SENDER, QByteArray::from("sender"));
        h.insert(ROLE_FROM_ME, QByteArray::from("fromMe"));
        h.insert(ROLE_TS, QByteArray::from("ts"));
        h.insert(ROLE_KIND, QByteArray::from("kind"));
        h.insert(ROLE_BODY, QByteArray::from("body"));
        h.insert(ROLE_STATUS, QByteArray::from("status"));
        h.insert(ROLE_TICKS, QByteArray::from("ticks"));
        h.insert(ROLE_MEDIA_ID, QByteArray::from("mediaId"));
        h.insert(ROLE_QUOTED_ID, QByteArray::from("quotedId"));
        h.insert(ROLE_SENDER_NAME, QByteArray::from("senderName"));
        h.insert(ROLE_AVATAR_URL, QByteArray::from("avatarUrl"));
        h.insert(ROLE_MEDIA_URL, QByteArray::from("mediaUrl"));
        h.insert(ROLE_THUMBNAIL, QByteArray::from("thumbnail"));
        h.insert(ROLE_MEDIA_PROGRESS, QByteArray::from("mediaProgress"));
        h.insert(ROLE_MEDIA_SIZE, QByteArray::from("mediaSize"));
        h.insert(ROLE_MEDIA_DURATION, QByteArray::from("mediaDuration"));
        h.insert(ROLE_EDITED, QByteArray::from("edited"));
        h.insert(ROLE_REVOKED, QByteArray::from("revoked"));
        h.insert(ROLE_STARRED, QByteArray::from("starred"));
        h.insert(ROLE_REACTIONS, QByteArray::from("reactions"));
        h.insert(ROLE_QUOTED_SENDER, QByteArray::from("quotedSender"));
        h.insert(ROLE_QUOTED_BODY, QByteArray::from("quotedBody"));
        h.insert(ROLE_CHAT, QByteArray::from("chat"));
        h.insert(ROLE_RICH_DATA, QByteArray::from("richData"));
        h.insert(ROLE_ORDER_ID, QByteArray::from("orderId"));
        h.insert(ROLE_ORDER_STATUS, QByteArray::from("orderStatus"));
        h.insert(ROLE_DAY_BREAK, QByteArray::from("dayBreak"));
        h.insert(ROLE_GROUP_BEGIN, QByteArray::from("groupBegin"));
        h.insert(ROLE_SERVER_ACK, QByteArray::from("serverAck"));
        h.insert(ROLE_PLAYED, QByteArray::from("played"));
        h.insert(ROLE_TICK_ICON, QByteArray::from("tickIcon"));
        h.insert(ROLE_TICK_LABEL, QByteArray::from("tickLabel"));
        h.insert(ROLE_MEDIA_STATE, QByteArray::from("mediaState"));
        h.insert(ROLE_PINNED, QByteArray::from("pinned"));
        h.insert(ROLE_WAVEFORM, QByteArray::from("waveform"));
        h.insert(ROLE_ANIMATED, QByteArray::from("animated"));
        h
    }
}

/// Chat JID carried by a receipt-ish event (delta or domain form).
fn chat_or_first(ev: &DomainEvent) -> String {
    match ev {
        DomainEvent::Delta(ModelDelta::ReceiptChanged { chat }) => chat.clone(),
        DomainEvent::ReceiptChanged { receipts } => {
            receipts.first().map(|r| r.chat.clone()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// Whether a backlog flush must hold (PERF-3): while a chat window
/// is loading, timeline events wait for `finish_open`; logout and
/// needs-onboarding never hold (they supersede the load instead).
fn backlog_must_hold(loading: bool, events: &[DomainEvent]) -> bool {
    loading
        && !events.iter().any(|ev| {
            matches!(
                ev,
                DomainEvent::LoggedOut { .. } | DomainEvent::NeedsOnboarding
            )
        })
}

/// Log a PERF-3 fallback exactly once per process (stderr, like the
/// backend's flatpak note): the fallback is a safety net, not a loop.
fn log_timeline_fallback_once(message: &str) {
    static LOGGED: std::sync::Once = std::sync::Once::new();
    LOGGED.call_once(|| eprintln!("{message}"));
}

/// One `openChat` load for the reader thread (PERF-3): everything
/// [`load_window`] needs, owned (`Send`) across the channel.
struct LoadRequest {
    generation: u64,
    jid: String,
    authed: HashSet<String>,
    path: String,
    key_hex: String,
}

/// Reader-thread loop (PERF-3): owns one connection (reopened only
/// when path/key change), loads each requested window, and queues it
/// back to the GUI thread as `apply_loaded`. An open failure queues
/// `apply_load_failed` so the GUI side falls back to a synchronous
/// load. Exits when the model's sender half drops.
fn reader_loop(
    rx: std::sync::mpsc::Receiver<LoadRequest>,
    thread: cxx_qt::CxxQtThread<qobject::MessageModel>,
) {
    let mut conn: Option<Connection> = None;
    let mut opened_for: Option<(String, String)> = None;
    while let Ok(req) = rx.recv() {
        let wanted = (req.path.clone(), req.key_hex.clone());
        if opened_for.as_ref() != Some(&wanted) {
            conn = crate::store::open_app_db(std::path::Path::new(&req.path), &req.key_hex).ok();
            opened_for = conn.as_ref().map(|_| wanted);
        }
        let generation = req.generation;
        match conn.as_ref() {
            Some(conn) => {
                let window = load_window(conn, &req.jid, &req.authed);
                let _ = thread.queue(move |mut o| o.as_mut().apply_loaded(generation, window));
            }
            None => {
                let _ = thread.queue(move |mut o| o.as_mut().apply_load_failed(generation));
            }
        }
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::MessageModel>,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl EventSink for QtSink {
    fn emit(&self, ev: DomainEvent) -> bool {
        let admitted = self
            .gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .admit(Instant::now());
        self.backlog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ev);
        if !admitted {
            // Parked: schedule one trailing flush per burst (F1b item 7.5)
            // so the last event is never stranded without further traffic.
            if self
                .gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .claim_trailing()
            {
                let thread = self.thread.clone();
                let gate = self.gate.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(COALESCE_WINDOW);
                    gate.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear_trailing();
                    let _ = thread.queue(|mut o| o.as_mut().flush_backlog());
                });
            }
            return true;
        }
        self.thread
            .queue(|mut o| o.as_mut().flush_backlog())
            .is_ok()
    }
}

impl cxx_qt::Initialize for qobject::MessageModel {
    fn initialize(mut self: Pin<&mut Self>) {
        let sink = Arc::new(QtSink {
            thread: self.as_mut().qt_thread(),
            gate: self.as_mut().rust_mut().gate.clone(),
            backlog: self.as_mut().rust_mut().backlog.clone(),
        });
        hub().subscribe(sink);
        // Same late-startup story as `ChatListModel`: claim the database now
        // when already published, else on `DatabaseReady`/flush re-check.
        self.as_mut().try_auto_open();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const CHAT: &str = "peer@s.whatsapp.net";

    fn msg(id: &str, ts: i64) -> messages::MessageRow {
        messages::MessageRow {
            chat: CHAT.into(),
            id: id.into(),
            sender: "peer@s.whatsapp.net".into(),
            body: format!("body {id}"),
            status: "sent".into(),
            ts,
            ..Default::default()
        }
    }

    fn seed(conn: &Connection, n: i64) {
        for ts in 1..=n {
            assert!(messages::upsert_message(conn, &msg(&format!("m{ts}"), ts)));
        }
    }

    fn open_with(conn: &Connection, n: i64) -> MessageState {
        seed(conn, n);
        let mut s = MessageState::new();
        s.open(conn, CHAT);
        s
    }

    #[test]
    fn insert_rows_called_once_per_delta() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 5);
        assert_eq!(s.rows().len(), 5);
        // One delta carrying three rows → one insert pair, newest-first.
        for ts in 6..=8 {
            assert!(messages::upsert_message(&conn, &msg(&format!("m{ts}"), ts)));
        }
        let plan = s.plan_head(&conn, 3);
        assert_eq!(
            plan.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
            ["m8", "m7", "m6"]
        );
        assert_eq!(
            s.commit_head(plan),
            Some(ModelOp::BeginInsertRows { first: 0, last: 2 })
        );
        assert_eq!(
            s.take_ops(),
            [ModelOp::BeginInsertRows { first: 0, last: 2 }]
        );
        assert_eq!(s.rows().len(), 8);
        assert_eq!(s.rows()[0].id, "m8");
        // Redelivery of the same batch plans nothing (idempotent).
        assert!(s.plan_head(&conn, 3).is_empty());
        assert_eq!(s.commit_head(Vec::new()), None);
    }

    /// The QML timeline renders BottomToTop over this model and opens at
    /// index 0, so the head window must be newest-first: rows()[0] is the
    /// newest message and load_older extends the old (tail) end.
    #[test]
    fn open_loads_newest_first_head_window() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // T44: PAGE_SIZE is 50 — seed past one full window.
        let mut s = open_with(&conn, 75);
        assert_eq!(s.rows().len(), 50);
        assert_eq!(s.rows()[0].ts, 75);
        assert_eq!(s.rows()[49].ts, 26);
        assert!(s.rows().windows(2).all(|w| w[0].ts > w[1].ts));
        assert!(s.has_more());
        let plan = s.plan_older(&conn);
        assert_eq!(plan.len(), 25);
        assert_eq!(
            s.commit_older(plan),
            Some(ModelOp::BeginInsertRows {
                first: 50,
                last: 74
            })
        );
        assert_eq!(s.rows().len(), 75);
        assert_eq!(s.rows()[0].ts, 75);
        assert_eq!(s.rows()[74].ts, 1);
    }

    #[test]
    fn load_older_appends_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 80);
        assert_eq!(s.rows().len(), 50);
        assert_eq!(s.rows()[0].ts, 80);
        assert!(s.has_more());
        let plan = s.plan_older(&conn);
        assert_eq!(plan.len(), 30);
        assert_eq!(
            s.commit_older(plan),
            Some(ModelOp::BeginInsertRows {
                first: 50,
                last: 79
            })
        );
        assert_eq!(s.rows().len(), 80);
        let ids: HashSet<&str> = s.rows().iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids.len(), 80);
        // Exhausted: empty plan clears `has_more`, never duplicates.
        assert!(s.plan_older(&conn).is_empty());
        assert_eq!(s.commit_older(Vec::new()), None);
        assert!(!s.has_more());
        assert!(s.plan_older(&conn).is_empty());
    }

    #[test]
    fn older_fetch_fires_once_per_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 3);
        // Exhaust the local window: `has_more` is false after the only page.
        let _ = s.commit_older(s.plan_older(&conn));
        assert!(!s.has_more());
        // First ask returns the oldest row (milliseconds come from the caller).
        assert_eq!(s.older_fetch(), Some(("m1".to_string(), false, 1)));
        // Same oldest: no second request (no phone spam).
        assert_eq!(s.older_fetch(), None);
        // New older rows arriving reset the guard via `open`.
        assert!(messages::upsert_message(&conn, &msg("m0", 0)));
        s.open(&conn, CHAT);
        assert_eq!(s.older_fetch().map(|(id, _, _)| id), Some("m0".to_string()));
        // No rows at all: nothing to ask for.
        let mut empty = MessageState::new();
        empty.open(&conn, "ghost@s.whatsapp.net");
        assert_eq!(empty.older_fetch(), None);
    }

    #[test]
    fn receipt_delta_updates_ticks() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 2);
        // Ticks track our own sends: the seeded rows stand in for them
        // (F1b item 7.3 scopes `refresh_ticks` to `from_me` rows).
        for r in s.rows.iter_mut() {
            r.from_me = true;
        }
        assert_eq!(s.cell(1, ROLE_TICKS), Cell::Int(1));
        messages::set_receipt(&conn, CHAT, "m1", "peer", "read", 99);
        assert_eq!(
            s.refresh_ticks(&conn),
            Some(ModelOp::DataChanged { first: 1, last: 1 })
        );
        assert_eq!(s.rows()[1].status, "read");
        assert_eq!(s.cell(1, ROLE_TICKS), Cell::Int(4));
        assert_eq!(s.take_ops(), [ModelOp::DataChanged { first: 1, last: 1 }]);
        // `failed` never upgrades: it needs an explicit retry (L1f).
        s.rows[0].status = "failed".into();
        messages::set_receipt(&conn, CHAT, "m2", "peer", "read", 100);
        assert_eq!(s.refresh_ticks(&conn), None);
        assert_eq!(s.rows()[0].status, "failed");
    }

    #[test]
    fn locked_chat_stays_unloaded_until_authed() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, 3);
        conn.execute("UPDATE chats SET locked = 1 WHERE jid = ?1", [CHAT])
            .unwrap();
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert!(s.rows().is_empty());
        assert!(s.is_open_locked(&conn));
        s.unlock_with_proof(CHAT, true);
        s.open(&conn, CHAT);
        assert_eq!(s.rows().len(), 3);
        assert!(!s.is_open_locked(&conn));
    }

    #[test]
    fn typing_flag_tracks_presence() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 1);
        assert!(!s.peer_typing());
        s.set_typing(true);
        assert!(s.peer_typing());
    }

    #[test]
    fn sender_name_resolves_via_contact_then_push_then_phone() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Contact name wins.
        crate::store::contacts::upsert_contact(
            &conn,
            &crate::store::contacts::ContactRow {
                jid: "peer@s.whatsapp.net".into(),
                saved_name: "Alice".into(),
                push_name: "Al".into(),
                ..Default::default()
            },
        );
        let s = open_with(&conn, 1);
        assert_eq!(
            s.cell(0, ROLE_SENDER),
            Cell::Text("peer@s.whatsapp.net".into())
        );
        assert_eq!(s.cell(0, ROLE_SENDER_NAME), Cell::Text("Alice".into()));
        // Bare JID with nothing known: formatted phone, never empty.
        let mut bare = msg("bare", 99);
        bare.sender = "5511917765309@s.whatsapp.net".into();
        assert!(messages::upsert_message(&conn, &bare));
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        let idx = s.rows().iter().position(|r| r.id == "bare").unwrap();
        assert_eq!(
            s.cell(idx, ROLE_SENDER_NAME),
            Cell::Text("+55 11 91776-5309".into())
        );
    }

    #[test]
    fn avatar_url_role_follows_cached_sender_picture() {
        use crate::store::avatars::{AvatarOwner, record_avatar};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Sender rows exist in real intake (push-name sightings upsert them).
        crate::store::contacts::upsert_contact(
            &conn,
            &crate::store::contacts::ContactRow {
                jid: "peer@s.whatsapp.net".into(),
                push_name: "peer".into(),
                ..Default::default()
            },
        );
        let mut s = open_with(&conn, 1);
        assert_eq!(s.cell(0, ROLE_AVATAR_URL), Cell::Text(String::new()));
        let media = dir.path().join("media");
        let path = crate::store::avatars::write_avatar(
            &media,
            "peer@s.whatsapp.net",
            "pic3",
            b"\xff\xd8x",
        )
        .unwrap();
        record_avatar(
            &conn,
            AvatarOwner::Contact,
            "peer@s.whatsapp.net",
            "pic3",
            &path,
        );
        // A finished fetch refreshes the held rows in place (one op).
        let op = s.refresh_avatars_for(&conn, "peer@s.whatsapp.net");
        assert_eq!(op, Some(ModelOp::DataChanged { first: 0, last: 0 }));
        assert_eq!(s.take_ops(), [ModelOp::DataChanged { first: 0, last: 0 }]);
        let Cell::Text(url) = s.cell(0, ROLE_AVATAR_URL) else {
            panic!("avatarUrl role must be text");
        };
        assert!(url.starts_with("file://"), "{url}");
        // Nothing new cached: no op, no churn.
        assert_eq!(s.refresh_avatars_for(&conn, "peer@s.whatsapp.net"), None);
    }

    #[test]
    fn sender_name_follows_new_messages() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 1);
        assert_eq!(s.cell(0, ROLE_SENDER_NAME), Cell::Text("peer".into()));
        // A push name learned later resolves the same sender on reload.
        crate::store::names::note_push_name(&conn, "peer@s.whatsapp.net", "Annie");
        s.open(&conn, CHAT);
        assert_eq!(s.cell(0, ROLE_SENDER_NAME), Cell::Text("Annie".into()));
    }

    fn media_msg(id: &str, ts: i64, media_id: &str) -> messages::MessageRow {
        let mut m = msg(id, ts);
        m.kind = "image".into();
        m.media_id = Some(media_id.into());
        m
    }

    #[test]
    fn media_roles_start_empty_then_progress_ticks_and_ready_fills_urls() {
        use crate::store::media::{MediaRow, insert_media};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // The `media_id` FK requires the index row before the message row.
        insert_media(
            &conn,
            &MediaRow {
                id: "mid-mm".into(),
                mime: "image/jpeg".into(),
                size: 20,
                state: "pending".into(),
                ..MediaRow::default()
            },
        );
        assert!(messages::upsert_message(
            &conn,
            &media_msg("mm1", 1, "mid-mm")
        ));
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert_eq!(s.rows().len(), 1);
        assert_eq!(s.cell(0, ROLE_MEDIA_URL), Cell::Text(String::new()));
        assert_eq!(s.cell(0, ROLE_THUMBNAIL), Cell::Text(String::new()));
        assert_eq!(s.cell(0, ROLE_MEDIA_PROGRESS), Cell::Int(-1));
        // Progress ticks the carrying row only (one op).
        let op = s.apply_media_progress("mid-mm", 5, 20);
        assert_eq!(op, Some(ModelOp::DataChanged { first: 0, last: 0 }));
        assert_eq!(s.take_ops(), [ModelOp::DataChanged { first: 0, last: 0 }]);
        assert_eq!(s.cell(0, ROLE_MEDIA_PROGRESS), Cell::Int(25));
        // Unknown ids tick nothing.
        assert_eq!(s.apply_media_progress("mid-other", 1, 2), None);
        // The ready delta re-reads the cached URLs and clears progress.
        insert_media(
            &conn,
            &MediaRow {
                id: "mid-mm".into(),
                mime: "image/jpeg".into(),
                size: 20,
                local_path: Some("/tmp/x/mid-mm".into()),
                thumb_blob: Some(vec![0xff, 0xd8, 0x01]),
                state: "cached".into(),
                ..MediaRow::default()
            },
        );
        let op = s.apply_media_ready(&conn, "mid-mm");
        assert_eq!(op, Some(ModelOp::DataChanged { first: 0, last: 0 }));
        assert_eq!(s.take_ops(), [ModelOp::DataChanged { first: 0, last: 0 }]);
        assert_eq!(
            s.cell(0, ROLE_MEDIA_URL),
            Cell::Text("file:///tmp/x/mid-mm".into())
        );
        let Cell::Text(thumb) = s.cell(0, ROLE_THUMBNAIL) else {
            panic!("thumbnail role must be text");
        };
        assert!(thumb.starts_with("data:image/jpeg;base64,"), "{thumb}");
        assert_eq!(s.cell(0, ROLE_MEDIA_PROGRESS), Cell::Int(-1));
    }

    #[test]
    fn media_roles_expose_size_and_duration() {
        use crate::store::media::{MediaRow, insert_media};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        insert_media(
            &conn,
            &MediaRow {
                id: "mid-sz".into(),
                mime: "video/mp4".into(),
                size: 1_048_576,
                duration: Some(65),
                state: "pending".into(),
                ..MediaRow::default()
            },
        );
        assert!(messages::upsert_message(
            &conn,
            &media_msg("mm2", 2, "mid-sz")
        ));
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert_eq!(s.rows().len(), 1);
        assert_eq!(s.cell(0, ROLE_MEDIA_SIZE), Cell::Int(1_048_576));
        assert_eq!(s.cell(0, ROLE_MEDIA_DURATION), Cell::Int(65));
    }

    // Task 19: edit/revoke/star/reaction/quote roles refresh in place.
    #[test]
    fn refresh_row_rereads_ops_markers_reactions_and_quote() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut m1 = msg("m1", 1);
        m1.body = "original".into();
        assert!(messages::upsert_message(&conn, &m1));
        let mut m2 = msg("m2", 2);
        m2.body = "reply".into();
        m2.quoted_id = Some("m1".into());
        assert!(messages::upsert_message(&conn, &m2));
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        let idx = s.rows().iter().position(|r| r.id == "m2").unwrap();
        // Quote resolves to the target's body before any op lands.
        assert_eq!(s.cell(idx, ROLE_QUOTED_BODY), Cell::Text("original".into()));
        assert_eq!(s.cell(idx, ROLE_EDITED), Cell::Bool(false));
        assert_eq!(s.cell(idx, ROLE_REVOKED), Cell::Bool(false));
        assert_eq!(s.cell(idx, ROLE_STARRED), Cell::Bool(false));
        assert_eq!(s.cell(idx, ROLE_REACTIONS), Cell::List(Vec::new()));
        // Ops land in the store; the refresh re-reads them in place.
        assert!(messages::apply_edit(
            &conn,
            CHAT,
            "m2",
            "edited body",
            "text",
            3
        ));
        messages::set_reaction(&conn, CHAT, "m2", "peer@s.whatsapp.net", "👍", 4);
        messages::set_reaction(&conn, CHAT, "m2", "other@s.whatsapp.net", "👍", 5);
        assert!(messages::set_starred(&conn, CHAT, "m2", true));
        let op = s.refresh_row(&conn, "m2");
        assert!(
            matches!(op, Some(ModelOp::DataChanged { first, last }) if first == last),
            "single-row dataChanged, got {op:?}"
        );
        let idx = s.rows().iter().position(|r| r.id == "m2").unwrap();
        assert_eq!(s.cell(idx, ROLE_BODY), Cell::Text("edited body".into()));
        assert_eq!(s.cell(idx, ROLE_EDITED), Cell::Bool(true));
        assert_eq!(
            s.cell(idx, ROLE_REACTIONS),
            Cell::List(vec!["👍 2".to_string()])
        );
        assert_eq!(s.cell(idx, ROLE_STARRED), Cell::Bool(true));
        // Revoke flips the marker role.
        assert!(messages::apply_revoke(&conn, CHAT, "m2"));
        assert!(s.refresh_row(&conn, "m2").is_some());
        let idx = s.rows().iter().position(|r| r.id == "m2").unwrap();
        assert_eq!(s.cell(idx, ROLE_REVOKED), Cell::Bool(true));
        // Unknown ids refresh nothing.
        assert_eq!(s.refresh_row(&conn, "ghost"), None);
    }

    #[test]
    fn remove_row_drops_delete_for_me() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 3);
        assert_eq!(s.rows().len(), 3);
        assert_eq!(s.remove_row("m2"), Some((1, 1)));
        assert_eq!(
            s.rows().iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
            ["m3", "m1"]
        );
        assert_eq!(s.remove_row("m2"), None);
        assert_eq!(s.remove_row("ghost"), None);
    }

    #[test]
    fn open_starred_lists_across_chats_and_unstar_drops() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 2);
        // Second chat's starred row joins the list.
        let mut other = msg("x1", 5);
        other.chat = "other@s.whatsapp.net".into();
        other.sender = "other@s.whatsapp.net".into();
        other.body = "other keep".into();
        assert!(messages::upsert_message(&conn, &other));
        assert!(messages::set_starred(&conn, CHAT, "m1", true));
        assert!(messages::set_starred(
            &conn,
            "other@s.whatsapp.net",
            "x1",
            true
        ));
        s.open_starred(&conn);
        assert!(s.is_starred_only());
        assert!(!s.has_more());
        assert_eq!(
            s.rows().iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
            ["x1", "m1"]
        );
        assert_eq!(
            s.cell(0, ROLE_CHAT),
            Cell::Text("other@s.whatsapp.net".into())
        );
        assert_eq!(s.cell(1, ROLE_CHAT), Cell::Text(CHAT.into()));
        assert_eq!(s.cell(0, ROLE_STARRED), Cell::Bool(true));
        // Unstarring drops the row on refresh (no in-place update).
        assert!(messages::set_starred(
            &conn,
            "other@s.whatsapp.net",
            "x1",
            false
        ));
        assert_eq!(s.refresh_row(&conn, "x1"), None);
        assert_eq!(s.remove_row("x1"), Some((0, 0)));
        assert_eq!(
            s.rows().iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
            ["m1"]
        );
    }

    #[test]
    fn rich_data_role_exposes_poll_json() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let blob = crate::backend::structured::poll_blob(&["A".to_string(), "B".to_string()]);
        assert!(messages::upsert_message(
            &conn,
            &messages::MessageRow {
                chat: CHAT.into(),
                id: "poll1".into(),
                sender: "peer@s.whatsapp.net".into(),
                ts: 3,
                kind: "poll".into(),
                body: "Q?".into(),
                content_blob: Some(blob),
                ..Default::default()
            }
        ));
        crate::store::messages::record_poll_vote(
            &conn,
            CHAT,
            "poll1",
            "peer@s.whatsapp.net",
            &crate::backend::structured::option_hash_hex("A"),
            3,
        );
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert_eq!(s.rows().len(), 1);
        let Cell::Text(json) = s.cell(0, ROLE_RICH_DATA) else {
            panic!("richData role must be text");
        };
        assert!(json.contains("\"options\":[\"A\",\"B\"]"), "{json}");
        assert!(json.contains("\"counts\":[1,0]"), "{json}");
        // Plain rows carry an empty object, never a null or an error.
        let mut plain = msg("plain", 4);
        plain.kind = "text".into();
        assert!(messages::upsert_message(&conn, &plain));
        s.open(&conn, CHAT);
        let Cell::Text(json) = s.cell(0, ROLE_RICH_DATA) else {
            panic!("richData role must be text");
        };
        assert_eq!(json, "{\"type\":\"text\"}");
    }

    #[test]
    fn order_roles_expose_card_without_token() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let card = crate::backend::business::OrderCard {
            order_id: "ORDER-9".into(),
            status: "ACCEPTED".into(),
            title: "Spring order".into(),
            message: "Two widgets".into(),
            item_count: 2,
            seller_jid: "12345@s.whatsapp.net".into(),
            token: "tok-9".into(),
            total_text: "USD 12.99".into(),
        };
        assert!(messages::upsert_message(
            &conn,
            &messages::MessageRow {
                chat: CHAT.into(),
                id: "order1".into(),
                sender: "peer@s.whatsapp.net".into(),
                ts: 5,
                kind: "order".into(),
                body: "Spring order".into(),
                content_blob: Some(crate::backend::business::order_blob(&card)),
                ..Default::default()
            }
        ));
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert_eq!(s.rows().len(), 1);
        assert_eq!(s.cell(0, ROLE_ORDER_ID), Cell::Text("ORDER-9".into()));
        assert_eq!(s.cell(0, ROLE_ORDER_STATUS), Cell::Text("ACCEPTED".into()));
        let Cell::Text(json) = s.cell(0, ROLE_RICH_DATA) else {
            panic!("richData role must be text");
        };
        assert!(json.contains("\"orderId\":\"ORDER-9\""), "{json}");
        assert!(json.contains("\"totalText\":\"USD 12.99\""), "{json}");
        assert!(
            !json.contains("tok-9"),
            "token must never reach QML: {json}"
        );
    }

    #[test]
    fn send_text_invokable_builds_command() {
        // Blank bodies never reach the hub.
        assert_eq!(send_command("a@s.whatsapp.net", "   ", "", ""), None);
        assert_eq!(send_command("a@s.whatsapp.net", "", "q1", ""), None);
        // Non-blank bodies trim; an empty quote means no quote.
        let first = send_command("a@s.whatsapp.net", "  hi  ", "", "").unwrap();
        let Command::SendText {
            req_id: r1,
            chat,
            body,
            quoted_id,
            mentioned_jids: _,
        } = first
        else {
            panic!("send_command must build SendText, got {first:?}");
        };
        assert_eq!(chat, "a@s.whatsapp.net");
        assert_eq!(body, "hi");
        assert_eq!(quoted_id, None);
        // A quoted id rides along; every send mints a fresh id.
        let second = send_command(
            "a@s.whatsapp.net",
            "hi",
            "q1",
            "111@s.whatsapp.net, 222@s.whatsapp.net",
        )
        .unwrap();
        let Command::SendText {
            req_id: r2,
            quoted_id,
            mentioned_jids,
            ..
        } = second
        else {
            panic!("send_command must build SendText, got {second:?}");
        };
        assert_eq!(quoted_id, Some("q1".to_string()));
        assert_eq!(
            mentioned_jids,
            vec![
                "111@s.whatsapp.net".to_string(),
                "222@s.whatsapp.net".to_string()
            ]
        );
        assert!(r2 > r1, "req ids must increase: {r1} then {r2}");
    }

    #[test]
    fn t48_typing_out_command_shapes() {
        assert_eq!(typing_out_command("", true), None);
        assert_eq!(typing_out_command("   ", false), None);
        assert_eq!(
            typing_out_command("a@s.whatsapp.net", true),
            Some(Command::SetTyping {
                chat: "a@s.whatsapp.net".into(),
                typing: true,
            })
        );
        assert_eq!(
            typing_out_command("a@s.whatsapp.net", false),
            Some(Command::SetTyping {
                chat: "a@s.whatsapp.net".into(),
                typing: false,
            })
        );
    }

    #[test]
    fn req_ids_are_distinct_across_send_edit_and_forward_paths() {
        // M-I13: the composer, edit and forward paths must draw from the
        // one process-global counter (`backend::messages::next_req_id`),
        // interleaved with direct global draws, so `pending-{req_id}` row
        // ids can never collide across paths.
        fn req_of(cmd: &Command) -> u64 {
            match cmd {
                Command::SendText { req_id, .. }
                | Command::EditMessage { req_id, .. }
                | Command::ForwardMessage { req_id, .. } => *req_id,
                other => panic!("unexpected command: {other:?}"),
            }
        }
        let mut seen = HashSet::new();
        for _ in 0..3 {
            let send = send_command("a@s.whatsapp.net", "hi", "", "").unwrap();
            assert!(seen.insert(req_of(&send)), "composer id reused");
            let direct = crate::backend::messages::next_req_id();
            assert!(seen.insert(direct), "global id reused");
            let edit = edit_command("a@s.whatsapp.net", "m1", "edited");
            assert!(seen.insert(req_of(&edit)), "edit id reused");
            let fwd = forward_command("b@s.whatsapp.net", "a@s.whatsapp.net", "m1");
            assert!(seen.insert(req_of(&fwd)), "forward id reused");
        }
    }

    #[test]
    fn send_text_reports_false_without_a_hub_receiver() {
        // M-I14: with no backend command receiver the composer send must
        // report failure (QML keeps the text) instead of dropping it.
        use crate::backend::messages::Hub;
        let hub = Hub::new();
        assert!(!try_send_text(&hub, "a@s.whatsapp.net", "hi", "", ""));
        // Blank bodies never dispatch, receiver or not.
        assert!(!try_send_text(&hub, "a@s.whatsapp.net", "  ", "", ""));
        // With a receiver the command lands and the result is success.
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        hub.set_command_sender(tx);
        assert!(try_send_text(&hub, "a@s.whatsapp.net", "hi", "", ""));
        assert!(matches!(rx.try_recv(), Ok(Command::SendText { .. })));
    }

    #[test]
    fn media_invokable_builders_shape_commands() {
        // M-C1: download / view-once / retry / order builders carry the
        // verbatim fields the backend commands expect.
        assert_eq!(
            download_media_command("mid-1"),
            Some(Command::DownloadMedia {
                media_id: "mid-1".into()
            })
        );
        assert_eq!(download_media_command("  "), None);
        assert_eq!(
            open_view_once_command("a@s.whatsapp.net", "m1"),
            Some(Command::ConsumeViewOnce {
                chat: "a@s.whatsapp.net".into(),
                msg_id: "m1".into(),
            })
        );
        assert_eq!(open_view_once_command("", "m1"), None);
        assert_eq!(
            retry_message_command("a@s.whatsapp.net", "m1"),
            Some(Command::RetryMessage {
                chat: "a@s.whatsapp.net".into(),
                msg_id: "m1".into(),
            })
        );
        assert_eq!(retry_message_command("a@s.whatsapp.net", ""), None);
        assert_eq!(
            fetch_order_command("a@s.whatsapp.net", "m1"),
            Some(Command::FetchOrder {
                chat: "a@s.whatsapp.net".into(),
                msg_id: "m1".into(),
            })
        );
        assert_eq!(fetch_order_command("a@s.whatsapp.net", " "), None);
    }

    #[test]
    fn send_media_command_decodes_file_url_and_derives_mime() {
        // M-C1: a `file://` URL decodes to a local path (percent-decoded)
        // and the mime derives from the extension; non-file URLs and
        // empty paths build nothing.
        let cmd = send_media_command(
            "a@s.whatsapp.net",
            "image",
            "file:///tmp/my%20pic.jpg",
            "praia",
            true,
        )
        .expect("file url must build");
        let Command::SendMedia {
            req_id,
            chat,
            path,
            kind,
            mime,
            caption,
            view_once,
        } = cmd
        else {
            panic!("expected SendMedia");
        };
        assert!(req_id > 0);
        assert_eq!(chat, "a@s.whatsapp.net");
        assert_eq!(path, "/tmp/my pic.jpg");
        assert_eq!(kind, "image");
        assert_eq!(mime, "image/jpeg");
        assert_eq!(caption, "praia");
        assert!(view_once);
        assert_eq!(
            send_media_command(
                "a@s.whatsapp.net",
                "video",
                "file:///tmp/clip.mp4",
                "",
                false
            )
            .map(|c| match c {
                Command::SendMedia { mime, .. } => mime,
                _ => panic!("expected SendMedia"),
            })
            .as_deref(),
            Some("video/mp4")
        );
        assert_eq!(
            send_media_command(
                "a@s.whatsapp.net",
                "document",
                "file:///tmp/blob.zzz",
                "",
                false
            )
            .map(|c| match c {
                Command::SendMedia { mime, .. } => mime,
                _ => panic!("expected SendMedia"),
            })
            .as_deref(),
            Some("application/octet-stream")
        );
        assert_eq!(
            send_media_command(
                "a@s.whatsapp.net",
                "image",
                "http://example.com/pic.jpg",
                "",
                false
            ),
            None
        );
        assert_eq!(
            send_media_command("a@s.whatsapp.net", "image", "", "", false),
            None
        );
        assert_eq!(
            send_media_command("", "image", "file:///tmp/pic.jpg", "", false),
            None
        );
        assert_eq!(
            send_media_command("a@s.whatsapp.net", "", "file:///tmp/pic.jpg", "", false),
            None
        );
    }

    #[test]
    fn media_commands_enqueue_through_the_hub() {
        // M-C1 hub-rx half (the invokables are one-liners over these
        // builders + `send_or_report`): each builder's command reaches a
        // receiver; a refused build enqueues nothing.
        use crate::backend::messages::Hub;
        let hub = Hub::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        hub.set_command_sender(tx);
        for cmd in [
            download_media_command("mid-1").unwrap(),
            open_view_once_command("a@s.whatsapp.net", "m1").unwrap(),
            retry_message_command("a@s.whatsapp.net", "m1").unwrap(),
            fetch_order_command("a@s.whatsapp.net", "m1").unwrap(),
        ] {
            let expected = cmd.clone();
            assert!(send_or_report(&hub, cmd));
            assert_eq!(rx.try_recv(), Ok(expected));
        }
        assert_eq!(
            send_media_command("a@s.whatsapp.net", "image", "http://x/y.jpg", "", false),
            None
        );
        assert!(rx.try_recv().is_err(), "refused build must enqueue nothing");
    }

    #[test]
    fn open_chat_requests_mark_read_only_when_unread() {
        use crate::store::chats::ChatRow;
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Unread and unlocked: mark everything read.
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: CHAT.into(),
                unread: 3,
                ..ChatRow::default()
            },
        );
        assert_eq!(
            open_mark_read_command(&conn, CHAT),
            Some(Command::MarkRead {
                chat: CHAT.into(),
                up_to_ts: i64::MAX,
            })
        );
        // Nothing unread: stay silent.
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "read@s.whatsapp.net".into(),
                ..ChatRow::default()
            },
        );
        assert_eq!(open_mark_read_command(&conn, "read@s.whatsapp.net"), None);
        // Unread but locked: opening never loads rows, so never mark read.
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "locked@s.whatsapp.net".into(),
                unread: 5,
                locked: true,
                ..ChatRow::default()
            },
        );
        assert_eq!(open_mark_read_command(&conn, "locked@s.whatsapp.net"), None);
        // Unknown chat: nothing to mark.
        assert_eq!(open_mark_read_command(&conn, "ghost@s.whatsapp.net"), None);
    }

    #[test]
    fn open_chat_also_subscribes_presence() {
        // M-I5: opening a chat subscribes its presence alongside the
        // mark-read above (the actor arm consumes `SubscribePresence`).
        assert_eq!(
            presence_command(CHAT),
            Some(Command::SubscribePresence { chat: CHAT.into() })
        );
        assert_eq!(presence_command(""), None);
        assert_eq!(presence_command("  "), None);
    }

    #[test]
    fn ticks_refresh_ignores_inbound_rows() {
        use crate::store::messages::set_receipt;
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Own sent row plus one inbound row (newest first: inbound on top).
        let mut own = msg("m1", 1);
        own.from_me = true;
        assert!(messages::upsert_message(&conn, &own));
        let mut inbound = msg("m2", 2);
        inbound.from_me = false;
        inbound.status = "delivered".into();
        assert!(messages::upsert_message(&conn, &inbound));
        // Read receipts land for both ids (the inbound one is a read-self mark).
        set_receipt(&conn, CHAT, "m1", "peer@s.whatsapp.net", "read", 3);
        set_receipt(&conn, CHAT, "m2", "peer@s.whatsapp.net", "read", 4);
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        // Only the own row upgrades: ticks render fromMe-only (QML), so the
        // inbound row keeps `delivered`.
        assert_eq!(
            s.refresh_ticks(&conn),
            Some(ModelOp::DataChanged { first: 1, last: 1 })
        );
        assert_eq!(s.rows()[1].status, "read");
        assert_eq!(s.rows()[0].status, "delivered");
    }

    /// Local midnight (00:00:00) at or before `ts`, for day-boundary
    /// fixtures that hold in any runner timezone.
    fn local_midnight_at_or_before(ts: i64) -> i64 {
        let mut t = ts;
        loop {
            let time = t as libc::time_t;
            let mut tm: libc::tm = unsafe { std::mem::zeroed() };
            assert!(!unsafe { libc::localtime_r(&time, &mut tm) }.is_null());
            if tm.tm_hour == 0 && tm.tm_min == 0 && tm.tm_sec == 0 {
                return t;
            }
            t -= 1;
        }
    }

    #[test]
    fn day_break_and_group_begin_flags_span_midnight_and_sender_runs() {
        // M-I21: newest-first rows; both flags compare against the row
        // above (index-1, the newer neighbour) exactly like the QML
        // helpers they replace — row 0 always begins its day/group.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let midnight = local_midnight_at_or_before(1_700_100_000);
        // Day 2: B newest, then A. Day 1: A, A (one sender run).
        let mut b_new = msg("d2b", midnight + 3700);
        b_new.sender = "b@s.whatsapp.net".into();
        let mut a_new = msg("d2a", midnight + 3600);
        a_new.sender = "a@s.whatsapp.net".into();
        let mut a_old = msg("d1a", midnight - 60);
        a_old.sender = "a@s.whatsapp.net".into();
        let mut a_older = msg("d1b", midnight - 3660);
        a_older.sender = "a@s.whatsapp.net".into();
        for m in [&b_new, &a_new, &a_old, &a_older] {
            assert!(messages::upsert_message(&conn, m));
        }
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        let flags: Vec<(bool, bool)> = s
            .rows()
            .iter()
            .map(|r| (r.day_break, r.group_begin))
            .collect();
        assert_eq!(
            flags,
            [
                (true, true),   // d2b: first row seen
                (false, true),  // d2a: same day, sender changed B->A above
                (true, true),   // d1a: new day above (day break forces group)
                (false, false), // d1b: same run continues
            ]
        );
        // The roles reach QML through `cell()` under the same numbers.
        assert_eq!(s.cell(2, ROLE_DAY_BREAK), Cell::Bool(true));
        assert_eq!(s.cell(3, ROLE_GROUP_BEGIN), Cell::Bool(false));
        // A newer same-sender insert recomputes the flags it shifts:
        // d2b is no longer a day/group first row.
        let mut b_newer = msg("d2c", midnight + 7200);
        b_newer.sender = "b@s.whatsapp.net".into();
        assert!(messages::upsert_message(&conn, &b_newer));
        let plan = s.plan_head(&conn, 1);
        assert_eq!(plan.len(), 1);
        s.commit_head(plan);
        assert_eq!(
            s.rows()
                .iter()
                .map(|r| (r.day_break, r.group_begin))
                .collect::<Vec<_>>(),
            [
                (true, true),
                (false, false),
                (false, true),
                (true, true),
                (false, false),
            ]
        );
    }

    #[test]
    fn refresh_ticks_scopes_to_held_ids() {
        // M-I17: receipts are read with `msg_id IN (held ids)` in <=500
        // chunks, never the whole chat's receipt table; receipts for
        // ids outside the window change nothing.
        use crate::store::messages::set_receipt;
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut own = msg("m1", 1);
        own.from_me = true;
        assert!(messages::upsert_message(&conn, &own));
        set_receipt(&conn, CHAT, "m1", "peer@s.whatsapp.net", "read", 3);
        // A swarm of receipts for ids the window does not hold.
        for i in 0..50 {
            set_receipt(
                &conn,
                CHAT,
                &format!("ghost{i}"),
                "peer@s.whatsapp.net",
                "read",
                4,
            );
        }
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        crate::store::test_reset_query_count();
        assert_eq!(
            s.refresh_ticks(&conn),
            Some(ModelOp::DataChanged { first: 0, last: 0 })
        );
        assert_eq!(s.rows()[0].status, "read");
        // One held id = one IN chunk = one counted statement.
        assert_eq!(crate::store::test_query_count(), 1);
        // And a second pass with no upgrades left reports nothing.
        assert_eq!(s.refresh_ticks(&conn), None);
    }

    #[test]
    fn avatars_refresh_only_matching_sender() {
        use crate::store::avatars::{AvatarOwner, record_avatar};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut a = msg("ma", 1);
        a.sender = "a@s.whatsapp.net".into();
        assert!(messages::upsert_message(&conn, &a));
        let mut b = msg("mb", 2);
        b.sender = "b@s.whatsapp.net".into();
        assert!(messages::upsert_message(&conn, &b));
        // Avatar ids live on the contacts table: intake upserts senders.
        for jid in ["a@s.whatsapp.net", "b@s.whatsapp.net"] {
            crate::store::contacts::upsert_contact(
                &conn,
                &crate::store::contacts::ContactRow {
                    jid: jid.into(),
                    ..Default::default()
                },
            );
        }
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert!(s.rows().iter().all(|r| r.avatar_url.is_empty()));
        // Cache a picture for A only.
        let media = dir.path().join("media");
        let path =
            crate::store::avatars::write_avatar(&media, "a@s.whatsapp.net", "p1", b"x").unwrap();
        record_avatar(&conn, AvatarOwner::Contact, "a@s.whatsapp.net", "p1", &path);
        // The refresh touches A's rows and leaves B's alone.
        let op = s.refresh_avatars_for(&conn, "a@s.whatsapp.net");
        assert!(matches!(op, Some(ModelOp::DataChanged { .. })), "{op:?}");
        assert!(s.rows().iter().all(|r| {
            if r.sender == "a@s.whatsapp.net" {
                r.avatar_url.starts_with("file://")
            } else {
                r.avatar_url.is_empty()
            }
        }));
        // An unknown sender refreshes nothing.
        assert_eq!(s.refresh_avatars_for(&conn, "ghost@s.whatsapp.net"), None);
    }

    #[test]
    fn thumbnail_builds_only_for_visual_kinds_and_caps_size() {
        use crate::store::media::{MediaRow, insert_media};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let thumb = vec![0xff, 0xd8, 0x01];
        for (id, kind) in [("mid-text", "text"), ("mid-img", "image")] {
            insert_media(
                &conn,
                &MediaRow {
                    id: id.into(),
                    mime: "image/jpeg".into(),
                    size: 20,
                    local_path: Some(format!("/tmp/x/{id}")),
                    thumb_blob: Some(thumb.clone()),
                    state: "cached".into(),
                    ..MediaRow::default()
                },
            );
            let mut m = msg(&format!("m-{id}"), if kind == "text" { 1 } else { 2 });
            m.kind = kind.into();
            m.media_id = Some(id.into());
            assert!(messages::upsert_message(&conn, &m));
        }
        // An oversized thumbnail never becomes a `data:` URL.
        insert_media(
            &conn,
            &MediaRow {
                id: "mid-big".into(),
                mime: "image/jpeg".into(),
                size: 300 * 1024,
                local_path: Some("/tmp/x/mid-big".into()),
                thumb_blob: Some(vec![0u8; 300 * 1024]),
                state: "cached".into(),
                ..MediaRow::default()
            },
        );
        let mut big = msg("m-big", 3);
        big.kind = "image".into();
        big.media_id = Some("mid-big".into());
        assert!(messages::upsert_message(&conn, &big));
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        let by_id = |id: &str| s.rows().iter().find(|r| r.id == id).unwrap().clone();
        // Text rows never carry a thumbnail, even with a blob indexed.
        assert_eq!(by_id("m-mid-text").thumbnail, String::new());
        assert_eq!(
            by_id("m-mid-text").media_url,
            "file:///tmp/x/mid-text".to_string()
        );
        // Images do — but never beyond the blob cap.
        assert!(
            by_id("m-mid-img")
                .thumbnail
                .starts_with("data:image/jpeg;base64,")
        );
        assert_eq!(
            by_id("m-big").media_url,
            "file:///tmp/x/mid-big".to_string()
        );
        assert_eq!(by_id("m-big").thumbnail, String::new());
    }

    /// F2a item 4: a full 20-row window over five senders — with quotes,
    /// reactions and contact names — enriches every row through the
    /// window batches (same visible data as the old per-row path).
    #[test]
    fn open_enriches_window_with_quotes_reactions_and_names() {
        use crate::store::contacts::{ContactRow, upsert_contact};
        use crate::store::messages::set_reaction;
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for (n, name) in ["Ann", "Bob", "Cid", "Dan", "Eli"].iter().enumerate() {
            upsert_contact(
                &conn,
                &ContactRow {
                    jid: format!("s{n}@s.whatsapp.net"),
                    saved_name: name.to_string(),
                    ..ContactRow::default()
                },
            );
        }
        for ts in 1..=20 {
            let mut m = msg(&format!("m{ts}"), ts);
            m.sender = format!("s{}@s.whatsapp.net", ts % 5);
            m.kind = "text".into();
            m.body = format!("hello {ts}");
            if ts == 20 {
                m.quoted_id = Some("m1".into());
            }
            assert!(messages::upsert_message(&conn, &m));
        }
        set_reaction(&conn, CHAT, "m20", "s0@s.whatsapp.net", "👍", 21);
        set_reaction(&conn, CHAT, "m20", "s1@s.whatsapp.net", "👍", 22);
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert_eq!(s.rows().len(), 20);
        // Every sender resolved through the contact names, not the raw JID.
        assert!(
            s.rows()
                .iter()
                .all(|r| ["Ann", "Bob", "Cid", "Dan", "Eli"].contains(&r.sender_name.as_str()))
        );
        // Newest row carries its reactions and its quoted preview.
        let head = &s.rows()[0];
        assert_eq!(head.id, "m20");
        assert_eq!(head.reactions, ["👍 2"]);
        assert_eq!(head.quoted_body, "hello 1");
        assert_eq!(head.quoted_sender, "Bob");
        // Plain rows carry the minimal rich payload.
        assert!(
            s.rows()
                .iter()
                .all(|r| r.rich_data == "{\"type\":\"text\"}")
        );
    }

    /// Review r0 (Important): window batches must stay `(chat, id)`-scoped.
    /// The same message id in two chats must not share reactions or quoted
    /// previews (multi-chat windows like the Starred page).
    #[test]
    fn starred_window_scopes_batches_per_chat() {
        use crate::store::messages::{set_reaction, set_starred};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for chat in ["ca@s.whatsapp.net", "cb@s.whatsapp.net"] {
            let other = if chat.starts_with("ca@") {
                "alpha"
            } else {
                "beta"
            };
            for (id, body, ts) in [("m1", other, 1), ("m2", "filler", 2)] {
                assert!(messages::upsert_message(
                    &conn,
                    &messages::MessageRow {
                        chat: chat.into(),
                        id: id.into(),
                        sender: chat.into(),
                        body: body.into(),
                        kind: "text".into(),
                        ts,
                        ..Default::default()
                    }
                ));
                assert!(set_starred(&conn, chat, id, true));
            }
            let reply = messages::MessageRow {
                chat: chat.into(),
                id: "r".into(),
                sender: chat.into(),
                body: "reply".into(),
                kind: "text".into(),
                quoted_chat: Some(chat.into()),
                quoted_id: Some("m1".into()),
                ts: 3,
                ..Default::default()
            };
            assert!(messages::upsert_message(&conn, &reply));
            assert!(set_starred(&conn, chat, "r", true));
        }
        set_reaction(
            &conn,
            "ca@s.whatsapp.net",
            "m1",
            "x@s.whatsapp.net",
            "👍",
            4,
        );
        set_reaction(
            &conn,
            "cb@s.whatsapp.net",
            "m1",
            "y@s.whatsapp.net",
            "❤️",
            5,
        );
        let mut s = MessageState::new();
        s.open_starred(&conn);
        assert_eq!(s.rows().len(), 6);
        let row = |chat: &str, id: &str| {
            s.rows()
                .iter()
                .find(|r| r.chat == chat && r.id == id)
                .unwrap()
                .clone()
        };
        assert_eq!(row("ca@s.whatsapp.net", "m1").reactions, ["👍"]);
        assert_eq!(row("cb@s.whatsapp.net", "m1").reactions, ["❤️"]);
        assert_eq!(row("ca@s.whatsapp.net", "r").quoted_body, "alpha");
        assert_eq!(row("cb@s.whatsapp.net", "r").quoted_body, "beta");
    }

    /// Review r0 + brief Tests: statement-count assertion for `open`.
    /// Opening a window must issue a bounded number of statements that does
    /// not grow with the row count (no per-row N+1): the same 5-sender
    /// window costs the same for 20 and 40 stored rows. For the fixture
    /// below (every JID pre-recorded at intake, so no alias writes during
    /// `open`) the budget is 21 statements: chat resolve, locked check,
    /// page query, window canon, reactions batch and quoted batch (one
    /// each), plus per distinct sender one canon, one names and one avatar
    /// lookup. Media/quote batch helpers issue nothing when their id list
    /// is empty, and plain-text `rich_data` issues nothing.
    #[test]
    fn open_statement_count_is_bounded_and_row_independent() {
        use crate::store::contacts::{ContactRow, upsert_contact};
        use crate::store::messages::set_reaction;
        use crate::store::{test_query_count, test_reset_query_count};
        fn fixture(n: i64) -> (tempfile::TempDir, rusqlite::Connection) {
            let dir = tempfile::tempdir().unwrap();
            let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
            for (n, name) in ["Ann", "Bob", "Cid", "Dan", "Eli"].iter().enumerate() {
                upsert_contact(
                    &conn,
                    &ContactRow {
                        jid: format!("s{n}@s.whatsapp.net"),
                        saved_name: name.to_string(),
                        ..ContactRow::default()
                    },
                );
            }
            for ts in 1..=n {
                let mut m = msg(&format!("m{ts}"), ts);
                m.sender = format!("s{}@s.whatsapp.net", ts % 5);
                m.kind = "text".into();
                m.body = format!("hello {ts}");
                if ts == n {
                    m.quoted_id = Some(format!("m{}", n - 1));
                }
                assert!(messages::upsert_message(&conn, &m));
            }
            set_reaction(
                &conn,
                CHAT,
                &format!("m{n}"),
                "s0@s.whatsapp.net",
                "👍",
                n + 1,
            );
            (dir, conn)
        }
        let (_d, conn) = fixture(20);
        // Quoted target exists (m19), so no fallback lookup fires.
        test_reset_query_count();
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert_eq!(s.rows().len(), 20);
        assert_eq!(test_query_count(), 21);
        // Twice the stored rows (past the PAGE_SIZE 50 window), same
        // senders: identical cost. A per-row N+1 would double it.
        let (_d40, conn40) = fixture(80);
        test_reset_query_count();
        let mut s40 = MessageState::new();
        s40.open(&conn40, CHAT);
        assert_eq!(s40.rows().len(), 50);
        assert_eq!(test_query_count(), 21);
    }

    /// F2a item 4: the thumbnail cap is 48 KB — a 64 KB blob (valid under
    /// the old 256 KB cap) stays out of the `data:` URL.
    #[test]
    fn thumbnail_cap_is_48k() {
        use crate::store::media::{MediaRow, insert_media};
        assert_eq!(THUMB_BLOB_CAP, 48 * 1024);
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        insert_media(
            &conn,
            &MediaRow {
                id: "mid-64k".into(),
                mime: "image/jpeg".into(),
                size: 64 * 1024,
                local_path: Some("/tmp/x/mid-64k".into()),
                thumb_blob: Some(vec![0u8; 64 * 1024]),
                state: "cached".into(),
                ..MediaRow::default()
            },
        );
        let mut m = msg("m-64k", 1);
        m.kind = "image".into();
        m.media_id = Some("mid-64k".into());
        assert!(messages::upsert_message(&conn, &m));
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        let row = s.rows().iter().find(|r| r.id == "m-64k").unwrap();
        assert_eq!(row.thumbnail, String::new());
        assert_eq!(row.media_url, "file:///tmp/x/mid-64k");
    }

    /// PERF-3: `load_window` (the worker-runnable half of `open`) must
    /// produce exactly the window the synchronous `open` installs —
    /// same rows (grouping flags included), `has_more`, canonical JID —
    /// plus the mark-read command `open_chat` used to build afterwards.
    #[test]
    fn load_window_matches_sync_open() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, 75);
        conn.execute("UPDATE chats SET unread = 3 WHERE jid = ?1", [CHAT])
            .unwrap();
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        let w = load_window(&conn, CHAT, &HashSet::new());
        assert_eq!(w.canon, CHAT);
        assert_eq!(w.rows, s.rows().to_vec());
        assert_eq!(w.has_more, s.has_more());
        assert!(w.has_more);
        assert!(!w.locked);
        assert_eq!(w.mark_read, open_mark_read_command(&conn, CHAT));
        assert!(w.mark_read.is_some(), "unread chat must build mark-read");
    }

    /// PERF-3: a window loaded for a chat the user has already switched
    /// away from must not overwrite the newer open: `finish_open`
    /// refuses stale generations without touching state.
    #[test]
    fn finish_open_drops_stale_generation() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, 2);
        let mut other = msg("x1", 7);
        other.chat = "other@s.whatsapp.net".into();
        other.sender = "other@s.whatsapp.net".into();
        assert!(messages::upsert_message(&conn, &other));
        let mut s = MessageState::new();
        let g1 = s.begin_open(CHAT);
        assert!(s.loading());
        assert!(s.rows().is_empty());
        let g2 = s.begin_open("other@s.whatsapp.net");
        assert_ne!(g1, g2);
        let stale = load_window(&conn, CHAT, &HashSet::new());
        assert!(!s.finish_open(g1, stale), "stale generation must drop");
        assert!(s.rows().is_empty());
        assert!(s.loading(), "still waiting on the current generation");
        let fresh = load_window(&conn, "other@s.whatsapp.net", &HashSet::new());
        assert!(s.finish_open(g2, fresh));
        assert!(!s.loading());
        assert_eq!(s.chat(), "other@s.whatsapp.net");
        assert_eq!(s.rows().len(), 1);
        assert_eq!(s.rows()[0].id, "x1");
    }

    /// PERF-3: the lock gate rides inside the loaded window — rows stay
    /// withheld until the chat JID is in the authed set.
    #[test]
    fn locked_chat_window_is_empty_until_authed() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, 3);
        conn.execute("UPDATE chats SET locked = 1 WHERE jid = ?1", [CHAT])
            .unwrap();
        let w = load_window(&conn, CHAT, &HashSet::new());
        assert!(w.locked);
        assert!(w.rows.is_empty());
        assert!(!w.has_more);
        assert_eq!(w.mark_read, None);
        let authed: HashSet<String> = [CHAT.into()].into();
        let w2 = load_window(&conn, CHAT, &authed);
        assert!(!w2.locked);
        assert_eq!(w2.rows.len(), 3);
        // The gated window also installs cleanly (empty + not loading).
        let mut s = MessageState::new();
        let g = s.begin_open(CHAT);
        assert!(s.finish_open(g, w));
        assert!(s.rows().is_empty());
        assert!(!s.loading());
    }

    /// PERF-3: while a window loads, timeline backlog events hold
    /// (the Qt `flush_backlog` decision below); once `finish_open`
    /// installs the snapshot taken before the message arrived, the
    /// held insert applies exactly once — not lost, not duplicated.
    #[test]
    fn backlog_held_while_loading() {
        // The hold rule itself: loading holds everything except
        // logout/onboarding, which always act immediately.
        let incoming = DomainEvent::Delta(ModelDelta::MessagesInserted {
            chat: CHAT.into(),
            rows: 1,
        });
        assert!(backlog_must_hold(true, std::slice::from_ref(&incoming)));
        assert!(!backlog_must_hold(false, std::slice::from_ref(&incoming)));
        assert!(!backlog_must_hold(true, &[DomainEvent::NeedsOnboarding]));
        assert!(!backlog_must_hold(
            true,
            &[DomainEvent::LoggedOut {
                account_id: "test".into(),
                reason: "LoggedOut".into(),
                message: "unlinked".into(),
            }]
        ));
        // The state sequence the held backlog drains through.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, 2);
        let mut s = MessageState::new();
        let generation = s.begin_open(CHAT);
        let window = load_window(&conn, CHAT, &HashSet::new());
        // A message arrives (and its event queues behind the load).
        assert!(messages::upsert_message(&conn, &msg("m3", 3)));
        assert!(s.loading());
        assert!(s.rows().is_empty(), "nothing applies while loading");
        assert!(s.finish_open(generation, window));
        assert_eq!(
            s.rows().iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
            ["m2", "m1"],
            "the snapshot predates m3"
        );
        // Drain: the held insert lands at the head exactly once.
        let plan = s.plan_head(&conn, 1);
        assert_eq!(
            plan.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["m3"]
        );
        assert_eq!(
            s.commit_head(plan),
            Some(ModelOp::BeginInsertRows { first: 0, last: 0 })
        );
        assert_eq!(
            s.rows().iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["m3", "m2", "m1"]
        );
        assert!(
            s.plan_head(&conn, 1).is_empty(),
            "redelivery must not duplicate the held row"
        );
    }

    /// PERF-3: `load_window` is pure over its connection — a spawned
    /// thread with its own `open_app_db` handle loads the same window
    /// the GUI thread's synchronous open produces.
    #[test]
    fn load_window_runs_on_a_spawned_thread() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        {
            let conn = crate::store::open_p1(&path, KEY).unwrap();
            seed(&conn, 75);
        }
        let thread_path = path.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let conn = crate::store::open_app_db(&thread_path, KEY).unwrap();
            let window = load_window(&conn, CHAT, &HashSet::new());
            tx.send(window).unwrap();
        });
        let window = rx.recv().unwrap();
        handle.join().unwrap();
        assert_eq!(window.rows.len(), 50);
        assert!(window.has_more);
        assert_eq!(window.rows[0].id, "m75");
        let conn = crate::store::open_p1(&path, KEY).unwrap();
        let mut s = MessageState::new();
        s.open(&conn, CHAT);
        assert_eq!(window.rows, s.rows().to_vec());
        assert_eq!(window.canon, s.chat());
    }

    #[test]
    fn base64_encoder_matches_rfc_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(&[0xff, 0xd8, 0x01]), "/9gB");
    }
    #[test]
    fn t39_tick_roles_separate_ack_and_played() {
        assert_eq!(tick_label("sent"), "Sent");
        assert_eq!(tick_label("server_ack"), "Received by server");
        assert_eq!(tick_label("played"), "Listened");
        assert_eq!(tick_label("read"), "Read");
        assert_ne!(tick_icon("sent"), tick_icon("server_ack"));
        assert_eq!(tick_icon("played"), "blue-double");
        assert_ne!(tick_label("read"), tick_label("played"));
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for (id, status) in [("a", "sent"), ("b", "server_ack"), ("c", "played")] {
            let mut r = msg(id, 1);
            r.status = status.into();
            r.from_me = true;
            assert!(messages::upsert_message(&conn, &r));
        }
        let s = open_with(&conn, 0);
        // newest-first by ts tie: insertion order reversed by page query;
        // find rows by id instead of assuming positions.
        let idx = |id: &str| s.rows().iter().position(|r| r.id == id).unwrap();
        assert!(matches!(
            s.cell(idx("b"), ROLE_SERVER_ACK),
            Cell::Bool(true)
        ));
        assert!(matches!(
            s.cell(idx("a"), ROLE_SERVER_ACK),
            Cell::Bool(false)
        ));
        assert!(matches!(s.cell(idx("c"), ROLE_PLAYED), Cell::Bool(true)));
        assert!(matches!(s.cell(idx("c"), ROLE_TICK_LABEL), Cell::Text(ref v) if v == "Listened"));
        assert_eq!(media_state_for("failed", true, false), "failed");
        assert_eq!(media_state_for("sent", true, true), "missing");
        assert_eq!(media_state_for("sent", true, false), "ready");
        assert_eq!(media_state_for("sent", false, true), "");
    }

    #[test]
    fn t39_single_player_and_persisted_rate() {
        let mut s = MessageState::new();
        assert_eq!(s.play_audio("m1").as_deref(), None);
        assert_eq!(s.play_audio("m2").as_deref(), Some("m1"));
        assert_eq!(s.playing_id(), Some("m2"));
        s.stop_audio("m2");
        assert_eq!(s.playing_id(), None);
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert_eq!(load_audio_rate_percent(&conn), 100);
        assert!(store_audio_rate_percent(&conn, 137));
        assert_eq!(load_audio_rate_percent(&conn), 125);
        assert!(store_audio_rate_percent(&conn, 999));
        assert_eq!(load_audio_rate_percent(&conn), 200);
    }

    #[test]
    fn t56_global_search_json_and_media_filter() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: CHAT.into(),
                ..Default::default()
            },
        );
        let mut a = msg("a1", 5);
        a.body = "needle link https://example.com/page".into();
        assert!(messages::upsert_message(&conn, &a));
        let mut b = msg("b1", 6);
        b.kind = "image".into();
        b.body = "needle photo".into();
        b.media_id = Some("mb".into());
        assert!(messages::upsert_message(&conn, &b));
        let hits: serde_json::Value =
            serde_json::from_str(&global_search_json(&conn, "needle", "", false, 50)).unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 2);
        assert_eq!(hits[0]["chat"], CHAT);
        let media_hits: serde_json::Value =
            serde_json::from_str(&global_search_json(&conn, "needle", "", true, 50)).unwrap();
        assert_eq!(media_hits.as_array().unwrap().len(), 1);
        let gallery: serde_json::Value =
            serde_json::from_str(&global_media_json(&conn, "document", 50)).unwrap();
        assert_eq!(gallery.as_array().unwrap().len(), 0);
        let gallery2: serde_json::Value =
            serde_json::from_str(&global_media_json(&conn, "image", 50)).unwrap();
        assert_eq!(gallery2.as_array().unwrap().len(), 1);
        let links: serde_json::Value =
            serde_json::from_str(&chat_links_json(&conn, CHAT, 50)).unwrap();
        assert_eq!(links.as_array().unwrap().len(), 1);
        assert_eq!(links[0]["link"], "https://example.com/page");
    }

    #[test]
    fn t56_jump_with_paging_finds_outside_window_and_exhausts_honestly() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut s = open_with(&conn, 80);
        // Window holds the newest 50 (m80..m31); m1 is outside it.
        assert_eq!(s.rows().len(), 50);
        assert_eq!(s.jump_to_id("m1"), None);
        let idx = s
            .jump_with_paging(&conn, "m1", 10)
            .expect("paging must reach m1");
        assert_eq!(s.rows()[idx].id, "m1");
        assert_eq!(s.jump_to_id("m1"), Some(idx));
        // Missing id: pages exhausted, has_more cleared, honest None.
        let mut s2 = MessageState::new();
        s2.open(&conn, CHAT);
        assert_eq!(s2.jump_with_paging(&conn, "ghost", 10), None);
        assert!(!s2.has_more(), "exhausted paging must clear has_more");
        assert_eq!(s2.rows().len(), 80);
    }

    #[test]
    fn t56_pinned_json_lists_fresh_pins_and_hides_locked() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: CHAT.into(),
                ..Default::default()
            },
        );
        assert!(messages::upsert_message(&conn, &msg("p1", 5)));
        assert!(messages::upsert_message(&conn, &msg("p2", 6)));
        assert!(messages::set_message_pinned(
            &conn,
            CHAT,
            "p1",
            true,
            1_700_000_000
        ));
        let pinned: serde_json::Value =
            serde_json::from_str(&pinned_json(&conn, 50, 1_700_000_100)).unwrap();
        assert_eq!(pinned.as_array().unwrap().len(), 1);
        assert_eq!(pinned[0]["chat"], CHAT);
        assert_eq!(pinned[0]["id"], "p1");
        assert_eq!(pinned[0]["snippet"], "body p1");
        // Expired pin (older than the 30-day cap at `now`) never lists.
        assert!(messages::set_message_pinned(&conn, CHAT, "p2", true, 100));
        let pinned: serde_json::Value =
            serde_json::from_str(&pinned_json(&conn, 50, 1_700_000_100)).unwrap();
        assert_eq!(pinned.as_array().unwrap().len(), 1);
        // Locked chats never leak pinned rows (same rule as search hits).
        assert!(
            conn.execute(
                "UPDATE chats SET locked = 1 WHERE jid = ?1",
                rusqlite::params![CHAT]
            )
            .is_ok()
        );
        let pinned: serde_json::Value =
            serde_json::from_str(&pinned_json(&conn, 50, 1_700_000_100)).unwrap();
        assert_eq!(pinned.as_array().unwrap().len(), 0);
    }

    #[test]
    fn t39_pin_search_jump_and_view_once_payload() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: CHAT.into(),
                ..Default::default()
            },
        );
        let mut hello = msg("h1", 5);
        hello.body = "hello needle world".into();
        assert!(messages::upsert_message(&conn, &hello));
        let mut vo = msg("vo1", 6);
        vo.kind = "image".into();
        vo.view_once = true;
        vo.media_id = Some("media-vo".into());
        vo.body = String::new();
        assert!(messages::upsert_message(&conn, &vo));
        // Pin: command shape + role after the store write.
        assert_eq!(
            pin_command(CHAT, "h1", true),
            Command::PinMessage {
                chat: CHAT.to_string(),
                target_id: "h1".to_string(),
                pinned: true,
            }
        );
        assert!(messages::set_message_pinned(&conn, CHAT, "h1", true, 100));
        let s = open_with(&conn, 0);
        let idx = s.rows().iter().position(|r| r.id == "h1").unwrap();
        assert!(matches!(s.cell(idx, ROLE_PINNED), Cell::Bool(true)));
        assert_eq!(s.jump_to_id("h1"), Some(idx));
        assert_eq!(s.jump_to_id("nope"), None);
        let hits = search_in_chat(&conn, CHAT, "needle");
        assert_eq!(hits, ["h1"]);
        // View-once: payload exposed WITHOUT consuming; row intact.
        let payload = view_once_payload_json(&conn, CHAT, "vo1").expect("payload");
        let v: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(v["mediaId"], "media-vo");
        assert_eq!(v["kind"], "image");
        assert!(
            messages::message_by_id(&conn, CHAT, "vo1")
                .unwrap()
                .media_id
                .is_some()
        );
        // After consume: no payload (opened state).
        assert!(messages::consume_view_once(&conn, CHAT, "vo1").is_some());
        assert!(view_once_payload_json(&conn, CHAT, "vo1").is_none());
    }

    #[test]
    fn t46_remainder_detail_and_guests_json() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: CHAT.into(),
                ..Default::default()
            },
        );
        assert!(messages::upsert_message(&conn, &msg("h1", 5)));
        messages::set_reaction(&conn, CHAT, "h1", "a@s.whatsapp.net", "👍", 110);
        messages::set_reaction(&conn, CHAT, "h1", "b@s.whatsapp.net", "❤️", 111);
        let raw = reactions_detail_json(&conn, CHAT, "h1");
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 2);
        assert_eq!(v[0]["reactor"], "a@s.whatsapp.net");
        assert_eq!(v[0]["emoji"], "👍");
        assert_eq!(v[1]["reactor"], "b@s.whatsapp.net");
        assert!(messages::record_event_response(
            &conn,
            CHAT,
            "h1",
            "a@s.whatsapp.net",
            "going",
            10
        ));
        let raw = event_guests_json(&conn, CHAT, "h1");
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["participant"], "a@s.whatsapp.net");
        assert_eq!(v[0]["response"], "going");
        assert_eq!(event_guests_json(&conn, CHAT, "nope"), "[]");
    }

    #[test]
    fn t51_safe_download_name_and_save_copy() {
        assert_eq!(
            safe_download_name("file:///tmp/photo.jpg").as_deref(),
            Some("photo.jpg")
        );
        // Anti-traversal: only the final component survives.
        assert_eq!(
            safe_download_name("file:///../../etc/passwd").as_deref(),
            Some("passwd")
        );
        assert_eq!(
            safe_download_name("file:///tmp/my%20photo!.png").as_deref(),
            Some("my_photo_.png")
        );
        assert_eq!(safe_download_name("https://x/y.jpg"), None);
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("cached.jpg");
        std::fs::write(&src, b"jpeg-bytes").unwrap();
        let out_dir = dir.path().join("Downloads");
        let url = format!("file://{}", src.display());
        let saved = save_media_to_downloads_in(&url, &out_dir).expect("save");
        assert_eq!(saved, "cached.jpg");
        assert_eq!(
            std::fs::read(out_dir.join("cached.jpg")).unwrap(),
            b"jpeg-bytes"
        );
        // Empty chat galleries serialize as an empty array.
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert_eq!(chat_media_json(&conn, CHAT), "[]");
    }

    #[test]
    fn t39_rich_data_carries_own_vote_and_w5_commands() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: CHAT.into(),
                ..Default::default()
            },
        );
        conn.execute("INSERT INTO account(id, pn) VALUES ('acc', 'me')", [])
            .unwrap();
        let mut poll = msg("poll1", 7);
        poll.kind = "poll".into();
        poll.body = "Lunch?".into();
        poll.content_blob = Some(crate::backend::structured::poll_blob_with_secret(
            &["Pizza".to_string(), "Burger".to_string()],
            &[7u8; 32],
        ));
        assert!(messages::upsert_message(&conn, &poll));
        messages::record_poll_vote(
            &conn,
            CHAT,
            "poll1",
            "me@s.whatsapp.net",
            &crate::backend::structured::option_hash_hex("Pizza"),
            9,
        );
        let s = open_with(&conn, 0);
        let idx = s.rows().iter().position(|r| r.id == "poll1").unwrap();
        let rich = s.cell(idx, ROLE_RICH_DATA);
        let Cell::Text(json) = rich else {
            panic!("rich")
        };
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["myVote"], serde_json::json!([0]));
        // W5 command builders (vote/RSVP/create/location).
        assert_eq!(
            vote_poll_command(CHAT, "poll1", "Pizza"),
            Command::VotePoll {
                chat: CHAT.to_string(),
                poll_id: "poll1".to_string(),
                option: "Pizza".to_string(),
            }
        );
        assert_eq!(
            respond_event_command(CHAT, "ev1", "going", 2),
            Command::RespondEvent {
                chat: CHAT.to_string(),
                event_id: "ev1".to_string(),
                response: "going".to_string(),
                extra_guests: Some(2),
            }
        );
        assert!(matches!(
            create_poll_command(CHAT, "Q?", "A,B", 1),
            Some(Command::CreatePoll { .. })
        ));
        assert!(matches!(
            send_location_command(CHAT, 1.5, 2.5, "Place", ""),
            Some(Command::SendLocation { .. })
        ));
        let ev = create_event_command(CHAT, "Party", "", 0, 0, "", "", None, None, false, true);
        assert!(matches!(ev, Some(Command::CreateEvent { .. })));
    }
}
