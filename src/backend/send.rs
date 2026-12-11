// SPDX-License-Identifier: GPL-3.0-or-later
//! Send path with optimistic pending rows (Task 9).
//!
//! [`send_text`] inserts the `pending` row first, then drives the link: the
//! row exists before the network resolves, so a crash or a failed send never
//! loses the user's text. `SendResult`/server-ack/receipts advance
//! `pending → sent → server_ack → delivered → read`; failures land on
//! `failed` and a retry is a fresh [`send_text`] call (new `req_id`).
//!
//! The actor (L1b file, wired separately) maps
//! `Command::{SendText, MarkRead, SubscribePresence}` onto [`send_text`],
//! [`mark_read`] and [`subscribe_presence`]; send outcomes return on the
//! delta path as `ModelDelta::SendResult`. This module never touches cxx-qt;
//! crate I/O goes through [`SendLink`] (faked in tests, [`ClientLink`] live).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use rusqlite::Connection;
use whatsapp_rust::Jid;
use whatsapp_rust::client::Client;
use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::waproto::whatsapp as wa;

use super::media::UploadedMedia;
use super::messages::history::SharedDb;
use super::messages::{DomainEvent, ErrorCode, EventSink, ModelDelta, ReceiptMark};
use crate::store::chats::resolve_canonical;
use crate::store::messages::{MessageRow, upsert_message};

/// Outgoing message lifecycle stored in `messages.status`.
pub const STATUS_PENDING: &str = "pending";
/// Send accepted by the server (`SendResult`).
pub const STATUS_SENT: &str = "sent";
/// Server ack for the message id.
pub const STATUS_SERVER_ACK: &str = "server_ack";
/// Peer delivery receipt.
pub const STATUS_DELIVERED: &str = "delivered";
/// Peer read receipt.
pub const STATUS_READ: &str = "read";
/// Send failed; retry is a fresh [`send_text`] call.
pub const STATUS_FAILED: &str = "failed";

/// Send-path failure, mapped onto [`ErrorCode`] for the delta path.
#[derive(Debug, Clone, PartialEq)]
pub enum SendError {
    /// `chat` is empty or not a parseable JID; no row is written.
    InvalidChat(String),
    /// The link call failed; the pending row is marked [`STATUS_FAILED`].
    Link(String),
    /// The store call failed.
    Storage(String),
}

impl SendError {
    fn code(&self) -> ErrorCode {
        match self {
            SendError::InvalidChat(_) => ErrorCode::Internal,
            SendError::Link(_) => ErrorCode::Link,
            SendError::Storage(_) => ErrorCode::Storage,
        }
    }
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // The inner string is the raw chat JID (a phone number): never
            // surface it in error text (logs or UI).
            SendError::InvalidChat(_) => write!(f, "invalid chat JID"),
            SendError::Link(e) => write!(f, "link error: {e}"),
            SendError::Storage(e) => write!(f, "storage error: {e}"),
        }
    }
}

/// A full quote for the wire (T20): stanza id plus, when the quoted row
/// is in the store, the group participant, the remote JID and a preview
/// of the quoted message by kind. Resolved backend-side
/// ([`quote_info_for`]) before the link call.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteInfo {
    pub stanza_id: String,
    pub participant: Option<String>,
    pub remote_jid: Option<String>,
    pub quoted: Option<wa::Message>,
}

/// Build the wire `ContextInfo` for one full quote (T20).
pub fn context_info(quote: &QuoteInfo) -> wa::ContextInfo {
    use whatsapp_rust::waproto::protobuf::MessageField;
    let mut ctx = wa::ContextInfo::default();
    ctx.stanza_id = Some(quote.stanza_id.clone());
    ctx.participant = quote.participant.clone();
    ctx.remote_jid = quote.remote_jid.clone();
    if let Some(q) = &quote.quoted {
        ctx.quoted_message = MessageField::some(q.clone());
    }
    ctx
}

/// T49: text proto context — quote context (when quoting) plus the
/// wire `mentionedJid` list from composer @mentions. A mentions-only
/// send (no quote) still needs a context carrier.
pub fn text_context_info(
    quote: Option<&QuoteInfo>,
    mentioned_jids: &[String],
) -> wa::ContextInfo {
    let mut ctx = quote.map(context_info).unwrap_or_default();
    ctx.mentioned_jid = mentioned_jids.to_vec();
    ctx
}

/// Preview proto for one stored row, by kind (T20 quote snippet): text
/// rides as `conversation`, media kinds carry their caption.
fn quoted_preview(row: &MessageRow) -> wa::Message {
    use whatsapp_rust::waproto::protobuf::MessageField;
    let caption = (!row.body.is_empty()).then(|| row.body.clone());
    let mut msg = wa::Message::default();
    match row.kind.as_str() {
        "image" => {
            let mut m = wa::message::ImageMessage::default();
            m.caption = caption;
            msg.image_message = MessageField::some(m);
        }
        "video" | "ptv" => {
            let mut m = wa::message::VideoMessage::default();
            m.caption = caption;
            msg.video_message = MessageField::some(m);
        }
        "document" => {
            let mut m = wa::message::DocumentMessage::default();
            m.caption = caption;
            msg.document_message = MessageField::some(m);
        }
        "audio" | "ptt" => {
            msg.audio_message = MessageField::some(wa::message::AudioMessage::default());
        }
        "sticker" => {
            msg.sticker_message = MessageField::some(wa::message::StickerMessage::default());
        }
        _ => {
            if !row.body.is_empty() {
                msg.conversation = caption;
            }
        }
    }
    msg
}

/// Resolve the full quote for `(canonical_chat, quoted_id)` from the
/// store (T20). A missing row degrades to the bare stanza id (the old
/// behaviour) — never an error, never a wrong participant.
pub fn quote_info_for(deps: &SendDeps, canonical_chat: &str, quoted_id: &str) -> QuoteInfo {
    let row = {
        let conn = lock_db(deps);
        crate::store::messages::message_by_id(&conn, canonical_chat, quoted_id)
    };
    let Some(row) = row else {
        return QuoteInfo {
            stanza_id: quoted_id.to_string(),
            participant: None,
            remote_jid: None,
            quoted: None,
        };
    };
    let is_group = canonical_chat
        .parse::<Jid>()
        .map(|j| j.is_group())
        .unwrap_or_else(|_| canonical_chat.ends_with("@g.us"));
    QuoteInfo {
        stanza_id: quoted_id.to_string(),
        participant: is_group.then(|| row.sender.clone()),
        remote_jid: is_group.then(|| canonical_chat.to_string()),
        quoted: Some(quoted_preview(&row)),
    }
}

/// Transport behind the send path: faked in tests, [`ClientLink`] in production.
///
/// Verified against `labs/whatsapp-rust` (v0.8.0 tag): `Client::send_message`
/// / `send_text` (`src/send/mod.rs`), `Client::mark_as_read` (`src/receipt.rs`),
/// `Presence::subscribe` (`src/features/presence.rs`),
/// `Chatstate::{send_composing, send_paused}` (`src/features/chatstate.rs`).
#[async_trait]
pub trait SendLink: Send + Sync {
    /// Send `body` (quoting `quoted_id` when set); resolves to the server id.
    async fn send_text_message(
        &self,
        chat: &str,
        body: String,
        quote: Option<QuoteInfo>,
    ) -> Result<String, SendError>;
    /// T49: text send carrying composer @mentions on the wire
    /// context. Default ignores mentions (offline fakes stay valid);
    /// `ClientLink` stamps `ContextInfo.mentionedJid`.
    async fn send_text_message_mentions(
        &self,
        chat: &str,
        body: String,
        quote: Option<QuoteInfo>,
        mentioned_jids: Vec<String>,
    ) -> Result<String, SendError> {
        let _ = mentioned_jids;
        self.send_text_message(chat, body, quote).await
    }
    /// Send one already-uploaded media object (M-C1, F5a): builds the
    /// `wa::Message` media proto from `uploaded`'s CDN coordinates and
    /// resolves to the server id. `caption` rides image/video/document
    /// protos; audio/sticker carry none.
    #[allow(clippy::too_many_arguments)]
    async fn send_media_message(
        &self,
        chat: &str,
        kind: &str,
        mime: &str,
        caption: String,
        quote: Option<QuoteInfo>,
        view_once: bool,
        uploaded: &UploadedMedia,
    ) -> Result<String, SendError>;
    /// Send read receipts for `(sender, id)` pairs, grouped per sender.
    async fn send_read_receipt(
        &self,
        chat: &str,
        message_ids: Vec<(String, String)>,
    ) -> Result<(), SendError>;
    /// Subscribe to presence updates for `chat`.
    async fn subscribe_presence(&self, chat: &str) -> Result<(), SendError>;
    /// Typing in (`true`) / out (`false`) for `chat`.
    async fn set_typing(&self, chat: &str, typing: bool) -> Result<(), SendError>;
    /// Recording presence for `chat` (W6/T33, Task 19 motor consumer):
    /// `true` announces the recording verb while a PTT is captured.
    /// Default refuses so fakes stay offline-capable; `ClientLink` uses
    /// `Chatstate::send_recording` (v0.8.0 `features/chatstate.rs:49`).
    async fn set_recording(&self, _chat: &str, _recording: bool) -> Result<(), SendError> {
        Err(SendError::Link(
            "recording presence needs a live link".to_string(),
        ))
    }
    /// Send a static location pin (T26). Default refuses so fakes that
    /// never exercise it stay offline-capable; `ClientLink` builds the
    /// `LocationMessage` proto (WN `send_location` shape).
    async fn send_location_message(
        &self,
        _chat: &str,
        _loc: &crate::backend::structured::LocationBlob,
    ) -> Result<String, SendError> {
        Err(SendError::Link("location needs a live link".to_string()))
    }
}

