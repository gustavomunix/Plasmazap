// SPDX-License-Identifier: GPL-3.0-or-later
//! Newsletter (channel) backend (Task 25, P5-2): follow/unfollow,
//! metadata refresh, history loads, reactions and admin create/update
//! over the crate's `Client::newsletter()` facade, plus the
//! `NewsletterLiveUpdate` crate-event intake.
//!
//! Outgoing: `Command` → [`handle_command`] (actor side, synchronous)
//! spawns one task per command running [`follow`]/[`leave`]/[`refresh`]/
//! [`load_messages`]/[`react`]/[`create`]/[`update`] over a
//! [`NewsletterLink`] → store writers → delta via the hub sink. The
//! phone accepts first, then the store moves (same rule as groups), so
//! an offline tap never pretends the channel is followed.
//!
//! Channel messages live in the ordinary `chats`/`messages` tables
//! with `chats.kind = 'newsletter'`, keyed by the server message id
//! (the id reactions and history cursors need):
//! `messages.id = server_id.to_string()`, `sender =` the channel JID.
//! Live updates carry counters only (no bodies), so they upsert a
//! placeholder row per named server id; a later history load fills the
//! same key with the real body/kind/timestamp. Aggregate reaction and
//! poll-vote counts are not persisted (the tables are per-reactor /
//! per-voter); they refresh on the next history load.

use std::sync::Arc;

use async_trait::async_trait;
use whatsapp_rust::wacore::types::message::EditAttribute;
use whatsapp_rust::{Jid, NewsletterError, NewsletterMessage, NewsletterMetadata, NewsletterRole};

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::translate::{MessageContent, wa_to_content};
use super::messages::{Command, DomainEvent, ErrorCode, EventSink, ModelDelta, hub};
use crate::backend::structured as rich;
use crate::store::newsletters::{self, NewsletterRow};

/// Phone-side newsletter operations (the `Client::newsletter()` facade
/// behind plain data). `WaLink` serves the live implementation;
/// `None` until a client runs, so commands fail explicitly instead of
/// dropping silently.
#[async_trait]
pub trait NewsletterLink: Send + Sync {
    async fn list_subscribed(&self) -> Result<Vec<NewsletterMetadata>, String>;
    async fn get_metadata(&self, jid: &Jid) -> Result<NewsletterMetadata, String>;
    async fn join(&self, jid: &Jid) -> Result<NewsletterMetadata, String>;
    async fn leave(&self, jid: &Jid) -> Result<(), String>;
    async fn create(
        &self,
        name: &str,
        description: Option<&str>,
    ) -> Result<NewsletterMetadata, String>;
    async fn update(
        &self,
        jid: &Jid,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<NewsletterMetadata, String>;
    /// Subscribe to live counter pushes; resolves to the server's
    /// renewal window in seconds (the caller re-subscribes on expiry).
    async fn subscribe_live_updates(&self, jid: &Jid) -> Result<u64, String>;
    async fn get_messages(
        &self,
        jid: &Jid,
        count: u32,
        before_server_id: Option<u64>,
    ) -> Result<Vec<NewsletterMessage>, String>;
    async fn send_reaction_raw(
        &self,
        jid: &Jid,
        server_id: u64,
        reaction: &str,
    ) -> Result<(), String>;
}

/// Live [`NewsletterLink`] over `whatsapp_rust::Client`.
pub struct ClientNewsletterLink {
    client: Arc<whatsapp_rust::Client>,
}

impl ClientNewsletterLink {
    /// Wrap a connected client (from `BotHandle::client()`).
    pub fn new(client: Arc<whatsapp_rust::Client>) -> Self {
        Self { client }
    }
}

/// Static reason per crate error: the error's own text can embed
/// server-supplied strings, which never belong in logs or UI errors.
fn map_newsletter_error(e: NewsletterError) -> String {
    match e {
        NewsletterError::NotFound(_) => "newsletter not found".to_string(),
        NewsletterError::InvalidRequest(_) => "invalid newsletter request".to_string(),
        NewsletterError::EmptyPicture => "empty newsletter picture".to_string(),
        _ => "newsletter request failed".to_string(),
    }
}

#[async_trait]
impl NewsletterLink for ClientNewsletterLink {
    async fn list_subscribed(&self) -> Result<Vec<NewsletterMetadata>, String> {
        self.client
            .newsletter()
            .list_subscribed()
            .await
            .map_err(map_newsletter_error)
    }

    async fn get_metadata(&self, jid: &Jid) -> Result<NewsletterMetadata, String> {
        self.client
            .newsletter()
            .get_metadata(jid)
            .await
            .map_err(map_newsletter_error)
    }

    async fn join(&self, jid: &Jid) -> Result<NewsletterMetadata, String> {
        self.client
            .newsletter()
            .join(jid)
            .await
            .map_err(map_newsletter_error)
    }

    async fn leave(&self, jid: &Jid) -> Result<(), String> {
        self.client
            .newsletter()
            .leave(jid)
            .await
            .map_err(map_newsletter_error)
    }

    async fn create(
        &self,
        name: &str,
        description: Option<&str>,
    ) -> Result<NewsletterMetadata, String> {
        self.client
            .newsletter()
            .create(name, description)
            .await
            .map_err(map_newsletter_error)
    }

