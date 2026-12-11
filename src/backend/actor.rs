// SPDX-License-Identifier: GPL-3.0-or-later
//! The backend actor: owns the registry, keys and the link; turns `Command`s into `DomainEvent`s.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use tokio::sync::mpsc;

use super::accounts::{
    AccountEntry, AccountPaths, Registry, account_paths, create_account_dir, load_registry,
    new_account_id, remove_account, save_registry,
};
use super::keystore::{DbKey, SecretStore, get_or_create_key};
use super::media::UploadedMedia;
use super::messages::chat_actions::ChatAction;
use super::messages::history::{SharedDb, persist_receipts};
use super::messages::message_ops::MsgOp;
use super::messages::{
    Command, DomainEvent, ErrorCode, EventSink, ModelDelta, PairMode, ReceiptMark, ReceivedMessage,
};
use crate::store::active_db::{clear_active_db, set_active_db};
use crate::store::messages::ensure_chat_name;
use crate::store::open_p1;

/// Outcome of one `LinkDriver::fetch_avatar` call (Task 5). The variants
/// keep "gone/denied" distinct from "failed/unchanged": only `Gone` clears a
/// cached picture; every other non-`Fresh` outcome keeps it (no flicker on
/// transient failures, no re-download on conditional hits).
#[derive(Debug, Clone, PartialEq)]
pub enum AvatarFetch {
    /// Fresh JPEG bytes plus the server picture id: write to cache.
    Fresh(Vec<u8>, String),
    /// Server confirms the cached picture is current: nothing to do.
    Unchanged,
    /// No picture on the server or access denied: drop any cached copy.
    Gone,
    /// Lookup or download failed (transient or unknown JID): keep the cache.
    Failed,
}

/// Wire `type` of a read-synced-from-own-device receipt: our own phone read
/// the chat, so the local unread counters follow the phone (F1a). Pinned to
/// `ReceiptType::ReadSelf.as_wire_str()` in `read_self_receipt_clears_unread`.
const READ_SELF_KIND: &str = "read-self";

/// Auto-paused delay after a composing notice (W3/T19): clients renew
/// while typing, so 2.5 s without renewal means paused.
const TYPING_PAUSED_AFTER: Duration = Duration::from_millis(2500);

/// Map a send-path failure onto the domain error code (the send module's
/// own `code()` is private to it).
fn send_error_code(error: &super::send::SendError) -> ErrorCode {
    match error {
        super::send::SendError::Storage(_) => ErrorCode::Storage,
        _ => ErrorCode::Link,
    }
}

/// Played eligibility (W3/T19, WN `played::eligible` + D9): incoming,
/// not revoked, never view-once; voice notes and PTV always, plain
/// audio files only in newsletters (where WhatsApp sends played).
fn played_eligible(row: &crate::store::messages::MessageRow) -> bool {
    if row.from_me || row.revoked || row.view_once {
        return false;
    }
    match row.kind.as_str() {
        "ptt" | "ptv" => true,
        "audio" => row.chat.ends_with("@newsletter"),
        _ => false,
    }
}

