// SPDX-License-Identifier: GPL-3.0-or-later
//! Crate event → domain event translation (Task 4).
//!
//! Pure functions only: no DB, no network. Rows reach `app.db` through the
//! durability hook / actor intake (`history.rs`), never here.

use whatsapp_rust::types::events::{
    ArchiveUpdate, BusinessStatusUpdate, ChatPresenceUpdate, ClearChatUpdate, ContactUpdate,
    ContactUpdated, DeleteChatUpdate, Event, GroupUpdate, InboundMessage, LockChatUpdate,
    MarkChatAsReadUpdate, MuteUpdate, PinUpdate, PresenceUpdate, Receipt, StarUpdate,
};

use super::ReceivedOp;
use whatsapp_rust::types::presence::{ChatActivity, PresenceStatus};
use whatsapp_rust::waproto::whatsapp as wa;

use super::{DomainEvent, ReceiptMark, ReceivedMessage};
use crate::store::chats::ChatRow;
use crate::store::messages::MessageRow;

/// Translated message payload.
#[derive(Debug, Clone, PartialEq)]
pub enum MessageContent {
    Text {
        body: String,
    },
    Media {
        media_id: Option<String>,
        kind: String,
        caption: Option<String>,
    },
    /// Incoming reaction (`reaction_message.key` names the target; an empty
    /// `text` removes the reactor's reaction). Never a row: applied to the
    /// target via [`IntakeOutcome::React`].
    Reaction {
        target_id: Option<String>,
        text: String,
    },
    Poll {
        question: String,
    },
    /// Edited replacement (`protocol_message.edited_message`, `MESSAGE_EDIT`
    /// type; `key.id` names the target). Never a row: applied to the target
    /// via [`IntakeOutcome::Edit`].
    Edited {
        target_id: String,
        content: Box<MessageContent>,
    },
    /// Deleted message (`protocol_message` revoke; `key.id` names the target
    /// when present). A target-less revoke still renders a "Message deleted"
    /// placeholder row (never drops traffic).
    Revoked {
        target_id: Option<String>,
    },
    /// Unknown type: still renders a placeholder row (never drops traffic).
    Unsupported,
}

/// Quoted (replied-to) message reference from `ContextInfo`: the stanza id
/// plus the original sender when the wire named one. The chat is implied
/// (quotes always target the open chat).
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteRef {
    pub id: String,
    pub sender: Option<String>,
}

/// Inbound intake decision for one classified payload (Task 19): inserts for
/// fresh traffic, in-place applications for edits/revokes/reactions,
/// `Drop` for target-less operations that name nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum IntakeOutcome {
    Insert(MessageRow),
    Edit {
        chat: String,
        target_id: String,
        body: String,
        kind: String,
        ts: i64,
    },
    Revoke {
        chat: String,
        target_id: String,
    },
    React {
        chat: String,
        target_id: String,
        sender: String,
        emoji: String,
        ts: i64,
    },
    Drop,
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0xf) as usize] as char);
    }
    out
}

/// Content-addressed media id: the plaintext SHA-256 the phone sent, so the
/// L1f media cache can key downloads before any store row exists.
fn media_id_of(sha256: &Option<Vec<u8>>) -> Option<String> {
    sha256.as_ref().map(|b| hex(b))
}

/// Target id carried by a `protocol_message` (`key.id`), if it names one.
fn protocol_target(pm: &wa::message::ProtocolMessage) -> Option<String> {
    pm.key
        .as_option()
        .and_then(|k| k.id.clone())
        .filter(|id| !id.is_empty())
}

/// Classify a decrypted `wa::Message` (field reads only, never copied code).
pub fn wa_to_content(msg: &wa::Message) -> MessageContent {
    if let Some(pm) = msg.protocol_message.as_option() {
        match pm.r#type {
            Some(wa::message::protocol_message::Type::Revoke) => {
                return MessageContent::Revoked {
                    target_id: protocol_target(pm),
                };
            }
            Some(wa::message::protocol_message::Type::MessageEdit) => {
                if let (Some(target_id), Some(edited)) = (
                    protocol_target(pm),
                    pm.edited_message.as_option().map(wa_to_content),
                ) {
                    return MessageContent::Edited {
                        target_id,
                        content: Box::new(edited),
                    };
                }
                // A target-less edit names nothing: fall through to the
                // plain classification below (usually `Unsupported`).
            }
            _ => {}
        }
    }
    if let Some(body) = msg.conversation.clone() {
        return MessageContent::Text { body };
    }
    if let Some(ext) = msg.extended_text_message.as_option()
        && let Some(body) = ext.text.clone()
    {
        return MessageContent::Text { body };
    }
    // Media kinds share the same shape (content-addressed by `file_sha256`);
    // only image/video carry a plain-string caption in v1.
    if let Some(img) = msg.image_message.as_option() {
        return MessageContent::Media {
            media_id: media_id_of(&img.file_sha256),
            kind: "image".to_string(),
            caption: img.caption.clone(),
        };
    }
    if let Some(vid) = msg.video_message.as_option() {
        return MessageContent::Media {
            media_id: media_id_of(&vid.file_sha256),
            kind: "video".to_string(),
            caption: vid.caption.clone(),
        };
    }
    if let Some(doc) = msg.document_message.as_option() {
        return MessageContent::Media {
            media_id: media_id_of(&doc.file_sha256),
            kind: "document".to_string(),
            caption: doc.title.clone(),
        };
    }
    if let Some(aud) = msg.audio_message.as_option() {
        return MessageContent::Media {
            media_id: media_id_of(&aud.file_sha256),
            kind: "audio".to_string(),
            caption: None,
        };
    }
    if let Some(st) = msg.sticker_message.as_option() {
        return MessageContent::Media {
            media_id: media_id_of(&st.file_sha256),
            kind: "sticker".to_string(),
            caption: None,
        };
    }
    if let Some(re) = msg.reaction_message.as_option() {
        return MessageContent::Reaction {
            target_id: re
                .key
                .as_option()
                .and_then(|k| k.id.clone())
                .filter(|id| !id.is_empty()),
            text: re.text.clone().unwrap_or_default(),
        };
    }
    // v4 is an opaque `FutureProofMessage` on this crate version: not decoded.
    for poll in [
        &msg.poll_creation_message,
        &msg.poll_creation_message_v2,
        &msg.poll_creation_message_v3,
        &msg.poll_creation_message_v5,
        &msg.poll_creation_message_v6,
    ] {
        if let Some(p) = poll.as_option() {
            return MessageContent::Poll {
                question: p.name.clone().unwrap_or_default(),
            };
        }
    }
    MessageContent::Unsupported
}

