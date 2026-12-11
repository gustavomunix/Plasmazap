// SPDX-License-Identifier: GPL-3.0-or-later
//! Status backend (Task 23, P5-1): posting/revoking own statuses, the
//! `status@broadcast` intake translation, and the crate-event intake
//! (`StatusPrivacyUpdate` audience persistence, `UserStatusMuteUpdate`
//! mutes).
//!
//! Live posting goes through [`StatusLink`] (faked in tests, [`ClientStatusLink`]
//! over `Client::status()` in production), mirroring `send::SendLink`: the
//! actor's async dispatch (`run_status_command` via `LinkDriver::status_link`)
//! drives it whenever a link is live. The sync Task-22 shim
//! ([`handle_command`]) remains the offline fallback — local persists for
//! mute/privacy, explicit `Unsupported` for post/revoke. Incoming statuses
//! ride ordinary `MessageReceived` traffic (`status@broadcast`):
//! [`translate_status_message`] + [`intake_status_messages`] fold them into
//! `store::status` from the actor's intake.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use rusqlite::Connection;
use whatsapp_rust::client::Client;
use whatsapp_rust::download::MediaType;
use whatsapp_rust::upload::UploadOptions;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{Jid, MessageId, StatusPrivacySetting, StatusSendOptions};

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta, ReceivedMessage, ReceivedOp};
use crate::store::status::{self, StatusRow};

/// Broadcast JID every status (own and peers') arrives under.
pub const STATUS_BROADCAST_JID: &str = "status@broadcast";

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Map a wire privacy string to the crate stanza setting. Only the three
/// protocol modes exist (`contacts`/`allowlist`/`denylist`); every other
/// persisted mode (`close_friends`, custom lists, unknown numerics) rides
/// the `contacts` stanza value while the recipient list carries the real
/// audience (see [`resolve_recipients`]).
pub fn privacy_from_str(privacy: &str) -> StatusPrivacySetting {
    match privacy.trim() {
        "allowlist" => StatusPrivacySetting::AllowList,
        "denylist" => StatusPrivacySetting::DenyList,
        _ => StatusPrivacySetting::Contacts,
    }
}

/// Whether `privacy` is a mode this client persists/accepts.
pub fn valid_privacy(privacy: &str) -> bool {
    matches!(
        privacy.trim(),
        "contacts" | "allowlist" | "denylist" | "close_friends" | "custom_list"
    ) || privacy.trim().starts_with("unknown_")
}

/// Map the QML font index (proto `FontType` numbers) to the crate enum;
/// unknown indexes fall back to `SYSTEM` instead of being dropped.
pub fn font_from_int(font: i32) -> wa::message::extended_text_message::FontType {
    use wa::message::extended_text_message::FontType;
    match font {
        1 => FontType::SYSTEM_TEXT,
        2 => FontType::FB_SCRIPT,
        6 => FontType::SYSTEM_BOLD,
        7 => FontType::MORNINGBREEZE_REGULAR,
        8 => FontType::CALISTOGA_REGULAR,
        9 => FontType::EXO2_EXTRABOLD,
        10 => FontType::COURIERPRIME_BOLD,
        _ => FontType::SYSTEM,
    }
}

/// Transport behind status posting: faked in tests, [`ClientStatusLink`]
/// live. Verified against pinned whatsapp-rust v0.8.0
/// `src/features/status.rs` (`send_text:131`, `send_image:160`,
/// `send_video:186`, `revoke:231`) and `set_user_status_mute`
/// (`src/features/chat_actions.rs:782`). Recipients stay explicit: the
/// crate never infers an audience from the privacy mode.
#[async_trait]
pub trait StatusLink: Send + Sync {
    async fn post_text(
        &self,
        body: &str,
        background_argb: u32,
        font: i32,
        privacy: &str,
        recipients: Vec<String>,
    ) -> Result<String, String>;
    async fn post_image(
        &self,
        data: Vec<u8>,
        thumbnail: Vec<u8>,
        caption: &str,
        privacy: &str,
        recipients: Vec<String>,
    ) -> Result<String, String>;
    async fn post_video(
        &self,
        data: Vec<u8>,
        thumbnail: Vec<u8>,
        duration_secs: u32,
        caption: &str,
        privacy: &str,
        recipients: Vec<String>,
    ) -> Result<String, String>;
    /// Revoke `status_id`; `recipients` must be the same set used at post
    /// time (the revoke is encrypted to those devices).
    async fn revoke(
        &self,
        status_id: &str,
        privacy: &str,
        recipients: Vec<String>,
    ) -> Result<(), String>;
    async fn set_mute(&self, jid: &str, muted: bool) -> Result<(), String>;
}

/// Offline [`StatusLink`]: every call fails plainly (ids/strings only —
/// never bodies, keys or recipient lists).
pub struct NoStatusLink;

#[async_trait]
impl StatusLink for NoStatusLink {
    async fn post_text(
        &self,
        _body: &str,
        _bg: u32,
        _font: i32,
        _privacy: &str,
        _recipients: Vec<String>,
    ) -> Result<String, String> {
        Err("not connected".into())
    }
    async fn post_image(
        &self,
        _data: Vec<u8>,
        _thumb: Vec<u8>,
        _caption: &str,
        _privacy: &str,
        _recipients: Vec<String>,
    ) -> Result<String, String> {
        Err("not connected".into())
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
        Err("not connected".into())
    }
    async fn revoke(
        &self,
        _status_id: &str,
        _privacy: &str,
        _recipients: Vec<String>,
    ) -> Result<(), String> {
        Err("not connected".into())
    }
    async fn set_mute(&self, _jid: &str, _muted: bool) -> Result<(), String> {
        Err("not connected".into())
    }
}

/// Live [`StatusLink`] over `whatsapp_rust::client::Client`.
pub struct ClientStatusLink {
    client: Arc<Client>,
}

