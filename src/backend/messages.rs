// SPDX-License-Identifier: GPL-3.0-or-later
//! Commands (bridge → backend) and domain events (backend → bridge), plus the hub joining them.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::mpsc;

// L1b translation + history-intake modules. They are declared here — not in
// `backend/mod.rs`, which no lot owns — via explicit `#[path]`, so creating
// `src/backend/translate.rs` (Task 4) and `src/backend/history.rs` (Task 5)
// needs no other file: `crate::backend::messages::{translate, history}`.
#[path = "chat_actions.rs"]
pub mod chat_actions;
#[path = "groups.rs"]
pub mod groups;
#[path = "history.rs"]
pub mod history;
#[path = "message_ops.rs"]
pub mod message_ops;
#[path = "translate.rs"]
pub mod translate;

#[derive(Debug, Clone, PartialEq)]
pub enum PairMode {
    Qr,
    /// `phone` is digits only, normalised by the bridge.
    Code {
        phone: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    StartPairing(PairMode),
    /// Re-run startup: resume the paired active account after a resume-path
    /// failure (e.g. keystore down at relaunch). Ignored while the link runs.
    Retry,
    /// W3/T18: manually reconnect the live session (pause + resume the
    /// crate client) without recreating it. Vetoed after a retained
    /// server logout — the account must be paired again (WN
    /// `ReconnectSession` refusal).
    ReconnectSession,
    Logout,
    Shutdown,
    /// L1b: queue a text send (executed by the L1f send path; the result
    /// returns on the delta path as `ModelDelta::SendResult`).
    SendText {
        req_id: u64,
        chat: String,
        body: String,
        quoted_id: Option<String>,
        /// T49: wire `ContextInfo.mentionedJid` list (group @mentions
        /// picked in the composer); empty for plain sends.
        mentioned_jids: Vec<String>,
    },
    /// T49: send a recorded voice note (16 kHz mono PCM WAV at
    /// `path`): the actor decodes + encodes via `record.rs`, uploads
    /// the Opus bytes and sends as PTT with waveform metadata.
    SendVoiceNote {
        req_id: u64,
        chat: String,
        path: String,
    },
    /// Ask the phone for older history of `chat` via PDO
    /// (`Client::fetch_message_history`): the answer arrives later as
    /// ordinary `HistorySync` events through the existing import path.
    /// Sent by `MessageModel.loadOlder` when the local DB has nothing older.
    FetchOlderHistory {
        chat: String,
        oldest_msg_id: String,
        from_me: bool,
        ts_ms: i64,
        count: i32,
    },
    /// L1b: mark `chat` read up to `up_to_ts` (executed by the L1f send path).
    MarkRead {
        chat: String,
        up_to_ts: i64,
    },
    /// L1b: subscribe presence for `chat` (executed by the L1f send path).
    SubscribePresence {
        chat: String,
    },
    /// W3/T19: typing-out for `chat` — `true` sends composing (the actor
    /// auto-sends paused after 2.5 s without renewal), `false` sends
    /// paused now. Caller is the composer (Task 48).
    SetTyping {
        chat: String,
        typing: bool,
    },
    /// W3/T19: the user actually played voice note `msg_id` in `chat`:
    /// emit the played receipt exactly once (view-once excluded, D9;
    /// offline plays persist pending until a later play sends them).
    MarkAsPlayed {
        chat: String,
        msg_id: String,
    },
    /// P2-1: fetch `media_id` into the encrypted cache (auto or on-demand).
    /// Reuploads via the phone when the CDN copy expired; progress arrives
    /// as `ModelDelta::MediaProgress`, completion as `MediaReady`.
    DownloadMedia {
        media_id: String,
    },
    /// T23: cancel the in-flight download of `media_id` (token-checked
    /// by the counting transport; no-op when nothing is in flight).
    CancelMediaTransfer {
        media_id: String,
    },
    /// P2-1: upload a local file for sending. `path` is a filesystem path
    /// (picked in QML), `kind` the timeline kind, `mime` its content type.
    /// Indexes the CDN coordinates + an encrypted local copy; the actual
    /// message send lands with the send path. Correlated by `req_id`.
    UploadMedia {
        req_id: u64,
        path: String,
        kind: String,
        mime: String,
    },
    /// M-C1 (F5a): upload `path` and send it as a media message to `chat`
    /// in one command (the UploadMedia indexing step plus the send path):
    /// stat+cap, upload, optimistic pending row, proto send, id adoption.
    /// `caption` rides the media proto (image/video/document). Correlated
    /// by `req_id` as `SendResult` on the delta path.
    SendMedia {
        req_id: u64,
        chat: String,
        path: String,
        kind: String,
        mime: String,
        caption: String,
        /// T21: send as view-once (image/video/audio proto flag).
        view_once: bool,
    },
    /// M-C1 (F5a): open the view-once row `(chat, msg_id)` exactly once;
    /// the store clears body/media so the timeline re-renders the opened
    /// placeholder off the resulting `MessageChanged`.
    ConsumeViewOnce {
        chat: String,
        msg_id: String,
    },
    /// M-C1 (F5a): re-send a `failed` outbound row: stored text body/quoted
    /// take the text path again, stored media coordinates take the media
    /// path again — always under a fresh `pending-{req_id}` row. An
    /// explicit error surfaces when the row is gone or not `failed`.
    RetryMessage {
        chat: String,
        msg_id: String,
    },
    /// Task 13: archive/unarchive `chat` via the crate `chat_actions` facade.
    ArchiveChat {
        chat: String,
        archived: bool,
    },
    /// Task 13: pin/unpin `chat` via the crate `chat_actions` facade.
    PinChat {
        chat: String,
        pinned: bool,
    },
    /// Task 13: mute `chat` until `until_secs` (epoch seconds; `None` =
    /// indefinite) via the crate `chat_actions` facade.
    MuteChat {
        chat: String,
        until_secs: Option<i64>,
    },
    /// Task 13: unmute `chat` via the crate `chat_actions` facade.
    UnmuteChat {
        chat: String,
    },
    /// Task 13: lock/unlock `chat` via the crate `chat_actions` facade.
    LockChat {
        chat: String,
        locked: bool,
    },
    /// Task 13: mark `chat` read/unread across devices via the crate
    /// `chat_actions` facade (distinct from receipt-based `MarkRead`).
    MarkChatRead {
        chat: String,
        read: bool,
    },
    /// Task 13: delete `chat` via the crate `chat_actions` facade.
    DeleteChat {
        chat: String,
    },
    /// Task 13: clear `chat` messages (keep the row) via the crate facade.
    ClearChat {
        chat: String,
    },
    /// Task 19: edit our own message `target_id` in `chat` to `body`.
    EditMessage {
        req_id: u64,
        chat: String,
        target_id: String,
        body: String,
    },
    /// Task 19: revoke (delete for everyone) `target_id` in `chat`. Own
    /// messages use a sender revoke; others need group admin rights.
    RevokeMessage {
        chat: String,
        target_id: String,
    },
    /// Task 19: delete `target_id` in `chat` for me only (app-state echo
    /// converges linked devices).
    DeleteMessageForMe {
        chat: String,
        target_id: String,
    },
    /// Task 19: react to `target_id` in `chat` with `emoji` (empty removes
    /// our reaction).
    ReactToMessage {
        chat: String,
        target_id: String,
        emoji: String,
    },
    /// Task 19: forward `target_id` from `from_chat` to `to_chat` as a new
    /// text message carrying its body (media blobs are not re-uploaded).
    ForwardMessage {
        req_id: u64,
        to_chat: String,
        from_chat: String,
        target_id: String,
    },
    /// Task 19: star (`starred: true`) or unstar `target_id` in `chat`.
    StarMessage {
        chat: String,
        target_id: String,
        starred: bool,
    },
    /// Task 21: create a group with `subject` and `participants` (JIDs).
    CreateGroup {
        subject: String,
        participants: Vec<String>,
    },
    /// Task 21: one membership/metadata mutation on a group.
    GroupMutate {
        chat: String,
        mutation: groups::GroupMutation,
    },
    /// Task 21: fetch the invite link for `chat` (answer arrives as
    /// `ModelDelta::InviteLink`).
    FetchInviteLink {
        chat: String,
        /// T29: ask the server to rotate the invite code.
        reset: bool,
    },
    /// Task 21: join a group by invite code (or full link; the code is
    /// extracted).
    JoinGroup {
        code: String,
    },
    // Task 22 (wave-4 core): status / newsletters / contacts / profile /
    // privacy / labels / scheduled / business / bots / settings-sync.
    // Handled by the per-domain backend stubs until their own lots land.
    PostStatusText {
        req_id: u64,
        body: String,
        background_argb: u32,
        font: i32,
        privacy: String,
    },
    PostStatusImage {
        req_id: u64,
        media_id: String,
        caption: String,
        privacy: String,
    },
    PostStatusVideo {
        req_id: u64,
        media_id: String,
        caption: String,
        privacy: String,
    },
    RevokeStatus {
        req_id: u64,
        status_id: String,
    },
    SetStatusPrivacy {
        req_id: u64,
        privacy: String,
    },
    SetStatusMute {
        jid: String,
        muted: bool,
    },
    FollowNewsletter {
        req_id: u64,
        jid: String,
    },
    UnfollowNewsletter {
        jid: String,
    },
    RefreshNewsletters {
        req_id: u64,
    },
    LoadNewsletterMessages {
        jid: String,
        before_ts_ms: i64,
        count: i32,
    },
    SendNewsletterReaction {
        jid: String,
        msg_id: String,
        emoji: String,
    },
    CreateNewsletter {
        req_id: u64,
        name: String,
        description: String,
    },
    UpdateNewsletter {
        req_id: u64,
        jid: String,
        name: String,
        description: String,
    },
    SearchContacts {
        req_id: u64,
        query: String,
    },
    SetSelfName {
        req_id: u64,
        name: String,
    },
    SetSelfAbout {
        req_id: u64,
        about: String,
    },
    SetSelfPhoto {
        req_id: u64,
        path: String,
    },
    RemoveSelfPhoto {
        req_id: u64,
    },
    SecurityCode {
        jid: String,
    },
    BlockUser {
        req_id: u64,
        jid: String,
    },
    UnblockUser {
        jid: String,
    },
    RefreshBlocklist {
        req_id: u64,
    },
    SetPrivacy {
        req_id: u64,
        category: String,
        value: String,
    },
    RefreshPrivacy {
        req_id: u64,
    },
    CreateLabel {
        req_id: u64,
        id: String,
        name: String,
        color: String,
    },
    DeleteLabel {
        label_id: String,
    },
    ApplyChatLabels {
        jid: String,
        label_ids: Vec<String>,
    },
    SetQuickReply {
        id: String,
        shortcut: String,
        body: String,
    },
    DeleteQuickReply {
        id: String,
    },
    ScheduleMessage {
        req_id: u64,
        chat: String,
        body: String,
        quoted_id: Option<String>,
        due_ts_ms: i64,
    },
    CancelScheduled {
        id: String,
    },
    ReportSpam {
        req_id: u64,
        jid: String,
    },
    RefreshBots {
        req_id: u64,
    },
    FetchBusinessProfile {
        jid: String,
    },
    FetchCatalog {
        jid: String,
        after: String,
    },
    FetchOrder {
        chat: String,
        msg_id: String,
    },
    SetLinkPreviewsDisabled {
        disabled: bool,
    },
    /// T39/W5: cast one poll ballot (structured backend owns the
    /// optimistic record + rollback).
    VotePoll {
        chat: String,
        poll_id: String,
        option: String,
    },
    /// T39/W5: RSVP to an event (`going`/`maybe`/`declined`).
    RespondEvent {
        chat: String,
        event_id: String,
        response: String,
        extra_guests: Option<i32>,
    },
    /// T39/W5: create a poll in `chat`.
    CreatePoll {
        chat: String,
        question: String,
        options: Vec<String>,
        selectable_count: u32,
    },
    /// T39/W5: create an event in `chat`.
    CreateEvent {
        chat: String,
        name: String,
        description: Option<String>,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        location_name: Option<String>,
        join_link: Option<String>,
        lat: Option<f64>,
        lng: Option<f64>,
        scheduled_call: Option<bool>,
        extra_guests_allowed: Option<bool>,
    },
    /// T39/W5: send a static location card.
    SendLocation {
        req_id: u64,
        chat: String,
        lat: f64,
        lng: f64,
        name: String,
        address: String,
    },
    /// T40: place a 1:1 call (audio, or video-kind signaling).
    PlaceCall {
        peer: String,
        video: bool,
    },
    /// T40: answer a ringing call.
    AcceptCall {
        call_id: String,
    },
    /// T40: refuse a ringing call.
    DeclineCall {
        call_id: String,
    },
    /// T40: hang up (writes the conversation log row when possible).
    EndCall {
        call_id: String,
    },
    /// T40: mute/unmute the microphone of a live call.
    SetCallMuted {
        call_id: String,
        muted: bool,
    },
    /// T39: pin/unpin one message in `chat`.
    PinMessage {
        chat: String,
        target_id: String,
        pinned: bool,
    },
}

/// Correlated result for a `Command` that carries a `req_id` (L1f execution).
#[derive(Debug, Clone, PartialEq)]
pub struct CommandResult {
    pub req_id: u64,
    pub result: Result<(), ErrorCode>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ErrorCode {
    Keystore,
    Storage,
    Link,
    AlreadyRunning,
    /// Surfaced internal condition: a dropped full mailbox, or a valid
    /// command whose execution lands in a later lot (L1f). Never silent.
    Internal,
    /// Task 22: a wave-4 command whose backend lot has not landed yet
    /// (the per-domain stubs answer this explicitly, never silently).
    Unsupported,
}

impl ErrorCode {
    /// Whether retrying the failed operation can plausibly succeed
    /// (W3/T18): network/link failures are transient; disk, keystore and
    /// unsupported faults are not fixed by asking again.
    pub fn retryable(&self) -> bool {
        matches!(self, ErrorCode::Link)
    }
}

/// What the intake must do with one inbound payload (Task 19): fresh
/// traffic inserts; edits/revokes/reactions apply to the named target;
/// `Drop` names nothing (a target-less edit/reaction) and skips the store.
#[derive(Debug, Clone, PartialEq)]
pub enum ReceivedOp {
    Insert,
    Edit { target_id: String },
    Revoke { target_id: String },
    React { target_id: String, emoji: String },
    Drop,
}

/// One inbound chat message, translated to plain data (Task 4).
#[derive(Debug, Clone, PartialEq)]
pub struct ReceivedMessage {
    pub chat: String,
    pub msg_id: String,
    pub sender: String,
    pub from_me: bool,
    pub ts: i64,
    pub kind: String,
    pub body: String,
    pub media_id: Option<String>,
    /// Quoted (replied-to) stanza id from `ContextInfo`, if the message is a
    /// reply (Task 19). The chat is implied: quotes always target the same chat.
    pub quoted_id: Option<String>,
    /// The sender's `notify` display name (`MessageInfo.push_name`); used to
    /// fill an empty DM chat name. Empty when the stanza carried none.
    pub push_name: String,
    /// View-once marker (Task 20): the row renders the open-once
    /// placeholder. Carried so the actor backstop persists the same row the
    /// hook would have committed.
    pub view_once: bool,
    /// Mention-of-me flag (W2/T13, D10): the single origin computed in
    /// `translate` from the wire `mentionedJid` list against the account's
    /// own JID forms. Counting (`unread_mention`) happens regardless of
    /// mute/archive state; the plain (no-own-known) translation path
    /// leaves it `false`.
    pub is_mention: bool,
    /// Structured rich payload (Task 20 poll/event/location/contact blob).
    /// Carried so the actor backstop persists the same row the hook would
    /// have committed.
    pub content_blob: Option<Vec<u8>>,
    /// Task 19: insert or in-place application (see [`ReceivedOp`]).
    pub op: ReceivedOp,
}

/// How long a typing/recording notice is trusted without renewal (W2/T10,
/// D10): clients re-send while composing, so the TTL only has to outlive
/// the gap between notices — a missing `paused` can never wedge the UI.
pub const TYPING_TTL_SECS: i64 = 10;

/// What a peer is composing (W2/T10, D10). Recording is its own kind: it
/// must never be flattened into text typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypingKind {
    #[default]
    Text,
    Audio,
}

impl TypingKind {
    /// Verb for one participant (`"typing"` / `"recording audio"`).
    pub fn verb(self) -> &'static str {
        match self {
            Self::Text => "typing",
            Self::Audio => "recording audio",
        }
    }
}