/// Row kind/body/media/revoked for one classified payload (shared by the
/// live and history-sync intake paths so both render the same rows).
fn content_to_row_parts(content: MessageContent) -> (String, String, Option<String>, bool) {
    match content {
        MessageContent::Text { body } => ("text".to_string(), body, None, false),
        MessageContent::Media {
            media_id,
            kind,
            caption,
        } => (kind, caption.unwrap_or_default(), media_id, false),
        MessageContent::Reaction { text, .. } => ("reaction".to_string(), text, None, false),
        MessageContent::Poll { question } => ("poll".to_string(), question, None, false),
        MessageContent::Edited { content, .. } => content_to_row_parts(*content),
        MessageContent::Revoked { .. } => ("revoked".to_string(), String::new(), None, true),
        MessageContent::Unsupported => ("unsupported".to_string(), String::new(), None, false),
    }
}

/// Displayable replacement carried by an edit: text and media-caption edits
/// rewrite the row; edits to reactions/polls/revokes name no replacement.
fn edit_replacement(content: &MessageContent) -> Option<(String, String)> {
    match content {
        MessageContent::Text { body } => Some(("text".to_string(), body.clone())),
        MessageContent::Media {
            kind, caption, ..
        } => Some((kind.clone(), caption.clone().unwrap_or_default())),
        _ => None,
    }
}

/// Quoted reference for one decrypted payload: `extended_text_message`
/// context info only (text replies; the only quote shape the timeline
/// renders). Media-quote stanzas keep no quoted preview in v1.
pub fn quote_of(msg: &wa::Message) -> Option<QuoteRef> {
    let ctx = msg
        .extended_text_message
        .as_option()?
        .context_info
        .as_option()?;
    let id = ctx.stanza_id.clone().filter(|id| !id.is_empty())?;
    Some(QuoteRef {
        id,
        sender: ctx.participant.clone(),
    })
}

/// Intake decision for one live inbound message: inserts for fresh traffic,
/// in-place applications for edits/revokes/reactions, `Drop` for
/// operations that name no target.
pub fn inbound_outcome(m: &InboundMessage) -> IntakeOutcome {
    let info = &m.info;
    let chat = info.source.chat.to_string();
    let ts = info.timestamp.as_secs();
    match wa_to_content(&m.message) {
        MessageContent::Edited { target_id, content } => {
            match edit_replacement(&content) {
                Some((kind, body)) => IntakeOutcome::Edit {
                    chat,
                    target_id,
                    body,
                    kind,
                    ts,
                },
                None => IntakeOutcome::Drop,
            }
        }
        MessageContent::Revoked { target_id } => match target_id {
            Some(target_id) => IntakeOutcome::Revoke { chat, target_id },
            // Target-less revokes keep the current placeholder-row behaviour.
            None => IntakeOutcome::Insert(inbound_to_row(m)),
        },
        MessageContent::Reaction { target_id, text } => match target_id {
            Some(target_id) => IntakeOutcome::React {
                chat,
                target_id,
                sender: info.source.sender.to_string(),
                emoji: text,
                ts,
            },
            None => IntakeOutcome::Drop,
        },
        _ => IntakeOutcome::Insert(inbound_to_row(m)),
    }
}

/// Whole-row translation of one inbound message for idempotent intake.
pub fn inbound_to_row(m: &InboundMessage) -> MessageRow {
    let info = &m.info;
    let (kind, body, media_id, revoked) = content_to_row_parts(wa_to_content(&m.message));
    let ts = info.timestamp.as_secs();
    MessageRow {
        chat: info.source.chat.to_string(),
        id: info.id.to_string(),
        sender: info.source.sender.to_string(),
        from_me: info.source.is_from_me,
        ts,
        server_ts: ts,
        kind,
        body,
        media_id,
        quoted_id: quote_of(&m.message).map(|q| q.id),
        revoked,
        status: if info.source.is_from_me {
            "sent".to_string()
        } else {
            "delivered".to_string()
        },
        ..MessageRow::default()
    }
}

/// One chat row per history-sync conversation. Pure: canonicalisation happens
/// at the store boundary (`upsert_chat`), never here. For groups the wire
/// `name` is the subject, so it outranks `display_name`; for DMs the phone
/// keeps `display_name` first (it carries the contact's own naming).
fn history_conversation_to_chat(conv: &wa::Conversation) -> ChatRow {
    let is_group = conv.id.ends_with("@g.us");
    let name = if is_group {
        conv.name
            .clone()
            .or_else(|| conv.display_name.clone())
            .or_else(|| conv.username.clone())
    } else {
        conv.display_name
            .clone()
            .or_else(|| conv.name.clone())
            .or_else(|| conv.username.clone())
    };
    ChatRow {
        jid: conv.id.clone(),
        kind: if is_group {
            "group".to_string()
        } else {
            "dm".to_string()
        },
        name: name.unwrap_or_default(),
        last_ts: conv
            .last_msg_timestamp
            .or(conv.conversation_timestamp)
            .map(|t| t as i64)
            .unwrap_or(0),
        unread: conv.unread_count.map(|u| u as i64).unwrap_or(0),
        unread_mention: conv.unread_mention_count.map(|u| u as i64).unwrap_or(0),
        pinned_ts: conv.pinned.map(|p| p as i64).unwrap_or(0),
        archived: conv.archived.unwrap_or(false),
        locked: conv.locked.unwrap_or(false),
        ..ChatRow::default()
    }
}

/// Sender and from-me flag for one history-sync message: `key.participant`
/// first, then the info-level participant, else the conversation JID.
/// `None` when the entry carries no keyable payload (shared with
/// [`history_message_to_row`], which also needs no row in that case).
pub fn history_message_sender(chat: &str, msg: &wa::HistorySyncMsg) -> Option<(String, bool)> {
    let info = msg.message.as_option()?;
    let key = info.key.as_option()?;
    let sender = key
        .participant
        .clone()
        .or_else(|| info.participant.clone())
        .unwrap_or_else(|| chat.to_string());
    Some((sender, key.from_me.unwrap_or(false)))
}