impl ClientStatusLink {
    pub fn new(client: Arc<Client>) -> Self {
        Self { client }
    }

    fn parse_recipients(recipients: &[String]) -> Result<Vec<Jid>, String> {
        let mut out = Vec::new();
        for r in recipients {
            if let Ok(jid) = r.parse::<Jid>() {
                out.push(jid);
            }
        }
        if out.is_empty() {
            return Err("no recipients".into());
        }
        Ok(out)
    }

    fn options(privacy: &str) -> StatusSendOptions {
        StatusSendOptions::default().with_privacy(privacy_from_str(privacy))
    }
}

#[async_trait]
impl StatusLink for ClientStatusLink {
    async fn post_text(
        &self,
        body: &str,
        background_argb: u32,
        font: i32,
        privacy: &str,
        recipients: Vec<String>,
    ) -> Result<String, String> {
        let jids = Self::parse_recipients(&recipients)?;
        self.client
            .status()
            .send_text(
                body,
                background_argb,
                font_from_int(font),
                &jids,
                Self::options(privacy),
            )
            .await
            .map(|r| r.message_id.to_string())
            .map_err(|e| e.to_string())
    }

    async fn post_image(
        &self,
        data: Vec<u8>,
        thumbnail: Vec<u8>,
        caption: &str,
        privacy: &str,
        recipients: Vec<String>,
    ) -> Result<String, String> {
        let jids = Self::parse_recipients(&recipients)?;
        let upload = self
            .client
            .upload(data, MediaType::Image, UploadOptions::default())
            .await
            .map_err(|e| e.to_string())?;
        let caption = (!caption.trim().is_empty()).then_some(caption);
        self.client
            .status()
            .send_image(upload, thumbnail, caption, &jids, Self::options(privacy))
            .await
            .map(|r| r.message_id.to_string())
            .map_err(|e| e.to_string())
    }

    async fn post_video(
        &self,
        data: Vec<u8>,
        thumbnail: Vec<u8>,
        duration_secs: u32,
        caption: &str,
        privacy: &str,
        recipients: Vec<String>,
    ) -> Result<String, String> {
        let jids = Self::parse_recipients(&recipients)?;
        let upload = self
            .client
            .upload(data, MediaType::Video, UploadOptions::default())
            .await
            .map_err(|e| e.to_string())?;
        let caption = (!caption.trim().is_empty()).then_some(caption);
        self.client
            .status()
            .send_video(
                upload,
                thumbnail,
                duration_secs,
                caption,
                &jids,
                Self::options(privacy),
            )
            .await
            .map(|r| r.message_id.to_string())
            .map_err(|e| e.to_string())
    }

