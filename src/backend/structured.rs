// SPDX-License-Identifier: GPL-3.0-or-later
//! Rich-message shapes (Task 20, recon P3-3): polls, events, location,
//! contact cards, view-once and disappearing-message timers.
//!
//! Pure functions only: no DB, no network. Live vote/event decryption reuses
//! the pinned crate's pure crypto (`wacore::poll`, `wacore::event`); sending
//! and intake live in the send/actor lots, the store writers in
//! [`crate::store::messages`]. Never logs keys, numbers or contents.

use whatsapp_rust::wacore::event as event_crypto;
use whatsapp_rust::wacore::poll as poll_crypto;

// ---------------------------------------------------------------------------
// Polls
// ---------------------------------------------------------------------------

/// Inputs for creating a poll. Mirrors the pinned crate's
/// `Polls::create` (`src/features/polls.rs`): `selectable_count` of 1 is a
/// single-choice poll, higher counts allow multiple answers.
#[derive(Debug, Clone, PartialEq)]
pub struct PollDraft {
    pub question: String,
    pub options: Vec<String>,
    pub selectable_count: u32,
}

/// Why a [`PollDraft`] cannot be sent. Mirrors the crate's
/// `PollError::InvalidPoll` cases (`build_poll_creation_message`).
#[derive(Debug, Clone, PartialEq)]
pub enum PollDraftError {
    BlankQuestion,
    BlankOption(usize),
    TooFewOptions,
    TooManyOptions,
    BadSelectableCount(u32),
    DuplicateOption(String),
}

/// Validate a poll draft (same contract as the crate: 2..=12 options, no
/// blanks, no duplicates, `selectable_count` in `1..=options.len()`).
pub fn validate_poll(draft: &PollDraft) -> Result<(), PollDraftError> {
    if draft.question.trim().is_empty() {
        return Err(PollDraftError::BlankQuestion);
    }
    if draft.options.len() < 2 {
        return Err(PollDraftError::TooFewOptions);
    }
    if draft.options.len() > 12 {
        return Err(PollDraftError::TooManyOptions);
    }
    let mut seen = std::collections::HashSet::new();
    for (i, opt) in draft.options.iter().enumerate() {
        if opt.trim().is_empty() {
            return Err(PollDraftError::BlankOption(i));
        }
        if !seen.insert(opt) {
            return Err(PollDraftError::DuplicateOption(opt.clone()));
        }
    }
    if draft.selectable_count < 1 || draft.selectable_count as usize > draft.options.len() {
        return Err(PollDraftError::BadSelectableCount(draft.selectable_count));
    }
    Ok(())
}

/// Sealed vote for `option_names`, encrypted under the poll's message secret.
/// Returns `(enc_payload, enc_iv)`. Addressing mirrors the crate's
/// `Polls::vote`: the secret belongs to the creation message `poll_msg_id`
/// sent by `poll_creator_jid`, cast by `voter_jid`.
pub fn seal_poll_vote(
    message_secret: &[u8],
    poll_msg_id: &str,
    poll_creator_jid: &str,
    voter_jid: &str,
    option_names: &[&str],
) -> Result<(Vec<u8>, Vec<u8>), poll_crypto::PollVoteError> {
    let hashes: Vec<Vec<u8>> = option_names
        .iter()
        .map(|name| poll_crypto::compute_option_hash(name).to_vec())
        .collect();
    let (payload, iv) = poll_crypto::encrypt_poll_vote_with_secret(
        &hashes,
        message_secret,
        poll_msg_id,
        poll_creator_jid,
        voter_jid,
    )?;
    Ok((payload, iv.to_vec()))
}

/// Open a sealed vote: the decrypted option hashes (each 32 bytes, matching
/// [`poll_crypto::compute_option_hash`]).
pub fn open_poll_vote(
    enc_payload: &[u8],
    enc_iv: &[u8],
    message_secret: &[u8],
    poll_msg_id: &str,
    poll_creator_jid: &str,
    voter_jid: &str,
) -> Result<Vec<Vec<u8>>, poll_crypto::PollVoteError> {
    poll_crypto::decrypt_poll_vote_with_secret(
        poll_crypto::PollVoteCiphertext {
            enc_payload,
            enc_iv,
        },
        message_secret,
        poll_msg_id,
        poll_creator_jid,
        voter_jid,
    )
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_to_bytes(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Open a sealed poll ballot to option-hash hex strings (T25): the
/// intake path decrypts with the creation secret instead of counting
/// the ballot blind. Addressing is exactly [`seal_poll_vote`]'s.
pub fn open_poll_ballot(
    enc_payload: &[u8],
    enc_iv: &[u8],
    message_secret: &[u8],
    poll_msg_id: &str,
    poll_creator_jid: &str,
    voter_jid: &str,
) -> Result<Vec<String>, poll_crypto::PollVoteError> {
    Ok(open_poll_vote(
        enc_payload,
        enc_iv,
        message_secret,
        poll_msg_id,
        poll_creator_jid,
        voter_jid,
    )?
    .iter()
    .map(|h| bytes_to_hex(h))
    .collect())
}

/// Map a stored RSVP word to the wire response type.
fn event_response_type_of(
    word: &str,
) -> Result<
    whatsapp_rust::waproto::whatsapp::message::event_response_message::EventResponseType,
    String,
> {
    use whatsapp_rust::waproto::whatsapp::message::event_response_message::EventResponseType;
    match word {
        "going" => Ok(EventResponseType::Going),
        "maybe" => Ok(EventResponseType::Maybe),
        "declined" | "not_going" => Ok(EventResponseType::NotGoing),
        other => Err(format!("unknown event response: {other}")),
    }
}

/// Seal an event RSVP under the creation secret (T25/T26). Returns
/// `(enc_payload, enc_iv)`.
pub fn seal_event_response(
    message_secret: &[u8],
    event_msg_id: &str,
    event_creator_jid: &str,
    responder_jid: &str,
    response: &str,
    extra_guest_count: Option<i32>,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    use whatsapp_rust::waproto::whatsapp::message::EventResponseMessage;
    let mut proto = EventResponseMessage::default();
    proto.response = Some(event_response_type_of(response)?);
    proto.extra_guest_count = extra_guest_count;
    let (payload, iv) = event_crypto::encrypt_event_response_with_secret(
        &proto,
        message_secret,
        event_msg_id,
        event_creator_jid,
        responder_jid,
    )
    .map_err(|e| e.to_string())?;
    Ok((payload, iv.to_vec()))
}

/// Open a sealed event RSVP to its stored word (`"going"` / `"maybe"` /
/// `"declined"`; `""` for an unknown wire type, which counts nowhere).
pub fn open_event_response(
    enc_payload: &[u8],
    enc_iv: &[u8],
    message_secret: &[u8],
    event_msg_id: &str,
    event_creator_jid: &str,
    responder_jid: &str,
) -> Result<String, String> {
    use whatsapp_rust::waproto::whatsapp::message::event_response_message::EventResponseType;
    let out = event_crypto::decrypt_event_response_with_secret(
        enc_payload,
        enc_iv,
        message_secret,
        event_msg_id,
        event_creator_jid,
        responder_jid,
    )
    .map_err(|e| e.to_string())?;
    Ok(match out.response {
        Some(EventResponseType::Going) => "going",
        Some(EventResponseType::Maybe) => "maybe",
        Some(EventResponseType::NotGoing) => "declined",
        _ => "",
    }
    .to_string())
}

/// Tally per-option vote counts. `ballots` holds each voter's latest selected
/// option indices (oldest-first; a repeated voter replaces their earlier
/// ballot — last-vote-wins, like the crate's `aggregate_votes`). Out-of-range
/// indices are ignored.
pub fn tally_ballots(option_count: usize, ballots: &[(&str, Vec<usize>)]) -> Vec<usize> {
    let mut latest: std::collections::HashMap<&str, &Vec<usize>> = std::collections::HashMap::new();
    for (voter, options) in ballots {
        latest.insert(voter, options);
    }
    let mut counts = vec![0usize; option_count];
    for options in latest.values() {
        for i in options.iter() {
            if let Some(slot) = counts.get_mut(*i) {
                *slot += 1;
            }
        }
    }
    counts
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// Inputs for creating an event message. Only `name` is required (mirrors
/// the crate's `Events::create` rejecting a blank name,
/// `src/features/events.rs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventDraft {
    pub name: String,
    pub description: Option<String>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub location_name: Option<String>,
    pub join_link: Option<String>,
    /// Location coordinates (T26); both set = a location pin rides.
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub scheduled_call: Option<bool>,
    pub extra_guests_allowed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EventDraftError {
    BlankName,
}

pub fn validate_event(draft: &EventDraft) -> Result<(), EventDraftError> {
    if draft.name.trim().is_empty() {
        return Err(EventDraftError::BlankName);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Location / contact cards
// ---------------------------------------------------------------------------

/// Static-map link for a location card (OpenStreetMap; no API key needed).
pub fn maps_url(lat: f64, lng: f64) -> String {
    format!("https://www.openstreetmap.org/?mlat={lat}&mlon={lng}#map=16/{lat}/{lng}")
}

/// One parsed vCard (T27): display name (`FN`, else structured `N`)
/// plus deduped phone numbers. Unknown fields are ignored, never
/// shown as raw markup.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VCard {
    pub name: Option<String>,
    pub phones: Vec<String>,
}

fn vcard_label(value: Option<&str>) -> Option<String> {
    let text = value?.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    (!text.is_empty()).then_some(text)
}

fn vcard_unescape(value: &str) -> String {
    let mut chars = value.chars();
    let mut text = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => text.push('\n'),
                Some(other) => text.push(other),
                None => text.push('\\'),
            }
        } else {
            text.push(ch);
        }
    }
    text
}

fn vcard_is_quoted_printable(property: &str) -> bool {
    property.split(';').skip(1).any(|parameter| {
        parameter.split_once('=').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("ENCODING")
                && value
                    .trim_matches('"')
                    .eq_ignore_ascii_case("QUOTED-PRINTABLE")
        })
    })
}