    async fn update(
        &self,
        jid: &Jid,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<NewsletterMetadata, String> {
        self.client
            .newsletter()
            .update(jid, name, description)
            .await
            .map_err(map_newsletter_error)
    }

    async fn subscribe_live_updates(&self, jid: &Jid) -> Result<u64, String> {
        self.client
            .newsletter()
            .subscribe_live_updates(jid.clone())
            .await
            .map_err(map_newsletter_error)
    }

    async fn get_messages(
        &self,
        jid: &Jid,
        count: u32,
        before_server_id: Option<u64>,
    ) -> Result<Vec<NewsletterMessage>, String> {
        self.client
            .newsletter()
            .get_messages(jid.clone(), count, before_server_id)
            .await
            .map_err(map_newsletter_error)
    }

    async fn send_reaction_raw(
        &self,
        jid: &Jid,
        server_id: u64,
        reaction: &str,
    ) -> Result<(), String> {
        self.client
            .newsletter()
            .send_reaction_raw(jid, server_id, reaction)
            .await
            .map(|_| ())
            .map_err(map_newsletter_error)
    }
}

/// Owned inputs for one newsletter execution (mirrors
/// `groups::GroupDeps`).
#[derive(Clone)]
pub struct NewsletterDeps {
    pub db: SharedDb,
    pub link: Arc<dyn NewsletterLink>,
    pub sink: Arc<dyn EventSink>,
}

/// Hub-routed sink for the actor-spawned command tasks: completions and
/// failures surface exactly like actor-emitted domain events.
struct HubSink;

impl EventSink for HubSink {
    fn emit(&self, ev: DomainEvent) -> bool {
        hub().emit(ev)
    }
}

/// Parse and domain-check a newsletter JID before any link call.
fn parse_newsletter_jid(jid: &str) -> Result<Jid, String> {
    let jid = jid.trim();
    if !jid.ends_with("@newsletter") {
        return Err("not a newsletter JID".to_string());
    }
    jid.parse::<Jid>()
        .map_err(|_| "invalid newsletter JID".to_string())
}

fn role_str(role: &Option<NewsletterRole>) -> &'static str {
    match role {
        Some(NewsletterRole::Owner) => "owner",
        Some(NewsletterRole::Admin) => "admin",
        Some(NewsletterRole::Subscriber) => "subscriber",
        Some(NewsletterRole::Guest) => "guest",
        // Unknown future roles and absent roles both read as "no role
        // we can act on" (the enum is #[non_exhaustive]).
        _ => "",
    }
}

/// Crate metadata → cache row. `picture_id` carries the metadata
/// `picture_url` (a CDN direct path, the only picture handle the
/// facade exposes). The viewer role is optional in the crate parser:
/// when the server sent none, `role_fallback` stands in (join knows
/// the viewer is a subscriber, create knows the viewer is the owner,
/// update keeps the stored role) instead of storing `""` and locking
/// the legitimate owner out of the admin gate until a refresh.
fn row_from_metadata(m: &NewsletterMetadata, role_fallback: &str) -> NewsletterRow {
    NewsletterRow {
        jid: m.jid.to_string(),
        name: m.name.clone(),
        description: m.description.clone().unwrap_or_default(),
        invite_code: m.invite_code.clone(),
        subscribers: i64::try_from(m.subscriber_count).unwrap_or(i64::MAX),
        picture_id: m.picture_url.clone(),
        role: match &m.role {
            Some(_) => role_str(&m.role).to_string(),
            None => role_fallback.to_string(),
        },
    }
}

/// Persist one metadata snapshot: cache row plus its newsletter-kind
/// chat row (named from the metadata).
fn persist_metadata(conn: &rusqlite::Connection, m: &NewsletterMetadata, role_fallback: &str) {
    let row = row_from_metadata(m, role_fallback);
    newsletters::upsert_newsletter(conn, &row);
    newsletters::ensure_newsletter_chat(conn, &row.jid, &row.name);
}

/// A channel counts as known when a cache row or a chat row exists
/// (live pushes and history/react commands only serve known channels).
fn channel_known(conn: &rusqlite::Connection, jid: &str) -> bool {
    let canon = crate::store::chats::resolve_canonical(conn, jid);
    newsletters::get_newsletter(conn, &canon).is_some()
        || conn
            .query_row("SELECT 1 FROM chats WHERE jid = ?1", [&canon], |_| Ok(()))
            .is_ok()
}

/// Schedule one live-subscription renewal: sleep until shortly before
/// the server window expires, re-subscribe while the channel is still
/// known, and chain on success. Any failure (or leaving the channel)
/// stops the chain; a later follow/refresh/create re-subscribes anyway.
fn schedule_renewal(deps: &NewsletterDeps, jid: &str, window_secs: u64) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let db = deps.db.clone();
    let link = deps.link.clone();
    let jid = jid.to_string();
    handle.spawn(async move {
        // Renew a little early; clamp so a zero/garbage window can
        // never spin (and tests cancel the sleeper immediately).
        let wait = window_secs.saturating_sub(15).clamp(30, 3600);
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        let parsed = match parse_newsletter_jid(&jid) {
            Ok(p) => p,
            Err(_) => return,
        };
        let known = {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            channel_known(&conn, &jid)
        };
        if !known {
            return;
        }
        match link.subscribe_live_updates(&parsed).await {
            Ok(next) => {
                let deps = NewsletterDeps {
                    db,
                    link,
                    sink: Arc::new(HubSink),
                };
                schedule_renewal(&deps, &jid, next);
            }
            Err(e) => log::warn!("newsletter live renewal failed: {e}"),
        }
    });
}

/// Best-effort live subscription (failure only delays counter
/// refreshes; the operation that preceded it already landed).
async fn subscribe_best_effort(deps: &NewsletterDeps, parsed: &Jid) {
    match deps.link.subscribe_live_updates(parsed).await {
        Ok(window) => schedule_renewal(deps, &parsed.to_string(), window),
        Err(e) => log::warn!("newsletter live subscription failed: {e}"),
    }
}

fn emit_changed(deps: &NewsletterDeps, jid: &str) {
    deps.sink
        .emit(DomainEvent::Delta(ModelDelta::NewsletterChanged {
            jid: jid.to_string(),
        }));
}

