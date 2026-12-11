// SPDX-License-Identifier: GPL-3.0-or-later
//! Real link driver on the whatsapp-rust `Bot`.

use std::sync::Arc;

use async_trait::async_trait;
use diesel::RunQueryDsl;
use tokio::sync::{Mutex, mpsc};
use whatsapp_rust::PresencePolicy;
use whatsapp_rust::bot::{Bot, BotHandle};
use whatsapp_rust::pair_code::PairCodeOptions;
use whatsapp_rust::store::{SqliteDatabase, SqliteDatabaseConfig};
use whatsapp_rust::types::events::Event;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::waproto::whatsapp::device_props::{AppVersion, PlatformType};

use super::accounts::AccountPaths;
use super::actor::LinkDriver;
use super::keystore::DbKey;
use super::messages::history::{IntakeHooks, SharedDb};
use super::messages::translate;
use super::messages::{DomainEvent, ModelDelta, PairMode};
use crate::store::open_p1;
use whatsapp_rust::client::Client;
use whatsapp_rust::http::{HttpClient, HttpRequest, UreqHttpClient};
use whatsapp_rust::types::events::{EventInterest, Subscription};
use whatsapp_rust::{CallbackEventHandler, EventDelivery};
use whatsapp_rust::{
    ProfilePictureLookup, ProfilePictureRequest, ProfilePictureTarget, ProfilePictureType, Server,
    WAPatchName,
};

/// Notes §H, ruling 2: `whatsapp.db` is encrypted through `SqliteDatabaseConfig::with_connection_init`,
/// so the URL is the plain path and never carries the key.
pub fn whatsapp_db_url(paths: &AccountPaths, _key: &DbKey) -> String {
    paths.whatsapp_db.to_string_lossy().into_owned()
}

fn db_config(key: &DbKey) -> SqliteDatabaseConfig {
    let hex = key.to_hex();
    SqliteDatabaseConfig::default().with_connection_init(move |conn| {
        diesel::sql_query("PRAGMA cipher_log_level = NONE;")
            .execute(conn)
            .ok();
        diesel::sql_query(format!("PRAGMA key = \"x'{hex}'\";")).execute(conn)?;
        diesel::sql_query("SELECT count(*) FROM sqlite_master;").execute(conn)?;
        Ok(())
    })
}

/// OS label shown in the phone's "Linked devices" list.
fn device_os_name(hostname: &str) -> String {
    let hostname = hostname.trim();
    if hostname.is_empty() {
        "WhatsApp-Plasma".to_string()
    } else {
        format!("WhatsApp-Plasma ({hostname})")
    }
}

/// Parses `CARGO_PKG_VERSION`-style `major.minor.patch` into device-props `AppVersion`.
fn app_version_from_str(version: &str) -> AppVersion {
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let mut app_version = AppVersion::default();
    app_version.primary = Some(parts.next().unwrap_or(0));
    app_version.secondary = Some(parts.next().unwrap_or(0));
    app_version.tertiary = Some(parts.next().unwrap_or(0));
    app_version
}

fn current_app_version() -> AppVersion {
    app_version_from_str(env!("CARGO_PKG_VERSION"))
}

fn read_hostname() -> String {
    let mut buf = [0 as libc::c_char; 256];
    // SAFETY: `buf` is a valid writable 256-byte buffer.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr(), buf.len()) };
    if rc != 0 {
        return String::new();
    }
    // SAFETY: `gethostname` NUL-terminates `buf` on success when its length is non-zero.
    let hostname = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    hostname.to_string_lossy().trim().to_string()
}

/// Maps a crate event to a domain event; `None` for events P1 ignores.
/// Delegates to `translate::event_to_domain`, which preserves the P0
/// pairing/connection arms and adds chat traffic (Task 4).
fn map_event(event: &Event) -> Option<DomainEvent> {
    translate::event_to_domain(event)
}

/// Live event subscription: kept so the `dropped_full` monitor stays
/// observable (the builder-owned adapter exposes no stats handle).
struct ActiveEvents {
    _subscription: Subscription,
    handler: Arc<CallbackEventHandler>,
}

#[derive(Default)]
pub struct WaLink {
    handle: Mutex<Option<BotHandle>>,
    events: std::sync::Mutex<Option<ActiveEvents>>,
    /// T40: the one shared voip facade per link (offers in the event
    /// consumer and call commands in the actor must meet in one registry).
    voip_facade_slot: Arc<std::sync::Mutex<Option<Arc<super::calls::VoipFacade>>>>,
}

impl WaLink {
    pub fn new() -> Self {
        Self::default()
    }

    /// Live voip path (W6/T31), mirroring `send_link` in the `LinkDriver`
    /// impl below: the connected `Client` behind a
    /// [`ClientVoipLink`](super::calls::ClientVoipLink) over the pinned
    /// crate's `voip` feature (spike S1). `None` while no handle runs, so
    /// callers fail explicitly instead of pretending a call exists.
    pub async fn voip_link(&self) -> Option<Arc<dyn super::calls::VoipLink>> {
        let client = self.handle.lock().await.as_ref().map(|h| h.client())?;
        Some(Arc::new(super::calls::ClientVoipLink::new(client)))
    }

    /// T40: cached shared facade (created once per link lifetime).
    pub async fn voip_facade(&self) -> Option<Arc<super::calls::VoipFacade>> {
        {
            let slot = self
                .voip_facade_slot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(f) = slot.as_ref() {
                return Some(f.clone());
            }
        }
        let client = self.handle.lock().await.as_ref().map(|h| h.client())?;
        let facade = Arc::new(super::calls::VoipFacade::new(Arc::new(
            super::calls::ClientVoipLink::new(client),
        )));
        let mut slot = self
            .voip_facade_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Some(slot.get_or_insert(facade).clone())
    }
}

/// T40: get-or-create the shared facade inside the event consumer
/// (which owns a `Client`, not the `BotHandle`).
fn ensure_voip_facade(
    slot: &Arc<std::sync::Mutex<Option<Arc<super::calls::VoipFacade>>>>,
    client: &Arc<Client>,
) -> Arc<super::calls::VoipFacade> {
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .get_or_insert_with(|| {
            Arc::new(super::calls::VoipFacade::new(Arc::new(
                super::calls::ClientVoipLink::new(client.clone()),
            )))
        })
        .clone()
}

/// T40: snapshot delta for one registry entry (mirrors the actor's).
/// T57 correction: carries the parked waiting offer when the caller
/// knows it (empty otherwise).
fn call_snapshot_delta(
    info: &super::calls::CallInfo,
    waiting: Option<&super::calls::CallInfo>,
) -> ModelDelta {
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
        waiting_call_id: waiting.map(|w| w.call_id.clone()).unwrap_or_default(),
        waiting_peer: waiting.map(|w| w.peer.clone()).unwrap_or_default(),
        ended: false,
    }
}

/// The `app.db` handle session start drives every durability hook
/// through (M-I2, F5a): the actor's own connection when one is provided
/// (hooks and actor share ONE backend connection), otherwise a fresh
/// schema-v1 open for direct `start` callers.
fn resolve_shared_db(
    paths: &AccountPaths,
    key: &DbKey,
    provided: Option<SharedDb>,
) -> Result<SharedDb, String> {
    match provided {
        Some(db) => Ok(db),
        None => {
            let app_db = open_p1(&paths.app_db, &key.to_hex())
                .map_err(|e| format!("opening app.db: {e}"))?;
            Ok(Arc::new(std::sync::Mutex::new(app_db)))
        }
    }
}

/// Unique temp path for one streaming transfer (T23).
fn temp_media_path(prefix: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
}