/// One store row per history-sync message, or `None` when the entry carries
/// no keyable payload (nothing to upsert idempotently; never drops traffic
/// that has an id).
fn history_message_to_row(chat: &str, msg: &wa::HistorySyncMsg) -> Option<MessageRow> {
    let info = msg.message.as_option()?;
    let id = info.key.as_option()?.id.clone()?;
    let (sender, from_me) = history_message_sender(chat, msg)?;
    let (kind, body, media_id, revoked) = match info.message.as_option() {
        Some(payload) => content_to_row_parts(wa_to_content(payload)),
        None => ("unsupported".to_string(), String::new(), None, false),
    };
    let ts = info.message_timestamp.unwrap_or(0) as i64;
    Some(MessageRow {
        chat: chat.to_string(),
        id,
        sender,
        from_me,
        ts,
        server_ts: ts,
        kind,
        body,
        media_id,
        quoted_id: info
            .message
            .as_option()
            .and_then(quote_of)
            .map(|q| q.id),
        revoked,
        status: if from_me {
            "sent".to_string()
        } else {
            "delivered".to_string()
        },
        ..MessageRow::default()
    })
}

/// Intake decision for one history-sync message: inserts for fresh traffic,
/// in-place applications for edits/revokes/reactions. Unlike the live path,
/// target-less revokes still insert their placeholder row (history import
/// never drops keyed traffic), and target-less edits/reactions drop.
fn history_message_outcome(chat: &str, msg: &wa::HistorySyncMsg) -> Option<IntakeOutcome> {
    let info = msg.message.as_option()?;
    let payload = info.message.as_option()?;
    let ts = info.message_timestamp.unwrap_or(0) as i64;
    let (sender, _from_me) = history_message_sender(chat, msg)?;
    match wa_to_content(payload) {
        MessageContent::Edited { target_id, content } => {
            edit_replacement(&content).map(|(kind, body)| IntakeOutcome::Edit {
                chat: chat.to_string(),
                target_id,
                body,
                kind,
                ts,
            })
        }
        MessageContent::Revoked { target_id } => match target_id {
            Some(target_id) => Some(IntakeOutcome::Revoke {
                chat: chat.to_string(),
                target_id,
            }),
            None => history_message_to_row(chat, msg).map(IntakeOutcome::Insert),
        },
        MessageContent::Reaction { target_id, text } => target_id.map(|target_id| {
            IntakeOutcome::React {
                chat: chat.to_string(),
                target_id,
                sender,
                emoji: text,
                ts,
            }
        }),
        _ => history_message_to_row(chat, msg).map(IntakeOutcome::Insert),
    }
}

/// History-sync decode helper (F4): one chat row per conversation plus one
/// intake outcome per keyed message, mirroring the live `inbound_outcome`
/// mapping. Pure: no DB, no network.
pub fn history_sync_to_rows(sync: &wa::HistorySync) -> (Vec<ChatRow>, Vec<IntakeOutcome>) {
    let mut chats = Vec::with_capacity(sync.conversations.len());
    let mut messages = Vec::new();
    for conv in &sync.conversations {
        chats.push(history_conversation_to_chat(conv));
        for msg in &conv.messages {
            if let Some(outcome) = history_message_outcome(&conv.id, msg) {
                messages.push(outcome);
            }
        }
    }
    (chats, messages)
}

/// One store-ready receipt mark per referenced message id.
pub fn receipt_to_store(r: &Receipt) -> Vec<ReceiptMark> {
    let chat = r.source.chat.to_string();
    let participant = r.source.sender.to_string();
    let kind = r.r#type.as_wire_str().to_string();
    let ts = r.timestamp.as_secs();
    r.message_ids
        .iter()
        .map(|id| ReceiptMark {
            chat: chat.clone(),
            msg_id: id.to_string(),
            participant: participant.clone(),
            kind: kind.clone(),
            ts,
        })
        .collect()
}

fn presence_to_domain(p: &PresenceUpdate) -> DomainEvent {
    DomainEvent::PresenceChanged {
        jid: p.from.to_string(),
        online: p.status == PresenceStatus::Available,
    }
}

fn chat_presence_to_domain(c: &ChatPresenceUpdate) -> DomainEvent {
    DomainEvent::ChatPresenceChanged {
        chat: c.source.chat.to_string(),
        typing: matches!(c.state, ChatActivity::Typing | ChatActivity::RecordingAudio),
    }
}

fn contact_to_domain(u: &ContactUpdate) -> DomainEvent {
    // `wa::ContactAction`: fullName/firstName plus the lidJid/pnJid pair the
    // crate also uses to learn LID∼PN mappings.
    let action = u.action.as_ref();
    DomainEvent::ContactChanged {
        jid: u.jid.to_string(),
        full_name: action.full_name.clone(),
        first_name: action.first_name.clone(),
        lid_jid: action.lid_jid.clone(),
        pn_jid: action.pn_jid.clone(),
    }
}

fn contact_updated_to_domain(u: &ContactUpdated) -> DomainEvent {
    DomainEvent::ContactChanged {
        jid: u.jid.to_string(),
        full_name: None,
        first_name: None,
        lid_jid: None,
        pn_jid: None,
    }
}

/// Task 13: app-state chat actions map onto plain domain events. A payload
/// whose flag is absent maps to `None`: the arm never fabricates a state
/// the phone did not send (e.g. an unflagged lock is not an unlock).
fn pin_to_domain(u: &PinUpdate) -> Option<DomainEvent> {
    u.action.pinned.map(|pinned| DomainEvent::PinChanged {
        jid: u.jid.to_string(),
        pinned,
        ts: u.timestamp.as_secs(),
    })
}

fn mute_to_domain(u: &MuteUpdate) -> Option<DomainEvent> {
    let muted = u.action.muted?;
    // Wire milliseconds (`-1` = indefinite, `0` = unmuted) onto the
    // store's epoch-seconds `muted_until` (`i64::MAX` = indefinite).
    let until_secs = if !muted {
        0
    } else {
        match u.action.mute_end_timestamp {
            Some(ms) if ms > 0 => ms / 1000,
            _ => i64::MAX,
        }
    };
    Some(DomainEvent::MuteChanged {
        jid: u.jid.to_string(),
        muted,
        until_secs,
    })
}

fn archive_to_domain(u: &ArchiveUpdate) -> Option<DomainEvent> {
    u.action
        .archived
        .map(|archived| DomainEvent::ArchiveChanged {
            jid: u.jid.to_string(),
            archived,
        })
}