/// Join a channel on the phone, persist its metadata, then subscribe
/// to live counter updates (best-effort: a failed subscription only
/// delays counter refreshes, the follow itself already landed).
pub async fn follow(deps: &NewsletterDeps, jid: &str) -> Result<(), String> {
    let parsed = parse_newsletter_jid(jid)?;
    let meta = deps.link.join(&parsed).await?;
    let jid = meta.jid.to_string();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        persist_metadata(&conn, &meta, "subscriber");
    }
    subscribe_best_effort(deps, &parsed).await;
    emit_changed(deps, &jid);
    Ok(())
}

/// Leave a channel on the phone, then drop every local trace (cache
/// row, chat row, timeline).
pub async fn leave(deps: &NewsletterDeps, jid: &str) -> Result<(), String> {
    let parsed = parse_newsletter_jid(jid)?;
    deps.link.leave(&parsed).await?;
    let jid = parsed.to_string();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        newsletters::delete_newsletter(&conn, &jid);
    }
    emit_changed(deps, &jid);
    Ok(())
}

/// Refresh the followed/owned set from the phone: upsert every listed
/// channel, re-subscribe live updates for each (so the live path
/// survives restarts), and sweep cache rows the server no longer
/// lists (left from another device, or deleted channels). An empty
/// server list never sweeps: a truncated answer must not erase local
/// history irrecoverably.
pub async fn refresh(deps: &NewsletterDeps) -> Result<(), String> {
    let list = deps.link.list_subscribed().await?;
    let mut changed: Vec<String> = Vec::new();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        for m in &list {
            persist_metadata(&conn, m, "");
            changed.push(m.jid.to_string());
        }
        if !list.is_empty() {
            let server: std::collections::HashSet<String> = changed.iter().cloned().collect();
            let mut swept: Vec<String> = Vec::new();
            for local in newsletters::list_newsletters(&conn) {
                if !server.contains(&local.jid) {
                    newsletters::delete_newsletter(&conn, &local.jid);
                    swept.push(local.jid);
                }
            }
            changed.extend(swept);
        }
    }
    for m in &list {
        subscribe_best_effort(deps, &m.jid).await;
    }
    for jid in changed {
        emit_changed(deps, &jid);
    }
    Ok(())
}

/// Fetch one channel's metadata from the phone and persist it.
pub async fn fetch_metadata(deps: &NewsletterDeps, jid: &str) -> Result<NewsletterRow, String> {
    let parsed = parse_newsletter_jid(jid)?;
    let meta = deps.link.get_metadata(&parsed).await?;
    let row = row_from_metadata(&meta, "");
    let jid = row.jid.clone();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        persist_metadata(&conn, &meta, "");
    }
    emit_changed(deps, &jid);
    Ok(row)
}

/// Create a channel the account owns; returns the new channel JID.
/// An empty (after trim) name is rejected before the link call.
pub async fn create(
    deps: &NewsletterDeps,
    name: &str,
    description: &str,
) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("newsletter name is empty".to_string());
    }
    let description = description.trim();
    let description = (!description.is_empty()).then_some(description);
    let meta = deps.link.create(name, description).await?;
    let jid = meta.jid.to_string();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        persist_metadata(&conn, &meta, "owner");
    }
    subscribe_best_effort(deps, &meta.jid).await;
    emit_changed(deps, &jid);
    Ok(jid)
}

/// Rename/redescribe an owned channel. Only channels whose stored
/// role (from metadata) is `owner`/`admin` may be edited; followers
/// are rejected before any link call.
pub async fn update(
    deps: &NewsletterDeps,
    jid: &str,
    name: &str,
    description: &str,
) -> Result<(), String> {
    let parsed = parse_newsletter_jid(jid)?;
    let stored_role = {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        let Some(row) = newsletters::get_newsletter(&conn, &parsed.to_string()) else {
            return Err("unknown newsletter".to_string());
        };
        if row.role != "owner" && row.role != "admin" {
            return Err("only newsletter admins can edit channel details".to_string());
        }
        row.role
    };
    let name = name.trim();
    let description = description.trim();
    if name.is_empty() && description.is_empty() {
        return Err("nothing to update".to_string());
    }
    let meta = deps
        .link
        .update(
            &parsed,
            (!name.is_empty()).then_some(name),
            (!description.is_empty()).then_some(description),
        )
        .await?;
    let jid = meta.jid.to_string();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        persist_metadata(&conn, &meta, &stored_role);
    }
    emit_changed(deps, &jid);
    Ok(())
}

/// History cursor for one page back from `before_ts_ms` (command
/// units are milliseconds, store `ts` is seconds): the newest server
/// id strictly older than the watermark, or `None` for a first page.
/// Live placeholders (`ts = 0`) are excluded: they satisfy every real
/// watermark and would pin the cursor to the newest page forever.
fn history_cursor(conn: &rusqlite::Connection, chat: &str, before_ts_ms: i64) -> Option<u64> {
    if before_ts_ms <= 0 {
        return None;
    }
    let canon = crate::store::chats::resolve_canonical(conn, chat);
    conn.query_row(
        "SELECT MAX(CAST(id AS INTEGER)) FROM messages
         WHERE chat = ?1 AND ts > 0 AND ts * 1000 < ?2",
        rusqlite::params![canon, before_ts_ms],
        |r| r.get::<_, Option<i64>>(0),
    )
    .ok()
    .flatten()
    .and_then(|v| u64::try_from(v).ok())
}