/// Offline [`SendLink`]: every call fails as [`SendError::Link`]. The actor
/// uses it when no link runs so `Command::SendText` still inserts its
/// pending row and marks it `failed` (explicit `SendResult{Link}`) instead
/// of dropping the command silently.
pub struct NoLink;

#[async_trait]
impl SendLink for NoLink {
    async fn send_text_message(
        &self,
        _chat: &str,
        _body: String,
        _quote: Option<QuoteInfo>,
    ) -> Result<String, SendError> {
        Err(SendError::Link("not connected".to_string()))
    }

    async fn send_media_message(
        &self,
        _chat: &str,
        _kind: &str,
        _mime: &str,
        _caption: String,
        _quote: Option<QuoteInfo>,
        _view_once: bool,
        _uploaded: &UploadedMedia,
    ) -> Result<String, SendError> {
        Err(SendError::Link("not connected".to_string()))
    }

    async fn send_read_receipt(
        &self,
        _chat: &str,
        _message_ids: Vec<(String, String)>,
    ) -> Result<(), SendError> {
        Err(SendError::Link("not connected".to_string()))
    }

    async fn subscribe_presence(&self, _chat: &str) -> Result<(), SendError> {
        Err(SendError::Link("not connected".to_string()))
    }

    async fn set_typing(&self, _chat: &str, _typing: bool) -> Result<(), SendError> {
        Err(SendError::Link("not connected".to_string()))
    }
}

/// Live [`SendLink`] over `whatsapp_rust::client::Client`.
pub struct ClientLink {
    client: Arc<Client>,
}

impl ClientLink {
    /// Wrap a connected client (from `BotHandle::client()`).
    pub fn new(client: Arc<Client>) -> Self {
        Self { client }
    }

    fn parse_jid(chat: &str) -> Result<Jid, SendError> {
        if chat.is_empty() {
            return Err(SendError::InvalidChat(chat.to_string()));
        }
        chat.parse::<Jid>()
            .map_err(|_| SendError::InvalidChat(chat.to_string()))
    }
}

#[async_trait]
impl SendLink for ClientLink {
    async fn send_text_message(
        &self,
        chat: &str,
        body: String,
        quote: Option<QuoteInfo>,
    ) -> Result<String, SendError> {
        self.send_text_message_mentions(chat, body, quote, Vec::new())
            .await
    }

    async fn send_text_message_mentions(
        &self,
        chat: &str,
        body: String,
        quote: Option<QuoteInfo>,
        mentioned_jids: Vec<String>,
    ) -> Result<String, SendError> {
        let to = Self::parse_jid(chat)?;
        let msg = if quote.is_some() || !mentioned_jids.is_empty() {
            wa::Message::text_with_context(body, text_context_info(quote.as_ref(), &mentioned_jids))
        } else {
            wa::Message::text(body)
        };
        self.client
            .send_message(to, msg)
            .await
            .map(|r| r.message_id.to_string())
            .map_err(|e| SendError::Link(e.to_string()))
    }

    async fn send_media_message(
        &self,
        chat: &str,
        kind: &str,
        mime: &str,
        caption: String,
        quote: Option<QuoteInfo>,
        view_once: bool,
        uploaded: &UploadedMedia,
    ) -> Result<String, SendError> {
        let to = Self::parse_jid(chat)?;
        let msg = build_media_message(kind, mime, caption, quote, view_once, uploaded)?;
        self.client
            .send_message(to, msg)
            .await
            .map(|r| r.message_id.to_string())
            .map_err(|e| SendError::Link(e.to_string()))
    }

    async fn send_read_receipt(
        &self,
        chat: &str,
        message_ids: Vec<(String, String)>,
    ) -> Result<(), SendError> {
        if message_ids.is_empty() {
            return Ok(());
        }
        let chat_jid = Self::parse_jid(chat)?;
        // Group receipts per sender: group messages name their sender, DMs
        // send unattributed (matches `mark_as_read`'s contract).
        let mut by_sender: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for (sender, id) in &message_ids {
            by_sender
                .entry(sender.clone())
                .or_default()
                .push(id.clone());
        }
        for (sender, ids) in &by_sender {
            let sender_jid: Jid = sender
                .parse()
                .map_err(|_| SendError::InvalidChat(sender.clone()))?;
            let sender_ref = chat_jid.is_group().then_some(&sender_jid);
            let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
            self.client
                .mark_as_read(&chat_jid, sender_ref, &refs)
                .await
                .map_err(|e| SendError::Link(e.to_string()))?;
        }
        Ok(())
    }

    async fn subscribe_presence(&self, chat: &str) -> Result<(), SendError> {
        let jid = Self::parse_jid(chat)?;
        self.client
            .presence()
            .subscribe(jid)
            .await
            .map_err(|e| SendError::Link(e.to_string()))
    }

    async fn set_typing(&self, chat: &str, typing: bool) -> Result<(), SendError> {
        let jid = Self::parse_jid(chat)?;
        let chatstate = self.client.chatstate();
        if typing {
            chatstate.send_composing(&jid).await
        } else {
            chatstate.send_paused(&jid).await
        }
        .map_err(|e| SendError::Link(e.to_string()))
    }

    /// T33: recording verb via `Chatstate::send_recording`; stopping
    /// (`false`) falls back to the paused chatstate (the crate has no
    /// stop-recording stanza, presence simply expires per its TTL).
    async fn set_recording(&self, chat: &str, recording: bool) -> Result<(), SendError> {
        let jid = Self::parse_jid(chat)?;
        let chatstate = self.client.chatstate();
        if recording {
            chatstate
                .send_recording(&jid)
                .await
                .map_err(|e| SendError::Link(e.to_string()))
        } else {
            chatstate
                .send_paused(&jid)
                .await
                .map_err(|e| SendError::Link(e.to_string()))
        }
    }

    /// T26: static location pin — `LocationMessage` proto mirroring WN
    /// `send_location` (ops.rs:482); non-finite coords refused here too.
    async fn send_location_message(
        &self,
        chat: &str,
        loc: &crate::backend::structured::LocationBlob,
    ) -> Result<String, SendError> {
        if !loc.lat.is_finite() || !loc.lng.is_finite() {
            return Err(SendError::Link("invalid coordinates".to_string()));
        }
        let to = Self::parse_jid(chat)?;
        let mut proto = wa::message::LocationMessage::default();
        proto.degrees_latitude = Some(loc.lat);
        proto.degrees_longitude = Some(loc.lng);
        proto.name = loc.name.clone();
        proto.address = loc.address.clone();
        let mut msg = wa::Message::default();
        msg.location_message = whatsapp_rust::waproto::protobuf::MessageField::some(proto);
        self.client
            .send_message(to, msg)
            .await
            .map(|r| r.message_id.to_string())
            .map_err(|e| SendError::Link(e.to_string()))
    }
}