#[async_trait]
pub trait LinkDriver: Send + Sync {
    /// `mode: None` resumes an already-paired account.
    async fn start(
        &self,
        paths: &AccountPaths,
        key: &DbKey,
        mode: Option<PairMode>,
        events: mpsc::UnboundedSender<DomainEvent>,
    ) -> Result<(), String>;
    /// Start on the caller's already-open `app.db` handle (M-I2, F5a):
    /// the actor passes its own `SharedDb` so the session hooks and the
    /// actor share ONE backend connection instead of opening a second
    /// one. The default ignores the handle and delegates to [`start`];
    /// `WaLink` overrides it to reuse the provided connection.
    async fn start_with_db(
        &self,
        paths: &AccountPaths,
        key: &DbKey,
        mode: Option<PairMode>,
        events: mpsc::UnboundedSender<DomainEvent>,
        db: Option<SharedDb>,
    ) -> Result<(), String> {
        let _ = db;
        self.start(paths, key, mode, events).await
    }
    /// Ask the phone for older history of `chat` (PDO history-sync
    /// on-demand). Fire-and-forget: the answer arrives later as ordinary
    /// `HistorySync` events through the existing import path.
    async fn fetch_history(
        &self,
        chat: String,
        oldest_msg_id: String,
        from_me: bool,
        ts_ms: i64,
        count: i32,
    ) -> Result<(), String>;
    async fn logout(&self) -> Result<(), String>;
    async fn stop(&self);
    /// Pause the live session transport (W3/T18 manual reconnect):
    /// the crate `pause()` drops the connection until resumed without
    /// ending the run loop. The default keeps fakes offline-capable;
    /// `WaLink` drives `Client::pause()`.
    async fn pause_session(&self) -> Result<(), String> {
        Err("pause needs a live link".to_string())
    }
    /// Release a paused session (W3/T18): `Client::resume()` reconnects
    /// at once, no backoff owed for the offline window.
    async fn resume_session(&self) {}
    /// Send the played receipt for one incoming voice message
    /// (W3/T19): `WaLink` drives `Client::mark_message_played`
    /// (newsletters ride `mark_as_played`). The default keeps fakes
    /// offline-capable (the actor then persists the play pending).
    async fn mark_as_played(
        &self,
        _chat: String,
        _msg_id: String,
        _sender: String,
    ) -> Result<(), String> {
        Err("played receipts need a live link".to_string())
    }
    /// Live send path for `Command::{SendText, MarkRead, SubscribePresence}`
    /// (F1a): the [`SendLink`](super::send::SendLink) driving
    /// `Client::send_message`/`mark_as_read`; `None` (default) while no link
    /// runs — the actor then fails sends explicitly instead of dropping them.
    async fn send_link(&self) -> Option<Arc<dyn super::send::SendLink>> {
        None
    }
    /// T40: the shared live voip facade (one registry per session, so
    /// offers ringing in `session.rs` and commands here agree). `None`
    /// (default) while no link runs — call commands fail explicitly.
    async fn voip_facade(&self) -> Option<Arc<super::calls::VoipFacade>> {
        None
    }
    /// Live status path (Task 23 fix round): the
    /// [`StatusLink`](super::status::StatusLink) driving
    /// `Client::status()` posts/revokes and status mutes; `None` (default)
    /// while no link runs — the actor then falls back to the sync status
    /// shim, which answers `Unsupported` for post/revoke explicitly.
    async fn status_link(&self) -> Option<Arc<dyn super::status::StatusLink>> {
        None
    }
    /// Newsletter facade for `Command::{FollowNewsletter,
    /// UnfollowNewsletter, RefreshNewsletters, LoadNewsletterMessages,
    /// SendNewsletterReaction, CreateNewsletter, UpdateNewsletter}`
    /// (Task 25): the [`NewsletterLink`](super::newsletter::NewsletterLink)
    /// driving `Client::newsletter()`; `None` (default) while no link
    /// runs — the newsletter backend then fails those commands
    /// explicitly instead of dropping them.
    async fn newsletter_link(&self) -> Option<Arc<dyn super::newsletter::NewsletterLink>> {
        None
    }
    /// Group subject for `jid` from the phone's group info
    /// (`Client::groups().fetch_metadata`), or `None` when unknown. Used
    /// once per group missing a subject; the default (`None`) keeps fakes
    /// offline-capable.
    async fn group_subject(&self, _jid: String) -> Option<String> {
        None
    }
    /// Phone-number JID for a `@lid` JID from the crate's LID∼PN cache
    /// (`Client::get_lid_pn_entry`), or `None` when unmapped. The default
    /// (`None`) keeps fakes offline-capable.
    async fn lid_to_pn(&self, _lid: String) -> Option<String> {
        None
    }
    /// Event-mailbox drops observed by the link since start (`0` = none or
    /// unknown). The actor surfaces increases as `DomainEvent::Error{Internal}`.
    fn dropped_full(&self) -> u64 {
        0
    }
    /// Preview-size profile picture for `jid` (Task 5). `known_id` carries
    /// the cached picture id for a conditional lookup. The default
    /// (`Failed`) keeps fakes offline-capable. Runs on a spawned backend
    /// task, never on the UI thread.
    async fn fetch_avatar(&self, _jid: String, _known_id: Option<String>) -> AvatarFetch {
        AvatarFetch::Failed
    }
    /// One outgoing message operation (Task 19): edit/revoke/react/forward/
    /// star/delete-for-me. The default keeps fakes offline-capable; `WaLink`
    /// drives the crate messaging/reaction/chat-actions facades. Returns the
    /// forward's server id for `Forward`, `None` for the other ops.
    async fn msg_op(
        &self,
        _call: super::messages::message_ops::MsgOpCall,
    ) -> Result<Option<String>, String> {
        Err("message ops need a live link".to_string())
    }
    /// Download and decrypt one CDN object (P2-1). The default keeps fakes
    /// offline-capable; the live link implements it over
    /// `Client::download`. Errors carry no secrets (ids only).
    async fn download_media(
        &self,
        _params: &whatsapp_rust::download::DownloadParams,
        _limits: whatsapp_rust::download::DownloadLimits,
    ) -> Result<Vec<u8>, String> {
        Err("media download unavailable".to_string())
    }
    /// Encrypt and upload plaintext bytes (P2-1). The default keeps fakes
    /// offline-capable; the live link implements it over `Client::upload`.
    async fn upload_media(
        &self,
        _data: Vec<u8>,
        _media_type: whatsapp_rust::download::MediaType,
    ) -> Result<UploadedMedia, String> {
        Err("media upload unavailable".to_string())
    }
    /// Download with byte-counted progress (T23): the default reports
    /// completion only (never a fake ramp) and honours `cancel`; the
    /// live link overrides with a counting writer (spike S3).
    async fn download_media_progress(
        &self,
        params: &whatsapp_rust::download::DownloadParams,
        limits: whatsapp_rust::download::DownloadLimits,
        progress: &super::media::ProgressFn,
        cancel: &super::media::TransferCancel,
    ) -> Result<Vec<u8>, String> {
        if cancel.is_cancelled() {
            return Err(super::media::CANCELLED_MSG.to_string());
        }
        let bytes = self.download_media(params, limits).await?;
        if cancel.is_cancelled() {
            return Err(super::media::CANCELLED_MSG.to_string());
        }
        progress(bytes.len() as u64, bytes.len() as u64);
        Ok(bytes)
    }
    /// Upload with byte-counted progress (T23): same honesty rule.
    async fn upload_media_progress(
        &self,
        data: Vec<u8>,
        media_type: whatsapp_rust::download::MediaType,
        progress: &super::media::ProgressFn,
        cancel: &super::media::TransferCancel,
    ) -> Result<UploadedMedia, String> {
        if cancel.is_cancelled() {
            return Err(super::media::CANCELLED_MSG.to_string());
        }
        let total = data.len() as u64;
        let up = self.upload_media(data, media_type).await?;
        if cancel.is_cancelled() {
            return Err(super::media::CANCELLED_MSG.to_string());
        }
        progress(total, total);
        Ok(up)
    }
    /// Ask the phone to re-host an expired object (P2-1): the fresh
    /// `direct_path`, or `None` when the phone reports it gone. The default
    /// reports gone so fakes stay offline-capable; the live link implements
    /// it over `Client::media_reupload().request()`.
    async fn reupload_media_path(
        &self,
        _chat: String,
        _msg_id: String,
        _sender: Option<String>,
        _from_me: bool,
        _media_key: [u8; 32],
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
    /// One outgoing app-state chat action (Task 13): archive/pin/mute/lock/
    /// read/delete/clear. The default keeps fakes offline-capable; `WaLink`
    /// drives `client.chat_actions()`.
    async fn chat_action(&self, _chat: String, _action: ChatAction) -> Result<(), String> {
        Err("chat actions need a live link".to_string())
    }
    /// Create a group on the phone (Task 21): returns the new group JID.
    /// The default keeps fakes offline-capable; `WaLink` drives
    /// `client.groups().create_group()`.
    async fn create_group(
        &self,
        _subject: String,
        _participants: Vec<String>,
    ) -> Result<String, String> {
        Err("groups need a live link".to_string())
    }
    /// One group membership/metadata mutation on the phone (Task 21).
    /// The default keeps fakes offline-capable; `WaLink` drives
    /// `client.groups()`.
    async fn group_mutate(
        &self,
        _chat: String,
        _mutation: super::messages::groups::GroupMutation,
    ) -> Result<super::messages::groups::GroupMutationReport, String> {
        Err("groups need a live link".to_string())
    }
    /// Invite link for `chat` from the phone (Task 21). The default keeps
    /// fakes offline-capable; `WaLink` drives
    /// `client.groups().get_invite_link()`.
    async fn group_invite_link(&self, _chat: String, _reset: bool) -> Result<String, String> {
        Err("groups need a live link".to_string())
    }
    /// Join a group by invite code (Task 21): returns the joined group JID.
    /// The default keeps fakes offline-capable; `WaLink` drives
    /// `client.groups().join_with_invite_code()`.
    async fn join_group(
        &self,
        _code: String,
    ) -> Result<super::messages::groups::JoinOutcome, String> {
        Err("groups need a live link".to_string())
    }
    /// T26 structured commands. Defaults keep fakes offline-capable;
    /// `WaLink` drives `client.polls()` / `client.events()` (session.rs).
    /// Secrets travel only between backend layers, never into logs.
    async fn poll_vote(
        &self,
        _chat: String,
        _poll_id: String,
        _creator: String,
        _secret: Vec<u8>,
        _option: String,
    ) -> Result<(), String> {
        Err("polls need a live link".to_string())
    }
    async fn event_respond(
        &self,
        _chat: String,
        _event_id: String,
        _creator: String,
        _secret: Vec<u8>,
        _response: String,
        _extra_guests: Option<i32>,
    ) -> Result<(), String> {
        Err("events need a live link".to_string())
    }
    /// Create a poll: returns `(server_id, creation_secret)`.
    async fn create_poll(
        &self,
        _chat: String,
        _question: String,
        _options: Vec<String>,
        _selectable: u32,
    ) -> Result<(String, Vec<u8>), String> {
        Err("polls need a live link".to_string())
    }
    /// Create an event: returns `(server_id, creation_secret)`.
    async fn create_event(
        &self,
        _chat: String,
        _draft: crate::backend::structured::EventDraft,
    ) -> Result<(String, Vec<u8>), String> {
        Err("events need a live link".to_string())
    }
    /// One outgoing label/quick-reply mutation (Task 31): create/rename/
    /// recolor/delete a label, apply a chat-label diff, set/delete a quick
    /// reply. The default keeps fakes offline-capable; `WaLink` drives
    /// `client.labels()`/`client.quick_replies()` (session.rs).
    async fn label_op(&self, _op: crate::backend::labels::LabelOp) -> Result<(), String> {
        Err("labels need a live link".to_string())
    }
    /// Snapshot-replay the contact app-state collection (`critical_unblock_low`,
    /// home of the `contact` and `lid_contact` verbs): a mirror that missed
    /// the initial bootstrap (restored database, dropped events) learns every
    /// contact name, and the replayed `ContactUpdate` events persist through
    /// the ordinary intake path. Returns a summary of collection names only
    /// (`synced=[…] retryable=[…] fatal=[…]` — no accounts, no contacts). The
    /// default (`Ok("skipped")`) keeps fakes offline-capable.
    async fn resync_contact_names(&self) -> Result<String, String> {
        Ok("skipped".to_string())
    }
    /// Task 27 contacts/profile link surface. Defaults keep fakes
    /// offline-capable; `WaLink` drives `client.contacts()` /
    /// `client.profile()` / `client.signal()`. Errors carry no names,
    /// numbers or keys.
    async fn contact_search_phone(&self, _jid: String) -> Result<bool, String> {
        Err("contact search needs a live link".to_string())
    }
    async fn contact_by_username(&self, _username: String) -> Result<Option<String>, String> {
        Err("contact search needs a live link".to_string())
    }
    async fn user_info(
        &self,
        _jid: String,
    ) -> Result<Option<crate::backend::contacts::UserInfoHit>, String> {
        Ok(None)
    }
    /// Raw 60-digit security code from the crate (grouping is the
    /// backend's display concern, see `contacts::format_security_code`).
    async fn security_code(&self, _jid: String) -> Result<String, String> {
        Err("security code needs a live link".to_string())
    }
    async fn set_self_name(&self, _name: String) -> Result<(), String> {
        Err("profile edits need a live link".to_string())
    }
    async fn set_self_about(&self, _about: String) -> Result<(), String> {
        Err("profile edits need a live link".to_string())
    }
    async fn set_self_photo(&self, _bytes: Vec<u8>) -> Result<(), String> {
        Err("profile edits need a live link".to_string())
    }
    async fn remove_self_photo(&self) -> Result<(), String> {
        Err("profile edits need a live link".to_string())
    }
    /// Block a user on the phone (Task 29): `WaLink` drives
    /// `client.blocking().block()`. The default keeps fakes
    /// offline-capable.
    async fn block_user(&self, _jid: String) -> Result<(), String> {
        Err("blocking needs a live link".to_string())
    }
    /// Unblock a user on the phone (Task 29): `WaLink` drives
    /// `client.blocking().unblock()`.
    async fn unblock_user(&self, _jid: String) -> Result<(), String> {
        Err("blocking needs a live link".to_string())
    }
    /// The server blocklist as `(jid, blocked_ts_ms)` pairs (Task 29):
    /// `WaLink` drives `client.blocking().get_blocklist()` (wire `t`
    /// seconds converted to milliseconds; `None` when the server sent
    /// no timestamp).
    async fn get_blocklist(&self) -> Result<Vec<(String, Option<i64>)>, String> {
        Err("blocking needs a live link".to_string())
    }
    /// Every privacy setting as `(category, value)` wire strings
    /// (Task 29): `WaLink` drives `client.fetch_privacy_settings()`.
    async fn fetch_privacy_settings(&self) -> Result<Vec<(String, String)>, String> {
        Err("privacy settings need a live link".to_string())
    }
    /// Set one privacy setting by wire names (Task 29): `WaLink` drives
    /// `client.set_privacy_setting()`. Callers validate the combination
    /// with `PrivacyCategory::is_valid_value` before calling.
    async fn set_privacy_setting(&self, _category: String, _value: String) -> Result<(), String> {
        Err("privacy settings need a live link".to_string())
    }
    /// Live business path (Task 34): the
    /// [`BusinessLink`](super::business::BusinessLink) driving
    /// `Client::business()` when a link runs; `None` (default) while no
    /// link runs — the actor then falls back to the sync cache shim.
    async fn business_link(&self) -> Option<Arc<dyn super::business::BusinessLink>> {
        None
    }
    /// The bot directory as display rows (Task 35): `WaLink` drives
    /// `client.bots().list()` and maps every flattened entry through
    /// `bots::bot_entry_from_crate`. The default keeps fakes offline.
    async fn bots_list(&self) -> Result<Vec<super::bots::BotEntry>, String> {
        Err("bots need a live link".to_string())
    }
    /// Report `jid` as spam on the phone (Task 35): `WaLink` drives
    /// `client.send_spam_report()`. The default keeps fakes offline.
    async fn report_spam(&self, _jid: String) -> Result<(), String> {
        Err("spam report needs a live link".to_string())
    }
    /// Set the account-wide link-previews preference on the phone
    /// (Task 36): `WaLink` drives
    /// `client.app_state_settings().set_link_previews_disabled()`.
    /// The default keeps fakes offline.
    async fn set_link_previews_disabled(&self, _disabled: bool) -> Result<(), String> {
        Err("link previews setting needs a live link".to_string())
    }
}

pub struct ActorDeps {
    pub root: PathBuf,
    pub link: Arc<dyn LinkDriver>,
    pub keys: Arc<dyn SecretStore>,
    pub sink: Arc<dyn EventSink>,
}

struct Actor {
    deps: ActorDeps,
    reg: Registry,
    link_rx: Option<mpsc::UnboundedReceiver<DomainEvent>>,
    /// `app.db` of the active account, opened after the key check (Task 5).
    db: Option<SharedDb>,
    /// Account key bytes for the encrypted media cache (P2-1), kept from
    /// `prepare` so transfer tasks never re-read the keystore.
    file_key: Option<[u8; 32]>,
    /// Account whose key the latest `prepare` minted (W3/T16): a minted
    /// key whose database then fails to open is deleted by the pairing
    /// cleanup instead of leaking as an orphan secret. A pre-existing
    /// key is never recorded here — deleting the real key would seal
    /// existing history forever.
    fresh_key: Option<String>,
    /// Pairing mode of the latest `StartPairing` (W3/T16): `Retry` after
    /// the link died mid-pairing re-runs the same mode honestly.
    last_pair_mode: Option<PairMode>,
    /// Last `dropped_full` count surfaced; increases become `Error{Internal}`.
    last_dropped: u64,
    /// Groups already covered by the one-time group-info fetch (missing
    /// subject): each unknown-subject group costs the phone one query, ever.
    /// Shared (M-I1): the post-connect refresh runs on a spawned task.
    fetched_groups: Arc<Mutex<HashSet<String>>>,
    /// LIDs resolved against the crate's LID∼PN cache (hits only stay
    /// guarded; misses are removed so later triggers retry — M-I10).
    /// Shared (M-I1) with the spawned refresh task.
    looked_up_lids: Arc<Mutex<HashSet<String>>>,
    /// A contact-collection snapshot was requested this process (or the
    /// mirror needed none): at most one replay per process, never a
    /// per-reconnect storm. Shared (M-I1) with the spawned resync task.
    contact_resync_done: Arc<Mutex<bool>>,
    /// Avatars with a fetch in flight (Task 5): bulk and event refreshes
    /// share this so a JID is never fetched twice concurrently.
    avatar_inflight: Arc<Mutex<HashSet<String>>>,
    /// Media downloads in flight (M-I7, F5a): the same dedup shape as
    /// avatars — a media id is never downloaded twice concurrently, and
    /// `media_sem` bounds how many distinct downloads run at once.
    media_inflight: Arc<Mutex<HashSet<String>>>,
    /// T23: live download cancel tokens by media id.
    media_cancels: Arc<Mutex<std::collections::HashMap<String, super::media::TransferCancel>>>,
    /// Download concurrency bound (M-I7, F5a): excess distinct downloads
    /// queue on the semaphore instead of spawning unbounded transfers.
    media_sem: Arc<tokio::sync::Semaphore>,
    /// Typing-out generations per chat (W3/T19): every `SetTyping`
    /// bumps its chat's generation; the auto-paused timer only fires
    /// when its generation is still current.
    typing_gens: Arc<Mutex<HashMap<String, u64>>>,
}

/// Maximum concurrent media downloads (M-I7, F5a).
const MEDIA_DOWNLOAD_CONCURRENCY: usize = 4;

pub async fn run_actor(deps: ActorDeps, mut commands: mpsc::Receiver<Command>) {
    let reg = match load_registry(&deps.root) {
        Ok(r) => r,
        Err(e) => {
            deps.sink.emit(DomainEvent::Error {
                code: ErrorCode::Storage,
                message: e.to_string(),
            });
            Registry::default()
        }
    };
    let mut actor = Actor {
        deps,
        reg,
        link_rx: None,
        db: None,
        file_key: None,
        fresh_key: None,
        last_pair_mode: None,
        last_dropped: 0,
        fetched_groups: Arc::new(Mutex::new(HashSet::new())),
        looked_up_lids: Arc::new(Mutex::new(HashSet::new())),
        contact_resync_done: Arc::new(Mutex::new(false)),
        avatar_inflight: Arc::new(Mutex::new(HashSet::new())),
        media_inflight: Arc::new(Mutex::new(HashSet::new())),
        media_cancels: Arc::new(Mutex::new(std::collections::HashMap::new())),
        media_sem: Arc::new(tokio::sync::Semaphore::new(MEDIA_DOWNLOAD_CONCURRENCY)),
        typing_gens: Arc::new(Mutex::new(HashMap::new())),
    };
    actor.startup().await;
    // Local scheduled messages (Task 33): 1 s sweep tick; the first tick
    // is immediate, so rows that fell due while the app was closed send
    // on launch. The pass itself lives in `backend::scheduled`.
    let mut scheduled_tick = tokio::time::interval(Duration::from_secs(1));
    scheduled_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            cmd = commands.recv() => match cmd {
                None | Some(Command::Shutdown) => {
                    actor.deps.link.stop().await;
                    return;
                }
                Some(Command::StartPairing(mode)) => actor.start_pairing(mode).await,
                Some(Command::SendText {
                    req_id,
                    chat,
                    body,
                    quoted_id,
                    mentioned_jids,
                }) => {
                    actor
                        .run_send_text(req_id, chat, body, quoted_id, mentioned_jids)
                        .await;
                }
                Some(Command::SendVoiceNote { req_id, chat, path }) => {
                    actor.run_send_voice_note(req_id, chat, path);
                }
                Some(Command::MarkRead { chat, up_to_ts }) => {
                    actor.run_mark_read(chat, up_to_ts).await;
                }
                Some(Command::SubscribePresence { chat }) => {
                    actor.run_subscribe_presence(chat).await;
                }
                Some(Command::SetTyping { chat, typing }) => {
                    actor.run_set_typing(chat, typing).await;
                }
                Some(Command::MarkAsPlayed { chat, msg_id }) => {
                    actor.run_mark_as_played(chat, msg_id).await;
                }
                Some(Command::Retry) => {
                    // W3/T16: the link died mid-pairing (start refused or
                    // the receiver closed) — re-run pairing with the same
                    // mode instead of a silent no-op. A paired account
                    // (or no pairing attempted) keeps the resume path.
                    let pairing_dead = actor.link_rx.is_none()
                        && actor.last_pair_mode.is_some()
                        && actor
                            .active_entry()
                            .is_some_and(|entry| !entry.paired);
                    if pairing_dead {
                        let mode = actor.last_pair_mode.clone().expect("checked above");
                        actor.start_pairing(mode).await;
                    } else if actor.link_rx.is_none() {
                        actor.startup().await;
                    }
                }
                Some(Command::FetchOlderHistory { chat, oldest_msg_id, from_me, ts_ms, count }) => {
                    actor.fetch_older_history(chat, oldest_msg_id, from_me, ts_ms, count).await;
                }
                Some(Command::DownloadMedia { media_id }) => actor.download_media(media_id),
                Some(Command::CancelMediaTransfer { media_id }) => {
                    actor.cancel_media_transfer(media_id)
                }
                Some(Command::UploadMedia { req_id, path, kind, mime }) => {
                    actor.upload_media(req_id, path, kind, mime);
                }
                Some(Command::SendMedia {
                    req_id,
                    chat,
                    path,
                    kind,
                    mime,
                    caption,
                    view_once,
                }) => {
                    actor.send_media(req_id, chat, path, kind, mime, caption, view_once);
                }
                Some(Command::ConsumeViewOnce { chat, msg_id }) => {
                    actor.consume_view_once(chat, msg_id);
                }
                Some(Command::RetryMessage { chat, msg_id }) => {
                    actor.run_retry_message(chat, msg_id).await;
                }
                Some(Command::ArchiveChat { chat, archived }) => {
                    actor.run_chat_action(chat, ChatAction::Archive(archived)).await;
                }
                Some(Command::PinChat { chat, pinned }) => {
                    actor.run_chat_action(chat, ChatAction::Pin(pinned)).await;
                }
                Some(Command::MuteChat { chat, until_secs }) => {
                    actor.run_chat_action(chat, ChatAction::Mute { until_secs }).await;
                }
                Some(Command::UnmuteChat { chat }) => {
                    actor.run_chat_action(chat, ChatAction::Unmute).await;
                }
                Some(Command::LockChat { chat, locked }) => {
                    actor.run_chat_action(chat, ChatAction::Lock(locked)).await;
                }
                Some(Command::MarkChatRead { chat, read }) => {
                    actor.run_chat_action(chat, ChatAction::MarkRead(read)).await;
                }
                Some(Command::DeleteChat { chat }) => {
                    actor.run_chat_action(chat, ChatAction::Delete).await;
                }
                Some(Command::ClearChat { chat }) => {
                    actor.run_chat_action(chat, ChatAction::Clear).await;
                }
                Some(Command::EditMessage {
                    chat,
                    target_id,
                    body,
                    ..
                }) => {
                    actor
                        .run_msg_op(chat, target_id, MsgOp::Edit { body })
                        .await;
                }
                Some(Command::RevokeMessage { chat, target_id }) => {
                    actor.run_msg_op(chat, target_id, MsgOp::Revoke).await;
                }
                Some(Command::DeleteMessageForMe { chat, target_id }) => {
                    actor.run_msg_op(chat, target_id, MsgOp::DeleteForMe).await;
                }
                Some(Command::ReactToMessage {
                    chat,
                    target_id,
                    emoji,
                }) => {
                    actor
                        .run_msg_op(chat, target_id, MsgOp::React { emoji })
                        .await;
                }
                Some(Command::ForwardMessage {
                    to_chat,
                    from_chat,
                    target_id,
                    ..
                }) => {
                    actor
                        .run_msg_op(from_chat, target_id, MsgOp::Forward { to_chat })
                        .await;
                }
                Some(Command::StarMessage {
                    chat,
                    target_id,
                    starred,
                }) => {
                    actor
                        .run_msg_op(chat, target_id, MsgOp::Star { starred })
                        .await;
                }
                Some(Command::PlaceCall { peer, video }) => {
                    actor.run_call_place(peer, video).await;
                }
                Some(Command::AcceptCall { call_id }) => {
                    actor.run_call_accept(call_id).await;
                }
                Some(Command::DeclineCall { call_id }) => {
                    actor.run_call_decline(call_id).await;
                }
                Some(Command::EndCall { call_id }) => {
                    actor.run_call_end(call_id).await;
                }
                Some(Command::SetCallMuted { call_id, muted }) => {
                    actor.run_call_set_muted(call_id, muted).await;
                }
                Some(Command::PinMessage {
                    chat,
                    target_id,
                    pinned,
                }) => {
                    actor.run_msg_op(chat, target_id, MsgOp::Pin { pinned }).await;
                }
                Some(Command::VotePoll {
                    chat,
                    poll_id,
                    option,
                }) => {
                    actor.run_structured_vote(chat, poll_id, option).await;
                }
                Some(Command::RespondEvent {
                    chat,
                    event_id,
                    response,
                    extra_guests,
                }) => {
                    actor
                        .run_structured_rsvp(chat, event_id, response, extra_guests)
                        .await;
                }
                Some(Command::CreatePoll {
                    chat,
                    question,
                    options,
                    selectable_count,
                }) => {
                    actor
                        .run_structured_create_poll(chat, question, options, selectable_count)
                        .await;
                }
                Some(Command::CreateEvent {
                    chat,
                    name,
                    description,
                    start_ms,
                    end_ms,
                    location_name,
                    join_link,
                    lat,
                    lng,
                    scheduled_call,
                    extra_guests_allowed,
                }) => {
                    actor
                        .run_structured_create_event(
                            chat,
                            name,
                            description,
                            start_ms,
                            end_ms,
                            location_name,
                            join_link,
                            lat,
                            lng,
                            scheduled_call,
                            extra_guests_allowed,
                        )
                        .await;
                }
                Some(Command::SendLocation {
                    req_id,
                    chat,
                    lat,
                    lng,
                    name,
                    address,
                }) => {
                    actor.run_send_location(req_id, chat, lat, lng, name, address).await;
                }
                Some(Command::CreateGroup { subject, participants }) => {
                    actor.run_create_group(subject, participants).await;
                }
                Some(Command::GroupMutate { chat, mutation }) => {
                    actor.run_group_mutate(chat, mutation).await;
                }
                Some(Command::FetchInviteLink { chat, reset }) => {
                    actor.run_fetch_invite_link(chat, reset).await;
                }
                Some(Command::JoinGroup { code }) => {
                    actor.run_join_group(code).await;
                }
                // Task 22 (wave-4 core): dispatch to the per-domain backend
                // stubs; each answers `Unsupported` until its lot lands.
                Some(Command::PostStatusText {
                    req_id,
                    body,
                    background_argb,
                    font,
                    privacy,
                }) => {
                    let cmd = Command::PostStatusText {
                        req_id,
                        body,
                        background_argb,
                        font,
                        privacy,
                    };
                    actor
                        .run_status(cmd, move |e| {
                            Some(ModelDelta::StatusPosted {
                                req_id,
                                status_id: None,
                                error: Some(e),
                            })
                        })
                        .await;
                }
                Some(Command::PostStatusImage {
                    req_id,
                    media_id,
                    caption,
                    privacy,
                }) => {
                    let cmd = Command::PostStatusImage {
                        req_id,
                        media_id,
                        caption,
                        privacy,
                    };
                    actor
                        .run_status(cmd, move |e| {
                            Some(ModelDelta::StatusPosted {
                                req_id,
                                status_id: None,
                                error: Some(e),
                            })
                        })
                        .await;
                }
                Some(Command::PostStatusVideo {
                    req_id,
                    media_id,
                    caption,
                    privacy,
                }) => {
                    let cmd = Command::PostStatusVideo {
                        req_id,
                        media_id,
                        caption,
                        privacy,
                    };
                    actor
                        .run_status(cmd, move |e| {
                            Some(ModelDelta::StatusPosted {
                                req_id,
                                status_id: None,
                                error: Some(e),
                            })
                        })
                        .await;
                }
                Some(Command::RevokeStatus { req_id, status_id }) => {
                    let cmd = Command::RevokeStatus {
                        req_id,
                        status_id: status_id.clone(),
                    };
                    actor
                        .run_status(cmd, move |e| {
                            Some(ModelDelta::StatusPosted {
                                req_id,
                                status_id: Some(status_id),
                                error: Some(e),
                            })
                        })
                        .await;
                }
                Some(Command::SetStatusPrivacy { req_id, privacy }) => {
                    let cmd = Command::SetStatusPrivacy { req_id, privacy };
                    actor
                        .run_status(cmd, move |e| {
                            Some(ModelDelta::StatusPosted {
                                req_id,
                                status_id: None,
                                error: Some(e),
                            })
                        })
                        .await;
                }
                Some(Command::SetStatusMute { jid, muted }) => {
                    let cmd = Command::SetStatusMute { jid, muted };
                    actor.run_status(cmd, |_| None).await;
                }
                Some(Command::FollowNewsletter { req_id, jid }) => {
                    let cmd = Command::FollowNewsletter { req_id, jid };
                    actor.dispatch_w4(
                        crate::backend::newsletter::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::UnfollowNewsletter { jid }) => {
                    let cmd = Command::UnfollowNewsletter { jid };
                    actor.dispatch_w4(
                        crate::backend::newsletter::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::RefreshNewsletters { req_id }) => {
                    let cmd = Command::RefreshNewsletters { req_id };
                    actor.dispatch_w4(
                        crate::backend::newsletter::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::LoadNewsletterMessages {
                    jid,
                    before_ts_ms,
                    count,
                }) => {
                    let cmd = Command::LoadNewsletterMessages {
                        jid,
                        before_ts_ms,
                        count,
                    };
                    actor.dispatch_w4(
                        crate::backend::newsletter::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::SendNewsletterReaction { jid, msg_id, emoji }) => {
                    let cmd = Command::SendNewsletterReaction {
                        jid,
                        msg_id,
                        emoji,
                    };
                    actor.dispatch_w4(
                        crate::backend::newsletter::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::CreateNewsletter {
                    req_id,
                    name,
                    description,
                }) => {
                    let cmd = Command::CreateNewsletter {
                        req_id,
                        name,
                        description,
                    };
                    actor.dispatch_w4(
                        crate::backend::newsletter::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::UpdateNewsletter {
                    req_id,
                    jid,
                    name,
                    description,
                }) => {
                    let cmd = Command::UpdateNewsletter {
                        req_id,
                        jid,
                        name,
                        description,
                    };
                    actor.dispatch_w4(
                        crate::backend::newsletter::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                // Task 27: contacts search + security code (async over
                // the link; `ContactSearchDone` fires on success and on
                // failure so a waiting search UI never hangs).
                Some(Command::SearchContacts { req_id, query }) => {
                    match crate::backend::contacts::search_contacts(
                        &actor.deps.link,
                        &actor.db,
                        &query,
                    )
                    .await
                    {
                        Ok(_) => actor.emit(DomainEvent::Delta(ModelDelta::ContactSearchDone {
                            req_id,
                        })),
                        Err(e) => {
                            actor.error(e, "contact search failed");
                            actor.emit(DomainEvent::Delta(ModelDelta::ContactSearchDone {
                                req_id,
                            }));
                        }
                    }
                }
                Some(Command::SecurityCode { jid }) => {
                    match crate::backend::contacts::security_code(&actor.deps.link, &jid).await {
                        Ok(code) => actor.emit(DomainEvent::Delta(ModelDelta::SecurityCode {
                            jid,
                            code,
                        })),
                        Err(e) => actor.error(e, "security code failed"),
                    }
                }
                // Task 27: own-profile edits (link first, then store;
                // `SelfProfileChanged` on success, explicit error else).
                Some(Command::SetSelfName { req_id: _, name }) => {
                    match &actor.reg.active {
                        Some(account_id) => {
                            match crate::backend::profile::set_self_name(
                                &actor.deps.link,
                                &actor.db,
                                account_id,
                                &name,
                            )
                            .await
                            {
                                Ok(delta) => actor.emit(DomainEvent::Delta(delta)),
                                Err(e) => actor.error(e, "self profile update failed"),
                            }
                        }
                        None => actor.error(ErrorCode::Internal, "no active account"),
                    }
                }
                Some(Command::SetSelfAbout { req_id: _, about }) => {
                    match &actor.reg.active {
                        Some(account_id) => {
                            match crate::backend::profile::set_self_about(
                                &actor.deps.link,
                                &actor.db,
                                account_id,
                                &about,
                            )
                            .await
                            {
                                Ok(delta) => actor.emit(DomainEvent::Delta(delta)),
                                Err(e) => actor.error(e, "self profile update failed"),
                            }
                        }
                        None => actor.error(ErrorCode::Internal, "no active account"),
                    }
                }
                Some(Command::SetSelfPhoto { req_id: _, path }) => {
                    let account_id = actor.reg.active.clone();
                    match account_id {
                        Some(account_id) => {
                            let media_dir =
                                account_paths(&actor.deps.root, &account_id).media;
                            match crate::backend::profile::set_self_photo(
                                &actor.deps.link,
                                &actor.db,
                                &media_dir,
                                &account_id,
                                &path,
                            )
                            .await
                            {
                                Ok(delta) => {
                                    actor.emit(DomainEvent::Delta(delta));
                                    actor.emit(DomainEvent::Delta(ModelDelta::AvatarChanged {
                                        jid: actor.own_jid_for_avatar(&account_id),
                                    }));
                                }
                                Err(e) => actor.error(e, "self profile update failed"),
                            }
                        }
                        None => {
                            actor.error(ErrorCode::Internal, "no active account")
                        }
                    }
                }
                Some(Command::RemoveSelfPhoto { req_id: _ }) => {
                    let account_id = actor.reg.active.clone();
                    match account_id {
                        Some(account_id) => {
                            match crate::backend::profile::remove_self_photo(
                                &actor.deps.link,
                                &actor.db,
                                &account_id,
                            )
                            .await
                            {
                                Ok(delta) => {
                                    actor.emit(DomainEvent::Delta(delta));
                                    actor.emit(DomainEvent::Delta(ModelDelta::AvatarChanged {
                                        jid: actor.own_jid_for_avatar(&account_id),
                                    }));
                                }
                                Err(e) => actor.error(e, "self profile update failed"),
                            }
                        }
                        None => {
                            actor.error(ErrorCode::Internal, "no active account")
                        }
                    }
                }
                Some(Command::BlockUser { req_id, jid }) => {
                    let cmd = Command::BlockUser { req_id, jid };
                    actor.dispatch_w4(
                        crate::backend::privacy::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::UnblockUser { jid }) => {
                    let cmd = Command::UnblockUser { jid };
                    actor.dispatch_w4(
                        crate::backend::privacy::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::RefreshBlocklist { req_id }) => {
                    let cmd = Command::RefreshBlocklist { req_id };
                    actor.dispatch_w4(
                        crate::backend::privacy::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::SetPrivacy {
                    req_id,
                    category,
                    value,
                }) => {
                    let cmd = Command::SetPrivacy {
                        req_id,
                        category,
                        value,
                    };
                    actor.dispatch_w4(
                        crate::backend::privacy::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::RefreshPrivacy { req_id }) => {
                    let cmd = Command::RefreshPrivacy { req_id };
                    actor.dispatch_w4(
                        crate::backend::privacy::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        ),
                        |_| None,
                    );
                }
                Some(Command::CreateLabel {
                    req_id,
                    id,
                    name,
                    color,
                }) => {
                    let cmd = Command::CreateLabel {
                        req_id,
                        id,
                        name,
                        color,
                    };
                    actor.dispatch_w4(
                        crate::backend::labels::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        )
                        .await,
                        |_| None,
                    );
                }
                Some(Command::DeleteLabel { label_id }) => {
                    let cmd = Command::DeleteLabel { label_id };
                    actor.dispatch_w4(
                        crate::backend::labels::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        )
                        .await,
                        |_| None,
                    );
                }
                Some(Command::ApplyChatLabels { jid, label_ids }) => {
                    let cmd = Command::ApplyChatLabels { jid, label_ids };
                    actor.dispatch_w4(
                        crate::backend::labels::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        )
                        .await,
                        |_| None,
                    );
                }
                Some(Command::SetQuickReply {
                    id,
                    shortcut,
                    body,
                }) => {
                    let cmd = Command::SetQuickReply { id, shortcut, body };
                    actor.dispatch_w4(
                        crate::backend::labels::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        )
                        .await,
                        |_| None,
                    );
                }
                Some(Command::DeleteQuickReply { id }) => {
                    let cmd = Command::DeleteQuickReply { id };
                    actor.dispatch_w4(
                        crate::backend::labels::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        )
                        .await,
                        |_| None,
                    );
                }
                Some(Command::ScheduleMessage {
                    req_id,
                    chat,
                    body,
                    quoted_id,
                    due_ts_ms,
                }) => {
                    let cmd = Command::ScheduleMessage {
                        req_id,
                        chat,
                        body,
                        quoted_id,
                        due_ts_ms,
                    };
                    actor.dispatch_w4(
                        crate::backend::scheduled::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        )
                        .await,
                        |_| None,
                    );
                }
                Some(Command::CancelScheduled { id }) => {
                    let cmd = Command::CancelScheduled { id };
                    actor.dispatch_w4(
                        crate::backend::scheduled::handle_command(
                            cmd,
                            &actor.deps.link,
                            &actor.db,
                        )
                        .await,
                        |_| None,
                    );
                }
                // Task 35: bots directory + spam report (async over the
                // link; the handlers always answer their delta, success
                // or failure, so a waiting page never hangs).
                Some(Command::ReportSpam { req_id, jid }) => {
                    let delta =
                        crate::backend::bots::report_spam(&actor.deps.link, req_id, &jid).await;
                    actor.emit(DomainEvent::Delta(delta));
                }
                Some(Command::RefreshBots { req_id }) => {
                    let delta = crate::backend::bots::refresh_bots(&actor.deps.link, req_id).await;
                    actor.emit(DomainEvent::Delta(delta));
                }
                Some(Command::FetchBusinessProfile { jid }) => {
                    let cmd = Command::FetchBusinessProfile { jid };
                    actor.run_business(cmd).await;
                }
                Some(Command::FetchCatalog { jid, after }) => {
                    let cmd = Command::FetchCatalog { jid, after };
                    actor.run_business(cmd).await;
                }
                Some(Command::FetchOrder { chat, msg_id }) => {
                    let cmd = Command::FetchOrder { chat, msg_id };
                    actor.run_business(cmd).await;
                }
                Some(Command::SetLinkPreviewsDisabled { disabled }) => {
                    // Task 36: async over the link (the crate setter is
                    // the only app-state settings setter in the pinned
                    // crate); a failure surfaces explicitly, never silently.
                    let cmd = Command::SetLinkPreviewsDisabled { disabled };
                    if let Err(e) = crate::backend::settings_sync::handle_command(
                        cmd,
                        &actor.deps.link,
                        &actor.db,
                    )
                    .await
                    {
                        actor.error(e, "could not update the link previews setting");
                    }
                }
                Some(Command::ReconnectSession) => actor.run_reconnect_session().await,
                Some(Command::Logout) => actor.logout().await,
            },
            _ = scheduled_tick.tick() => actor.run_scheduled_sweep().await,
            ev = recv_link(&mut actor.link_rx) => match ev {
                Some(ev) => actor.on_link_event(ev).await,
                None => actor.link_rx = None,
            },
        }
    }
}

async fn recv_link(rx: &mut Option<mpsc::UnboundedReceiver<DomainEvent>>) -> Option<DomainEvent> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// True when `path` exists and holds bytes (M-C4 key-loss guard): a
/// zero-byte placeholder is not existing data, a non-empty file is.
fn db_file_has_data(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() > 0)
}

/// True when some DM row still shows an empty or phone-fallback name: the
/// mirror missed contact sources (restored database, dropped events) and a
/// contact-collection snapshot may repair it. Group rows resolve through
/// subjects, never through contacts, so they never count.
fn mirror_needs_contact_resync(conn: &rusqlite::Connection) -> bool {
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT jid, name FROM chats")
        .and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    rows.into_iter().any(|(jid, name)| {
        !crate::store::names::is_group_jid(&jid)
            && (name.trim().is_empty() || crate::store::names::is_fallback_name(&jid, &name))
    })
}

impl Actor {
    fn emit(&self, ev: DomainEvent) {
        self.deps.sink.emit(ev);
    }

    fn error(&self, code: ErrorCode, message: impl Into<String>) {
        self.emit(DomainEvent::Error {
            code,
            message: message.into(),
        });
    }

    /// Task 23 live status dispatch: run the async status handler against
    /// the link's [`StatusLink`](super::status::StatusLink) when one is
    /// live, else fall back to the sync shim (local mute/privacy persists,
    /// explicit `Unsupported` for post/revoke — the Task-22 stub contract
    /// the core dispatch test pins). Results surface exactly like
    /// `dispatch_w4` (correlated `StatusPosted` on error).
    async fn run_status(
        &mut self,
        cmd: Command,
        on_err: impl FnOnce(ErrorCode) -> Option<ModelDelta>,
    ) {
        if let Some(deps) = self.status_deps().await {
            let result = crate::backend::status::run_status_command(&deps, cmd).await;
            self.dispatch_w4(result, on_err);
            return;
        }
        let link = self.deps.link.clone();
        let db = self.db.clone();
        self.dispatch_w4(
            crate::backend::status::handle_command(cmd, &link, &db),
            on_err,
        );
    }

    /// `StatusDeps` for the live path: shared DB + status link + own PN
    /// JID + retained media key/dir (media posts decrypt the local cache).
    /// `None` while unprepared, unlinked, or the account has no PN yet.
    async fn status_deps(&self) -> Option<crate::backend::status::StatusDeps> {
        let db = self.db.clone()?;
        let link = self.deps.link.status_link().await?;
        let entry = self.active_entry()?;
        let pn = entry.pn.as_ref()?;
        let own_jid = if pn.contains('@') {
            pn.clone()
        } else {
            format!("{pn}@s.whatsapp.net")
        };
        let paths = account_paths(&self.deps.root, &entry.id);
        Some(crate::backend::status::StatusDeps {
            db,
            link,
            own_jid,
            file_key: self.file_key,
            media_dir: Some(paths.media),
        })
    }

    /// Task 34 live business dispatch: run the async business handler
    /// against the link's [`BusinessLink`](super::business::BusinessLink)
    /// when one is live (it emits its own delta), else fall back to the
    /// sync shim (cached profile reads, explicit `Unsupported` otherwise).
    async fn run_business(&mut self, cmd: Command) {
        if let (Some(db), Some(link)) = (self.db.clone(), self.deps.link.business_link().await) {
            let deps = crate::backend::business::BusinessDeps {
                db,
                link,
                sink: self.deps.sink.clone(),
            };
            if let Err(e) = crate::backend::business::run_business_command(&deps, cmd).await {
                self.error(e, "business fetch failed");
            }
            return;
        }
        let link = self.deps.link.clone();
        let db = self.db.clone();
        self.dispatch_w4(
            crate::backend::business::handle_command(cmd, &link, &db),
            |_| None,
        );
    }

    /// Task 22 dispatch for wave-4 stub commands: run the owning backend
    /// module's `handle_command` and surface its result. `on_err` maps the
    /// stub's `ErrorCode` onto the correlated delta for commands whose
    /// delta carries one (`StatusPosted`, `BotsChanged`); anything else
    /// becomes an explicit `Error` event — never silent, never a panic.
    fn dispatch_w4(
        &self,
        result: Result<Option<ModelDelta>, ErrorCode>,
        on_err: impl FnOnce(ErrorCode) -> Option<ModelDelta>,
    ) {
        match result {
            Ok(Some(delta)) => self.emit(DomainEvent::Delta(delta)),
            Ok(None) => {}
            Err(e) => {
                let err = e.clone();
                match on_err(e) {
                    Some(delta) => self.emit(DomainEvent::Delta(delta)),
                    None => self.error(err, "command failed"),
                }
            }
        }
    }

    /// Own PN JID for `AvatarChanged` deltas after a self-photo edit
    /// (empty when the registry has no number; models treat an unknown
    /// JID as a no-op refresh and AppController re-reads the store).
    fn own_jid_for_avatar(&self, account_id: &str) -> String {
        self.reg
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .and_then(|a| a.pn.as_ref())
            .map(|pn| format!("{pn}@s.whatsapp.net"))
            .unwrap_or_default()
    }

    fn active_entry(&self) -> Option<&AccountEntry> {
        let id = self.reg.active.as_deref()?;
        self.reg.accounts.iter().find(|a| a.id == id)
    }

    fn save(&self) {
        if let Err(e) = save_registry(&self.deps.root, &self.reg) {
            self.error(ErrorCode::Storage, e.to_string());
        }
    }

    async fn startup(&mut self) {
        // W3/T15 (D3): a retained server-logged-out account replays its
        // `LoggedOut` (message persisted) instead of plain onboarding, so
        // the offline screen survives restarts. History stays readable:
        // nothing is wiped and the link simply never starts.
        if let Some(entry) = self.active_entry()
            && !entry.paired
            && let Some(message) = entry.logout_message.clone()
        {
            self.emit(DomainEvent::LoggedOut {
                account_id: entry.id.clone(),
                reason: "LoggedOut".into(),
                message,
            });
            return;
        }
        let Some(id) = self
            .active_entry()
            .filter(|a| a.paired)
            .map(|a| a.id.clone())
        else {
            self.emit(DomainEvent::NeedsOnboarding);
            return;
        };
        let paths = account_paths(&self.deps.root, &id);
        let Some((key, db)) = self.prepare(&paths, &id).await else {
            return;
        };
        self.db = Some(db);
        self.publish_db(&paths.app_db, &key);
        self.emit(DomainEvent::Connecting);
        self.start_link(&paths, &key, None).await;
    }

    /// Publish the active `app.db` for the Qt models (which must never see
    /// the key through QML) and wake them via `DatabaseReady`.
    fn publish_db(&self, app_db: &std::path::Path, key: &DbKey) {
        set_active_db(app_db, &key.to_hex());
        self.emit(DomainEvent::DatabaseReady);
    }

    /// Key, then `app.db` at schema v1 (migrations applied). Never opens a
    /// database without a key. Returns the key plus the shared handle the
    /// Task 5 intake persists through. Already-imported chats with empty
    /// names are backfilled once here, so they gain names without re-pairing.
    /// Also retains the key bytes for the P2-1 encrypted media cache.
    async fn prepare(&mut self, paths: &AccountPaths, id: &str) -> Option<(DbKey, SharedDb)> {
        self.fresh_key = None;
        // M-C4 (F5a): never mint over existing data. A lost keystore entry
        // with non-empty `app.db`/`whatsapp.db` on disk means the account
        // already holds history sealed under the lost key; minting a new
        // one would fail `WrongKey` forever. Surface a distinct KeyLost
        // error instead — fresh pairing (no data files yet) still mints.
        let key = match self.deps.keys.get(id).await {
            Ok(Some(k)) => k,
            Ok(None) => {
                if db_file_has_data(&paths.app_db) || db_file_has_data(&paths.whatsapp_db) {
                    self.error(
                        ErrorCode::Keystore,
                        "database key missing for existing account data; \
                         refusing to mint a new key",
                    );
                    return None;
                }
                match get_or_create_key(self.deps.keys.as_ref(), id).await {
                    Ok(k) => {
                        // W3/T16: remember the mint so a later failure in
                        // this `prepare` can delete the orphan instead of
                        // leaking it (only ever a just-minted key).
                        self.fresh_key = Some(id.to_string());
                        k
                    }
                    Err(e) => {
                        self.error(ErrorCode::Keystore, e.to_string());
                        return None;
                    }
                }
            }
            Err(e) => {
                self.error(ErrorCode::Keystore, e.to_string());
                return None;
            }
        };
        self.file_key = Some(key.0);
        match open_p1(&paths.app_db, &key.to_hex()) {
            Ok(conn) => {
                let filled = crate::store::names::backfill_chat_names(&conn);
                if !filled.is_empty() {
                    log::info!("backfilled {} chat name(s) at startup", filled.len());
                }
                // T24: optimistic sends orphaned by a previous crash
                // become retryable `failed` before anything reads them.
                match super::send::sweep_orphaned_pending(&conn) {
                    Ok(0) => {}
                    Ok(n) => {
                        log::info!("swept {n} orphaned pending send(s) to failed at startup")
                    }
                    Err(e) => self.error(ErrorCode::Storage, e.to_string()),
                }
                Some((key, Arc::new(std::sync::Mutex::new(conn))))
            }
            Err(e) => {
                self.error(ErrorCode::Storage, e.to_string());
                None
            }
        }
    }

    async fn start_link(&mut self, paths: &AccountPaths, key: &DbKey, mode: Option<PairMode>) {
        let (tx, rx) = mpsc::unbounded_channel();
        self.link_rx = Some(rx);
        // M-I2 (F5a): hand the session our own `app.db` handle so hooks
        // and actor share one connection (`prepare` already set `db`).
        if let Err(e) = self
            .deps
            .link
            .start_with_db(paths, key, mode, tx, self.db.clone())
            .await
        {
            self.link_rx = None;
            self.error(ErrorCode::Link, e);
        }
    }

    async fn start_pairing(&mut self, mode: PairMode) {
        self.last_pair_mode = Some(mode.clone());
        // A paired active entry resumes instead of spawning an orphan second
        // entry (P0 Important): the failure that dropped the link (e.g. the
        // keystore down at relaunch) leaves the account itself intact, so the
        // pairing-page retry is a resume with no mode.
        if let Some(entry) = self.active_entry()
            && entry.paired
        {
            let id = entry.id.clone();
            let paths = account_paths(&self.deps.root, &id);
            let Some((key, db)) = self.prepare(&paths, &id).await else {
                return;
            };
            self.db = Some(db);
            self.publish_db(&paths.app_db, &key);
            self.deps.link.stop().await;
            self.link_rx = None;
            self.emit(DomainEvent::Connecting);
            self.start_link(&paths, &key, None).await;
            return;
        }
        let reuse = self
            .active_entry()
            .filter(|a| !a.paired)
            .map(|a| a.id.clone());
        let created = reuse.is_none();
        let id = match reuse {
            Some(id) => id,
            None => {
                let id = new_account_id();
                if let Err(e) = create_account_dir(&self.deps.root, &id) {
                    self.error(ErrorCode::Storage, e.to_string());
                    return;
                }
                let created_unix = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                self.reg.accounts.push(AccountEntry {
                    id: id.clone(),
                    pn: None,
                    paired: false,
                    created_unix,
                    logout_message: None,
                });
                self.reg.active = Some(id.clone());
                self.save();
                id
            }
        };
        let paths = account_paths(&self.deps.root, &id);
        let Some((key, db)) = self.prepare(&paths, &id).await else {
            if created && let Err(e) = remove_account(&self.deps.root, &mut self.reg, &id) {
                log::warn!("could not remove account after failure: {e}");
            }
            // W3/T16: a key minted by the failed `prepare` has no database
            // sealing anything — delete it instead of leaking the secret.
            if self.fresh_key.as_deref() == Some(id.as_str())
                && let Err(e) = self.deps.keys.delete(&id).await
            {
                log::warn!("could not delete orphaned account key: {e}");
            }
            return;
        };
        self.db = Some(db);
        self.publish_db(&paths.app_db, &key);
        self.deps.link.stop().await;
        self.link_rx = None;
        self.start_link(&paths, &key, Some(mode)).await;
    }

    async fn on_link_event(&mut self, ev: DomainEvent) {
        self.check_dropped();
        match ev {
            DomainEvent::Paired { pn, .. } => {
                let Some(id) = self.reg.active.clone() else {
                    return;
                };
                if let Some(a) = self.reg.accounts.iter_mut().find(|a| a.id == id) {
                    a.paired = true;
                    a.pn = pn.clone();
                    // Re-pairing a retained account clears the logout mark (D3).
                    a.logout_message = None;
                }
                self.save();
                self.emit(DomainEvent::Paired { account_id: id, pn });
                // W3/T17 (WN `PairSuccess → Syncing`): history sync runs
                // between Paired and Connected; senders stay blocked
                // until the crate reports `Connected`.
                self.emit(DomainEvent::Syncing);
            }
            DomainEvent::LoggedOut {
                reason, message, ..
            } => self.retain_logged_out(reason, message).await,
            DomainEvent::MessageReceived { messages } => self.intake_messages(messages).await,
            DomainEvent::ReceiptChanged { receipts } => self.intake_receipts(receipts),
            DomainEvent::ContactChanged {
                jid,
                full_name,
                first_name,
                lid_jid,
                pn_jid,
            } => {
                self.intake_contact(jid, full_name, first_name, lid_jid, pn_jid)
                    .await;
            }
            DomainEvent::BusinessNameChanged { jid, verified_name } => {
                self.intake_business_name(jid, verified_name).await;
            }
            DomainEvent::GroupChanged {
                jid,
                subject,
                parts,
            } => {
                self.intake_group(jid, subject, parts).await;
            }
            DomainEvent::Connected => {
                // M-I4 (F5a): purge disappearing-message rows past their
                // deadline (fast local DELETE, safe inline).
                self.sweep_expired_now();
                // M-I1 (F5a): forward `Connected` FIRST — a slow contact
                // resync or name refresh must not stall the connect (the
                // serial loop awaits inline otherwise). The crate serves
                // a contact snapshot now, so resync + refresh + the avatar
                // sweep run as spawned work right behind the forward.
                self.emit(DomainEvent::Connected);
                self.spawn_connect_work();
            }
            DomainEvent::HistorySynced {
                sync_type,
                progress,
            } => {
                // F4: surface sync progress for the history import (0-100, when
                // the crate reports it) so the UI can replace the idle
                // empty-state text; the metadata event still forwards.
                if let Some(p) = progress {
                    self.emit(DomainEvent::SyncProgress {
                        done: p as u64,
                        total: 100,
                    });
                }
                self.emit(DomainEvent::HistorySynced {
                    sync_type,
                    progress,
                });
                // Terminal notification: the chunk import above already ran,
                // so name sources that landed late resolve now.
                if progress.is_none() {
                    self.refresh_names().await;
                }
            }
            ev @ (DomainEvent::PinChanged { .. }
            | DomainEvent::MuteChanged { .. }
            | DomainEvent::ArchiveChanged { .. }
            | DomainEvent::LockChanged { .. }
            | DomainEvent::ChatReadChanged { .. }
            | DomainEvent::ChatDeleted { .. }
            | DomainEvent::ChatCleared { .. }) => self.intake_chat_action(ev).await,
            ev @ (DomainEvent::MessageStarred { .. } | DomainEvent::MessageDeleted { .. }) => {
                self.intake_msg_op(ev).await;
            }
            other => self.emit(other),
        }
    }

    /// Surface event-mailbox drops instead of hiding them: a full Bot mailbox
    /// drops events the receipt already covered, so every increase becomes an
    /// explicit `Error{Internal}` (the durable store is unaffected — only the
    /// notification was lost).
    fn check_dropped(&mut self) {
        let dropped = self.deps.link.dropped_full();
        if dropped > self.last_dropped {
            self.last_dropped = dropped;
            self.error(
                ErrorCode::Internal,
                format!("link event mailbox dropped {dropped} event(s); durable store unaffected"),
            );
        }
    }

    /// Idempotent message intake: the durability hook already committed the
    /// same rows on the production path, and `upsert_message` is
    /// insert-or-ignore, so hook redelivery and history replay converge.
    /// Emits one `MessagesInserted` delta per chat that received messages —
    /// counted from the batch, not from `upsert_message`'s return value,
    /// which is `false` for every row the hook already persisted.
    /// Unmapped LID chats/senders get one crate-cache resolution each.
    async fn intake_messages(&mut self, messages: Vec<ReceivedMessage>) {
        if messages.is_empty() {
            return;
        }
        let Some(db) = self.db.as_ref() else { return };
        let mut lids: Vec<String> = Vec::new();
        // M-C1 (F5a): auto-download candidates collected under the lock
        // (kind + indexed size), fired through the deduped download spawn
        // after the batch lands.
        let mut auto_download: Vec<String> = Vec::new();
        {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let policy = super::media::auto_download_policy(&conn);
            let mut received: HashMap<&str, usize> = HashMap::new();
            let mut changed: Vec<(String, String)> = Vec::new();
            for m in &messages {
                // Task 23: `status@broadcast` traffic folds into
                // `store::status` below, never into the chat timeline.
                let is_status = m.chat == crate::backend::status::STATUS_BROADCAST_JID;
                if !is_status {
                    // Backstop for paths where the hook did not run (e.g. direct
                    // event injection): idempotent, and a no-op when the hook
                    // already committed the row. Chat metadata (`last_ts`/`unread`)
                    // only moves on actual inserts inside `upsert_message`.
                    // Task 19: edits/revokes/reactions apply in place and refresh
                    // off `MessageChanged`; only fresh traffic counts as inserted.
                    match super::messages::message_ops::intake_received(&conn, m) {
                        None if m.op == super::messages::ReceivedOp::Insert => {
                            *received.entry(m.chat.as_str()).or_default() += 1;
                        }
                        None => {}
                        Some((chat, msg_id)) => changed.push((chat, msg_id)),
                    }
                }
                // Inbound senders only (own messages carry our own push
                // name): ranked chain fills an empty or fallback DM chat
                // name, never a better one, and the push name lands on the
                // sender's contact row too. Status senders keep the push
                // name but never name the broadcast chat.
                if !m.from_me {
                    if !is_status {
                        ensure_chat_name(&conn, &m.chat, &m.push_name);
                    }
                    crate::store::names::note_push_name(&conn, &m.sender, &m.push_name);
                }
                if m.op == super::messages::ReceivedOp::Insert
                    && let Some(mid) = &m.media_id
                    && let Some(mrow) = crate::store::media::get_media(&conn, mid)
                    && super::media::should_auto_download_with_policy(&m.kind, mrow.size, &policy)
                    && !auto_download.contains(mid)
                {
                    auto_download.push(mid.clone());
                }
                for jid in [&m.chat, &m.sender] {
                    let canon = crate::store::chats::resolve_canonical(&conn, jid);
                    if crate::store::names::domain_part(&canon) == "lid"
                        && crate::store::chats::pn_for_lid(&conn, &canon).is_none()
                        && !lids.contains(&canon)
                    {
                        lids.push(canon);
                    }
                }
            }
            for (chat, rows) in received {
                self.emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
                    chat: chat.to_string(),
                    rows,
                }));
            }
            for (chat, msg_id) in changed {
                self.emit(DomainEvent::Delta(ModelDelta::MessageChanged {
                    chat,
                    msg_id,
                }));
            }
            // Task 23: fold this batch's status traffic into the status
            // store; each changed sender refreshes the Updates model.
            let status_messages: Vec<ReceivedMessage> = messages
                .iter()
                .filter(|m| m.chat == crate::backend::status::STATUS_BROADCAST_JID)
                .cloned()
                .collect();
            if !status_messages.is_empty() {
                for sender in
                    crate::backend::status::intake_status_messages(&conn, &status_messages)
                {
                    self.emit(DomainEvent::Delta(ModelDelta::StatusChanged { sender }));
                }
            }
        }
        for mid in auto_download {
            self.download_media(mid);
        }
        for lid in lids {
            self.maybe_learn_lid(&lid).await;
        }
    }

