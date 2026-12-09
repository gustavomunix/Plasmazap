// SPDX-License-Identifier: GPL-3.0-or-later
//! Commands (bridge → backend) and domain events (backend → bridge), plus the hub joining them.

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
    Logout,
    Shutdown,
    /// L1b: queue a text send (executed by the L1f send path; the result
    /// returns on the delta path as `ModelDelta::SendResult`).
    SendText {
        req_id: u64,
        chat: String,
        body: String,
        quoted_id: Option<String>,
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
    /// P2-1: fetch `media_id` into the encrypted cache (auto or on-demand).
    /// Reuploads via the phone when the CDN copy expired; progress arrives
    /// as `ModelDelta::MediaProgress`, completion as `MediaReady`.
    DownloadMedia {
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
    /// Structured rich payload (Task 20 poll/event/location/contact blob).
    /// Carried so the actor backstop persists the same row the hook would
    /// have committed.
    pub content_blob: Option<Vec<u8>>,
    /// Task 19: insert or in-place application (see [`ReceivedOp`]).
    pub op: ReceivedOp,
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
    /// Members to insert or refresh: `(member JID, role)`.
    pub upsert_members: Vec<(String, String)>,
    /// Members to drop.
    pub remove_members: Vec<String>,
    /// Timeline row for this notification, when it renders one.
    pub system: Option<GroupSystemRow>,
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
}

#[derive(Debug, Clone, PartialEq)]
pub enum DomainEvent {
    NeedsOnboarding,
    QrCode {
        code: String,
        timeout_secs: u64,
    },
    QrExhausted,
    PairCode {
        code: String,
        timeout_secs: u64,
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
    Disconnected,
    LoggedOut {
        account_id: String,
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
    },
    ChatPresenceChanged {
        chat: String,
        typing: bool,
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

#[derive(Default)]
pub struct Hub {
    commands: Mutex<Option<mpsc::UnboundedSender<Command>>>,
    sinks: Mutex<Vec<Arc<dyn EventSink>>>,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_command_sender(&self, tx: mpsc::UnboundedSender<Command>) {
        *self.commands.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }

    pub fn send(&self, cmd: Command) -> bool {
        let guard = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().is_some_and(|tx| tx.send(cmd).is_ok())
    }

    pub fn subscribe(&self, sink: Arc<dyn EventSink>) {
        self.sinks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(sink);
    }
}

impl EventSink for Hub {
    fn emit(&self, ev: DomainEvent) -> bool {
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
    fn next_req_id_is_monotonic_and_nonzero() {
        let a = next_req_id();
        let b = next_req_id();
        assert!(a >= 1);
        assert!(b > a);
    }

    #[test]
    fn hub_send_without_sender_returns_false() {
        let hub = Hub::new();
        assert!(!hub.send(Command::Logout));
    }

    #[test]
    fn send_text_command_reaches_receiver() {
        let hub = Hub::new();
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.set_command_sender(tx);
        let cmd = Command::SendText {
            req_id: 7,
            chat: "a@s.whatsapp.net".into(),
            body: "hi".into(),
            quoted_id: None,
        };
        assert!(hub.send(cmd.clone()));
        assert_eq!(rx.try_recv(), Ok(cmd));
    }

    #[test]
    fn hub_send_reaches_receiver() {
        let hub = Hub::new();
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.set_command_sender(tx);
        assert!(hub.send(Command::Logout));
        assert_eq!(rx.try_recv(), Ok(Command::Logout));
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
