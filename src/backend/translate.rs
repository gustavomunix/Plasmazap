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

use super::{DomainEvent, ReceiptMark, ReceivedMessage, TypingKind, TypingState};
use crate::backend::structured as rich;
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
        /// Wire duration in seconds (audio/video), when advertised.
        seconds: Option<u32>,
        /// Voice-note waveform bytes, when advertised (W2/T12).
        waveform: Option<Vec<u8>>,
        /// Voice note (`audio.ptt`), distinct from an audio file (W2/T12).
        ptt: bool,
        /// GIF playback (`video.gifPlayback`) (W2/T12).
        animated: bool,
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
        /// Option labels in creation order (stored as JSON in `content_blob`).
        options: Vec<String>,
        /// Creation `messageSecret` (T25), when the wire carried one.
        message_secret: Option<Vec<u8>>,
    },
    Event {
        name: String,
        description: Option<String>,
        /// Epoch milliseconds, as the wire sends them.
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        location_name: Option<String>,
        join_link: Option<String>,
        /// Creation `messageSecret` (T25), when the wire carried one.
        message_secret: Option<Vec<u8>>,
    },
    Location {
        lat: f64,
        lng: f64,
        name: Option<String>,
        address: Option<String>,
    },
    /// Shared contact card(s): first card's display name plus every raw
    /// vCard (T27); `count` is the total bundled contacts (1 for
    /// `contact_message`).
    Contact {
        display_name: String,
        vcard: Option<String>,
        vcards: Vec<String>,
        count: usize,
    },
    /// Sealed poll ballot: references the creation message, never renders a
    /// bubble — the store folds it into `poll_votes` on intake, opening
    /// the sealed payload with the creation secret when one is stored
    /// (T25). `None` payload/iv = unsealed shape, stays sealed `""`.
    PollVote {
        poll_id: String,
        enc_payload: Option<Vec<u8>>,
        enc_iv: Option<Vec<u8>>,
    },
    /// Sealed event RSVP: same folding/opening into `event_responses`.
    EventResponse {
        event_id: String,
        enc_payload: Option<Vec<u8>>,
        enc_iv: Option<Vec<u8>>,
    },
    /// View-once wrapper: `kind` is the inner timeline kind ("image",
    /// "video", "audio", "text"); the row sets `view_once` and the bubble
    /// renders the open-once placeholder.
    ViewOnce {
        kind: String,
        body: String,
        media_id: Option<String>,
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
    /// Business order card (Task 34): translated in
    /// `crate::backend::business::translate_order`, never here.
    Order {
        card: crate::backend::business::OrderCard,
    },
    /// Display-only business/special projection (W2/T14): header/footer
    /// text and button *labels* only — never ids, urls or tokens, and no
    /// actionable commands ride the blob (buttons render disabled).
    Display {
        kind: String,
        body: String,
        header: Option<String>,
        footer: Option<String>,
        buttons: Vec<String>,
        media_id: Option<String>,
    },
    /// Live-location pin (W2/T14): its own kind; a newer update for the
    /// same message id replaces the pin in place at intake.
    LiveLocation {
        lat: f64,
        lng: f64,
        name: Option<String>,
        address: Option<String>,
        seq: Option<i64>,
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

/// One unwrap step (W2/T11): the next inner message plus whether this
/// layer is a view-once wrapper. Mirrors the WN `normalized_message`
/// carrier list (spike T02: the crate's `MessageExt::get_base_message`
/// descends the same wrappers, so intake only maps — no ported
/// materialize). `edited_message` is deliberately not descended here:
/// protocol-message edits keep their in-place application semantics.
fn unwrap_step(msg: &wa::Message) -> Option<(&wa::Message, bool)> {
    if let Some(w) = msg
        .device_sent_message
        .as_option()
        .and_then(|w| w.message.as_option())
    {
        return Some((w, false));
    }
    if let Some(w) = msg
        .ephemeral_message
        .as_option()
        .and_then(|w| w.message.as_option())
    {
        return Some((w, false));
    }
    for wrapper in [
        &msg.view_once_message,
        &msg.view_once_message_v2,
        &msg.view_once_message_v2_extension,
    ] {
        if let Some(w) = wrapper.as_option().and_then(|w| w.message.as_option()) {
            return Some((w, true));
        }
    }
    for wrapper in [
        &msg.document_with_caption_message,
        &msg.group_mentioned_message,
        &msg.associated_child_message,
        &msg.poll_creation_message_v4,
    ] {
        if let Some(w) = wrapper.as_option().and_then(|w| w.message.as_option()) {
            return Some((w, false));
        }
    }
    None
}

/// Descend every wrapper layer (bounded at 32, like WN) and report whether
/// any layer was a view-once carrier.
fn unwrap_with_flags(mut base: &wa::Message) -> (&wa::Message, bool) {
    let mut view_once = false;
    for _ in 0..32 {
        match unwrap_step(base) {
            Some((inner, is_view_once)) => {
                view_once |= is_view_once;
                base = inner;
            }
            None => break,
        }
    }
    (base, view_once)
}

/// The unwrapped base message (W2/T11): ephemeral/view-once/document-with-
/// caption/group-mentioned/associated-child/device-sent carriers removed.
pub fn unwrap_message(msg: &wa::Message) -> &wa::Message {
    unwrap_with_flags(msg).0
}

/// Disappearing-timer duration advertised on `msg` (W2/T11): the first
/// `ContextInfo.expiration` found walking the wrapper chain outward-in
/// (spike T02: the timer lives in the context info, not on the ephemeral
/// wrapper). `None` when no layer advertises one.
pub fn ephemeral_secs_of(msg: &wa::Message) -> Option<i64> {
    let mut layer = msg;
    for _ in 0..32 {
        if let Some(secs) = context_expiration_of(layer) {
            return Some(secs);
        }
        match unwrap_step(layer) {
            Some((inner, _)) => layer = inner,
            None => return None,
        }
    }
    None
}

/// `ContextInfo.expiration` of one layer's payload, when it carries one.
fn context_expiration_of(msg: &wa::Message) -> Option<i64> {
    let ctx = msg
        .extended_text_message
        .as_option()
        .and_then(|m| m.context_info.as_option())
        .or_else(|| {
            msg.image_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            msg.video_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            msg.audio_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            msg.document_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            msg.sticker_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })?;
    ctx.expiration.map(i64::from)
}

/// Re-mark an inner classification as view-once (W2/T11): text/media keep
/// their kind/body/media id under the open-once placeholder; richer
/// kinds (poll/event/…) keep their own rendering.
fn as_view_once(content: MessageContent) -> MessageContent {
    match content {
        MessageContent::Text { body } => MessageContent::ViewOnce {
            kind: "text".to_string(),
            body,
            media_id: None,
        },
        MessageContent::Media {
            media_id,
            kind,
            caption,
            ..
        } => MessageContent::ViewOnce {
            kind,
            body: caption.unwrap_or_default(),
            media_id,
        },
        other => other,
    }
}

/// Classify a decrypted `wa::Message` (field reads only, never copied code).
/// Wrappers unwrap first (W2/T11); a view-once carrier re-marks the inner
/// classification as open-once.
pub fn wa_to_content(msg: &wa::Message) -> MessageContent {
    let (base, view_once) = unwrap_with_flags(msg);
    let content = wa_to_content_base(base, message_secret_of(msg));
    if view_once {
        as_view_once(content)
    } else {
        content
    }
}

/// Creation `messageSecret` (T25): the first `message_context_info`
/// secret walking the wrapper chain outward-in (the crate stamps it on
/// the top-level creation message), falling back to a payload's own
/// `context_info` when the caller passes one.
fn message_secret_of(msg: &wa::Message) -> Option<Vec<u8>> {
    let mut layer = msg;
    for _ in 0..32 {
        if let Some(secret) = layer
            .message_context_info
            .as_option()
            .and_then(|c| c.message_secret.clone())
            .filter(|s| !s.is_empty())
        {
            return Some(secret);
        }
        match unwrap_step(layer) {
            Some((inner, _)) => layer = inner,
            None => return None,
        }
    }
    None
}

fn creation_secret_of(
    _msg: &wa::Message,
    _payload_ctx: Option<&wa::ContextInfo>,
    passed: Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    // The payload `ContextInfo` carries no secret on this crate
    // version; only the top-level `MessageContextInfo` does (already
    // collected by `message_secret_of`).
    passed.filter(|s| !s.is_empty())
}

/// Classification of an already-unwrapped payload.
fn wa_to_content_base(msg: &wa::Message, creation_secret: Option<Vec<u8>>) -> MessageContent {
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
        if ext.view_once.unwrap_or(false) {
            return MessageContent::ViewOnce {
                kind: "text".to_string(),
                body,
                media_id: None,
            };
        }
        return MessageContent::Text { body };
    }
    // Media kinds share the same shape (content-addressed by `file_sha256`);
    // only image/video carry a plain-string caption in v1. A set `viewOnce`
    // flag reroutes into the open-once placeholder instead of the media
    // bubble (the `viewOnceMessage` wrapper itself is an opaque
    // `FutureProofMessage` on this crate version, so only the flag survives).
    if let Some(img) = msg.image_message.as_option() {
        let media_id = media_id_of(&img.file_sha256);
        if img.view_once.unwrap_or(false) {
            return MessageContent::ViewOnce {
                kind: "image".to_string(),
                body: img.caption.clone().unwrap_or_default(),
                media_id,
            };
        }
        return MessageContent::Media {
            media_id,
            kind: "image".to_string(),
            caption: img.caption.clone(),
            seconds: None,
            waveform: None,
            ptt: false,
            animated: false,
        };
    }
    // W2/T12 (D8): a received PTV is its own kind — receiving/playing it
    // lands now; recording/sending PTV is a later wave.
    if let Some(ptv) = msg.ptv_message.as_option() {
        let media_id = media_id_of(&ptv.file_sha256);
        if ptv.view_once.unwrap_or(false) {
            return MessageContent::ViewOnce {
                kind: "ptv".to_string(),
                body: ptv.caption.clone().unwrap_or_default(),
                media_id,
            };
        }
        return MessageContent::Media {
            media_id,
            kind: "ptv".to_string(),
            caption: ptv.caption.clone(),
            seconds: ptv.seconds,
            waveform: None,
            ptt: false,
            animated: ptv.gif_playback.unwrap_or(false),
        };
    }
    if let Some(vid) = msg.video_message.as_option() {
        let media_id = media_id_of(&vid.file_sha256);
        if vid.view_once.unwrap_or(false) {
            return MessageContent::ViewOnce {
                kind: "video".to_string(),
                body: vid.caption.clone().unwrap_or_default(),
                media_id,
            };
        }
        return MessageContent::Media {
            media_id,
            kind: "video".to_string(),
            caption: vid.caption.clone(),
            seconds: vid.seconds,
            waveform: None,
            ptt: false,
            animated: vid.gif_playback.unwrap_or(false),
        };
    }
    if let Some(doc) = msg.document_message.as_option() {
        return MessageContent::Media {
            media_id: media_id_of(&doc.file_sha256),
            kind: "document".to_string(),
            caption: doc.title.clone(),
            seconds: None,
            waveform: None,
            ptt: false,
            animated: false,
        };
    }
    if let Some(aud) = msg.audio_message.as_option() {
        let media_id = media_id_of(&aud.file_sha256);
        let ptt = aud.ptt.unwrap_or(false);
        if aud.view_once.unwrap_or(false) {
            return MessageContent::ViewOnce {
                kind: if ptt { "ptt" } else { "audio" }.to_string(),
                body: String::new(),
                media_id,
            };
        }
        return MessageContent::Media {
            media_id,
            kind: if ptt { "ptt" } else { "audio" }.to_string(),
            caption: None,
            seconds: aud.seconds,
            waveform: aud.waveform.clone(),
            ptt,
            animated: false,
        };
    }
    if let Some(st) = msg.sticker_message.as_option() {
        return MessageContent::Media {
            media_id: media_id_of(&st.file_sha256),
            kind: "sticker".to_string(),
            caption: None,
            seconds: None,
            waveform: None,
            ptt: false,
            animated: false,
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
            let options = p
                .options
                .iter()
                .filter_map(|o| o.option_name.clone())
                .collect();
            return MessageContent::Poll {
                question: p.name.clone().unwrap_or_default(),
                options,
                message_secret: creation_secret_of(
                    msg,
                    p.context_info.as_option(),
                    creation_secret.clone(),
                ),
            };
        }
    }
    // Sealed poll ballot (T25): keep the sealed payload so the store
    // fold can open it with the creation secret.
    if let Some(upd) = msg.poll_update_message.as_option() {
        let poll_id = upd
            .poll_creation_message_key
            .as_option()
            .and_then(|k| k.id.clone())
            .unwrap_or_default();
        let vote = upd.vote.as_option();
        return MessageContent::PollVote {
            poll_id,
            enc_payload: vote.and_then(|v| v.enc_payload.clone()),
            enc_iv: vote.and_then(|v| v.enc_iv.clone()),
        };
    }
    // Sealed event RSVP: same sealed-payload situation as poll votes.
    if let Some(enc) = msg.enc_event_response_message.as_option() {
        let event_id = enc
            .event_creation_message_key
            .as_option()
            .and_then(|k| k.id.clone())
            .unwrap_or_default();
        return MessageContent::EventResponse {
            event_id,
            enc_payload: enc.enc_payload.clone(),
            enc_iv: enc.enc_iv.clone(),
        };
    }
    if let Some(ev) = msg.event_message.as_option() {
        return MessageContent::Event {
            name: ev.name.clone().unwrap_or_default(),
            description: ev.description.clone(),
            start_ms: ev.start_time,
            end_ms: ev.end_time,
            location_name: ev.location.as_option().and_then(|l| l.name.clone()),
            join_link: ev.join_link.clone(),
            message_secret: creation_secret_of(
                msg,
                ev.context_info.as_option(),
                creation_secret.clone(),
            ),
        };
    }
    if let Some(loc) = msg.location_message.as_option() {
        return MessageContent::Location {
            lat: loc.degrees_latitude.unwrap_or(0.0),
            lng: loc.degrees_longitude.unwrap_or(0.0),
            name: loc.name.clone(),
            address: loc.address.clone(),
        };
    }
    // W2/T14: live locations are their own kind (pin updates replace in
    // place at intake), no longer collapsed into static location rows.
    if let Some(live) = msg.live_location_message.as_option() {
        return MessageContent::LiveLocation {
            lat: live.degrees_latitude.unwrap_or(0.0),
            lng: live.degrees_longitude.unwrap_or(0.0),
            name: live.caption.clone(),
            address: None,
            seq: live.sequence_number,
        };
    }
    if let Some(card) = msg.contact_message.as_option() {
        return MessageContent::Contact {
            display_name: card.display_name.clone().unwrap_or_default(),
            vcard: card.vcard.clone(),
            vcards: card.vcard.clone().into_iter().collect(),
            count: 1,
        };
    }
    if let Some(arr) = msg.contacts_array_message.as_option()
        && let Some(first) = arr.contacts.first()
    {
        // T27: keep every bundled card, not only the first.
        let vcards: Vec<String> = arr
            .contacts
            .iter()
            .filter_map(|c| c.vcard.clone())
            .collect();
        return MessageContent::Contact {
            display_name: first.display_name.clone().unwrap_or_default(),
            vcard: first.vcard.clone(),
            vcards,
            count: arr.contacts.len(),
        };
    }
    // Task 34: order cards translate in the business backend, not here.
    if let Some(card) = crate::backend::business::translate_order(msg) {
        return MessageContent::Order { card };
    }
    // W2/T14: business/special display-only projections (never Unsupported).
    if let Some(content) = display_projection(msg) {
        return content;
    }
    MessageContent::Unsupported
}

/// Display-projection bounds (W2/T14, WN `business.rs`): text and button
/// labels are capped so a hostile payload cannot bloat the row.
const DISPLAY_TEXT_LIMIT: usize = 16 * 1024;
const DISPLAY_BUTTON_LIMIT: usize = 20;
const DISPLAY_LABEL_LIMIT: usize = 512;

fn bounded_display_text(value: Option<&str>) -> String {
    let value = value.unwrap_or_default();
    if value.len() <= DISPLAY_TEXT_LIMIT {
        return value.to_string();
    }
    let mut end = DISPLAY_TEXT_LIMIT;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

fn bounded_label(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    if value.is_empty() {
        return None;
    }
    let mut out = value.to_string();
    if out.len() > DISPLAY_LABEL_LIMIT {
        out.truncate(DISPLAY_LABEL_LIMIT);
        while !out.is_char_boundary(out.len()) {
            out.pop();
        }
        out.push('…');
    }
    Some(out)
}

fn display_content(
    kind: &str,
    body: String,
    header: Option<String>,
    footer: Option<String>,
    buttons: Vec<String>,
    media_id: Option<String>,
) -> MessageContent {
    MessageContent::Display {
        kind: kind.to_string(),
        body,
        header,
        footer,
        buttons,
        media_id,
    }
}

/// Encode a display projection for `content_blob`: header/footer text and
/// button labels only (W2/T14) — no ids, urls or tokens ever land here.
pub fn display_blob(header: Option<&str>, footer: Option<&str>, buttons: &[String]) -> Vec<u8> {
    serde_json::json!({
        "header": header,
        "footer": footer,
        "buttons": buttons,
    })
    .to_string()
    .into_bytes()
}

fn push_label(buttons: &mut Vec<String>, label: Option<String>) {
    if buttons.len() >= DISPLAY_BUTTON_LIMIT {
        return;
    }
    if let Some(label) = label {
        buttons.push(label);
    }
}

/// The interactive payload of a template, when it wraps one (W2/T14).
fn template_interactive(
    template: &wa::message::TemplateMessage,
) -> Option<&wa::message::InteractiveMessage> {
    match template.format.as_ref() {
        Some(wa::message::template_message::Format::InteractiveMessageTemplate(inner)) => {
            Some(inner.as_ref())
        }
        _ => None,
    }
}

fn hydrated_template(
    template: &wa::message::TemplateMessage,
) -> Option<&wa::message::template_message::HydratedFourRowTemplate> {
    template
        .hydrated_template
        .as_option()
        .or_else(|| match template.format.as_ref() {
            Some(wa::message::template_message::Format::HydratedFourRowTemplate(t)) => {
                Some(t.as_ref())
            }
            _ => None,
        })
}

fn interactive_projection(
    interactive: &wa::message::InteractiveMessage,
    kind: &str,
) -> MessageContent {
    use wa::message::interactive_message::InteractiveMessage as InteractiveKind;
    let header = interactive.header.as_option().map(|h| {
        [
            bounded_display_text(h.title.as_deref()),
            bounded_display_text(h.subtitle.as_deref()),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
    });
    let header = header.filter(|s| !s.is_empty());
    let mut body =
        bounded_display_text(interactive.body.as_option().and_then(|b| b.text.as_deref()));
    let footer = interactive
        .footer
        .as_option()
        .map(|f| bounded_display_text(f.text.as_deref()))
        .filter(|s| !s.is_empty());
    let mut buttons: Vec<String> = Vec::new();
    let mut out_kind = kind.to_string();
    match interactive.interactive_message.as_ref() {
        Some(InteractiveKind::NativeFlowMessage(flow)) => {
            out_kind = "nativeflow".to_string();
            for item in flow.buttons.iter().take(DISPLAY_BUTTON_LIMIT + 1) {
                // Read only the explicit label from bounded JSON; never
                // expose ids/urls/tokens or unknown params as a fallback.
                let label = item
                    .button_params_json
                    .as_deref()
                    .filter(|s| s.len() <= DISPLAY_TEXT_LIMIT)
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                    .and_then(|v| {
                        v.get("display_text")
                            .and_then(|t| t.as_str())
                            .map(str::to_string)
                    });
                push_label(&mut buttons, bounded_label(label.as_deref()));
            }
        }
        Some(InteractiveKind::CarouselMessage(carousel)) => {
            out_kind = "carousel".to_string();
            for card in carousel.cards.iter().take(10) {
                for value in [
                    card.header.as_option().and_then(|h| h.title.as_deref()),
                    card.body.as_option().and_then(|b| b.text.as_deref()),
                    card.footer.as_option().and_then(|f| f.text.as_deref()),
                ]
                .into_iter()
                .flatten()
                {
                    if body.len() >= DISPLAY_TEXT_LIMIT {
                        break;
                    }
                    if !body.is_empty() {
                        body.push('\n');
                    }
                    body.push_str(&bounded_display_text(Some(
                        &value[..value
                            .len()
                            .min(DISPLAY_TEXT_LIMIT.saturating_sub(body.len()))],
                    )));
                }
                if body.len() >= DISPLAY_TEXT_LIMIT {
                    break;
                }
            }
        }
        Some(_) => {}
        None => {}
    }
    display_content(&out_kind, body, header, footer, buttons, None)
}

/// Display-only projection for business/special kinds (W2/T14, mirror of
/// WN `business_content`): template/buttons/list/interactive/nativeflow/
/// carousel, received product, album, sticker pack, group invite and
/// payment. Buttons carry labels only and render disabled downstream;
/// payment is purely informative — no transfer command is ever built.
fn display_projection(msg: &wa::Message) -> Option<MessageContent> {
    // Interactive (direct, or wrapped in a template).
    if let Some(interactive) = msg.interactive_message.as_option() {
        return Some(interactive_projection(interactive, "interactive"));
    }
    if let Some(template) = msg.template_message.as_option() {
        if let Some(interactive) = template_interactive(template) {
            return Some(interactive_projection(interactive, "template"));
        }
        if let Some(t) = hydrated_template(template) {
            use wa::hydrated_template_button::HydratedButton;
            let header = match t.title.as_ref() {
                Some(wa::message::template_message::hydrated_four_row_template::Title::HydratedTitleText(
                    title,
                )) => {
                    let title = bounded_display_text(Some(title));
                    if title.is_empty() { None } else { Some(title) }
                }
                _ => None,
            };
            let mut buttons = Vec::new();
            for item in t.hydrated_buttons.iter().take(DISPLAY_BUTTON_LIMIT + 1) {
                let label = match item.hydrated_button.as_ref() {
                    Some(HydratedButton::QuickReplyButton(b)) => b.display_text.as_deref(),
                    Some(HydratedButton::UrlButton(b)) => b.display_text.as_deref(),
                    Some(HydratedButton::CallButton(b)) => b.display_text.as_deref(),
                    _ => None,
                };
                push_label(&mut buttons, bounded_label(label));
            }
            let footer = {
                let f = bounded_display_text(t.hydrated_footer_text.as_deref());
                if f.is_empty() { None } else { Some(f) }
            };
            return Some(display_content(
                "template",
                bounded_display_text(t.hydrated_content_text.as_deref()),
                header,
                footer,
                buttons,
                None,
            ));
        }
        return Some(display_content(
            "template",
            String::new(),
            None,
            None,
            Vec::new(),
            None,
        ));
    }
    if msg.highly_structured_message.is_set() {
        return Some(display_content(
            "template",
            String::new(),
            None,
            None,
            Vec::new(),
            None,
        ));
    }
    if let Some(buttons) = msg.buttons_message.as_option() {
        let header = match buttons.header.as_ref() {
            Some(wa::message::buttons_message::Header::Text(title)) => {
                let title = bounded_display_text(Some(title));
                if title.is_empty() { None } else { Some(title) }
            }
            _ => None,
        };
        let mut labels = Vec::new();
        for item in buttons.buttons.iter().take(DISPLAY_BUTTON_LIMIT + 1) {
            let label = item
                .button_text
                .as_option()
                .and_then(|t| t.display_text.as_deref());
            push_label(&mut labels, bounded_label(label));
        }
        let footer = {
            let f = bounded_display_text(buttons.footer_text.as_deref());
            if f.is_empty() { None } else { Some(f) }
        };
        return Some(display_content(
            "buttons",
            bounded_display_text(buttons.content_text.as_deref()),
            header,
            footer,
            labels,
            None,
        ));
    }
    if let Some(list) = msg.list_message.as_option() {
        let header = {
            let t = bounded_display_text(list.title.as_deref());
            if t.is_empty() { None } else { Some(t) }
        };
        let mut labels = Vec::new();
        for section in list.sections.iter().take(DISPLAY_BUTTON_LIMIT) {
            for row in section.rows.iter().take(DISPLAY_BUTTON_LIMIT + 1) {
                let label = [
                    bounded_display_text(section.title.as_deref()),
                    bounded_display_text(row.title.as_deref()),
                    bounded_display_text(row.description.as_deref()),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
                push_label(&mut labels, bounded_label(Some(&label)));
                if labels.len() >= DISPLAY_BUTTON_LIMIT {
                    break;
                }
            }
            if labels.len() >= DISPLAY_BUTTON_LIMIT {
                break;
            }
        }
        if labels.is_empty() {
            push_label(&mut labels, bounded_label(list.button_text.as_deref()));
        }
        let footer = {
            let f = bounded_display_text(list.footer_text.as_deref());
            if f.is_empty() { None } else { Some(f) }
        };
        return Some(display_content(
            "list",
            bounded_display_text(list.description.as_deref()),
            header,
            footer,
            labels,
            None,
        ));
    }
    if let Some(product) = msg.product_message.as_option() {
        let snap = product.product.as_option();
        let title = snap.and_then(|s| s.title.clone()).unwrap_or_default();
        let body = if !title.is_empty() {
            title
        } else {
            snap.and_then(|s| s.description.clone())
                .unwrap_or_else(|| bounded_display_text(product.body.as_deref()))
        };
        let footer = snap.and_then(|s| {
            let currency = s.currency_code.as_deref()?;
            let amount = s.price_amount1000?;
            Some(format!(
                "{currency} {}.{:03}",
                amount / 1000,
                (amount % 1000).abs()
            ))
        });
        let media_id = snap
            .and_then(|s| s.product_image.as_option())
            .and_then(|img| media_id_of(&img.file_sha256));
        let header = {
            let d = snap.and_then(|s| s.description.clone());
            let d = d.filter(|d| !d.is_empty() && Some(d.clone()) != Some(body.clone()));
            d.map(|d| bounded_display_text(Some(&d)))
        };
        return Some(display_content(
            "product",
            body,
            header,
            footer,
            Vec::new(),
            media_id,
        ));
    }
    if let Some(album) = msg.album_message.as_option() {
        let header = match (album.expected_image_count, album.expected_video_count) {
            (Some(images), Some(videos)) => Some(format!("{images} images, {videos} videos")),
            (Some(images), None) => Some(format!("{images} images")),
            (None, Some(videos)) => Some(format!("{videos} videos")),
            (None, None) => None,
        };
        return Some(display_content(
            "album",
            String::new(),
            header,
            None,
            Vec::new(),
            None,
        ));
    }
    if let Some(pack) = msg.sticker_pack_message.as_option() {
        let media_id = media_id_of(&pack.file_sha256);
        let header = {
            let d = bounded_display_text(pack.pack_description.as_deref());
            if d.is_empty() { None } else { Some(d) }
        };
        return Some(display_content(
            "sticker_pack",
            bounded_display_text(pack.name.as_deref()),
            header,
            None,
            Vec::new(),
            media_id,
        ));
    }
    if let Some(invite) = msg.group_invite_message.as_option() {
        let body = invite
            .group_name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| bounded_display_text(invite.caption.as_deref()));
        return Some(display_content(
            "group_invite",
            body,
            None,
            None,
            Vec::new(),
            None,
        ));
    }
    // Payment family: informative kind only — no transfer command exists.
    if msg.payment_invite_message.is_set()
        || msg.payment_details_message.is_set()
        || msg.request_payment_message.is_set()
        || msg.send_payment_message.is_set()
    {
        let body = msg
            .payment_details_message
            .as_option()
            .and_then(|p| p.payee_name.clone())
            .unwrap_or_default();
        return Some(display_content(
            "payment",
            bounded_display_text(Some(&body)),
            None,
            None,
            Vec::new(),
            None,
        ));
    }
    None
}

/// Wire media metadata carried on the row (W2/T12): duration, voice-note
/// waveform, voice-note flag and GIF flag. Encoded into `content_blob`
/// only when something is set, so plain media rows keep a `None` blob.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaMeta {
    pub seconds: Option<u32>,
    pub waveform: Option<Vec<u8>>,
    pub ptt: bool,
    pub animated: bool,
}

impl MediaMeta {
    fn is_empty(&self) -> bool {
        self.seconds.is_none() && self.waveform.is_none() && !self.ptt && !self.animated
    }
}

/// Defensive cap on stored waveform bytes (wire sends 64-point waves).
const MAX_WAVEFORM_BYTES: usize = 1024;

/// Encode [`MediaMeta`] for a media row's `content_blob`.
pub fn media_meta_blob(meta: &MediaMeta) -> Vec<u8> {
    let waveform: Vec<u64> = meta
        .waveform
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .take(MAX_WAVEFORM_BYTES)
        .map(|b| u64::from(*b))
        .collect();
    serde_json::json!({
        "seconds": meta.seconds,
        "waveform": waveform,
        "ptt": meta.ptt,
        "animated": meta.animated,
    })
    .to_string()
    .into_bytes()
}

/// Decode [`MediaMeta`] from a media row's blob; default when absent/corrupt.
pub fn parse_media_meta(blob: Option<&[u8]>) -> MediaMeta {
    let Some(blob) = blob else {
        return MediaMeta::default();
    };
    let v: serde_json::Value = serde_json::from_slice(blob).unwrap_or(serde_json::Value::Null);
    let waveform = v
        .get("waveform")
        .and_then(|w| w.as_array())
        .filter(|w| !w.is_empty())
        .map(|w| {
            w.iter()
                .take(MAX_WAVEFORM_BYTES)
                .filter_map(|n| u8::try_from(n.as_u64()?).ok())
                .collect::<Vec<u8>>()
        })
        .filter(|w| !w.is_empty());
    MediaMeta {
        seconds: v
            .get("seconds")
            .and_then(|s| s.as_u64())
            .and_then(|s| u32::try_from(s).ok()),
        waveform,
        ptt: v.get("ptt").and_then(|p| p.as_bool()).unwrap_or(false),
        animated: v.get("animated").and_then(|a| a.as_bool()).unwrap_or(false),
    }
}

/// Row kind/body/media/revoked/view-once/blob for one classified payload
/// (shared by the live and history-sync intake paths so both render the
/// same rows).
#[allow(clippy::type_complexity)]
fn content_to_row_parts(
    content: MessageContent,
) -> (String, String, Option<String>, bool, bool, Option<Vec<u8>>) {
    match content {
        MessageContent::Text { body } => ("text".to_string(), body, None, false, false, None),
        MessageContent::Media {
            media_id,
            kind,
            caption,
            seconds,
            waveform,
            ptt,
            animated,
        } => {
            // W2/T12: metadata rides the blob (history intake also lands
            // duration/waveform on the `media` table columns).
            let meta = MediaMeta {
                seconds,
                waveform,
                ptt,
                animated,
            };
            let blob = if meta.is_empty() {
                None
            } else {
                Some(media_meta_blob(&meta))
            };
            (
                kind,
                caption.unwrap_or_default(),
                media_id,
                false,
                false,
                blob,
            )
        }
        MessageContent::Reaction { text, .. } => {
            ("reaction".to_string(), text, None, false, false, None)
        }
        // Task 19: an edit renders like its replacement when a row is
        // needed (placeholder path); live/history intake applies the
        // replacement in place via `edit_replacement` instead.
        MessageContent::Edited { content, .. } => content_to_row_parts(*content),
        MessageContent::Poll {
            question,
            options,
            message_secret,
        } => (
            "poll".to_string(),
            question,
            None,
            false,
            false,
            Some(match &message_secret {
                Some(secret) => rich::poll_blob_with_secret(&options, secret),
                None => rich::poll_blob(&options),
            }),
        ),
        MessageContent::Event {
            name,
            description,
            start_ms,
            end_ms,
            location_name,
            join_link,
            message_secret,
        } => (
            "event".to_string(),
            name,
            None,
            false,
            false,
            Some(rich::event_blob(&rich::EventBlob {
                description,
                start_ms,
                end_ms,
                location_name,
                join_link,
                message_secret: message_secret
                    .map(|bytes| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                ..Default::default()
            })),
        ),
        MessageContent::Location {
            lat,
            lng,
            name,
            address,
        } => (
            "location".to_string(),
            name.clone().or(address.clone()).unwrap_or_default(),
            None,
            false,
            false,
            Some(rich::location_blob(&rich::LocationBlob {
                lat,
                lng,
                name,
                address,
            })),
        ),
        MessageContent::Contact {
            display_name,
            vcard: _,
            vcards,
            count: _,
        } => (
            "contact".to_string(),
            display_name,
            None,
            false,
            false,
            Some(rich::contact_blob_vcards(&vcards)),
        ),
        // Signal rows: the parent id rides `body` so the store can fold the
        // ballot/response into its table on intake (never rendered).
        MessageContent::PollVote {
            poll_id,
            enc_payload,
            enc_iv,
        } => (
            "poll_vote".to_string(),
            poll_id,
            None,
            false,
            false,
            match (enc_payload, enc_iv) {
                (Some(p), Some(iv)) => Some(rich::sealed_poll_blob(&p, &iv)),
                _ => None,
            },
        ),
        MessageContent::EventResponse {
            event_id,
            enc_payload,
            enc_iv,
        } => (
            "event_response".to_string(),
            event_id,
            None,
            false,
            false,
            match (enc_payload, enc_iv) {
                (Some(p), Some(iv)) => Some(rich::sealed_event_blob(&p, &iv)),
                _ => None,
            },
        ),
        MessageContent::ViewOnce {
            kind,
            body,
            media_id,
        } => (kind, body, media_id, false, true, None),
        // Task 19: `target_id` names the row revoked in place; a
        // target-less revoke keeps the "Message deleted" placeholder row
        // (never drops traffic).
        MessageContent::Revoked { .. } => (
            "revoked".to_string(),
            String::new(),
            None,
            true,
            false,
            None,
        ),
        MessageContent::Order { card } => (
            "order".to_string(),
            if !card.title.is_empty() {
                card.title.clone()
            } else {
                card.message.clone()
            },
            None,
            false,
            false,
            Some(crate::backend::business::order_blob(&card)),
        ),
        MessageContent::Display {
            kind,
            body,
            header,
            footer,
            buttons,
            media_id,
        } => (
            kind,
            body,
            media_id,
            false,
            false,
            Some(display_blob(header.as_deref(), footer.as_deref(), &buttons)),
        ),
        MessageContent::LiveLocation {
            lat,
            lng,
            name,
            address,
            ..
        } => (
            "live_location".to_string(),
            name.clone().or(address.clone()).unwrap_or_default(),
            None,
            false,
            false,
            Some(rich::location_blob(&rich::LocationBlob {
                lat,
                lng,
                name,
                address,
            })),
        ),
        MessageContent::Unsupported => (
            "unsupported".to_string(),
            String::new(),
            None,
            false,
            false,
            None,
        ),
    }
}

/// Displayable replacement carried by an edit: text and media-caption edits
/// rewrite the row; edits to reactions/polls/revokes name no replacement.
fn edit_replacement(content: &MessageContent) -> Option<(String, String)> {
    match content {
        MessageContent::Text { body } => Some(("text".to_string(), body.clone())),
        MessageContent::Media { kind, caption, .. } => {
            Some((kind.clone(), caption.clone().unwrap_or_default()))
        }
        _ => None,
    }
}

/// Every `ContextInfo` carried by one (unwrapped) layer's payloads:
/// extended text plus the media kinds that carry captions/quotes.
fn layer_contexts(msg: &wa::Message) -> Vec<&wa::ContextInfo> {
    let mut out = Vec::new();
    for ctx in [
        msg.extended_text_message
            .as_option()
            .and_then(|m| m.context_info.as_option()),
        msg.image_message
            .as_option()
            .and_then(|m| m.context_info.as_option()),
        msg.video_message
            .as_option()
            .and_then(|m| m.context_info.as_option()),
        msg.audio_message
            .as_option()
            .and_then(|m| m.context_info.as_option()),
        msg.document_message
            .as_option()
            .and_then(|m| m.context_info.as_option()),
        msg.sticker_message
            .as_option()
            .and_then(|m| m.context_info.as_option()),
        msg.ptv_message
            .as_option()
            .and_then(|m| m.context_info.as_option()),
    ]
    .into_iter()
    .flatten()
    {
        out.push(ctx);
    }
    out
}

/// Every JID the wire says this message mentions (W2/T13): the union of
/// `ContextInfo.mentionedJid` over the whole wrapper chain (group-mentioned
/// carriers, captions and quotes included), order-preserving, deduped.
pub fn mentioned_jids(msg: &wa::Message) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut layer = msg;
    for _ in 0..32 {
        for ctx in layer_contexts(layer) {
            for jid in &ctx.mentioned_jid {
                if !jid.is_empty() && !out.contains(jid) {
                    out.push(jid.clone());
                }
            }
        }
        match unwrap_step(layer) {
            Some((inner, _)) => layer = inner,
            None => break,
        }
    }
    out
}

/// Whether `msg` mentions the account itself (W2/T13): any wire-mentioned
/// JID whose full form or user part matches an own form (the account's PN
/// and LID addresses both count — callers pass every own form they know).
pub fn is_mention_of(msg: &wa::Message, own_jids: &[String]) -> bool {
    if own_jids.is_empty() {
        return false;
    }
    let own_users: Vec<&str> = own_jids
        .iter()
        .map(|j| j.split('@').next().unwrap_or(j.as_str()))
        .collect();
    mentioned_jids(msg).iter().any(|jid| {
        own_jids.iter().any(|own| own == jid)
            || own_users.contains(&jid.split('@').next().unwrap_or(jid.as_str()))
    })
}

/// Quoted reference for one decrypted payload: `extended_text_message`
/// context info only (text replies; the only quote shape the timeline
/// renders). Media-quote stanzas keep no quoted preview in v1.
pub fn quote_of(msg: &wa::Message) -> Option<QuoteRef> {
    let ctx = unwrap_message(msg)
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
        MessageContent::Edited { target_id, content } => match edit_replacement(&content) {
            Some((kind, body)) => IntakeOutcome::Edit {
                chat,
                target_id,
                body,
                kind,
                ts,
            },
            None => IntakeOutcome::Drop,
        },
        MessageContent::Revoked {
            target_id: Some(target_id),
        } => IntakeOutcome::Revoke { chat, target_id },
        // Target-less revokes keep the current placeholder-row behaviour.
        MessageContent::Revoked { target_id: None } => IntakeOutcome::Insert(inbound_to_row(m)),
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
    let (kind, body, media_id, revoked, view_once, content_blob) =
        content_to_row_parts(wa_to_content(&m.message));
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
        content_blob,
        media_id,
        quoted_id: quote_of(&m.message).map(|q| q.id),
        revoked,
        view_once,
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
    // W2/T11: the chat timer's source of truth on the history path — the
    // last advertised `ContextInfo.expiration` across the conversation's
    // messages (0/off never advertises, so absence keeps any stored timer).
    let mut ephemeral_secs = None;
    for m in &conv.messages {
        if let Some(secs) = m
            .message
            .as_option()
            .and_then(|i| i.message.as_option())
            .and_then(ephemeral_secs_of)
        {
            ephemeral_secs = Some(secs);
        }
    }
    ChatRow {
        jid: conv.id.clone(),
        ephemeral_secs,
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
    let (kind, body, media_id, revoked, view_once, content_blob) = match info.message.as_option() {
        Some(payload) => content_to_row_parts(wa_to_content(payload)),
        None => (
            "unsupported".to_string(),
            String::new(),
            None,
            false,
            false,
            None,
        ),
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
        content_blob,
        media_id,
        quoted_id: info.message.as_option().and_then(quote_of).map(|q| q.id),
        revoked,
        view_once,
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
        MessageContent::Revoked {
            target_id: Some(target_id),
        } => Some(IntakeOutcome::Revoke {
            chat: chat.to_string(),
            target_id,
        }),
        MessageContent::Revoked { target_id: None } => {
            history_message_to_row(chat, msg).map(IntakeOutcome::Insert)
        }
        MessageContent::Reaction { target_id, text } => {
            target_id.map(|target_id| IntakeOutcome::React {
                chat: chat.to_string(),
                target_id,
                sender,
                emoji: text,
                ts,
            })
        }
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
        last_seen: p.last_seen.map(|t| t.as_secs()),
    }
}

/// Wall-clock epoch seconds for composing deadlines built from live events.
fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Composing state for one chat-presence notice at `now` (W2/T10, D10):
/// `Typing` and `RecordingAudio` stay distinct kinds; `Idle` (paused)
/// clears. The display name falls back to the sender's user part — the
/// notice itself carries no push name.
pub fn chat_presence_state_at(c: &ChatPresenceUpdate, now: i64) -> Option<TypingState> {
    let kind = match c.state {
        ChatActivity::Typing => TypingKind::Text,
        ChatActivity::RecordingAudio => TypingKind::Audio,
        ChatActivity::Idle => return None,
        _ => return None,
    };
    Some(TypingState::new(
        c.source.chat.to_string(),
        c.source.sender.to_string(),
        c.source.sender.user.to_string(),
        kind,
        now,
    ))
}

fn chat_presence_to_domain(c: &ChatPresenceUpdate) -> DomainEvent {
    DomainEvent::ChatPresenceChanged {
        chat: c.source.chat.to_string(),
        state: chat_presence_state_at(c, now_secs()),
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
    let parts = group_update_parts(g);
    DomainEvent::GroupChanged {
        jid: g.group_jid.to_string(),
        subject: parts.subject.clone(),
        parts,
    }
}

fn participant_role(
    p: &whatsapp_rust::wacore::stanza::groups::GroupParticipantInfo,
) -> &'static str {
    use whatsapp_rust::wacore::stanza::groups::GroupParticipantType;
    match p.r#type {
        Some(GroupParticipantType::SuperAdmin) => "superadmin",
        Some(GroupParticipantType::Admin) => "admin",
        _ => "member",
    }
}

/// Pure translation of one `GroupUpdate` into its store artifacts (Task 21,
/// P4-1): metadata, membership and timeline parts. No DB, no network.
pub fn group_update_parts(g: &GroupUpdate) -> super::GroupUpdateParts {
    use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction as A;
    let mut parts = super::GroupUpdateParts::default();
    match g.action.as_ref() {
        A::Subject { subject, .. } => parts.subject = Some(subject.clone()),
        A::Description { description, .. } => parts.description = Some(description.clone()),
        A::Locked { .. } => parts.locked = Some(true),
        A::Unlocked => parts.locked = Some(false),
        A::Announce => parts.announce = Some(true),
        A::NotAnnounce => parts.announce = Some(false),
        A::Ephemeral { expiration, .. } => {
            parts.ephemeral_secs = Some(i64::from(*expiration));
        }
        A::MembershipApprovalMode { enabled, .. } => {
            parts.approval = Some(if *enabled {
                "on".to_string()
            } else {
                "off".to_string()
            });
        }
        A::MemberAddMode { mode, .. } => parts.add_mode = Some(mode.clone()),
        A::Add { participants, .. } => {
            parts.upsert_members = participants
                .iter()
                .map(|p| (p.jid.to_string(), participant_role(p).to_string()))
                .collect();
        }
        A::Remove { participants, .. } => {
            parts.remove_members = participants.iter().map(|p| p.jid.to_string()).collect();
        }
        A::Promote { participants, .. } => {
            parts.upsert_members = participants
                .iter()
                .map(|p| (p.jid.to_string(), "admin".to_string()))
                .collect();
        }
        A::Demote { participants, .. } => {
            parts.upsert_members = participants
                .iter()
                .map(|p| (p.jid.to_string(), "member".to_string()))
                .collect();
        }
        _ => {}
    }
    if let Some(row) = group_update_to_system_row(g) {
        parts.system = Some(super::GroupSystemRow {
            id: row.id,
            sender: row.sender,
            ts: row.ts,
            body: row.body,
        });
    }
    parts
}

/// System timeline row for one `GroupUpdate` (Task 21, P4-1): joins, leaves,
/// role changes and subject/description/settings changes render as `system`
/// rows in the timeline; actions with no user-visible text (number changes,
/// lifecycle noise) stay silent (`None`). Pure: no DB, no network.
///
/// The row id keys on the notification id plus the per-notification action
/// index, so a redelivered notification upserts the same row (idempotent).
pub fn group_update_to_system_row(g: &GroupUpdate) -> Option<MessageRow> {
    let body = group_update_text(g)?;
    let stamp = g
        .notification_id
        .clone()
        .unwrap_or_else(|| g.timestamp.as_secs().to_string());
    let ts = g.timestamp.as_secs();
    Some(MessageRow {
        chat: g.group_jid.to_string(),
        id: format!("sys-{stamp}-{}", g.action_index),
        sender: g
            .participant
            .as_ref()
            .map(|p| p.to_string())
            .unwrap_or_default(),
        from_me: false,
        ts,
        server_ts: ts,
        kind: "system".to_string(),
        body,
        status: "delivered".to_string(),
        ..MessageRow::default()
    })
}

/// Actor label for a system row: the server-supplied display name when
/// present, else the actor's user part, else a generic fallback.
fn group_actor_name(g: &GroupUpdate) -> String {
    g.notify
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| g.participant.as_ref().map(|p| p.user.as_str().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Someone".to_string())
}

/// Member label for a system row: the server-supplied display name when
/// present, else the member's user part.
fn group_member_name(p: &whatsapp_rust::wacore::stanza::groups::GroupParticipantInfo) -> String {
    p.display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| p.jid.user.as_str().to_string())
}

fn duration_label(secs: u32) -> String {
    const DAY: u32 = 86_400;
    const HOUR: u32 = 3_600;
    const MINUTE: u32 = 60;
    if secs.is_multiple_of(DAY) {
        let d = secs / DAY;
        format!("{d} day{}", if d == 1 { "" } else { "s" })
    } else if secs.is_multiple_of(HOUR) {
        let h = secs / HOUR;
        format!("{h} hour{}", if h == 1 { "" } else { "s" })
    } else if secs.is_multiple_of(MINUTE) {
        let m = secs / MINUTE;
        format!("{m} minute{}", if m == 1 { "" } else { "s" })
    } else {
        format!("{secs} seconds")
    }
}

/// User-visible text for one group notification action, or `None` when the
/// action carries nothing the timeline should show.
fn group_update_text(g: &GroupUpdate) -> Option<String> {
    use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction as A;
    use whatsapp_rust::wacore::stanza::groups::GroupParticipantInfo;
    let actor = group_actor_name(g);
    let names = |members: &[GroupParticipantInfo]| {
        members
            .iter()
            .map(group_member_name)
            .collect::<Vec<_>>()
            .join(", ")
    };
    // Own arrival/departure renders as join/leave; anything else names the
    // actor explicitly.
    let self_action = |members: &[GroupParticipantInfo]| {
        members.len() == 1
            && g.participant.as_ref().is_some_and(|p| {
                members
                    .first()
                    .is_some_and(|m| m.jid.to_string() == p.to_string())
            })
    };
    Some(match g.action.as_ref() {
        A::Add { participants, .. } => {
            if self_action(participants) {
                format!("{} joined", names(participants))
            } else {
                format!("{} added {}", actor, names(participants))
            }
        }
        A::Remove { participants, .. } => {
            if self_action(participants) {
                format!("{} left", names(participants))
            } else {
                format!("{} removed {}", actor, names(participants))
            }
        }
        A::Promote { participants, .. } => {
            format!("{} promoted {} to admin", actor, names(participants))
        }
        A::Demote { participants, .. } => format!("{} demoted {}", actor, names(participants)),
        A::Subject { subject, .. } => {
            format!("{} changed the subject to \u{201c}{subject}\u{201d}", actor)
        }
        A::Description {
            id: _, description, ..
        } => match description {
            Some(_) => format!("{actor} changed the group description"),
            None => format!("{actor} deleted the group description"),
        },
        A::Locked { .. } => format!("{actor} restricted group info editing to admins"),
        A::Unlocked => format!("{actor} allowed all members to edit group info"),
        A::Announce => format!("{actor} allowed only admins to send messages"),
        A::NotAnnounce => format!("{actor} allowed all members to send messages"),
        A::Ephemeral { expiration, .. } => {
            if *expiration == 0 {
                format!("{actor} turned off disappearing messages")
            } else {
                format!(
                    "{} set disappearing messages to {}",
                    actor,
                    duration_label(*expiration)
                )
            }
        }
        A::MembershipApprovalMode { enabled, .. } => {
            if *enabled {
                format!("{actor} turned on member approval")
            } else {
                format!("{actor} turned off member approval")
            }
        }
        A::MemberAddMode { mode, .. } => {
            format!("{actor} changed who can add members ({mode})")
        }
        A::Invite { .. } => format!("{actor} joined via invite link"),
        A::RevokeInvite => format!("{actor} reset the invite link"),
        _ => return None,
    })
}

/// One inbound message against the account's own JID forms for the
/// mention flag (W2/T13): `is_mention_of` against `own_jids`.
fn received_from_inbound_with_own(m: &InboundMessage, own_jids: &[String]) -> ReceivedMessage {
    let info = &m.info;
    // Task 19: the op rides with the payload so the actor backstop applies
    // the same outcome the durability hook committed (no re-classification).
    let (kind, body, media_id, view_once, content_blob, op) = match inbound_outcome(m) {
        IntakeOutcome::Insert(row) => (
            row.kind,
            row.body,
            row.media_id,
            row.view_once,
            row.content_blob,
            ReceivedOp::Insert,
        ),
        IntakeOutcome::Edit {
            target_id,
            body,
            kind,
            ..
        } => (
            kind,
            body,
            None,
            false,
            None,
            ReceivedOp::Edit { target_id },
        ),
        IntakeOutcome::Revoke { target_id, .. } => (
            "revoked".to_string(),
            String::new(),
            None,
            false,
            None,
            ReceivedOp::Revoke { target_id },
        ),
        IntakeOutcome::React {
            target_id, emoji, ..
        } => (
            "reaction".to_string(),
            emoji.clone(),
            None,
            false,
            None,
            ReceivedOp::React { target_id, emoji },
        ),
        IntakeOutcome::Drop => (
            "unsupported".to_string(),
            String::new(),
            None,
            false,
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
        view_once,
        is_mention: is_mention_of(&m.message, own_jids),
        content_blob,
        op,
    }
}

/// Server logout copy for the retained-account screen (W3/T15): the
/// crate `LogoutMessage` header/subtext joined, or the WN fallback copy
/// when the server sent none. The raw stanza is never surfaced.
fn logout_message_text(message: Option<&whatsapp_rust::types::events::LogoutMessage>) -> String {
    let parts: Vec<&str> = message
        .into_iter()
        .flat_map(|m| [m.header.as_deref(), m.subtext.as_deref()])
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        "This device was unlinked from WhatsApp. Reconnecting cannot restore this link. Your local history is still available.".into()
    } else {
        parts.join(" ")
    }
}

/// Map a crate event to a domain event; `None` for events P1 ignores.
/// Extends the P0 `map_event` (now delegated to this function): pairing and
/// connection lifecycle arms are preserved verbatim.
pub fn event_to_domain(ev: &Event) -> Option<DomainEvent> {
    event_to_domain_with_own(ev, &[])
}

/// As [`event_to_domain`], with the account's own JID forms (PN + LID)
/// for the mention flag on received messages (W2/T13). Callers that know
/// the own addresses (the intake hooks' owner) use this origin; the plain
/// path leaves `is_mention` false rather than guessing.
pub fn event_to_domain_with_own(ev: &Event, own_jids: &[String]) -> Option<DomainEvent> {
    Some(match ev {
        Event::PairingQrCode(qr) => {
            // W3/T17: absolute deadline (issued + ttl) — re-delivery
            // cannot resurrect a fresh relative timeout.
            let (issued_at_ms, expires_at_ms) =
                super::pairing_deadline(qr.timeout.as_secs(), super::wall_now_ms());
            DomainEvent::QrCode {
                code: qr.code.clone(),
                expires_at_ms,
                issued_at_ms,
            }
        }
        Event::PairingCode(pc) => {
            let (issued_at_ms, expires_at_ms) =
                super::pairing_deadline(pc.timeout.as_secs(), super::wall_now_ms());
            DomainEvent::PairCode {
                code: pc.code.clone(),
                expires_at_ms,
                issued_at_ms,
            }
        }
        Event::PairingCodeError(e) => DomainEvent::PairCodeError {
            message: format!("{e:?}"),
        },
        Event::PairingQrCodesExhausted(_) => DomainEvent::QrExhausted,
        Event::PairSuccess(p) => DomainEvent::Paired {
            account_id: String::new(),
            pn: Some(p.id.user.to_string()),
        },
        Event::Connected(_) => DomainEvent::Connected,
        Event::Disconnected(d) => DomainEvent::Disconnected {
            // W3/T17: keep the reason visible (consumer-facing Display).
            reason: format!("{}", d.reason),
        },
        Event::LoggedOut(lo) => DomainEvent::LoggedOut {
            account_id: String::new(),
            // W3/T15: carry the failure kind + server copy (never the raw
            // stanza, which can hold one-time tokens) so the retained
            // account screen can explain itself (D3).
            reason: format!("{:?}", lo.reason),
            message: logout_message_text(lo.logout_message.as_ref()),
        },
        Event::TemporaryBan(ban) => DomainEvent::TemporaryBan {
            message: ban
                .message
                .clone()
                .unwrap_or_else(|| format!("{:?}, {}s", ban.code, ban.expire.as_secs())),
        },
        Event::Messages(batch) => DomainEvent::MessageReceived {
            messages: batch
                .iter()
                .map(|m| received_from_inbound_with_own(m, own_jids))
                .collect(),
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
                seconds: None,
                waveform: None,
                ptt: false,
                animated: false,
            }
        );
    }

    // W2/T12: voice metadata, PTV kind and GIF flag on intake.
    #[test]
    fn ptt_waveform_and_seconds_round_trip() {
        let mut aud = wa::message::AudioMessage::default();
        aud.file_sha256 = Some(vec![0x11]);
        aud.ptt = Some(true);
        aud.seconds = Some(7);
        aud.waveform = Some(vec![9u8; 64]);
        let mut msg = wa::Message::default();
        msg.audio_message = MessageField::some(aud);
        let row = inbound_to_row(&inbound(msg, "c@s.whatsapp.net", "a@s.whatsapp.net", "V1"));
        assert_eq!(row.kind, "ptt");
        let meta = parse_media_meta(row.content_blob.as_deref());
        assert_eq!(meta.seconds, Some(7));
        assert_eq!(meta.waveform.as_deref(), Some(vec![9u8; 64].as_slice()));
        assert!(meta.ptt);
        assert!(!meta.animated);
        // Plain audio files stay a distinct kind from voice notes.
        let mut aud = wa::message::AudioMessage::default();
        aud.ptt = Some(false);
        let mut msg = wa::Message::default();
        msg.audio_message = MessageField::some(aud);
        let row = inbound_to_row(&inbound(msg, "c@s.whatsapp.net", "a@s.whatsapp.net", "V2"));
        assert_eq!(row.kind, "audio");
        assert!(!parse_media_meta(row.content_blob.as_deref()).ptt);
    }

    #[test]
    fn ptv_classifies_as_own_kind_and_gif_sets_animated() {
        let mut vid = wa::message::VideoMessage::default();
        vid.file_sha256 = Some(vec![0x22]);
        vid.seconds = Some(12);
        let mut msg = wa::Message::default();
        msg.ptv_message = MessageField::some(vid);
        let row = inbound_to_row(&inbound(msg, "c@s.whatsapp.net", "a@s.whatsapp.net", "P1"));
        assert_eq!(row.kind, "ptv");
        assert_eq!(
            parse_media_meta(row.content_blob.as_deref()).seconds,
            Some(12)
        );

        let mut vid = wa::message::VideoMessage::default();
        vid.gif_playback = Some(true);
        let mut msg = wa::Message::default();
        msg.video_message = MessageField::some(vid);
        let row = inbound_to_row(&inbound(msg, "c@s.whatsapp.net", "a@s.whatsapp.net", "G1"));
        assert_eq!(row.kind, "video");
        assert!(parse_media_meta(row.content_blob.as_deref()).animated);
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
                online: true,
                last_seen: None
            })
        );
        assert_eq!(
            event_to_domain(&Event::Presence(mk(PresenceStatus::Unavailable))),
            Some(DomainEvent::PresenceChanged {
                jid: "5511987654321@s.whatsapp.net".into(),
                online: false,
                last_seen: None
            })
        );
    }

    #[test]
    fn chat_presence_recording_is_distinct_from_typing() {
        use whatsapp_rust::types::events::ChatPresenceUpdate;
        let mk = |state| {
            Event::ChatPresence(
                ChatPresenceUpdate::builder()
                    .source(source("c@g.us", "a@s.whatsapp.net", false))
                    .state(state)
                    .build(),
            )
        };
        let kind_of = |ev: &Event| match event_to_domain(ev) {
            Some(DomainEvent::ChatPresenceChanged {
                state: Some(state), ..
            }) => {
                assert_eq!(state.chat, "c@g.us");
                assert_eq!(state.sender, "a@s.whatsapp.net");
                Some(state.kind)
            }
            Some(DomainEvent::ChatPresenceChanged { state: None, .. }) => None,
            other => panic!("expected ChatPresenceChanged, got {other:?}"),
        };
        assert_eq!(
            kind_of(&mk(ChatActivity::Typing)),
            Some(super::super::TypingKind::Text)
        );
        assert_eq!(
            kind_of(&mk(ChatActivity::RecordingAudio)),
            Some(super::super::TypingKind::Audio)
        );
        assert_eq!(kind_of(&mk(ChatActivity::Idle)), None);
    }

    #[test]
    fn presence_event_preserves_last_seen() {
        let ev = Event::Presence(
            PresenceUpdate::builder()
                .from(Jid::pn("5511987654321"))
                .status(PresenceStatus::Unavailable)
                .last_seen(ts())
                .build(),
        );
        assert_eq!(
            event_to_domain(&ev),
            Some(DomainEvent::PresenceChanged {
                jid: "5511987654321@s.whatsapp.net".into(),
                online: false,
                last_seen: Some(TS_MILLIS / 1000),
            })
        );
    }

    // W2/T13: mention origin — the wire `mentionedJid` list against the
    // account's own JID forms (PN and LID user parts both match).
    #[test]
    fn mention_detection_matches_own_pn_and_lid_user_parts() {
        let mut ctx = wa::ContextInfo::default();
        ctx.mentioned_jid = vec![
            "5511987654321@s.whatsapp.net".to_string(),
            "999888777@lid".to_string(),
        ];
        let mut ext = ExtendedTextMessage::default();
        ext.text = Some("oi @5511987654321".to_string());
        ext.context_info = MessageField::some(ctx);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        assert_eq!(
            mentioned_jids(&msg),
            vec![
                "5511987654321@s.whatsapp.net".to_string(),
                "999888777@lid".to_string()
            ]
        );
        assert!(is_mention_of(
            &msg,
            &["5511987654321@s.whatsapp.net".to_string()]
        ));
        assert!(is_mention_of(&msg, &["5511987654321".to_string()]));
        assert!(is_mention_of(&msg, &["999888777@lid".to_string()]));
        assert!(!is_mention_of(
            &msg,
            &["1100000000000@s.whatsapp.net".to_string()]
        ));
        assert!(!is_mention_of(
            &text_msg("sem mencao"),
            &["5511987654321".to_string()]
        ));
    }

    #[test]
    fn mention_flag_rides_received_message() {
        let mut ctx = wa::ContextInfo::default();
        ctx.mentioned_jid = vec!["5511987654321@s.whatsapp.net".to_string()];
        let mut ext = ExtendedTextMessage::default();
        ext.text = Some("oi".to_string());
        ext.context_info = MessageField::some(ctx);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        let batch = MessageBatch::builder()
            .messages(Arc::from(vec![inbound(
                msg,
                "g@g.us",
                "a@s.whatsapp.net",
                "M1",
            )]))
            .origin(whatsapp_rust::types::events::BatchOrigin::Live)
            .build();
        let ev = event_to_domain_with_own(
            &Event::Messages(batch),
            &["5511987654321@s.whatsapp.net".to_string()],
        );
        let Some(DomainEvent::MessageReceived { messages }) = ev else {
            panic!("expected MessageReceived, got {ev:?}");
        };
        assert!(messages[0].is_mention);
    }

    // W2/T14: display-only projections for business/special kinds.
    fn row_of(msg: wa::Message, id: &str) -> MessageRow {
        inbound_to_row(&inbound(msg, "c@s.whatsapp.net", "a@s.whatsapp.net", id))
    }

    fn blob_text(row: &MessageRow) -> String {
        String::from_utf8_lossy(row.content_blob.as_deref().unwrap_or(&[])).to_string()
    }

    #[test]
    fn hydrated_template_projects_display_only() {
        let mut tmpl = wa::message::template_message::HydratedFourRowTemplate::default();
        tmpl.hydrated_content_text = Some("Your order shipped".to_string());
        tmpl.hydrated_footer_text = Some("track it".to_string());
        let mut msg = wa::Message::default();
        let mut template = wa::message::TemplateMessage::default();
        template.hydrated_template = MessageField::some(tmpl);
        msg.template_message = MessageField::some(template);
        let row = row_of(msg, "T1");
        assert_eq!(row.kind, "template");
        assert_eq!(row.body, "Your order shipped");
    }

    #[test]
    fn nativeflow_labels_only_no_tokens_in_blob() {
        let mut btn =
            wa::message::interactive_message::native_flow_message::NativeFlowButton::default();
        btn.name = Some("quick_reply".to_string());
        btn.button_params_json = Some(
            r#"{"display_text":"Yes please","id":"SECRET-ID","url":"https://tok.example/x"}"#
                .to_string(),
        );
        let mut flow = wa::message::InteractiveMessage::default();
        let mut body = wa::message::interactive_message::Body::default();
        body.text = Some("Pick one".to_string());
        flow.body = MessageField::some(body);
        let mut native = wa::message::interactive_message::NativeFlowMessage::default();
        native.buttons = vec![btn];
        flow.interactive_message = Some(
            wa::message::interactive_message::InteractiveMessage::NativeFlowMessage(Box::new(
                native,
            )),
        );
        let mut msg = wa::Message::default();
        msg.interactive_message = MessageField::some(flow);
        let row = row_of(msg, "N1");
        assert_eq!(row.kind, "nativeflow");
        assert_eq!(row.body, "Pick one");
        let blob = blob_text(&row);
        assert!(blob.contains("Yes please"), "blob: {blob}");
        assert!(!blob.contains("SECRET-ID"), "blob leaked id: {blob}");
        assert!(!blob.contains("tok.example"), "blob leaked url: {blob}");
    }

    #[test]
    fn list_rows_project_labels_without_row_ids() {
        let mut sec = wa::message::list_message::Section::default();
        sec.title = Some("Sizes".to_string());
        let mut r = wa::message::list_message::Row::default();
        r.title = Some("Large".to_string());
        r.row_id = Some("ROW-SECRET".to_string());
        sec.rows = vec![r];
        let mut list = wa::message::ListMessage::default();
        list.title = Some("Menu".to_string());
        list.description = Some("Choose".to_string());
        list.sections = vec![sec];
        let mut msg = wa::Message::default();
        msg.list_message = MessageField::some(list);
        let row = row_of(msg, "L1");
        assert_eq!(row.kind, "list");
        assert_eq!(row.body, "Choose");
        let blob = blob_text(&row);
        assert!(blob.contains("Large"), "blob: {blob}");
        assert!(!blob.contains("ROW-SECRET"), "blob leaked row id: {blob}");
    }

    #[test]
    fn special_kinds_classify_display_only() {
        // Product received: card title is the body, price rides the blob.
        let mut snap = wa::message::product_message::ProductSnapshot::default();
        snap.title = Some("Shoes".to_string());
        snap.currency_code = Some("BRL".to_string());
        snap.price_amount1000 = Some(12_345_000);
        let mut prod = wa::message::ProductMessage::default();
        prod.product = MessageField::some(snap);
        let mut msg = wa::Message::default();
        msg.product_message = MessageField::some(prod);
        let row = row_of(msg, "PR1");
        assert_eq!(row.kind, "product");
        assert_eq!(row.body, "Shoes");
        assert!(blob_text(&row).contains("BRL"), "blob: {}", blob_text(&row));
        // Album, sticker pack, group invite, payment: own kinds, never Unsupported.
        let mut album = wa::message::AlbumMessage::default();
        album.expected_image_count = Some(3);
        let mut msg = wa::Message::default();
        msg.album_message = MessageField::some(album);
        assert_eq!(row_of(msg, "A1").kind, "album");
        let mut pack = wa::message::StickerPackMessage::default();
        pack.name = Some("Cats".to_string());
        let mut msg = wa::Message::default();
        msg.sticker_pack_message = MessageField::some(pack);
        let row = row_of(msg, "SP1");
        assert_eq!(row.kind, "sticker_pack");
        assert_eq!(row.body, "Cats");
        let mut invite = wa::message::GroupInviteMessage::default();
        invite.group_name = Some("Club".to_string());
        invite.invite_code = Some("SECRETCODE".to_string());
        let mut msg = wa::Message::default();
        msg.group_invite_message = MessageField::some(invite);
        let row = row_of(msg, "GI1");
        assert_eq!(row.kind, "group_invite");
        assert_eq!(row.body, "Club");
        assert!(!blob_text(&row).contains("SECRETCODE"));
        let mut msg = wa::Message::default();
        msg.payment_invite_message =
            MessageField::some(wa::message::PaymentInviteMessage::default());
        assert_eq!(row_of(msg, "PY1").kind, "payment");
        // Live location is its own kind now.
        let mut live = wa::message::LiveLocationMessage::default();
        live.degrees_latitude = Some(-23.5);
        live.degrees_longitude = Some(-46.6);
        let mut msg = wa::Message::default();
        msg.live_location_message = MessageField::some(live);
        assert_eq!(row_of(msg, "LL1").kind, "live_location");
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
        match event_to_domain(&Event::PairingQrCode(qr)) {
            Some(DomainEvent::QrCode {
                code,
                expires_at_ms,
                issued_at_ms,
            }) => {
                assert_eq!(code, "2@x");
                assert_eq!(expires_at_ms - issued_at_ms, 60_000);
            }
            other => panic!("expected QrCode with absolute deadline, got {other:?}"),
        }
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
                account_id: String::new(),
                reason: "LoggedOut".into(),
                message: "This device was unlinked from WhatsApp. Reconnecting cannot restore this link. Your local history is still available."
                    .into(),
            })
        );
    }

    // Task 13: incoming app-state chat actions map onto domain events; a
    // payload without its flag maps to `None` (never a fabricated state).
    use whatsapp_rust::types::events::{
        ArchiveUpdate, ClearChatUpdate, DeleteChatUpdate, LockChatUpdate, MarkChatAsReadUpdate,
        MuteUpdate, PinUpdate,
    };

    #[test]
    fn disconnected_carries_reason_instead_of_dropping_it() {
        // W3/T17: the crate disconnect reason reaches the domain event
        // (Display text, consumer-facing) instead of being discarded.
        use whatsapp_rust::types::events::Disconnected;
        use whatsapp_rust::wacore::net::DisconnectReason;
        let ev = Event::Disconnected(
            Disconnected::builder()
                .reason(DisconnectReason::StreamEnded)
                .build(),
        );
        assert_eq!(
            event_to_domain(&ev),
            Some(DomainEvent::Disconnected {
                reason: "stream ended (EOF)".into()
            })
        );
    }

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
        let m = inbound(payload, "c@s.whatsapp.net", "a@s.whatsapp.net", "R9");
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

    // -- Task 20: rich shapes -------------------------------------------

    fn poll_msg(question: &str, options: &[&str]) -> wa::Message {
        let mut proto = wa::message::PollCreationMessage::default();
        proto.name = Some(question.to_string());
        proto.options = options
            .iter()
            .map(|o| {
                let mut opt = wa::message::poll_creation_message::Option::default();
                opt.option_name = Some(o.to_string());
                opt
            })
            .collect();
        let mut msg = wa::Message::default();
        msg.poll_creation_message_v3 = MessageField::some(proto);
        msg
    }

    #[test]
    fn poll_keeps_question_and_options() {
        let content = wa_to_content(&poll_msg("Lunch?", &["Sushi", "Pizza"]));
        assert_eq!(
            content,
            MessageContent::Poll {
                question: "Lunch?".to_string(),
                options: vec!["Sushi".to_string(), "Pizza".to_string()],
                message_secret: None,
            }
        );
        let (kind, body, _, _, view_once, blob) = content_to_row_parts(content);
        assert_eq!(kind, "poll");
        assert_eq!(body, "Lunch?");
        assert!(!view_once);
        assert_eq!(
            rich::parse_poll_options(blob.as_deref()),
            vec!["Sushi".to_string(), "Pizza".to_string()]
        );
    }

    #[test]
    fn event_maps_fields() {
        let mut proto = wa::message::EventMessage::default();
        proto.name = Some("Launch".to_string());
        proto.description = Some("Party".to_string());
        proto.start_time = Some(1_700_000_000_000);
        proto.join_link = Some("https://call.link".to_string());
        let mut loc = wa::message::LocationMessage::default();
        loc.name = Some("Club".to_string());
        proto.location = MessageField::some(loc);
        let mut msg = wa::Message::default();
        msg.event_message = MessageField::some(proto);
        let content = wa_to_content(&msg);
        assert_eq!(
            content,
            MessageContent::Event {
                name: "Launch".to_string(),
                description: Some("Party".to_string()),
                start_ms: Some(1_700_000_000_000),
                end_ms: None,
                location_name: Some("Club".to_string()),
                join_link: Some("https://call.link".to_string()),
                message_secret: None,
            }
        );
        let (kind, body, _, _, _, blob) = content_to_row_parts(content);
        assert_eq!((kind.as_str(), body.as_str()), ("event", "Launch"));
        let details = rich::parse_event_blob(blob.as_deref());
        assert_eq!(details.location_name.as_deref(), Some("Club"));
        assert_eq!(details.start_ms, Some(1_700_000_000_000));
    }

    #[test]
    fn location_maps_coords_and_name() {
        let mut proto = wa::message::LocationMessage::default();
        proto.degrees_latitude = Some(-23.5614);
        proto.degrees_longitude = Some(-46.6559);
        proto.name = Some("MASP".to_string());
        proto.address = Some("Av. Paulista".to_string());
        let mut msg = wa::Message::default();
        msg.location_message = MessageField::some(proto);
        let content = wa_to_content(&msg);
        assert_eq!(
            content,
            MessageContent::Location {
                lat: -23.5614,
                lng: -46.6559,
                name: Some("MASP".to_string()),
                address: Some("Av. Paulista".to_string()),
            }
        );
        let (kind, body, _, _, _, blob) = content_to_row_parts(content);
        assert_eq!((kind.as_str(), body.as_str()), ("location", "MASP"));
        assert_eq!(
            rich::parse_location_blob(blob.as_deref()),
            Some(rich::LocationBlob {
                lat: -23.5614,
                lng: -46.6559,
                name: Some("MASP".to_string()),
                address: Some("Av. Paulista".to_string()),
            })
        );
    }

    #[test]
    fn contact_maps_first_card() {
        let mut proto = wa::message::ContactMessage::default();
        proto.display_name = Some("Ada".to_string());
        proto.vcard = Some("BEGIN:VCARD\nFN:Ada\nEND:VCARD".to_string());
        let mut msg = wa::Message::default();
        msg.contact_message = MessageField::some(proto);
        let content = wa_to_content(&msg);
        assert_eq!(
            content,
            MessageContent::Contact {
                display_name: "Ada".to_string(),
                vcard: Some("BEGIN:VCARD\nFN:Ada\nEND:VCARD".to_string()),
                vcards: vec!["BEGIN:VCARD\nFN:Ada\nEND:VCARD".to_string()],
                count: 1,
            }
        );
        let (kind, body, _, _, _, blob) = content_to_row_parts(content);
        assert_eq!((kind.as_str(), body.as_str()), ("contact", "Ada"));
        let (vcard, count) = rich::parse_contact_blob(blob.as_deref());
        assert_eq!(count, 1);
        assert!(vcard.is_some());
    }

    #[test]
    fn poll_vote_and_event_response_carry_parent_id() {
        let mut key = wa::MessageKey::default();
        key.id = Some("POLL1".to_string());
        let mut upd = wa::message::PollUpdateMessage::default();
        upd.poll_creation_message_key = MessageField::some(key);
        let mut msg = wa::Message::default();
        msg.poll_update_message = MessageField::some(upd);
        assert_eq!(
            wa_to_content(&msg),
            MessageContent::PollVote {
                poll_id: "POLL1".to_string(),
                enc_payload: None,
                enc_iv: None,
            }
        );
        let (kind, body, _, _, _, _) = content_to_row_parts(wa_to_content(&msg));
        assert_eq!((kind.as_str(), body.as_str()), ("poll_vote", "POLL1"));

        let mut ekey = wa::MessageKey::default();
        ekey.id = Some("EV1".to_string());
        let mut enc = wa::message::EncEventResponseMessage::default();
        enc.event_creation_message_key = MessageField::some(ekey);
        let mut msg = wa::Message::default();
        msg.enc_event_response_message = MessageField::some(enc);
        assert_eq!(
            wa_to_content(&msg),
            MessageContent::EventResponse {
                event_id: "EV1".to_string(),
                enc_payload: None,
                enc_iv: None,
            }
        );
    }

    #[test]
    fn view_once_flag_sets_row_marker() {
        let mut proto = ImageMessage::default();
        proto.caption = Some("secret".to_string());
        proto.view_once = Some(true);
        let mut msg = wa::Message::default();
        msg.image_message = MessageField::some(proto);
        let row = inbound_to_row(&inbound(msg, "c@s.whatsapp.net", "s@s.whatsapp.net", "m1"));
        assert_eq!(row.kind, "image");
        assert!(row.view_once);
        assert_eq!(row.body, "secret");
    }

    #[test]
    fn rich_rows_round_trip_through_inbound() {
        let row = inbound_to_row(&inbound(
            poll_msg("Q?", &["A", "B"]),
            "c@s.whatsapp.net",
            "s@s.whatsapp.net",
            "p1",
        ));
        assert_eq!(row.kind, "poll");
        assert!(!row.view_once);
        assert!(row.content_blob.is_some());
    }

    #[test]
    fn edited_rich_content_renders_like_its_replacement() {
        // Tasks 19+20 union: `Edited` recurses through the Task 20 6-tuple,
        // so an edit replacing a message with a poll yields the poll row.
        let edited = MessageContent::Edited {
            target_id: "T1".to_string(),
            content: Box::new(MessageContent::Poll {
                question: "Q?".to_string(),
                options: vec!["A".to_string(), "B".to_string()],
                message_secret: None,
            }),
        };
        let (kind, body, media_id, revoked, view_once, blob) = content_to_row_parts(edited);
        assert_eq!(kind, "poll");
        assert_eq!(body, "Q?");
        assert_eq!(media_id, None);
        assert!(!revoked);
        assert!(!view_once);
        assert_eq!(
            rich::parse_poll_options(blob.as_deref()),
            vec!["A".to_string(), "B".to_string()]
        );
    }

    use whatsapp_rust::wacore::stanza::groups::{GroupNotificationAction, GroupParticipantInfo};

    fn group_update(action: GroupNotificationAction) -> GroupUpdate {
        GroupUpdate::builder()
            .group_jid("123@g.us".parse::<Jid>().unwrap())
            .timestamp(ts())
            .is_lid_addressing_mode(false)
            .notification_id("notif-1".to_string())
            .participant("111@s.whatsapp.net".parse::<Jid>().unwrap())
            .action(Box::new(action))
            .build()
    }

    fn member(jid: &str) -> GroupParticipantInfo {
        GroupParticipantInfo::builder()
            .jid(jid.parse::<Jid>().unwrap())
            .build()
    }

    fn add_action() -> GroupNotificationAction {
        GroupNotificationAction::add()
            .participants(vec![member("222@s.whatsapp.net")])
            .maybe_reason(None)
            .build()
    }

    // W2/T11: ephemeral/view-once wrappers unwrap before classification
    // (mirror of WN `classifies_ephemeral_wrapped_text`).
    fn wrapped(wrap: impl Fn(&mut wa::Message, wa::Message), inner: wa::Message) -> wa::Message {
        let mut msg = wa::Message::default();
        wrap(&mut msg, inner);
        msg
    }

    fn future_proof(inner: wa::Message) -> wa::message::FutureProofMessage {
        let mut fp = wa::message::FutureProofMessage::default();
        fp.message = MessageField::from_box(Box::new(inner));
        fp
    }

    #[test]
    fn ephemeral_wrapped_text_classifies_as_text() {
        let msg = wrapped(
            |m, inner| m.ephemeral_message = MessageField::some(future_proof(inner)),
            text_msg("secret"),
        );
        assert_eq!(
            wa_to_content(&msg),
            MessageContent::Text {
                body: "secret".to_string()
            }
        );
        // Nested wrappers (ephemeral around view-once image) also descend.
        let mut img = ImageMessage::default();
        img.file_sha256 = Some(vec![0xab]);
        let mut inner_img = wa::Message::default();
        inner_img.image_message = MessageField::some(img);
        let msg = wrapped(
            |m, inner| m.ephemeral_message = MessageField::some(future_proof(inner)),
            wrapped(
                |m, inner| m.view_once_message_v2 = MessageField::some(future_proof(inner)),
                inner_img,
            ),
        );
        match wa_to_content(&msg) {
            MessageContent::ViewOnce { kind, media_id, .. } => {
                assert_eq!(kind, "image");
                assert_eq!(media_id.as_deref(), Some("ab"));
            }
            other => panic!("expected ViewOnce image, got {other:?}"),
        }
    }

    #[test]
    fn ephemeral_timer_reads_context_expiration() {
        let mut ext = ExtendedTextMessage::default();
        ext.text = Some("timed".to_string());
        let mut ctx = wa::ContextInfo::default();
        ctx.expiration = Some(604_800);
        ext.context_info = MessageField::some(ctx);
        let mut inner = wa::Message::default();
        inner.extended_text_message = MessageField::some(ext);
        let msg = wrapped(
            |m, inner| m.ephemeral_message = MessageField::some(future_proof(inner)),
            inner,
        );
        assert_eq!(ephemeral_secs_of(&msg), Some(604_800));
        assert_eq!(ephemeral_secs_of(&text_msg("plain")), None);
    }

    #[test]
    fn group_ephemeral_action_carries_timer() {
        let parts = group_update_parts(&group_update(
            GroupNotificationAction::ephemeral()
                .expiration(604_800)
                .maybe_trigger(None)
                .build(),
        ));
        assert_eq!(parts.ephemeral_secs, Some(604_800));
        let parts = group_update_parts(&group_update(
            GroupNotificationAction::ephemeral()
                .expiration(0)
                .maybe_trigger(None)
                .build(),
        ));
        assert_eq!(parts.ephemeral_secs, Some(0));
    }

    #[test]
    fn group_add_maps_to_system_row() {
        let row = group_update_to_system_row(&group_update(add_action()))
            .expect("add produces a system row");
        assert_eq!(row.chat, "123@g.us");
        assert_eq!(row.kind, "system");
        assert!(row.body.contains("added"), "body: {}", row.body);
        // Redelivery converges on the same idempotent row.
        let again = group_update_to_system_row(&group_update(add_action())).unwrap();
        assert_eq!(row.id, again.id);
    }

    #[test]
    fn group_subject_maps_to_system_row() {
        let subject = GroupNotificationAction::subject()
            .subject("Alpine club".to_string())
            .maybe_subject_owner(None)
            .maybe_subject_owner_pn(None)
            .maybe_subject_owner_username(None)
            .maybe_subject_time(None)
            .build();
        let row = group_update_to_system_row(&group_update(subject))
            .expect("subject produces a system row");
        assert_eq!(row.kind, "system");
        assert!(row.body.contains("Alpine club"), "body: {}", row.body);
    }

    #[test]
    fn group_modify_stays_silent() {
        let modify = GroupNotificationAction::modify()
            .participants(Vec::new())
            .build();
        assert!(group_update_to_system_row(&group_update(modify)).is_none());
    }
}