/// Build the `wa::Message` media proto for one uploaded object (M-C1,
/// F5a): CDN coordinates from `uploaded` (direct path, media key, both
/// SHA-256s, length), `mime`/`caption` from the command. Field names
/// verified against the pinned `waproto` definitions (`ImageMessage`,
/// `VideoMessage`, `DocumentMessage`, `AudioMessage`, `StickerMessage`)
/// and the intake classifier in `translate`. An unknown `kind` is an
/// explicit link error — never a silent text send.
pub fn build_media_message(
    kind: &str,
    mime: &str,
    caption: String,
    quote: Option<QuoteInfo>,
    view_once: bool,
    up: &UploadedMedia,
) -> Result<wa::Message, SendError> {
    let view_once_flag = view_once.then_some(true);
    use whatsapp_rust::waproto::protobuf::MessageField;
    let ctx = quote.map(|q| context_info(&q));
    let url = (!up.url.is_empty()).then(|| up.url.clone());
    let caption = (!caption.is_empty()).then_some(caption);
    let mut msg = wa::Message::default();
    match kind {
        "image" => {
            let mut m = wa::message::ImageMessage::default();
            m.url = url;
            m.mimetype = Some(mime.to_string());
            m.caption = caption;
            m.file_sha256 = Some(up.file_sha256.to_vec());
            m.file_length = Some(up.file_length);
            m.media_key = Some(up.media_key.to_vec());
            m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            m.direct_path = Some(up.direct_path.clone());
            m.view_once = view_once_flag;
            m.context_info = ctx.map(MessageField::some).unwrap_or_default();
            msg.image_message = MessageField::some(m);
        }
        "video" => {
            let mut m = wa::message::VideoMessage::default();
            m.url = url;
            m.mimetype = Some(mime.to_string());
            m.file_sha256 = Some(up.file_sha256.to_vec());
            m.file_length = Some(up.file_length);
            m.media_key = Some(up.media_key.to_vec());
            m.caption = caption;
            m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            m.direct_path = Some(up.direct_path.clone());
            m.jpeg_thumbnail = up.jpeg_thumbnail.clone();
            m.view_once = view_once_flag;
            m.context_info = ctx.map(MessageField::some).unwrap_or_default();
            msg.video_message = MessageField::some(m);
        }
        // W6/T34: PTV rides `ptv_message`, never plain `video_message`
        // (WN materialize kind split; intake T12 reads it back as "ptv").
        "ptv" => {
            let mut m = wa::message::VideoMessage::default();
            m.url = url;
            m.mimetype = Some(mime.to_string());
            m.file_sha256 = Some(up.file_sha256.to_vec());
            m.file_length = Some(up.file_length);
            m.media_key = Some(up.media_key.to_vec());
            m.caption = caption;
            m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            m.direct_path = Some(up.direct_path.clone());
            m.jpeg_thumbnail = up.jpeg_thumbnail.clone();
            m.seconds = up.seconds;
            m.width = up.width;
            m.height = up.height;
            m.view_once = view_once_flag;
            m.context_info = ctx.map(MessageField::some).unwrap_or_default();
            msg.ptv_message = MessageField::some(m);
        }
        "document" => {
            let mut m = wa::message::DocumentMessage::default();
            m.url = url;
            m.mimetype = Some(mime.to_string());
            m.file_sha256 = Some(up.file_sha256.to_vec());
            m.file_length = Some(up.file_length);
            m.media_key = Some(up.media_key.to_vec());
            m.caption = caption;
            m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            m.direct_path = Some(up.direct_path.clone());
            m.context_info = ctx.map(MessageField::some).unwrap_or_default();
            msg.document_message = MessageField::some(m);
        }
        "audio" => {
            let mut m = wa::message::AudioMessage::default();
            m.url = url;
            m.mimetype = Some(mime.to_string());
            m.file_sha256 = Some(up.file_sha256.to_vec());
            m.file_length = Some(up.file_length);
            m.media_key = Some(up.media_key.to_vec());
            m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            m.direct_path = Some(up.direct_path.clone());
            m.seconds = up.seconds;
            m.ptt = up.ptt.then_some(true);
            m.waveform = up.waveform.clone();
            m.view_once = view_once_flag;
            m.context_info = ctx.map(MessageField::some).unwrap_or_default();
            msg.audio_message = MessageField::some(m);
        }
        "sticker" => {
            let mut m = wa::message::StickerMessage::default();
            m.url = url;
            m.file_sha256 = Some(up.file_sha256.to_vec());
            m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            m.media_key = Some(up.media_key.to_vec());
            m.mimetype = Some(mime.to_string());
            m.direct_path = Some(up.direct_path.clone());
            m.file_length = Some(up.file_length);
            m.context_info = ctx.map(MessageField::some).unwrap_or_default();
            msg.sticker_message = MessageField::some(m);
        }
        other => {
            return Err(SendError::Link(format!("unsupported media kind: {other}")));
        }
    }
    Ok(msg)
}

/// Owned inputs for the send path (mirrors `ActorDeps`).
#[derive(Clone)]
pub struct SendDeps {
    /// Shared `app.db` handle (same one the intake persists through).
    pub db: SharedDb,
    /// Link driver (fake in tests, [`ClientLink`] live).
    pub link: Arc<dyn SendLink>,
    /// Delta/error sink.
    pub sink: Arc<dyn EventSink>,
    /// Own JID string for `sender` on outbound rows.
    pub own_id: String,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn lock_db(deps: &SendDeps) -> std::sync::MutexGuard<'_, Connection> {
    deps.db.lock().unwrap_or_else(|e| e.into_inner())
}

/// Outcome of adopting the server id onto the optimistic pending row
/// (M-I8, F5a).
#[derive(Debug, Clone, PartialEq)]
pub enum AdoptOutcome {
    /// The pending row took the server id (`status = sent`).
    Adopted,
    /// The durability hook already inserted the own-echo row under the
    /// server id: the pending row was deleted and the echo row (with its
    /// status) stands. The send still counts as success — the phone has
    /// the message exactly once.
    EchoWins,
}

/// Adopt `server_id` onto the `pending-{req_id}` row (raw SQL; the store
/// layer is untouched). A PK collision means the hook-inserted echo won
/// the race: delete the pending row and keep the echo. Any other failure
/// (no row matched and no echo exists, or a non-collision UPDATE error)
/// is a real storage error the caller must surface, never swallow.
pub fn adopt_server_id(
    conn: &Connection,
    canonical: &str,
    local_id: &str,
    server_id: &str,
) -> Result<AdoptOutcome, rusqlite::Error> {
    let updated = conn.execute(
        "UPDATE messages SET id = ?1, status = ?2, server_ts = ?3
         WHERE chat = ?4 AND id = ?5 AND from_me = 1",
        rusqlite::params![server_id, STATUS_SENT, now_secs(), canonical, local_id],
    );
    match updated {
        Ok(1) => return Ok(AdoptOutcome::Adopted),
        Ok(_) => {}
        Err(e) => {
            if !echo_row_exists(conn, canonical, server_id) {
                return Err(e);
            }
        }
    }
    if echo_row_exists(conn, canonical, server_id) {
        conn.execute(
            "DELETE FROM messages WHERE chat = ?1 AND id = ?2 AND from_me = 1",
            rusqlite::params![canonical, local_id],
        )?;
        Ok(AdoptOutcome::EchoWins)
    } else {
        Err(rusqlite::Error::QueryReturnedNoRows)
    }
}

fn echo_row_exists(conn: &Connection, canonical: &str, server_id: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM messages WHERE chat = ?1 AND id = ?2 LIMIT 1",
        rusqlite::params![canonical, server_id],
        |_| Ok(()),
    )
    .is_ok()
}

/// Queue a text send: insert the `pending` row first, then drive the link.
///
/// Emits `MessagesInserted{rows: 1}` + `SendResult{error: None}` on success
/// (row adopts the server id, status `sent`; an echo collision keeps the
/// hook row instead, M-I8); on failure the row is marked `failed` and
/// `SendResult` carries the mapped [`ErrorCode`].
///
/// M-I6 (F5a): the outcome also returns as `Result` so callers that drive
/// sends in bulk (the scheduled sweep) can tell success from failure
/// instead of consuming the row either way.
pub async fn send_text(
    deps: &SendDeps,
    req_id: u64,
    chat: &str,
    body: &str,
    quoted_id: Option<&str>,
    mentioned_jids: &[String],
) -> Result<(), SendError> {
    if chat.is_empty() || chat.parse::<Jid>().is_err() {
        let err = SendError::InvalidChat(chat.to_string());
        deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
            req_id,
            error: Some(err.code()),
        }));
        return Err(err);
    }
    let local_id = format!("pending-{req_id}");
    let now = now_secs();
    let canonical = {
        let conn = lock_db(deps);
        let canonical = resolve_canonical(&conn, chat);
        upsert_message(
            &conn,
            &MessageRow {
                chat: canonical.clone(),
                id: local_id.clone(),
                sender: deps.own_id.clone(),
                from_me: true,
                ts: now,
                server_ts: now,
                kind: "text".to_string(),
                body: body.to_string(),
                quoted_id: quoted_id.map(str::to_string),
                status: STATUS_PENDING.to_string(),
                ..MessageRow::default()
            },
        );
        canonical
    };
    let quote = quoted_id.map(|q| quote_info_for(deps, &canonical, q));
    match deps
        .link
        .send_text_message_mentions(chat, body.to_string(), quote, mentioned_jids.to_vec())
        .await
    {
        Ok(server_id) => {
            let adopted = {
                let conn = lock_db(deps);
                adopt_server_id(&conn, &canonical, &local_id, &server_id)
            };
            match adopted {
                Ok(_) => {
                    deps.sink
                        .emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
                            chat: canonical.clone(),
                            rows: 1,
                        }));
                    // The new row moves the chat preview/order: refresh the
                    // list off the same send, next to the timeline insert.
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
                        jid: canonical,
                    }));
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                        req_id,
                        error: None,
                    }));
                    Ok(())
                }
                Err(e) => {
                    // M-I8: adoption really failed (no echo to adopt). The
                    // server accepted the message, but reporting success
                    // over a lost row would hide it: mark the pending row
                    // failed (retryable) and surface the storage error.
                    mark_pending_failed(deps, &canonical, &local_id);
                    let err = SendError::Storage(e.to_string());
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                        req_id,
                        error: Some(err.code()),
                    }));
                    Err(err)
                }
            }
        }
        Err(e) => {
            mark_pending_failed(deps, &canonical, &local_id);
            deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                req_id,
                error: Some(e.code()),
            }));
            Err(e)
        }
    }
}