/// `(kind, body, content_blob)` for one history payload, reusing the
/// ordinary wa classifier so channel bubbles render like DM/group
/// ones. Media carries no local `media_id` (no CDN indexing here);
/// the caption is the body.
fn content_parts(content: MessageContent) -> (String, String, Option<Vec<u8>>) {
    match content {
        MessageContent::Text { body } => ("text".to_string(), body, None),
        MessageContent::Media { kind, caption, .. } => (kind, caption.unwrap_or_default(), None),
        MessageContent::Poll {
            question,
            options,
            message_secret,
        } => (
            "poll".to_string(),
            question,
            Some(match &message_secret {
                Some(secret) => rich::poll_blob_with_secret(&options, secret),
                None => rich::poll_blob(&options),
            }),
        ),
        MessageContent::Edited { content, .. } => content_parts(*content),
        _ => ("text".to_string(), String::new(), None),
    }
}

/// Upsert one history message under `(chat, server_id)`: fills a
/// live-update placeholder in place (body/kind/ts move), and advances
/// the chat row. Returns `true` when a row was written.
fn upsert_newsletter_message(
    conn: &rusqlite::Connection,
    chat_jid: &str,
    m: &NewsletterMessage,
) -> bool {
    let chat = crate::store::chats::resolve_canonical(conn, chat_jid);
    let id = m.server_id.to_string();
    let revoked = matches!(
        m.edit,
        EditAttribute::AdminRevoke | EditAttribute::SenderRevoke
    );
    let (kind, mut body, blob) = match m.message.as_ref() {
        Some(msg) => content_parts(wa_to_content(msg)),
        None => ("text".to_string(), String::new(), None),
    };
    if revoked {
        body.clear();
    }
    let ts = i64::try_from(m.timestamp).unwrap_or(i64::MAX);
    let edited_ts = m.last_edit_timestamp_ms.map(|ms| (ms / 1000) as i64);
    // A placeholder stored `from_me = false`; an own post must converge
    // on the same key instead of duplicating, so drop the mismatched
    // side first (the conflict target includes `from_me`).
    let _ = conn.execute(
        "DELETE FROM messages WHERE chat = ?1 AND id = ?2 AND from_me <> ?3",
        rusqlite::params![chat, id, m.is_sender],
    );
    let inserted = conn
        .execute(
            "INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body,
                content_blob, edited_ts, revoked, status)
             VALUES (?1, ?2, ?1, ?3, ?4, ?4, ?5, ?6, ?7, ?8, ?9, 'delivered')
             ON CONFLICT(chat, id, from_me, sender) DO UPDATE SET
               ts = excluded.ts,
               server_ts = excluded.server_ts,
               kind = excluded.kind,
               body = excluded.body,
               content_blob = excluded.content_blob,
               edited_ts = excluded.edited_ts,
               revoked = excluded.revoked",
            rusqlite::params![
                chat,
                id,
                m.is_sender,
                ts,
                kind,
                body,
                blob,
                edited_ts,
                revoked,
            ],
        )
        .map(|n| n == 1);
    if let Err(e) = &inserted {
        log::warn!("newsletter message upsert failed: {e}");
        return false;
    }
    // One statement: when the CASE reads the pre-update `last_ts` it
    // pins the newest row; when it reads the post-update (already
    // maxed) value it agrees, because `ts >= max(old, ts)` holds
    // exactly when `ts >= old`.
    let _ = conn.execute(
        "UPDATE chats SET last_ts = max(last_ts, ?2),
            last_msg_key = CASE WHEN ?2 >= last_ts THEN ?3 ELSE last_msg_key END
         WHERE jid = ?1",
        rusqlite::params![chat, ts, m.server_id.to_string()],
    );
    inserted.unwrap_or(false)
}

/// Fetch one history page from the phone and upsert every message.
/// `before_ts_ms = 0` fetches the newest page. Returns rows written.
pub async fn load_messages(
    deps: &NewsletterDeps,
    jid: &str,
    before_ts_ms: i64,
    count: i32,
) -> Result<usize, String> {
    let parsed = parse_newsletter_jid(jid)?;
    let count = if count <= 0 {
        50
    } else {
        count.min(100) as u32
    };
    let before = {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        if !channel_known(&conn, &parsed.to_string()) {
            return Err("unknown newsletter".to_string());
        }
        history_cursor(&conn, &parsed.to_string(), before_ts_ms)
    };
    let messages = deps.link.get_messages(&parsed, count, before).await?;
    let jid = parsed.to_string();
    let written = {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        newsletters::ensure_newsletter_chat(&conn, &jid, "");
        messages
            .iter()
            .filter(|m| upsert_newsletter_message(&conn, &jid, m))
            .count()
    };
    deps.sink
        .emit(DomainEvent::Delta(ModelDelta::NewsletterMessagesInserted {
            jid: jid.clone(),
            rows: written,
        }));
    Ok(written)
}

/// React to one channel message by server id. The send is the whole
/// local effect: aggregate counters refresh when the server pushes
/// them back as live updates.
pub async fn react(
    deps: &NewsletterDeps,
    jid: &str,
    msg_id: &str,
    emoji: &str,
) -> Result<(), String> {
    let parsed = parse_newsletter_jid(jid)?;
    let emoji = emoji.trim();
    if emoji.is_empty() {
        return Err("empty reaction".to_string());
    }
    let server_id: u64 = msg_id
        .trim()
        .parse()
        .map_err(|_| "newsletter reactions target a server message id".to_string())?;
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        if !channel_known(&conn, &parsed.to_string()) {
            return Err("unknown newsletter".to_string());
        }
    }
    deps.link.send_reaction_raw(&parsed, server_id, emoji).await
}