/// Counting download writer (T23, spike S3): forwards each write to the
/// file, reports plaintext bytes written, and fails the write when the
/// transfer is cancelled or the progress sink refuses.
struct CountingWriter {
    file: std::fs::File,
    received: u64,
    total: u64,
    progress: super::media::ProgressFn,
    cancel: super::media::TransferCancel,
}

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = self.file.write(buf)?;
        self.received += n as u64;
        if !self.progress.clone()(self.received, self.total) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl std::io::Seek for CountingWriter {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.file.seek(pos)
    }
}

impl whatsapp_rust::download::DownloadWriter for CountingWriter {
    fn truncate(&mut self, len: u64) -> std::io::Result<()> {
        self.file.set_len(len)
    }
}

/// Upload source over the encrypted temp file (T23): each attempt's
/// reader counts bytes read past its resume offset.
struct CountingUploadSource {
    path: std::path::PathBuf,
    progress: super::media::ProgressFn,
    cancel: super::media::TransferCancel,
}

struct CountingReader {
    file: std::fs::File,
    base: u64,
    read: u64,
    total: u64,
    progress: super::media::ProgressFn,
    cancel: super::media::TransferCancel,
}

impl std::io::Read for CountingReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = self.file.read(buf)?;
        self.read += n as u64;
        if !self.progress.clone()(self.base + self.read, self.total) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        Ok(n)
    }
}

impl whatsapp_rust::wacore::upload::UploadSource for CountingUploadSource {
    fn len(&self) -> u64 {
        std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0)
    }
    fn reader_from(&self, offset: u64) -> std::io::Result<Box<dyn std::io::Read + Send>> {
        use std::io::{Seek, SeekFrom};
        let mut file = std::fs::File::open(&self.path)?;
        file.seek(SeekFrom::Start(offset))?;
        Ok(Box::new(CountingReader {
            file,
            base: offset,
            read: 0,
            total: self.len(),
            progress: self.progress.clone(),
            cancel: self.cancel.clone(),
        }))
    }
}

#[async_trait]
impl LinkDriver for WaLink {
    async fn start(
        &self,
        paths: &AccountPaths,
        key: &DbKey,
        mode: Option<PairMode>,
        events: mpsc::UnboundedSender<DomainEvent>,
    ) -> Result<(), String> {
        self.start_with_db(paths, key, mode, events, None).await
    }

    async fn start_with_db(
        &self,
        paths: &AccountPaths,
        key: &DbKey,
        mode: Option<PairMode>,
        events: mpsc::UnboundedSender<DomainEvent>,
        provided_db: Option<SharedDb>,
    ) -> Result<(), String> {
        self.stop().await;
        let db = SqliteDatabase::open(&whatsapp_db_url(paths, key), db_config(key))
            .await
            .map_err(|e| format!("opening whatsapp.db: {e}"))?;
        // L1b: `app.db` at schema v1, shared by every durability hook below.
        // M-I2 (F5a): reuse the actor's connection when handed one.
        let shared: SharedDb = resolve_shared_db(paths, key, provided_db)?;
        // Task 22: clone for the crate-event consumer below (the wave-4
        // `on_<event>` stubs read the same store the hooks write).
        let shared_events = shared.clone();
        let voip_slot_events = self.voip_facade_slot.clone();
        let hooks = Arc::new(IntakeHooks::new());
        hooks.set_db(shared).await;
        let mut builder = Bot::builder()
            .with_backend(db.store(1))
            .with_push_name("WhatsApp-Plasma")
            .with_device_props(
                DevicePropsOverride::new()
                    .with_os(device_os_name(&read_hostname()))
                    .with_version(current_app_version())
                    .with_platform_type(PlatformType::DESKTOP),
            )
            .with_presence_policy(PresencePolicy::Manual)
            // L1b: durability + history-sync hooks (R-SB1). One shared
            // instance serves every hook: the inbound hook commits batches
            // through `app.db` and withholds the receipt while not durable.
            .with_inbound_durability_hook_arc(hooks.clone())
            .with_group_notification_durability_hook_arc(hooks.clone())
            .with_history_sync_durability_hook_arc(hooks.clone())
            .with_history_sync_capture_hook_arc(hooks.clone())
            .with_history_sync_admission_arc(hooks);
        if let Some(PairMode::Code { phone }) = mode {
            builder = builder.with_pair_code(PairCodeOptions {
                phone_number: phone,
                ..Default::default()
            });
        }
        let bot = builder
            .build()
            .await
            .map_err(|e| format!("building the WhatsApp client: {e}"))?;
        // L1b: subscribe the consumer post-spawn instead of `Bot::on_event`
        // so the delivery adapter stays observable for the `dropped_full`
        // monitor. Same interest (ALL) and bounds (256 queued, 16 workers)
        // as the builder default.
        let handle = bot.spawn();
        let client = handle.client();
        let consumer = CallbackEventHandler::from_callback(
            &client,
            EventInterest::ALL,
            EventDelivery::BoundedConcurrent {
                capacity: 256,
                max_concurrency: 16,
            },
            move |event: Arc<Event>, client: Arc<Client>| {
                // Task 22 (wave-4 core): crate-event intake stubs. Each
                // owning backend module answers `None` until its lot
                // lands; a future `Some(delta)` rides the ordinary delta
                // path. (`ContactUpdated`/`BusinessStatusUpdate` also
                // translate in `translate` today — their stubs stay
                // inert so nothing double-applies.)
                let w4_delta: Option<ModelDelta> = match &*event {
                    Event::StatusPrivacyUpdate(ev) => {
                        crate::backend::status::on_status_privacy_update(ev, &shared_events)
                    }
                    Event::UserStatusMuteUpdate(ev) => {
                        crate::backend::status::on_user_status_mute_update(ev, &shared_events)
                    }
                    Event::NewsletterLiveUpdate(ev) => {
                        crate::backend::newsletter::on_newsletter_live_update(ev, &shared_events)
                    }
                    Event::IncomingCall(ic) => {
                        let facade = ensure_voip_facade(&voip_slot_events, &client);
                        facade
                            .on_offer_call((**ic).clone())
                            .and_then(|admission| {
                                use super::calls::Admission;
                                match admission {
                                    Admission::Refused => None,
                                    _ => facade.info(ic.action.call_id()),
                                }
                            })
                            .map(|info| {
                                let waiting = facade.waiting_info();
                                call_snapshot_delta(&info, waiting.as_ref())
                            })
                    }
                    Event::IdentityChange(ev) => {
                        crate::backend::contacts::on_identity_change(ev, &shared_events)
                    }
                    Event::ContactUpdated(ev) => {
                        crate::backend::contacts::on_contact_updated(ev, &shared_events)
                    }
                    Event::BusinessStatusUpdate(ev) => {
                        crate::backend::business::on_business_status_update(ev, &shared_events)
                    }
                    Event::LabelEditUpdate(ev) => {
                        crate::backend::labels::on_label_edit_update(ev, &shared_events)
                    }
                    Event::LabelAssociationUpdate(ev) => {
                        crate::backend::labels::on_label_association_update(ev, &shared_events)
                    }
                    Event::MessageLabelAssociationUpdate(ev) => {
                        crate::backend::labels::on_message_label_association_update(
                            ev,
                            &shared_events,
                        )
                    }
                    Event::QuickReplyUpdate(ev) => {
                        crate::backend::labels::on_quick_reply_update(ev, &shared_events)
                    }
                    Event::FavoritesUpdate(ev) => {
                        crate::backend::settings_sync::on_favorites_update(ev, &shared_events)
                    }
                    Event::UnarchiveChatsSettingUpdate(ev) => {
                        crate::backend::settings_sync::on_unarchive_chats_setting_update(
                            ev,
                            &shared_events,
                        )
                    }
                    _ => None,
                };
                if let Some(delta) = w4_delta {
                    let _ = events.send(DomainEvent::Delta(delta));
                }
                if let Some(ev) = map_event(&event) {
                    let _ = events.send(ev);
                }
                let connected = matches!(*event, Event::Connected(_));
                async move {
                    if connected {
                        // Manual policy: stay offline so the tray app does not steal notifications.
                        if let Err(e) = client.presence().set_unavailable().await {
                            log::warn!("Failed to send unavailable presence after connect: {e}");
                        }
                        // TODO(P1): send available presence when the window gains focus.
                    }
                }
            },
        );
        let subscription = client.subscribe_handler(consumer.clone());
        *self.events.lock().unwrap_or_else(|e| e.into_inner()) = Some(ActiveEvents {
            _subscription: subscription,
            handler: consumer,
        });
        *self.handle.lock().await = Some(handle);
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
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = chat.parse().map_err(|e| format!("invalid chat JID: {e}"))?;
        client
            .fetch_message_history(&jid, &oldest_msg_id, from_me, ts_ms, count)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn logout(&self) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let report = client.logout().await;
        match report.deregistration {
            whatsapp_rust::client::DeregistrationOutcome::Failed { source } => {
                Err(source.to_string())
            }
            _ => Ok(()),
        }
    }