/// Queue a static location send (T26): optimistic `pending` row
/// (`kind = location`, coords in the blob), then the link; adopts the
/// server id like [`send_text`]. Non-finite coordinates are refused
/// before any row/link (WN `send_location` guard).
pub async fn send_location(
    deps: &SendDeps,
    req_id: u64,
    chat: &str,
    loc: &crate::backend::structured::LocationBlob,
) -> Result<(), SendError> {
    if !loc.lat.is_finite() || !loc.lng.is_finite() {
        let err = SendError::Link("invalid coordinates".to_string());
        deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
            req_id,
            error: Some(err.code()),
        }));
        return Err(err);
    }
    if chat.is_empty() || chat.parse::<Jid>().is_err() {
        let err = SendError::InvalidChat(chat.to_string());
        deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
            req_id,
            error: Some(err.code()),
        }));
        return Err(err);
    }
    let local_id = format!("pending-{req_id}");
    let now = now_secs();
    let body = loc
        .name
        .clone()
        .or_else(|| loc.address.clone())
        .unwrap_or_default();
    let canonical = {
        let conn = lock_db(deps);
        let canonical = resolve_canonical(&conn, chat);
        upsert_message(
            &conn,
            &MessageRow {
                chat: canonical.clone(),
                id: local_id.clone(),
                sender: deps.own_id.clone(),
                from_me: true,
                ts: now,
                server_ts: now,
                kind: "location".to_string(),
                body,
                content_blob: Some(crate::backend::structured::location_blob(loc)),
                status: STATUS_PENDING.to_string(),
                ..MessageRow::default()
            },
        );
        canonical
    };
    match deps.link.send_location_message(chat, loc).await {
        Ok(server_id) => {
            let conn = lock_db(deps);
            match adopt_server_id(&conn, &canonical, &local_id, &server_id) {
                Ok(_) => {
                    drop(conn);
                    deps.sink
                        .emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
                            chat: canonical.clone(),
                            rows: 1,
                        }));
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
                        jid: canonical,
                    }));
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                        req_id,
                        error: None,
                    }));
                    Ok(())
                }
                Err(e) => {
                    drop(conn);
                    mark_pending_failed(deps, &canonical, &local_id);
                    let err = SendError::Storage(e.to_string());
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                        req_id,
                        error: Some(err.code()),
                    }));
                    Err(err)
                }
            }
        }
        Err(e) => {
            mark_pending_failed(deps, &canonical, &local_id);
            deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                req_id,
                error: Some(e.code()),
            }));
            Err(e)
        }
    }
}

/// Best-effort `pending → failed` transition for one optimistic row.
/// Monotonic (T24): only a still-`pending` row moves — a row that
/// already advanced (`sent` and beyond) is never regressed into a
/// fake failure, and `failed` stays sticky.
fn mark_pending_failed(deps: &SendDeps, canonical: &str, local_id: &str) {
    let conn = lock_db(deps);
    if let Err(db_e) = conn.execute(
        "UPDATE messages SET status = ? WHERE chat = ? AND id = ? AND from_me = 1 AND status = ?",
        rusqlite::params![STATUS_FAILED, canonical, local_id, STATUS_PENDING],
    ) {
        log::warn!("send mark failed: {db_e}");
    }
}

/// Startup sweep (T24): optimistic `pending-{req_id}` rows still
/// `pending` at startup are orphans of a crashed/killed run — no live
/// send owns them. Move them to retryable `failed` (body/quote/media
/// preserved for `RetryMessage`); rows that already advanced and
/// inbound rows are untouched. Returns the swept count.
pub fn sweep_orphaned_pending(conn: &Connection) -> Result<usize, rusqlite::Error> {
    conn.execute(
        "UPDATE messages SET status = ?
         WHERE from_me = 1 AND status = ? AND id LIKE 'pending-%'",
        rusqlite::params![STATUS_FAILED, STATUS_PENDING],
    )
}

/// Queue a media send (M-C1, F5a): insert the `pending` row first
/// (`kind`/`media_id` set, caption as body — the text-row shape at the
/// [`send_text`] insert site), then drive the link with the uploaded CDN
/// coordinates and adopt the server id exactly like text (M-I8 echo
/// rules included). Emits the same delta trio; failures mark the row
/// `failed` and return the mapped [`SendError`].
#[allow(clippy::too_many_arguments)]
pub async fn send_media(
    deps: &SendDeps,
    req_id: u64,
    chat: &str,
    kind: &str,
    mime: &str,
    caption: Option<&str>,
    quoted_id: Option<&str>,
    view_once: bool,
    media_id: &str,
    uploaded: &UploadedMedia,
) -> Result<(), SendError> {
    if chat.is_empty() || chat.parse::<Jid>().is_err() {
        let err = SendError::InvalidChat(chat.to_string());
        deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
            req_id,
            error: Some(err.code()),
        }));
        return Err(err);
    }
    let local_id = format!("pending-{req_id}");
    let now = now_secs();
    let canonical = {
        let conn = lock_db(deps);
        let canonical = resolve_canonical(&conn, chat);
        upsert_message(
            &conn,
            &MessageRow {
                chat: canonical.clone(),
                id: local_id.clone(),
                sender: deps.own_id.clone(),
                from_me: true,
                ts: now,
                server_ts: now,
                kind: kind.to_string(),
                body: caption.unwrap_or_default().to_string(),
                media_id: Some(media_id.to_string()),
                quoted_id: quoted_id.map(str::to_string),
                view_once,
                status: STATUS_PENDING.to_string(),
                ..MessageRow::default()
            },
        );
        canonical
    };
    let quote = quoted_id.map(|q| quote_info_for(deps, &canonical, q));
    match deps
        .link
        .send_media_message(
            chat,
            kind,
            mime,
            caption.unwrap_or_default().to_string(),
            quote,
            view_once,
            uploaded,
        )
        .await
    {
        Ok(server_id) => {
            let adopted = {
                let conn = lock_db(deps);
                adopt_server_id(&conn, &canonical, &local_id, &server_id)
            };
            match adopted {
                Ok(_) => {
                    deps.sink
                        .emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
                            chat: canonical.clone(),
                            rows: 1,
                        }));
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
                        jid: canonical,
                    }));
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                        req_id,
                        error: None,
                    }));
                    Ok(())
                }
                Err(e) => {
                    mark_pending_failed(deps, &canonical, &local_id);
                    let err = SendError::Storage(e.to_string());
                    deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                        req_id,
                        error: Some(err.code()),
                    }));
                    Err(err)
                }
            }
        }
        Err(e) => {
            mark_pending_failed(deps, &canonical, &local_id);
            deps.sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                req_id,
                error: Some(e.code()),
            }));
            Err(e)
        }
    }
}

/// Receipts per link call when marking a chat read (M-I9, F5a): a long
/// unread backlog goes out in bounded batches, not one giant stanza.
pub const READ_RECEIPT_BATCH: usize = 100;

/// Mark `chat` read up to `up_to_ts`: receipt the inbound rows, then clear
/// the counters. Counters clear only after the link accepts the receipts, so
/// an offline tap never pretends the phone knows.
///
/// M-I9 (F5a): only unreceipted inbound rows at or before `up_to_ts` are
/// sent (the store watermark query anti-joins `receipts`), in batches of
/// [`READ_RECEIPT_BATCH`]; receipts the link accepted are then recorded
/// locally so the watermark advances and a re-mark sends nothing twice.
pub async fn mark_read(deps: &SendDeps, chat: &str, up_to_ts: i64) -> Result<(), SendError> {
    let (canonical, pending): (String, Vec<(String, String)>) = {
        let conn = lock_db(deps);
        let canonical = resolve_canonical(&conn, chat);
        let rows = crate::store::messages::unreceipted_inbound(&conn, &canonical, up_to_ts)
            .map_err(|e| SendError::Storage(e.to_string()))?;
        (canonical, rows)
    };
    let mut sent_any = false;
    for batch in pending.chunks(READ_RECEIPT_BATCH) {
        deps.link
            .send_read_receipt(&canonical, batch.to_vec())
            .await?;
        sent_any = true;
    }
    if sent_any {
        let conn = lock_db(deps);
        let now = now_secs();
        for (sender, id) in &pending {
            crate::store::messages::set_receipt(&conn, &canonical, id, sender, "read", now);
        }
    }
    {
        let conn = lock_db(deps);
        if let Err(e) = conn.execute(
            "UPDATE chats SET unread = 0, unread_mention = 0 WHERE jid = ?",
            rusqlite::params![canonical],
        ) {
            log::warn!("mark_read clear unread failed: {e}");
        }
    }
    deps.sink
        .emit(DomainEvent::Delta(ModelDelta::ReceiptChanged {
            chat: canonical.clone(),
        }));
    // The zeroed counters live on the chat row: refresh the list and the
    // badge off the same mark-read, or the UI would keep showing the stale
    // unread until the next unrelated event.
    deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
        jid: canonical,
    }));
    Ok(())
}