/// The single typing/presence shape every consumer reads (W2/T10, D10):
/// chat + sender + display name + kind + expiry (epoch seconds). The list,
/// timeline and notifier all consume this one struct — no parallel shapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypingState {
    pub chat: String,
    pub sender: String,
    pub name: String,
    pub kind: TypingKind,
    pub expires: i64,
}

impl TypingState {
    /// A fresh notice at `now` (epoch seconds), expiring one TTL later.
    pub fn new(
        chat: impl Into<String>,
        sender: impl Into<String>,
        name: impl Into<String>,
        kind: TypingKind,
        now: i64,
    ) -> Self {
        Self {
            chat: chat.into(),
            sender: sender.into(),
            name: name.into(),
            kind,
            expires: now + TYPING_TTL_SECS,
        }
    }

    /// Whether the notice is still trusted at `now`.
    pub fn is_live(&self, now: i64) -> bool {
        self.expires > now
    }
}

/// Live typing state for every chat (W2/T10, WN `PresenceRegistry`): keyed
/// by `(chat, sender)` so a renewed notice replaces — never duplicates —
/// the sender, and every read filters by deadline. Owned by the front
/// end; never persisted.
#[derive(Debug, Default)]
pub struct TypingRegistry {
    states: HashMap<(String, String), TypingState>,
}