    /// Ask the crate's LID∼PN cache for `lid` (guarded on hits only —
    /// misses retry on later triggers, M-I10) and record a hit in
    /// `jid_alias`, so later traffic canonicalises to the phone JID and
    /// names resolve to a formatted number.
    async fn maybe_learn_lid(&self, lid: &str) {
        let Some(db) = self.db.clone() else { return };
        learn_lid(&self.deps.link, &db, &self.looked_up_lids, lid).await;
    }

    /// App-state contact intake: names flow through the ranked chain (contact
    /// row plus chat name, never worse-over-better; the LID∼PN pair links),
    /// then both the contact model and the chat list refresh off the changed
    /// JID.
    async fn intake_contact(
        &mut self,
        jid: String,
        full_name: Option<String>,
        first_name: Option<String>,
        lid_jid: Option<String>,
        pn_jid: Option<String>,
    ) {
        if let Some(db) = self.db.as_ref() {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            crate::store::names::note_contact_name(
                &conn,
                &jid,
                full_name.as_deref(),
                first_name.as_deref(),
                lid_jid.as_deref(),
                pn_jid.as_deref(),
            );
        }
        self.maybe_learn_lid_for(&jid).await;
        // Task 27: name-less pings (`ContactUpdated`) carry no profile
        // fields — refetch about/business via `get_user_info` and upsert.
        if full_name.is_none()
            && first_name.is_none()
            && let Err(_e) =
                crate::backend::contacts::refresh_about(&self.deps.link, &self.db, &jid).await
        {
            // No JID/name/error detail in the log: profile fields stay private.
            log::warn!("contact about refresh failed");
        }
        // Profile notifications (incl. picture changes) revalidate the avatar.
        self.refresh_avatar_for(&jid);
        self.emit(DomainEvent::ContactChanged {
            jid: jid.clone(),
            full_name,
            first_name,
            lid_jid,
            pn_jid,
        });
        self.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid }));
    }

    /// Verified-business-name intake: the name flows through the ranked chain
    /// (contact row plus chat name, never worse-over-better), then the chat
    /// list refreshes off the changed JID.
    async fn intake_business_name(&mut self, jid: String, verified_name: String) {
        if let Some(db) = self.db.as_ref() {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            crate::store::names::note_business_name(&conn, &jid, &verified_name);
        }
        self.maybe_learn_lid_for(&jid).await;
        self.emit(DomainEvent::BusinessNameChanged {
            jid: jid.clone(),
            verified_name,
        });
        self.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid }));
    }

    /// One contact-collection snapshot per process, and only when the mirror
    /// looks stale (a DM still shows an empty or phone-fallback name): the
    /// crate's bootstrap already snapshots never-synced collections, so this
    /// repairs exactly the mirrors that missed it. A failure keeps the flag
    /// clear so the next connect retries; success (or a healthy mirror) sets
    /// it. Error detail stays out of the log: collection outcomes name
    /// collections only, failures name nothing.
    /// M-I1 (F5a): post-connect repair work as spawned tasks — contact
    /// resync (when the mirror shows phone numbers instead of names, one
    /// replay per process replays every contact through the ordinary
    /// intake path), the name refresh (the crate's LID∼PN cache is warm
    /// now: resolve stored LIDs, fetch missing group subjects, refill
    /// fallback names), and the avatar sweep (Task 5: self plus the most
    /// recent chats; the link can serve picture IQs now). Nothing here
    /// blocks the serial event loop.
    fn spawn_connect_work(&self) {
        if let Some(db) = self.db.clone() {
            let link = self.deps.link.clone();
            let sink = self.deps.sink.clone();
            let done = self.contact_resync_done.clone();
            let looked = self.looked_up_lids.clone();
            let fetched = self.fetched_groups.clone();
            tokio::spawn(async move {
                resync_if_stale(&db, &link, &done).await;
                refresh_names_inner(db, link, sink, &looked, &fetched).await;
            });
        }
        self.sync_avatars_bulk();
    }

    /// M-I4 (F5a): purge disappearing-message rows past their deadline.
    /// Called from the 1 s tick and on `Connected` (stamping `expires_at`
    /// happens in the store upsert).
    fn sweep_expired_now(&self) {
        let Some(db) = self.db.as_ref() else { return };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::messages::sweep_expired(&conn, now);
    }

    /// Resolve `jid` itself when it is an unmapped LID (contact events name
    /// the contact JID, which may be the LID side of a not-yet-learned pair).
    async fn maybe_learn_lid_for(&mut self, jid: &str) {
        let lid = if let Some(db) = self.db.as_ref() {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let canon = crate::store::chats::resolve_canonical(&conn, jid);
            if crate::store::names::domain_part(&canon) != "lid"
                || crate::store::chats::pn_for_lid(&conn, &canon).is_some()
            {
                return;
            }
            canon
        } else {
            return;
        };
        self.maybe_learn_lid(&lid).await;
    }

    /// Re-run the name repair pass when new sources may have landed (connect,
    /// history-sync completion): resolve stored `@lid` JIDs through the
    /// crate's LID∼PN cache, fetch missing group subjects (each once ever),
    /// refill empty/fallback stored names, and refresh every changed chat
    /// row. Converges: learned mappings migrate rows, the guards make
    /// repeats cheap, and the backfill only rewrites improving names.
    /// The work itself lives in [`refresh_names_inner`] so the connect
    /// path can spawn it off the event loop (M-I1).
    async fn refresh_names(&self) {
        let Some(db) = self.db.clone() else { return };
        refresh_names_inner(
            db,
            self.deps.link.clone(),
            self.deps.sink.clone(),
            &self.looked_up_lids,
            &self.fetched_groups,
        )
        .await;
    }

    /// Group intake: a subject-change notification applies immediately;
    /// otherwise a subject-less group costs the phone one group-info fetch,
    /// ever. Membership, metadata and timeline artifacts from the translated
    /// notification persist through the history intake path (idempotent on
    /// re-delivery). Either way the chat list refreshes off the changed JID.
    async fn intake_group(
        &mut self,
        jid: String,
        subject: Option<String>,
        parts: super::messages::GroupUpdateParts,
    ) {
        let mut applied: Option<String> = None;
        if let Some(db) = self.db.as_ref() {
            let clean = subject
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(s) = clean {
                let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::names::note_group_subject(&conn, &jid, &s);
                applied = Some(s);
            } else {
                let canon = {
                    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                    crate::store::chats::resolve_canonical(&conn, &jid)
                };
                let need = {
                    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                    crate::store::names::group_subject(&conn, &canon)
                        .trim()
                        .is_empty()
                        && self
                            .fetched_groups
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(canon.clone())
                };
                if need
                    && let Some(s) = self.deps.link.group_subject(canon).await
                    && !s.trim().is_empty()
                {
                    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                    crate::store::names::note_group_subject(&conn, &jid, &s);
                    applied = Some(s);
                }
            }
        }
        // Membership, metadata and timeline artifacts persist through the
        // shared history intake path (idempotent: redelivered notifications
        // converge on the same rows).
        let system_inserted = if let Some(db) = self.db.as_ref() {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let outcome = super::messages::history::intake_group_update(&conn, &jid, &parts);
            outcome.system_inserted
        } else {
            false
        };
        let subject = applied.or(subject);
        // Group notifications (incl. picture changes) revalidate the avatar.
        self.refresh_avatar_for(&jid);
        self.emit(DomainEvent::GroupChanged {
            jid: jid.clone(),
            subject,
            parts,
        });
        if system_inserted {
            self.emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
                chat: jid.clone(),
                rows: 1,
            }));
        }
        self.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid }));
    }

    /// Chats covered by the one-time post-connect avatar sweep (Task 5).
    /// Phone-side cost is one conditional IQ per chat; bytes only move when
    /// the picture is new or changed.
    const AVATAR_BULK_LIMIT: i64 = 32;
    /// Gap between two picture fetches inside one sweep (Task 5 rate limit:
    /// sequential, one at a time, no bursts at the phone).
    const AVATAR_FETCH_GAP: Duration = Duration::from_millis(150);

    /// Queue avatar fetches for `jids` on a spawned task (Task 5). JIDs
    /// already in flight are skipped; each task fetches sequentially with a
    /// gap. Never blocks the event loop, never touches the UI thread: the
    /// task writes the DB cache and emits `AvatarChanged` through the sink.
    fn spawn_avatar_sync(&self, jids: Vec<String>) {
        let Some(db) = self.db.clone() else { return };
        let Some(entry) = self.active_entry() else {
            return;
        };
        let account_id = entry.id.clone();
        let own_jid = entry.pn.clone().map(|pn| format!("{pn}@s.whatsapp.net"));
        let media_dir = account_paths(&self.deps.root, &account_id).media;
        let pending: Vec<String> = {
            let mut inflight = self
                .avatar_inflight
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            jids.into_iter()
                .filter(|j| !j.is_empty() && inflight.insert(j.clone()))
                .collect()
        };
        if pending.is_empty() {
            return;
        }
        let link = self.deps.link.clone();
        let sink = self.deps.sink.clone();
        let inflight = self.avatar_inflight.clone();
        tokio::spawn(async move {
            for (i, jid) in pending.iter().enumerate() {
                if i > 0 {
                    tokio::time::sleep(Self::AVATAR_FETCH_GAP).await;
                }
                avatar_one(
                    link.clone(),
                    db.clone(),
                    media_dir.clone(),
                    account_id.clone(),
                    own_jid.clone(),
                    jid.clone(),
                    sink.clone(),
                )
                .await;
                inflight
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(jid);
            }
        });
    }

    /// One-time post-connect sweep (Task 5): self plus the most recent chats.
    /// Every sweep costs one conditional IQ per chat; cached pictures
    /// short-circuit inside `avatar_one` before any byte download, so
    /// repeats move no bytes.
    fn sync_avatars_bulk(&self) {
        let Some(db) = self.db.as_ref() else { return };
        let own = self
            .active_entry()
            .and_then(|e| e.pn.clone())
            .map(|pn| format!("{pn}@s.whatsapp.net"));
        let mut jids: Vec<String> = own.into_iter().collect();
        {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            jids.extend(
                crate::store::chats::list_chats(
                    &conn,
                    crate::store::chats::ChatFilter::All,
                    Self::AVATAR_BULK_LIMIT,
                    0,
                )
                .into_iter()
                .map(|r| r.jid),
            );
        }
        self.spawn_avatar_sync(jids);
    }

    /// P2-1: download `media_id` into the encrypted cache on a spawned task
    /// (never blocks the event loop). Progress and completion arrive as
    /// `MediaProgress`/`MediaReady` deltas; failures as `Error{Link}` naming
    /// only the media id. Silently ignored without an active account.
    fn download_media(&self, media_id: String) {
        let (Some(db), Some(key), Some(account_id)) = (
            self.db.clone(),
            self.file_key,
            self.active_entry().map(|e| e.id.clone()),
        ) else {
            return;
        };
        // M-I7 (F5a): dedup like avatars — a second request for an
        // in-flight id is a no-op (the running transfer emits the ready).
        {
            let mut inflight = self
                .media_inflight
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !inflight.insert(media_id.clone()) {
                return;
            }
        }
        let media_dir = account_paths(&self.deps.root, &account_id).media;
        let link = super::media::transport_of(self.deps.link.clone());
        let sink = self.deps.sink.clone();
        let inflight = self.media_inflight.clone();
        let sem = self.media_sem.clone();
        // T23: register the cancel token before spawning so a
        // CancelMediaTransfer landing during the transfer finds it.
        let cancel = super::media::TransferCancel::new();
        self.media_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(media_id.clone(), cancel.clone());
        let cancels = self.media_cancels.clone();
        tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            let _ = super::media::ensure_cached_with_cancel(
                &link, &db, &media_dir, &key, &media_id, &sink, &cancel,
            )
            .await;
            cancels
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&media_id);
            inflight
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&media_id);
        });
    }

    /// T23: cancel the in-flight download of `media_id`, if any. The
    /// transfer stops at its next I/O checkpoint (spike S3) and the row
    /// lands `failed` with an explicit error — never a fake ready.
    fn cancel_media_transfer(&self, media_id: String) {
        let token = self
            .media_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&media_id);
        if let Some(token) = token {
            token.cancel();
        }
    }

    /// P2-1: upload a local file for sending on a spawned task. Indexes the
    /// CDN coordinates plus an encrypted local copy, then correlates the
    /// outcome by `req_id` as `SendResult`. The message send itself lands
    /// with the send path.
    fn upload_media(&self, req_id: u64, path: String, kind: String, mime: String) {
        let (Some(db), Some(key), Some(account_id)) = (
            self.db.clone(),
            self.file_key,
            self.active_entry().map(|e| e.id.clone()),
        ) else {
            return;
        };
        let media_dir = account_paths(&self.deps.root, &account_id).media;
        let link = super::media::transport_of(self.deps.link.clone());
        let sink = self.deps.sink.clone();
        tokio::spawn(async move {
            // M-I7 (F5a): stat + cap before reading — an over-cap file
            // errors here, before any bytes move to the CDN.
            let data =
                match super::media::read_upload_capped(std::path::Path::new(&path), &kind).await {
                    Ok(d) => d,
                    Err(e) => {
                        let code = e.error_code();
                        sink.emit(DomainEvent::Error {
                            code: code.clone(),
                            message: format!("media upload {req_id} cannot read sender file"),
                        });
                        sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                            req_id,
                            error: Some(code),
                        }));
                        return;
                    }
                };
            let error =
                super::media::upload_new(&link, &db, &media_dir, &key, data, &mime, &kind, &sink)
                    .await
                    .err()
                    .map(|e| e.error_code());
            sink.emit(DomainEvent::Delta(ModelDelta::SendResult { req_id, error }));
        });
    }

    /// M-C1 (F5a): upload + send one media file on a spawned task (like
    /// `upload_media`): stat+cap the file before reading, index the CDN
    /// coordinates via `media::upload_new`, then drive the send path
    /// (`send_media` inserts the pending row with kind/media_id set and
    /// adopts the server id). Every failure correlates by `req_id` as
    /// `SendResult`; the pending row appears only once bytes are hosted.
    #[allow(clippy::too_many_arguments)]
    fn send_media(
        &self,
        req_id: u64,
        chat: String,
        path: String,
        kind: String,
        mime: String,
        caption: String,
        view_once: bool,
    ) {
        let (Some(db), Some(key), Some(account_id)) = (
            self.db.clone(),
            self.file_key,
            self.active_entry().map(|e| e.id.clone()),
        ) else {
            self.error(ErrorCode::Storage, "no active database");
            self.emit(DomainEvent::Delta(ModelDelta::SendResult {
                req_id,
                error: Some(ErrorCode::Storage),
            }));
            return;
        };
        let own_id = self
            .active_entry()
            .and_then(|a| a.pn.clone())
            .map(|pn| format!("{pn}@s.whatsapp.net"))
            .unwrap_or_default();
        let media_dir = account_paths(&self.deps.root, &account_id).media;
        let transport = super::media::transport_of(self.deps.link.clone());
        let driver = self.deps.link.clone();
        let sink = self.deps.sink.clone();
        tokio::spawn(async move {
            let data =
                match super::media::read_upload_capped(std::path::Path::new(&path), &kind).await {
                    Ok(d) => d,
                    Err(e) => {
                        sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                            req_id,
                            error: Some(e.error_code()),
                        }));
                        return;
                    }
                };
            let row = match super::media::upload_new(
                &transport, &db, &media_dir, &key, data, &mime, &kind, &sink,
            )
            .await
            {
                Ok(r) => r,
                Err(e) => {
                    sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                        req_id,
                        error: Some(e.error_code()),
                    }));
                    return;
                }
            };
            let Some(uploaded) = super::media::uploaded_from_media_row(&row) else {
                sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                    req_id,
                    error: Some(ErrorCode::Internal),
                }));
                return;
            };
            let link: Arc<dyn super::send::SendLink> = match driver.send_link().await {
                Some(l) => l,
                None => Arc::new(super::send::NoLink),
            };
            let deps = super::send::SendDeps {
                db,
                link,
                sink,
                own_id,
            };
            drop(
                super::send::send_media(
                    &deps,
                    req_id,
                    &chat,
                    &kind,
                    &mime,
                    Some(&caption),
                    None,
                    view_once,
                    &row.id,
                    &uploaded,
                )
                .await,
            );
        });
    }

    /// M-C1 (F5a): open one view-once row exactly once (store side clears
    /// body/media); the timeline re-renders off `MessageChanged` either
    /// way, so an already-opened row refreshes harmlessly.
    fn consume_view_once(&self, chat: String, msg_id: String) {
        let Some(db) = self.db.as_ref() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let canon = {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let canon = crate::store::chats::resolve_canonical(&conn, &chat);
            crate::store::messages::consume_view_once(&conn, &canon, &msg_id);
            canon
        };
        self.emit(DomainEvent::Delta(ModelDelta::MessageChanged {
            chat: canon,
            msg_id,
        }));
    }

    /// M-C1 (F5a): re-send one `failed` outbound row under a fresh
    /// `pending-{req_id}` row: text rows resend their stored body/quoted,
    /// media rows resend their stored CDN coordinates through the media
    /// path. A missing row, a non-failed row, or missing media
    /// coordinates surface an explicit error — never a silent no-op.
    async fn run_retry_message(&self, chat: String, msg_id: String) {
        let Some(db) = self.db.clone() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let row = {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            crate::store::messages::message_by_id(&conn, &chat, &msg_id)
        };
        let Some(row) = row else {
            self.error(ErrorCode::Internal, "cannot retry: message not found");
            return;
        };
        if row.status != super::send::STATUS_FAILED {
            self.error(ErrorCode::Internal, "cannot retry: message is not failed");
            return;
        }
        let Some(deps) = self.send_deps().await else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let req_id = super::messages::next_req_id();
        if let Some(media_id) = &row.media_id {
            let media_row = {
                let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::media::get_media(&conn, media_id)
            };
            let uploaded = media_row
                .as_ref()
                .and_then(super::media::uploaded_from_media_row);
            let Some(uploaded) = uploaded else {
                self.error(ErrorCode::Internal, "cannot retry: media data missing");
                return;
            };
            let media_row = media_row.expect("checked above");
            drop(
                super::send::send_media(
                    &deps,
                    req_id,
                    &row.chat,
                    &row.kind,
                    &media_row.mime,
                    (!row.body.is_empty()).then_some(row.body.as_str()),
                    row.quoted_id.as_deref(),
                    row.view_once,
                    media_id,
                    &uploaded,
                )
                .await,
            );
        } else {
            drop(
                super::send::send_text(
                    &deps,
                    req_id,
                    &row.chat,
                    &row.body,
                    row.quoted_id.as_deref(),
                    &[],
                )
                .await,
            );
        }
    }

    /// Fire a PDO history-sync on-demand request at the phone. The answer
    /// arrives later as ordinary `HistorySync` events through the existing
    /// history import path (`import_history_sync`), which emits the deltas.
    async fn fetch_older_history(
        &self,
        chat: String,
        oldest_msg_id: String,
        from_me: bool,
        ts_ms: i64,
        count: i32,
    ) {
        if let Err(e) = self
            .deps
            .link
            .fetch_history(chat, oldest_msg_id, from_me, ts_ms, count)
            .await
        {
            self.error(ErrorCode::Link, e);
        }
    }

    /// Run one outgoing app-state chat action (Task 13): the link accepts
    /// the mutation first, then the store moves (`chat_actions::execute`);
    /// failures surface as explicit `Link` errors, never silently.
    async fn run_chat_action(&self, chat: String, action: ChatAction) {
        let Some(db) = self.db.clone() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let deps = super::messages::chat_actions::ActionDeps {
            db,
            link: self.deps.link.clone(),
            sink: self.deps.sink.clone(),
        };
        if let Err(e) = super::messages::chat_actions::execute(&deps, &chat, action).await {
            self.error(ErrorCode::Link, e);
        }
    }

    /// Owned inputs for the send path (F1a): the active `app.db`, a live
    /// send link — or [`NoLink`](super::send::NoLink) while offline so sends
    /// fail explicitly as `Link` instead of dropping silently — plus the
    /// delta sink and our own JID for outbound rows.
    async fn send_deps(&self) -> Option<super::send::SendDeps> {
        let db = self.db.clone()?;
        let link: Arc<dyn super::send::SendLink> = match self.deps.link.send_link().await {
            Some(link) => link,
            None => Arc::new(super::send::NoLink),
        };
        let own_id = self
            .active_entry()
            .and_then(|a| a.pn.clone())
            .map(|pn| format!("{pn}@s.whatsapp.net"))
            .unwrap_or_default();
        Some(super::send::SendDeps {
            db,
            link,
            sink: self.deps.sink.clone(),
            own_id,
        })
    }

    /// `Command::SendText` (F1a): queue the pending row and drive the link.
    /// Offline the row still lands as `failed` with `SendResult{Link}` —
    /// sends never go silent. Without a database the command errors as
    /// `Storage`, like the other store-backed commands.
    async fn run_send_text(
        &self,
        req_id: u64,
        chat: String,
        body: String,
        quoted_id: Option<String>,
        mentioned_jids: Vec<String>,
    ) {
        let Some(deps) = self.send_deps().await else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        // The outcome already surfaces on the delta path as `SendResult`
        // (M-I6: `send_text` also returns it for bulk callers).
        drop(
            super::send::send_text(
                &deps,
                req_id,
                &chat,
                &body,
                quoted_id.as_deref(),
                &mentioned_jids,
            )
            .await,
        );
    }

    /// T49: send one recorded voice note (`Command::SendVoiceNote`):
    /// decode the PCM16 WAV capture, prepare+encode OGG/Opus with
    /// waveform64 (`record.rs`), upload the bytes, then send as PTT
    /// (`record::send_ptt` stamps seconds/ptt/waveform). Every
    /// failure correlates by `req_id` as `SendResult`.
    fn run_send_voice_note(&self, req_id: u64, chat: String, path: String) {
        let (Some(db), Some(key), Some(account_id)) = (
            self.db.clone(),
            self.file_key,
            self.active_entry().map(|e| e.id.clone()),
        ) else {
            self.error(ErrorCode::Storage, "no active database");
            self.emit(DomainEvent::Delta(ModelDelta::SendResult {
                req_id,
                error: Some(ErrorCode::Storage),
            }));
            return;
        };
        let own_id = self
            .active_entry()
            .and_then(|a| a.pn.clone())
            .map(|pn| format!("{pn}@s.whatsapp.net"))
            .unwrap_or_default();
        let media_dir = account_paths(&self.deps.root, &account_id).media;
        let transport = super::media::transport_of(self.deps.link.clone());
        let driver = self.deps.link.clone();
        let sink = self.deps.sink.clone();
        tokio::spawn(async move {
            let fail_sink = sink.clone();
            let fail = move |code: ErrorCode| {
                fail_sink.emit(DomainEvent::Delta(ModelDelta::SendResult {
                    req_id,
                    error: Some(code),
                }));
            };
            let data = match super::media::read_upload_capped(std::path::Path::new(&path), "audio")
                .await
            {
                Ok(d) => d,
                Err(e) => {
                    fail(e.error_code());
                    return;
                }
            };
            let recorded = match super::record::decode_wav_pcm16(&data) {
                Ok(r) => r,
                Err(e) => {
                    sink.emit(DomainEvent::Error {
                        code: ErrorCode::Internal,
                        message: format!("voice note {req_id}: {e}"),
                    });
                    fail(ErrorCode::Internal);
                    return;
                }
            };
            let note = match super::record::prepare_and_encode(&recorded) {
                Ok(n) => n,
                Err(e) => {
                    sink.emit(DomainEvent::Error {
                        code: ErrorCode::Internal,
                        message: format!("voice note {req_id}: {e}"),
                    });
                    fail(ErrorCode::Internal);
                    return;
                }
            };
            let row = match super::media::upload_new(
                &transport,
                &db,
                &media_dir,
                &key,
                note.bytes.clone(),
                "audio/ogg",
                "audio",
                &sink,
            )
            .await
            {
                Ok(r) => r,
                Err(e) => {
                    fail(e.error_code());
                    return;
                }
            };
            let Some(mut uploaded) = super::media::uploaded_from_media_row(&row) else {
                fail(ErrorCode::Internal);
                return;
            };
            let link: Arc<dyn super::send::SendLink> = match driver.send_link().await {
                Some(l) => l,
                None => Arc::new(super::send::NoLink),
            };
            let deps = super::send::SendDeps {
                db,
                link,
                sink,
                own_id,
            };
            drop(
                super::record::send_ptt(&deps, req_id, &chat, None, &row.id, &note, &mut uploaded)
                    .await,
            );
        });
    }

    /// `Command::MarkRead` (F1a): receipt the inbound rows, then zero the
    /// counters; link failures surface as `Link` and keep the counters.
    async fn run_mark_read(&self, chat: String, up_to_ts: i64) {
        let Some(deps) = self.send_deps().await else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        if let Err(e) = super::send::mark_read(&deps, &chat, up_to_ts).await {
            self.error(ErrorCode::Link, e.to_string());
        }
    }

    /// Task 33: one local-scheduled sweep pass (see
    /// `backend::scheduled::run_due_sweep`). No database yet
    /// (onboarding): nothing to sweep.
    async fn run_scheduled_sweep(&self) {
        let Some(db) = self.db.clone() else {
            return;
        };
        // M-I4 (F5a): the 1 s tick also purges expired rows (cheap DELETE;
        // runs even on ticks with nothing scheduled).
        self.sweep_expired_now();
        // Idle ticks stay cheap: no due rows, no link resolution.
        let any_due = {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            !crate::store::scheduled::due_rows(&conn, crate::backend::scheduled::now_ms())
                .is_empty()
        };
        if !any_due {
            return;
        }
        let Some(deps) = self.send_deps().await else {
            return;
        };
        crate::backend::scheduled::run_due_sweep(&db, &deps, crate::backend::scheduled::now_ms())
            .await;
    }

    /// `Command::SubscribePresence` (F1a): subscribe; failures surface as
    /// `Link`, never silently.
    async fn run_subscribe_presence(&self, chat: String) {
        let Some(deps) = self.send_deps().await else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        if let Err(e) = super::send::subscribe_presence(&deps, &chat).await {
            self.error(ErrorCode::Link, e.to_string());
        }
    }

    /// Typing-out (W3/T19): forward composing/paused over the send link.
    /// A composing notice arms the 2.5 s auto-paused timer (WN chatstate
    /// cadence); any newer notice for the chat renews or cancels it via
    /// the per-chat generation counter.
    async fn run_set_typing(&self, chat: String, typing: bool) {
        let generation = {
            let mut gens = self.typing_gens.lock().unwrap_or_else(|e| e.into_inner());
            let counter = gens.entry(chat.clone()).or_default();
            *counter += 1;
            *counter
        };
        let Some(link) = self.deps.link.send_link().await else {
            self.error(ErrorCode::Link, "not connected");
            return;
        };
        if let Err(e) = link.set_typing(&chat, typing).await {
            self.error(send_error_code(&e), e.to_string());
            return;
        }
        if typing {
            let gens = self.typing_gens.clone();
            let sink = self.deps.sink.clone();
            let driver = self.deps.link.clone();
            tokio::spawn(async move {
                tokio::time::sleep(TYPING_PAUSED_AFTER).await;
                let current = gens
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&chat)
                    .copied();
                if current != Some(generation) {
                    return;
                }
                if let Some(link) = driver.send_link().await
                    && let Err(e) = link.set_typing(&chat, false).await
                {
                    sink.emit(DomainEvent::Error {
                        code: send_error_code(&e),
                        message: e.to_string(),
                    });
                }
            });
        }
    }

    /// Played emitter (W3/T19, D9): one played receipt per eligible
    /// voice message actually played. View-once and own/revoked rows
    /// never emit; an already-receipted play is a no-op; a transport
    /// failure persists the observation pending (V7b queue) with no
    /// receipt row, so a later real play can still send it once.
    async fn run_mark_as_played(&self, chat: String, msg_id: String) {
        let Some(db) = self.db.clone() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        enum Play {
            Missing,
            Ineligible,
            AlreadyPlayed,
            Send(String),
        }
        let play = {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            match crate::store::messages::message_by_id(&conn, &chat, &msg_id) {
                None => Play::Missing,
                Some(row) if !played_eligible(&row) => Play::Ineligible,
                Some(row) => {
                    let already = crate::store::messages::receipts_for(&conn, &chat, &msg_id)
                        .iter()
                        .any(|(participant, kind, _)| {
                            kind == "played" && participant == &row.sender
                        });
                    if already {
                        Play::AlreadyPlayed
                    } else {
                        Play::Send(row.sender.clone())
                    }
                }
            }
        };
        let sender = match play {
            Play::Missing => {
                self.error(ErrorCode::Storage, "audio message is not stored");
                return;
            }
            Play::Ineligible | Play::AlreadyPlayed => return,
            Play::Send(sender) => sender,
        };
        match self
            .deps
            .link
            .mark_as_played(chat.clone(), msg_id.clone(), sender.clone())
            .await
        {
            Ok(()) => {
                let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::messages::set_receipt(&conn, &chat, &msg_id, &sender, "played", now);
                let canon = crate::store::chats::resolve_canonical(&conn, &chat);
                if let Err(e) = conn.execute(
                    "DELETE FROM audio_played_pending
                     WHERE chat = ?1 AND msg_id = ?2 AND author = ?3",
                    rusqlite::params![canon, msg_id, sender],
                ) {
                    log::warn!("clear played pending failed: {e}");
                }
            }
            Err(_) => {
                // Offline observation (WN `record_audio_played(.., false)`):
                // durable pending, no receipt row, retried by a later play.
                let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::messages::note_played_pending(&conn, &chat, &msg_id, &sender, now);
            }
        }
    }

    /// Run one outgoing message operation (Task 19): the link accepts the
    /// mutation first, then the store moves (`message_ops::execute`);
    /// failures surface as explicit `Link` errors, never silently.
    /// `own_id` is our JID for locally-recorded reactions/forwards (empty
    /// when the account has no phone number yet).
    /// T39/W5 structured deps (vote/RSVP/create) over the live link.
    fn structured_deps(&self) -> Option<super::structured::StructuredDeps> {
        let db = self.db.clone()?;
        let own_id = self
            .active_entry()
            .and_then(|a| a.pn.clone())
            .map(|pn| format!("{pn}@s.whatsapp.net"))
            .unwrap_or_default();
        Some(super::structured::StructuredDeps {
            db,
            link: self.deps.link.clone(),
            own_id,
        })
    }

    async fn run_structured_vote(&self, chat: String, poll_id: String, option: String) {
        let Some(deps) = self.structured_deps() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        match super::structured::vote_poll(&deps, &chat, &poll_id, &option).await {
            Ok(()) => self.emit(DomainEvent::Delta(ModelDelta::MessageChanged {
                chat,
                msg_id: poll_id,
            })),
            Err(e) => self.error(ErrorCode::Link, e),
        }
    }

    async fn run_structured_rsvp(
        &self,
        chat: String,
        event_id: String,
        response: String,
        extra_guests: Option<i32>,
    ) {
        let Some(deps) = self.structured_deps() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        match super::structured::respond_event(&deps, &chat, &event_id, &response, extra_guests)
            .await
        {
            Ok(()) => self.emit(DomainEvent::Delta(ModelDelta::MessageChanged {
                chat,
                msg_id: event_id,
            })),
            Err(e) => self.error(ErrorCode::Link, e),
        }
    }

    async fn run_structured_create_poll(
        &self,
        chat: String,
        question: String,
        options: Vec<String>,
        selectable_count: u32,
    ) {
        let Some(deps) = self.structured_deps() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let draft = super::structured::PollDraft {
            question,
            options,
            selectable_count,
        };
        match super::structured::create_poll(&deps, &chat, &draft).await {
            Ok(_) => {
                self.emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
                    chat: chat.clone(),
                    rows: 1,
                }));
                self.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid: chat }));
            }
            Err(e) => self.error(ErrorCode::Link, e),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_structured_create_event(
        &self,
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
    ) {
        let Some(deps) = self.structured_deps() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let draft = super::structured::EventDraft {
            name,
            description,
            start_ms,
            end_ms,
            location_name,
            join_link,
            lat,
            lng,
            scheduled_call,
            extra_guests_allowed,
        };
        match super::structured::create_event(&deps, &chat, &draft).await {
            Ok(_) => {
                self.emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
                    chat: chat.clone(),
                    rows: 1,
                }));
                self.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid: chat }));
            }
            Err(e) => self.error(ErrorCode::Link, e),
        }
    }

    async fn run_send_location(
        &self,
        req_id: u64,
        chat: String,
        lat: f64,
        lng: f64,
        name: String,
        address: String,
    ) {
        let Some(deps) = self.send_deps().await else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let loc = super::structured::LocationBlob {
            lat,
            lng,
            name: (!name.is_empty()).then_some(name),
            address: (!address.is_empty()).then_some(address),
        };
        if let Err(e) = super::send::send_location(&deps, req_id, &chat, &loc).await {
            let code = match &e {
                super::send::SendError::Storage(_) => ErrorCode::Storage,
                _ => ErrorCode::Link,
            };
            self.error(code, e.to_string());
        }
    }

    /// T40: snapshot delta for the calls overlay.
    /// T57 correction: snapshots the parked waiting offer too.
    fn call_delta(
        facade: &super::calls::VoipFacade,
        info: &super::calls::CallInfo,
        ended: bool,
    ) -> ModelDelta {
        let waiting = facade.waiting_info();
        ModelDelta::CallChanged {
            call_id: info.call_id.clone(),
            peer: info.peer.clone(),
            phase: match info.phase {
                super::calls::CallPhase::Outgoing => "outgoing".to_string(),
                super::calls::CallPhase::Incoming => "incoming".to_string(),
                super::calls::CallPhase::Active => "active".to_string(),
            },
            video: info.kind.is_video(),
            muted: info.muted,
            roster: info.roster.clone(),
            waiting_call_id: waiting
                .as_ref()
                .filter(|_| !ended)
                .map(|w| w.call_id.clone())
                .unwrap_or_default(),
            waiting_peer: waiting
                .as_ref()
                .filter(|_| !ended)
                .map(|w| w.peer.clone())
                .unwrap_or_default(),
            ended,
        }
    }

    async fn voip_facade(&self) -> Option<Arc<super::calls::VoipFacade>> {
        self.deps.link.voip_facade().await
    }

    async fn run_call_place(&self, peer: String, video: bool) {
        let Some(facade) = self.voip_facade().await else {
            self.error(ErrorCode::Link, "calls need a live link");
            return;
        };
        match facade.place(&peer, video).await {
            Ok(info) => self.emit(DomainEvent::Delta(Self::call_delta(&facade, &info, false))),
            Err(e) => self.error(ErrorCode::Link, e.to_string()),
        }
    }

    async fn run_call_accept(&self, call_id: String) {
        let Some(facade) = self.voip_facade().await else {
            self.error(ErrorCode::Link, "calls need a live link");
            return;
        };
        match facade.accept(&call_id).await {
            Ok(info) => self.emit(DomainEvent::Delta(Self::call_delta(&facade, &info, false))),
            Err(e) => self.error(ErrorCode::Link, e.to_string()),
        }
    }

    async fn run_call_decline(&self, call_id: String) {
        let Some(facade) = self.voip_facade().await else {
            self.error(ErrorCode::Link, "calls need a live link");
            return;
        };
        match facade.decline(&call_id).await {
            Ok(info) => self.emit(DomainEvent::Delta(Self::call_delta(&facade, &info, true))),
            Err(e) => self.error(ErrorCode::Link, e.to_string()),
        }
    }

    async fn run_call_set_muted(&self, call_id: String, muted: bool) {
        let Some(facade) = self.voip_facade().await else {
            self.error(ErrorCode::Link, "calls need a live link");
            return;
        };
        match facade.set_muted(&call_id, muted).await {
            Ok(info) => self.emit(DomainEvent::Delta(Self::call_delta(&facade, &info, false))),
            Err(e) => self.error(ErrorCode::Link, e.to_string()),
        }
    }

    async fn run_call_end(&self, call_id: String) {
        let Some(facade) = self.voip_facade().await else {
            self.error(ErrorCode::Link, "calls need a live link");
            return;
        };
        let Some(info) = facade.info(&call_id) else {
            self.error(ErrorCode::Link, format!("unknown call {call_id}"));
            return;
        };
        // Hang up first, then write the conversation log row (T32)
        // with no connection guard held across the await.
        let finished = facade.end(&call_id).await;
        if finished.is_ok()
            && let Some(db) = &self.db
        {
            let now = super::calls::now_secs_pub();
            let outcome = match info.phase {
                super::calls::CallPhase::Active => {
                    super::calls::CallOutcome::Completed((now - info.started_at).max(0) as u32)
                }
                super::calls::CallPhase::Outgoing => super::calls::CallOutcome::Missed,
                super::calls::CallPhase::Incoming => super::calls::CallOutcome::Declined,
            };
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            crate::store::calls::record_call(
                &conn,
                &crate::store::calls::CallRow {
                    id: info.call_id.clone(),
                    peer: info.peer.clone(),
                    group: info.group.clone(),
                    video: info.kind.is_video(),
                    direction: if info.outgoing { "out" } else { "in" }.to_string(),
                    outcome: outcome.store_outcome().to_string(),
                    started: info.started_at,
                    duration: i64::from(outcome.duration_secs()),
                },
            );
        }
        match finished {
            Ok(_) => self.emit(DomainEvent::Delta(Self::call_delta(&facade, &info, true))),
            Err(e) => self.error(ErrorCode::Link, e.to_string()),
        }
    }

    async fn run_msg_op(&self, chat: String, target_id: String, op: MsgOp) {
        let Some(db) = self.db.clone() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        let own_id = self
            .active_entry()
            .and_then(|a| a.pn.clone())
            .map(|pn| format!("{pn}@s.whatsapp.net"))
            .unwrap_or_default();
        let deps = super::messages::message_ops::OpDeps {
            db,
            link: self.deps.link.clone(),
            sink: self.deps.sink.clone(),
            own_id,
        };
        if let Err(e) = super::messages::message_ops::execute(&deps, &chat, &target_id, op).await {
            self.error(ErrorCode::Link, e);
        }
    }

    /// Task 21: run one outgoing group command. Failures surface as explicit
    /// `Link`/`Storage` errors, never silently.
    fn group_deps(&self) -> Option<super::messages::groups::GroupDeps> {
        let db = self.db.clone()?;
        Some(super::messages::groups::GroupDeps {
            db,
            link: self.deps.link.clone(),
            sink: self.deps.sink.clone(),
        })
    }

    async fn run_create_group(&self, subject: String, participants: Vec<String>) {
        let Some(deps) = self.group_deps() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        if let Err(e) = super::messages::groups::create(&deps, &subject, &participants).await {
            self.error(ErrorCode::Link, e);
        }
    }

    /// Apply one incoming message-ops event to the store (Task 19) and
    /// refresh the timeline row off it.
    async fn intake_msg_op(&self, ev: DomainEvent) {
        let Some(db) = self.db.as_ref() else { return };
        let changed = {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            super::messages::message_ops::intake(&conn, &ev)
        };
        if let Some((chat, msg_id)) = changed {
            self.emit(DomainEvent::Delta(ModelDelta::MessageChanged {
                chat,
                msg_id,
            }));
        }
    }

    async fn run_group_mutate(
        &self,
        chat: String,
        mutation: super::messages::groups::GroupMutation,
    ) {
        let Some(deps) = self.group_deps() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        if let Err(e) = super::messages::groups::execute(&deps, &chat, mutation).await {
            self.error(ErrorCode::Link, e);
        }
    }

    async fn run_fetch_invite_link(&self, chat: String, reset: bool) {
        let Some(deps) = self.group_deps() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        match super::messages::groups::invite_link(&deps, &chat, reset).await {
            Ok(link) => {
                self.emit(DomainEvent::Delta(ModelDelta::InviteLink { chat, link }));
            }
            Err(e) => self.error(ErrorCode::Link, e),
        }
    }

    async fn run_join_group(&self, code: String) {
        let Some(deps) = self.group_deps() else {
            self.error(ErrorCode::Storage, "no active database");
            return;
        };
        if let Err(e) = super::messages::groups::join(&deps, &code).await {
            self.error(ErrorCode::Link, e);
        }
    }

    /// Apply one incoming app-state chat action to the store (Task 13) and
    /// refresh the list off it: upserts like any `ChatUpserted`, deletes as
    /// `ChatDeleted` (the row is gone, so the list reloads instead of
    /// planning an upsert for a missing row).
    async fn intake_chat_action(&self, ev: DomainEvent) {
        let Some(db) = self.db.as_ref() else { return };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let outcome = {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            super::messages::chat_actions::intake(&conn, &ev, now)
        };
        match outcome {
            super::messages::chat_actions::IncomingResult::Upserted(jid) => {
                self.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid }));
            }
            super::messages::chat_actions::IncomingResult::Deleted(jid) => {
                self.emit(DomainEvent::ChatDeleted { jid });
            }
            super::messages::chat_actions::IncomingResult::Ignored => {}
        }
    }

    /// Idempotent receipt intake: later writes overwrite earlier ones. A
    /// `read-self` mark (our own phone read the chat) additionally recomputes
    /// `chats.unread` as the inbound rows newer than the newest read point —
    /// offline replays and history re-imports can only inflate the counter,
    /// never the phone's own read state — and refreshes the chat list off a
    /// `ChatUpserted` next to the usual `ReceiptChanged`.
    fn intake_receipts(&self, receipts: Vec<ReceiptMark>) {
        if receipts.is_empty() {
            return;
        }
        let Some(db) = self.db.as_ref() else { return };
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        persist_receipts(&conn, &receipts);
        let mut chats: HashSet<&str> = HashSet::new();
        let mut read_self: HashMap<&str, i64> = HashMap::new();
        for r in &receipts {
            chats.insert(r.chat.as_str());
            if r.kind == READ_SELF_KIND {
                read_self
                    .entry(r.chat.as_str())
                    .and_modify(|ts| *ts = (*ts).max(r.ts))
                    .or_insert(r.ts);
            }
        }
        for (chat, read_ts) in &read_self {
            let canon = crate::store::chats::resolve_canonical(&conn, chat);
            let unread: i64 = conn
                .query_row(
                    "SELECT count(*) FROM messages WHERE chat = ?1 AND from_me = 0 AND ts > ?2",
                    rusqlite::params![canon, read_ts],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if let Err(e) = conn.execute(
                "UPDATE chats SET unread = ?1, unread_mention = 0 WHERE jid = ?2",
                rusqlite::params![unread, canon],
            ) {
                log::warn!("read-self clear unread failed: {e}");
            }
            self.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid: canon }));
        }
        for chat in chats {
            self.emit(DomainEvent::Delta(ModelDelta::ReceiptChanged {
                chat: chat.to_string(),
            }));
        }
    }

    /// Refresh the avatar for one contact after a profile change (Task 5):
    /// `ContactUpdated` carries no payload, so any profile notification
    /// revalidates that JID's picture through the conditional lookup.
    fn refresh_avatar_for(&self, jid: &str) {
        self.spawn_avatar_sync(vec![jid.to_string()]);
    }

    /// W3/T18 manual reconnect (WN `ReconnectSession`): pause + resume
    /// the live link without recreating the session. Vetoed after a
    /// retained server logout — that account must be paired again.
    async fn run_reconnect_session(&self) {
        if self
            .active_entry()
            .is_some_and(|entry| entry.logout_message.is_some())
        {
            self.error(
                ErrorCode::Link,
                "this account must be paired again before reconnecting",
            );
            return;
        }
        match self.deps.link.pause_session().await {
            Ok(()) => self.deps.link.resume_session().await,
            Err(e) => self.error(ErrorCode::Link, e),
        }
    }

    async fn logout(&mut self) {
        if let Err(e) = self.deps.link.logout().await {
            log::warn!("server logout failed, wiping locally anyway: {e}");
        }
        self.wipe_active().await;
    }

    /// Server-sent logout (W3/T15, D3): stop the link but retain entry,
    /// directory, key and history. The entry is marked unpaired with the
    /// logout message persisted; re-pairing reuses the same account.
    /// Only [`logout`](Self::logout) (explicit, confirmed) wipes.
    async fn retain_logged_out(&mut self, reason: String, message: String) {
        self.deps.link.stop().await;
        self.link_rx = None;
        let Some(id) = self.reg.active.clone() else {
            self.emit(DomainEvent::LoggedOut {
                account_id: String::new(),
                reason,
                message,
            });
            return;
        };
        if let Some(a) = self.reg.accounts.iter_mut().find(|a| a.id == id) {
            a.paired = false;
            a.logout_message = Some(message.clone());
        }
        self.save();
        self.emit(DomainEvent::LoggedOut {
            account_id: id,
            reason,
            message,
        });
    }

    /// Explicit voluntary logout only (W3/T15, D3): delete directory and
    /// key for the active account, then fall back to onboarding.
    async fn wipe_active(&mut self) {
        self.deps.link.stop().await;
        self.link_rx = None;
        self.db = None;
        clear_active_db();
        let Some(id) = self.reg.active.clone() else {
            self.emit(DomainEvent::NeedsOnboarding);
            return;
        };
        if let Err(e) = remove_account(&self.deps.root, &mut self.reg, &id) {
            self.error(ErrorCode::Storage, e.to_string());
        }
        if let Err(e) = self.deps.keys.delete(&id).await {
            log::warn!("could not delete account key: {e}");
        }
        self.emit(DomainEvent::LoggedOut {
            account_id: id,
            reason: "explicit_logout".into(),
            message: String::new(),
        });
        self.emit(DomainEvent::NeedsOnboarding);
    }
}