/// Subscribe presence for `chat` (the open chat); updates arrive as events.
pub async fn subscribe_presence(deps: &SendDeps, chat: &str) -> Result<(), SendError> {
    deps.link.subscribe_presence(chat).await
}

/// Typing in (`true`) / out (`false`) for the open chat.
pub async fn set_typing(deps: &SendDeps, chat: &str, typing: bool) -> Result<(), SendError> {
    deps.link.set_typing(chat, typing).await
}

fn set_status_if(conn: &Connection, chat: &str, msg_id: &str, next: &str, from: &[&str]) {
    let placeholders = from.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "UPDATE messages SET status = ?
         WHERE chat = ? AND id = ? AND from_me = 1 AND status IN ({placeholders})"
    );
    let mut params: Vec<&str> = vec![next, chat, msg_id];
    params.extend_from_slice(from);
    if let Err(e) = conn.execute(&sql, rusqlite::params_from_iter(params)) {
        log::warn!("set_status_if failed -> {next}: {e}");
    }
}

/// Advance an outbound row on the server ack (`sent` → `server_ack`).
/// Monotonic: `failed`/`delivered`/`read` rows are never regressed.
pub fn apply_server_ack(conn: &Connection, chat: &str, msg_id: &str) {
    set_status_if(
        conn,
        chat,
        msg_id,
        STATUS_SERVER_ACK,
        &[STATUS_PENDING, STATUS_SENT],
    );
}