impl TypingRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record (or renew) `sender` composing `kind` in `chat` at `now`.
    pub fn record(
        &mut self,
        chat: &str,
        sender: &str,
        name: &str,
        kind: TypingKind,
        now: i64,
    ) -> TypingState {
        let state = TypingState::new(chat, sender, name, kind, now);
        self.states
            .insert((chat.to_string(), sender.to_string()), state.clone());
        state
    }

    /// Store an already-built state (e.g. one carried by an event).
    pub fn apply(&mut self, state: TypingState) {
        self.states
            .insert((state.chat.clone(), state.sender.clone()), state);
    }

    /// Forget `sender` in `chat` (explicit `paused`); `true` when present.
    pub fn clear(&mut self, chat: &str, sender: &str) -> bool {
        self.states
            .remove(&(chat.to_string(), sender.to_string()))
            .is_some()
    }

    /// A message from `sender` in `chat` landed: composing ends more
    /// reliably here than via a later `paused`. `true` when present.
    pub fn clear_on_message(&mut self, chat: &str, sender: &str) -> bool {
        self.clear(chat, sender)
    }

    /// Drop expired entries at `now`; `true` when anything was removed so
    /// the caller can redraw.
    pub fn prune(&mut self, now: i64) -> bool {
        let before = self.states.len();
        self.states.retain(|_, state| state.is_live(now));
        self.states.len() != before
    }

    /// Who is composing in `chat` right now, sorted by name (stable order
    /// for re-renders). Expired entries are filtered, never returned.
    pub fn active(&self, chat: &str, now: i64) -> Vec<TypingState> {
        let mut live: Vec<TypingState> = self
            .states
            .values()
            .filter(|state| state.chat == chat && state.is_live(now))
            .cloned()
            .collect();
        live.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.sender.cmp(&b.sender)));
        live
    }

    /// Whether anyone is still within their deadline at `now`.
    pub fn has_typing(&self, now: i64) -> bool {
        self.states.values().any(|state| state.is_live(now))
    }
}