fn vcard_decoded_value<'a>(property: &str, value: &'a str) -> std::borrow::Cow<'a, str> {
    if !vcard_is_quoted_printable(property) {
        return std::borrow::Cow::Borrowed(value);
    }
    let charset = property.split(';').skip(1).find_map(|parameter| {
        parameter
            .split_once('=')
            .filter(|(name, _)| name.eq_ignore_ascii_case("CHARSET"))
            .map(|(_, value)| value.trim_matches('"'))
    });
    let mut bytes = Vec::with_capacity(value.len());
    let mut input = value.as_bytes();
    while let Some((&first, rest)) = input.split_first() {
        if first == b'='
            && rest.len() >= 2
            && let (Some(high), Some(low)) = (
                (rest[0] as char).to_digit(16),
                (rest[1] as char).to_digit(16),
            )
        {
            bytes.push((high * 16 + low) as u8);
            input = &rest[2..];
        } else {
            // Preserve malformed sequences as readable text.
            bytes.push(first);
            input = rest;
        }
    }
    let latin1 = charset.is_some_and(|cs| {
        cs.eq_ignore_ascii_case("ISO-8859-1") || cs.eq_ignore_ascii_case("latin1")
    });
    std::borrow::Cow::Owned(if latin1 {
        bytes.iter().map(|&b| b as char).collect()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

fn vcard_split_name(value: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut escaped = false;
    for ch in value.chars() {
        if ch == ';' && !escaped {
            fields.push(String::new());
        } else {
            fields.last_mut().expect("one field exists").push(ch);
        }
        escaped = ch == '\\' && !escaped;
    }
    fields
        .into_iter()
        .map(|field| vcard_unescape(&field))
        .collect()
}

/// Full vCard parse (T27, ported from WN `contacts_text`): unfolding
/// (incl. quoted-printable soft breaks), QP decoding (UTF-8 default,
/// ISO-8859-1 when declared), structured `N`, `item1.TEL` groups,
/// `tel:` URIs, escapes and phone dedupe.
pub fn parse_vcard(vcard: &str) -> VCard {
    let mut lines: Vec<String> = Vec::new();
    for line in vcard.lines() {
        if let Some(last) = lines.last_mut()
            && last.ends_with('=')
            && last
                .split_once(':')
                .is_some_and(|(property, _)| vcard_is_quoted_printable(property))
        {
            last.pop();
            last.push_str(line.strip_prefix([' ', '\t']).unwrap_or(line));
            continue;
        }
        if let Some(tail) = line.strip_prefix([' ', '\t'])
            && let Some(last) = lines.last_mut()
        {
            last.push_str(tail);
        } else {
            lines.push(line.to_string());
        }
    }
    let mut formatted_name = None;
    let mut structured_name = None;
    let mut phones: Vec<String> = Vec::new();
    for line in &lines {
        let Some((property, value)) = line.split_once(':') else {
            continue;
        };
        let decoded = vcard_decoded_value(property, value);
        let value = decoded.as_ref();
        let property = property.split(';').next().unwrap_or_default();
        let property = property.rsplit('.').next().unwrap_or_default();
        match property.to_ascii_uppercase().as_str() {
            "FN" => formatted_name = vcard_label(Some(&vcard_unescape(value))),
            "N" => {
                let fields = vcard_split_name(value);
                structured_name = vcard_label(Some(
                    &[3, 1, 2, 0, 4]
                        .into_iter()
                        .filter_map(|i| fields.get(i))
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" "),
                ));
            }
            "TEL" => {
                let value = vcard_unescape(value);
                let value = if value
                    .get(..4)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("tel:"))
                {
                    &value[4..]
                } else {
                    &value
                };
                if let Some(phone) = vcard_label(Some(value))
                    && !phones.contains(&phone)
                {
                    phones.push(phone);
                }
            }
            _ => {}
        }
    }
    VCard {
        name: formatted_name.or(structured_name),
        phones,
    }
}

/// Display name from a vCard (T27): parsed `FN`, else structured `N`.
/// `None` when the card carries no usable name (never fabricated).
pub fn vcard_display_name(vcard: &str) -> Option<String> {
    parse_vcard(vcard).name
}

/// Phone numbers from a vCard (T27): parsed, `tel:`-stripped, deduped.
pub fn vcard_phones(vcard: &str) -> Vec<String> {
    parse_vcard(vcard).phones
}

// ---------------------------------------------------------------------------
// Disappearing messages
// ---------------------------------------------------------------------------

/// Preset disappearing-timer durations in seconds: 24h, 7d, 90d (mirrors the
/// crate's `Groups::set_ephemeral` doc values; `0` disables).
pub const EPHEMERAL_PRESETS_SECS: &[i64] = &[86400, 604800, 7776000];

/// `true` for `0` (off) or one of [`EPHEMERAL_PRESETS_SECS`].
pub fn is_valid_ephemeral_secs(secs: i64) -> bool {
    secs == 0 || EPHEMERAL_PRESETS_SECS.contains(&secs)
}

// ---------------------------------------------------------------------------
// `content_blob` JSON (store <-> timeline model)
// ---------------------------------------------------------------------------

/// Encode poll options for the `poll` row's `content_blob`.
pub fn poll_blob(options: &[String]) -> Vec<u8> {
    serde_json::json!({ "options": options })
        .to_string()
        .into_bytes()
}

/// Encode poll options plus the creation secret (hex) so later sealed
/// ballots can be opened at intake (T25). The secret lives only inside
/// the encrypted `app.db` blob, never in logs or timeline JSON.
pub fn poll_blob_with_secret(options: &[String], message_secret: &[u8]) -> Vec<u8> {
    serde_json::json!({
        "options": options,
        "message_secret": bytes_to_hex(message_secret),
    })
    .to_string()
    .into_bytes()
}

/// The creation secret stored by [`poll_blob_with_secret`], if any.
pub fn poll_creation_secret(blob: Option<&[u8]>) -> Option<Vec<u8>> {
    let blob = blob?;
    let v: serde_json::Value = serde_json::from_slice(blob).ok()?;
    hex_to_bytes(v.get("message_secret")?.as_str()?)
}

/// Encode a sealed ballot/response payload for the signal row's
/// `content_blob` (T25): hex payload+iv the store fold decrypts with
/// the creation secret. Never rendered.
pub fn sealed_poll_blob(enc_payload: &[u8], enc_iv: &[u8]) -> Vec<u8> {
    sealed_blob(enc_payload, enc_iv)
}

/// Encode a sealed event response payload (same shape as polls).
pub fn sealed_event_blob(enc_payload: &[u8], enc_iv: &[u8]) -> Vec<u8> {
    sealed_blob(enc_payload, enc_iv)
}