/// Resolve one `@lid` JID through the crate's LID∼PN cache (M-I10, F5a):
/// the guard set keeps hits only — a miss removes the lid again so the
/// next intake/history trigger retries (the cache learns mappings over
/// time; retrying only on triggers keeps the loop cold). A hit links the
/// alias so later traffic canonicalises to the phone JID.
async fn learn_lid(
    link: &Arc<dyn LinkDriver>,
    db: &SharedDb,
    looked: &Arc<Mutex<HashSet<String>>>,
    lid: &str,
) {
    {
        let mut set = looked.lock().unwrap_or_else(|e| e.into_inner());
        if !set.insert(lid.to_string()) {
            return;
        }
    }
    match link.lid_to_pn(lid.to_string()).await {
        Some(pn) => {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            crate::store::chats::link_alias(&conn, lid, &pn);
        }
        None => {
            looked.lock().unwrap_or_else(|e| e.into_inner()).remove(lid);
        }
    }
}

/// One contact-collection snapshot per process, and only when the mirror
/// looks stale (M-I1 spawnable form of `maybe_resync_contacts`): a
/// failure keeps the flag clear so the next connect retries; success (or
/// a healthy mirror) sets it. Error detail stays out of the log.
async fn resync_if_stale(db: &SharedDb, link: &Arc<dyn LinkDriver>, done: &Arc<Mutex<bool>>) {
    if *done.lock().unwrap_or_else(|e| e.into_inner()) {
        return;
    }
    let stale = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        mirror_needs_contact_resync(&conn)
    };
    if !stale {
        *done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        return;
    }
    match link.resync_contact_names().await {
        Ok(_summary) => {
            log::info!("contact resync requested");
            *done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        }
        Err(_) => log::warn!("contact resync failed; will retry on next connect"),
    }
}