fn lock_to_domain(u: &LockChatUpdate) -> Option<DomainEvent> {
    u.action.locked.map(|locked| DomainEvent::LockChanged {
        jid: u.jid.to_string(),
        locked,
    })
}

fn mark_read_to_domain(u: &MarkChatAsReadUpdate) -> Option<DomainEvent> {
    u.action.read.map(|read| DomainEvent::ChatReadChanged {
        jid: u.jid.to_string(),
        read,
    })
}

/// Task 19: a star flag maps onto a domain event; an absent flag (the
/// action carries no star state) maps to `None`, like every other Task 13
/// arm — the mirror never fabricates a state the phone did not send.
fn star_to_domain(u: &StarUpdate) -> Option<DomainEvent> {
    u.action.starred.map(|starred| DomainEvent::MessageStarred {
        chat: u.chat_jid.to_string(),
        msg_id: u.message_id.clone(),
        starred,
    })
}

fn delete_to_domain(u: &DeleteChatUpdate) -> Option<DomainEvent> {
    Some(DomainEvent::ChatDeleted {
        jid: u.jid.to_string(),
    })
}

fn clear_to_domain(u: &ClearChatUpdate) -> Option<DomainEvent> {
    Some(DomainEvent::ChatCleared {
        jid: u.jid.to_string(),
    })
}

/// Verified business name, or `None` when the update carries no naming:
/// every other business update (profile/products/collections/…) names
/// nobody, and an empty verified name is not a name.
fn business_to_domain(u: &BusinessStatusUpdate) -> Option<DomainEvent> {
    let name = u
        .verified_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(DomainEvent::BusinessNameChanged {
        jid: u.jid.to_string(),
        verified_name: name.to_string(),
    })
}

fn group_to_domain(g: &GroupUpdate) -> DomainEvent {
    // Only a subject-change action carries a new name; every other action
    // leaves naming to the stored subject / group-info fetch in the actor.
    let subject = match g.action.as_ref() {
        whatsapp_rust::wacore::stanza::groups::GroupNotificationAction::Subject {
            subject, ..
        } => Some(subject.clone()),
        _ => None,
    };
    DomainEvent::GroupChanged {
        jid: g.group_jid.to_string(),
        subject,
    }
}

fn received_from_inbound(m: &InboundMessage) -> ReceivedMessage {
    let info = &m.info;
    // Task 19: the op rides with the payload so the actor backstop applies
    // the same outcome the durability hook committed (no re-classification).
    let (kind, body, media_id, op) = match inbound_outcome(m) {
        IntakeOutcome::Insert(row) => (row.kind, row.body, row.media_id, ReceivedOp::Insert),
        IntakeOutcome::Edit {
            target_id,
            body,
            kind,
            ..
        } => (kind, body, None, ReceivedOp::Edit { target_id }),
        IntakeOutcome::Revoke { target_id, .. } => (
            "revoked".to_string(),
            String::new(),
            None,
            ReceivedOp::Revoke { target_id },
        ),
        IntakeOutcome::React {
            target_id, emoji, ..
        } => (
            "reaction".to_string(),
            emoji.clone(),
            None,
            ReceivedOp::React { target_id, emoji },
        ),
        IntakeOutcome::Drop => (
            "unsupported".to_string(),
            String::new(),
            None,
            ReceivedOp::Drop,
        ),
    };
    ReceivedMessage {
        chat: info.source.chat.to_string(),
        msg_id: info.id.to_string(),
        sender: info.source.sender.to_string(),
        from_me: info.source.is_from_me,
        ts: info.timestamp.as_secs(),
        kind,
        body,
        media_id,
        quoted_id: quote_of(&m.message).map(|q| q.id),
        push_name: info.push_name.to_string(),
        op,
    }
}