/// Handle one newsletter command. The actor dispatches synchronously,
/// so each command spawns its `[NewsletterLink]` execution on the
/// current runtime and the completion (delta or `Error`) rides the
/// hub; `Ok(None)` here only means "accepted", never "done".
pub fn handle_command(
    cmd: Command,
    link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    let Some(db) = store.clone() else {
        return Err(ErrorCode::Storage);
    };
    let link = link.clone();
    let handle = tokio::runtime::Handle::try_current().map_err(|_| ErrorCode::Link)?;
    handle.spawn(async move {
        let Some(newsletter_link) = link.newsletter_link().await else {
            hub().emit(DomainEvent::Error {
                code: ErrorCode::Link,
                message: "newsletters need a live link".to_string(),
            });
            return;
        };
        let deps = NewsletterDeps {
            db,
            link: newsletter_link,
            sink: Arc::new(HubSink),
        };
        let result: Result<(), String> = match cmd {
            Command::FollowNewsletter { jid, .. } => follow(&deps, &jid).await,
            Command::UnfollowNewsletter { jid } => leave(&deps, &jid).await,
            Command::RefreshNewsletters { .. } => refresh(&deps).await,
            Command::LoadNewsletterMessages {
                jid,
                before_ts_ms,
                count,
            } => load_messages(&deps, &jid, before_ts_ms, count)
                .await
                .map(|_| ()),
            Command::SendNewsletterReaction { jid, msg_id, emoji } => {
                react(&deps, &jid, &msg_id, &emoji).await
            }
            Command::CreateNewsletter {
                name, description, ..
            } => create(&deps, &name, &description).await.map(|_| ()),
            Command::UpdateNewsletter {
                jid,
                name,
                description,
                ..
            } => update(&deps, &jid, &name, &description).await,
            _ => Err("not a newsletter command".to_string()),
        };
        if let Err(e) = result {
            hub().emit(DomainEvent::Error {
                code: ErrorCode::Link,
                message: e,
            });
        }
    });
    Ok(None)
}