fn sealed_blob(enc_payload: &[u8], enc_iv: &[u8]) -> Vec<u8> {
    serde_json::json!({
        "enc_payload": bytes_to_hex(enc_payload),
        "enc_iv": bytes_to_hex(enc_iv),
    })
    .to_string()
    .into_bytes()
}

/// Decode `(enc_payload, enc_iv)` from a sealed signal blob.
pub fn parse_sealed_poll_blob(blob: Option<&[u8]>) -> Option<(Vec<u8>, Vec<u8>)> {
    parse_sealed_blob(blob)
}

/// Decode `(enc_payload, enc_iv)` from a sealed event blob.
pub fn parse_sealed_event_blob(blob: Option<&[u8]>) -> Option<(Vec<u8>, Vec<u8>)> {
    parse_sealed_blob(blob)
}

fn parse_sealed_blob(blob: Option<&[u8]>) -> Option<(Vec<u8>, Vec<u8>)> {
    let blob = blob?;
    let v: serde_json::Value = serde_json::from_slice(blob).ok()?;
    Some((
        hex_to_bytes(v.get("enc_payload")?.as_str()?)?,
        hex_to_bytes(v.get("enc_iv")?.as_str()?)?,
    ))
}

/// Decode poll options back; `[]` when the blob is missing or corrupt (the
/// row still renders its question).
pub fn parse_poll_options(blob: Option<&[u8]>) -> Vec<String> {
    let blob = match blob {
        Some(b) => b,
        None => return Vec::new(),
    };
    let v: serde_json::Value = serde_json::from_slice(blob).unwrap_or(serde_json::Value::Null);
    v.get("options")
        .and_then(serde_json::Value::as_array)
        .map(|options| {
            options
                .iter()
                .filter_map(|o| o.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Stored details of an `event` row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventBlob {
    pub description: Option<String>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub location_name: Option<String>,
    pub join_link: Option<String>,
    /// Creation secret (hex) so sealed RSVPs open at intake (T25).
    pub message_secret: Option<String>,
    /// Location coordinates + call/guest flags (T26 extension).
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub scheduled_call: Option<bool>,
    pub extra_guests_allowed: Option<bool>,
}

/// Encode [`EventBlob`] for the `event` row's `content_blob`.
pub fn event_blob(details: &EventBlob) -> Vec<u8> {
    serde_json::json!({
        "description": details.description,
        "start_ms": details.start_ms,
        "end_ms": details.end_ms,
        "location_name": details.location_name,
        "join_link": details.join_link,
        "message_secret": details.message_secret,
        "lat": details.lat,
        "lng": details.lng,
        "scheduled_call": details.scheduled_call,
        "extra_guests_allowed": details.extra_guests_allowed,
    })
    .to_string()
    .into_bytes()
}

fn opt_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(str::to_string)
}

fn opt_i64(v: &serde_json::Value, key: &str) -> Option<i64> {
    v.get(key)?.as_i64()
}

/// Decode event details back; default (all `None`) on corrupt blobs.
pub fn parse_event_blob(blob: Option<&[u8]>) -> EventBlob {
    let blob = match blob {
        Some(b) => b,
        None => return EventBlob::default(),
    };
    let v: serde_json::Value = serde_json::from_slice(blob).unwrap_or(serde_json::Value::Null);
    EventBlob {
        description: opt_str(&v, "description"),
        start_ms: opt_i64(&v, "start_ms"),
        end_ms: opt_i64(&v, "end_ms"),
        location_name: opt_str(&v, "location_name"),
        join_link: opt_str(&v, "join_link"),
        message_secret: opt_str(&v, "message_secret"),
        lat: v.get("lat").and_then(serde_json::Value::as_f64),
        lng: v.get("lng").and_then(serde_json::Value::as_f64),
        scheduled_call: v.get("scheduled_call").and_then(serde_json::Value::as_bool),
        extra_guests_allowed: v
            .get("extra_guests_allowed")
            .and_then(serde_json::Value::as_bool),
    }
}

/// The creation secret stored in an [`EventBlob`] blob, if any (T25).
pub fn event_creation_secret(blob: Option<&[u8]>) -> Option<Vec<u8>> {
    hex_to_bytes(parse_event_blob(blob).message_secret.as_deref()?)
}

// ---------------------------------------------------------------------------
// Outgoing structured commands (T26)
// ---------------------------------------------------------------------------

/// Owned inputs for the structured commands (vote/RSVP/create).
#[derive(Clone)]
pub struct StructuredDeps {
    pub db: crate::backend::messages::history::SharedDb,
    pub link: std::sync::Arc<dyn crate::backend::actor::LinkDriver>,
    pub own_id: String,
}

fn structured_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Cast a single-choice vote (T26; multi-choice is not enabled here):
/// validate the option against the stored poll, record the ballot
/// optimistically, then send — a link failure rolls the ballot back
/// to the previous one (or drops it when there was none).
pub async fn vote_poll(
    deps: &StructuredDeps,
    chat: &str,
    poll_id: &str,
    option: &str,
) -> Result<(), String> {
    let (canonical, creator, secret, previous) = {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        let canonical = crate::store::chats::resolve_canonical(&conn, chat);
        let parent = crate::store::messages::message_by_id(&conn, &canonical, poll_id)
            .ok_or_else(|| "unknown poll".to_string())?;
        let options = parse_poll_options(parent.content_blob.as_deref());
        if !options.iter().any(|o| o == option) {
            return Err("unknown poll option".to_string());
        }
        let secret = poll_creation_secret(parent.content_blob.as_deref())
            .ok_or_else(|| "poll creation secret unavailable".to_string())?;
        let previous =
            crate::store::messages::poll_vote_of(&conn, &canonical, poll_id, &deps.own_id);
        crate::store::messages::record_poll_vote(
            &conn,
            &canonical,
            poll_id,
            &deps.own_id,
            &option_hash_hex(option),
            structured_now(),
        );
        (canonical, parent.sender.clone(), secret, previous)
    };
    match deps
        .link
        .poll_vote(
            canonical.clone(),
            poll_id.to_string(),
            creator,
            secret,
            option.to_string(),
        )
        .await
    {
        Ok(()) => Ok(()),
        Err(e) => {
            let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
            match &previous {
                Some(prev) => {
                    crate::store::messages::record_poll_vote(
                        &conn,
                        &canonical,
                        poll_id,
                        &deps.own_id,
                        prev,
                        structured_now(),
                    );
                }
                None => {
                    crate::store::messages::delete_poll_vote(
                        &conn,
                        &canonical,
                        poll_id,
                        &deps.own_id,
                    );
                }
            }
            Err(e)
        }
    }
}

/// RSVP to an event (T26): same optimistic-then-rollback shape as
/// [`vote_poll`]. An unknown response word is refused before the link.
pub async fn respond_event(
    deps: &StructuredDeps,
    chat: &str,
    event_id: &str,
    response: &str,
    extra_guests: Option<i32>,
) -> Result<(), String> {
    event_response_type_of(response)?;
    let (canonical, creator, secret, previous) = {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        let canonical = crate::store::chats::resolve_canonical(&conn, chat);
        let parent = crate::store::messages::message_by_id(&conn, &canonical, event_id)
            .ok_or_else(|| "unknown event".to_string())?;
        let secret = event_creation_secret(parent.content_blob.as_deref())
            .ok_or_else(|| "event creation secret unavailable".to_string())?;
        let previous =
            crate::store::messages::event_response_of(&conn, &canonical, event_id, &deps.own_id);
        crate::store::messages::record_event_response(
            &conn,
            &canonical,
            event_id,
            &deps.own_id,
            response,
            structured_now(),
        );
        (canonical, parent.sender.clone(), secret, previous)
    };
    match deps
        .link
        .event_respond(
            canonical.clone(),
            event_id.to_string(),
            creator,
            secret,
            response.to_string(),
            extra_guests,
        )
        .await
    {
        Ok(()) => Ok(()),
        Err(e) => {
            let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
            match &previous {
                Some(prev) => {
                    crate::store::messages::record_event_response(
                        &conn,
                        &canonical,
                        event_id,
                        &deps.own_id,
                        prev,
                        structured_now(),
                    );
                }
                None => {
                    crate::store::messages::delete_event_response(
                        &conn,
                        &canonical,
                        event_id,
                        &deps.own_id,
                    );
                }
            }
            Err(e)
        }
    }
}

/// Create a poll (T26): [`validate_poll`] runs before any link call;
/// on success the row is stored with its creation secret blob so
/// later ballots open at intake (T25).
pub async fn create_poll(
    deps: &StructuredDeps,
    chat: &str,
    draft: &PollDraft,
) -> Result<String, String> {
    validate_poll(draft).map_err(|e| format!("invalid poll draft: {e:?}"))?;
    let (id, secret) = deps
        .link
        .create_poll(
            chat.to_string(),
            draft.question.clone(),
            draft.options.clone(),
            draft.selectable_count,
        )
        .await?;
    let now = structured_now();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        let canonical = crate::store::chats::resolve_canonical(&conn, chat);
        crate::store::messages::upsert_message(
            &conn,
            &crate::store::messages::MessageRow {
                chat: canonical,
                id: id.clone(),
                sender: deps.own_id.clone(),
                from_me: true,
                ts: now,
                server_ts: now,
                kind: "poll".to_string(),
                body: draft.question.clone(),
                content_blob: Some(poll_blob_with_secret(&draft.options, &secret)),
                status: "sent".to_string(),
                ..Default::default()
            },
        );
    }
    Ok(id)
}

/// Create an event (T26): [`validate_event`] before any link call;
/// the stored blob carries the creation secret plus the extended
/// location/call/guest fields.
pub async fn create_event(
    deps: &StructuredDeps,
    chat: &str,
    draft: &EventDraft,
) -> Result<String, String> {
    validate_event(draft).map_err(|e| format!("invalid event draft: {e:?}"))?;
    let (id, secret) = deps
        .link
        .create_event(chat.to_string(), draft.clone())
        .await?;
    let now = structured_now();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        let canonical = crate::store::chats::resolve_canonical(&conn, chat);
        crate::store::messages::upsert_message(
            &conn,
            &crate::store::messages::MessageRow {
                chat: canonical,
                id: id.clone(),
                sender: deps.own_id.clone(),
                from_me: true,
                ts: now,
                server_ts: now,
                kind: "event".to_string(),
                body: draft.name.clone(),
                content_blob: Some(event_blob(&EventBlob {
                    description: draft.description.clone(),
                    start_ms: draft.start_ms,
                    end_ms: draft.end_ms,
                    location_name: draft.location_name.clone(),
                    join_link: draft.join_link.clone(),
                    message_secret: Some(bytes_to_hex(&secret)),
                    lat: draft.lat,
                    lng: draft.lng,
                    scheduled_call: draft.scheduled_call,
                    extra_guests_allowed: draft.extra_guests_allowed,
                })),
                status: "sent".to_string(),
                ..Default::default()
            },
        );
    }
    Ok(id)
}

/// Stored details of a `location` row (coords plus the place label, since
/// the row `body` only keeps one of name/address).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LocationBlob {
    pub lat: f64,
    pub lng: f64,
    pub name: Option<String>,
    pub address: Option<String>,
}