/// The name-repair pass itself (M-I1 spawnable form of `refresh_names`):
/// resolve stored `@lid` JIDs, fetch missing group subjects (each once
/// ever), refill empty/fallback stored names, refresh changed chat rows.
async fn refresh_names_inner(
    db: SharedDb,
    link: Arc<dyn LinkDriver>,
    sink: Arc<dyn EventSink>,
    looked: &Arc<Mutex<HashSet<String>>>,
    fetched: &Arc<Mutex<HashSet<String>>>,
) {
    // Candidate collection is synchronous; the lock never crosses an await.
    let (lids, groups): (Vec<String>, Vec<String>) = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        let mut seen_lids = HashSet::new();
        let mut lids = Vec::new();
        let candidates: Vec<String> = conn
            .prepare(
                "SELECT jid FROM chats WHERE jid LIKE '%@lid'
                 UNION SELECT sender FROM messages WHERE sender LIKE '%@lid'
                 UNION SELECT jid FROM contacts WHERE jid LIKE '%@lid'",
            )
            .and_then(|mut q| {
                q.query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_default();
        for jid in candidates {
            let canon = crate::store::chats::resolve_canonical(&conn, &jid);
            if crate::store::names::domain_part(&canon) == "lid"
                && crate::store::chats::pn_for_lid(&conn, &canon).is_none()
                && seen_lids.insert(canon.clone())
            {
                lids.push(canon);
            }
        }
        let chats: Vec<String> = conn
            .prepare("SELECT jid FROM chats WHERE kind IN ('group', 'community')")
            .and_then(|mut q| {
                q.query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_default();
        let groups: Vec<String> = chats
            .into_iter()
            .filter(|j| {
                crate::store::names::group_subject(&conn, j)
                    .trim()
                    .is_empty()
            })
            .collect();
        (lids, groups)
    };
    for lid in lids {
        learn_lid(&link, &db, looked, &lid).await;
    }
    let mut changed: Vec<String> = Vec::new();
    for group in &groups {
        let (canon, fresh) = {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let canon = crate::store::chats::resolve_canonical(&conn, group);
            let fresh = fetched
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(canon.clone());
            (canon, fresh)
        };
        if fresh
            && let Some(subject) = link.group_subject(canon.clone()).await
            && !subject.trim().is_empty()
        {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            crate::store::names::note_group_subject(&conn, &canon, &subject);
            changed.push(canon);
        }
    }
    {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        changed.extend(crate::store::names::backfill_chat_names(&conn));
    }
    let mut seen = HashSet::new();
    for jid in changed {
        if seen.insert(jid.clone()) {
            sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid }));
        }
    }
}