    /// Group subject from the phone's group metadata
    /// (`Client::groups().fetch_metadata`), or `None` when the group is
    /// unknown or carries no subject. Called once per subject-less group.
    async fn group_subject(&self, jid: String) -> Option<String> {
        let client = self.handle.lock().await.as_ref().map(|h| h.client())?;
        let jid: whatsapp_rust::Jid = jid.parse().ok()?;
        client
            .groups()
            .fetch_metadata(&jid)
            .await
            .ok()
            .and_then(|meta| meta.subject)
            .and_then(|s| (!s.trim().is_empty()).then_some(s))
    }

    /// Preview-size profile picture for `jid` (Task 5): `pictures().lookup`
    /// with an explicit Contact/Group route (verified against v0.8.0
    /// `features/pictures.rs`), then a plain HTTPS GET of the returned URL
    /// through the crate's `UreqHttpClient`. Lookup rejections and download
    /// failures map to `Failed` (caller keeps its cache); only an explicit
    /// not-found/not-authorized outcome maps to `Gone` (caller clears it).
    /// Never invents bytes, never logs the URL or the JID.
    async fn fetch_avatar(
        &self,
        jid: String,
        known_id: Option<String>,
    ) -> super::actor::AvatarFetch {
        use super::actor::AvatarFetch;
        let Some(client) = self.handle.lock().await.as_ref().map(|h| h.client()) else {
            return AvatarFetch::Failed;
        };
        let Ok(parsed) = jid.parse::<whatsapp_rust::Jid>() else {
            return AvatarFetch::Failed;
        };
        // Groups resolve on the group route; everything else (contacts, self,
        // LIDs) on the contact route.
        let target = if parsed.server == Server::Group {
            ProfilePictureTarget::Group(&parsed)
        } else {
            ProfilePictureTarget::Contact(&parsed)
        };
        let request = ProfilePictureRequest::new(target, ProfilePictureType::Preview)
            .existing_id(known_id.as_deref());
        let outcome = match client.pictures().lookup(request).await {
            Err(_) => return AvatarFetch::Failed,
            Ok(outcome) => outcome,
        };
        let picture = match outcome {
            ProfilePictureLookup::Found(picture) => picture,
            ProfilePictureLookup::Unchanged => return AvatarFetch::Unchanged,
            ProfilePictureLookup::NotFound | ProfilePictureLookup::NotAuthorized => {
                return AvatarFetch::Gone;
            }
            // `#[non_exhaustive]`: future outcomes keep the cache by default.
            _ => return AvatarFetch::Failed,
        };
        if picture.url.is_empty() || picture.id.is_empty() {
            return AvatarFetch::Failed;
        }
        let Ok(response) = UreqHttpClient::new()
            .execute(HttpRequest::get(picture.url))
            .await
        else {
            return AvatarFetch::Failed;
        };
        let body = response.body;
        // Previews are small JPEGs: bound the size and check the magic so an
        // error page can never land in the avatar cache. Status and length
        // only — never the URL, which names the account's CDN object.
        if response.status_code != 200
            || body.len() > 512 * 1024
            || body.len() < 2
            || body[..2] != [0xFF, 0xD8]
        {
            log::warn!(
                "avatar download rejected: status={} len={}",
                response.status_code,
                body.len()
            );
            return AvatarFetch::Failed;
        }
        AvatarFetch::Fresh(body, picture.id)
    }

    /// One outgoing app-state chat action (Task 13) over
    /// `Client::chat_actions()` (verified against v0.8.0
    /// `src/features/chat_actions.rs`). `delete_media` is `false`: the local
    /// row and its messages go regardless, and the flag only governs
    /// server-side media; `clear` keeps starred messages and media
    /// (`ClearChatOptions::default()`), matching the local clear semantics.
    async fn chat_action(
        &self,
        chat: String,
        action: crate::backend::messages::chat_actions::ChatAction,
    ) -> Result<(), String> {
        use crate::backend::messages::chat_actions::ChatAction;
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = chat.parse().map_err(|e| format!("invalid chat JID: {e}"))?;
        let actions = client.chat_actions();
        match action {
            ChatAction::Archive(true) => actions.archive_chat(&jid, None).await,
            ChatAction::Archive(false) => actions.unarchive_chat(&jid, None).await,
            ChatAction::Pin(true) => actions.pin_chat(&jid).await,
            ChatAction::Pin(false) => actions.unpin_chat(&jid).await,
            ChatAction::Mute { until_secs: None } => actions.mute_chat(&jid).await,
            ChatAction::Mute {
                until_secs: Some(secs),
            } => actions.mute_chat_until(&jid, secs * 1000).await,
            ChatAction::Unmute => actions.unmute_chat(&jid).await,
            ChatAction::Lock(true) => actions.lock_chat(&jid).await,
            ChatAction::Lock(false) => actions.unlock_chat(&jid).await,
            ChatAction::MarkRead(read) => actions.mark_chat_as_read(&jid, read, None).await,
            ChatAction::Delete => actions.delete_chat(&jid, false, None).await,
            ChatAction::Clear => {
                actions
                    .clear_chat_with_options(&jid, whatsapp_rust::ClearChatOptions::default(), None)
                    .await
            }
        }
        .map_err(|e| e.to_string())
    }