/// `NewsletterLiveUpdate` intake: counters-only pushes. Ensures the
/// channel chat row and one placeholder message row per named server
/// id (history fills bodies later), then reports the channel changed
/// so lists re-read preview/timestamp. Stray pushes for channels we
/// neither follow nor have a chat for are ignored.
pub fn on_newsletter_live_update(
    ev: &whatsapp_rust::types::events::NewsletterLiveUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let jid = ev.newsletter_jid.to_string();
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    let canon = crate::store::chats::resolve_canonical(&conn, &jid);
    if !channel_known(&conn, &canon) {
        return None;
    }
    newsletters::ensure_newsletter_chat(&conn, &canon, "");
    for m in &ev.messages {
        let id = m.server_id.to_string();
        let out = conn.execute(
            "INSERT INTO messages(chat, id, sender, from_me, ts, server_ts, kind, body, status)
             VALUES (?1, ?2, ?1, 0, 0, 0, 'text', '', 'delivered')
             ON CONFLICT(chat, id, from_me, sender) DO NOTHING",
            rusqlite::params![canon, id],
        );
        if let Err(e) = out {
            log::warn!("newsletter live placeholder failed: {e}");
        }
    }
    Some(ModelDelta::NewsletterChanged { jid })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::messages::{DomainEvent, EventSink};
    use std::sync::Mutex;
    use whatsapp_rust::wacore::types::events::{
        NewsletterLiveUpdate as LiveUpdate, NewsletterLiveUpdateMessage as LiveMsg,
        NewsletterLiveUpdateReaction as LiveReaction,
    };
    use whatsapp_rust::wacore::types::message::EditAttribute;
    use whatsapp_rust::{
        NewsletterMessage, NewsletterMessageType, NewsletterMetadata, NewsletterRole,
        NewsletterState, NewsletterVerification,
    };

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const JID: &str = "111@newsletter";

    fn meta(jid: &str, name: &str, role: NewsletterRole) -> NewsletterMetadata {
        NewsletterMetadata::builder()
            .jid(jid.parse().unwrap())
            .name(name.to_string())
            .description("desc".to_string())
            .subscriber_count(7)
            .verification(NewsletterVerification::Unverified)
            .state(NewsletterState::Active)
            .invite_code("code".to_string())
            .picture_url("/v/pic.enc".to_string())
            .role(role)
            .build()
    }

    fn text_msg(server_id: u64, ts: u64, body: &str) -> NewsletterMessage {
        let mut msg = whatsapp_rust::waproto::whatsapp::Message::default();
        msg.conversation = Some(body.to_string());
        NewsletterMessage::builder()
            .server_id(server_id)
            .timestamp(ts)
            .message_type(NewsletterMessageType::Text)
            .edit(EditAttribute::Empty)
            .is_sender(false)
            .is_wamo_sub(false)
            .message(msg)
            .build()
    }

    fn revoked_msg(server_id: u64, ts: u64) -> NewsletterMessage {
        NewsletterMessage::builder()
            .server_id(server_id)
            .timestamp(ts)
            .message_type(NewsletterMessageType::Text)
            .edit(EditAttribute::AdminRevoke)
            .is_sender(false)
            .is_wamo_sub(false)
            .build()
    }

    #[derive(Default)]
    struct VecSink {
        events: Mutex<Vec<DomainEvent>>,
    }

    impl EventSink for VecSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.events.lock().unwrap().push(ev);
            true
        }
    }

    /// Metadata without a viewer role (server omitted it).
    fn meta_no_role(jid: &str, name: &str) -> NewsletterMetadata {
        NewsletterMetadata::builder()
            .jid(jid.parse().unwrap())
            .name(name.to_string())
            .subscriber_count(7)
            .verification(NewsletterVerification::Unverified)
            .state(NewsletterState::Active)
            .build()
    }

    #[derive(Default)]
    struct FakeState {
        joined: Vec<String>,
        left: Vec<String>,
        created: Vec<(String, String)>,
        updated: Vec<(String, String, String)>,
        reactions: Vec<(String, u64, String)>,
        live_subscribed: Vec<String>,
        subscribed: Vec<NewsletterMetadata>,
        history: Vec<NewsletterMessage>,
        omit_role: bool,
        before_args: Vec<Option<u64>>,
        history_calls: usize,
    }

    struct FakeNewsletterLink {
        state: Mutex<FakeState>,
    }

    impl FakeNewsletterLink {
        fn new() -> Self {
            Self {
                state: Mutex::new(FakeState {
                    subscribed: vec![
                        meta(JID, "Daily", NewsletterRole::Subscriber),
                        meta("222@newsletter", "Owned", NewsletterRole::Owner),
                    ],
                    history: vec![text_msg(42, 1700, "hello"), revoked_msg(43, 1701)],
                    ..FakeState::default()
                }),
            }
        }
        fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
            self.state.lock().unwrap()
        }
    }

    #[async_trait::async_trait]
    impl NewsletterLink for FakeNewsletterLink {
        async fn list_subscribed(&self) -> Result<Vec<NewsletterMetadata>, String> {
            Ok(self.state().subscribed.clone())
        }
        async fn get_metadata(
            &self,
            jid: &whatsapp_rust::Jid,
        ) -> Result<NewsletterMetadata, String> {
            Ok(meta(&jid.to_string(), "Daily", NewsletterRole::Subscriber))
        }
        async fn join(&self, jid: &whatsapp_rust::Jid) -> Result<NewsletterMetadata, String> {
            self.state().joined.push(jid.to_string());
            Ok(if self.state().omit_role {
                meta_no_role(&jid.to_string(), "Daily")
            } else {
                meta(&jid.to_string(), "Daily", NewsletterRole::Subscriber)
            })
        }
        async fn leave(&self, jid: &whatsapp_rust::Jid) -> Result<(), String> {
            self.state().left.push(jid.to_string());
            Ok(())
        }
        async fn create(
            &self,
            name: &str,
            description: Option<&str>,
        ) -> Result<NewsletterMetadata, String> {
            self.state().created.push((
                name.to_string(),
                description.unwrap_or_default().to_string(),
            ));
            Ok(if self.state().omit_role {
                meta_no_role("999@newsletter", name)
            } else {
                meta("999@newsletter", name, NewsletterRole::Owner)
            })
        }
        async fn update(
            &self,
            jid: &whatsapp_rust::Jid,
            name: Option<&str>,
            description: Option<&str>,
        ) -> Result<NewsletterMetadata, String> {
            self.state().updated.push((
                jid.to_string(),
                name.unwrap_or_default().to_string(),
                description.unwrap_or_default().to_string(),
            ));
            Ok(meta(
                &jid.to_string(),
                name.unwrap_or("Daily"),
                NewsletterRole::Owner,
            ))
        }
        async fn subscribe_live_updates(&self, jid: &whatsapp_rust::Jid) -> Result<u64, String> {
            self.state().live_subscribed.push(jid.to_string());
            Ok(90)
        }
        async fn get_messages(
            &self,
            _jid: &whatsapp_rust::Jid,
            _count: u32,
            before: Option<u64>,
        ) -> Result<Vec<NewsletterMessage>, String> {
            let mut st = self.state();
            st.history_calls += 1;
            st.before_args.push(before);
            Ok(st.history.clone())
        }
        async fn send_reaction_raw(
            &self,
            jid: &whatsapp_rust::Jid,
            server_id: u64,
            reaction: &str,
        ) -> Result<(), String> {
            self.state()
                .reactions
                .push((jid.to_string(), server_id, reaction.to_string()));
            Ok(())
        }
    }

    fn open_deps(
        link: Arc<FakeNewsletterLink>,
    ) -> (tempfile::TempDir, NewsletterDeps, Arc<VecSink>) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let sink = Arc::new(VecSink::default());
        (
            dir,
            NewsletterDeps {
                db: Arc::new(Mutex::new(conn)),
                link,
                sink: sink.clone(),
            },
            sink,
        )
    }

    fn live_update(server_id: u64) -> LiveUpdate {
        LiveUpdate::builder()
            .newsletter_jid(JID.parse().unwrap())
            .messages(vec![
                LiveMsg::builder()
                    .server_id(server_id)
                    .reactions(vec![
                        LiveReaction::builder()
                            .code("👍".to_string())
                            .count(3)
                            .build(),
                    ])
                    .build(),
            ])
            .build()
    }

    #[tokio::test]
    async fn newsletter_join_live_leave_mock() {
        let fake = Arc::new(FakeNewsletterLink::new());
        let (_dir, deps, _sink) = open_deps(fake.clone());
        // A stray live push for a channel we do not know is ignored.
        assert_eq!(on_newsletter_live_update(&live_update(42), &deps.db), None);
        // Join persists metadata + a newsletter-kind chat and goes live.
        follow(&deps, JID).await.expect("follow");
        assert_eq!(fake.state().joined, vec![JID.to_string()]);
        assert_eq!(fake.state().live_subscribed, vec![JID.to_string()]);
        {
            let conn = deps.db.lock().unwrap();
            let row = crate::store::newsletters::get_newsletter(&conn, JID).expect("row");
            assert_eq!(row.role, "subscriber");
            assert_eq!(row.name, "Daily");
            let kind: String = conn
                .query_row("SELECT kind FROM chats WHERE jid = ?1", [JID], |r| r.get(0))
                .unwrap();
            assert_eq!(kind, "newsletter");
        }
        // A live counter update upserts a placeholder message row.
        let delta = on_newsletter_live_update(&live_update(42), &deps.db);
        assert_eq!(
            delta,
            Some(ModelDelta::NewsletterChanged {
                jid: JID.to_string()
            })
        );
        {
            let conn = deps.db.lock().unwrap();
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM messages WHERE chat = ?1 AND id = '42'",
                    [JID],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1);
        }
        // Leave removes every trace.
        leave(&deps, JID).await.expect("leave");
        assert_eq!(fake.state().left, vec![JID.to_string()]);
        let conn = deps.db.lock().unwrap();
        assert!(crate::store::newsletters::get_newsletter(&conn, JID).is_none());
        let (chats, msgs): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM chats WHERE jid = ?1),
                        (SELECT COUNT(*) FROM messages WHERE chat = ?1)",
                [JID],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((chats, msgs), (0, 0));
    }

    #[tokio::test]
    async fn newsletter_metadata_persists() {
        let fake = Arc::new(FakeNewsletterLink::new());
        let (_dir, deps, _sink) = open_deps(fake.clone());
        refresh(&deps).await.expect("refresh");
        {
            let conn = deps.db.lock().unwrap();
            let all = crate::store::newsletters::list_newsletters(&conn);
            assert_eq!(all.len(), 2);
            let daily = all.iter().find(|r| r.jid == JID).expect("daily row");
            assert_eq!(daily.name, "Daily");
            assert_eq!(daily.description, "desc");
            assert_eq!(daily.subscribers, 7);
            assert_eq!(daily.invite_code.as_deref(), Some("code"));
            assert_eq!(daily.picture_id.as_deref(), Some("/v/pic.enc"));
            assert_eq!(daily.role, "subscriber");
            let owned = all
                .iter()
                .find(|r| r.jid == "222@newsletter")
                .expect("owned row");
            assert_eq!(owned.role, "owner");
        }
        // Refresh re-subscribes live updates for every listed channel,
        // so the live path survives restarts (follow alone is not enough).
        assert_eq!(
            fake.state().live_subscribed,
            vec![JID.to_string(), "222@newsletter".to_string()]
        );
        // Single-channel metadata fetch persists the same shape.
        let fetched = fetch_metadata(&deps, "333@newsletter")
            .await
            .expect("fetch");
        assert_eq!(fetched.jid, "333@newsletter");
        assert_eq!(fetched.role, "subscriber");
        assert_eq!(fetched.subscribers, 7);
        // An empty server list never sweeps local history away.
        fake.state().subscribed.clear();
        refresh(&deps).await.expect("refresh empty");
        {
            let conn = deps.db.lock().unwrap();
            assert_eq!(crate::store::newsletters::list_newsletters(&conn).len(), 3);
        }
        // A later refresh sweeps channels the server no longer lists.
        fake.state()
            .subscribed
            .push(meta(JID, "Daily", NewsletterRole::Subscriber));
        refresh(&deps).await.expect("refresh 2");
        let conn = deps.db.lock().unwrap();
        let all = crate::store::newsletters::list_newsletters(&conn);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].jid, JID);
    }

    #[tokio::test]
    async fn newsletter_reaction_mock() {
        let fake = Arc::new(FakeNewsletterLink::new());
        let (_dir, deps, _sink) = open_deps(fake.clone());
        // Unknown channels are rejected before the link (react + load).
        assert!(react(&deps, "404@newsletter", "42", "👍").await.is_err());
        assert!(load_messages(&deps, "404@newsletter", 0, 50).await.is_err());
        assert!(fake.state().reactions.is_empty());
        assert_eq!(fake.state().history_calls, 0);
        follow(&deps, JID).await.expect("follow");
        react(&deps, JID, "42", "👍").await.expect("react");
        assert_eq!(
            fake.state().reactions,
            vec![(JID.to_string(), 42, "👍".to_string())]
        );
        // A non-server-id target and an empty emoji never reach the link.
        assert!(react(&deps, JID, "not-a-server-id", "👍").await.is_err());
        assert!(react(&deps, JID, "42", "  ").await.is_err());
        assert_eq!(fake.state().reactions.len(), 1);
    }

    #[tokio::test]
    async fn load_messages_fills_placeholders_and_marks_revoked() {
        let fake = Arc::new(FakeNewsletterLink::new());
        let (_dir, deps, sink) = open_deps(fake.clone());
        follow(&deps, JID).await.expect("follow");
        let _ = on_newsletter_live_update(&live_update(42), &deps.db);
        let rows = load_messages(&deps, JID, 0, 50).await.expect("load");
        assert_eq!(rows, 2);
        let conn = deps.db.lock().unwrap();
        let (body, ts): (String, i64) = conn
            .query_row(
                "SELECT body, ts FROM messages WHERE chat = ?1 AND id = '42'",
                [JID],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(body, "hello");
        assert_eq!(ts, 1700);
        let revoked: i64 = conn
            .query_row(
                "SELECT revoked FROM messages WHERE chat = ?1 AND id = '43'",
                [JID],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(revoked, 1);
        let last_ts: i64 = conn
            .query_row("SELECT last_ts FROM chats WHERE jid = ?1", [JID], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(last_ts, 1701);
        drop(conn);
        assert!(sink.events.lock().unwrap().iter().any(|ev| matches!(
            ev,
            DomainEvent::Delta(ModelDelta::NewsletterMessagesInserted { jid, rows: 2 }) if jid == JID
        )));
    }

    #[tokio::test]
    async fn create_and_update_gate_on_admin_role() {
        let fake = Arc::new(FakeNewsletterLink::new());
        let (_dir, deps, _sink) = open_deps(fake.clone());
        // Create validates before the link and persists the owned channel.
        assert!(create(&deps, "  ", "").await.is_err());
        assert!(fake.state().created.is_empty());
        let jid = create(&deps, "My Channel", "about").await.expect("create");
        assert_eq!(jid, "999@newsletter");
        {
            let conn = deps.db.lock().unwrap();
            let row = crate::store::newsletters::get_newsletter(&conn, &jid).expect("row");
            assert_eq!(row.role, "owner");
        }
        // Update is admin-only: a follower row is rejected pre-link.
        {
            let conn = deps.db.lock().unwrap();
            crate::store::newsletters::upsert_newsletter(
                &conn,
                &crate::store::newsletters::NewsletterRow {
                    jid: JID.into(),
                    name: "Daily".into(),
                    description: String::new(),
                    invite_code: None,
                    subscribers: 0,
                    picture_id: None,
                    role: "subscriber".into(),
                },
            );
        }
        assert!(update(&deps, JID, "Renamed", "").await.is_err());
        assert!(
            update(&deps, "404@newsletter", "Renamed", "")
                .await
                .is_err()
        );
        assert!(fake.state().updated.is_empty());
        // Promote the stored row to owner: the same update now goes through.
        {
            let conn = deps.db.lock().unwrap();
            crate::store::newsletters::upsert_newsletter(
                &conn,
                &crate::store::newsletters::NewsletterRow {
                    jid: JID.into(),
                    name: "Daily".into(),
                    description: String::new(),
                    invite_code: None,
                    subscribers: 0,
                    picture_id: None,
                    role: "owner".into(),
                },
            );
        }
        // An all-empty update changes nothing and must not reach the link.
        assert!(update(&deps, JID, "  ", " ").await.is_err());
        update(&deps, JID, "Renamed", "fresh")
            .await
            .expect("update");
        assert_eq!(
            fake.state().updated,
            vec![(JID.to_string(), "Renamed".to_string(), "fresh".to_string())]
        );
        // Create goes live for the new owned channel too.
        assert!(
            fake.state()
                .live_subscribed
                .contains(&"999@newsletter".to_string())
        );
        let conn = deps.db.lock().unwrap();
        assert_eq!(
            crate::store::newsletters::get_newsletter(&conn, JID)
                .expect("row")
                .name,
            "Renamed"
        );
    }

    #[tokio::test]
    async fn pagination_cursor_ignores_live_placeholders() {
        let fake = Arc::new(FakeNewsletterLink::new());
        let (_dir, deps, _sink) = open_deps(fake.clone());
        follow(&deps, JID).await.expect("follow");
        // Newest server id arrives live only (ts=0 placeholder).
        let _ = on_newsletter_live_update(&live_update(999), &deps.db);
        load_messages(&deps, JID, 0, 50).await.expect("load newest");
        // Page back from just after the 1700s message: the cursor must
        // be that message's server id, never the ts=0 placeholder's.
        load_messages(&deps, JID, 1_701_000, 50)
            .await
            .expect("load older");
        assert_eq!(fake.state().before_args, vec![None, Some(42)]);
    }

    #[tokio::test]
    async fn create_without_role_in_response_defaults_owner() {
        let fake = Arc::new(FakeNewsletterLink::new());
        fake.state().omit_role = true;
        let (_dir, deps, _sink) = open_deps(fake.clone());
        let jid = create(&deps, "Mine", "").await.expect("create");
        {
            let conn = deps.db.lock().unwrap();
            let row = crate::store::newsletters::get_newsletter(&conn, &jid).expect("row");
            assert_eq!(row.role, "owner");
        }
        // The admin gate therefore accepts the legitimate owner at once.
        update(&deps, &jid, "Mine II", "").await.expect("update");
        // Same default on join: subscriber, not "".
        follow(&deps, JID).await.expect("follow");
        let conn = deps.db.lock().unwrap();
        assert_eq!(
            crate::store::newsletters::get_newsletter(&conn, JID)
                .expect("row")
                .role,
            "subscriber"
        );
    }

    /// Minimal `LinkDriver` serving the fake newsletter facade.
    struct FakeDriver {
        nl: Arc<FakeNewsletterLink>,
    }

    #[async_trait::async_trait]
    impl LinkDriver for FakeDriver {
        async fn start(
            &self,
            _paths: &crate::backend::accounts::AccountPaths,
            _key: &crate::backend::keystore::DbKey,
            _mode: Option<crate::backend::messages::PairMode>,
            _events: tokio::sync::mpsc::UnboundedSender<DomainEvent>,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn fetch_history(
            &self,
            _chat: String,
            _oldest_msg_id: String,
            _from_me: bool,
            _ts_ms: i64,
            _count: i32,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn logout(&self) -> Result<(), String> {
            Ok(())
        }
        async fn stop(&self) {}
        async fn newsletter_link(&self) -> Option<Arc<dyn NewsletterLink>> {
            let nl: Arc<dyn NewsletterLink> = self.nl.clone();
            Some(nl)
        }
    }

    #[tokio::test]
    async fn handle_command_follow_spawns_and_persists() {
        let fake = Arc::new(FakeNewsletterLink::new());
        let driver: Arc<dyn LinkDriver> = Arc::new(FakeDriver { nl: fake.clone() });
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let db: SharedDb = Arc::new(Mutex::new(conn));
        let accepted = handle_command(
            Command::FollowNewsletter {
                req_id: 7,
                jid: JID.to_string(),
            },
            &driver,
            &Some(db.clone()),
        );
        assert!(matches!(accepted, Ok(None)));
        // The spawned execution lands asynchronously on the same runtime.
        let mut persisted = false;
        for _ in 0..200 {
            {
                let conn = db.lock().unwrap();
                persisted = crate::store::newsletters::get_newsletter(&conn, JID).is_some();
            }
            if persisted {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(persisted, "spawned follow never persisted");
        assert_eq!(fake.state().joined, vec![JID.to_string()]);
    }
}