    async fn revoke(
        &self,
        status_id: &str,
        privacy: &str,
        recipients: Vec<String>,
    ) -> Result<(), String> {
        let jids = Self::parse_recipients(&recipients)?;
        let id = MessageId::new(status_id).map_err(|e| e.to_string())?;
        self.client
            .status()
            .revoke(id, &jids, Self::options(privacy))
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn set_mute(&self, jid: &str, muted: bool) -> Result<(), String> {
        let parsed: Jid = jid.parse::<Jid>().map_err(|e| e.to_string())?;
        self.client
            .chat_actions()
            .set_user_status_mute(&parsed, muted)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Translate one inbound message to a status row: only fresh inserts on
/// `status@broadcast` become rows. Expired (>24h) traffic and
/// edits/revokes/reactions return `None` (revokes apply through
/// [`intake_status_messages`] → `store::status::revoke_status`).
pub fn translate_status_message(m: &ReceivedMessage) -> Option<StatusRow> {
    if m.chat != STATUS_BROADCAST_JID || m.op != ReceivedOp::Insert {
        return None;
    }
    status_row_from_parts(
        &m.msg_id,
        &m.sender,
        m.ts,
        &m.kind,
        &m.body,
        m.media_id.clone(),
    )
}

/// Same translation for the durability-hook seam, which classifies crate
/// traffic into store `MessageRow`s (`IntakeOutcome::Insert`) rather than
/// `ReceivedMessage`s: only fresh, unexpired broadcast rows become
/// status rows.
pub fn translate_status_row(row: &crate::store::messages::MessageRow) -> Option<StatusRow> {
    if row.chat != STATUS_BROADCAST_JID {
        return None;
    }
    status_row_from_parts(
        &row.id,
        &row.sender,
        row.ts,
        &row.kind,
        &row.body,
        row.media_id.clone(),
    )
}

fn status_row_from_parts(
    status_id: &str,
    sender_jid: &str,
    ts_secs: i64,
    kind: &str,
    body: &str,
    media_id: Option<String>,
) -> Option<StatusRow> {
    let ts_ms = ts_secs.checked_mul(1000)?;
    if status::is_expired(ts_ms, now_ms()) {
        return None;
    }
    Some(StatusRow {
        status_id: status_id.to_string(),
        sender_jid: sender_jid.to_string(),
        ts_ms,
        kind: if kind.is_empty() {
            "text".to_string()
        } else {
            kind.to_string()
        },
        body: body.to_string(),
        media_id,
        privacy: String::new(),
        revoked: false,
        expired: false,
        seen: false,
        recipients: Vec::new(),
        background_argb: 0,
        font: 0,
    })
}

/// Fold a received batch's status traffic into the store, returning the
/// senders whose rows changed (for `StatusChanged` deltas).
pub fn intake_status_messages(conn: &Connection, messages: &[ReceivedMessage]) -> Vec<String> {
    let mut changed: Vec<String> = Vec::new();
    let note = |sender: &str, changed: &mut Vec<String>| {
        if !sender.is_empty() && !changed.iter().any(|s| s == sender) {
            changed.push(sender.to_string());
        }
    };
    for m in messages {
        if m.chat != STATUS_BROADCAST_JID {
            continue;
        }
        match &m.op {
            ReceivedOp::Revoke { target_id } => {
                if status::revoke_status(conn, target_id) {
                    note(&m.sender, &mut changed);
                }
            }
            ReceivedOp::Insert => {
                if let Some(row) = translate_status_message(m) {
                    let (status_id, sender) = (row.status_id.clone(), row.sender_jid.clone());
                    // A replayed insert of an already-revoked status writes
                    // successfully but changes nothing visible: don't note it.
                    let still_revoked =
                        status::get_status(conn, &status_id).is_some_and(|stored| stored.revoked);
                    if !still_revoked && status::upsert_status(conn, &row) {
                        note(&sender, &mut changed);
                    }
                }
            }
            _ => {}
        }
    }
    changed
}

/// Explicit recipient list for a post under `privacy` (empty means use
/// the persisted audience mode). Fails closed: only `contacts` resolves
/// to the DM+contacts pool; `allowlist`/`denylist`/`custom_list` reuse
/// the persisted user list ONLY when it was persisted for that same mode
/// (never reinterpreted under a different mode's semantics); every other
/// mode (`close_friends`, `unknown_<n>`, …) resolves to nobody, which the
/// caller surfaces as an error — an unknown audience is never widened to
/// all contacts. Never logs the resulting JIDs.
pub fn resolve_recipients(conn: &Connection, privacy: &str, own_jids: &[String]) -> Vec<String> {
    let (persisted_mode, persisted_users) = status::audience(conn);
    let explicit = privacy.trim();
    let mode = if explicit.is_empty() {
        persisted_mode.as_str()
    } else {
        explicit
    };
    let own: std::collections::HashSet<String> = own_jids
        .iter()
        .map(|j| crate::store::chats::resolve_canonical(conn, j))
        .collect();
    let canon = |jid: &str| crate::store::chats::resolve_canonical(conn, jid);
    // List-backed modes: the persisted list only ever means what it was
    // persisted for. `custom_list` persists the selected list's members
    // (see `on_status_privacy_update`), so it resolves the same way.
    if matches!(mode, "allowlist" | "custom_list") {
        if persisted_mode != mode {
            return Vec::new();
        }
        let mut out: Vec<String> = persisted_users
            .iter()
            .map(|u| canon(u))
            .filter(|u| !own.contains(u) && u != STATUS_BROADCAST_JID)
            .collect();
        out.sort();
        out.dedup();
        return out;
    }
    if mode != "contacts" && mode != "denylist" {
        return Vec::new();
    }
    if mode == "denylist" && persisted_mode != "denylist" {
        // The persisted list was written for another mode; subtracting it
        // would silently reinterpret it. Fail closed instead.
        return Vec::new();
    }
    let mut pool: Vec<String> = Vec::new();
    let push = |jid: &str, pool: &mut Vec<String>| {
        let c = canon(jid);
        if !own.contains(&c) && c != STATUS_BROADCAST_JID && !pool.contains(&c) {
            pool.push(c);
        }
    };
    if let Ok(mut stmt) = conn.prepare("SELECT jid FROM chats WHERE kind = 'dm'")
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        for row in rows.flatten() {
            let jid = row;
            push(&jid, &mut pool);
        }
    }
    if let Ok(mut stmt) = conn.prepare("SELECT jid FROM contacts")
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        for row in rows.flatten() {
            let jid = row;
            push(&jid, &mut pool);
        }
    }
    if mode == "denylist" {
        let denied: std::collections::HashSet<String> =
            persisted_users.iter().map(|u| canon(u)).collect();
        pool.retain(|u| !denied.contains(u));
    }
    pool.sort();
    pool
}

/// Owned inputs for the async status handler (mirrors `send::SendDeps`).
pub struct StatusDeps {
    pub db: SharedDb,
    pub link: Arc<dyn StatusLink>,
    /// Own PN JID stamped as `sender_jid` on posted rows.
    pub own_jid: String,
    /// Account key for decrypting the local media cache, when wired.
    pub file_key: Option<[u8; 32]>,
    /// Account media dir holding the encrypted cache files, when wired.
    pub media_dir: Option<PathBuf>,
}

fn lock(db: &SharedDb) -> std::sync::MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|e| e.into_inner())
}

fn own_jids(deps: &StatusDeps, conn: &Connection) -> Vec<String> {
    let mut out = status::own_jids(conn);
    if !deps.own_jid.is_empty() && !out.contains(&deps.own_jid) {
        out.push(deps.own_jid.clone());
    }
    out
}

/// Plaintext bytes + thumbnail + duration for a status media post. Reads
/// the encrypted cache when key+dir are wired, else the indexed
/// `local_path` verbatim (plain files in tests and upload flows that
/// index originals). Storage failures map to `Storage`, never panic.
/// Thumbnails come from the indexed `thumb_blob`, regenerated for images
/// when absent; video bytes cannot be thumbnailed here (no frame
/// extraction), so a video without a stored thumbnail posts with an
/// empty one until the media pipeline supplies it.
fn media_payload(
    deps: &StatusDeps,
    conn: &Connection,
    media_id: &str,
) -> Result<(Vec<u8>, Vec<u8>, u32), ErrorCode> {
    let row = crate::store::media::get_media(conn, media_id).ok_or(ErrorCode::Storage)?;
    let bytes = if let (Some(key), Some(dir)) = (deps.file_key.as_ref(), deps.media_dir.as_ref()) {
        crate::store::media::load_media_file(dir, key, media_id).map_err(|_| ErrorCode::Storage)?
    } else if let Some(path) = row.local_path.as_deref().filter(|p| !p.is_empty()) {
        std::fs::read(path).map_err(|_| ErrorCode::Storage)?
    } else {
        return Err(ErrorCode::Storage);
    };
    let thumb = match row.thumb_blob.clone().filter(|t| !t.is_empty()) {
        Some(t) => t,
        None => crate::store::media::make_thumbnail_jpeg(&bytes).unwrap_or_default(),
    };
    let duration = u32::try_from(row.duration.unwrap_or(0).max(0)).unwrap_or(0);
    Ok((bytes, thumb, duration))
}