/// Fetch one avatar through the link and cache it (Task 5). Runs on a
/// spawned backend task, never on the UI thread: it writes the `avatar_path`
/// cache plus the `avatar_id` key halves, then emits `AvatarChanged` so the
/// models re-read the row. `Unchanged`/`Failed` keep the existing cache (no
/// flicker on transient failures); only an explicit `Gone` (server reports
/// no picture or denies access) clears a cached copy.
async fn avatar_one(
    link: Arc<dyn LinkDriver>,
    db: SharedDb,
    media_dir: PathBuf,
    account_id: String,
    own_jid: Option<String>,
    jid: String,
    sink: Arc<dyn EventSink>,
) {
    use crate::store::avatars::{
        AvatarOwner, avatar_cache_path, clear_avatar, clear_self_avatar, record_avatar,
        record_self_avatar, stored_avatar, write_avatar,
    };
    let canon = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::chats::resolve_canonical(&conn, &jid)
    };
    let is_self = own_jid.as_deref() == Some(canon.as_str());
    // Known picture id for the conditional lookup (`account` carries no
    // picture id, so self always revalidates fully — one IQ per connect).
    let known: Option<String> = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        if is_self {
            None
        } else {
            match stored_avatar(&conn, AvatarOwner::Chat, &canon).0 {
                Some(id) => Some(id),
                None => stored_avatar(&conn, AvatarOwner::Contact, &canon).0,
            }
        }
    };
    match link.fetch_avatar(canon.clone(), known.clone()).await {
        AvatarFetch::Unchanged | AvatarFetch::Failed => (),
        AvatarFetch::Gone => {
            // Drop the cached files (best effort) and clear the columns —
            // but only when something was cached, otherwise stay silent.
            let stale: Vec<String> = {
                let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                if is_self {
                    let stale = crate::store::avatars::self_avatar_url(&conn)
                        .strip_prefix("file://")
                        .map(|s| vec![s.to_string()])
                        .unwrap_or_default();
                    clear_self_avatar(&conn);
                    stale
                } else {
                    let owners = if crate::store::chats::is_dm_jid(&canon) {
                        [AvatarOwner::Chat, AvatarOwner::Contact].as_slice()
                    } else {
                        [AvatarOwner::Chat].as_slice()
                    };
                    let mut stale = Vec::new();
                    for owner in owners {
                        let (_, path) = stored_avatar(&conn, *owner, &canon);
                        if let Some(p) = path.filter(|p| !p.is_empty()) {
                            stale.push(p);
                        }
                        clear_avatar(&conn, *owner, &canon);
                    }
                    stale
                }
            };
            if stale.is_empty() {
                return;
            }
            for p in stale {
                let _ = std::fs::remove_file(p);
            }
            sink.emit(DomainEvent::Delta(ModelDelta::AvatarChanged { jid: canon }));
        }
        AvatarFetch::Fresh(bytes, pic_id) => {
            // Idempotent reconnects: same picture id with the file already on
            // disk means no write and no delta.
            if known.as_deref() == Some(pic_id.as_str())
                && avatar_cache_path(&media_dir, &canon, &pic_id).is_some_and(|p| p.exists())
            {
                return;
            }
            let Some(path) = write_avatar(&media_dir, &canon, &pic_id, &bytes) else {
                return;
            };
            {
                let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                if is_self {
                    record_self_avatar(&conn, &account_id, &path);
                } else if crate::store::chats::is_dm_jid(&canon) {
                    // DM peers resolve sender avatars from `contacts`
                    // (message list) and row avatars from `chats` (chat
                    // list): record both.
                    record_avatar(&conn, AvatarOwner::Chat, &canon, &pic_id, &path);
                    record_avatar(&conn, AvatarOwner::Contact, &canon, &pic_id, &path);
                } else {
                    record_avatar(&conn, AvatarOwner::Chat, &canon, &pic_id, &path);
                }
            }
            sink.emit(DomainEvent::Delta(ModelDelta::AvatarChanged { jid: canon }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::keystore::MemoryStore;
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::Duration;

    /// One recorded `fetch_history` call: chat, oldest id, from-me, oldest
    /// timestamp (ms), requested count.
    type FetchCall = (String, String, bool, i64, i32);

    #[derive(Default)]
    struct FakeLink {
        starts: Mutex<Vec<Option<PairMode>>>,
        logouts: Mutex<usize>,
        fetches: Mutex<Vec<FetchCall>>,
        send_link: Mutex<Option<Arc<RecordingSendLink>>>,
        avatar_fetches: Mutex<Vec<(String, Option<String>)>>,
        chat_actions: Mutex<Vec<(String, ChatAction)>>,
        resyncs: Mutex<Vec<String>>,
        drops: Mutex<u64>,
        tx: Mutex<Option<mpsc::UnboundedSender<DomainEvent>>>,
        lid_map: Mutex<HashMap<String, String>>,
        group_subjects: Mutex<HashMap<String, String>>,
        avatars: Mutex<HashMap<String, AvatarFetch>>,
        /// P2-1 fake CDN: bytes served once `media_expired` flips false.
        media_bytes: Mutex<Vec<u8>>,
        media_expired: Mutex<bool>,
        media_reupload_to: Mutex<Option<String>>,
        media_upload: Mutex<Option<UploadedMedia>>,
        /// M-I7 (F5a) counters/gate for the download-dedup tests.
        media_downloads: Mutex<usize>,
        media_upload_calls: Mutex<usize>,
        download_block: Mutex<bool>,
        download_gate: std::sync::Arc<tokio::sync::Notify>,
        /// M-I1/I10 (F5a) gates/counters for connect-stall + LID-retry tests.
        resync_block: Mutex<bool>,
        resync_gate: std::sync::Arc<tokio::sync::Notify>,
        resync_started: Mutex<usize>,
        lid_calls: Mutex<Vec<String>>,
        status_link: Mutex<Option<Arc<dyn crate::backend::status::StatusLink>>>,
        /// W3/T16: when set, `start` records the attempt then fails.
        fail_start: Mutex<bool>,
        /// W3/T18: pause/resume observations for `ReconnectSession`.
        pauses: Mutex<usize>,
        resumes: Mutex<usize>,
        /// W3/T19: played-receipt observations `(chat, msg_id, sender)`.
        played: Mutex<Vec<(String, String, String)>>,
        /// W3/T19: when set, `mark_as_played` fails (offline transport).
        played_fail: Mutex<bool>,
    }

    #[async_trait]
    impl LinkDriver for FakeLink {
        async fn start(
            &self,
            _paths: &AccountPaths,
            _key: &DbKey,
            mode: Option<PairMode>,
            events: mpsc::UnboundedSender<DomainEvent>,
        ) -> Result<(), String> {
            self.starts.lock().unwrap().push(mode);
            if *self.fail_start.lock().unwrap() {
                return Err("link start refused (fake)".to_string());
            }
            *self.tx.lock().unwrap() = Some(events);
            Ok(())
        }
        async fn fetch_history(
            &self,
            chat: String,
            oldest_msg_id: String,
            from_me: bool,
            ts_ms: i64,
            count: i32,
        ) -> Result<(), String> {
            self.fetches
                .lock()
                .unwrap()
                .push((chat, oldest_msg_id, from_me, ts_ms, count));
            Ok(())
        }
        async fn logout(&self) -> Result<(), String> {
            *self.logouts.lock().unwrap() += 1;
            Ok(())
        }
        async fn pause_session(&self) -> Result<(), String> {
            *self.pauses.lock().unwrap() += 1;
            Ok(())
        }
        async fn resume_session(&self) {
            *self.resumes.lock().unwrap() += 1;
        }
        async fn mark_as_played(
            &self,
            chat: String,
            msg_id: String,
            sender: String,
        ) -> Result<(), String> {
            if *self.played_fail.lock().unwrap() {
                return Err("played transport down (fake)".to_string());
            }
            self.played.lock().unwrap().push((chat, msg_id, sender));
            Ok(())
        }
        async fn stop(&self) {}
        async fn send_link(&self) -> Option<Arc<dyn crate::backend::send::SendLink>> {
            self.send_link
                .lock()
                .unwrap()
                .clone()
                .map(|l| l as Arc<dyn crate::backend::send::SendLink>)
        }
        async fn status_link(&self) -> Option<Arc<dyn crate::backend::status::StatusLink>> {
            self.status_link.lock().unwrap().clone()
        }
        fn dropped_full(&self) -> u64 {
            *self.drops.lock().unwrap()
        }
        async fn lid_to_pn(&self, lid: String) -> Option<String> {
            self.lid_calls.lock().unwrap().push(lid.clone());
            self.lid_map.lock().unwrap().get(&lid).cloned()
        }
        async fn group_subject(&self, jid: String) -> Option<String> {
            self.group_subjects.lock().unwrap().get(&jid).cloned()
        }
        async fn fetch_avatar(&self, jid: String, known_id: Option<String>) -> AvatarFetch {
            self.avatar_fetches
                .lock()
                .unwrap()
                .push((jid.clone(), known_id));
            self.avatars
                .lock()
                .unwrap()
                .get(&jid)
                .cloned()
                .unwrap_or(AvatarFetch::Failed)
        }
        async fn chat_action(&self, chat: String, action: ChatAction) -> Result<(), String> {
            self.chat_actions.lock().unwrap().push((chat, action));
            Ok(())
        }
        async fn download_media(
            &self,
            _params: &whatsapp_rust::download::DownloadParams,
            _limits: whatsapp_rust::download::DownloadLimits,
        ) -> Result<Vec<u8>, String> {
            *self.media_downloads.lock().unwrap() += 1;
            if *self.download_block.lock().unwrap() {
                self.download_gate.notified().await;
            }
            if *self.media_expired.lock().unwrap() {
                return Err("CDN copy expired".to_string());
            }
            Ok(self.media_bytes.lock().unwrap().clone())
        }
        async fn upload_media(
            &self,
            _data: Vec<u8>,
            _media_type: whatsapp_rust::download::MediaType,
        ) -> Result<UploadedMedia, String> {
            *self.media_upload_calls.lock().unwrap() += 1;
            self.media_upload
                .lock()
                .unwrap()
                .clone()
                .ok_or("no upload programmed".to_string())
        }
        async fn reupload_media_path(
            &self,
            _chat: String,
            _msg_id: String,
            _sender: Option<String>,
            _from_me: bool,
            _media_key: [u8; 32],
        ) -> Result<Option<String>, String> {
            // The phone re-hosts: later downloads serve the fresh bytes.
            *self.media_expired.lock().unwrap() = false;
            Ok(self.media_reupload_to.lock().unwrap().clone())
        }

        async fn resync_contact_names(&self) -> Result<String, String> {
            *self.resync_started.lock().unwrap() += 1;
            if *self.resync_block.lock().unwrap() {
                self.resync_gate.notified().await;
            }
            let summary = "synced=[critical_unblock_low]".to_string();
            self.resyncs.lock().unwrap().push(summary.clone());
            Ok(summary)
        }
    }

    impl FakeLink {
        fn inject(&self, ev: DomainEvent) {
            self.tx
                .lock()
                .unwrap()
                .as_ref()
                .expect("link started")
                .send(ev)
                .unwrap();
        }

        fn set_dropped(&self, n: u64) {
            *self.drops.lock().unwrap() = n;
        }
    }

    #[derive(Default)]
    struct VecSink(Mutex<Vec<DomainEvent>>);

    impl EventSink for VecSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.0.lock().unwrap().push(ev);
            true
        }
    }

    impl VecSink {
        fn events(&self) -> Vec<DomainEvent> {
            self.0.lock().unwrap().clone()
        }
    }

    /// One recorded `send_read_receipt` call: chat plus `(sender, id)` pairs.
    type ReceiptCall = (String, Vec<(String, String)>);

    /// Recording [`SendLink`](crate::backend::send::SendLink) behind the
    /// fake driver: the F1a send-path tests observe exactly what the actor
    /// drove over the link. `fail` flips every call to `Link`.
    #[derive(Default)]
    struct RecordingSendLink {
        texts: Mutex<Vec<(String, String, Option<String>)>>,
        receipts: Mutex<Vec<ReceiptCall>>,
        media: Mutex<Vec<(String, String, String, String)>>,
        fail: Mutex<bool>,
        /// W3/T19: `(chat, typing)` observations.
        typings: Mutex<Vec<(String, bool)>>,
    }

    #[async_trait]
    impl crate::backend::send::SendLink for RecordingSendLink {
        async fn send_text_message(
            &self,
            chat: &str,
            body: String,
            quote: Option<crate::backend::send::QuoteInfo>,
        ) -> Result<String, crate::backend::send::SendError> {
            self.texts
                .lock()
                .unwrap()
                .push((chat.to_string(), body, quote.map(|q| q.stanza_id)));
            if *self.fail.lock().unwrap() {
                return Err(crate::backend::send::SendError::Link("down".to_string()));
            }
            Ok("SERVER1".to_string())
        }

        async fn send_media_message(
            &self,
            chat: &str,
            kind: &str,
            mime: &str,
            caption: String,
            _quote: Option<crate::backend::send::QuoteInfo>,
            _view_once: bool,
            _uploaded: &UploadedMedia,
        ) -> Result<String, crate::backend::send::SendError> {
            self.media.lock().unwrap().push((
                chat.to_string(),
                kind.to_string(),
                mime.to_string(),
                caption,
            ));
            if *self.fail.lock().unwrap() {
                return Err(crate::backend::send::SendError::Link("down".to_string()));
            }
            Ok("SERVER1".to_string())
        }

        async fn send_read_receipt(
            &self,
            chat: &str,
            message_ids: Vec<(String, String)>,
        ) -> Result<(), crate::backend::send::SendError> {
            self.receipts
                .lock()
                .unwrap()
                .push((chat.to_string(), message_ids));
            if *self.fail.lock().unwrap() {
                return Err(crate::backend::send::SendError::Link("down".to_string()));
            }
            Ok(())
        }

        async fn subscribe_presence(
            &self,
            _chat: &str,
        ) -> Result<(), crate::backend::send::SendError> {
            if *self.fail.lock().unwrap() {
                return Err(crate::backend::send::SendError::Link("down".to_string()));
            }
            Ok(())
        }

        async fn set_typing(
            &self,
            chat: &str,
            typing: bool,
        ) -> Result<(), crate::backend::send::SendError> {
            self.typings
                .lock()
                .unwrap()
                .push((chat.to_string(), typing));
            Ok(())
        }
    }

    struct Harness {
        root: tempfile::TempDir,
        link: Arc<FakeLink>,
        keys: Arc<MemoryStore>,
        sink: Arc<VecSink>,
        tx: mpsc::Sender<Command>,
        task: tokio::task::JoinHandle<()>,
    }

    fn spawn_with(root: tempfile::TempDir, keys: MemoryStore) -> Harness {
        let link = Arc::new(FakeLink::default());
        let keys = Arc::new(keys);
        let sink = Arc::new(VecSink::default());
        let (tx, rx) = mpsc::channel(crate::backend::messages::HUB_COMMAND_CAPACITY);
        let deps = ActorDeps {
            root: root.path().to_path_buf(),
            link: link.clone(),
            keys: keys.clone(),
            sink: sink.clone(),
        };
        let task = tokio::spawn(run_actor(deps, rx));
        Harness {
            root,
            link,
            keys,
            sink,
            tx,
            task,
        }
    }

    async fn until(mut cond: impl FnMut() -> bool) {
        for _ in 0..400 {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("condition not reached");
    }

    impl Harness {
        async fn wait_events(&self, n: usize) -> Vec<DomainEvent> {
            until(|| self.sink.events().len() >= n).await;
            self.sink.events()
        }
        async fn shutdown(self) -> tempfile::TempDir {
            self.tx.try_send(Command::Shutdown).unwrap();
            self.task.await.unwrap();
            self.root
        }
    }

    fn registry(root: &Path) -> Registry {
        load_registry(root).unwrap()
    }

    fn find_files(dir: &Path, name: &str, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                find_files(&p, name, out);
            } else if p.file_name().is_some_and(|n| n == name) {
                out.push(p);
            }
        }
    }

    fn seed(root: &Path, ids: &[(&str, bool)], active: &str) {
        let accounts = ids
            .iter()
            .map(|(id, paired)| {
                create_account_dir(root, id).unwrap();
                AccountEntry {
                    id: (*id).into(),
                    pn: None,
                    paired: *paired,
                    created_unix: 1,
                    logout_message: None,
                }
            })
            .collect();
        save_registry(
            root,
            &Registry {
                version: 1,
                active: Some(active.into()),
                accounts,
            },
        )
        .unwrap();
    }

    #[tokio::test]
    async fn fresh_start_needs_onboarding() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let h = spawn_with(tempfile::tempdir().unwrap(), MemoryStore::default());
        assert_eq!(h.wait_events(1).await[0], DomainEvent::NeedsOnboarding);
        let root = h.shutdown().await;
        assert!(!root.path().join("accounts").exists());
    }

    /// M-C4 (F5a): a paired account whose keystore lost the key but whose
    /// databases still hold data must fail with an explicit Keystore error
    /// — minting a fresh key would seal the old data forever behind
    /// `WrongKey`. The store stays empty and no link starts.
    #[tokio::test]
    async fn missing_key_over_existing_db_is_key_lost_not_reminted() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("acc1", true)], "acc1");
        let paths = account_paths(root.path(), "acc1");
        std::fs::create_dir_all(&paths.dir).unwrap();
        std::fs::write(&paths.app_db, b"existing encrypted data").unwrap();
        let h = spawn_with(root, MemoryStore::default());
        let events = h.wait_events(1).await;
        assert!(
            matches!(&events[0], DomainEvent::Error { code: ErrorCode::Keystore, message } if message.contains("key")),
            "expected KeyLost Keystore error, got {events:?}"
        );
        assert!(
            h.keys.get("acc1").await.unwrap().is_none(),
            "no key may be minted over existing data"
        );
        assert!(
            h.link.starts.lock().unwrap().is_empty(),
            "link must not start without the real key"
        );
        h.shutdown().await;
    }

    /// M-C4 (F5a): the same guard keys off `whatsapp.db`; an empty (0-byte)
    /// placeholder file is not existing data, so fresh pairing still mints.
    #[tokio::test]
    async fn missing_key_over_empty_db_files_still_mints() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("acc1", true)], "acc1");
        let paths = account_paths(root.path(), "acc1");
        std::fs::create_dir_all(&paths.dir).unwrap();
        std::fs::write(&paths.app_db, b"").unwrap();
        std::fs::write(&paths.whatsapp_db, b"").unwrap();
        let h = spawn_with(root, MemoryStore::default());
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        assert!(
            h.keys.get("acc1").await.unwrap().is_some(),
            "fresh pairing with only empty placeholders must mint"
        );
        h.shutdown().await;
    }

    #[tokio::test]
    async fn pairing_creates_account_and_encrypted_db() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let h = spawn_with(tempfile::tempdir().unwrap(), MemoryStore::default());
        h.wait_events(1).await;
        h.tx.try_send(Command::StartPairing(PairMode::Qr)).unwrap();
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        assert_eq!(*h.link.starts.lock().unwrap(), vec![Some(PairMode::Qr)]);
        let reg = registry(h.root.path());
        assert_eq!(reg.accounts.len(), 1);
        assert!(!reg.accounts[0].paired);
        let db = account_paths(h.root.path(), &reg.accounts[0].id).app_db;
        let bytes = std::fs::read(&db).unwrap();
        assert_ne!(&bytes[..16], b"SQLite format 3\0");
        h.shutdown().await;
    }

    #[tokio::test]
    async fn paired_event_marks_registry() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let h = spawn_with(tempfile::tempdir().unwrap(), MemoryStore::default());
        h.wait_events(1).await;
        h.tx.try_send(Command::StartPairing(PairMode::Qr)).unwrap();
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        h.link.inject(DomainEvent::Paired {
            account_id: "".into(),
            pn: Some("5511987654321".into()),
        });
        // Startup publishes the database before connecting, so the pairing
        // completion is the third event.
        let events = h.wait_events(3).await;
        let reg = registry(h.root.path());
        assert!(reg.accounts[0].paired);
        assert_eq!(reg.accounts[0].pn.as_deref(), Some("5511987654321"));
        assert_eq!(
            events[2],
            DomainEvent::Paired {
                account_id: reg.accounts[0].id.clone(),
                pn: Some("5511987654321".into())
            }
        );
        h.shutdown().await;
    }

    #[tokio::test]
    async fn actor_resumes_paired_account() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        // Startup publishes the database (`DatabaseReady`) before the link
        // starts (`Connecting`).
        let started = h.wait_events(2).await;
        assert_eq!(
            (&started[0], &started[1]),
            (&DomainEvent::DatabaseReady, &DomainEvent::Connecting)
        );
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        assert_eq!(*h.link.starts.lock().unwrap(), vec![None]);
        h.link.inject(DomainEvent::Connected);
        assert_eq!(h.wait_events(3).await[2], DomainEvent::Connected);
        h.shutdown().await;
    }

    #[tokio::test]
    async fn connected_learns_lid_mapping_subject_and_backfills_names() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        // History-era rows: an unmapped LID chat stuck with a fallback name
        // and a subject-less group.
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, last_ts) VALUES ('12345@lid','dm','+12345',10)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, last_ts) VALUES ('g@g.us','group',20)",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        h.link
            .lid_map
            .lock()
            .unwrap()
            .insert("12345@lid".into(), "5511917765309@s.whatsapp.net".into());
        h.link
            .group_subjects
            .lock()
            .unwrap()
            .insert("g@g.us".into(), "Family".into());
        h.wait_events(2).await;
        h.link.inject(DomainEvent::Connected);
        // Both chats refresh through deltas: the mapped LID chat and the
        // group that gained its subject.
        until(|| {
            h.sink
                .events()
                .iter()
                .filter(|e| matches!(e, DomainEvent::Delta(ModelDelta::ChatUpserted { .. })))
                .count()
                >= 2
        })
        .await;
        let got: Vec<String> = h
            .sink
            .events()
            .iter()
            .filter_map(|e| match e {
                DomainEvent::Delta(ModelDelta::ChatUpserted { jid }) => Some(jid.clone()),
                _ => None,
            })
            .collect();
        assert!(
            got.contains(&"5511917765309@s.whatsapp.net".to_string()),
            "{got:?}"
        );
        assert!(got.contains(&"g@g.us".to_string()), "{got:?}");
        let root = h.shutdown().await;
        // The mapping is durable and the names converged: the LID chat now
        // resolves to the mapped phone number, the group carries its subject.
        let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
        assert_eq!(
            crate::store::chats::pn_for_lid(&conn, "12345@lid"),
            Some("5511917765309@s.whatsapp.net".to_string())
        );
        let name = |jid: &str| -> String {
            conn.query_row("SELECT name FROM chats WHERE jid = ?1", [jid], |r| r.get(0))
                .unwrap_or_default()
        };
        assert_eq!(name("5511917765309@s.whatsapp.net"), "+55 11 91776-5309");
        assert_eq!(name("g@g.us"), "Family");
    }

    #[tokio::test]
    async fn contact_changed_intake_persists_and_refreshes() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, last_ts)
                 VALUES ('5511917765309@s.whatsapp.net','dm','+55 11 91776-5309',10)",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        h.wait_events(2).await;
        h.link.inject(DomainEvent::ContactChanged {
            jid: "5511917765309@s.whatsapp.net".into(),
            full_name: Some("Ann Doe".into()),
            first_name: Some("Ann".into()),
            lid_jid: Some("12345@lid".into()),
            pn_jid: Some("5511917765309@s.whatsapp.net".into()),
        });
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Delta(ModelDelta::ChatUpserted { jid })
                    if jid == "5511917765309@s.whatsapp.net")
            })
        })
        .await;
        let root = h.shutdown().await;
        let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
        let (name, saved): (String, String) = conn
            .query_row(
                "SELECT c.name, t.saved_name FROM chats c
                 JOIN contacts t ON t.jid = c.jid WHERE c.jid = ?1",
                ["5511917765309@s.whatsapp.net"],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(name, "Ann Doe");
        assert_eq!(saved, "Ann Doe");
        assert_eq!(
            crate::store::chats::pn_for_lid(&conn, "12345@lid"),
            Some("5511917765309@s.whatsapp.net".to_string())
        );
    }

    #[tokio::test]
    async fn business_name_intake_persists_and_refreshes() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, last_ts)
                 VALUES ('5511917765309@s.whatsapp.net','dm','+55 11 91776-5309',10)",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        h.wait_events(2).await;
        h.link.inject(DomainEvent::BusinessNameChanged {
            jid: "5511917765309@s.whatsapp.net".into(),
            verified_name: "Acme Inc".into(),
        });
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Delta(ModelDelta::ChatUpserted { jid })
                    if jid == "5511917765309@s.whatsapp.net")
            })
        })
        .await;
        let root = h.shutdown().await;
        let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
        let (name, business): (String, String) = conn
            .query_row(
                "SELECT c.name, t.business_name FROM chats c
                 JOIN contacts t ON t.jid = c.jid WHERE c.jid = ?1",
                ["5511917765309@s.whatsapp.net"],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(name, "Acme Inc");
        assert_eq!(business, "Acme Inc");
    }

    /// M-I1 (F5a): `Connected` reaches the sink before a blocked contact
    /// resync completes — the connect stall is gone (resync + name
    /// refresh run as spawned work after the forward).
    #[tokio::test]
    async fn connected_emits_before_blocked_resync_completes() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, last_ts)
                 VALUES ('5511917765309@s.whatsapp.net','dm','+55 11 91776-5309',10)",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        h.wait_events(2).await;
        *h.link.resync_block.lock().unwrap() = true;
        h.link.inject(DomainEvent::Connected);
        until(|| *h.link.resync_started.lock().unwrap() == 1).await;
        assert!(
            h.sink.events().contains(&DomainEvent::Connected),
            "Connected must forward while resync is still blocked"
        );
        assert!(
            h.link.resyncs.lock().unwrap().is_empty(),
            "resync has not completed yet"
        );
        h.link.resync_gate.notify_waiters();
        until(|| h.link.resyncs.lock().unwrap().len() == 1).await;
        h.shutdown().await;
    }

    /// M-I10 (F5a): a LID lookup miss does not burn the guard — the next
    /// intake trigger retries and links the alias when the cache learned
    /// the mapping meanwhile.
    #[tokio::test]
    async fn lid_lookup_miss_retries_on_later_intake() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let mut m1 = received("12345@lid", "L1");
        m1.sender = "12345@lid".into();
        h.link
            .inject(DomainEvent::MessageReceived { messages: vec![m1] });
        until(|| h.link.lid_calls.lock().unwrap().len() == 1).await;
        h.link
            .lid_map
            .lock()
            .unwrap()
            .insert("12345@lid".into(), "5511917765309@s.whatsapp.net".into());
        let mut m2 = received("12345@lid", "L2");
        m2.sender = "12345@lid".into();
        h.link
            .inject(DomainEvent::MessageReceived { messages: vec![m2] });
        until(|| h.link.lid_calls.lock().unwrap().len() == 2).await;
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("startup key")
            .to_hex();
        let conn = open_p1(&paths.app_db, &key).unwrap();
        assert_eq!(
            crate::store::chats::pn_for_lid(&conn, "12345@lid").as_deref(),
            Some("5511917765309@s.whatsapp.net")
        );
        h.shutdown().await;
    }

    /// M-I4 (F5a): expired rows are swept on Connected and by the 1 s tick.
    #[tokio::test]
    async fn expired_rows_swept_on_connect_and_tick() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        let root_path = root.path().to_path_buf();
        let insert_expired = |id: &str| {
            let conn = open_p1(&account_paths(&root_path, "a").app_db, &key_hex).unwrap();
            assert!(crate::store::messages::upsert_message(
                &conn,
                &crate::store::messages::MessageRow {
                    chat: "c@s.whatsapp.net".into(),
                    id: id.into(),
                    sender: "c@s.whatsapp.net".into(),
                    from_me: false,
                    ts: 10,
                    server_ts: 10,
                    kind: "text".into(),
                    body: "old".into(),
                    expires_at: Some(1),
                    status: "delivered".into(),
                    ..Default::default()
                }
            ));
        };
        insert_expired("exp1");
        let h = spawn_with(root, keys);
        h.wait_events(2).await;
        h.link.inject(DomainEvent::Connected);
        until(|| {
            h.sink.events().contains(&DomainEvent::Connected)
                && crate::store::messages::message_by_id(
                    &open_p1(&account_paths(h.root.path(), "a").app_db, &key_hex).unwrap(),
                    "c@s.whatsapp.net",
                    "exp1",
                )
                .is_none()
        })
        .await;
        // Tick path: a row expiring after connect goes on the 1 s sweep.
        insert_expired("exp2");
        until(|| {
            crate::store::messages::message_by_id(
                &open_p1(&account_paths(h.root.path(), "a").app_db, &key_hex).unwrap(),
                "c@s.whatsapp.net",
                "exp2",
            )
            .is_none()
        })
        .await;
        h.shutdown().await;
    }

    #[tokio::test]
    async fn connected_resyncs_contact_collection_when_names_missing() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, last_ts)
                 VALUES ('5511917765309@s.whatsapp.net','dm','+55 11 91776-5309',10)",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        h.wait_events(2).await;
        h.link.inject(DomainEvent::Connected);
        // M-I1: `Connected` forwards first; the resync runs behind it as
        // spawned work, so wait for the resync itself, not the forward.
        assert_eq!(h.wait_events(3).await[2], DomainEvent::Connected);
        until(|| h.link.resyncs.lock().unwrap().len() == 1).await;
        assert_eq!(
            *h.link.resyncs.lock().unwrap(),
            vec!["synced=[critical_unblock_low]".to_string()]
        );
        h.shutdown().await;
    }

    #[tokio::test]
    async fn connected_skips_contact_resync_when_names_resolve() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, last_ts)
                 VALUES ('c@s.whatsapp.net','dm','Cee',10)",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        h.wait_events(2).await;
        h.link.inject(DomainEvent::Connected);
        assert_eq!(h.wait_events(3).await[2], DomainEvent::Connected);
        assert!(h.link.resyncs.lock().unwrap().is_empty());
        h.shutdown().await;
    }

    #[tokio::test]
    async fn connected_caches_avatars_and_emits_avatar_delta() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        // Pair the entry so the bulk sweep covers self too.
        let mut reg = load_registry(root.path()).unwrap();
        reg.accounts[0].pn = Some("5511000000000".into());
        save_registry(root.path(), &reg).unwrap();
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, last_ts) VALUES ('g@g.us','group','Family',20)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, last_ts) VALUES ('c@s.whatsapp.net','dm','C',10)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO contacts(jid, saved_name) VALUES ('c@s.whatsapp.net','Cee')",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        h.link.avatars.lock().unwrap().insert(
            "g@g.us".into(),
            AvatarFetch::Fresh(b"\xff\xd8group-pic".to_vec(), "gpic1".into()),
        );
        h.link.avatars.lock().unwrap().insert(
            "c@s.whatsapp.net".into(),
            AvatarFetch::Fresh(b"\xff\xd8dm-pic".to_vec(), "cpic1".into()),
        );
        h.link.avatars.lock().unwrap().insert(
            "5511000000000@s.whatsapp.net".into(),
            AvatarFetch::Fresh(b"\xff\xd8self-pic".to_vec(), "spic1".into()),
        );
        h.wait_events(2).await;
        h.link.inject(DomainEvent::Connected);
        // Self plus both chats refresh through avatar deltas.
        until(|| {
            h.sink
                .events()
                .iter()
                .filter(|e| matches!(e, DomainEvent::Delta(ModelDelta::AvatarChanged { .. })))
                .count()
                >= 3
        })
        .await;
        // Conditional lookups carry the (empty) known picture id.
        assert!(
            h.link
                .avatar_fetches
                .lock()
                .unwrap()
                .iter()
                .all(|(_, known)| known.is_none()),
            "{:?}",
            h.link.avatar_fetches.lock().unwrap()
        );
        let root = h.shutdown().await;
        // Files land under media/avatars keyed by jid + picture id.
        let avatars = account_paths(root.path(), "a").media.join("avatars");
        assert!(avatars.join("g_g.us__gpic1.jpg").exists(), "{avatars:?}");
        assert!(
            avatars.join("c_s.whatsapp.net__cpic1.jpg").exists(),
            "{avatars:?}"
        );
        assert!(
            avatars
                .join("5511000000000_s.whatsapp.net__spic1.jpg")
                .exists(),
            "{avatars:?}"
        );
        // The DB records picture ids, paths and the self picture.
        let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
        let (id, path): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT avatar_id, avatar_path FROM chats WHERE jid = 'g@g.us'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(id.as_deref(), Some("gpic1"));
        assert!(
            path.is_some_and(|p| p.ends_with("g_g.us__gpic1.jpg")),
            "{id:?}"
        );
        let (cid, _): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT avatar_id, avatar_path FROM contacts WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(cid.as_deref(), Some("cpic1"));
        assert!(crate::store::avatars::self_avatar_url(&conn).ends_with("spic1.jpg"));
    }

    #[tokio::test]
    async fn gone_picture_clears_cache_failed_keeps_it() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        let cache = |conn: &rusqlite::Connection, jid: &str, pic: &str| {
            let media = account_paths(root.path(), "a").media;
            let path =
                crate::store::avatars::write_avatar(&media, jid, pic, b"\xff\xd8old").unwrap();
            crate::store::avatars::record_avatar(
                conn,
                crate::store::avatars::AvatarOwner::Chat,
                jid,
                pic,
                &path,
            );
            path
        };
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            for (jid, subj) in [("gone@g.us", "Gone"), ("kept@g.us", "Kept")] {
                conn.execute(
                    "INSERT INTO chats(jid, kind, name, last_ts) VALUES (?1,'group',?2,20)",
                    [jid, subj],
                )
                .unwrap();
                cache(&conn, jid, "oldpic");
            }
        }
        let h = spawn_with(root, keys);
        h.link
            .avatars
            .lock()
            .unwrap()
            .insert("gone@g.us".into(), AvatarFetch::Gone);
        // No fake entry for kept@g.us: the fake reports Failed (transient).
        h.wait_events(2).await;
        h.link.inject(DomainEvent::GroupChanged {
            jid: "gone@g.us".into(),
            subject: None,
            parts: Default::default(),
        });
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Delta(ModelDelta::AvatarChanged { jid }) if jid == "gone@g.us")
            })
        })
        .await;
        h.link.inject(DomainEvent::GroupChanged {
            jid: "kept@g.us".into(),
            subject: None,
            parts: Default::default(),
        });
        until(|| {
            h.link
                .avatar_fetches
                .lock()
                .unwrap()
                .iter()
                .any(|(j, _)| j == "kept@g.us")
        })
        .await;
        // Let the keep-path task finish past the fetch recording, then assert
        // silence for it before the harness (and its sink) is consumed.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!h.sink.events().iter().any(|e| {
            matches!(e, DomainEvent::Delta(ModelDelta::AvatarChanged { jid }) if jid == "kept@g.us")
        }));
        let root = h.shutdown().await;
        let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
        // Gone: columns cleared and the cached file deleted.
        let (id, path): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT avatar_id, avatar_path FROM chats WHERE jid = 'gone@g.us'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((id.as_deref(), path.as_deref()), (None, None));
        assert!(
            !account_paths(root.path(), "a")
                .media
                .join("avatars")
                .join("gone_g.us__oldpic.jpg")
                .exists()
        );
        // Failed: the cached picture survives, with no delta for it.
        let (kid, kpath): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT avatar_id, avatar_path FROM chats WHERE jid = 'kept@g.us'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(kid.as_deref(), Some("oldpic"));
        assert!(kpath.is_some_and(|p| std::path::Path::new(&p).exists()));
    }

    #[tokio::test]
    async fn download_media_redownloads_after_expiry_with_fake_link() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        // Account key bytes for the encrypted-cache assertion below.
        let file_key: [u8; 32] = get_or_create_key(&keys, "a").await.unwrap().0;
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name) VALUES ('c@s.whatsapp.net','dm','C')",
                [],
            )
            .unwrap();
            // The `media_id` FK requires the index row before the message row.
            crate::store::media::insert_media(
                &conn,
                &crate::store::media::MediaRow {
                    id: "mid-doc".into(),
                    mime: "application/pdf".into(),
                    size: 18,
                    sha256: Some(vec![1u8; 32]),
                    enc_sha256: Some(vec![2u8; 32]),
                    direct_path: Some("/enc/stale".into()),
                    media_key: Some(vec![0x5au8; 32]),
                    state: "pending".into(),
                    ..Default::default()
                },
            );
            conn.execute(
                "INSERT INTO messages(chat, id, sender, from_me, kind, media_id) VALUES
                 ('c@s.whatsapp.net','M1','c@s.whatsapp.net',0,'document','mid-doc')",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        // CDN copy gone; the phone re-hosts at a fresh path.
        *h.link.media_bytes.lock().unwrap() = b"pdf-plaintext-bytes!".to_vec();
        *h.link.media_expired.lock().unwrap() = true;
        *h.link.media_reupload_to.lock().unwrap() = Some("/enc/fresh".into());
        h.wait_events(2).await;
        h.tx.try_send(Command::DownloadMedia {
            media_id: "mid-doc".into(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Delta(ModelDelta::MediaReady { media_id }) if media_id == "mid-doc")
            })
        })
        .await;
        // T23 honest progress: the fake link is whole-buffer, so only
        // the completion count is reported — no fake 0% start event.
        let prog: Vec<(u64, u64)> = h
            .sink
            .events()
            .iter()
            .filter_map(|e| match e {
                DomainEvent::Delta(ModelDelta::MediaProgress {
                    media_id,
                    received,
                    total,
                }) if media_id == "mid-doc" => Some((*received, *total)),
                _ => None,
            })
            .collect();
        let n = b"pdf-plaintext-bytes!".len() as u64;
        assert_eq!(prog, vec![(n, n)], "{prog:?}");
        let root = h.shutdown().await;
        // The index rotated to the reuploaded path and cached the bytes.
        let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
        let row = crate::store::media::get_media(&conn, "mid-doc").unwrap();
        assert_eq!(row.state, "cached");
        assert_eq!(row.direct_path.as_deref(), Some("/enc/fresh"));
        // Decrypt with the account key through the encrypted cache.
        let media_dir = account_paths(root.path(), "a").media;
        let back = crate::store::media::load_media_file(&media_dir, &file_key, "mid-doc").unwrap();
        assert_eq!(back, b"pdf-plaintext-bytes!");
    }

    /// M-I7 (F5a): two concurrent downloads of the same media id hit the
    /// transport once (avatar-style in-flight dedup); a distinct id still
    /// proceeds.
    #[tokio::test]
    async fn duplicate_download_media_dedupes_in_flight() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name) VALUES ('c@s.whatsapp.net','dm','C')",
                [],
            )
            .unwrap();
            for (mid, msg) in [("mid-1", "M1"), ("mid-2", "M2")] {
                crate::store::media::insert_media(
                    &conn,
                    &crate::store::media::MediaRow {
                        id: mid.into(),
                        mime: "image/jpeg".into(),
                        size: 5,
                        sha256: Some(vec![1u8; 32]),
                        enc_sha256: Some(vec![2u8; 32]),
                        direct_path: Some("/enc/x".into()),
                        media_key: Some(vec![0x5au8; 32]),
                        state: "pending".into(),
                        ..Default::default()
                    },
                );
                conn.execute(
                    "INSERT INTO messages(chat, id, sender, from_me, kind, media_id) VALUES
                     ('c@s.whatsapp.net',?1,'c@s.whatsapp.net',0,'image',?2)",
                    rusqlite::params![msg, mid],
                )
                .unwrap();
            }
        }
        let h = spawn_with(root, keys);
        *h.link.media_bytes.lock().unwrap() = b"thumb".to_vec();
        *h.link.download_block.lock().unwrap() = true;
        h.wait_events(2).await;
        h.tx.try_send(Command::DownloadMedia {
            media_id: "mid-1".into(),
        })
        .unwrap();
        h.tx.try_send(Command::DownloadMedia {
            media_id: "mid-1".into(),
        })
        .unwrap();
        h.tx.try_send(Command::DownloadMedia {
            media_id: "mid-2".into(),
        })
        .unwrap();
        until(|| *h.link.media_downloads.lock().unwrap() == 2).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            *h.link.media_downloads.lock().unwrap(),
            2,
            "duplicate mid-1 must not reach the transport again"
        );
        h.link.download_gate.notify_waiters();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Delta(ModelDelta::MediaReady { media_id }) if media_id == "mid-1")
            })
        })
        .await;
        h.shutdown().await;
    }

    /// M-I7 (F5a): an over-cap upload file is rejected from its stat size
    /// before any read — the transport upload is never called.
    #[tokio::test]
    async fn oversize_upload_errors_without_upload_call() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let big = h.root.path().join("big.webp");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(super::super::media::upload_cap_for_kind("sticker") + 1)
            .unwrap();
        drop(f);
        h.tx.try_send(Command::UploadMedia {
            req_id: 5,
            path: big.to_string_lossy().into_owned(),
            kind: "sticker".into(),
            mime: "image/webp".into(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::SendResult {
                        req_id: 5,
                        error: Some(_)
                    })
                )
            })
        })
        .await;
        assert_eq!(
            *h.link.media_upload_calls.lock().unwrap(),
            0,
            "over-cap file must be rejected before the upload call"
        );
        h.shutdown().await;
    }

    /// M-C1 (F5a): `SendMedia` uploads the file, then sends it through the
    /// media path: the adopted row carries kind/media_id/caption.
    #[tokio::test]
    async fn send_media_command_uploads_sends_and_adopts() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        *h.link.media_upload.lock().unwrap() = Some(UploadedMedia {
            url: String::new(),
            direct_path: "/enc/up".into(),
            media_key: [3u8; 32],
            file_sha256: [7u8; 32],
            file_enc_sha256: [8u8; 32],
            file_length: 5,
            jpeg_thumbnail: None,
            seconds: None,
            ptt: false,
            waveform: None,
            width: None,
            height: None,
        });
        let link = Arc::new(RecordingSendLink::default());
        *h.link.send_link.lock().unwrap() = Some(link.clone());
        let path = h.root.path().join("pic.jpg");
        std::fs::write(&path, b"thumb").unwrap();
        h.tx.try_send(Command::SendMedia {
            req_id: 21,
            chat: "c@s.whatsapp.net".into(),
            path: path.to_string_lossy().into_owned(),
            kind: "image".into(),
            mime: "image/jpeg".into(),
            caption: "beach".into(),
            view_once: false,
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::SendResult {
                        req_id: 21,
                        error: None
                    })
                )
            })
        })
        .await;
        assert_eq!(
            *link.media.lock().unwrap(),
            [(
                "c@s.whatsapp.net".to_string(),
                "image".to_string(),
                "image/jpeg".to_string(),
                "beach".to_string()
            )]
        );
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("startup key")
            .to_hex();
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let row = crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "SERVER1")
            .expect("adopted media row");
        assert_eq!(row.kind, "image");
        assert_eq!(row.body, "beach");
        assert_eq!(row.status, "sent");
        assert_eq!(row.media_id.as_deref(), Some("07".repeat(32).as_str()));
        h.shutdown().await;
    }

    /// M-C1 (F5a): an over-cap SendMedia file is rejected from stat before
    /// upload or send — no transport upload call, explicit SendResult.
    #[tokio::test]
    async fn send_media_oversize_rejected_before_upload() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let link = Arc::new(RecordingSendLink::default());
        *h.link.send_link.lock().unwrap() = Some(link.clone());
        let big = h.root.path().join("big.webp");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(super::super::media::upload_cap_for_kind("sticker") + 1)
            .unwrap();
        drop(f);
        h.tx.try_send(Command::SendMedia {
            req_id: 23,
            chat: "c@s.whatsapp.net".into(),
            path: big.to_string_lossy().into_owned(),
            kind: "sticker".into(),
            mime: "image/webp".into(),
            caption: String::new(),
            view_once: false,
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::SendResult {
                        req_id: 23,
                        error: Some(_)
                    })
                )
            })
        })
        .await;
        assert_eq!(*h.link.media_upload_calls.lock().unwrap(), 0);
        assert!(link.media.lock().unwrap().is_empty());
        h.shutdown().await;
    }

    /// M-C1 (F5a): an image intake whose indexed size passes the auto rule
    /// triggers exactly one download through the deduped spawn.
    #[tokio::test]
    async fn image_intake_triggers_one_auto_download() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            crate::store::media::insert_media(
                &conn,
                &crate::store::media::MediaRow {
                    id: "mid-auto".into(),
                    mime: "image/jpeg".into(),
                    size: 5,
                    sha256: Some(vec![1u8; 32]),
                    enc_sha256: Some(vec![2u8; 32]),
                    direct_path: Some("/enc/x".into()),
                    media_key: Some(vec![0x5au8; 32]),
                    state: "pending".into(),
                    ..Default::default()
                },
            );
        }
        let h = spawn_with(root, keys);
        *h.link.media_bytes.lock().unwrap() = b"thumb".to_vec();
        h.wait_events(2).await;
        let mut m = received("c@s.whatsapp.net", "IMG1");
        m.kind = "image".into();
        m.media_id = Some("mid-auto".into());
        h.link
            .inject(DomainEvent::MessageReceived { messages: vec![m] });
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Delta(ModelDelta::MediaReady { media_id }) if media_id == "mid-auto")
            })
        })
        .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            *h.link.media_downloads.lock().unwrap(),
            1,
            "auto-download fires exactly once"
        );
        h.shutdown().await;
    }

    /// M-C1 (F5a): retrying a failed text row resends the stored
    /// body/quoted under a fresh pending row; the failed row stays.
    #[tokio::test]
    async fn retry_failed_text_resends_stored_body() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let link = Arc::new(RecordingSendLink::default());
        *link.fail.lock().unwrap() = true;
        *h.link.send_link.lock().unwrap() = Some(link.clone());
        h.tx.try_send(Command::SendText {
            req_id: 31,
            chat: "c@s.whatsapp.net".into(),
            body: "hello again".into(),
            quoted_id: Some("Q1".into()),

            mentioned_jids: Vec::new(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::SendResult {
                        req_id: 31,
                        error: Some(ErrorCode::Link)
                    })
                )
            })
        })
        .await;
        *link.fail.lock().unwrap() = false;
        h.tx.try_send(Command::RetryMessage {
            chat: "c@s.whatsapp.net".into(),
            msg_id: "pending-31".into(),
        })
        .unwrap();
        until(|| link.texts.lock().unwrap().len() == 2).await;
        assert_eq!(
            *link.texts.lock().unwrap(),
            [
                (
                    "c@s.whatsapp.net".to_string(),
                    "hello again".to_string(),
                    Some("Q1".to_string())
                ),
                (
                    "c@s.whatsapp.net".to_string(),
                    "hello again".to_string(),
                    Some("Q1".to_string())
                ),
            ]
        );
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("startup key")
            .to_hex();
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let sent = crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "SERVER1")
            .expect("retried row adopted");
        assert_eq!(sent.status, "sent");
        assert_eq!(sent.body, "hello again");
        let failed = crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "pending-31")
            .expect("failed row stays as history");
        assert_eq!(failed.status, "failed");
        h.shutdown().await;
    }

    /// M-C1 (F5a): retry errors explicitly when the row is gone or not
    /// failed — never a silent no-op.
    #[tokio::test]
    async fn retry_missing_or_not_failed_errors() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let link = Arc::new(RecordingSendLink::default());
        *h.link.send_link.lock().unwrap() = Some(link.clone());
        h.tx.try_send(Command::RetryMessage {
            chat: "c@s.whatsapp.net".into(),
            msg_id: "nope".into(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Error { code: ErrorCode::Internal, message } if message.contains("not found"))
            })
        })
        .await;
        h.tx.try_send(Command::SendText {
            req_id: 41,
            chat: "c@s.whatsapp.net".into(),
            body: "hi".into(),
            quoted_id: None,

            mentioned_jids: Vec::new(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::SendResult {
                        req_id: 41,
                        error: None
                    })
                )
            })
        })
        .await;
        h.tx.try_send(Command::RetryMessage {
            chat: "c@s.whatsapp.net".into(),
            msg_id: "SERVER1".into(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Error { code: ErrorCode::Internal, message } if message.contains("not failed"))
            })
        })
        .await;
        assert_eq!(link.texts.lock().unwrap().len(), 1, "no extra send fired");
        h.shutdown().await;
    }

    /// M-C1 (F5a): ConsumeViewOnce clears the row's body/media exactly
    /// once and refreshes the timeline off MessageChanged.
    #[tokio::test]
    async fn consume_view_once_command_clears_row() {
        use crate::backend::keystore::get_or_create_key;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            assert!(crate::store::messages::upsert_message(
                &conn,
                &crate::store::messages::MessageRow {
                    chat: "c@s.whatsapp.net".into(),
                    id: "V1".into(),
                    sender: "c@s.whatsapp.net".into(),
                    from_me: false,
                    ts: 100,
                    server_ts: 100,
                    kind: "image".into(),
                    body: "secret".into(),
                    view_once: true,
                    status: "delivered".into(),
                    ..Default::default()
                }
            ));
        }
        let h = spawn_with(root, keys);
        h.wait_events(2).await;
        h.tx.try_send(Command::ConsumeViewOnce {
            chat: "c@s.whatsapp.net".into(),
            msg_id: "V1".into(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(e, DomainEvent::Delta(ModelDelta::MessageChanged { msg_id, .. }) if msg_id == "V1")
            })
        })
        .await;
        let paths = account_paths(h.root.path(), "a");
        let conn = open_p1(&paths.app_db, &key_hex).unwrap();
        let row = crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "V1")
            .expect("row remains as opened placeholder");
        assert!(row.body.is_empty(), "view-once body cleared after open");
        h.shutdown().await;
    }

    #[tokio::test]
    async fn resume_keystore_failure_then_retry_recovers() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::failing());
        let events = h.wait_events(1).await;
        assert!(
            matches!(
                events[0],
                DomainEvent::Error {
                    code: ErrorCode::Keystore,
                    ..
                }
            ),
            "{events:?}"
        );
        assert!(h.link.starts.lock().unwrap().is_empty());
        assert_eq!(registry(h.root.path()).active.as_deref(), Some("a"));
        h.keys.set_failing(false);
        h.tx.try_send(Command::Retry).unwrap();
        // Retry republishes the database before reconnecting.
        assert_eq!(h.wait_events(3).await[2], DomainEvent::Connecting);
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        assert_eq!(*h.link.starts.lock().unwrap(), vec![None]);
        assert_eq!(registry(h.root.path()).active.as_deref(), Some("a"));
        h.shutdown().await;
    }

    #[tokio::test]
    async fn actor_keystore_failure_emits_error_and_creates_no_db() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let h = spawn_with(tempfile::tempdir().unwrap(), MemoryStore::failing());
        h.wait_events(1).await;
        h.tx.try_send(Command::StartPairing(PairMode::Qr)).unwrap();
        let events = h.wait_events(2).await;
        assert!(matches!(
            events[1],
            DomainEvent::Error {
                code: ErrorCode::Keystore,
                ..
            }
        ));
        let root = h.shutdown().await;
        let mut found = Vec::new();
        find_files(root.path(), "app.db", &mut found);
        assert!(found.is_empty(), "{found:?}");
        assert!(registry(root.path()).accounts.is_empty());
    }

    /// W3/T16: a key minted by a `prepare` that then fails to open the
    /// database must not leak forever — the failure cleanup deletes it
    /// (the reused entry itself is retained for a later retry).
    #[tokio::test]
    async fn prepare_failure_after_mint_deletes_orphan_key() {
        use std::os::unix::fs::PermissionsExt;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", false)], "a");
        let dir = account_paths(root.path(), "a").dir;
        // Read-only account dir: the key mints, `open_p1` cannot create.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        h.tx.try_send(Command::StartPairing(PairMode::Qr)).unwrap();
        until(|| {
            h.sink
                .events()
                .iter()
                .any(|e| matches!(e, DomainEvent::Error { .. }))
        })
        .await;
        // Give the cleanup (right after the error) a beat to land, then
        // restore writability for shutdown bookkeeping.
        tokio::time::sleep(Duration::from_millis(50)).await;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            h.keys.get("a").await.unwrap(),
            None,
            "minted key must be deleted when prepare fails after minting"
        );
        let reg = registry(h.root.path());
        assert_eq!(reg.accounts.len(), 1, "reused entry is retained");
        h.shutdown().await;
    }

    /// W3/T16: when the link dies during pairing, `Retry` re-emits
    /// `StartPairing` with the same mode exactly once more (honest
    /// retry, not a silent no-op or a bare onboarding).
    #[tokio::test]
    async fn retry_after_pairing_link_failure_restarts_pairing_once() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let h = spawn_with(tempfile::tempdir().unwrap(), MemoryStore::default());
        h.wait_events(1).await;
        *h.link.fail_start.lock().unwrap() = true;
        h.tx.try_send(Command::StartPairing(PairMode::Qr)).unwrap();
        until(|| h.link.starts.lock().unwrap().len() == 1).await;
        until(|| {
            h.sink
                .events()
                .iter()
                .any(|e| matches!(e, DomainEvent::Error { .. }))
        })
        .await;
        *h.link.fail_start.lock().unwrap() = false;
        h.tx.try_send(Command::Retry).unwrap();
        until(|| h.link.starts.lock().unwrap().len() == 2).await;
        assert_eq!(
            *h.link.starts.lock().unwrap(),
            vec![Some(PairMode::Qr), Some(PairMode::Qr)]
        );
        h.shutdown().await;
    }

    async fn assert_wiped_only_a(h: Harness, n: usize) {
        let events = h.wait_events(n).await;
        assert_eq!(
            events[n - 2..],
            [
                DomainEvent::LoggedOut {
                    account_id: "a".into(),
                    reason: "explicit_logout".into(),
                    message: String::new(),
                },
                DomainEvent::NeedsOnboarding
            ]
        );
        assert!(h.keys.get("a").await.unwrap().is_none());
        let root = h.shutdown().await;
        assert!(!account_paths(root.path(), "a").dir.exists());
        assert!(account_paths(root.path(), "b").dir.exists());
        let reg = registry(root.path());
        assert_eq!(reg.active, None);
        assert_eq!(
            reg.accounts
                .iter()
                .map(|a| a.id.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
    }

    #[tokio::test]
    async fn logout_wipes_only_that_account() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true), ("b", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        assert!(h.keys.get("a").await.unwrap().is_some());
        h.tx.try_send(Command::Logout).unwrap();
        until(|| *h.link.logouts.lock().unwrap() == 1).await;
        // Four events now: DatabaseReady + Connecting precede the wipe pair.
        assert_wiped_only_a(h, 4).await;
    }

    #[tokio::test]
    async fn dropped_full_surfaces_error() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        // A full mailbox drops events the receipt already covered: surface it
        // instead of hiding the gap.
        h.link.set_dropped(2);
        h.link.inject(DomainEvent::Connected);
        let events = h.wait_events(3).await;
        let found = events.iter().find_map(|e| match e {
            DomainEvent::Error { code, message } => Some((code.clone(), message.clone())),
            _ => None,
        });
        let Some((code, message)) = found else {
            panic!("expected dropped_full Error, got {events:?}");
        };
        assert_eq!(code, ErrorCode::Internal);
        assert!(message.contains('2'), "{message}");
        // Same count again: no duplicate error.
        let seen = h.sink.events().len();
        h.link.inject(DomainEvent::Disconnected {
            reason: "gone".into(),
        });
        until(|| h.sink.events().len() > seen).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(h.sink.events().len(), seen + 1);
        h.shutdown().await;
    }

    #[tokio::test]
    async fn no_orphan_paired_entry_after_resume_failure() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::failing());
        let events = h.wait_events(1).await;
        assert!(matches!(
            events[0],
            DomainEvent::Error {
                code: ErrorCode::Keystore,
                ..
            }
        ));
        assert!(h.link.starts.lock().unwrap().is_empty());
        h.keys.set_failing(false);
        // Pairing UI retry with a paired active entry resumes it instead of
        // creating an orphan second entry.
        h.tx.try_send(Command::StartPairing(PairMode::Qr)).unwrap();
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        assert_eq!(*h.link.starts.lock().unwrap(), vec![None]);
        let reg = registry(h.root.path());
        assert_eq!(reg.accounts.len(), 1);
        assert_eq!(reg.accounts[0].id, "a");
        assert!(reg.accounts[0].paired);
        assert_eq!(reg.active.as_deref(), Some("a"));
        h.shutdown().await;
    }

    /// W3/T15 (D3): a server-sent `LoggedOut` is non-destructive — the
    /// account entry is retained unpaired with the logout message
    /// persisted, `app.db` and the key survive, and no `NeedsOnboarding`
    /// is emitted (the bridge shows its own `logged_out` screen).
    /// Only the explicit voluntary logout wipes (see
    /// `logout_wipes_only_that_account`).
    #[tokio::test]
    async fn server_logged_out_retains_history_and_entry() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true), ("b", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        h.link.inject(DomainEvent::LoggedOut {
            account_id: String::new(),
            reason: "LoggedOut".into(),
            message: "This device was unlinked.".into(),
        });
        let events = h.wait_events(3).await;
        assert_eq!(
            events[2],
            DomainEvent::LoggedOut {
                account_id: "a".into(),
                reason: "LoggedOut".into(),
                message: "This device was unlinked.".into(),
            },
            "{events:?}"
        );
        assert!(
            !events.contains(&DomainEvent::NeedsOnboarding),
            "server logout must not fall back to onboarding: {events:?}"
        );
        assert!(h.keys.get("a").await.unwrap().is_some());
        let root = h.shutdown().await;
        assert!(account_paths(root.path(), "a").app_db.exists());
        assert!(account_paths(root.path(), "b").dir.exists());
        let reg = registry(root.path());
        assert_eq!(reg.active.as_deref(), Some("a"));
        let a = reg
            .accounts
            .iter()
            .find(|e| e.id == "a")
            .expect("entry retained");
        assert!(!a.paired, "retained entry is unpaired");
        assert_eq!(
            a.logout_message.as_deref(),
            Some("This device was unlinked.")
        );
    }

    /// W3/T17: `Paired` enters the distinct `Syncing` state (composer not
    /// released early — no `Connected` is fabricated) and a disconnect
    /// forwards visibly with its reason instead of being swallowed.
    #[tokio::test]
    async fn paired_enters_syncing_and_disconnect_is_visible() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        h.link.inject(DomainEvent::Paired {
            account_id: String::new(),
            pn: Some("5511987654321".into()),
        });
        let events = h.wait_events(4).await;
        let paired_at = events
            .iter()
            .position(|e| matches!(e, DomainEvent::Paired { .. }))
            .expect("Paired forwarded");
        assert_eq!(events[paired_at + 1], DomainEvent::Syncing, "{events:?}");
        assert!(
            !events.contains(&DomainEvent::Connected),
            "Syncing must not release the composer early: {events:?}"
        );
        h.link.inject(DomainEvent::Disconnected {
            reason: "read error: boom".into(),
        });
        let events = h.wait_events(5).await;
        assert_eq!(
            events[4],
            DomainEvent::Disconnected {
                reason: "read error: boom".into()
            },
            "{events:?}"
        );
        h.shutdown().await;
    }

    /// W3/T18: `ReconnectSession` pauses/resumes the live link once
    /// without recreating the session, and is vetoed after a retained
    /// server logout (the account must be paired again).
    #[tokio::test]
    async fn reconnect_session_pauses_resumes_once_and_vetoes_after_logout() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        h.tx.try_send(Command::ReconnectSession).unwrap();
        until(|| *h.link.resumes.lock().unwrap() == 1).await;
        assert_eq!(*h.link.pauses.lock().unwrap(), 1);
        assert_eq!(
            h.link.starts.lock().unwrap().len(),
            1,
            "reconnect must not recreate the session"
        );
        // Server logout retains the account; reconnect is now vetoed.
        h.link.inject(DomainEvent::LoggedOut {
            account_id: String::new(),
            reason: "LoggedOut".into(),
            message: "unlinked".into(),
        });
        h.wait_events(3).await;
        let seen = h.sink.events().len();
        h.tx.try_send(Command::ReconnectSession).unwrap();
        until(|| h.sink.events().len() > seen).await;
        let events = h.sink.events();
        assert!(
            matches!(
                events.last(),
                Some(DomainEvent::Error {
                    code: ErrorCode::Link,
                    ..
                })
            ),
            "vetoed reconnect surfaces an error: {events:?}"
        );
        assert_eq!(*h.link.pauses.lock().unwrap(), 1, "veto must not pause");
        h.shutdown().await;
    }

    /// W3/T19: typing-out emits one composing, then an automatic paused
    /// after 2.5 s without renewal (paused clock; renewal cancels).
    #[tokio::test(start_paused = true)]
    async fn typing_out_pauses_after_timeout_without_renewal() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        let recording = Arc::new(RecordingSendLink::default());
        *h.link.send_link.lock().unwrap() = Some(recording.clone());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        h.tx.try_send(Command::SetTyping {
            chat: "peer@s.whatsapp.net".into(),
            typing: true,
        })
        .unwrap();
        until(|| recording.typings.lock().unwrap().len() == 1).await;
        assert_eq!(
            *recording.typings.lock().unwrap(),
            vec![("peer@s.whatsapp.net".to_string(), true)]
        );
        // Renew before the deadline: no paused yet at 2 s.
        tokio::time::advance(Duration::from_millis(2000)).await;
        h.tx.try_send(Command::SetTyping {
            chat: "peer@s.whatsapp.net".into(),
            typing: true,
        })
        .unwrap();
        until(|| recording.typings.lock().unwrap().len() == 2).await;
        tokio::time::advance(Duration::from_millis(2000)).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            recording.typings.lock().unwrap().len(),
            2,
            "renewal must postpone the automatic paused"
        );
        // 2.5 s after the last composing: exactly one paused.
        tokio::time::advance(Duration::from_millis(600)).await;
        until(|| recording.typings.lock().unwrap().len() == 3).await;
        assert_eq!(
            recording.typings.lock().unwrap()[2],
            ("peer@s.whatsapp.net".to_string(), false)
        );
        h.shutdown().await;
    }

    /// W3/T19 (D9): played emits exactly one receipt for an eligible
    /// voice note, replays do not duplicate, view-once never emits, and
    /// an offline play stays pending until a later play sends it.
    #[tokio::test]
    async fn played_emitter_once_view_once_excluded_offline_pending() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        let chat = "peer@s.whatsapp.net";
        let mut ptt = received(chat, "V1");
        ptt.kind = "ptt".into();
        let mut vo = received(chat, "V2");
        vo.kind = "ptt".into();
        vo.view_once = true;
        h.link.inject(DomainEvent::MessageReceived {
            messages: vec![ptt, vo],
        });
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::MessagesInserted { rows: 2, .. })
                )
            })
        })
        .await;
        // First play: one receipt over the link + durable played row.
        h.tx.try_send(Command::MarkAsPlayed {
            chat: chat.into(),
            msg_id: "V1".into(),
        })
        .unwrap();
        until(|| h.link.played.lock().unwrap().len() == 1).await;
        // Re-play: no duplicate emission.
        h.tx.try_send(Command::MarkAsPlayed {
            chat: chat.into(),
            msg_id: "V1".into(),
        })
        .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(h.link.played.lock().unwrap().len(), 1);
        // View-once audio: never emits (D9).
        h.tx.try_send(Command::MarkAsPlayed {
            chat: chat.into(),
            msg_id: "V2".into(),
        })
        .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(h.link.played.lock().unwrap().len(), 1);
        // Offline play of a fresh voice note: pending, no receipt row.
        let mut ptt3 = received(chat, "V3");
        ptt3.kind = "ptt".into();
        h.link.inject(DomainEvent::MessageReceived {
            messages: vec![ptt3],
        });
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::MessagesInserted { rows: 1, .. })
                )
            })
        })
        .await;
        *h.link.played_fail.lock().unwrap() = true;
        h.tx.try_send(Command::MarkAsPlayed {
            chat: chat.into(),
            msg_id: "V3".into(),
        })
        .unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        let key_hex = h.keys.get("a").await.unwrap().unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(h.root.path(), "a").app_db, &key_hex).unwrap();
            let pending: i64 = conn
                .query_row(
                    "SELECT count(*) FROM audio_played_pending WHERE chat = ?1 AND msg_id = 'V3'",
                    [chat],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(pending, 1, "offline play must stay pending");
            assert!(
                crate::store::messages::receipts_for(&conn, chat, "V3").is_empty(),
                "offline play has no played receipt yet"
            );
            let v1 = crate::store::messages::receipts_for(&conn, chat, "V1");
            assert_eq!(v1, vec![(chat.to_string(), "played".to_string(), v1[0].2)]);
        }
        // Back online: a real re-play sends once and clears the pending.
        *h.link.played_fail.lock().unwrap() = false;
        h.tx.try_send(Command::MarkAsPlayed {
            chat: chat.into(),
            msg_id: "V3".into(),
        })
        .unwrap();
        until(|| h.link.played.lock().unwrap().len() == 2).await;
        let conn = open_p1(&account_paths(h.root.path(), "a").app_db, &key_hex).unwrap();
        let pending: i64 = conn
            .query_row(
                "SELECT count(*) FROM audio_played_pending WHERE chat = ?1 AND msg_id = 'V3'",
                [chat],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pending, 0, "sent play clears its pending observation");
        h.shutdown().await;
    }

    #[tokio::test]
    async fn history_synced_arm_emits_progress_and_forwards() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        h.link.inject(DomainEvent::HistorySynced {
            sync_type: 0,
            progress: Some(42),
        });
        let events = h.wait_events(3).await;
        assert!(
            events.contains(&DomainEvent::SyncProgress {
                done: 42,
                total: 100
            }),
            "{events:?}"
        );
        assert!(
            events.contains(&DomainEvent::HistorySynced {
                sync_type: 0,
                progress: Some(42)
            }),
            "{events:?}"
        );
        h.shutdown().await;
    }

    fn received(chat: &str, id: &str) -> ReceivedMessage {
        ReceivedMessage {
            chat: chat.into(),
            msg_id: id.into(),
            sender: chat.into(),
            from_me: false,
            ts: 1_700_000_001,
            kind: "text".into(),
            body: format!("body-{id}"),
            media_id: None,
            quoted_id: None,
            push_name: "Ann".into(),
            view_once: false,
            is_mention: false,
            content_blob: None,
            op: crate::backend::messages::ReceivedOp::Insert,
        }
    }

    /// The production defect: the durability hook already committed the rows,
    /// so `upsert_message` returns `false` for all of them — the delta must
    /// still fire, counted from the batch.
    #[tokio::test]
    async fn intake_messages_emits_delta_when_hook_preinserted_rows() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        // Simulate the hook path: rows already durable before the event.
        {
            let paths = account_paths(h.root.path(), &registry(h.root.path()).accounts[0].id);
            let key = h
                .keys
                .get("a")
                .await
                .unwrap()
                .expect("key created at startup")
                .to_hex();
            let conn = open_p1(&paths.app_db, &key).unwrap();
            for m in [
                received("c@s.whatsapp.net", "M1"),
                received("c@s.whatsapp.net", "M2"),
            ] {
                assert!(crate::store::messages::upsert_message(
                    &conn,
                    &crate::backend::messages::history::received_to_row(&m)
                ));
            }
        }
        h.link.inject(DomainEvent::MessageReceived {
            messages: vec![
                received("c@s.whatsapp.net", "M1"),
                received("c@s.whatsapp.net", "M2"),
            ],
        });
        // DatabaseReady + Connecting precede the intake delta.
        let events = h.wait_events(3).await;
        assert!(
            events.contains(&DomainEvent::Delta(ModelDelta::MessagesInserted {
                chat: "c@s.whatsapp.net".into(),
                rows: 2,
            })),
            "{events:?}"
        );
        // Intake backstop converged: still exactly the two rows, unread counted once.
        let paths = account_paths(h.root.path(), &registry(h.root.path()).accounts[0].id);
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("key created at startup")
            .to_hex();
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let (n, unread): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT count(*) FROM messages), (SELECT unread FROM chats WHERE jid = 'c@s.whatsapp.net')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((n, unread), (2, 2));
        h.shutdown().await;
    }

    #[tokio::test]
    async fn fetch_older_history_reaches_link() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        h.tx.try_send(Command::FetchOlderHistory {
            chat: "c@s.whatsapp.net".into(),
            oldest_msg_id: "M9".into(),
            from_me: false,
            ts_ms: 1_700_000_000_000,
            count: 20,
        })
        .unwrap();
        until(|| !h.link.fetches.lock().unwrap().is_empty()).await;
        assert_eq!(
            *h.link.fetches.lock().unwrap(),
            [(
                "c@s.whatsapp.net".to_string(),
                "M9".to_string(),
                false,
                1_700_000_000_000,
                20
            )]
        );
        h.shutdown().await;
    }

    /// F1a: `Command::SendText` inserts the pending row, drives the link, and
    /// reports the correlated `SendResult` plus list/timeline refreshes.
    #[tokio::test]
    async fn send_text_command_inserts_row_and_calls_link() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let link = Arc::new(RecordingSendLink::default());
        *h.link.send_link.lock().unwrap() = Some(link.clone());
        let req_id = crate::backend::messages::next_req_id();
        h.tx.try_send(Command::SendText {
            req_id,
            chat: "c@s.whatsapp.net".into(),
            body: "hello".into(),
            quoted_id: None,

            mentioned_jids: Vec::new(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::SendResult { req_id: r, error: None })
                    if *r == req_id
                )
            })
        })
        .await;
        assert_eq!(
            *link.texts.lock().unwrap(),
            [("c@s.whatsapp.net".to_string(), "hello".to_string(), None)]
        );
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("key created at startup")
            .to_hex();
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let status: String = conn
            .query_row(
                "SELECT status FROM messages WHERE chat = 'c@s.whatsapp.net' AND id = 'SERVER1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, crate::backend::send::STATUS_SENT);
        let events = h.sink.events();
        assert!(
            events.contains(&DomainEvent::Delta(ModelDelta::MessagesInserted {
                chat: "c@s.whatsapp.net".into(),
                rows: 1,
            }))
        );
        assert!(
            events.contains(&DomainEvent::Delta(ModelDelta::ChatUpserted {
                jid: "c@s.whatsapp.net".into(),
            }))
        );
        h.shutdown().await;
    }

    /// Task 33 review r0 (Minor): the production actor tick sends an
    /// overdue scheduled row with no command involved — the
    /// closed-at-due-time, send-on-next-launch path through `run_actor`.
    #[tokio::test]
    async fn scheduled_overdue_sends_via_actor_tick() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let link = Arc::new(RecordingSendLink::default());
        *h.link.send_link.lock().unwrap() = Some(link.clone());
        // Overdue row exactly as a previous session left it.
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("key created at startup")
            .to_hex();
        {
            let conn = open_p1(&paths.app_db, &key).unwrap();
            assert!(crate::store::scheduled::insert_scheduled(
                &conn,
                &crate::store::scheduled::ScheduledRow {
                    id: "scheduled-old".into(),
                    chat: "c@s.whatsapp.net".into(),
                    body: "while away".into(),
                    quoted_id: None,
                    due_ts_ms: crate::backend::scheduled::now_ms() - 5000,
                    done: false,
                },
            ));
        }
        until(|| !link.texts.lock().unwrap().is_empty()).await;
        assert_eq!(
            *link.texts.lock().unwrap(),
            [(
                "c@s.whatsapp.net".to_string(),
                "while away".to_string(),
                None
            )]
        );
        h.shutdown().await;
    }

    /// F1a: with no live link the send still lands as a `failed` row with an
    /// explicit `Link` result — never silent.
    #[tokio::test]
    async fn send_text_without_link_marks_failed() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        // No `send_link` installed: the driver reports no live link.
        let req_id = crate::backend::messages::next_req_id();
        h.tx.try_send(Command::SendText {
            req_id,
            chat: "c@s.whatsapp.net".into(),
            body: "hello".into(),
            quoted_id: None,

            mentioned_jids: Vec::new(),
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::SendResult {
                        req_id: r,
                        error: Some(ErrorCode::Link),
                    }) if *r == req_id
                )
            })
        })
        .await;
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("key created at startup")
            .to_hex();
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let local_id = format!("pending-{req_id}");
        let status: String = conn
            .query_row(
                "SELECT status FROM messages WHERE chat = 'c@s.whatsapp.net' AND id = ?1",
                [local_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, crate::backend::send::STATUS_FAILED);
        h.shutdown().await;
    }

    /// F1a: `Command::MarkRead` receipts the inbound rows over the link,
    /// zeroes the counters, and refreshes both the timeline and the list.
    #[tokio::test]
    async fn mark_read_command_clears_unread_and_receipts_inbound() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("key created at startup")
            .to_hex();
        {
            let conn = open_p1(&paths.app_db, &key).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, unread) VALUES ('c@s.whatsapp.net','dm','Cee',3)",
                [],
            )
            .unwrap();
            for (id, ts) in [("m1", 1_700_000_001), ("m2", 1_700_000_002)] {
                conn.execute(
                    "INSERT INTO messages(chat, id, sender, ts, server_ts, kind, body, status)
                     VALUES ('c@s.whatsapp.net', ?1, 'c@s.whatsapp.net', ?2, ?2, 'text', 'hi', 'delivered')",
                    rusqlite::params![id, ts],
                )
                .unwrap();
            }
        }
        let link = Arc::new(RecordingSendLink::default());
        *h.link.send_link.lock().unwrap() = Some(link.clone());
        h.tx.try_send(Command::MarkRead {
            chat: "c@s.whatsapp.net".into(),
            up_to_ts: 1_700_000_002,
        })
        .unwrap();
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::ChatUpserted { jid })
                    if jid == "c@s.whatsapp.net"
                )
            })
        })
        .await;
        assert_eq!(
            *link.receipts.lock().unwrap(),
            [(
                "c@s.whatsapp.net".to_string(),
                vec![
                    ("c@s.whatsapp.net".to_string(), "m1".to_string()),
                    ("c@s.whatsapp.net".to_string(), "m2".to_string()),
                ]
            )]
        );
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let unread: i64 = conn
            .query_row(
                "SELECT unread FROM chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 0);
        assert!(
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::ReceiptChanged {
                    chat: "c@s.whatsapp.net".into(),
                }))
        );
        h.shutdown().await;
    }

    /// F1a: a `read-self` receipt (our own phone read the chat) recomputes
    /// `chats.unread` from the rows newer than the read point and refreshes
    /// the list; other receipt kinds only persist. The wire string is pinned
    /// to `ReceiptType::ReadSelf` of the pinned whatsapp-rust.
    #[tokio::test]
    async fn read_self_receipt_clears_unread() {
        use crate::store::open_p1;
        assert_eq!(
            whatsapp_rust::types::presence::ReceiptType::ReadSelf.as_wire_str(),
            "read-self"
        );
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("key created at startup")
            .to_hex();
        {
            let conn = open_p1(&paths.app_db, &key).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, unread) VALUES ('c@s.whatsapp.net','dm','Cee',5)",
                [],
            )
            .unwrap();
            for (id, ts) in [("m1", 10), ("m2", 20), ("m3", 30)] {
                conn.execute(
                    "INSERT INTO messages(chat, id, sender, ts, server_ts, kind, body, status)
                     VALUES ('c@s.whatsapp.net', ?1, 'c@s.whatsapp.net', ?2, ?2, 'text', 'hi', 'delivered')",
                    rusqlite::params![id, ts],
                )
                .unwrap();
            }
        }
        let mark = |kind: &str, ts: i64| ReceiptMark {
            chat: "c@s.whatsapp.net".into(),
            msg_id: "m3".into(),
            participant: "c@s.whatsapp.net".into(),
            kind: kind.into(),
            ts,
        };
        h.link.inject(DomainEvent::ReceiptChanged {
            receipts: vec![mark("read-self", 25)],
        });
        until(|| {
            h.sink.events().iter().any(|e| {
                matches!(
                    e,
                    DomainEvent::Delta(ModelDelta::ChatUpserted { jid })
                    if jid == "c@s.whatsapp.net"
                )
            })
        })
        .await;
        // Only the row newer than the read point (ts 30 > 25) stays unread.
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let unread: i64 = conn
            .query_row(
                "SELECT unread FROM chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 1);
        // A peer delivery receipt persists without recomputing the counter.
        h.link.inject(DomainEvent::ReceiptChanged {
            receipts: vec![mark("delivery", 100)],
        });
        until(|| {
            h.sink
                .events()
                .iter()
                .filter(|e| {
                    matches!(
                        e,
                        DomainEvent::Delta(ModelDelta::ReceiptChanged { chat })
                        if chat == "c@s.whatsapp.net"
                    )
                })
                .count()
                >= 2
        })
        .await;
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let unread: i64 = conn
            .query_row(
                "SELECT unread FROM chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 1);
        assert_eq!(
            h.sink
                .events()
                .iter()
                .filter(|e| {
                    matches!(
                        e,
                        DomainEvent::Delta(ModelDelta::ChatUpserted { jid })
                        if jid == "c@s.whatsapp.net"
                    )
                })
                .count(),
            1
        );
        h.shutdown().await;
    }

    /// Task 13: every chat-action `Command` reaches the link as the matching
    /// `ChatAction` and moves the store; deletes forward as `ChatDeleted`
    /// (not an upsert for a missing row).
    #[tokio::test]
    async fn chat_action_commands_drive_link_and_store() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("key created at startup")
            .to_hex();
        {
            let conn = open_p1(&paths.app_db, &key).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name, unread) VALUES ('c@s.whatsapp.net','dm','Cee',3)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages(chat, id, sender, ts, server_ts, kind, body, status)
                 VALUES ('c@s.whatsapp.net','m1','c@s.whatsapp.net',1,1,'text','hi','delivered')",
                [],
            )
            .unwrap();
        }
        for cmd in [
            Command::ArchiveChat {
                chat: "c@s.whatsapp.net".into(),
                archived: true,
            },
            Command::PinChat {
                chat: "c@s.whatsapp.net".into(),
                pinned: true,
            },
            Command::MuteChat {
                chat: "c@s.whatsapp.net".into(),
                until_secs: Some(1_800_000_000),
            },
            Command::LockChat {
                chat: "c@s.whatsapp.net".into(),
                locked: true,
            },
            Command::MarkChatRead {
                chat: "c@s.whatsapp.net".into(),
                read: true,
            },
            Command::UnmuteChat {
                chat: "c@s.whatsapp.net".into(),
            },
            Command::MarkChatRead {
                chat: "c@s.whatsapp.net".into(),
                read: false,
            },
            Command::MuteChat {
                chat: "c@s.whatsapp.net".into(),
                until_secs: None,
            },
            Command::ClearChat {
                chat: "c@s.whatsapp.net".into(),
            },
            Command::DeleteChat {
                chat: "c@s.whatsapp.net".into(),
            },
        ] {
            h.tx.try_send(cmd).unwrap();
        }
        until(|| h.link.chat_actions.lock().unwrap().len() >= 10).await;
        assert_eq!(
            *h.link.chat_actions.lock().unwrap(),
            [
                ("c@s.whatsapp.net".to_string(), ChatAction::Archive(true)),
                ("c@s.whatsapp.net".to_string(), ChatAction::Pin(true)),
                (
                    "c@s.whatsapp.net".to_string(),
                    ChatAction::Mute {
                        until_secs: Some(1_800_000_000)
                    }
                ),
                ("c@s.whatsapp.net".to_string(), ChatAction::Lock(true)),
                ("c@s.whatsapp.net".to_string(), ChatAction::MarkRead(true)),
                ("c@s.whatsapp.net".to_string(), ChatAction::Unmute),
                ("c@s.whatsapp.net".to_string(), ChatAction::MarkRead(false)),
                (
                    "c@s.whatsapp.net".to_string(),
                    ChatAction::Mute { until_secs: None }
                ),
                ("c@s.whatsapp.net".to_string(), ChatAction::Clear),
                ("c@s.whatsapp.net".to_string(), ChatAction::Delete),
            ]
        );
        until(|| {
            h.sink
                .events()
                .iter()
                .any(|e| matches!(e, DomainEvent::ChatDeleted { .. }))
        })
        .await;
        let root = h.shutdown().await;
        let paths = account_paths(root.path(), "a");
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 0, "delete is the last action: the row is gone");
    }

    /// Task 13: incoming app-state events apply to the store and refresh the
    /// list (`ChatUpserted`; `ChatDeleted` for deletes).
    #[tokio::test]
    async fn incoming_chat_action_events_refresh_the_list() {
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(1).await;
        until(|| !h.link.starts.lock().unwrap().is_empty()).await;
        let paths = account_paths(h.root.path(), "a");
        let key = h
            .keys
            .get("a")
            .await
            .unwrap()
            .expect("key created at startup")
            .to_hex();
        {
            let conn = open_p1(&paths.app_db, &key).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind, name) VALUES ('c@s.whatsapp.net','dm','Cee')",
                [],
            )
            .unwrap();
        }
        h.link.inject(DomainEvent::ArchiveChanged {
            jid: "c@s.whatsapp.net".into(),
            archived: true,
        });
        h.link.inject(DomainEvent::PinChanged {
            jid: "c@s.whatsapp.net".into(),
            pinned: true,
            ts: 100,
        });
        h.link.inject(DomainEvent::MuteChanged {
            jid: "c@s.whatsapp.net".into(),
            muted: true,
            until_secs: 200,
        });
        h.link.inject(DomainEvent::LockChanged {
            jid: "c@s.whatsapp.net".into(),
            locked: true,
        });
        h.link.inject(DomainEvent::ChatReadChanged {
            jid: "c@s.whatsapp.net".into(),
            read: false,
        });
        until(|| {
            h.sink
                .events()
                .iter()
                .filter(|e| matches!(e, DomainEvent::Delta(ModelDelta::ChatUpserted { .. })))
                .count()
                >= 5
        })
        .await;
        h.link.inject(DomainEvent::ChatCleared {
            jid: "c@s.whatsapp.net".into(),
        });
        h.link.inject(DomainEvent::ChatDeleted {
            jid: "c@s.whatsapp.net".into(),
        });
        until(|| {
            h.sink
                .events()
                .iter()
                .any(|e| matches!(e, DomainEvent::ChatDeleted { .. }))
        })
        .await;
        let root = h.shutdown().await;
        let paths = account_paths(root.path(), "a");
        let conn = open_p1(&paths.app_db, &key).unwrap();
        let chats: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 0, "delete is the last event: the row is gone");
    }

    /// Task 22 (wave-4 core): a wave-4 command dispatches to its backend
    /// stub, which answers `Unsupported` on the correlated delta — never a
    /// panic, never silence.
    #[tokio::test]
    async fn w4_core_commands_dispatch_to_stubs() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        h.tx.try_send(Command::PostStatusText {
            req_id: 42,
            body: "hello".into(),
            background_argb: 0,
            font: 0,
            privacy: "contacts".into(),
        })
        .unwrap();
        until(|| {
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::StatusPosted {
                    req_id: 42,
                    status_id: None,
                    error: Some(ErrorCode::Unsupported),
                }))
        })
        .await;
        h.shutdown().await;
    }

    /// Recording [`StatusLink`](crate::backend::status::StatusLink) behind
    /// the fake driver: the Task-23 live-path test observes exactly what
    /// the actor drove over the link.
    #[derive(Default)]
    struct RecordingStatusLink {
        texts: Mutex<Vec<(String, Vec<String>)>>,
        revokes: Mutex<Vec<(String, Vec<String>)>>,
    }

    #[async_trait]
    impl crate::backend::status::StatusLink for RecordingStatusLink {
        async fn post_text(
            &self,
            body: &str,
            _bg: u32,
            _font: i32,
            _privacy: &str,
            recipients: Vec<String>,
        ) -> Result<String, String> {
            self.texts
                .lock()
                .unwrap()
                .push((body.to_string(), recipients));
            Ok("ACTOR-ID".to_string())
        }
        async fn post_image(
            &self,
            _data: Vec<u8>,
            _thumb: Vec<u8>,
            _caption: &str,
            _privacy: &str,
            _recipients: Vec<String>,
        ) -> Result<String, String> {
            Ok("ACTOR-IMG".to_string())
        }
        async fn post_video(
            &self,
            _data: Vec<u8>,
            _thumb: Vec<u8>,
            _duration: u32,
            _caption: &str,
            _privacy: &str,
            _recipients: Vec<String>,
        ) -> Result<String, String> {
            Ok("ACTOR-VID".to_string())
        }
        async fn revoke(
            &self,
            status_id: &str,
            _privacy: &str,
            recipients: Vec<String>,
        ) -> Result<(), String> {
            self.revokes
                .lock()
                .unwrap()
                .push((status_id.to_string(), recipients));
            Ok(())
        }
        async fn set_mute(&self, _jid: &str, _muted: bool) -> Result<(), String> {
            Ok(())
        }
    }

    /// Task 23 fix round: with a live status link, `PostStatusText` flows
    /// Command → actor async dispatch → link → store (+ `StatusPosted`),
    /// and incoming `status@broadcast` traffic folds through actor intake
    /// (+ `StatusChanged`, store row, revoke) without touching the chat
    /// timeline.
    #[tokio::test]
    async fn status_post_and_incoming_flow_through_actor() {
        use crate::backend::keystore::get_or_create_key;
        use crate::backend::messages::ReceivedOp;
        use crate::store::open_p1;
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        create_account_dir(root.path(), "a").unwrap();
        save_registry(
            root.path(),
            &Registry {
                version: 1,
                active: Some("a".into()),
                accounts: vec![AccountEntry {
                    id: "a".into(),
                    pn: Some("5511000000000".into()),
                    paired: true,
                    created_unix: 1,
                    logout_message: None,
                }],
            },
        )
        .unwrap();
        let keys = MemoryStore::default();
        let key_hex = get_or_create_key(&keys, "a").await.unwrap().to_hex();
        {
            let conn = open_p1(&account_paths(root.path(), "a").app_db, &key_hex).unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind) VALUES ('peer@s.whatsapp.net', 'dm')",
                [],
            )
            .unwrap();
        }
        let h = spawn_with(root, keys);
        let recording = Arc::new(RecordingStatusLink::default());
        *h.link.status_link.lock().unwrap() = Some(recording.clone());
        h.wait_events(2).await;
        h.tx.try_send(Command::PostStatusText {
            req_id: 5,
            body: "hello".into(),
            background_argb: 0,
            font: 0,
            privacy: "contacts".into(),
        })
        .unwrap();
        until(|| {
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::StatusPosted {
                    req_id: 5,
                    status_id: Some("ACTOR-ID".into()),
                    error: None,
                }))
        })
        .await;
        assert_eq!(
            *recording.texts.lock().unwrap(),
            vec![("hello".to_string(), vec!["peer@s.whatsapp.net".to_string()])]
        );
        let status_row = |id: &str| -> Option<crate::store::status::StatusRow> {
            let conn = open_p1(&account_paths(h.root.path(), "a").app_db, &key_hex).ok()?;
            crate::store::status::get_status(&conn, id)
        };
        let posted = status_row("ACTOR-ID").expect("posted row persisted");
        assert_eq!(posted.sender_jid, "5511000000000@s.whatsapp.net");
        assert_eq!(posted.recipients, vec!["peer@s.whatsapp.net".to_string()]);
        // Incoming status traffic folds into the status store only.
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let incoming = ReceivedMessage {
            chat: "status@broadcast".into(),
            msg_id: "IN1".into(),
            sender: "peer@s.whatsapp.net".into(),
            from_me: false,
            ts: now_secs - 60,
            kind: "text".into(),
            body: "story".into(),
            media_id: None,
            quoted_id: None,
            push_name: "Peer".into(),
            view_once: false,
            is_mention: false,
            content_blob: None,
            op: ReceivedOp::Insert,
        };
        h.link.inject(DomainEvent::MessageReceived {
            messages: vec![incoming.clone()],
        });
        until(|| {
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::StatusChanged {
                    sender: "peer@s.whatsapp.net".into(),
                }))
        })
        .await;
        until(|| status_row("IN1").is_some_and(|r| r.body == "story")).await;
        {
            let conn = open_p1(&account_paths(h.root.path(), "a").app_db, &key_hex).unwrap();
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM messages WHERE chat = 'status@broadcast'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0, "status traffic must not enter the timeline");
        }
        let mut revoke = incoming;
        revoke.op = ReceivedOp::Revoke {
            target_id: "IN1".into(),
        };
        h.link.inject(DomainEvent::MessageReceived {
            messages: vec![revoke],
        });
        until(|| status_row("IN1").is_some_and(|r| r.revoked)).await;
        h.shutdown().await;
    }

    /// Task 27 fix-round: contacts arms emit their deltas. The fake
    /// link uses the trait defaults (contact calls error), so a search
    /// surfaces an explicit `Error{Link}` AND still completes with
    /// `ContactSearchDone`; a security-code request surfaces the error
    /// and no `SecurityCode` delta.
    #[tokio::test]
    async fn w4c2_contacts_arms_emit_deltas() {
        let _registry = crate::store::active_db::lock_registry_for_test().await;
        let root = tempfile::tempdir().unwrap();
        seed(root.path(), &[("a", true)], "a");
        let h = spawn_with(root, MemoryStore::default());
        h.wait_events(2).await;
        h.tx.try_send(Command::SearchContacts {
            req_id: 7,
            query: "5511987654321".into(),
        })
        .unwrap();
        until(|| {
            h.sink
                .events()
                .contains(&DomainEvent::Delta(ModelDelta::ContactSearchDone {
                    req_id: 7,
                }))
        })
        .await;
        assert!(h.sink.events().iter().any(|e| matches!(
            e,
            DomainEvent::Error {
                code: ErrorCode::Link,
                ..
            }
        )));
        h.tx.try_send(Command::SecurityCode {
            jid: "5511987654321@s.whatsapp.net".into(),
        })
        .unwrap();
        until(|| {
            h.sink
                .events()
                .iter()
                .filter(|e| {
                    matches!(
                        e,
                        DomainEvent::Error {
                            code: ErrorCode::Link,
                            ..
                        }
                    )
                })
                .count()
                >= 2
        })
        .await;
        assert!(
            !h.sink
                .events()
                .iter()
                .any(|e| matches!(e, DomainEvent::Delta(ModelDelta::SecurityCode { .. }))),
            "failed security-code lookup must not emit a code delta"
        );
        h.shutdown().await;
    }
}