/// Encode [`LocationBlob`] for the `location` row's `content_blob`.
pub fn location_blob(loc: &LocationBlob) -> Vec<u8> {
    serde_json::json!({
        "lat": loc.lat,
        "lng": loc.lng,
        "name": loc.name,
        "address": loc.address,
    })
    .to_string()
    .into_bytes()
}

/// Decode location details back; `None` when missing or corrupt.
pub fn parse_location_blob(blob: Option<&[u8]>) -> Option<LocationBlob> {
    let blob = blob?;
    let v: serde_json::Value = serde_json::from_slice(blob).ok()?;
    Some(LocationBlob {
        lat: v.get("lat")?.as_f64()?,
        lng: v.get("lng")?.as_f64()?,
        name: opt_str(&v, "name"),
        address: opt_str(&v, "address"),
    })
}

/// Encode a contact card for the `contact` row's `content_blob`.
pub fn contact_blob(vcard: Option<&str>, count: usize) -> Vec<u8> {
    // T27: also carry the full `vcards[]` list (first card here) so
    // multi-card blobs round-trip; legacy keys stay for old rows.
    let vcards: Vec<&str> = vcard.into_iter().collect();
    serde_json::json!({ "vcard": vcard, "count": count, "vcards": vcards })
        .to_string()
        .into_bytes()
}

/// Encode every bundled card (T27): `vcards[]` with all raw cards,
/// legacy first-card `vcard` + `count` kept for older readers.
pub fn contact_blob_vcards(vcards: &[String]) -> Vec<u8> {
    serde_json::json!({
        "vcard": vcards.first(),
        "count": vcards.len(),
        "vcards": vcards,
    })
    .to_string()
    .into_bytes()
}

/// Every raw card in a contact blob (T27); falls back to the legacy
/// single `vcard` for pre-T27 rows. Empty on corrupt/missing blobs.
pub fn parse_contact_vcards(blob: Option<&[u8]>) -> Vec<String> {
    let blob = match blob {
        Some(b) => b,
        None => return Vec::new(),
    };
    let v: serde_json::Value = match serde_json::from_slice(blob) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    if let Some(arr) = v.get("vcards").and_then(serde_json::Value::as_array) {
        let cards: Vec<String> = arr
            .iter()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect();
        if !cards.is_empty() {
            return cards;
        }
    }
    opt_str(&v, "vcard").into_iter().collect()
}

/// Decode `(vcard, contact_count)` back; `(None, 0)` on corrupt blobs.
/// `vcard` is the first card; count prefers the `vcards[]` length.
pub fn parse_contact_blob(blob: Option<&[u8]>) -> (Option<String>, usize) {
    let blob = match blob {
        Some(b) => b,
        None => return (None, 0),
    };
    let v: serde_json::Value = match serde_json::from_slice(blob) {
        Ok(v) => v,
        Err(_) => return (None, 0),
    };
    let cards = parse_contact_vcards(Some(blob));
    // Legacy rows stored only the first card plus the true total in
    // `count` ("+N more"): never report fewer than that total.
    let stored = v
        .get("count")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize;
    let count = stored.max(cards.len());
    (
        cards.into_iter().next().or_else(|| opt_str(&v, "vcard")),
        count,
    )
}