fn effective_privacy(conn: &Connection, privacy: &str) -> String {
    if privacy.trim().is_empty() {
        status::audience(conn).0
    } else {
        privacy.trim().to_string()
    }
}

/// Run one status command against the link + store. Post success persists
/// the own row under the server id; revoke flips the stored flag only
/// after the link accepts. Link failures map to `ErrorCode::Link` (the
/// actor surfaces them on `StatusPosted`); invalid input to `Internal`.
pub async fn run_status_command(
    deps: &StatusDeps,
    cmd: Command,
) -> Result<Option<ModelDelta>, ErrorCode> {
    match cmd {
        Command::PostStatusText {
            req_id,
            body,
            background_argb,
            font,
            privacy,
        } => {
            if body.trim().is_empty() {
                return Err(ErrorCode::Internal);
            }
            let (effective, recipients) = {
                let conn = lock(&deps.db);
                let effective = effective_privacy(&conn, &privacy);
                let recipients = resolve_recipients(&conn, &effective, &own_jids(deps, &conn));
                (effective, recipients)
            };
            if recipients.is_empty() {
                return Err(ErrorCode::Link);
            }
            let stored_recipients = recipients.clone();
            let status_id = deps
                .link
                .post_text(&body, background_argb, font, &effective, recipients)
                .await
                .map_err(|_| ErrorCode::Link)?;
            {
                let conn = lock(&deps.db);
                status::upsert_status(
                    &conn,
                    &StatusRow {
                        status_id: status_id.clone(),
                        sender_jid: deps.own_jid.clone(),
                        ts_ms: now_ms(),
                        kind: "text".into(),
                        body,
                        media_id: None,
                        privacy: effective,
                        revoked: false,
                        expired: false,
                        seen: false,
                        recipients: stored_recipients,
                        background_argb,
                        font,
                    },
                );
            }
            Ok(Some(ModelDelta::StatusPosted {
                req_id,
                status_id: Some(status_id),
                error: None,
            }))
        }
        Command::PostStatusImage {
            req_id,
            media_id,
            caption,
            privacy,
        } => {
            let (effective, recipients, payload) = {
                let conn = lock(&deps.db);
                let effective = effective_privacy(&conn, &privacy);
                let recipients = resolve_recipients(&conn, &effective, &own_jids(deps, &conn));
                let payload = media_payload(deps, &conn, &media_id)?;
                (effective, recipients, payload)
            };
            if recipients.is_empty() {
                return Err(ErrorCode::Link);
            }
            let (data, thumb, _duration) = payload;
            let stored_recipients = recipients.clone();
            let status_id = deps
                .link
                .post_image(data, thumb, &caption, &effective, recipients)
                .await
                .map_err(|_| ErrorCode::Link)?;
            {
                let conn = lock(&deps.db);
                status::upsert_status(
                    &conn,
                    &StatusRow {
                        status_id: status_id.clone(),
                        sender_jid: deps.own_jid.clone(),
                        ts_ms: now_ms(),
                        kind: "image".into(),
                        body: caption,
                        media_id: Some(media_id),
                        privacy: effective,
                        revoked: false,
                        expired: false,
                        seen: false,
                        recipients: stored_recipients,
                        ..Default::default()
                    },
                );
            }
            Ok(Some(ModelDelta::StatusPosted {
                req_id,
                status_id: Some(status_id),
                error: None,
            }))
        }
        Command::PostStatusVideo {
            req_id,
            media_id,
            caption,
            privacy,
        } => {
            let (effective, recipients, payload) = {
                let conn = lock(&deps.db);
                let effective = effective_privacy(&conn, &privacy);
                let recipients = resolve_recipients(&conn, &effective, &own_jids(deps, &conn));
                let payload = media_payload(deps, &conn, &media_id)?;
                (effective, recipients, payload)
            };
            if recipients.is_empty() {
                return Err(ErrorCode::Link);
            }
            let (data, thumb, duration) = payload;
            let stored_recipients = recipients.clone();
            let status_id = deps
                .link
                .post_video(data, thumb, duration, &caption, &effective, recipients)
                .await
                .map_err(|_| ErrorCode::Link)?;
            {
                let conn = lock(&deps.db);
                status::upsert_status(
                    &conn,
                    &StatusRow {
                        status_id: status_id.clone(),
                        sender_jid: deps.own_jid.clone(),
                        ts_ms: now_ms(),
                        kind: "video".into(),
                        body: caption,
                        media_id: Some(media_id),
                        privacy: effective,
                        revoked: false,
                        expired: false,
                        seen: false,
                        recipients: stored_recipients,
                        ..Default::default()
                    },
                );
            }
            Ok(Some(ModelDelta::StatusPosted {
                req_id,
                status_id: Some(status_id),
                error: None,
            }))
        }
        Command::RevokeStatus { req_id, status_id } => {
            // The revoke must be encrypted to the post-time recipient set
            // persisted on the row; re-resolving today could add/remove
            // devices. Without a stored set the identical set cannot be
            // proven, so fail explicitly instead of guessing.
            let (effective, recipients) = {
                let conn = lock(&deps.db);
                let Some(stored) = status::get_status(&conn, &status_id) else {
                    return Err(ErrorCode::Internal);
                };
                if stored.recipients.is_empty() {
                    return Err(ErrorCode::Internal);
                }
                let effective = if stored.privacy.is_empty() {
                    effective_privacy(&conn, "")
                } else {
                    stored.privacy.clone()
                };
                (effective, stored.recipients.clone())
            };
            deps.link
                .revoke(&status_id, &effective, recipients)
                .await
                .map_err(|_| ErrorCode::Link)?;
            {
                let conn = lock(&deps.db);
                status::revoke_status(&conn, &status_id);
            }
            Ok(Some(ModelDelta::StatusPosted {
                req_id,
                status_id: Some(status_id),
                error: None,
            }))
        }
        Command::SetStatusPrivacy { req_id, privacy } => {
            if !valid_privacy(&privacy) {
                return Err(ErrorCode::Internal);
            }
            {
                let conn = lock(&deps.db);
                let (_, users) = status::audience(&conn);
                status::set_audience(&conn, privacy.trim(), &users);
            }
            Ok(Some(ModelDelta::StatusPosted {
                req_id,
                status_id: None,
                error: None,
            }))
        }
        Command::SetStatusMute { jid, muted } => {
            // Link first, persist after success (like post/revoke): a
            // failed syncd write must not leave a local mute the server
            // never heard about.
            deps.link
                .set_mute(&jid, muted)
                .await
                .map_err(|_| ErrorCode::Link)?;
            {
                let conn = lock(&deps.db);
                status::set_muted(&conn, &jid, muted);
            }
            Ok(Some(ModelDelta::StatusChanged { sender: jid }))
        }
        _ => Err(ErrorCode::Unsupported),
    }
}