/// One system timeline row, translated to plain data (Task 21): the stable
/// id plus the rendered body for one group notification.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupSystemRow {
    pub id: String,
    pub sender: String,
    pub ts: i64,
    pub body: String,
}

/// Translated group notification payload (Task 21, P4-1): the metadata,
/// membership and timeline artifacts of one `GroupUpdate`, all plain data.
/// Computed purely in `translate`; applied idempotently by `history` intake.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GroupUpdateParts {
    pub subject: Option<String>,
    /// `Some(Some)` = set, `Some(None)` = deleted, `None` = no change.
    pub description: Option<Option<String>>,
    pub announce: Option<bool>,
    pub locked: Option<bool>,
    /// Membership-approval mode (`"on"`/`"off"`), when changed.
    pub approval: Option<String>,
    /// Member-add mode (`"admin_add"`/`"all_member_add"`), when changed.
    pub add_mode: Option<String>,
    /// Disappearing-messages timer in seconds (`0` = off), when an
    /// `Ephemeral` group action changed it (W2/T11). Applied to
    /// `chats.ephemeral_secs` by the history intake.
    pub ephemeral_secs: Option<i64>,
    /// Members to insert or refresh: `(member JID, role)`.
    pub upsert_members: Vec<(String, String)>,
    /// Members to drop.
    pub remove_members: Vec<String>,
    /// Timeline row for this notification, when it renders one.
    pub system: Option<GroupSystemRow>,
}