/// Lowercase hex of a poll option hash (the addressing the crate's
/// `compute_option_hash` defines; ballots store this form once decrypted).
pub fn option_hash_hex(name: &str) -> String {
    poll_crypto::compute_option_hash(name)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Timeline JSON for one rich row (the `richData` model role). Pure read:
/// poll options from the row blob mapped onto `poll_votes` counts, event
/// details plus RSVP counts, location coords, vCard phones, and the
/// view-once open state merged onto any kind. `"{}"` for plain kinds and
/// `"type"` always carries the row kind.
pub fn rich_data_json(
    conn: &rusqlite::Connection,
    row: &crate::store::messages::MessageRow,
) -> String {
    rich_data_json_for(conn, row, "")
}

/// Like [`rich_data_json`] but stamps `myVote` (poll option indices) /
/// `myResponse` (event word) for `own_id` when that voter/participant
/// has a recorded ballot/response (T25). Empty `own_id` stamps none.
pub fn rich_data_json_for(
    conn: &rusqlite::Connection,
    row: &crate::store::messages::MessageRow,
    own_id: &str,
) -> String {
    use crate::store::messages as store;
    // F2a item 4: plain kinds carry no rich payload, so return the
    // single-key object without building (and serialising) a `Value`.
    // Output is byte-identical to the `json!` path below (`{"type":"…"}`);
    // anything needing escaping or extra keys takes the full path.
    if !matches!(row.kind.as_str(), "poll" | "event" | "location" | "contact")
        && !row.view_once
        && !row.kind.bytes().any(|b| b == b'"' || b == b'\\')
    {
        return format!("{{\"type\":\"{}\"}}", row.kind);
    }
    let mut v = serde_json::json!({ "type": row.kind });
    match row.kind.as_str() {
        "poll" => {
            let options = parse_poll_options(row.content_blob.as_deref());
            let counts_raw = store::poll_vote_counts(conn, &row.chat, &row.id);
            let total: i64 = counts_raw.iter().map(|(_, n)| n).sum();
            // Multi-choice ballots store comma-joined hashes (T25);
            // split so each selected option counts its voter.
            let counts: Vec<i64> = options
                .iter()
                .map(|o| {
                    let h = option_hash_hex(o);
                    counts_raw
                        .iter()
                        .map(|(k, n)| k.split(',').filter(|part| *part == h).count() as i64 * n)
                        .sum()
                })
                .collect();
            v["options"] = serde_json::json!(options);
            v["counts"] = serde_json::json!(counts);
            v["total"] = serde_json::json!(total);
            if !own_id.is_empty() {
                let mine =
                    store::poll_vote_of(conn, &row.chat, &row.id, own_id).unwrap_or_default();
                let indices: Vec<usize> = options
                    .iter()
                    .enumerate()
                    .filter(|(_, o)| mine.split(',').any(|part| part == option_hash_hex(o)))
                    .map(|(i, _)| i)
                    .collect();
                v["myVote"] = serde_json::json!(indices);
            }
        }
        "event" => {
            let d = parse_event_blob(row.content_blob.as_deref());
            let counts = store::event_response_counts(conn, &row.chat, &row.id);
            let get = |key: &str| {
                counts
                    .iter()
                    .find(|(r, _)| r == key)
                    .map(|(_, n)| *n)
                    .unwrap_or(0)
            };
            v["description"] = serde_json::json!(d.description);
            v["startMs"] = serde_json::json!(d.start_ms);
            v["endMs"] = serde_json::json!(d.end_ms);
            v["locationName"] = serde_json::json!(d.location_name);
            v["joinLink"] = serde_json::json!(d.join_link);
            v["lat"] = serde_json::json!(d.lat);
            v["lng"] = serde_json::json!(d.lng);
            v["scheduledCall"] = serde_json::json!(d.scheduled_call);
            v["extraGuestsAllowed"] = serde_json::json!(d.extra_guests_allowed);
            v["going"] = serde_json::json!(get("going"));
            v["maybe"] = serde_json::json!(get("maybe"));
            v["declined"] = serde_json::json!(get("declined"));
            if !own_id.is_empty() {
                v["myResponse"] = serde_json::json!(
                    store::event_response_of(conn, &row.chat, &row.id, own_id)
                        .filter(|r| !r.is_empty())
                );
            }
            v["total"] = serde_json::json!(counts.iter().map(|(_, n)| n).sum::<i64>());
        }
        "location" => {
            if let Some(loc) = parse_location_blob(row.content_blob.as_deref()) {
                v["lat"] = serde_json::json!(loc.lat);
                v["lng"] = serde_json::json!(loc.lng);
                v["address"] = serde_json::json!(loc.address);
                v["mapsUrl"] = serde_json::json!(maps_url(loc.lat, loc.lng));
            }
        }
        "contact" => {
            let (_first, count) = parse_contact_blob(row.content_blob.as_deref());
            let raws = parse_contact_vcards(row.content_blob.as_deref());
            let cards: Vec<VCard> = raws.iter().map(|c| parse_vcard(c)).collect();
            let mut phones: Vec<String> = Vec::new();
            for card in &cards {
                for phone in &card.phones {
                    if !phones.contains(phone) {
                        phones.push(phone.clone());
                    }
                }
            }
            v["phones"] = serde_json::json!(phones);
            v["count"] = serde_json::json!(count);
            v["vcards"] = serde_json::json!(
                cards
                    .iter()
                    .map(|c| serde_json::json!({ "name": c.name, "phones": c.phones }))
                    .collect::<Vec<_>>()
            );
        }
        // T46: business display kinds (W2/T14 projection) carry their
        // header/footer/button labels in the display blob; surface
        // them so QML renders display-only cards (buttons disabled).
        "interactive" | "template" | "nativeflow" | "carousel" | "buttons" | "list" | "product"
        | "album" | "payment" => {
            if let Some(blob) = row.content_blob.as_deref() {
                if let Ok(dv) = serde_json::from_slice::<serde_json::Value>(blob) {
                    if let Some(h) = dv.get("header") {
                        v["header"] = h.clone();
                    }
                    if let Some(f) = dv.get("footer") {
                        v["footer"] = f.clone();
                    }
                    if let Some(b) = dv.get("buttons") {
                        v["buttons"] = b.clone();
                    }
                }
            }
        }
        _ => {}
    }
    if row.view_once {
        v["viewOnce"] = serde_json::json!(true);
        v["opened"] = serde_json::json!(row.body.is_empty() && row.media_id.is_none());
    }
    v.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const SECRET: [u8; 32] = [7u8; 32];

    // -- poll drafts ------------------------------------------------------

    #[test]
    fn poll_draft_validates_like_the_crate() {
        let ok = PollDraft {
            question: "Lunch?".into(),
            options: vec!["Sushi".into(), "Pizza".into()],
            selectable_count: 1,
        };
        assert_eq!(validate_poll(&ok), Ok(()));
        assert_eq!(
            validate_poll(&PollDraft {
                question: "  ".into(),
                ..ok.clone()
            }),
            Err(PollDraftError::BlankQuestion)
        );
        assert_eq!(
            validate_poll(&PollDraft {
                options: vec!["Only".into()],
                ..ok.clone()
            }),
            Err(PollDraftError::TooFewOptions)
        );
        assert_eq!(
            validate_poll(&PollDraft {
                options: (0..13).map(|i| format!("o{i}")).collect(),
                ..ok.clone()
            }),
            Err(PollDraftError::TooManyOptions)
        );
        assert_eq!(
            validate_poll(&PollDraft {
                options: vec!["A".into(), "  ".into()],
                ..ok.clone()
            }),
            Err(PollDraftError::BlankOption(1))
        );
        assert_eq!(
            validate_poll(&PollDraft {
                options: vec!["A".into(), "A".into()],
                ..ok.clone()
            }),
            Err(PollDraftError::DuplicateOption("A".into()))
        );
        assert_eq!(
            validate_poll(&PollDraft {
                selectable_count: 0,
                ..ok.clone()
            }),
            Err(PollDraftError::BadSelectableCount(0))
        );
        assert_eq!(
            validate_poll(&PollDraft {
                selectable_count: 3,
                ..ok.clone()
            }),
            Err(PollDraftError::BadSelectableCount(3))
        );
    }

    // -- create -> vote -> aggregate (mock: pure crypto round-trip) --------

    #[test]
    fn poll_create_vote_aggregate_round_trip() {
        let draft = PollDraft {
            question: "Lunch?".into(),
            options: vec!["Sushi".into(), "Pizza".into(), "Pasta".into()],
            selectable_count: 1,
        };
        assert_eq!(validate_poll(&draft), Ok(()));

        let creator = "chef@s.whatsapp.net";
        // Two voters seal their ballots under the creation secret.
        let (payload_a, iv_a) =
            seal_poll_vote(&SECRET, "POLL1", creator, "a@s.whatsapp.net", &["Pizza"])
                .expect("seal a");
        let (payload_b, iv_b) = seal_poll_vote(
            &SECRET,
            "POLL1",
            creator,
            "b@s.whatsapp.net",
            &["Sushi", "Pasta"],
        )
        .expect("seal b");

        // The tally side opens both votes and maps hashes back to options.
        let hash_of = |name: &str| poll_crypto::compute_option_hash(name).to_vec();
        let opened_a = open_poll_vote(
            &payload_a,
            &iv_a,
            &SECRET,
            "POLL1",
            creator,
            "a@s.whatsapp.net",
        )
        .expect("open a");
        assert_eq!(opened_a, vec![hash_of("Pizza")]);
        let opened_b = open_poll_vote(
            &payload_b,
            &iv_b,
            &SECRET,
            "POLL1",
            creator,
            "b@s.whatsapp.net",
        )
        .expect("open b");
        assert_eq!(opened_b, vec![hash_of("Sushi"), hash_of("Pasta")]);

        let to_indices = |hashes: Vec<Vec<u8>>| {
            hashes
                .into_iter()
                .filter_map(|h| draft.options.iter().position(|o| hash_of(o) == h))
                .collect::<Vec<_>>()
        };
        let counts = tally_ballots(
            draft.options.len(),
            &[
                ("a@s.whatsapp.net", to_indices(opened_a)),
                ("b@s.whatsapp.net", to_indices(opened_b)),
            ],
        );
        assert_eq!(counts, vec![1, 1, 1]);
    }

    #[test]
    fn tally_last_vote_wins_per_voter() {
        // Re-vote replaces the earlier ballot; unknown indices are ignored.
        let counts = tally_ballots(
            2,
            &[
                ("a", vec![0]),
                ("b", vec![1]),
                ("a", vec![1]),
                ("c", vec![9]),
            ],
        );
        assert_eq!(counts, vec![0, 2]);
    }

    #[test]
    fn vote_with_wrong_secret_fails() {
        let (payload, iv) = seal_poll_vote(
            &SECRET,
            "POLL1",
            "c@s.whatsapp.net",
            "a@s.whatsapp.net",
            &["X"],
        )
        .expect("seal");
        assert!(
            open_poll_vote(
                &payload,
                &iv,
                &[9u8; 32],
                "POLL1",
                "c@s.whatsapp.net",
                "a@s.whatsapp.net"
            )
            .is_err()
        );
    }

    // -- events ------------------------------------------------------------

    #[test]
    fn event_draft_requires_a_name() {
        assert_eq!(
            validate_event(&EventDraft {
                name: "  ".into(),
                ..Default::default()
            }),
            Err(EventDraftError::BlankName)
        );
        assert_eq!(
            validate_event(&EventDraft {
                name: "Launch".into(),
                ..Default::default()
            }),
            Ok(())
        );
    }

    // -- location / vcard ---------------------------------------------------

    #[test]
    fn maps_url_points_at_osm() {
        let url = maps_url(-23.5614, -46.6559);
        assert!(url.starts_with("https://www.openstreetmap.org/"));
        assert!(url.contains("-23.5614"));
        assert!(url.contains("-46.6559"));
    }

    #[test]
    fn vcard_name_and_phones() {
        let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada Lovelace\r\nTEL;TYPE=CELL:+55 11 90000-0000\r\nTEL;TYPE=WORK:+55 11 3000-0000\r\nEND:VCARD";
        assert_eq!(vcard_display_name(card), Some("Ada Lovelace".to_string()));
        assert_eq!(
            vcard_phones(card),
            vec![
                "+55 11 90000-0000".to_string(),
                "+55 11 3000-0000".to_string()
            ]
        );
        assert_eq!(vcard_display_name("BEGIN:VCARD\r\nEND:VCARD"), None);
        assert!(vcard_phones("BEGIN:VCARD\r\nEND:VCARD").is_empty());
    }

    // -- ephemeral ----------------------------------------------------------

    #[test]
    fn ephemeral_presets_validate() {
        assert!(is_valid_ephemeral_secs(0));
        for s in EPHEMERAL_PRESETS_SECS {
            assert!(is_valid_ephemeral_secs(*s));
        }
        assert!(!is_valid_ephemeral_secs(123));
        assert!(!is_valid_ephemeral_secs(-1));
    }

    // -- blobs --------------------------------------------------------------

    #[test]
    fn blobs_round_trip_and_tolerate_garbage() {
        let options = vec!["A".to_string(), "B".to_string()];
        assert_eq!(parse_poll_options(Some(&poll_blob(&options))), options);
        assert!(parse_poll_options(Some(b"nope")).is_empty());
        assert!(parse_poll_options(None).is_empty());

        let details = EventBlob {
            description: Some("Party".into()),
            start_ms: Some(1_700_000_000_000),
            end_ms: None,
            location_name: Some("Club".into()),
            join_link: None,
            message_secret: None,
            lat: None,
            lng: None,
            scheduled_call: None,
            extra_guests_allowed: None,
        };
        assert_eq!(parse_event_blob(Some(&event_blob(&details))), details);
        assert_eq!(parse_event_blob(Some(b"nope")), EventBlob::default());

        let loc = LocationBlob {
            lat: 1.5,
            lng: -2.5,
            name: Some("Here".into()),
            address: None,
        };
        assert_eq!(parse_location_blob(Some(&location_blob(&loc))), Some(loc));
        assert_eq!(parse_location_blob(Some(b"nope")), None);

        assert_eq!(
            parse_contact_blob(Some(&contact_blob(Some("VCARD"), 2))),
            (Some("VCARD".to_string()), 2)
        );
        assert_eq!(parse_contact_blob(Some(b"nope")), (None, 0));
    }

    // -- richData role payload --------------------------------------------

    const TEST_KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn rich_row(
        conn: &rusqlite::Connection,
        kind: &str,
        id: &str,
        body: &str,
        blob: Option<Vec<u8>>,
    ) -> crate::store::messages::MessageRow {
        let row = crate::store::messages::MessageRow {
            chat: "c@s.whatsapp.net".to_string(),
            id: id.to_string(),
            sender: "s@s.whatsapp.net".to_string(),
            ts: 1,
            kind: kind.to_string(),
            body: body.to_string(),
            content_blob: blob,
            ..Default::default()
        };
        crate::store::messages::upsert_message(conn, &row);
        row
    }

    #[test]
    fn rich_data_json_maps_votes_onto_options() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), TEST_KEY).unwrap();
        let row = rich_row(
            &conn,
            "poll",
            "p1",
            "Q?",
            Some(poll_blob(&["A".to_string(), "B".to_string()])),
        );
        crate::store::messages::record_poll_vote(
            &conn,
            "c@s.whatsapp.net",
            "p1",
            "v1",
            &option_hash_hex("A"),
            1,
        );
        crate::store::messages::record_poll_vote(&conn, "c@s.whatsapp.net", "p1", "v2", "", 2);
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &row)).expect("valid json");
        assert_eq!(v["type"], "poll");
        assert_eq!(v["options"], serde_json::json!(["A", "B"]));
        assert_eq!(v["counts"], serde_json::json!([1, 0]));
        assert_eq!(v["total"], 2);
    }

    #[test]
    fn rich_data_json_event_location_contact_viewonce() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), TEST_KEY).unwrap();

        let event = rich_row(
            &conn,
            "event",
            "e1",
            "Launch",
            Some(event_blob(&EventBlob {
                location_name: Some("Club".into()),
                ..Default::default()
            })),
        );
        crate::store::messages::record_event_response(
            &conn,
            "c@s.whatsapp.net",
            "e1",
            "a",
            "going",
            1,
        );
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &event)).expect("valid json");
        assert_eq!(v["locationName"], "Club");
        assert_eq!(v["going"], 1);
        assert_eq!(v["total"], 1);

        let loc = rich_row(
            &conn,
            "location",
            "l1",
            "MASP",
            Some(location_blob(&LocationBlob {
                lat: -23.5614,
                lng: -46.6559,
                name: Some("MASP".into()),
                address: Some("Av. Paulista".into()),
            })),
        );
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &loc)).expect("valid json");
        assert_eq!(v["lat"], -23.5614);
        assert!(v["mapsUrl"].as_str().unwrap().contains("openstreetmap.org"));
        assert_eq!(v["address"], "Av. Paulista");

        let card = rich_row(
            &conn,
            "contact",
            "c1",
            "Ada",
            Some(contact_blob(
                Some("BEGIN:VCARD\nFN:Ada\nTEL:+1\nEND:VCARD"),
                1,
            )),
        );
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &card)).expect("valid json");
        assert_eq!(v["phones"], serde_json::json!(["+1"]));
        assert_eq!(v["count"], 1);

        // View-once state merges onto the media kind; opened once cleared.
        let mut vo = rich_row(&conn, "image", "vo1", "", None);
        vo.view_once = true;
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &vo)).expect("valid json");
        assert_eq!(v["viewOnce"], true);
        assert_eq!(v["opened"], true);
        vo.body = "caption".to_string();
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &vo)).expect("valid json");
        assert_eq!(v["opened"], false);
    }

    /// F2a item 4: plain kinds take the early return — byte-identical to
    /// the `json!` path, no `Value` allocated.
    #[test]
    fn rich_data_json_plain_kinds_skip_the_value() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), TEST_KEY).unwrap();
        for kind in ["text", "image", "video", "audio", "document", "revoked"] {
            let row = rich_row(&conn, kind, "x", "hi", None);
            assert_eq!(
                rich_data_json(&conn, &row),
                format!("{{\"type\":\"{kind}\"}}")
            );
        }
        // A hostile kind never breaks JSON: it takes the escaping path.
        let row = rich_row(&conn, "te\"xt", "x", "hi", None);
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &row)).expect("valid json");
        assert_eq!(v["type"], "te\"xt");
    }

    // -- T25: sealed intake ----------------------------------------------

    #[test]
    fn sealed_ballot_from_third_party_opens_to_right_option() {
        let creator = "chef@s.whatsapp.net";
        let (payload, iv) =
            seal_poll_vote(&SECRET, "POLL1", creator, "b@s.whatsapp.net", &["Pizza"])
                .expect("seal third-party ballot");
        let hashes = open_poll_ballot(&payload, &iv, &SECRET, "POLL1", creator, "b@s.whatsapp.net")
            .expect("open sealed ballot");
        assert_eq!(hashes, vec![option_hash_hex("Pizza")]);
        assert_ne!(hashes, vec![option_hash_hex("Sushi")]);
    }

    #[test]
    fn sealed_event_response_opens_to_going() {
        let creator = "chef@s.whatsapp.net";
        let (payload, iv) =
            seal_event_response(&SECRET, "EV1", creator, "b@s.whatsapp.net", "going", None)
                .expect("seal rsvp");
        assert_eq!(
            open_event_response(&payload, &iv, &SECRET, "EV1", creator, "b@s.whatsapp.net")
                .expect("open rsvp"),
            "going"
        );
        assert!(
            open_event_response(&payload, &iv, &SECRET, "EV1", creator, "a@s.whatsapp.net")
                .is_err(),
            "wrong responder must not open"
        );
    }

    #[test]
    fn poll_and_sealed_blobs_round_trip_secret_and_payload() {
        let blob = poll_blob_with_secret(&["A".to_string()], &SECRET);
        assert_eq!(parse_poll_options(Some(&blob)), vec!["A".to_string()]);
        assert_eq!(poll_creation_secret(Some(&blob)), Some(SECRET.to_vec()));
        assert_eq!(
            poll_creation_secret(Some(&poll_blob(&["A".to_string()]))),
            None
        );
        assert_eq!(poll_creation_secret(Some(b"nope")), None);
        assert_eq!(poll_creation_secret(None), None);

        let sealed = sealed_poll_blob(b"pay", b"iv12");
        assert_eq!(
            parse_sealed_poll_blob(Some(&sealed)),
            Some((b"pay".to_vec(), b"iv12".to_vec()))
        );
        assert_eq!(parse_sealed_poll_blob(Some(b"nope")), None);
    }

    #[test]
    fn rich_data_carries_my_vote_and_my_response() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), TEST_KEY).unwrap();
        let poll = rich_row(
            &conn,
            "poll",
            "p1",
            "Q?",
            Some(poll_blob(&["A".to_string(), "B".to_string()])),
        );
        crate::store::messages::record_poll_vote(
            &conn,
            "c@s.whatsapp.net",
            "p1",
            "me@s.whatsapp.net",
            &option_hash_hex("B"),
            1,
        );
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json_for(&conn, &poll, "me@s.whatsapp.net"))
                .expect("valid json");
        assert_eq!(v["myVote"], serde_json::json!([1]));
        assert_eq!(v["counts"], serde_json::json!([0, 1]));

        let event = rich_row(
            &conn,
            "event",
            "e1",
            "Launch",
            Some(event_blob(&EventBlob::default())),
        );
        crate::store::messages::record_event_response(
            &conn,
            "c@s.whatsapp.net",
            "e1",
            "me@s.whatsapp.net",
            "going",
            1,
        );
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json_for(&conn, &event, "me@s.whatsapp.net"))
                .expect("valid json");
        assert_eq!(v["myResponse"], "going");
    }

    /// T25 end-to-end fold: a sealed third-party ballot signal row
    /// opens against the creation secret and counts on its option.
    #[test]
    fn sealed_ballot_signal_row_folds_onto_right_option() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), TEST_KEY).unwrap();
        let creator = "chef@s.whatsapp.net";
        let poll = rich_row(
            &conn,
            "poll",
            "POLL1",
            "Lunch?",
            Some(poll_blob_with_secret(
                &["Sushi".to_string(), "Pizza".to_string()],
                &SECRET,
            )),
        );
        // rich_row seeded sender s@...; repoint to the creator so the
        // fold derives creator addressing from the parent row.
        conn.execute(
            "UPDATE messages SET sender = ?1 WHERE id = 'POLL1'",
            [creator],
        )
        .unwrap();
        let mut poll = poll;
        poll.sender = creator.to_string();
        let (payload, iv) =
            seal_poll_vote(&SECRET, "POLL1", creator, "b@s.whatsapp.net", &["Pizza"])
                .expect("seal");
        crate::store::messages::upsert_message(
            &conn,
            &crate::store::messages::MessageRow {
                chat: "c@s.whatsapp.net".to_string(),
                id: "vote1".to_string(),
                sender: "b@s.whatsapp.net".to_string(),
                ts: 5,
                server_ts: 5,
                kind: "poll_vote".to_string(),
                body: "POLL1".to_string(),
                content_blob: Some(sealed_poll_blob(&payload, &iv)),
                ..Default::default()
            },
        );
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &poll)).expect("valid json");
        assert_eq!(v["counts"], serde_json::json!([0, 1]));
        assert_eq!(v["total"], 1);
    }

    // -- T26: vote / RSVP / create commands -------------------------------

    type VoteCall = (String, String, String, Vec<u8>, String);

    #[derive(Default)]
    struct FakeStructuredLink {
        votes: std::sync::Mutex<Vec<VoteCall>>,
        rsvps: std::sync::Mutex<Vec<(String, String, String, String)>>,
        creates: std::sync::Mutex<usize>,
        fail: std::sync::Mutex<bool>,
    }

    #[async_trait::async_trait]
    impl crate::backend::actor::LinkDriver for FakeStructuredLink {
        async fn start(
            &self,
            _p: &crate::backend::accounts::AccountPaths,
            _k: &crate::backend::keystore::DbKey,
            _m: Option<crate::backend::messages::PairMode>,
            _e: tokio::sync::mpsc::UnboundedSender<crate::backend::messages::DomainEvent>,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn fetch_history(
            &self,
            _c: String,
            _o: String,
            _f: bool,
            _t: i64,
            _n: i32,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn logout(&self) -> Result<(), String> {
            Ok(())
        }
        async fn stop(&self) {}
        async fn poll_vote(
            &self,
            chat: String,
            poll_id: String,
            creator: String,
            secret: Vec<u8>,
            option: String,
        ) -> Result<(), String> {
            self.votes
                .lock()
                .unwrap()
                .push((chat, poll_id, creator, secret, option));
            if *self.fail.lock().unwrap() {
                return Err("link down".to_string());
            }
            Ok(())
        }
        async fn event_respond(
            &self,
            chat: String,
            event_id: String,
            _creator: String,
            _secret: Vec<u8>,
            response: String,
            _extra: Option<i32>,
        ) -> Result<(), String> {
            self.rsvps
                .lock()
                .unwrap()
                .push((chat, event_id, response.clone(), response));
            if *self.fail.lock().unwrap() {
                return Err("link down".to_string());
            }
            Ok(())
        }
        async fn create_poll(
            &self,
            _chat: String,
            _q: String,
            _o: Vec<String>,
            _s: u32,
        ) -> Result<(String, Vec<u8>), String> {
            *self.creates.lock().unwrap() += 1;
            Ok(("NEWPOLL".to_string(), SECRET.to_vec()))
        }
        async fn create_event(
            &self,
            _chat: String,
            _d: EventDraft,
        ) -> Result<(String, Vec<u8>), String> {
            *self.creates.lock().unwrap() += 1;
            Ok(("NEWEVT".to_string(), SECRET.to_vec()))
        }
    }

    fn structured_deps(
        link: std::sync::Arc<FakeStructuredLink>,
    ) -> (tempfile::TempDir, StructuredDeps, rusqlite::Connection) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let db: crate::backend::messages::history::SharedDb = std::sync::Arc::new(
            std::sync::Mutex::new(crate::store::open_p1(&path, TEST_KEY).unwrap()),
        );
        let conn = crate::store::open_p1(&path, TEST_KEY).unwrap();
        let deps = StructuredDeps {
            db,
            link: link as std::sync::Arc<dyn crate::backend::actor::LinkDriver>,
            own_id: "me@s.whatsapp.net".to_string(),
        };
        (dir, deps, conn)
    }

    fn seed_poll(conn: &rusqlite::Connection) {
        crate::store::messages::upsert_message(
            conn,
            &crate::store::messages::MessageRow {
                chat: "c@s.whatsapp.net".to_string(),
                id: "POLL1".to_string(),
                sender: "chef@s.whatsapp.net".to_string(),
                ts: 1,
                kind: "poll".to_string(),
                body: "Lunch?".to_string(),
                content_blob: Some(poll_blob_with_secret(
                    &["Sushi".to_string(), "Pizza".to_string()],
                    &SECRET,
                )),
                status: "sent".to_string(),
                ..Default::default()
            },
        );
    }

    fn seed_event(conn: &rusqlite::Connection) {
        crate::store::messages::upsert_message(
            conn,
            &crate::store::messages::MessageRow {
                chat: "c@s.whatsapp.net".to_string(),
                id: "EV1".to_string(),
                sender: "chef@s.whatsapp.net".to_string(),
                ts: 1,
                kind: "event".to_string(),
                body: "Launch".to_string(),
                content_blob: Some(event_blob(&EventBlob {
                    message_secret: Some(bytes_to_hex(&SECRET)),
                    ..Default::default()
                })),
                status: "sent".to_string(),
                ..Default::default()
            },
        );
    }

    #[tokio::test]
    async fn vote_poll_records_hash_and_calls_link_once() {
        let link = Arc::new(FakeStructuredLink::default());
        let (_dir, deps, conn) = structured_deps(link.clone());
        seed_poll(&conn);
        vote_poll(&deps, "c@s.whatsapp.net", "POLL1", "Pizza")
            .await
            .expect("vote");
        let votes = link.votes.lock().unwrap();
        assert_eq!(votes.len(), 1);
        assert_eq!(votes[0].4, "Pizza");
        assert_eq!(votes[0].3, SECRET.to_vec());
        drop(votes);
        assert_eq!(
            crate::store::messages::poll_vote_of(
                &conn,
                "c@s.whatsapp.net",
                "POLL1",
                "me@s.whatsapp.net"
            ),
            Some(option_hash_hex("Pizza"))
        );
    }

    #[tokio::test]
    async fn vote_poll_unknown_option_never_calls_link() {
        let link = Arc::new(FakeStructuredLink::default());
        let (_dir, deps, conn) = structured_deps(link.clone());
        seed_poll(&conn);
        assert!(
            vote_poll(&deps, "c@s.whatsapp.net", "POLL1", "Burger")
                .await
                .is_err()
        );
        assert!(link.votes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn vote_poll_link_failure_rolls_back_to_previous_ballot() {
        let link = Arc::new(FakeStructuredLink::default());
        let (_dir, deps, conn) = structured_deps(link.clone());
        seed_poll(&conn);
        crate::store::messages::record_poll_vote(
            &conn,
            "c@s.whatsapp.net",
            "POLL1",
            "me@s.whatsapp.net",
            &option_hash_hex("Sushi"),
            1,
        );
        *link.fail.lock().unwrap() = true;
        assert!(
            vote_poll(&deps, "c@s.whatsapp.net", "POLL1", "Pizza")
                .await
                .is_err()
        );
        assert_eq!(
            crate::store::messages::poll_vote_of(
                &conn,
                "c@s.whatsapp.net",
                "POLL1",
                "me@s.whatsapp.net"
            ),
            Some(option_hash_hex("Sushi"))
        );
    }

    #[tokio::test]
    async fn respond_event_records_then_rolls_back_on_failure() {
        let link = Arc::new(FakeStructuredLink::default());
        let (_dir, deps, conn) = structured_deps(link.clone());
        seed_event(&conn);
        respond_event(&deps, "c@s.whatsapp.net", "EV1", "going", None)
            .await
            .expect("rsvp");
        assert_eq!(
            crate::store::messages::event_response_of(
                &conn,
                "c@s.whatsapp.net",
                "EV1",
                "me@s.whatsapp.net"
            ),
            Some("going".to_string())
        );
        *link.fail.lock().unwrap() = true;
        assert!(
            respond_event(&deps, "c@s.whatsapp.net", "EV1", "maybe", None)
                .await
                .is_err()
        );
        assert_eq!(
            crate::store::messages::event_response_of(
                &conn,
                "c@s.whatsapp.net",
                "EV1",
                "me@s.whatsapp.net"
            ),
            Some("going".to_string())
        );
        assert!(
            respond_event(&deps, "c@s.whatsapp.net", "EV1", "bogus", None)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn create_poll_validates_before_link_and_stores_secret() {
        let link = Arc::new(FakeStructuredLink::default());
        let (_dir, deps, conn) = structured_deps(link.clone());
        let bad = PollDraft {
            question: " ".to_string(),
            options: vec!["A".to_string()],
            selectable_count: 1,
        };
        assert!(create_poll(&deps, "c@s.whatsapp.net", &bad).await.is_err());
        assert_eq!(*link.creates.lock().unwrap(), 0);
        let good = PollDraft {
            question: "Lunch?".to_string(),
            options: vec!["Sushi".to_string(), "Pizza".to_string()],
            selectable_count: 1,
        };
        let id = create_poll(&deps, "c@s.whatsapp.net", &good)
            .await
            .expect("create");
        assert_eq!(id, "NEWPOLL");
        let row = crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "NEWPOLL")
            .expect("stored poll row");
        assert_eq!(row.kind, "poll");
        assert_eq!(
            poll_creation_secret(row.content_blob.as_deref()),
            Some(SECRET.to_vec())
        );
        // (T27 tests appended at end of this module.)
        assert!(
            create_event(
                &deps,
                "c@s.whatsapp.net",
                &EventDraft {
                    name: "  ".to_string(),
                    ..Default::default()
                }
            )
            .await
            .is_err()
        );
        assert_eq!(*link.creates.lock().unwrap(), 1);
    }

    // -- T27: full vCard parser (WN contacts_text cases adapted) -----------

    #[test]
    fn vcard_quoted_printable_names_decode() {
        for (card, expected) in [
            (
                "FN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Jos=C3=A9",
                "José",
            ),
            (
                "FN;encoding=quoted-printable;charset=utf-8:Jos=C3=\n=A9",
                "José",
            ),
            (
                "FN;CHARSET=ISO-8859-1;ENCODING=QUOTED-PRINTABLE:Andr=E9",
                "André",
            ),
            (
                "N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Example;Jos=C3=A9;;;",
                "José Example",
            ),
            ("FN;ENCODING=QUOTED-PRINTABLE:Malformed=ZZ", "Malformed=ZZ"),
        ] {
            assert_eq!(
                parse_vcard(card).name.as_deref(),
                Some(expected),
                "card: {card}"
            );
        }
    }

    #[test]
    fn vcard_folding_item_tel_dedupe_and_escapes() {
        let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Example\\, Contact\r\nitem1.TEL;waid=559900000001:+55 99 0000-\r\n 0001\r\nTEL;VALUE=uri:tel:+55 99 0000-0001\r\nEND:VCARD";
        let parsed = parse_vcard(card);
        assert_eq!(parsed.name.as_deref(), Some("Example, Contact"));
        assert_eq!(parsed.phones, vec!["+55 99 0000-0001".to_string()]);
        // Legacy helpers agree on the simple cases.
        assert_eq!(
            vcard_display_name(card).as_deref(),
            Some("Example, Contact")
        );
    }

    #[test]
    fn vcard_multiple_cards_round_trip_in_blob() {
        let cards = vec![
            "BEGIN:VCARD\nN:Family\\;Name;Given;;;\nTEL:+559900000001\nEND:VCARD".to_string(),
            "BEGIN:VCARD\nFN:Second\nTEL:+559900000002\nEND:VCARD".to_string(),
        ];
        assert_eq!(
            parse_vcard(&cards[0]).name.as_deref(),
            Some("Given Family;Name")
        );
        let blob = contact_blob_vcards(&cards);
        assert_eq!(parse_contact_vcards(Some(&blob)), cards);
        // Legacy single-card view still works off the multi blob.
        let (first, count) = parse_contact_blob(Some(&blob));
        assert_eq!(first.as_deref(), Some(cards[0].as_str()));
        assert_eq!(count, 2);
    }

    #[test]
    fn rich_data_contact_lists_every_card() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), TEST_KEY).unwrap();
        let row = rich_row(
            &conn,
            "contact",
            "c2",
            "Ada",
            Some(contact_blob_vcards(&[
                "BEGIN:VCARD\nFN:Ada\nTEL:+1\nEND:VCARD".to_string(),
                "BEGIN:VCARD\nFN:Bob\nTEL:+2\nEND:VCARD".to_string(),
            ])),
        );
        let v: serde_json::Value =
            serde_json::from_str(&rich_data_json(&conn, &row)).expect("valid json");
        assert_eq!(v["count"], 2);
        assert_eq!(v["phones"], serde_json::json!(["+1", "+2"]));
        assert_eq!(v["vcards"][0]["name"], "Ada");
        assert_eq!(v["vcards"][1]["phones"], serde_json::json!(["+2"]));
    }
}