    /// One outgoing label/quick-reply mutation (Task 31) over
    /// `Client::labels()`/`Client::quick_replies()` (verified against
    /// the PINNED v0.8.0 checkout `f326af6`, `src/features/labels.rs`:
    /// `create_label:287` is documented "Create or update a label. App
    /// state is an upsert keyed by `label_id`" — rename/recolor rides
    /// the same call; there is no guarded/write_label API at this pin).
    /// Chat-label diffs ride one `add_chat_label`/`remove_chat_label`
    /// call per id (the pinned facade has no batch apply).
    async fn label_op(&self, op: crate::backend::labels::LabelOp) -> Result<(), String> {
        use crate::backend::labels::LabelOp;
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        match op {
            LabelOp::Create { id, name, color } => client
                .labels()
                .create_label(&id, &name, color)
                .await
                .map_err(|e| e.to_string()),
            LabelOp::Delete { id } => client
                .labels()
                .delete_label(&id)
                .await
                .map_err(|e| e.to_string()),
            LabelOp::SetChatLabels { jid, add, remove } => {
                let chat: whatsapp_rust::Jid =
                    jid.parse().map_err(|e| format!("invalid chat JID: {e}"))?;
                let labels = client.labels();
                for id in &add {
                    labels
                        .add_chat_label(id, &chat)
                        .await
                        .map_err(|e| e.to_string())?;
                }
                for id in &remove {
                    labels
                        .remove_chat_label(id, &chat)
                        .await
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            }
            LabelOp::SetQuickReply { id, shortcut, body } => client
                .quick_replies()
                .set_quick_reply(&id, &shortcut, &body, Vec::new(), 0)
                .await
                .map_err(|e| e.to_string()),
            LabelOp::DeleteQuickReply { id } => client
                .quick_replies()
                .delete_quick_reply(&id)
                .await
                .map_err(|e| e.to_string()),
        }
    }

    /// One outgoing message operation over the crate messaging/reaction/
    /// chat-actions facades (Task 19). Verified against v0.8.0:
    /// `Client::edit_message(EditRequest)` (`client/messaging.rs`),
    /// `Client::revoke_message` (`send/actions.rs`),
    /// `Client::send_reaction` (`features/reaction.rs`),
    /// `Client::send_text` (`send/mod.rs`),
    /// `ChatActions::star/unstar_message` and `delete_message_for_me`
    /// (`features/chat_actions.rs`). Returns the forward's server id.
    async fn msg_op(
        &self,
        call: crate::backend::messages::message_ops::MsgOpCall,
    ) -> Result<Option<String>, String> {
        use crate::backend::messages::message_ops::MsgOp;
        use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let chat: whatsapp_rust::Jid = call
            .chat
            .parse()
            .map_err(|e| format!("invalid chat JID: {e}"))?;
        let msg_id = whatsapp_rust::MessageId::new(&call.msg_id)
            .map_err(|e| format!("invalid message id: {e}"))?;
        // `None` sender is valid only for own messages outside groups (the
        // typed add-on paths resolve the group author themselves).
        let sender: Option<whatsapp_rust::Jid> = if call.sender.trim().is_empty() {
            None
        } else {
            Some(
                call.sender
                    .parse()
                    .map_err(|e| format!("invalid sender JID: {e}"))?,
            )
        };
        let target = whatsapp_rust::MessageRef::new(&chat, msg_id, sender.as_ref(), call.from_me)
            .map_err(|e| format!("invalid message reference: {e}"))?;
        match call.op {
            MsgOp::Edit { body } => {
                let request = whatsapp_rust::EditRequest::new(
                    target,
                    whatsapp_rust::waproto::whatsapp::Message::text(body),
                );
                client
                    .edit_message(request)
                    .await
                    .map(|_| None)
                    .map_err(|e| e.to_string())
            }
            MsgOp::Revoke => client
                .revoke_message(&target)
                .await
                .map(|_| None)
                .map_err(|e| e.to_string()),
            MsgOp::DeleteForMe => client
                .chat_actions()
                .delete_message_for_me(&target, false, None)
                .await
                .map(|_| None)
                .map_err(|e| e.to_string()),
            MsgOp::React { emoji } => client
                .send_reaction(&target, &emoji)
                .await
                .map(|_| None)
                .map_err(|e| e.to_string()),
            MsgOp::Forward { to_chat } => {
                let to: whatsapp_rust::Jid = to_chat
                    .parse()
                    .map_err(|e| format!("invalid dest chat JID: {e}"))?;
                // T22: media forwards relay the existing CDN blob through
                // `Client::forward_message` (prepare_for_forward sets the
                // forwarded markers); text forwards resend the body.
                if let Some(fm) = &call.forward_media {
                    let msg = crate::backend::send::build_media_message(
                        &fm.kind,
                        &fm.mime,
                        call.body.clone(),
                        None,
                        false,
                        &fm.uploaded,
                    )
                    .map_err(|e| e.to_string())?;
                    client
                        .forward_message(&to, &msg)
                        .await
                        .map(|r| Some(r.message_id.to_string()))
                        .map_err(|e| e.to_string())
                } else {
                    client
                        .send_text(&to, call.body)
                        .await
                        .map(|r| Some(r.message_id.to_string()))
                        .map_err(|e| e.to_string())
                }
            }
            MsgOp::Pin { pinned } => {
                if pinned {
                    client
                        .pin_message(&target, whatsapp_rust::PinDuration::Days30)
                        .await
                        .map(|_| None)
                        .map_err(|e| e.to_string())
                } else {
                    client
                        .unpin_message(&target)
                        .await
                        .map(|_| None)
                        .map_err(|e| e.to_string())
                }
            }
            MsgOp::Star { starred } => {
                let actions = client.chat_actions();
                let out = if starred {
                    actions.star_message(&target).await
                } else {
                    actions.unstar_message(&target).await
                };
                out.map(|_| None).map_err(|e| e.to_string())
            }
        }
    }

    /// Create a group on the phone (Task 21) over
    /// `Client::groups().create_group()` (verified against v0.8.0
    /// `src/features/groups.rs`). Returns the new group JID.
    async fn create_group(
        &self,
        subject: String,
        participants: Vec<String>,
    ) -> Result<String, String> {
        use whatsapp_rust::wacore::iq::groups::{GroupCreateOptions, GroupParticipantOptions};
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let mut opts = GroupCreateOptions::new(subject);
        for p in &participants {
            let jid: whatsapp_rust::Jid =
                p.parse().map_err(|e| format!("invalid member JID: {e}"))?;
            opts = opts.with_participant(GroupParticipantOptions::new(jid));
        }
        client
            .groups()
            .create_group(opts)
            .await
            .map(|r| r.metadata.id.to_string())
            .map_err(|e| e.to_string())
    }

    /// One group membership/metadata mutation on the phone (Task 21) over
    /// `Client::groups()` (verified against v0.8.0
    /// `src/features/groups.rs`).
    async fn group_mutate(
        &self,
        chat: String,
        mutation: super::messages::groups::GroupMutation,
    ) -> Result<super::messages::groups::GroupMutationReport, String> {
        use super::messages::groups::{GroupMutation, GroupMutationReport};
        use whatsapp_rust::features::{MemberAddMode, MembershipApprovalMode, PreviousDescription};
        use whatsapp_rust::wacore::iq::groups::{GroupDescription, GroupSubject};
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = chat.parse().map_err(|e| format!("invalid chat JID: {e}"))?;
        let members = |list: &[String]| -> Result<Vec<whatsapp_rust::Jid>, String> {
            list.iter()
                .map(|m| m.parse().map_err(|e| format!("invalid member JID: {e}")))
                .collect()
        };
        let groups = client.groups();
        match mutation {
            GroupMutation::AddMembers(list) => {
                // T29: per-participant accounting from the crate's
                // `ParticipantChangeResponse` list (add-request refusals
                // included in `failed`).
                let results = groups
                    .add_participants(&jid, &members(&list)?)
                    .await
                    .map_err(|e| e.to_string())?;
                let mut report = GroupMutationReport::default();
                for r in &results {
                    if r.is_ok() {
                        report.succeeded.push(r.jid.to_string());
                    } else {
                        report.failed.push(r.jid.to_string());
                    }
                }
                // Members the server did not answer about count as failed.
                for m in &list {
                    if !report.succeeded.contains(m) && !report.failed.contains(m) {
                        report.failed.push(m.clone());
                    }
                }
                Ok(report)
            }
            GroupMutation::RemoveMembers(list) => groups
                .remove_participants(&jid, &members(&list)?)
                .await
                .map(|_| GroupMutationReport::default()),
            GroupMutation::Promote(list) => groups
                .promote_participants(&jid, &members(&list)?)
                .await
                .map(|_| GroupMutationReport::default()),
            GroupMutation::Demote(list) => groups
                .demote_participants(&jid, &members(&list)?)
                .await
                .map(|_| GroupMutationReport::default()),
            GroupMutation::Subject(subject) => {
                let subject =
                    GroupSubject::new(subject).map_err(|e| format!("invalid subject: {e}"))?;
                groups
                    .set_subject(&jid, subject)
                    .await
                    .map(|_| GroupMutationReport::default())
            }
            GroupMutation::Description(description) => {
                let description = description
                    .map(GroupDescription::new)
                    .transpose()
                    .map_err(|e| format!("invalid description: {e}"))?;
                groups
                    .set_description(&jid, description, PreviousDescription::Resolve)
                    .await
                    .map(|_| GroupMutationReport::default())
            }
            GroupMutation::Announce(announce) => groups
                .set_announce(&jid, announce)
                .await
                .map(|_| GroupMutationReport::default()),
            GroupMutation::Locked(locked) => groups
                .set_locked(&jid, locked)
                .await
                .map(|_| GroupMutationReport::default()),
            GroupMutation::Leave => groups
                .leave(&jid)
                .await
                .map(|_| GroupMutationReport::default()),
            GroupMutation::MembershipApproval(on) => groups
                .set_membership_approval(
                    &jid,
                    if on {
                        MembershipApprovalMode::On
                    } else {
                        MembershipApprovalMode::Off
                    },
                )
                .await
                .map(|_| GroupMutationReport::default()),
            GroupMutation::MemberAddMode(admin_only) => groups
                .set_member_add_mode(
                    &jid,
                    if admin_only {
                        MemberAddMode::AdminAdd
                    } else {
                        MemberAddMode::AllMemberAdd
                    },
                )
                .await
                .map(|_| GroupMutationReport::default()),
            GroupMutation::Photo(bytes) => groups
                .set_profile_picture(&jid, bytes)
                .await
                .map(|_| GroupMutationReport::default()),
        }
        .map_err(|e| e.to_string())
    }

    /// Invite link for `chat` from the phone (Task 21) over
    /// `Client::groups().get_invite_link(jid, reset)`.
    async fn group_invite_link(&self, chat: String, reset: bool) -> Result<String, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = chat.parse().map_err(|e| format!("invalid chat JID: {e}"))?;
        client
            .groups()
            .get_invite_link(&jid, reset)
            .await
            .map_err(|e| e.to_string())
    }