/// Sync actor shim (Task-22 signature), used by the actor only when no
/// live status link exists: post/revoke answer `Unsupported` explicitly;
/// mute + privacy mode are local persists and land immediately.
pub fn handle_command(
    cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    match cmd {
        Command::SetStatusMute { jid, muted } => {
            let Some(db) = store else {
                return Err(ErrorCode::Storage);
            };
            let conn = lock(db);
            status::set_muted(&conn, &jid, muted);
            Ok(Some(ModelDelta::StatusChanged { sender: jid }))
        }
        Command::SetStatusPrivacy { req_id, privacy } => {
            if !valid_privacy(&privacy) {
                return Err(ErrorCode::Internal);
            }
            let Some(db) = store else {
                return Err(ErrorCode::Storage);
            };
            let conn = lock(db);
            let (_, users) = status::audience(&conn);
            status::set_audience(&conn, privacy.trim(), &users);
            Ok(Some(ModelDelta::StatusPosted {
                req_id,
                status_id: None,
                error: None,
            }))
        }
        _ => Err(ErrorCode::Unsupported),
    }
}

/// `StatusPrivacyUpdate` intake: persist the full audience action (mode
/// preserved verbatim, unknown numerics kept as `unknown_<n>` — never
/// widened to contacts) and signal a reload with an empty sender. For
/// `custom_list` the audience is the selected custom list's members
/// (`custom_lists[].is_selected`), not the top-level `user_jid` (which is
/// empty for that mode); the plural `modes` field is advisory alongside
/// the authoritative singular `mode`.
pub fn on_status_privacy_update(
    ev: &whatsapp_rust::types::events::StatusPrivacyUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let mode_num = ev.action.mode.as_ref().map(|m| m.to_i32())?;
    let mode = match mode_num {
        0 => "allowlist".to_string(),
        1 => "denylist".to_string(),
        2 => "contacts".to_string(),
        3 => "close_friends".to_string(),
        4 => "custom_list".to_string(),
        n => format!("unknown_{n}"),
    };
    let users: Vec<String> = if mode == "custom_list" {
        ev.action
            .custom_lists
            .iter()
            .filter(|list| list.is_selected.unwrap_or(false))
            .flat_map(|list| list.user_jid.iter().cloned())
            .collect()
    } else {
        ev.action.user_jid.clone()
    };
    {
        let conn = lock(store);
        status::set_audience(&conn, &mode, &users);
    }
    Some(ModelDelta::StatusChanged {
        sender: String::new(),
    })
}