/// Advance an outbound row on a peer receipt mark (`delivered`/`read`).
/// Unknown kinds are ignored; advancement is monotonic.
pub fn apply_receipt_to_status(conn: &Connection, mark: &ReceiptMark) {
    match mark.kind.as_str() {
        "delivered" => set_status_if(
            conn,
            &mark.chat,
            &mark.msg_id,
            STATUS_DELIVERED,
            &[STATUS_PENDING, STATUS_SENT, STATUS_SERVER_ACK],
        ),
        "read" => set_status_if(
            conn,
            &mark.chat,
            &mark.msg_id,
            STATUS_READ,
            &[
                STATUS_PENDING,
                STATUS_SENT,
                STATUS_SERVER_ACK,
                STATUS_DELIVERED,
            ],
        ),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[derive(Debug, Clone, PartialEq)]
    enum Call {
        SendText {
            chat: String,
            body: String,
            quoted: Option<Box<QuoteInfo>>,
        },
        SendMedia {
            chat: String,
            kind: String,
            mime: String,
            caption: String,
            media_id: String,
        },
        ReadReceipt {
            chat: String,
            ids: Vec<(String, String)>,
        },
        Subscribe(String),
        Typing(String, bool),
        SendLocation {
            chat: String,
            lat: f64,
            lng: f64,
            name: Option<String>,
        },
    }

    struct FakeLink {
        calls: Mutex<Vec<Call>>,
        block: AtomicBool,
        gate: Notify,
        fail: Mutex<Option<String>>,
    }

    impl Default for FakeLink {
        fn default() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                block: AtomicBool::new(false),
                gate: Notify::new(),
                fail: Mutex::new(None),
            }
        }
    }

    impl FakeLink {
        fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    #[async_trait]
    impl SendLink for FakeLink {
        async fn send_text_message(
            &self,
            chat: &str,
            body: String,
            quote: Option<QuoteInfo>,
        ) -> Result<String, SendError> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Call::SendText {
                    chat: chat.to_string(),
                    body,
                    quoted: quote.map(Box::new),
                });
            if self.block.load(Ordering::SeqCst) {
                self.gate.notified().await;
            }
            if let Some(e) = self.fail.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                return Err(SendError::Link(e));
            }
            Ok("SERVERID1".to_string())
        }

        async fn send_media_message(
            &self,
            chat: &str,
            kind: &str,
            mime: &str,
            caption: String,
            _quote: Option<QuoteInfo>,
            _view_once: bool,
            uploaded: &UploadedMedia,
        ) -> Result<String, SendError> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Call::SendMedia {
                    chat: chat.to_string(),
                    kind: kind.to_string(),
                    mime: mime.to_string(),
                    caption,
                    media_id: hex_of(&uploaded.file_sha256),
                });
            if self.block.load(Ordering::SeqCst) {
                self.gate.notified().await;
            }
            if let Some(e) = self.fail.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                return Err(SendError::Link(e));
            }
            Ok("SERVERID1".to_string())
        }

        async fn send_read_receipt(
            &self,
            chat: &str,
            message_ids: Vec<(String, String)>,
        ) -> Result<(), SendError> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Call::ReadReceipt {
                    chat: chat.to_string(),
                    ids: message_ids,
                });
            if let Some(e) = self.fail.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                return Err(SendError::Link(e));
            }
            Ok(())
        }

        async fn subscribe_presence(&self, chat: &str) -> Result<(), SendError> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Call::Subscribe(chat.to_string()));
            Ok(())
        }

        async fn set_typing(&self, chat: &str, typing: bool) -> Result<(), SendError> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Call::Typing(chat.to_string(), typing));
            Ok(())
        }

        async fn send_location_message(
            &self,
            chat: &str,
            loc: &crate::backend::structured::LocationBlob,
        ) -> Result<String, SendError> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Call::SendLocation {
                    chat: chat.to_string(),
                    lat: loc.lat,
                    lng: loc.lng,
                    name: loc.name.clone(),
                });
            if let Some(e) = self.fail.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                return Err(SendError::Link(e));
            }
            Ok("SERVERID1".to_string())
        }
    }

    #[derive(Default)]
    struct VecSink(Mutex<Vec<DomainEvent>>);

    impl EventSink for VecSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).push(ev);
            true
        }
    }

    impl VecSink {
        fn events(&self) -> Vec<DomainEvent> {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    struct Harness {
        _dir: tempfile::TempDir,
        deps: SendDeps,
        link: Arc<FakeLink>,
        sink: Arc<VecSink>,
    }

    fn harness() -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let link = Arc::new(FakeLink::default());
        let sink = Arc::new(VecSink::default());
        let deps = SendDeps {
            db: Arc::new(Mutex::new(conn)),
            link: link.clone(),
            sink: sink.clone(),
            own_id: "me@s.whatsapp.net".to_string(),
        };
        Harness {
            _dir: dir,
            deps,
            link,
            sink,
        }
    }

    fn hex_of(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn uploaded() -> UploadedMedia {
        UploadedMedia {
            url: String::new(),
            direct_path: "/enc/up".to_string(),
            media_key: [3u8; 32],
            file_sha256: [7u8; 32],
            file_enc_sha256: [8u8; 32],
            file_length: 42,
            jpeg_thumbnail: None,
            seconds: None,
            ptt: false,
            waveform: None,
            width: None,
            height: None,
        }
    }

    fn row_status(deps: &SendDeps, chat: &str, id: &str) -> Option<String> {
        let conn = lock_db(deps);
        conn.query_row(
            "SELECT status FROM messages WHERE chat = ?1 AND id = ?2",
            rusqlite::params![chat, id],
            |r| r.get(0),
        )
        .ok()
    }

    #[tokio::test]
    async fn send_inserts_pending_before_link_resolves() {
        let h = harness();
        h.link.block.store(true, Ordering::SeqCst);
        let deps = h.deps.clone();
        let task =
            tokio::spawn(
                async move { send_text(&deps, 7, "peer@s.whatsapp.net", "hi", None, &[]).await },
            );
        // The pending row must exist while the link is still blocked.
        let mut pending = None;
        for _ in 0..400 {
            pending = row_status(&h.deps, "peer@s.whatsapp.net", "pending-7");
            if pending.as_deref() == Some(STATUS_PENDING) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(pending.as_deref(), Some(STATUS_PENDING));
        // No outcome on the delta path yet: the send has not resolved.
        assert!(
            !h.sink.events().iter().any(|e| matches!(
                e,
                DomainEvent::Delta(ModelDelta::SendResult { req_id: 7, .. })
            )),
            "SendResult must not emit before the link resolves"
        );
        h.link.gate.notify_one();
        assert_eq!(task.await.unwrap(), Ok(()));
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "SERVERID1").as_deref(),
            Some(STATUS_SENT)
        );
        assert_eq!(
            h.link.calls(),
            [Call::SendText {
                chat: "peer@s.whatsapp.net".to_string(),
                body: "hi".to_string(),
                quoted: None,
            }]
        );
        let events = h.sink.events();
        assert!(
            events.contains(&DomainEvent::Delta(ModelDelta::MessagesInserted {
                chat: "peer@s.whatsapp.net".to_string(),
                rows: 1,
            }))
        );
        assert!(events.contains(&DomainEvent::Delta(ModelDelta::SendResult {
            req_id: 7,
            error: None,
        })));
    }

    /// T26: a static location send emits `LocationMessage` coordinates
    /// through the link and adopts the server id onto a `location` row;
    /// non-finite coordinates are refused before any link call.
    #[tokio::test]
    async fn send_location_emits_location_message() {
        let h = harness();
        let loc = crate::backend::structured::LocationBlob {
            lat: -23.5614,
            lng: -46.6559,
            name: Some("MASP".to_string()),
            address: None,
        };
        send_location(&h.deps, 9, "peer@s.whatsapp.net", &loc)
            .await
            .expect("location send");
        assert_eq!(
            h.link.calls(),
            [Call::SendLocation {
                chat: "peer@s.whatsapp.net".to_string(),
                lat: -23.5614,
                lng: -46.6559,
                name: Some("MASP".to_string()),
            }]
        );
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "SERVERID1").as_deref(),
            Some(STATUS_SENT)
        );
        let bad = crate::backend::structured::LocationBlob {
            lat: f64::NAN,
            ..loc.clone()
        };
        assert!(
            send_location(&h.deps, 10, "peer@s.whatsapp.net", &bad)
                .await
                .is_err()
        );
        assert_eq!(h.link.calls().len(), 1, "bad coords never reach the link");
    }

    #[tokio::test]
    async fn send_with_quote_passes_stanza_id() {
        let h = harness();
        send_text(&h.deps, 1, "peer@s.whatsapp.net", "reply", Some("Q1"), &[])
            .await
            .unwrap();
        assert_eq!(
            h.link.calls(),
            [Call::SendText {
                chat: "peer@s.whatsapp.net".to_string(),
                body: "reply".to_string(),
                quoted: Some(Box::new(QuoteInfo {
                    stanza_id: "Q1".to_string(),
                    participant: None,
                    remote_jid: None,
                    quoted: None,
                })),
            }]
        );
        let (quoted, body): (Option<String>, String) = {
            let conn = lock_db(&h.deps);
            conn.query_row(
                "SELECT quoted_id, body FROM messages WHERE id = 'SERVERID1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!((quoted.as_deref(), body.as_str()), (Some("Q1"), "reply"));
    }

    #[tokio::test]
    async fn invalid_chat_emits_error_without_row() {
        let h = harness();
        send_text(&h.deps, 3, "", "hi", None, &[]).await.unwrap_err();
        assert!(
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::SendResult {
                    req_id: 3,
                    error: Some(ErrorCode::Internal),
                }))
        );
        let n: i64 = {
            let conn = lock_db(&h.deps);
            conn.query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(n, 0);
    }

    /// M-I8 (F5a): the durability hook can insert the own-echo row under
    /// the server id before the send resolves; adoption then collides on
    /// the PK. The echo wins: the pending row is deleted, the single
    /// remaining row keeps the echo's status, and the send still reports
    /// success (the phone has the message).
    #[tokio::test]
    async fn send_echo_collision_deletes_pending_and_keeps_echo() {
        let h = harness();
        {
            let conn = lock_db(&h.deps);
            assert!(upsert_message(
                &conn,
                &outbound_row("peer@s.whatsapp.net", "SERVERID1", STATUS_SERVER_ACK,)
            ));
        }
        let outcome = send_text(&h.deps, 9, "peer@s.whatsapp.net", "hi", None, &[]).await;
        assert_eq!(outcome, Ok(()));
        let (count, status): (i64, Option<String>) = {
            let conn = lock_db(&h.deps);
            let count: i64 = conn
                .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
                .unwrap();
            let status = conn
                .query_row(
                    "SELECT status FROM messages WHERE id = 'SERVERID1'",
                    [],
                    |r| r.get(0),
                )
                .ok();
            (count, status)
        };
        assert_eq!(count, 1, "pending row must be gone, echo row remains");
        assert_eq!(
            status.as_deref(),
            Some(STATUS_SERVER_ACK),
            "status comes from the echo row"
        );
        assert!(
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::SendResult {
                    req_id: 9,
                    error: None,
                }))
        );
    }

    /// M-I8 (F5a): a real adoption failure (UPDATE error, no echo row)
    /// surfaces as a `SendResult` storage error and an `Err` outcome —
    /// never a false success. The pending row lands on `failed` so the
    /// user can retry explicitly.
    #[tokio::test]
    async fn send_adoption_failure_surfaces_error() {
        let h = harness();
        {
            let conn = lock_db(&h.deps);
            conn.execute_batch(
                "CREATE TRIGGER fail_adopt BEFORE UPDATE ON messages
                 WHEN NEW.id = 'SERVERID1'
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )
            .unwrap();
        }
        let outcome = send_text(&h.deps, 11, "peer@s.whatsapp.net", "hi", None, &[]).await;
        assert!(matches!(outcome, Err(SendError::Storage(_))), "{outcome:?}");
        assert!(
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::SendResult {
                    req_id: 11,
                    error: Some(ErrorCode::Storage),
                }))
        );
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "pending-11").as_deref(),
            Some(STATUS_FAILED)
        );
    }

    /// M-C1 (F5a): a media send inserts its pending row (kind/media_id/
    /// caption set) before the link resolves, then adopts the server id.
    #[tokio::test]
    async fn send_media_pending_then_adopts() {
        let h = harness();
        h.link.block.store(true, Ordering::SeqCst);
        let deps = h.deps.clone();
        let up = uploaded();
        let task = tokio::spawn(async move {
            send_media(
                &deps,
                21,
                "peer@s.whatsapp.net",
                "image",
                "image/jpeg",
                Some("beach"),
                None,
                false,
                &hex_of(&up.file_sha256),
                &up,
            )
            .await
        });
        let mut pending: Option<(String, Option<String>, String)> = None;
        for _ in 0..400 {
            pending = {
                let conn = lock_db(&h.deps);
                conn.query_row(
                    "SELECT kind, media_id, body FROM messages WHERE id = 'pending-21'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .ok()
            };
            if pending.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(
            pending,
            Some((
                "image".to_string(),
                Some(hex_of(&[7u8; 32])),
                "beach".to_string()
            ))
        );
        h.link.gate.notify_one();
        assert_eq!(task.await.unwrap(), Ok(()));
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "SERVERID1").as_deref(),
            Some(STATUS_SENT)
        );
        assert_eq!(
            h.link.calls(),
            [Call::SendMedia {
                chat: "peer@s.whatsapp.net".to_string(),
                kind: "image".to_string(),
                mime: "image/jpeg".to_string(),
                caption: "beach".to_string(),
                media_id: hex_of(&[7u8; 32]),
            }]
        );
        assert!(
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::SendResult {
                    req_id: 21,
                    error: None,
                }))
        );
    }

    /// M-C1 (F5a): the live proto builder carries the CDN coordinates and
    /// caption onto the right media field; an unknown kind is an explicit
    /// error, never a text fallback.
    #[test]
    fn build_media_message_carries_coordinates() {
        let up = uploaded();
        let msg = build_media_message(
            "image",
            "image/jpeg",
            "beach".to_string(),
            Some(QuoteInfo {
                stanza_id: "Q1".to_string(),
                participant: None,
                remote_jid: None,
                quoted: None,
            }),
            false,
            &up,
        )
        .unwrap();
        let img = msg.image_message.as_option().expect("image proto");
        assert_eq!(img.direct_path.as_deref(), Some("/enc/up"));
        assert_eq!(img.media_key.as_deref(), Some(&[3u8; 32][..]));
        assert_eq!(img.file_sha256.as_deref(), Some(&[7u8; 32][..]));
        assert_eq!(img.file_enc_sha256.as_deref(), Some(&[8u8; 32][..]));
        assert_eq!(img.file_length, Some(42));
        assert_eq!(img.mimetype.as_deref(), Some("image/jpeg"));
        assert_eq!(img.caption.as_deref(), Some("beach"));
        assert_eq!(
            img.context_info
                .as_option()
                .and_then(|c| c.stanza_id.clone()),
            Some("Q1".to_string())
        );
        assert!(matches!(
            build_media_message("poll", "text/plain", String::new(), None, false, &up),
            Err(SendError::Link(_))
        ));
    }

    /// T49: composer @mentions ride `ContextInfo.mentionedJid` with
    /// or without a quote; a plain send carries an empty list.
    #[test]
    fn text_context_info_carries_mentions() {
        let plain = text_context_info(None, &[]);
        assert!(plain.mentioned_jid.is_empty());
        assert!(plain.stanza_id.is_none());
        let mentions = text_context_info(
            None,
            &["111@s.whatsapp.net".to_string(), "222@g.us".to_string()],
        );
        assert_eq!(
            mentions.mentioned_jid,
            vec!["111@s.whatsapp.net".to_string(), "222@g.us".to_string()]
        );
        let quote = QuoteInfo {
            stanza_id: "Q1".to_string(),
            participant: Some("bob@s.whatsapp.net".to_string()),
            remote_jid: Some("g@g.us".to_string()),
            quoted: None,
        };
        let both = text_context_info(Some(&quote), &["111@s.whatsapp.net".to_string()]);
        assert_eq!(both.stanza_id.as_deref(), Some("Q1"));
        assert_eq!(both.mentioned_jid, vec!["111@s.whatsapp.net".to_string()]);
    }

    /// T20: a group media quote rides the wire complete — stanza id,
    /// participant, remote JID and the quoted preview by kind.
    #[test]
    fn quote_context_group_media_is_complete() {
        let h = harness();
        {
            let conn = lock_db(&h.deps);
            crate::store::chats::upsert_chat(
                &conn,
                &crate::store::chats::ChatRow {
                    jid: "g@g.us".into(),
                    kind: "group".into(),
                    ..Default::default()
                },
            );
            upsert_message(
                &conn,
                &MessageRow {
                    chat: "g@g.us".to_string(),
                    id: "Q9".to_string(),
                    sender: "bob@s.whatsapp.net".to_string(),
                    from_me: false,
                    ts: 10,
                    server_ts: 10,
                    kind: "image".to_string(),
                    body: "sunset".to_string(),
                    ..Default::default()
                },
            );
        }
        let quote = quote_info_for(&h.deps, "g@g.us", "Q9");
        assert_eq!(quote.stanza_id, "Q9");
        assert_eq!(quote.participant.as_deref(), Some("bob@s.whatsapp.net"));
        assert_eq!(quote.remote_jid.as_deref(), Some("g@g.us"));
        let ctx = context_info(&quote);
        let quoted = ctx
            .quoted_message
            .as_option()
            .expect("quoted preview present");
        let img = quoted.image_message.as_option().expect("image preview");
        assert_eq!(img.caption.as_deref(), Some("sunset"));
        // And it lands on a media send's ContextInfo.
        let msg = build_media_message(
            "video",
            "video/mp4",
            "praia".to_string(),
            Some(quote),
            false,
            &uploaded(),
        )
        .unwrap();
        let vid = msg.video_message.as_option().expect("video proto");
        assert_eq!(vid.caption.as_deref(), Some("praia"));
        let vctx = vid.context_info.as_option().expect("context");
        assert_eq!(vctx.participant.as_deref(), Some("bob@s.whatsapp.net"));
        assert_eq!(vctx.remote_jid.as_deref(), Some("g@g.us"));
    }

    /// T21: view-once flag, video poster and voice metadata ride the
    /// media protos they belong to.
    #[test]
    fn build_media_message_view_once_poster_audio_metadata() {
        let mut up = uploaded();
        up.jpeg_thumbnail = Some(vec![9u8, 8, 7]);
        up.seconds = Some(7);
        up.ptt = true;
        up.waveform = Some(vec![1u8, 2, 3]);
        let img =
            build_media_message("image", "image/jpeg", String::new(), None, true, &up).unwrap();
        assert_eq!(img.image_message.as_option().unwrap().view_once, Some(true));
        let vid =
            build_media_message("video", "video/mp4", String::new(), None, true, &up).unwrap();
        let v = vid.video_message.as_option().unwrap();
        assert_eq!(v.view_once, Some(true));
        assert_eq!(v.jpeg_thumbnail.as_deref(), Some(&[9u8, 8, 7][..]));
        let aud =
            build_media_message("audio", "audio/ogg", String::new(), None, true, &up).unwrap();
        let a = aud.audio_message.as_option().unwrap();
        assert_eq!(a.view_once, Some(true));
        assert_eq!(a.ptt, Some(true));
        assert_eq!(a.seconds, Some(7));
        assert_eq!(a.waveform.as_deref(), Some(&[1u8, 2, 3][..]));
        // view_once=false leaves the flag unset (normal send).
        let plain =
            build_media_message("image", "image/jpeg", String::new(), None, false, &up).unwrap();
        assert_eq!(plain.image_message.as_option().unwrap().view_once, None);
    }

    /// T24: startup sweep turns orphaned `pending-{req}` rows into
    /// retryable `failed` (body/quote preserved for retry); sent rows
    /// and inbound rows are untouched.
    #[test]
    fn sweep_orphaned_pending_marks_failed() {
        let h = harness();
        {
            let conn = lock_db(&h.deps);
            upsert_message(
                &conn,
                &MessageRow {
                    chat: "peer@s.whatsapp.net".to_string(),
                    id: "pending-99".to_string(),
                    sender: "me@s.whatsapp.net".to_string(),
                    from_me: true,
                    ts: 1,
                    server_ts: 1,
                    kind: "text".to_string(),
                    body: "unsent draft".to_string(),
                    quoted_id: Some("Q1".to_string()),
                    status: STATUS_PENDING.to_string(),
                    ..Default::default()
                },
            );
            upsert_message(
                &conn,
                &MessageRow {
                    chat: "peer@s.whatsapp.net".to_string(),
                    id: "SERVER1".to_string(),
                    sender: "me@s.whatsapp.net".to_string(),
                    from_me: true,
                    ts: 1,
                    server_ts: 1,
                    kind: "text".to_string(),
                    body: "done".to_string(),
                    status: STATUS_SENT.to_string(),
                    ..Default::default()
                },
            );
            upsert_message(
                &conn,
                &MessageRow {
                    chat: "peer@s.whatsapp.net".to_string(),
                    id: "pending-100".to_string(),
                    sender: "peer@s.whatsapp.net".to_string(),
                    from_me: false,
                    ts: 1,
                    server_ts: 1,
                    kind: "text".to_string(),
                    body: "inbound".to_string(),
                    status: STATUS_PENDING.to_string(),
                    ..Default::default()
                },
            );
        }
        let swept = {
            let conn = lock_db(&h.deps);
            sweep_orphaned_pending(&conn).unwrap()
        };
        assert_eq!(swept, 1);
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "pending-99").as_deref(),
            Some(STATUS_FAILED)
        );
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "SERVER1").as_deref(),
            Some(STATUS_SENT)
        );
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "pending-100").as_deref(),
            Some(STATUS_PENDING)
        );
        // The swept row is exactly what the retry gate accepts.
        let conn = lock_db(&h.deps);
        let row = crate::store::messages::message_by_id(&conn, "peer@s.whatsapp.net", "pending-99")
            .unwrap();
        assert_eq!(row.status, STATUS_FAILED);
        assert_eq!(row.body, "unsent draft");
        assert_eq!(row.quoted_id.as_deref(), Some("Q1"));
    }

    /// T24: `failed` is sticky — a late ack/receipt never resurrects it
    /// into a fake success; `mark_pending_failed` never regresses a row
    /// that already advanced.
    #[test]
    fn failed_status_is_sticky_monotonic() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_message(
            &conn,
            &outbound_row("c@s.whatsapp.net", "f1", STATUS_FAILED),
        );
        apply_server_ack(&conn, "c@s.whatsapp.net", "f1");
        apply_receipt_to_status(
            &conn,
            &ReceiptMark {
                chat: "c@s.whatsapp.net".to_string(),
                msg_id: "f1".to_string(),
                participant: "peer".to_string(),
                kind: "read".to_string(),
                ts: 9,
            },
        );
        let status: String = conn
            .query_row(
                "SELECT status FROM messages WHERE chat = 'c@s.whatsapp.net' AND id = 'f1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, STATUS_FAILED);
    }

    fn outbound_row(chat: &str, id: &str, status: &str) -> MessageRow {
        MessageRow {
            chat: chat.to_string(),
            id: id.to_string(),
            sender: "me@s.whatsapp.net".to_string(),
            from_me: true,
            ts: 1,
            server_ts: 1,
            kind: "text".to_string(),
            body: "hi".to_string(),
            status: status.to_string(),
            ..MessageRow::default()
        }
    }

    #[test]
    fn ack_advances_status() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(upsert_message(
            &conn,
            &outbound_row("c@s.whatsapp.net", "m1", STATUS_SENT)
        ));
        apply_server_ack(&conn, "c@s.whatsapp.net", "m1");
        apply_receipt_to_status(
            &conn,
            &ReceiptMark {
                chat: "c@s.whatsapp.net".to_string(),
                msg_id: "m1".to_string(),
                participant: "peer".to_string(),
                kind: "delivered".to_string(),
                ts: 2,
            },
        );
        apply_receipt_to_status(
            &conn,
            &ReceiptMark {
                chat: "c@s.whatsapp.net".to_string(),
                msg_id: "m1".to_string(),
                participant: "peer".to_string(),
                kind: "read".to_string(),
                ts: 3,
            },
        );
        let status: String = conn
            .query_row("SELECT status FROM messages WHERE id = 'm1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(status, STATUS_READ);
        // Unknown receipt kinds leave the row alone.
        apply_receipt_to_status(
            &conn,
            &ReceiptMark {
                chat: "c@s.whatsapp.net".to_string(),
                msg_id: "m1".to_string(),
                participant: "peer".to_string(),
                kind: "played".to_string(),
                ts: 4,
            },
        );
        let status: String = conn
            .query_row("SELECT status FROM messages WHERE id = 'm1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(status, STATUS_READ);
        // A failed row is never regressed by a late ack.
        assert!(upsert_message(
            &conn,
            &outbound_row("c@s.whatsapp.net", "m2", STATUS_FAILED)
        ));
        apply_server_ack(&conn, "c@s.whatsapp.net", "m2");
        let status: String = conn
            .query_row("SELECT status FROM messages WHERE id = 'm2'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(status, STATUS_FAILED);
    }

    #[tokio::test]
    async fn failure_marks_failed_with_retry() {
        let h = harness();
        *h.link.fail.lock().unwrap_or_else(|e| e.into_inner()) = Some("boom".to_string());
        send_text(&h.deps, 8, "peer@s.whatsapp.net", "hi", None, &[])
            .await
            .unwrap_err();
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "pending-8").as_deref(),
            Some(STATUS_FAILED)
        );
        assert!(
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::SendResult {
                    req_id: 8,
                    error: Some(ErrorCode::Link),
                }))
        );
        // Retry is a fresh send: the failed row stays as history, the retry
        // adopts the server id.
        *h.link.fail.lock().unwrap_or_else(|e| e.into_inner()) = None;
        send_text(&h.deps, 9, "peer@s.whatsapp.net", "hi", None, &[])
            .await
            .unwrap();
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "SERVERID1").as_deref(),
            Some(STATUS_SENT)
        );
        assert_eq!(
            row_status(&h.deps, "peer@s.whatsapp.net", "pending-8").as_deref(),
            Some(STATUS_FAILED)
        );
    }

    #[tokio::test]
    async fn mark_read_clears_unread() {
        let h = harness();
        {
            let conn = lock_db(&h.deps);
            crate::store::chats::upsert_chat(
                &conn,
                &crate::store::chats::ChatRow {
                    jid: "peer@s.whatsapp.net".to_string(),
                    unread: 3,
                    ..crate::store::chats::ChatRow::default()
                },
            );
            for (id, ts) in [("a", 10), ("b", 20)] {
                assert!(upsert_message(
                    &conn,
                    &MessageRow {
                        chat: "peer@s.whatsapp.net".to_string(),
                        id: id.to_string(),
                        sender: "peer@s.whatsapp.net".to_string(),
                        ts,
                        server_ts: ts,
                        kind: "text".to_string(),
                        body: id.to_string(),
                        status: STATUS_DELIVERED.to_string(),
                        ..MessageRow::default()
                    }
                ));
            }
        }
        mark_read(&h.deps, "peer@s.whatsapp.net", 20).await.unwrap();
        assert_eq!(
            h.link.calls(),
            [Call::ReadReceipt {
                chat: "peer@s.whatsapp.net".to_string(),
                ids: vec![
                    ("peer@s.whatsapp.net".to_string(), "a".to_string()),
                    ("peer@s.whatsapp.net".to_string(), "b".to_string()),
                ],
            }]
        );
        let unread: i64 = {
            let conn = lock_db(&h.deps);
            conn.query_row(
                "SELECT unread FROM chats WHERE jid = 'peer@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(unread, 0);
        assert!(
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::ReceiptChanged {
                    chat: "peer@s.whatsapp.net".to_string(),
                }))
        );
    }

    /// M-I9 (F5a): only unreceipted inbound rows at or before the
    /// watermark are receipted — an already-receipted old row and a
    /// future row stay out, and a second mark-read sends nothing new
    /// (the accepted receipts advance the local watermark).
    #[tokio::test]
    async fn mark_read_receipts_only_unreceipted_inbound() {
        let h = harness();
        {
            let conn = lock_db(&h.deps);
            crate::store::chats::upsert_chat(
                &conn,
                &crate::store::chats::ChatRow {
                    jid: "peer@s.whatsapp.net".to_string(),
                    unread: 5,
                    ..crate::store::chats::ChatRow::default()
                },
            );
            for (id, ts) in [
                ("old", 100),
                ("n1", 200),
                ("n2", 210),
                ("n3", 220),
                ("future", 999),
            ] {
                assert!(upsert_message(
                    &conn,
                    &MessageRow {
                        chat: "peer@s.whatsapp.net".to_string(),
                        id: id.to_string(),
                        sender: "peer@s.whatsapp.net".to_string(),
                        ts,
                        server_ts: ts,
                        kind: "text".to_string(),
                        body: id.to_string(),
                        status: STATUS_DELIVERED.to_string(),
                        ..MessageRow::default()
                    }
                ));
            }
            crate::store::messages::set_receipt(
                &conn,
                "peer@s.whatsapp.net",
                "old",
                "peer@s.whatsapp.net",
                "read",
                100,
            );
        }
        mark_read(&h.deps, "peer@s.whatsapp.net", 220)
            .await
            .unwrap();
        let sent: Vec<(String, String)> = h
            .link
            .calls()
            .iter()
            .flat_map(|c| match c {
                Call::ReadReceipt { ids, .. } => ids.clone(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(
            sent,
            [
                ("peer@s.whatsapp.net".to_string(), "n1".to_string()),
                ("peer@s.whatsapp.net".to_string(), "n2".to_string()),
                ("peer@s.whatsapp.net".to_string(), "n3".to_string()),
            ]
        );
        // Watermark advanced locally: re-marking sends nothing more.
        mark_read(&h.deps, "peer@s.whatsapp.net", 220)
            .await
            .unwrap();
        let sent2: usize = h
            .link
            .calls()
            .iter()
            .map(|c| match c {
                Call::ReadReceipt { ids, .. } => ids.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(sent2, 3);
    }

    #[tokio::test]
    async fn mark_read_failure_keeps_unread() {
        let h = harness();
        {
            let conn = lock_db(&h.deps);
            crate::store::chats::upsert_chat(
                &conn,
                &crate::store::chats::ChatRow {
                    jid: "peer@s.whatsapp.net".to_string(),
                    unread: 2,
                    ..crate::store::chats::ChatRow::default()
                },
            );
            assert!(upsert_message(
                &conn,
                &MessageRow {
                    chat: "peer@s.whatsapp.net".to_string(),
                    id: "a".to_string(),
                    sender: "peer@s.whatsapp.net".to_string(),
                    ts: 10,
                    ..MessageRow::default()
                }
            ));
        }
        let before: i64 = {
            let conn = lock_db(&h.deps);
            conn.query_row(
                "SELECT unread FROM chats WHERE jid = 'peer@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        // Intake of the inbound message above already incremented the seeded
        // counter; the failed send must leave it exactly there.
        assert_eq!(before, 3);
        *h.link.fail.lock().unwrap_or_else(|e| e.into_inner()) = Some("offline".to_string());
        assert!(mark_read(&h.deps, "peer@s.whatsapp.net", 10).await.is_err());
        let unread: i64 = {
            let conn = lock_db(&h.deps);
            conn.query_row(
                "SELECT unread FROM chats WHERE jid = 'peer@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(unread, before);
    }

    #[tokio::test]
    async fn presence_and_typing_reach_link() {
        let h = harness();
        subscribe_presence(&h.deps, "peer@s.whatsapp.net")
            .await
            .unwrap();
        set_typing(&h.deps, "peer@s.whatsapp.net", true)
            .await
            .unwrap();
        set_typing(&h.deps, "peer@s.whatsapp.net", false)
            .await
            .unwrap();
        assert_eq!(
            h.link.calls(),
            [
                Call::Subscribe("peer@s.whatsapp.net".to_string()),
                Call::Typing("peer@s.whatsapp.net".to_string(), true),
                Call::Typing("peer@s.whatsapp.net".to_string(), false),
            ]
        );
    }
}