    /// Join a group by invite code (Task 21/T29) over
    /// `Client::groups().join_with_invite_code()`: accepts a bare code or a
    /// full `chat.whatsapp.com/…` link. `PendingApproval` propagates as
    /// its own outcome instead of pretending the join landed.
    async fn join_group(
        &self,
        code: String,
    ) -> Result<super::messages::groups::JoinOutcome, String> {
        use super::messages::groups::JoinOutcome;
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .groups()
            .join_with_invite_code(&code)
            .await
            .map(|r| match r {
                whatsapp_rust::JoinGroupResult::Joined(jid) => JoinOutcome::Joined(jid.to_string()),
                whatsapp_rust::JoinGroupResult::PendingApproval(jid) => {
                    JoinOutcome::PendingApproval(jid.to_string())
                }
            })
            .map_err(|e| e.to_string())
    }

    /// T26: single-choice poll vote over `Polls::vote_raw` (spike S1).
    async fn poll_vote(
        &self,
        chat: String,
        poll_id: String,
        creator: String,
        secret: Vec<u8>,
        option: String,
    ) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let chat_jid = chat
            .parse::<whatsapp_rust::Jid>()
            .map_err(|e| e.to_string())?;
        let creator_jid = creator
            .parse::<whatsapp_rust::Jid>()
            .map_err(|e| e.to_string())?;
        client
            .polls()
            .vote_raw(chat_jid, &poll_id, &creator_jid, &secret, &[option])
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// T26: event RSVP over `Events::respond_raw` (spike S1).
    async fn event_respond(
        &self,
        chat: String,
        event_id: String,
        creator: String,
        secret: Vec<u8>,
        response: String,
        extra_guests: Option<i32>,
    ) -> Result<(), String> {
        use whatsapp_rust::waproto::whatsapp::message::event_response_message::EventResponseType;
        let kind = match response.as_str() {
            "going" => EventResponseType::Going,
            "maybe" => EventResponseType::Maybe,
            "declined" | "not_going" => EventResponseType::NotGoing,
            other => return Err(format!("unknown event response: {other}")),
        };
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let chat_jid = chat
            .parse::<whatsapp_rust::Jid>()
            .map_err(|e| e.to_string())?;
        let creator_jid = creator
            .parse::<whatsapp_rust::Jid>()
            .map_err(|e| e.to_string())?;
        client
            .events()
            .respond_raw(
                chat_jid,
                &event_id,
                &creator_jid,
                &secret,
                kind,
                extra_guests,
            )
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// T26: poll creation over `Polls::create`; returns the server id
    /// and the creation secret (kept only in the encrypted store blob).
    async fn create_poll(
        &self,
        chat: String,
        question: String,
        options: Vec<String>,
        selectable: u32,
    ) -> Result<(String, Vec<u8>), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let chat_jid = chat
            .parse::<whatsapp_rust::Jid>()
            .map_err(|e| e.to_string())?;
        let created = client
            .polls()
            .create(chat_jid, &question, &options, selectable)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            created.send_result().message_id.to_string(),
            created.secret().as_bytes().to_vec(),
        ))
    }

    /// T26: event creation over `Events::create` (spike S1).
    async fn create_event(
        &self,
        chat: String,
        draft: super::structured::EventDraft,
    ) -> Result<(String, Vec<u8>), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let chat_jid = chat
            .parse::<whatsapp_rust::Jid>()
            .map_err(|e| e.to_string())?;
        let location = match (draft.lat, draft.lng) {
            (Some(lat), Some(lng)) => {
                let mut loc = whatsapp_rust::waproto::whatsapp::message::LocationMessage::default();
                loc.degrees_latitude = Some(lat);
                loc.degrees_longitude = Some(lng);
                loc.name = draft.location_name.clone();
                Some(loc)
            }
            _ => None,
        };
        let builder = whatsapp_rust::EventCreationParams::builder()
            .name(draft.name)
            .maybe_description(draft.description)
            .maybe_start_time(draft.start_ms)
            .maybe_end_time(draft.end_ms)
            .maybe_join_link(draft.join_link)
            .maybe_location(location)
            .maybe_is_scheduled_call(draft.scheduled_call)
            .maybe_extra_guests_allowed(draft.extra_guests_allowed);
        let created = client
            .events()
            .create(chat_jid, builder.build())
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            created.send_result().message_id.to_string(),
            created.secret().as_bytes().to_vec(),
        ))
    }

    /// Phone-number JID for a `@lid` JID from the crate's LID∼PN cache
    /// (`Client::get_lid_pn_entry`), or `None` when unmapped. Called once
    /// per unknown-mapping LID; hits are recorded in the store's `jid_alias`.
    async fn lid_to_pn(&self, lid: String) -> Option<String> {
        let client = self.handle.lock().await.as_ref().map(|h| h.client())?;
        let jid: whatsapp_rust::Jid = lid.parse().ok()?;
        client
            .get_lid_pn_entry(&jid)
            .await
            .ok()
            .flatten()
            .map(|entry| format!("{}@s.whatsapp.net", entry.phone_number))
    }

    /// Download and decrypt one CDN object over `Client::download`
    /// (`src/download.rs:1284`). Errors name no secrets (ids only).
    async fn download_media(
        &self,
        params: &whatsapp_rust::download::DownloadParams,
        limits: whatsapp_rust::download::DownloadLimits,
    ) -> Result<Vec<u8>, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .download(params, limits)
            .await
            .map_err(|e| format!("media download failed: {e}"))
    }

    /// Encrypt and upload plaintext bytes over `Client::upload`
    /// (`src/upload.rs:482`); the response Debug redacts secrets upstream.
    async fn upload_media(
        &self,
        data: Vec<u8>,
        media_type: whatsapp_rust::download::MediaType,
    ) -> Result<super::media::UploadedMedia, String> {
        use whatsapp_rust::upload::UploadOptions;
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let up = client
            .upload(data, media_type, UploadOptions::default())
            .await
            .map_err(|e| format!("media upload failed: {e}"))?;
        Ok(super::media::UploadedMedia {
            url: up.url,
            direct_path: up.direct_path,
            media_key: up.media_key,
            file_sha256: up.file_sha256,
            file_enc_sha256: up.file_enc_sha256,
            file_length: up.file_length,
            jpeg_thumbnail: None,
            seconds: None,
            ptt: false,
            waveform: None,
            width: None,
            height: None,
        })
    }

    /// Download with byte-counted progress (T23, spike S3): a counting
    /// writer over a temp file feeds `download_to_writer`; cancel makes
    /// the writer fail at the next write and nothing is published.
    async fn download_media_progress(
        &self,
        params: &whatsapp_rust::download::DownloadParams,
        limits: whatsapp_rust::download::DownloadLimits,
        progress: &super::media::ProgressFn,
        cancel: &super::media::TransferCancel,
    ) -> Result<Vec<u8>, String> {
        use whatsapp_rust::download::Downloadable;
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        if cancel.is_cancelled() {
            return Err(super::media::CANCELLED_MSG.to_string());
        }
        let total = params.file_length().unwrap_or(0);
        let tmp = temp_media_path("wa-dl");
        let file = std::fs::File::create(&tmp).map_err(|e| format!("media temp: {e}"))?;
        let writer = CountingWriter {
            file,
            received: 0,
            total,
            progress: progress.clone(),
            cancel: cancel.clone(),
        };
        let _writer = client
            .download_to_writer(params, writer, limits)
            .await
            .map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                if cancel.is_cancelled() {
                    super::media::CANCELLED_MSG.to_string()
                } else {
                    format!("media download failed: {e}")
                }
            })?;
        let bytes = std::fs::read(&tmp).map_err(|e| format!("media temp: {e}"))?;
        let _ = std::fs::remove_file(&tmp);
        if cancel.is_cancelled() {
            return Err(super::media::CANCELLED_MSG.to_string());
        }
        Ok(bytes)
    }

    /// Upload with byte-counted progress (T23, spike S3): encrypt to a
    /// temp file with `encrypt_media_streaming`, then `upload_stream`
    /// over a counting reader. Cancel stops the next reader call; a
    /// blocking send already on the wire is not interrupted (honest —
    /// resume continues from the server offset on retry).
    async fn upload_media_progress(
        &self,
        data: Vec<u8>,
        media_type: whatsapp_rust::download::MediaType,
        progress: &super::media::ProgressFn,
        cancel: &super::media::TransferCancel,
    ) -> Result<super::media::UploadedMedia, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        if cancel.is_cancelled() {
            return Err(super::media::CANCELLED_MSG.to_string());
        }
        let tmp = temp_media_path("wa-up");
        let enc_path = tmp.clone();
        let info = tokio::task::spawn_blocking(move || {
            let file = std::fs::File::create(&enc_path)?;
            whatsapp_rust::wacore::upload::encrypt_media_streaming(
                std::io::Cursor::new(data),
                file,
                media_type,
            )
            .map_err(std::io::Error::other)
        })
        .await
        .map_err(|e| format!("media encrypt join: {e}"))?
        .map_err(|e| format!("media encrypt failed: {e}"))?;
        let source = CountingUploadSource {
            path: tmp.clone(),
            progress: progress.clone(),
            cancel: cancel.clone(),
        };
        let up = client
            .upload_stream(source, info, media_type)
            .await
            .map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                if cancel.is_cancelled() {
                    super::media::CANCELLED_MSG.to_string()
                } else {
                    format!("media upload failed: {e}")
                }
            })?;
        let _ = std::fs::remove_file(&tmp);
        if cancel.is_cancelled() {
            return Err(super::media::CANCELLED_MSG.to_string());
        }
        Ok(super::media::UploadedMedia {
            url: up.url,
            direct_path: up.direct_path,
            media_key: up.media_key,
            file_sha256: up.file_sha256,
            file_enc_sha256: up.file_enc_sha256,
            file_length: up.file_length,
            jpeg_thumbnail: None,
            seconds: None,
            ptt: false,
            waveform: None,
            width: None,
            height: None,
        })
    }

    /// Ask the phone to re-host an expired object over
    /// `Client::media_reupload().request()` (`src/features/media_reupload.rs`):
    /// the fresh `direct_path`, or `None` when the phone reports it gone.
    /// The `MessageRef` needs the sender for inbound group traffic, hence the
    /// row lookup inputs. Never logs the key or the JIDs.
    async fn reupload_media_path(
        &self,
        chat: String,
        msg_id: String,
        sender: Option<String>,
        from_me: bool,
        media_key: [u8; 32],
    ) -> Result<Option<String>, String> {
        use whatsapp_rust::{Jid, MediaRetryResult, MediaReuploadRequest, MessageId, MessageRef};
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let chat_jid: Jid = chat.parse().map_err(|_| "invalid chat JID".to_string())?;
        let id = MessageId::new(&msg_id).map_err(|_| "invalid message id".to_string())?;
        let sender_jid: Option<Jid> = sender
            .map(|s| s.parse().map_err(|_| "invalid sender JID".to_string()))
            .transpose()?;
        let target = MessageRef::new(&chat_jid, id, sender_jid.as_ref(), from_me)
            .map_err(|e| format!("invalid message reference: {e}"))?;
        let req = MediaReuploadRequest {
            target,
            media_key: &media_key,
        };
        match client.media_reupload().request(&req).await {
            Ok(MediaRetryResult::Success { direct_path, .. }) => Ok(Some(direct_path)),
            Ok(_) => Ok(None),
            Err(e) => Err(format!("media reupload failed: {e}")),
        }
    }

    /// Snapshot-replay the contact app-state collection (`critical_unblock_low`,
    /// home of the `contact` and `lid_contact` verbs per the crate's app-state
    /// schemas): the replayed `ContactUpdate` events reach the actor through
    /// the ordinary event path. The summary names collections only — never
    /// accounts, names or numbers.
    async fn resync_contact_names(&self) -> Result<String, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .resync_app_state_collection(WAPatchName::CriticalUnblockLow)
            .await
            .map(|report| {
                format!(
                    "synced={:?} retryable={:?} fatal={:?} skipped={:?}",
                    report.synced, report.retryable, report.fatal, report.skipped
                )
            })
            .map_err(|e| format!("{e:?}"))
    }

    /// W3/T18: pause the crate client (transport drops until resumed;
    /// the run loop stays alive, no session recreation).
    async fn pause_session(&self) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client.pause().await;
        Ok(())
    }

    /// W3/T18: release the pause — the crate run loop reconnects at
    /// once (`Client::resume`, no backoff owed for the chosen window).
    async fn resume_session(&self) {
        if let Some(h) = self.handle.lock().await.as_ref() {
            h.client().resume();
        }
    }

    /// W3/T19: played receipt over the crate client (WN `send_played`):
    /// newsletters ride the raw `mark_as_played`; user/group chats ride
    /// a validated `MessageRef` (group sends name the participant).
    async fn mark_as_played(
        &self,
        chat: String,
        msg_id: String,
        sender: String,
    ) -> Result<(), String> {
        use whatsapp_rust::wacore_binary::JidExt;
        use whatsapp_rust::{MessageId, MessageRef};
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let chat_jid: whatsapp_rust::Jid =
            chat.parse().map_err(|e| format!("invalid chat JID: {e}"))?;
        if chat_jid.is_newsletter() {
            return client
                .mark_as_played(&chat_jid, None, &[msg_id.as_str()])
                .await
                .map_err(|e| e.to_string());
        }
        let sender_jid: whatsapp_rust::Jid = sender
            .parse()
            .map_err(|e| format!("invalid sender JID: {e}"))?;
        let participant = chat_jid.is_group().then_some(&sender_jid);
        let target = MessageRef::new(
            &chat_jid,
            MessageId::new(&msg_id).map_err(|e| e.to_string())?,
            participant,
            false,
        )
        .map_err(|e| e.to_string())?;
        client
            .mark_message_played(&target)
            .await
            .map_err(|e| e.to_string())
    }

    async fn stop(&self) {
        if let Some(h) = self.handle.lock().await.take() {
            let report = h.shutdown().await;
            if !report.is_clean() {
                log::warn!("WhatsApp client shut down uncleanly");
            }
        }
        self.events.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    fn dropped_full(&self) -> u64 {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|e| e.handler.stats().dropped_full)
            .unwrap_or(0)
    }

    /// Task 27: `is_on_whatsapp` for one PN JID over
    /// `Client::contacts()` (verified against v0.8.0
    /// `src/features/contacts.rs`). Errors name no numbers.
    async fn contact_search_phone(&self, jid: String) -> Result<bool, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = jid.parse().map_err(|_| "invalid JID".to_string())?;
        let results = client
            .contacts()
            .is_on_whatsapp(std::slice::from_ref(&jid))
            .await
            .map_err(|e| e.to_string())?;
        Ok(results.first().is_some_and(|r| r.is_registered))
    }

    /// Task 27: username resolution over `find_by_username` (bare
    /// handle; the crate strips one leading `@`). `Found` prefers the
    /// disclosed PN JID, else the queried LID JID.
    async fn contact_by_username(&self, username: String) -> Result<Option<String>, String> {
        use whatsapp_rust::UsernameLookup;
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        match client
            .contacts()
            .find_by_username(&username, None)
            .await
            .map_err(|e| e.to_string())?
        {
            UsernameLookup::Found(user) => {
                Ok(Some(user.pn_jid.as_ref().unwrap_or(&user.jid).to_string()))
            }
            _ => Ok(None),
        }
    }

    /// Task 27: `get_user_info` about/business fields for one JID.
    async fn user_info(&self, jid: String) -> Result<Option<super::contacts::UserInfoHit>, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = jid.parse().map_err(|_| "invalid JID".to_string())?;
        let info = client
            .contacts()
            .get_user_info(std::slice::from_ref(&jid))
            .await
            .map_err(|e| e.to_string())?;
        Ok(info.values().next().map(|u| super::contacts::UserInfoHit {
            about: u.status.clone(),
            business_name: u.verified_name.as_ref().and_then(|v| v.name.clone()),
            picture_id: u.picture_id.clone(),
            // T30: the peer's Meta username (bare handle, no `@`).
            username: u.username.as_ref().map(|name| name.to_string()),
        }))
    }

    /// Task 27: numeric security code over `Client::signal()` —
    /// V4 for LID peers, V3 (PN-based) otherwise, per the crate's
    /// version convention. Returns the raw 60 digits.
    async fn security_code(&self, jid: String) -> Result<String, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = jid.parse().map_err(|_| "invalid JID".to_string())?;
        let version = if jid.is_lid() {
            whatsapp_rust::SecurityCodeVersion::V4
        } else {
            whatsapp_rust::SecurityCodeVersion::V3
        };
        client
            .signal()
            .security_code(&jid, version)
            .await
            .map_err(|e| e.to_string())
    }

    /// Task 27: own push name over `Client::profile().set_push_name()`
    /// (presence + app-state sync; a `SyncPending` outcome still sent
    /// the presence, so it counts as accepted here).
    async fn set_self_name(&self, name: String) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .profile()
            .set_push_name(&name)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Task 27: own about over the text-status profile call. The
    /// crate warns the IQ `set_status_text` is ignored by current
    /// phones, so non-empty text goes through `set_text_status`
    /// (WhatsApp Web's MEX mutation, never expiring) and empty clears.
    async fn set_self_about(&self, about: String) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let profile = client.profile();
        if about.trim().is_empty() {
            profile.clear_text_status().await
        } else {
            profile
                .set_text_status(&about, None, whatsapp_rust::TextStatusExpiry::Never)
                .await
        }
        .map_err(|e| e.to_string())
    }

    /// Task 27: own picture over `set_profile_picture`. The crate
    /// forwards bytes unchanged as JPEG; `profile::set_self_photo`
    /// owns that contract (JPEG magic + size bound) before this call.
    async fn set_self_photo(&self, bytes: Vec<u8>) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .profile()
            .set_profile_picture(bytes)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Task 27: own picture removal over `remove_profile_picture`.
    async fn remove_self_photo(&self) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .profile()
            .remove_profile_picture()
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Live send path (F1a): the connected `Client` behind a
    /// [`ClientLink`](super::send::ClientLink), following the same
    /// `self.handle.lock().await ... h.client()` pattern as the other live
    /// operations above. `None` while no handle runs, so the actor fails
    /// sends explicitly as `Link` instead of dropping them.
    async fn send_link(&self) -> Option<Arc<dyn super::send::SendLink>> {
        let client = self.handle.lock().await.as_ref().map(|h| h.client())?;
        Some(Arc::new(super::send::ClientLink::new(client)))
    }

    /// Live status path (Task 23 fix round), mirroring `send_link` above:
    /// the connected `Client` behind a
    /// [`ClientStatusLink`](super::status::ClientStatusLink). `None` while
    /// no handle runs.
    async fn status_link(&self) -> Option<Arc<dyn super::status::StatusLink>> {
        let client = self.handle.lock().await.as_ref().map(|h| h.client())?;
        Some(Arc::new(super::status::ClientStatusLink::new(client)))
    }

    /// T40: delegate to the inherent cached-facade accessor.
    async fn voip_facade(&self) -> Option<Arc<super::calls::VoipFacade>> {
        WaLink::voip_facade(self).await
    }

    /// Block a user on the phone (Task 29) over
    /// `Client::blocking().block()` (v0.8.0 `features/blocking.rs:67`).
    async fn block_user(&self, jid: String) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = jid.parse().map_err(|e| format!("invalid block JID: {e}"))?;
        client
            .blocking()
            .block(&jid)
            .await
            .map_err(|e| e.to_string())
    }

    /// Unblock a user on the phone (Task 29) over
    /// `Client::blocking().unblock()` (`features/blocking.rs:79`).
    async fn unblock_user(&self, jid: String) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let jid: whatsapp_rust::Jid = jid.parse().map_err(|e| format!("invalid block JID: {e}"))?;
        client
            .blocking()
            .unblock(&jid)
            .await
            .map_err(|e| e.to_string())
    }

    /// Server blocklist (Task 29) over `blocking().get_blocklist()`
    /// (`features/blocking.rs:97`); wire `t` is epoch seconds, the
    /// bridge/store carry milliseconds.
    async fn get_blocklist(&self) -> Result<Vec<(String, Option<i64>)>, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .blocking()
            .get_blocklist()
            .await
            .map(|entries| {
                entries
                    .into_iter()
                    .map(|e| {
                        (
                            e.jid.to_string(),
                            e.timestamp
                                .map(|t| i64::try_from(t).unwrap_or(i64::MAX).saturating_mul(1000)),
                        )
                    })
                    .collect()
            })
            .map_err(|e| e.to_string())
    }

    /// Privacy settings (Task 29) over `fetch_privacy_settings()`
    /// (`client/iq_ops.rs:110`); wire names via the WireEnum `Display`.
    async fn fetch_privacy_settings(&self) -> Result<Vec<(String, String)>, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .fetch_privacy_settings()
            .await
            .map(|resp| {
                resp.settings
                    .into_iter()
                    .map(|s| (format!("{}", s.category), format!("{}", s.value)))
                    .collect()
            })
            .map_err(|e| e.to_string())
    }

    /// Set one privacy setting (Task 29) over `set_privacy_setting()`
    /// (`client/iq_ops.rs:130`). The backend validates the combination
    /// first; an `Other` parse here means the caller skipped that.
    async fn set_privacy_setting(&self, category: String, value: String) -> Result<(), String> {
        use whatsapp_rust::wacore::iq::privacy::{PrivacyCategory, PrivacyValue};
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let category = PrivacyCategory::from(category.as_str());
        let value = PrivacyValue::from(value.as_str());
        if matches!(category, PrivacyCategory::Other(_)) {
            return Err("unknown privacy category".to_string());
        }
        // Defence in depth: the backend validates first, but a direct
        // trait caller must not be able to send an invalid combo (or an
        // `Other` value) to the phone either.
        if !category.is_valid_value(&value) {
            return Err("invalid privacy value for category".to_string());
        }
        client
            .set_privacy_setting(category, value)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Live business path (Task 34), mirroring `send_link`:
    /// [`ClientBusinessLink`](super::business::ClientBusinessLink) over
    /// `Client::business()`. `None` while no handle runs.
    async fn business_link(&self) -> Option<Arc<dyn super::business::BusinessLink>> {
        let client = self.handle.lock().await.as_ref().map(|h| h.client())?;
        Some(Arc::new(super::business::ClientBusinessLink::new(client)))
    }

    async fn newsletter_link(&self) -> Option<Arc<dyn super::newsletter::NewsletterLink>> {
        let client = self.handle.lock().await.as_ref().map(|h| h.client())?;
        Some(Arc::new(super::newsletter::ClientNewsletterLink::new(
            client,
        )))
    }

    /// Bot directory (Task 35) over `Client::bots().list()` (pinned
    /// v0.8.0 `features/bots.rs:37`): every flattened entry (sections
    /// in order, default bot first when unlisted) maps to a display
    /// row via `bots::bot_entry_from_crate`.
    async fn bots_list(&self) -> Result<Vec<super::bots::BotEntry>, String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let list = client.bots().list().await.map_err(|e| e.to_string())?;
        Ok(list
            .flatten()
            .iter()
            .map(super::bots::bot_entry_from_crate)
            .collect())
    }

    /// Spam report (Task 35) over `Client::send_spam_report()` (pinned
    /// v0.8.0 `spam_report.rs:34`).
    ///
    /// Choice of report type: `Command::ReportSpam` carries only
    /// `(req_id, jid)` — the Task 28 contact-info button passes the
    /// contact JID and no message context — so the request names the
    /// sender with `from_jid` and uses the crate default flow,
    /// `SpamFlow::default()` (`MessageMenu`, the wire-default variant
    /// in `wacore::types::spam_report`). Message id/timestamp/raw
    /// fields keep their `Default` (empty/0/none): there is no
    /// message to attach. The JID is never logged.
    async fn report_spam(&self, jid: String) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        let reported: whatsapp_rust::Jid = jid
            .parse()
            .map_err(|e| format!("invalid report JID: {e}"))?;
        let request = whatsapp_rust::SpamReportRequest {
            from_jid: Some(reported.to_non_ad()),
            spam_flow: whatsapp_rust::SpamFlow::default(),
            ..Default::default()
        };
        client
            .send_spam_report(request)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Link-previews preference (Task 36) over
    /// `Client::app_state_settings().set_link_previews_disabled()`
    /// (pinned v0.8.0 `features/app_state_settings.rs:127`), the only
    /// app-state settings setter in the pinned crate.
    async fn set_link_previews_disabled(&self, disabled: bool) -> Result<(), String> {
        let client = self
            .handle
            .lock()
            .await
            .as_ref()
            .map(|h| h.client())
            .ok_or("not connected")?;
        client
            .app_state_settings()
            .set_link_previews_disabled(disabled)
            .await
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::accounts::account_paths;
    use std::path::Path;

    /// M-I2 (F5a): session start reuses the actor's `app.db` handle when
    /// one is provided — the identical `Arc`, so hooks and actor share
    /// one backend connection instead of opening a second one.
    #[test]
    fn resolve_shared_db_returns_provided_arc_identical() {
        let d = tempfile::tempdir().unwrap();
        let paths = crate::backend::accounts::create_account_dir(d.path(), "abc").unwrap();
        let key = DbKey([7; 32]);
        let provided: SharedDb = Arc::new(std::sync::Mutex::new(
            crate::store::open_p1(&paths.app_db, &key.to_hex()).unwrap(),
        ));
        let resolved = resolve_shared_db(&paths, &key, Some(provided.clone())).unwrap();
        assert!(Arc::ptr_eq(&resolved, &provided));
    }

    /// M-I2 (F5a): without a provided handle (direct `start` callers) the
    /// session still opens its own `app.db` at schema v1.
    #[test]
    fn resolve_shared_db_opens_when_none_provided() {
        let d = tempfile::tempdir().unwrap();
        let paths = crate::backend::accounts::create_account_dir(d.path(), "abc").unwrap();
        let key = DbKey([7; 32]);
        let resolved = resolve_shared_db(&paths, &key, None).unwrap();
        let conn = resolved.lock().unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn device_os_name_includes_hostname() {
        assert_eq!(
            device_os_name("plasma-laptop"),
            "WhatsApp-Plasma (plasma-laptop)"
        );
    }

    #[test]
    fn device_os_name_falls_back_without_hostname() {
        assert_eq!(device_os_name(""), "WhatsApp-Plasma");
        assert_eq!(device_os_name("   "), "WhatsApp-Plasma");
    }

    #[test]
    fn app_version_parses_cargo_pkg_version() {
        let version = app_version_from_str("0.1.0");
        assert_eq!(version.primary, Some(0));
        assert_eq!(version.secondary, Some(1));
        assert_eq!(version.tertiary, Some(0));
    }

    #[test]
    fn app_version_parses_multi_digit_parts() {
        let version = app_version_from_str("2.3000.101234432");
        assert_eq!(version.primary, Some(2));
        assert_eq!(version.secondary, Some(3000));
        assert_eq!(version.tertiary, Some(101234432));
    }

    #[test]
    fn whatsapp_db_url_points_into_account_dir() {
        let key = DbKey([0x5a; 32]);
        let url = whatsapp_db_url(&account_paths(Path::new("/r"), "abc"), &key);
        assert!(url.contains("accounts/abc/whatsapp.db"), "{url}");
        assert!(!url.contains(&key.to_hex()));
    }

    #[tokio::test]
    async fn whatsapp_db_is_encrypted() {
        let d = tempfile::tempdir().unwrap();
        let paths = crate::backend::accounts::create_account_dir(d.path(), "abc").unwrap();
        let key = DbKey([7; 32]);
        drop(
            SqliteDatabase::open(&whatsapp_db_url(&paths, &key), db_config(&key))
                .await
                .unwrap(),
        );
        let bytes = std::fs::read(&paths.whatsapp_db).unwrap();
        assert_ne!(&bytes[..16], b"SQLite format 3\0");
    }

    #[test]
    fn crate_events_map_to_domain_events() {
        use std::time::Duration;
        use whatsapp_rust::Jid;
        use whatsapp_rust::types::events::{
            ConnectFailureReason, Connected, LoggedOut, PairSuccess, PairingQrCode,
            PairingQrCodesExhausted,
        };
        assert_eq!(
            map_event(&Event::Connected(Connected::builder().build())),
            Some(DomainEvent::Connected)
        );
        let qr = PairingQrCode::builder()
            .code("2@x".into())
            .timeout(Duration::from_secs(60))
            .build();
        match map_event(&Event::PairingQrCode(qr)) {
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
            map_event(&Event::PairingQrCodesExhausted(ex)),
            Some(DomainEvent::QrExhausted)
        );
        // `pn` must come from the phone-number JID (`id.user`), not the LID.
        let ps = PairSuccess::builder()
            .id(Jid::pn("5511987654321"))
            .lid(Jid::lid("987654321"))
            .business_name(String::new())
            .platform(String::new())
            .build();
        assert_eq!(
            map_event(&Event::PairSuccess(ps)),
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
            map_event(&Event::LoggedOut(Box::new(lo))),
            Some(DomainEvent::LoggedOut {
                account_id: String::new(),
                reason: "LoggedOut".into(),
                message: "This device was unlinked from WhatsApp. Reconnecting cannot restore this link. Your local history is still available."
                    .into(),
            })
        );
    }
}