/// `UserStatusMuteUpdate` intake: persist the mute/unmute locally.
pub fn on_user_status_mute_update(
    ev: &whatsapp_rust::types::events::UserStatusMuteUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let sender = ev.jid.to_string();
    {
        let conn = lock(store);
        status::set_muted(&conn, &sender, ev.muted);
    }
    Some(ModelDelta::StatusChanged { sender })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::keystore::DbKey;
    use crate::backend::messages::{DomainEvent, PairMode};
    use crate::store::status::{get_status, is_muted, list_statuses};
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    struct FakeStatusLink {
        texts: StdMutex<Vec<(String, Vec<String>)>>,
        images: StdMutex<Vec<(usize, usize)>>,
        videos: StdMutex<Vec<u32>>,
        revokes: StdMutex<Vec<(String, Vec<String>)>>,
        mutes: StdMutex<Vec<(String, bool)>>,
        mute_error: StdMutex<Option<String>>,
    }

    #[async_trait]
    impl StatusLink for FakeStatusLink {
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
            Ok("FAKE-ID".into())
        }
        async fn post_image(
            &self,
            data: Vec<u8>,
            thumb: Vec<u8>,
            _caption: &str,
            _privacy: &str,
            _recipients: Vec<String>,
        ) -> Result<String, String> {
            self.images.lock().unwrap().push((data.len(), thumb.len()));
            Ok("FAKE-IMG".into())
        }
        async fn post_video(
            &self,
            _data: Vec<u8>,
            _thumb: Vec<u8>,
            duration_secs: u32,
            _caption: &str,
            _privacy: &str,
            _recipients: Vec<String>,
        ) -> Result<String, String> {
            self.videos.lock().unwrap().push(duration_secs);
            Ok("FAKE-VID".into())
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
        async fn set_mute(&self, jid: &str, muted: bool) -> Result<(), String> {
            if let Some(e) = self.mute_error.lock().unwrap().clone() {
                return Err(e);
            }
            self.mutes.lock().unwrap().push((jid.into(), muted));
            Ok(())
        }
    }

    struct FakeDriver;

    #[async_trait]
    impl LinkDriver for FakeDriver {
        async fn start(
            &self,
            _paths: &crate::backend::accounts::AccountPaths,
            _key: &DbKey,
            _mode: Option<PairMode>,
            _events: tokio::sync::mpsc::UnboundedSender<DomainEvent>,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn fetch_history(
            &self,
            _chat: String,
            _oldest: String,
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
    }

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const OWN: &str = "me@s.whatsapp.net";

    fn deps() -> (StatusDeps, Arc<FakeStatusLink>, SharedDb) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        conn.execute(
            "INSERT INTO chats(jid, kind) VALUES ('a@s.whatsapp.net', 'dm')",
            [],
        )
        .unwrap();
        std::mem::forget(dir);
        let db: SharedDb = Arc::new(StdMutex::new(conn));
        let fake = Arc::new(FakeStatusLink::default());
        let deps = StatusDeps {
            db: db.clone(),
            link: fake.clone(),
            own_jid: OWN.into(),
            file_key: None,
            media_dir: None,
        };
        (deps, fake, db)
    }

    fn received(chat: &str, sender: &str, ts_secs: i64) -> ReceivedMessage {
        ReceivedMessage {
            chat: chat.into(),
            msg_id: "MSG1".into(),
            sender: sender.into(),
            from_me: false,
            ts: ts_secs,
            kind: "text".into(),
            body: "story".into(),
            media_id: None,
            quoted_id: None,
            push_name: String::new(),
            view_once: false,
            is_mention: false,
            content_blob: None,
            op: ReceivedOp::Insert,
        }
    }

    #[tokio::test]
    async fn status_post_view_revoke_mock() {
        let (deps, fake, db) = deps();
        let posted = run_status_command(
            &deps,
            Command::PostStatusText {
                req_id: 7,
                body: "hi".into(),
                background_argb: 0xFF1E6E4F,
                font: 0,
                privacy: "contacts".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            posted,
            Some(ModelDelta::StatusPosted {
                req_id: 7,
                status_id: Some("FAKE-ID".into()),
                error: None,
            })
        );
        assert_eq!(fake.texts.lock().unwrap().len(), 1);
        assert!(
            fake.texts.lock().unwrap()[0]
                .1
                .contains(&"a@s.whatsapp.net".to_string())
        );
        let now = now_ms();
        let listed = {
            let conn = db.lock().unwrap();
            list_statuses(&conn, now)
        };
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].sender_jid, OWN);
        assert_eq!(listed[0].body, "hi");

        let revoked = run_status_command(
            &deps,
            Command::RevokeStatus {
                req_id: 8,
                status_id: "FAKE-ID".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            revoked,
            Some(ModelDelta::StatusPosted {
                req_id: 8,
                status_id: Some("FAKE-ID".into()),
                error: None,
            })
        );
        assert_eq!(
            *fake.revokes.lock().unwrap(),
            vec![("FAKE-ID".to_string(), vec!["a@s.whatsapp.net".to_string()])]
        );
        let conn = db.lock().unwrap();
        assert!(get_status(&conn, "FAKE-ID").unwrap().revoked);
        assert!(list_statuses(&conn, now).is_empty());
    }

    #[test]
    fn status_expired_rows_excluded() {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let fresh = received("status@broadcast", "a@s.whatsapp.net", now_secs - 60);
        let row = translate_status_message(&fresh).expect("fresh status translates");
        assert_eq!(row.sender_jid, "a@s.whatsapp.net");
        assert_eq!(row.status_id, "MSG1");
        // Older than 24h: skipped.
        let old = received("status@broadcast", "a@s.whatsapp.net", now_secs - 25 * 3600);
        assert!(translate_status_message(&old).is_none());
        // Ordinary chats never become statuses.
        let dm = received("a@s.whatsapp.net", "a@s.whatsapp.net", now_secs - 60);
        assert!(translate_status_message(&dm).is_none());
        // Revoke operations route to revoke_status, not a new row.
        let mut revoke = fresh.clone();
        revoke.op = ReceivedOp::Revoke {
            target_id: "MSG1".into(),
        };
        assert!(translate_status_message(&revoke).is_none());
    }

    #[tokio::test]
    async fn status_mute_persists() {
        let (deps, fake, db) = deps();
        let delta = run_status_command(
            &deps,
            Command::SetStatusMute {
                jid: "a@s.whatsapp.net".into(),
                muted: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            delta,
            Some(ModelDelta::StatusChanged {
                sender: "a@s.whatsapp.net".into(),
            })
        );
        assert_eq!(
            *fake.mutes.lock().unwrap(),
            vec![("a@s.whatsapp.net".to_string(), true)]
        );
        {
            let conn = db.lock().unwrap();
            assert!(is_muted(&conn, "a@s.whatsapp.net"));
        }
        // The sync actor shim persists locally for the same command.
        let driver: Arc<dyn LinkDriver> = Arc::new(FakeDriver);
        let out = handle_command(
            Command::SetStatusMute {
                jid: "b@s.whatsapp.net".into(),
                muted: true,
            },
            &driver,
            &Some(db.clone()),
        )
        .unwrap();
        assert_eq!(
            out,
            Some(ModelDelta::StatusChanged {
                sender: "b@s.whatsapp.net".into(),
            })
        );
        let conn = db.lock().unwrap();
        assert!(is_muted(&conn, "b@s.whatsapp.net"));
    }

    #[test]
    fn privacy_resolution_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for jid in ["a@s.whatsapp.net", "b@s.whatsapp.net"] {
            conn.execute("INSERT INTO chats(jid, kind) VALUES (?1, 'dm')", [jid])
                .unwrap();
        }
        let own = vec!["me@s.whatsapp.net".to_string()];
        let both = vec![
            "a@s.whatsapp.net".to_string(),
            "b@s.whatsapp.net".to_string(),
        ];
        // Contacts: explicit or persisted.
        crate::store::status::set_audience(&conn, "contacts", &[]);
        assert_eq!(resolve_recipients(&conn, "contacts", &own), both);
        assert_eq!(resolve_recipients(&conn, "", &own), both);
        // Denylist persisted: pool minus list; the same list must never be
        // reinterpreted as an allowlist.
        crate::store::status::set_audience(&conn, "denylist", &["a@s.whatsapp.net".into()]);
        assert_eq!(
            resolve_recipients(&conn, "", &own),
            vec!["b@s.whatsapp.net".to_string()]
        );
        assert_eq!(
            resolve_recipients(&conn, "denylist", &own),
            vec!["b@s.whatsapp.net".to_string()]
        );
        assert!(resolve_recipients(&conn, "allowlist", &own).is_empty());
        // Allowlist persisted: only the list; denylist reinterpretation fails closed.
        crate::store::status::set_audience(&conn, "allowlist", &["a@s.whatsapp.net".into()]);
        assert_eq!(
            resolve_recipients(&conn, "", &own),
            vec!["a@s.whatsapp.net".to_string()]
        );
        assert!(resolve_recipients(&conn, "denylist", &own).is_empty());
        // Unknown persisted mode: nobody (never widened to all contacts);
        // an explicit contacts post remains the caller's deliberate choice.
        crate::store::status::set_audience(&conn, "unknown_99", &["a@s.whatsapp.net".into()]);
        assert!(resolve_recipients(&conn, "", &own).is_empty());
        assert!(resolve_recipients(&conn, "unknown_99", &own).is_empty());
        assert_eq!(resolve_recipients(&conn, "contacts", &own), both);
        // Close friends cannot be modeled from the persisted list: fail closed.
        assert!(resolve_recipients(&conn, "close_friends", &own).is_empty());
        // Custom list: the persisted (selected-list) members, same-mode only.
        crate::store::status::set_audience(&conn, "custom_list", &["a@s.whatsapp.net".into()]);
        assert_eq!(
            resolve_recipients(&conn, "", &own),
            vec!["a@s.whatsapp.net".to_string()]
        );
        assert!(resolve_recipients(&conn, "allowlist", &own).is_empty());
    }

    #[tokio::test]
    async fn status_revoke_uses_post_time_recipients() {
        let (deps, fake, db) = deps();
        run_status_command(
            &deps,
            Command::PostStatusText {
                req_id: 1,
                body: "hi".into(),
                background_argb: 0,
                font: 0,
                privacy: "contacts".into(),
            },
        )
        .await
        .unwrap();
        // A contact added after posting must not join the revoke set.
        {
            let conn = db.lock().unwrap();
            conn.execute(
                "INSERT INTO chats(jid, kind) VALUES ('c@s.whatsapp.net', 'dm')",
                [],
            )
            .unwrap();
        }
        let out = run_status_command(
            &deps,
            Command::RevokeStatus {
                req_id: 2,
                status_id: "FAKE-ID".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            out,
            Some(ModelDelta::StatusPosted {
                req_id: 2,
                status_id: Some("FAKE-ID".into()),
                error: None,
            })
        );
        assert_eq!(
            *fake.revokes.lock().unwrap(),
            vec![("FAKE-ID".to_string(), vec!["a@s.whatsapp.net".to_string()])]
        );
        // Unknown status: the identical set cannot be proven — explicit error.
        let err = run_status_command(
            &deps,
            Command::RevokeStatus {
                req_id: 3,
                status_id: "missing".into(),
            },
        )
        .await;
        assert_eq!(err, Err(ErrorCode::Internal));
        assert_eq!(fake.revokes.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn status_mute_link_failure_does_not_persist() {
        let (deps, fake, db) = deps();
        *fake.mute_error.lock().unwrap() = Some("down".into());
        let err = run_status_command(
            &deps,
            Command::SetStatusMute {
                jid: "a@s.whatsapp.net".into(),
                muted: true,
            },
        )
        .await;
        assert_eq!(err, Err(ErrorCode::Link));
        let conn = db.lock().unwrap();
        assert!(!is_muted(&conn, "a@s.whatsapp.net"));
    }

    #[tokio::test]
    async fn status_image_and_video_post_mock() {
        let (deps, fake, db) = deps();
        let dir = tempfile::tempdir().unwrap();
        let img_path = dir.path().join("pic.bin");
        std::fs::write(&img_path, b"\xff\xd8fake-jpeg").unwrap();
        let vid_path = dir.path().join("clip.bin");
        std::fs::write(&vid_path, b"fake-video-bytes").unwrap();
        std::mem::forget(dir);
        {
            let conn = db.lock().unwrap();
            crate::store::media::insert_media(
                &conn,
                &crate::store::media::MediaRow {
                    id: "img1".into(),
                    mime: "image/jpeg".into(),
                    local_path: Some(img_path.to_string_lossy().into_owned()),
                    thumb_blob: Some(vec![9, 9, 9]),
                    ..Default::default()
                },
            );
            crate::store::media::insert_media(
                &conn,
                &crate::store::media::MediaRow {
                    id: "vid1".into(),
                    mime: "video/mp4".into(),
                    local_path: Some(vid_path.to_string_lossy().into_owned()),
                    thumb_blob: Some(vec![7, 7]),
                    duration: Some(7),
                    ..Default::default()
                },
            );
        }
        let posted = run_status_command(
            &deps,
            Command::PostStatusImage {
                req_id: 11,
                media_id: "img1".into(),
                caption: "pic".into(),
                privacy: "contacts".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            posted,
            Some(ModelDelta::StatusPosted {
                req_id: 11,
                status_id: Some("FAKE-IMG".into()),
                error: None,
            })
        );
        assert_eq!(*fake.images.lock().unwrap(), vec![(11, 3)]);
        let posted = run_status_command(
            &deps,
            Command::PostStatusVideo {
                req_id: 12,
                media_id: "vid1".into(),
                caption: "clip".into(),
                privacy: "contacts".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            posted,
            Some(ModelDelta::StatusPosted {
                req_id: 12,
                status_id: Some("FAKE-VID".into()),
                error: None,
            })
        );
        assert_eq!(*fake.videos.lock().unwrap(), vec![7]);
        let conn = db.lock().unwrap();
        let img = get_status(&conn, "FAKE-IMG").unwrap();
        assert_eq!(img.kind, "image");
        assert_eq!(img.media_id.as_deref(), Some("img1"));
        assert_eq!(img.recipients, vec!["a@s.whatsapp.net".to_string()]);
        let vid = get_status(&conn, "FAKE-VID").unwrap();
        assert_eq!(vid.kind, "video");
        assert_eq!(vid.media_id.as_deref(), Some("vid1"));
    }

    #[test]
    fn status_intake_folds_insert_revoke_and_replay() {
        let (_deps, _fake, db) = deps();
        let conn = db.lock().unwrap();
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let insert = received("status@broadcast", "a@s.whatsapp.net", now_secs - 60);
        let changed = intake_status_messages(&conn, std::slice::from_ref(&insert));
        assert_eq!(changed, vec!["a@s.whatsapp.net".to_string()]);
        assert_eq!(list_statuses(&conn, now_ms()).len(), 1);
        let mut revoke = insert.clone();
        revoke.op = ReceivedOp::Revoke {
            target_id: "MSG1".into(),
        };
        let changed = intake_status_messages(&conn, &[revoke]);
        assert_eq!(changed, vec!["a@s.whatsapp.net".to_string()]);
        assert!(list_statuses(&conn, now_ms()).is_empty());
        // Redelivered insert after revoke: stays revoked.
        let changed = intake_status_messages(&conn, &[insert]);
        assert!(changed.is_empty());
        assert!(list_statuses(&conn, now_ms()).is_empty());
        assert!(get_status(&conn, "MSG1").unwrap().revoked);
    }

    #[test]
    fn status_event_intake_persists_audience_and_mute() {
        use whatsapp_rust::Timestamp;
        use whatsapp_rust::types::events::{StatusPrivacyUpdate, UserStatusMuteUpdate};
        use whatsapp_rust::waproto::protobuf::EnumValue;
        use whatsapp_rust::waproto::whatsapp::sync_action_value::{
            StatusPrivacyAction, UserStatusMuteAction, status_privacy_action::CustomList,
        };
        let (_deps, _fake, db) = deps();
        let ts = Timestamp::from_millis(1_700_000_000_000).unwrap();
        // Unknown numeric mode preserved verbatim with its user list.
        let mut action = StatusPrivacyAction::default();
        action.mode = Some(EnumValue::Unknown(99));
        action.user_jid = vec!["x@lid".into()];
        let ev = StatusPrivacyUpdate::builder()
            .timestamp(ts)
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        let delta = on_status_privacy_update(&ev, &db).expect("audience delta");
        assert_eq!(
            delta,
            ModelDelta::StatusChanged {
                sender: String::new()
            }
        );
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::status::audience(&conn),
                ("unknown_99".to_string(), vec!["x@lid".to_string()])
            );
        }
        // Custom list: only the selected list's members persist.
        let mut selected = CustomList::default();
        selected.is_selected = Some(true);
        selected.user_jid = vec!["c@lid".into()];
        let mut unselected = CustomList::default();
        unselected.is_selected = Some(false);
        unselected.user_jid = vec!["d@lid".into()];
        let mut action = StatusPrivacyAction::default();
        action.mode = Some(EnumValue::from(4));
        action.custom_lists = vec![selected, unselected];
        let ev = StatusPrivacyUpdate::builder()
            .timestamp(ts)
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        on_status_privacy_update(&ev, &db).expect("custom-list delta");
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::status::audience(&conn),
                ("custom_list".to_string(), vec!["c@lid".to_string()])
            );
        }
        // Mute update persists through the store.
        let mut mute_action = UserStatusMuteAction::default();
        mute_action.muted = Some(true);
        let ev = UserStatusMuteUpdate::builder()
            .jid("a@s.whatsapp.net".parse::<whatsapp_rust::Jid>().unwrap())
            .muted(true)
            .timestamp(ts)
            .action(Box::new(mute_action))
            .from_full_sync(false)
            .build();
        let delta = on_user_status_mute_update(&ev, &db).expect("mute delta");
        assert_eq!(
            delta,
            ModelDelta::StatusChanged {
                sender: "a@s.whatsapp.net".into()
            }
        );
        let conn = db.lock().unwrap();
        assert!(is_muted(&conn, "a@s.whatsapp.net"));
    }

    #[tokio::test]
    async fn status_image_post_decrypts_encrypted_cache() {
        let (mut deps, fake, _db) = deps();
        let keep = tempfile::tempdir().unwrap();
        let key = [7u8; 32];
        let plaintext = b"\xff\xd8enc-jpeg-bytes";
        crate::store::media::write_media_file(keep.path(), &key, "enc1", plaintext).unwrap();
        deps.file_key = Some(key);
        deps.media_dir = Some(keep.path().to_path_buf());
        {
            let conn = deps.db.lock().unwrap();
            crate::store::media::insert_media(
                &conn,
                &crate::store::media::MediaRow {
                    id: "enc1".into(),
                    mime: "image/jpeg".into(),
                    thumb_blob: Some(vec![5]),
                    ..Default::default()
                },
            );
        }
        let posted = run_status_command(
            &deps,
            Command::PostStatusImage {
                req_id: 21,
                media_id: "enc1".into(),
                caption: "enc".into(),
                privacy: "contacts".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            posted,
            Some(ModelDelta::StatusPosted {
                req_id: 21,
                status_id: Some("FAKE-IMG".into()),
                error: None,
            })
        );
        // The link received the decrypted plaintext, not ciphertext.
        assert_eq!(*fake.images.lock().unwrap(), vec![(plaintext.len(), 1)]);
    }
}