/// Map a crate event to a domain event; `None` for events P1 ignores.
/// Extends the P0 `map_event` (now delegated to this function): pairing and
/// connection lifecycle arms are preserved verbatim.
pub fn event_to_domain(ev: &Event) -> Option<DomainEvent> {
    Some(match ev {
        Event::PairingQrCode(qr) => DomainEvent::QrCode {
            code: qr.code.clone(),
            timeout_secs: qr.timeout.as_secs(),
        },
        Event::PairingCode(pc) => DomainEvent::PairCode {
            code: pc.code.clone(),
            timeout_secs: pc.timeout.as_secs(),
        },
        Event::PairingCodeError(e) => DomainEvent::PairCodeError {
            message: format!("{e:?}"),
        },
        Event::PairingQrCodesExhausted(_) => DomainEvent::QrExhausted,
        Event::PairSuccess(p) => DomainEvent::Paired {
            account_id: String::new(),
            pn: Some(p.id.user.to_string()),
        },
        Event::Connected(_) => DomainEvent::Connected,
        Event::Disconnected(_) => DomainEvent::Disconnected,
        Event::LoggedOut(_) => DomainEvent::LoggedOut {
            account_id: String::new(),
        },
        Event::TemporaryBan(ban) => DomainEvent::TemporaryBan {
            message: ban
                .message
                .clone()
                .unwrap_or_else(|| format!("{:?}, {}s", ban.code, ban.expire.as_secs())),
        },
        Event::Messages(batch) => DomainEvent::MessageReceived {
            messages: batch.iter().map(received_from_inbound).collect(),
        },
        Event::Receipt(r) => DomainEvent::ReceiptChanged {
            receipts: receipt_to_store(r),
        },
        Event::Presence(p) => presence_to_domain(p),
        Event::ChatPresence(c) => chat_presence_to_domain(c),
        Event::ContactUpdate(u) => contact_to_domain(u),
        Event::ContactUpdated(u) => contact_updated_to_domain(u),
        Event::BusinessStatusUpdate(u) => return business_to_domain(u),
        // Own push-name changes and the retired push-name slot never name a
        // peer: a peer's push name arrives only via `MessageInfo.push_name`
        // (live) and history-sync `pushnames`.
        Event::SelfPushNameUpdated(_) | Event::RetiredPushNameUpdate(_) => return None,
        Event::GroupUpdate(g) => group_to_domain(g),
        Event::PinUpdate(u) => pin_to_domain(u)?,
        Event::MuteUpdate(u) => mute_to_domain(u)?,
        Event::ArchiveUpdate(u) => archive_to_domain(u)?,
        Event::LockChatUpdate(u) => lock_to_domain(u)?,
        Event::MarkChatAsReadUpdate(u) => mark_read_to_domain(u)?,
        Event::DeleteChatUpdate(u) => delete_to_domain(u)?,
        Event::ClearChatUpdate(u) => clear_to_domain(u)?,
        Event::StarUpdate(u) => return star_to_domain(u),
        Event::DeleteMessageForMeUpdate(u) => DomainEvent::MessageDeleted {
            chat: u.chat_jid.to_string(),
            msg_id: u.message_id.clone(),
        },
        Event::HistorySync(sync) => DomainEvent::HistorySynced {
            sync_type: sync.sync_type(),
            progress: sync.progress(),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use wa::message::{ExtendedTextMessage, ImageMessage, ReactionMessage};
    use whatsapp_rust::types::events::{ConnectFailureReason, MessageBatch};
    use whatsapp_rust::types::events::{
        Connected, LoggedOut, PairSuccess, PairingQrCode, PairingQrCodesExhausted,
    };
    use whatsapp_rust::types::message::{MessageInfo, MessageSource};
    use whatsapp_rust::waproto::protobuf::MessageField;
    use whatsapp_rust::{Jid, Timestamp};

    const TS_MILLIS: i64 = 1_700_000_000_000;

    fn ts() -> Timestamp {
        Timestamp::from_millis(TS_MILLIS).expect("fixture timestamp in range")
    }

    fn source(chat: &str, sender: &str, from_me: bool) -> MessageSource {
        MessageSource {
            chat: chat.parse().expect("fixture chat parses as Jid"),
            sender: sender.parse().expect("fixture sender parses as Jid"),
            is_from_me: from_me,
            is_group: false,
            ..Default::default()
        }
    }

    fn info(chat: &str, sender: &str, id: &str, from_me: bool) -> Arc<MessageInfo> {
        Arc::new(MessageInfo {
            source: source(chat, sender, from_me),
            id: id.into(),
            push_name: "Ann".into(),
            timestamp: ts(),
            ..Default::default()
        })
    }

    fn inbound(msg: wa::Message, chat: &str, sender: &str, id: &str) -> InboundMessage {
        InboundMessage::builder()
            .message(Arc::new(msg))
            .info(info(chat, sender, id, false))
            .build()
    }

    fn text_msg(body: &str) -> wa::Message {
        let mut msg = wa::Message::default();
        msg.conversation = Some(body.to_string());
        msg
    }

    #[test]
    fn text_maps_to_body() {
        assert_eq!(
            wa_to_content(&text_msg("hello")),
            MessageContent::Text {
                body: "hello".to_string()
            }
        );
        let mut msg = wa::Message::default();
        let mut ext = ExtendedTextMessage::default();
        ext.text = Some("rich hello".to_string());
        msg.extended_text_message = MessageField::some(ext);
        assert_eq!(
            wa_to_content(&msg),
            MessageContent::Text {
                body: "rich hello".to_string()
            }
        );
    }

    #[test]
    fn media_maps_to_media_id() {
        let mut img = ImageMessage::default();
        img.file_sha256 = Some(vec![0xab, 0xcd]);
        img.caption = Some("beach".to_string());
        let mut msg = wa::Message::default();
        msg.image_message = MessageField::some(img);
        assert_eq!(
            wa_to_content(&msg),
            MessageContent::Media {
                media_id: Some("abcd".to_string()),
                kind: "image".to_string(),
                caption: Some("beach".to_string()),
            }
        );
    }

    #[test]
    fn revoke_protocol_message_maps_to_deleted_row() {
        let mut pm = wa::message::ProtocolMessage::default();
        pm.r#type = Some(wa::message::protocol_message::Type::Revoke);
        let mut payload = wa::Message::default();
        payload.protocol_message = MessageField::some(pm);
        assert_eq!(
            wa_to_content(&payload),
            MessageContent::Revoked { target_id: None }
        );
        let row = inbound_to_row(&inbound(
            payload,
            "a@s.whatsapp.net",
            "a@s.whatsapp.net",
            "M1",
        ));
        assert_eq!(row.kind, "revoked");
        assert!(row.revoked);
    }

    #[test]
    fn unknown_type_maps_to_unsupported_row() {
        assert_eq!(
            wa_to_content(&wa::Message::default()),
            MessageContent::Unsupported
        );
        let row = inbound_to_row(&inbound(
            wa::Message::default(),
            "a@s.whatsapp.net",
            "a@s.whatsapp.net",
            "M1",
        ));
        assert_eq!(row.kind, "unsupported");
        assert_eq!(row.chat, "a@s.whatsapp.net");
        assert_eq!(row.id, "M1");
    }

    #[test]
    fn contact_action_maps_names_and_alias_pair() {
        use whatsapp_rust::types::events::ContactUpdate;
        let mut action = wa::sync_action_value::ContactAction::default();
        action.full_name = Some("Ann Doe".to_string());
        action.first_name = Some("Ann".to_string());
        action.lid_jid = Some("12345@lid".to_string());
        action.pn_jid = Some("5511917765309@s.whatsapp.net".to_string());
        let ev = Event::ContactUpdate(
            ContactUpdate::builder()
                .jid(Jid::pn("5511917765309"))
                .timestamp(ts())
                .action(Box::new(action))
                .from_full_sync(true)
                .build(),
        );
        assert_eq!(
            event_to_domain(&ev),
            Some(DomainEvent::ContactChanged {
                jid: "5511917765309@s.whatsapp.net".into(),
                full_name: Some("Ann Doe".into()),
                first_name: Some("Ann".into()),
                lid_jid: Some("12345@lid".into()),
                pn_jid: Some("5511917765309@s.whatsapp.net".into()),
            })
        );
        // `ContactUpdated` is a profile-change ping, not an app-state action:
        // it carries the JID only, never names.
        let ping = Event::ContactUpdated(
            ContactUpdated::builder()
                .jid(Jid::pn("5511917765309"))
                .timestamp(ts())
                .build(),
        );
        assert_eq!(
            event_to_domain(&ping),
            Some(DomainEvent::ContactChanged {
                jid: "5511917765309@s.whatsapp.net".into(),
                full_name: None,
                first_name: None,
                lid_jid: None,
                pn_jid: None,
            })
        );
    }

    #[test]
    fn business_status_verified_name_maps_to_domain() {
        use whatsapp_rust::types::events::{BusinessStatusUpdate, BusinessUpdateType};
        let named = Event::BusinessStatusUpdate(
            BusinessStatusUpdate::builder()
                .jid(Jid::pn("5511917765309"))
                .update_type(BusinessUpdateType::VerifiedNameChanged)
                .timestamp(ts())
                .verified_name("Acme Inc".to_string())
                .product_ids(Vec::new())
                .collection_ids(Vec::new())
                .subscriptions(Vec::new())
                .build(),
        );
        assert_eq!(
            event_to_domain(&named),
            Some(DomainEvent::BusinessNameChanged {
                jid: "5511917765309@s.whatsapp.net".into(),
                verified_name: "Acme Inc".into(),
            })
        );
        // Name-less business updates (profile/products/…) carry no naming.
        let nameless = Event::BusinessStatusUpdate(
            BusinessStatusUpdate::builder()
                .jid(Jid::pn("5511917765309"))
                .update_type(BusinessUpdateType::ProfileUpdated)
                .timestamp(ts())
                .product_ids(Vec::new())
                .collection_ids(Vec::new())
                .subscriptions(Vec::new())
                .build(),
        );
        assert_eq!(event_to_domain(&nameless), None);
    }

    #[test]
    fn own_and_retired_push_name_events_carry_no_peer_name() {
        use whatsapp_rust::types::events::{RetiredPushNameUpdate, SelfPushNameUpdated};
        // Retired: v0.8.0 dispatches nothing for this variant; a peer's push
        // name only ever arrives via `MessageInfo.push_name` (live) and
        // history-sync `pushnames`.
        assert_eq!(
            event_to_domain(&Event::RetiredPushNameUpdate(
                RetiredPushNameUpdate::builder().build()
            )),
            None
        );
        // Our own push name must never fill a peer's row.
        assert_eq!(
            event_to_domain(&Event::SelfPushNameUpdated(
                SelfPushNameUpdated::builder()
                    .from_server(true)
                    .old_name("Old".to_string())
                    .new_name("New".to_string())
                    .build()
            )),
            None
        );
    }

    #[test]
    fn receipt_maps_participant_and_kind() {
        use whatsapp_rust::types::presence::ReceiptType;
        let r = Receipt::builder()
            .source(source("g@g.us", "p@s.whatsapp.net", false))
            .message_ids(vec!["M1".into(), "M2".into()])
            .timestamp(ts())
            .r#type(ReceiptType::Read)
            .offline(false)
            .build();
        let rows = receipt_to_store(&r);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].participant, "p@s.whatsapp.net");
        assert_eq!(rows[0].kind, "read");
        assert_eq!(rows[0].msg_id, "M1");
        assert_eq!(rows[0].ts, TS_MILLIS / 1000);
        assert_eq!(rows[1].msg_id, "M2");
    }

    #[test]
    fn presence_maps_online_offline() {
        let mk = |status| {
            PresenceUpdate::builder()
                .from(Jid::pn("5511987654321"))
                .status(status)
                .build()
        };
        assert_eq!(
            event_to_domain(&Event::Presence(mk(PresenceStatus::Available))),
            Some(DomainEvent::PresenceChanged {
                jid: "5511987654321@s.whatsapp.net".into(),
                online: true
            })
        );
        assert_eq!(
            event_to_domain(&Event::Presence(mk(PresenceStatus::Unavailable))),
            Some(DomainEvent::PresenceChanged {
                jid: "5511987654321@s.whatsapp.net".into(),
                online: false
            })
        );
    }

    #[test]
    fn messages_batch_maps_all_rows() {
        let batch = MessageBatch::builder()
            .messages(Arc::from(vec![
                inbound(
                    text_msg("one"),
                    "c@s.whatsapp.net",
                    "a@s.whatsapp.net",
                    "M1",
                ),
                inbound(
                    text_msg("two"),
                    "c@s.whatsapp.net",
                    "a@s.whatsapp.net",
                    "M2",
                ),
            ]))
            .origin(whatsapp_rust::types::events::BatchOrigin::Live)
            .build();
        let ev = event_to_domain(&Event::Messages(batch));
        let Some(DomainEvent::MessageReceived { messages }) = ev else {
            panic!("expected MessageReceived, got {ev:?}");
        };
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].body, "one");
        assert_eq!(messages[1].msg_id, "M2");
        assert_eq!(messages[0].chat, "c@s.whatsapp.net");
    }

    #[test]
    fn reaction_and_poll_map_to_rows() {
        let mut re = ReactionMessage::default();
        re.text = Some("👍".to_string());
        let mut msg = wa::Message::default();
        msg.reaction_message = MessageField::some(re);
        let row = inbound_to_row(&inbound(msg, "c@s.whatsapp.net", "a@s.whatsapp.net", "R1"));
        assert_eq!((row.kind.as_str(), row.body.as_str()), ("reaction", "👍"));
    }

    #[test]
    fn pairing_and_lifecycle_arms_preserved() {
        use std::time::Duration;
        assert_eq!(
            event_to_domain(&Event::Connected(Connected::builder().build())),
            Some(DomainEvent::Connected)
        );
        let qr = PairingQrCode::builder()
            .code("2@x".into())
            .timeout(Duration::from_secs(60))
            .build();
        assert_eq!(
            event_to_domain(&Event::PairingQrCode(qr)),
            Some(DomainEvent::QrCode {
                code: "2@x".into(),
                timeout_secs: 60
            })
        );
        let ex = PairingQrCodesExhausted::builder()
            .disconnected(true)
            .build();
        assert_eq!(
            event_to_domain(&Event::PairingQrCodesExhausted(ex)),
            Some(DomainEvent::QrExhausted)
        );
        let ps = PairSuccess::builder()
            .id(Jid::pn("5511987654321"))
            .lid(Jid::lid("987654321"))
            .business_name(String::new())
            .platform(String::new())
            .build();
        assert_eq!(
            event_to_domain(&Event::PairSuccess(ps)),
            Some(DomainEvent::Paired {
                account_id: String::new(),
                pn: Some("5511987654321".into())
            })
        );
        let lo = LoggedOut::builder()
            .on_connect(false)
            .reason(ConnectFailureReason::LoggedOut)
            .build();
        assert_eq!(
            event_to_domain(&Event::LoggedOut(Box::new(lo))),
            Some(DomainEvent::LoggedOut {
                account_id: String::new()
            })
        );
    }

    // Task 13: incoming app-state chat actions map onto domain events; a
    // payload without its flag maps to `None` (never a fabricated state).
    use whatsapp_rust::types::events::{
        ArchiveUpdate, ClearChatUpdate, DeleteChatUpdate, LockChatUpdate, MarkChatAsReadUpdate,
        MuteUpdate, PinUpdate,
    };

    fn pin_ev(pinned: Option<bool>) -> Event {
        let mut action = wa::sync_action_value::PinAction::default();
        action.pinned = pinned;
        Event::PinUpdate(
            PinUpdate::builder()
                .jid(Jid::pn("5511999999999"))
                .timestamp(ts())
                .maybe_action_timestamp(None)
                .action(Box::new(action))
                .from_full_sync(false)
                .build(),
        )
    }

    #[test]
    fn pin_update_maps_and_absent_flag_maps_to_none() {
        assert_eq!(
            event_to_domain(&pin_ev(Some(true))),
            Some(DomainEvent::PinChanged {
                jid: "5511999999999@s.whatsapp.net".into(),
                pinned: true,
                ts: TS_MILLIS / 1000,
            })
        );
        assert_eq!(
            event_to_domain(&pin_ev(Some(false))),
            Some(DomainEvent::PinChanged {
                jid: "5511999999999@s.whatsapp.net".into(),
                pinned: false,
                ts: TS_MILLIS / 1000,
            })
        );
        assert_eq!(event_to_domain(&pin_ev(None)), None);
    }

    fn mute_ev(muted: Option<bool>, end_ms: Option<i64>) -> Event {
        let mut action = wa::sync_action_value::MuteAction::default();
        action.muted = muted;
        action.mute_end_timestamp = end_ms;
        Event::MuteUpdate(
            MuteUpdate::builder()
                .jid(Jid::pn("5511999999999"))
                .timestamp(ts())
                .maybe_action_timestamp(None)
                .action(Box::new(action))
                .from_full_sync(false)
                .build(),
        )
    }

    #[test]
    fn mute_update_maps_expiry_and_indefinite() {
        assert_eq!(
            event_to_domain(&mute_ev(Some(true), Some(1_800_000_000_000))),
            Some(DomainEvent::MuteChanged {
                jid: "5511999999999@s.whatsapp.net".into(),
                muted: true,
                until_secs: 1_800_000_000,
            })
        );
        // Indefinite (`-1`, like `mute_chat`) and missing expiries never
        // expire: far-future sentinel, matching the store writer.
        for end in [None, Some(-1), Some(0)] {
            assert_eq!(
                event_to_domain(&mute_ev(Some(true), end)),
                Some(DomainEvent::MuteChanged {
                    jid: "5511999999999@s.whatsapp.net".into(),
                    muted: true,
                    until_secs: i64::MAX,
                })
            );
        }
        assert_eq!(
            event_to_domain(&mute_ev(Some(false), Some(0))),
            Some(DomainEvent::MuteChanged {
                jid: "5511999999999@s.whatsapp.net".into(),
                muted: false,
                until_secs: 0,
            })
        );
        assert_eq!(event_to_domain(&mute_ev(None, None)), None);
    }

    fn archive_ev(archived: Option<bool>) -> Event {
        let mut action = wa::sync_action_value::ArchiveChatAction::default();
        action.archived = archived;
        Event::ArchiveUpdate(
            ArchiveUpdate::builder()
                .jid(Jid::pn("5511999999999"))
                .timestamp(ts())
                .maybe_action_timestamp(None)
                .action(Box::new(action))
                .from_full_sync(false)
                .build(),
        )
    }

    #[test]
    fn archive_update_maps_and_absent_flag_maps_to_none() {
        assert_eq!(
            event_to_domain(&archive_ev(Some(true))),
            Some(DomainEvent::ArchiveChanged {
                jid: "5511999999999@s.whatsapp.net".into(),
                archived: true,
            })
        );
        assert_eq!(event_to_domain(&archive_ev(None)), None);
    }

    fn lock_ev(locked: Option<bool>) -> Event {
        let mut action = wa::sync_action_value::LockChatAction::default();
        action.locked = locked;
        Event::LockChatUpdate(
            LockChatUpdate::builder()
                .jid(Jid::pn("5511999999999"))
                .timestamp(ts())
                .maybe_action_timestamp(None)
                .action(Box::new(action))
                .from_full_sync(false)
                .build(),
        )
    }

    #[test]
    fn lock_update_maps_and_absent_flag_maps_to_none() {
        assert_eq!(
            event_to_domain(&lock_ev(Some(true))),
            Some(DomainEvent::LockChanged {
                jid: "5511999999999@s.whatsapp.net".into(),
                locked: true,
            })
        );
        assert_eq!(event_to_domain(&lock_ev(None)), None);
    }

    fn mark_read_ev(read: Option<bool>) -> Event {
        let mut action = wa::sync_action_value::MarkChatAsReadAction::default();
        action.read = read;
        Event::MarkChatAsReadUpdate(
            MarkChatAsReadUpdate::builder()
                .jid(Jid::pn("5511999999999"))
                .timestamp(ts())
                .maybe_action_timestamp(None)
                .action(Box::new(action))
                .from_full_sync(false)
                .build(),
        )
    }

    #[test]
    fn mark_chat_as_read_update_maps_both_directions() {
        assert_eq!(
            event_to_domain(&mark_read_ev(Some(true))),
            Some(DomainEvent::ChatReadChanged {
                jid: "5511999999999@s.whatsapp.net".into(),
                read: true,
            })
        );
        assert_eq!(
            event_to_domain(&mark_read_ev(Some(false))),
            Some(DomainEvent::ChatReadChanged {
                jid: "5511999999999@s.whatsapp.net".into(),
                read: false,
            })
        );
        assert_eq!(event_to_domain(&mark_read_ev(None)), None);
    }

    // Task 19: message ops — edits, revokes, reactions, quotes, stars.
    fn edit_msg(target_id: &str, new_body: &str) -> wa::Message {
        let mut key = wa::MessageKey::default();
        key.remote_jid = Some("c@s.whatsapp.net".to_string());
        key.from_me = Some(false);
        key.id = Some(target_id.to_string());
        let mut edited = wa::Message::default();
        edited.conversation = Some(new_body.to_string());
        let mut pm = wa::message::ProtocolMessage::default();
        pm.key = MessageField::some(key);
        pm.r#type = Some(wa::message::protocol_message::Type::MessageEdit);
        pm.edited_message = MessageField::some(edited);
        let mut payload = wa::Message::default();
        payload.protocol_message = MessageField::some(pm);
        payload
    }

    #[test]
    fn edit_protocol_message_maps_to_edit_outcome() {
        let m = inbound(
            edit_msg("T1", "v2"),
            "c@s.whatsapp.net",
            "a@s.whatsapp.net",
            "E9",
        );
        match inbound_outcome(&m) {
            IntakeOutcome::Edit {
                chat,
                target_id,
                body,
                kind,
                ts,
            } => {
                assert_eq!(chat, "c@s.whatsapp.net");
                assert_eq!(target_id, "T1");
                assert_eq!(body, "v2");
                assert_eq!(kind, "text");
                assert_eq!(ts, TS_MILLIS / 1000);
            }
            other => panic!("expected Edit, got {other:?}"),
        }
    }

    #[test]
    fn revoke_with_key_maps_to_revoke_outcome() {
        let mut key = wa::MessageKey::default();
        key.remote_jid = Some("c@s.whatsapp.net".to_string());
        key.from_me = Some(true);
        key.id = Some("T1".to_string());
        let mut pm = wa::message::ProtocolMessage::default();
        pm.key = MessageField::some(key);
        pm.r#type = Some(wa::message::protocol_message::Type::Revoke);
        let mut payload = wa::Message::default();
        payload.protocol_message = MessageField::some(pm);
        let m = inbound(
            payload,
            "c@s.whatsapp.net",
            "a@s.whatsapp.net",
            "R9",
        );
        match inbound_outcome(&m) {
            IntakeOutcome::Revoke { chat, target_id } => {
                assert_eq!(chat, "c@s.whatsapp.net");
                assert_eq!(target_id, "T1");
            }
            other => panic!("expected Revoke, got {other:?}"),
        }
    }

    #[test]
    fn reaction_with_key_maps_to_react_outcome() {
        let mut key = wa::MessageKey::default();
        key.id = Some("T1".to_string());
        let mut re = ReactionMessage::default();
        re.key = MessageField::some(key);
        re.text = Some("❤️".to_string());
        let mut msg = wa::Message::default();
        msg.reaction_message = MessageField::some(re);
        let m = inbound(msg, "c@s.whatsapp.net", "a@s.whatsapp.net", "R1");
        match inbound_outcome(&m) {
            IntakeOutcome::React {
                chat,
                target_id,
                sender,
                emoji,
                ..
            } => {
                assert_eq!(chat, "c@s.whatsapp.net");
                assert_eq!(target_id, "T1");
                assert_eq!(sender, "a@s.whatsapp.net");
                assert_eq!(emoji, "❤️");
            }
            other => panic!("expected React, got {other:?}"),
        }
    }

    #[test]
    fn quote_stanza_id_extracts_from_extended_text() {
        let mut ctx = wa::ContextInfo::default();
        ctx.stanza_id = Some("Q7".to_string());
        ctx.participant = Some("a@s.whatsapp.net".to_string());
        let mut ext = ExtendedTextMessage::default();
        ext.text = Some("replying".to_string());
        ext.context_info = MessageField::some(ctx);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        let quote = quote_of(&msg).expect("reply carries its stanza id");
        assert_eq!(quote.id, "Q7");
        assert_eq!(quote.sender.as_deref(), Some("a@s.whatsapp.net"));
        // Plain text carries no quote.
        assert_eq!(quote_of(&text_msg("plain")), None);
    }

    use whatsapp_rust::types::events::{DeleteMessageForMeUpdate, StarUpdate};

    fn star_ev(starred: Option<bool>) -> Event {
        let mut action = wa::sync_action_value::StarAction::default();
        action.starred = starred;
        Event::StarUpdate(
            StarUpdate::builder()
                .chat_jid("c@s.whatsapp.net".parse().unwrap())
                .maybe_participant_jid(None)
                .message_id("T1".to_string())
                .from_me(false)
                .timestamp(ts())
                .maybe_action_timestamp(None)
                .action(Box::new(action))
                .from_full_sync(false)
                .build(),
        )
    }

    #[test]
    fn star_update_maps_to_message_starred() {
        assert_eq!(
            event_to_domain(&star_ev(Some(true))),
            Some(DomainEvent::MessageStarred {
                chat: "c@s.whatsapp.net".into(),
                msg_id: "T1".into(),
                starred: true,
            })
        );
        assert_eq!(
            event_to_domain(&star_ev(Some(false))),
            Some(DomainEvent::MessageStarred {
                chat: "c@s.whatsapp.net".into(),
                msg_id: "T1".into(),
                starred: false,
            })
        );
        assert_eq!(event_to_domain(&star_ev(None)), None);
    }

    #[test]
    fn delete_for_me_update_maps_to_message_deleted() {
        let ev = Event::DeleteMessageForMeUpdate(
            DeleteMessageForMeUpdate::builder()
                .chat_jid("c@s.whatsapp.net".parse().unwrap())
                .maybe_participant_jid(None)
                .message_id("T1".to_string())
                .from_me(false)
                .timestamp(ts())
                .maybe_action_timestamp(None)
                .action(Box::new(
                    wa::sync_action_value::DeleteMessageForMeAction::default(),
                ))
                .from_full_sync(false)
                .build(),
        );
        assert_eq!(
            event_to_domain(&ev),
            Some(DomainEvent::MessageDeleted {
                chat: "c@s.whatsapp.net".into(),
                msg_id: "T1".into(),
            })
        );
    }

    #[test]
    fn delete_and_clear_updates_map_to_row_events() {
        let del = DeleteChatUpdate::builder()
            .jid(Jid::pn("5511999999999"))
            .delete_media(false)
            .timestamp(ts())
            .maybe_action_timestamp(None)
            .action(Box::new(wa::sync_action_value::DeleteChatAction::default()))
            .from_full_sync(false)
            .build();
        assert_eq!(
            event_to_domain(&Event::DeleteChatUpdate(del)),
            Some(DomainEvent::ChatDeleted {
                jid: "5511999999999@s.whatsapp.net".into()
            })
        );
        let clear = ClearChatUpdate::builder()
            .jid(Jid::pn("5511999999999"))
            .delete_starred(false)
            .delete_media(false)
            .timestamp(ts())
            .maybe_action_timestamp(None)
            .action(Box::new(wa::sync_action_value::ClearChatAction::default()))
            .from_full_sync(false)
            .build();
        assert_eq!(
            event_to_domain(&Event::ClearChatUpdate(clear)),
            Some(DomainEvent::ChatCleared {
                jid: "5511999999999@s.whatsapp.net".into()
            })
        );
    }
}