/// Notification title/body for a mention (W3/T19): the single payload
/// shape the notifier (Task 33) consumes from the T13 `is_mention` flag.
#[derive(Debug, Clone, PartialEq)]
pub struct MentionPayload {
    pub title: String,
    pub body: String,
}

/// Build the mention notification payload for `msg`, or `None` when the
/// message is not a mention of this account (W3/T19; mirrors the WN
/// `mentions` title/body construction without its daemon plumbing).
pub fn mention_payload(msg: &ReceivedMessage) -> Option<MentionPayload> {
    if !msg.is_mention || msg.from_me {
        return None;
    }
    let title = if msg.push_name.trim().is_empty() {
        msg.sender.clone()
    } else {
        msg.push_name.clone()
    };
    // Bounded, char-boundary-safe preview.
    let mut body = msg.body.trim().to_string();
    if body.chars().count() > 160 {
        body = body.chars().take(159).collect::<String>() + "…";
    }
    Some(MentionPayload { title, body })
}

/// One receipt mark, translated to plain data (Task 4).
#[derive(Debug, Clone, PartialEq)]
pub struct ReceiptMark {
    pub chat: String,
    pub msg_id: String,
    pub participant: String,
    pub kind: String,
    pub ts: i64,
}

/// Coalesced model updates for the bridge (Qt) side (L1b; rendered by L1c).
#[derive(Debug, Clone, PartialEq)]
pub enum ModelDelta {
    ChatUpserted {
        jid: String,
    },
    /// A profile picture finished caching for `jid` (Task 5): the models
    /// re-read the row (new `avatarUrl`) exactly like a chat upsert.
    AvatarChanged {
        jid: String,
    },
    MessagesInserted {
        chat: String,
        rows: usize,
    },
    ReceiptChanged {
        chat: String,
    },
    PresenceChanged {
        chat: String,
    },
    SendResult {
        req_id: u64,
        error: Option<ErrorCode>,
    },
    /// P2-1: `received`/`total` plaintext bytes for `media_id` (in-flight).
    MediaProgress {
        media_id: String,
        received: u64,
        total: u64,
    },
    /// P2-1: `media_id` finished caching; models re-read the row (new
    /// `mediaUrl`/thumbnail) exactly like a chat upsert.
    MediaReady {
        media_id: String,
    },
    /// Task 19: one message row in `chat` mutated in place (edit, revoke,
    /// reaction, star, delete-for-me); models re-read that row (or drop it
    /// when the store no longer holds it) instead of planning a head window.
    MessageChanged {
        chat: String,
        msg_id: String,
    },
    /// Task 21: invite link fetched for `chat` (transient: shown for
    /// copy/share, never stored).
    InviteLink {
        chat: String,
        link: String,
    },
    // Task 22 (wave-4 core): status / newsletters / contacts / profile /
    // privacy / labels / scheduled / bots / business deltas.
    StatusChanged {
        sender: String,
    },
    StatusPosted {
        req_id: u64,
        status_id: Option<String>,
        error: Option<ErrorCode>,
    },
    NewsletterChanged {
        jid: String,
    },
    NewsletterMessagesInserted {
        jid: String,
        rows: usize,
    },
    ContactSearchDone {
        req_id: u64,
    },
    SelfProfileChanged,
    SecurityCode {
        jid: String,
        code: String,
    },
    BlocklistChanged,
    PrivacyChanged,
    LabelsChanged,
    QuickRepliesChanged,
    ScheduledChanged {
        chat: String,
    },
    BotsChanged {
        req_id: u64,
        error: Option<ErrorCode>,
    },
    BusinessChanged {
        jid: String,
    },
    /// Task 34 fix round: a live business fetch failed for `jid`
    /// (e.g. peer catalog needs a visitor token); `message` is
    /// user-facing and carries no secrets.
    BusinessFailed {
        jid: String,
        message: String,
    },
    OrderReady {
        chat: String,
        msg_id: String,
    },
    /// T36: a contact's identity key changed (fingerprint already
    /// deduped in the store); bridges surface one tappable notice.
    IdentityChanged {
        jid: String,
    },
    /// T40: live call snapshot for the calls overlay (`ended` clears it).
    /// T57 correction: also carries the parked call-waiting offer
    /// (empty ids when nobody is waiting) for the waiting strip.
    CallChanged {
        call_id: String,
        peer: String,
        phase: String,
        video: bool,
        muted: bool,
        roster: Vec<String>,
        waiting_call_id: String,
        waiting_peer: String,
        ended: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum DomainEvent {
    NeedsOnboarding,
    QrCode {
        code: String,
        /// Absolute expiry (epoch ms) of this QR (W3/T17): a re-delivered
        /// event honestly reports `expires_at_ms - now`, never a fresh
        /// relative timeout.
        expires_at_ms: i64,
        /// Absolute issue instant (epoch ms) of this QR (W3/T17).
        issued_at_ms: i64,
    },
    QrExhausted,
    PairCode {
        code: String,
        /// Absolute expiry (epoch ms) of this code (W3/T17).
        expires_at_ms: i64,
        /// Absolute issue instant (epoch ms) of this code (W3/T17).
        issued_at_ms: i64,
    },
    PairCodeError {
        message: String,
    },
    Paired {
        account_id: String,
        pn: Option<String>,
    },
    Connecting,
    Connected,
    /// Paired but history sync still running (W3/T17, WN `Syncing`):
    /// distinct from `Connected` so senders stay blocked until ready.
    Syncing,
    /// Transport ended (W3/T17): `reason` is the consumer-facing crate
    /// disconnect text — never silently dropped.
    Disconnected {
        reason: String,
    },
    /// Server-side logout (W3/T15, D3): non-destructive — history and key
    /// are retained, the entry stays unpaired with `message` persisted,
    /// and re-pairing restores the account. `reason` is the crate failure
    /// kind name (no stanza secrets); `message` is the server copy.
    LoggedOut {
        account_id: String,
        reason: String,
        message: String,
    },
    TemporaryBan {
        message: String,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
    /// Translated chat traffic (Task 4): one domain event per crate event;
    /// batches and multi-id receipts ride as vectors.
    MessageReceived {
        messages: Vec<ReceivedMessage>,
    },
    ReceiptChanged {
        receipts: Vec<ReceiptMark>,
    },
    PresenceChanged {
        jid: String,
        online: bool,
        /// Last-seen epoch seconds when the peer shares it (W2/T10).
        last_seen: Option<i64>,
    },
    /// Chat composing state (W2/T10, D10): `Some` carries the one
    /// [`TypingState`] shape (text vs audio kept distinct, TTL inside);
    /// `None` is the explicit paused/cleared signal.
    ChatPresenceChanged {
        chat: String,
        state: Option<TypingState>,
    },
    /// App-state contact action: the name fields come from
    /// `wa::ContactAction` (`fullName`/`firstName` plus the `lidJid`/`pnJid`
    /// pair); `ContactUpdated` (profile change) carries the JID only. The
    /// actor records the names through the ranked name chain and re-emits.
    ContactChanged {
        jid: String,
        full_name: Option<String>,
        first_name: Option<String>,
        lid_jid: Option<String>,
        pn_jid: Option<String>,
    },
    /// Group notification: `subject` is `Some` only for subject-change
    /// actions; otherwise the actor falls back to the stored subject or a
    /// one-time group-info fetch. `parts` carries the membership, metadata
    /// and timeline artifacts the intake path persists.
    GroupChanged {
        jid: String,
        subject: Option<String>,
        parts: GroupUpdateParts,
    },
    /// Task 13: the phone (un)pinned `jid` (`PinUpdate`). `ts` is the event
    /// time (epoch seconds) so re-delivery converges on one `pinned_ts`.
    PinChanged {
        jid: String,
        pinned: bool,
        ts: i64,
    },
    /// Task 13: the phone (un)muted `jid` (`MuteUpdate`). `until_secs` is
    /// the expiry (epoch seconds; `i64::MAX` = indefinite, `0` = unmuted).
    MuteChanged {
        jid: String,
        muted: bool,
        until_secs: i64,
    },
    /// Task 13: the phone (un)archived `jid` (`ArchiveUpdate`).
    ArchiveChanged {
        jid: String,
        archived: bool,
    },
    /// Task 13: the phone (un)locked `jid` (`LockChatUpdate`).
    LockChanged {
        jid: String,
        locked: bool,
    },
    /// Task 13: the phone marked `jid` read/unread (`MarkChatAsReadUpdate`).
    ChatReadChanged {
        jid: String,
        read: bool,
    },
    /// Task 13: the phone deleted `jid` (`DeleteChatUpdate`).
    ChatDeleted {
        jid: String,
    },
    /// Task 13: the phone cleared `jid`'s messages (`ClearChatUpdate`).
    ChatCleared {
        jid: String,
    },
    /// Verified business name (`BusinessStatusUpdate.verified_name`): the
    /// actor records it through the ranked name chain and re-emits.
    BusinessNameChanged {
        jid: String,
        verified_name: String,
    },
    /// Task 19: the phone starred (`starred: true`) or unstarred `msg_id`
    /// in `chat` (`StarUpdate`). The actor applies it to the store and
    /// refreshes the row off a `Delta::MessageChanged`.
    MessageStarred {
        chat: String,
        msg_id: String,
        starred: bool,
    },
    /// Task 19: `msg_id` in `chat` was deleted for me on a linked device
    /// (`DeleteMessageForMeUpdate`). The actor drops the local row and the
    /// model removes it off a `Delta::MessageChanged`.
    MessageDeleted {
        chat: String,
        msg_id: String,
    },
    /// History-sync intake progress (Task 5).
    SyncProgress {
        done: u64,
        total: u64,
    },
    /// A history-sync chunk arrived; full decode lands with history import.
    HistorySynced {
        sync_type: i32,
        progress: Option<u32>,
    },
    /// Coalesced model update for the bridge (Qt) side.
    Delta(ModelDelta),
    /// The actor opened the active account's `app.db` and published it in
    /// the `active_db` registry. Models created before startup finished pick
    /// it up from here (plus a registry re-check on every backlog flush).
    DatabaseReady,
}

pub trait EventSink: Send + Sync {
    /// Returns `false` when the sink is gone.
    fn emit(&self, ev: DomainEvent) -> bool;
}

/// Process-global request id source for `Command`s that carry a `req_id`
/// (`SendText` from the composer and from notification replies, Task 19
/// message ops): one counter so `pending-{req_id}` local ids never collide
/// across senders (F1a contract; F1b calls this for composer sends).
static NEXT_REQ_ID: AtomicU64 = AtomicU64::new(1);

/// Next send/request id (starts at 1, never 0).
pub fn next_req_id() -> u64 {
    NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed)
}

/// Current wall-clock instant in epoch milliseconds (pairing deadlines,
/// W3/T17).
pub fn wall_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Absolute pairing deadline (W3/T17, WN `Lifetime`): `(issued_at_ms,
/// expires_at_ms)` for a credential living `timeout_secs` from `now_ms`.
pub fn pairing_deadline(timeout_secs: u64, now_ms: i64) -> (i64, i64) {
    let ttl_ms = i64::try_from(timeout_secs.saturating_mul(1000)).unwrap_or(i64::MAX);
    (now_ms, now_ms.saturating_add(ttl_ms))
}

/// Milliseconds left until an absolute deadline at `now_ms`, floored at
/// zero (W3/T17): re-delivery cannot resurrect expired credentials.
pub fn deadline_remaining_ms(expires_at_ms: i64, now_ms: i64) -> i64 {
    expires_at_ms.saturating_sub(now_ms).max(0)
}

/// Capacity of the bridge→actor command channel (W3/T18, WN 256): a
/// full queue makes [`Hub::send`] report failure (visible via
/// `send_or_report`) instead of growing without bound or dropping.
pub const HUB_COMMAND_CAPACITY: usize = 256;

#[derive(Default)]
pub struct Hub {
    commands: Mutex<Option<mpsc::Sender<Command>>>,
    sinks: Mutex<Vec<Arc<dyn EventSink>>>,
    /// Last connection-state event (W3/T17): replayed to late
    /// subscribers so a sink created after `Connected` still learns the
    /// current state (cheap internal snapshot, no daemon round-trip).
    last_conn: Mutex<Option<DomainEvent>>,
}

/// Whether `ev` is a connection-state event worth snapshotting for
/// late subscribers (W3/T17).
fn is_connection_state(ev: &DomainEvent) -> bool {
    matches!(
        ev,
        DomainEvent::Connecting
            | DomainEvent::Connected
            | DomainEvent::Syncing
            | DomainEvent::Disconnected { .. }
            | DomainEvent::LoggedOut { .. }
            | DomainEvent::Paired { .. }
            | DomainEvent::NeedsOnboarding
    )
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_command_sender(&self, tx: mpsc::Sender<Command>) {
        *self.commands.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }

    pub fn send(&self, cmd: Command) -> bool {
        let guard = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        // W3/T18: bounded queue — `try_send` fails visibly when full
        // (or the actor is gone) instead of buffering without bound.
        guard.as_ref().is_some_and(|tx| tx.try_send(cmd).is_ok())
    }

    pub fn subscribe(&self, sink: Arc<dyn EventSink>) {
        let snapshot = {
            let guard = self.last_conn.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        self.sinks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(sink.clone());
        // W3/T17: replay the last connection state to the late sink.
        if let Some(ev) = snapshot {
            sink.emit(ev);
        }
    }
}

impl EventSink for Hub {
    fn emit(&self, ev: DomainEvent) -> bool {
        if is_connection_state(&ev) {
            *self.last_conn.lock().unwrap_or_else(|e| e.into_inner()) = Some(ev.clone());
        }
        let snapshot = self.sinks.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let dead: Vec<Arc<dyn EventSink>> = snapshot
            .into_iter()
            .filter(|s| !s.emit(ev.clone()))
            .collect();
        if !dead.is_empty() {
            self.sinks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|s| !dead.iter().any(|d| Arc::ptr_eq(d, s)));
        }
        true
    }
}

/// Process-global hub.
pub fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(Hub::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::mpsc;

    struct CountingSink {
        calls: AtomicUsize,
        alive: bool,
    }

    impl EventSink for CountingSink {
        fn emit(&self, _ev: DomainEvent) -> bool {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.alive
        }
    }

    #[test]
    fn typing_state_expires_after_ttl_without_paused() {
        let mut registry = TypingRegistry::new();
        registry.record("c@g.us", "a@s.whatsapp.net", "Ann", TypingKind::Text, 1_000);
        assert_eq!(registry.active("c@g.us", 1_009).len(), 1);
        // No `paused` ever arrives: the deadline alone drops the entry.
        assert!(registry.active("c@g.us", 1_011).is_empty());
        assert!(registry.prune(1_011));
        assert!(registry.active("c@g.us", 1_011).is_empty());
    }

    #[test]
    fn typing_renewal_extends_and_message_clears_sender() {
        let mut registry = TypingRegistry::new();
        registry.record(
            "c@g.us",
            "a@s.whatsapp.net",
            "Ann",
            TypingKind::Audio,
            1_000,
        );
        registry.record("c@g.us", "b@s.whatsapp.net", "Bob", TypingKind::Text, 1_000);
        // A second notice from Ann renews her deadline (and her kind).
        registry.record("c@g.us", "a@s.whatsapp.net", "Ann", TypingKind::Text, 1_005);
        let live = registry.active("c@g.us", 1_014);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].sender, "a@s.whatsapp.net");
        assert_eq!(live[0].kind, TypingKind::Text);
        // Ann's message lands: her composing state clears, Bob's is gone by TTL.
        registry.record("c@g.us", "b@s.whatsapp.net", "Bob", TypingKind::Text, 1_006);
        assert!(registry.clear_on_message("c@g.us", "a@s.whatsapp.net"));
        let live = registry.active("c@g.us", 1_006);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].sender, "b@s.whatsapp.net");
        assert!(!registry.clear_on_message("c@g.us", "a@s.whatsapp.net"));
    }

    #[test]
    fn next_req_id_is_monotonic_and_nonzero() {
        let a = next_req_id();
        let b = next_req_id();
        assert!(a >= 1);
        assert!(b > a);
    }

    #[test]
    fn error_code_retryable_classifies_disk_vs_network() {
        // W3/T18: storage failures are not retryable; link failures are.
        assert!(!ErrorCode::Storage.retryable());
        assert!(ErrorCode::Link.retryable());
        assert!(!ErrorCode::Keystore.retryable());
        assert!(!ErrorCode::Unsupported.retryable());
    }

    #[test]
    fn hub_full_bounded_channel_reports_failure_instead_of_dropping() {
        // W3/T18: the command channel is bounded (256); a full queue
        // surfaces `false` to the caller (visible error via
        // `send_or_report`) instead of silently swallowing the command.
        let hub = Hub::new();
        let (tx, mut rx) = mpsc::channel(256);
        hub.set_command_sender(tx);
        for _ in 0..256 {
            assert!(hub.send(Command::Logout));
        }
        assert!(!hub.send(Command::Logout), "full queue must report failure");
        assert_eq!(rx.try_recv(), Ok(Command::Logout));
    }

    #[test]
    fn hub_send_without_sender_returns_false() {
        let hub = Hub::new();
        assert!(!hub.send(Command::Logout));
    }

    #[test]
    fn send_text_command_reaches_receiver() {
        let hub = Hub::new();
        let (tx, mut rx) = mpsc::channel(HUB_COMMAND_CAPACITY);
        hub.set_command_sender(tx);
        let cmd = Command::SendText {
            req_id: 7,
            chat: "a@s.whatsapp.net".into(),
            body: "hi".into(),
            quoted_id: None,

            mentioned_jids: Vec::new(),
        };
        assert!(hub.send(cmd.clone()));
        assert_eq!(rx.try_recv(), Ok(cmd));
    }

    #[test]
    fn hub_send_reaches_receiver() {
        let hub = Hub::new();
        let (tx, mut rx) = mpsc::channel(HUB_COMMAND_CAPACITY);
        hub.set_command_sender(tx);
        assert!(hub.send(Command::Logout));
        assert_eq!(rx.try_recv(), Ok(Command::Logout));
    }

    #[test]
    fn hub_replays_last_connection_state_to_late_subscriber() {
        // W3/T17: a sink subscribing after `Connected` still learns the
        // current connection state immediately (cheap internal snapshot,
        // no daemon round-trip).
        let hub = Hub::new();
        assert!(hub.emit(DomainEvent::Connected));
        let late = Arc::new(CountingSink {
            calls: AtomicUsize::new(0),
            alive: true,
        });
        hub.subscribe(late.clone());
        assert_eq!(late.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn pairing_deadline_remaining_counts_from_absolute_expiry() {
        // W3/T17: deadlines are absolute wall-clock instants, so an event
        // re-delivered 30 s after issue honestly reports 30 s left.
        let (issued, expires) = pairing_deadline(60, 1_700_000_000_000);
        assert_eq!(expires - issued, 60_000);
        assert_eq!(deadline_remaining_ms(expires, issued + 30_000), 30_000);
        assert_eq!(deadline_remaining_ms(expires, expires + 1), 0);
    }

    #[test]
    fn mention_payload_only_for_mentions() {
        // W3/T19: the notification payload consumes the T13 flag — title
        // from the sender name, body preview; non-mentions get none.
        let base = ReceivedMessage {
            chat: "g@g.us".into(),
            msg_id: "M1".into(),
            sender: "a@s.whatsapp.net".into(),
            from_me: false,
            ts: 1,
            kind: "text".into(),
            body: "hello @me".into(),
            media_id: None,
            quoted_id: None,
            push_name: "Ann".into(),
            view_once: false,
            is_mention: true,
            content_blob: None,
            op: ReceivedOp::Insert,
        };
        let payload = mention_payload(&base).expect("mention carries a payload");
        assert_eq!(payload.title, "Ann");
        assert!(payload.body.contains("hello"));
        let mut plain = base.clone();
        plain.is_mention = false;
        assert!(mention_payload(&plain).is_none());
    }

    #[test]
    fn hub_drops_dead_sinks() {
        let hub = Hub::new();
        let a = Arc::new(CountingSink {
            calls: AtomicUsize::new(0),
            alive: true,
        });
        let b = Arc::new(CountingSink {
            calls: AtomicUsize::new(0),
            alive: false,
        });
        hub.subscribe(a.clone());
        hub.subscribe(b.clone());
        assert!(hub.emit(DomainEvent::Connected));
        assert!(hub.emit(DomainEvent::Connected));
        assert_eq!(a.calls.load(Ordering::SeqCst), 2);
        assert_eq!(b.calls.load(Ordering::SeqCst), 1);
    }
}
