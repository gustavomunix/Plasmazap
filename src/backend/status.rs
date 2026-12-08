// SPDX-License-Identifier: GPL-3.0-or-later
//! Status backend (Task 23, P5-1): posting/revoking own statuses, the
//! `status@broadcast` intake translation, and the crate-event intake
//! (`StatusPrivacyUpdate` audience persistence, `UserStatusMuteUpdate`
//! mutes).
//!
//! Live posting goes through [`StatusLink`] (faked in tests, [`ClientStatusLink`]
//! over `Client::status()` in production), mirroring `send::SendLink`. The
//! actor's sync Task-22 shim ([`handle_command`]) cannot await the crate
//! facade, so it persists the local-only commands (mute, privacy mode) and
//! answers `Unsupported` for post/revoke; [`run_status_command`] is the
//! async handler ready for the actor's async dispatch arm. Incoming
//! statuses ride ordinary `MessageReceived` traffic (`status@broadcast`):
//! [`translate_status_message`] + [`intake_status_messages`] fold them into
//! `store::status` (the actor hook lands with that dispatch wiring).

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
    let ts_ms = m.ts.checked_mul(1000)?;
    if status::is_expired(ts_ms, now_ms()) {
        return None;
    }
    Some(StatusRow {
        status_id: m.msg_id.clone(),
        sender_jid: m.sender.clone(),
        ts_ms,
        kind: if m.kind.is_empty() {
            "text".to_string()
        } else {
            m.kind.clone()
        },
        body: m.body.clone(),
        media_id: m.media_id.clone(),
        privacy: String::new(),
        revoked: false,
        expired: false,
        seen: false,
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
                if let Some(row) = translate_status_message(m)
                    && status::upsert_status(conn, &row)
                {
                    note(&row.sender_jid, &mut changed);
                }
            }
            _ => {}
        }
    }
    changed
}

/// Explicit recipient list for a post/revoke under `privacy` (empty means
/// use the persisted audience mode): DM chats + contacts, canonicalised,
/// minus self; `allowlist` takes the persisted list verbatim, `denylist`
/// subtracts it. Never logs the resulting JIDs.
pub fn resolve_recipients(conn: &Connection, privacy: &str, own_jids: &[String]) -> Vec<String> {
    let (persisted_mode, persisted_users) = status::audience(conn);
    let mode = if privacy.trim().is_empty() {
        persisted_mode.as_str()
    } else {
        privacy.trim()
    };
    let own: std::collections::HashSet<String> = own_jids
        .iter()
        .map(|j| crate::store::chats::resolve_canonical(conn, j))
        .collect();
    let canon = |jid: &str| crate::store::chats::resolve_canonical(conn, jid);
    if mode == "allowlist" {
        let mut out: Vec<String> = persisted_users
            .iter()
            .map(|u| canon(u))
            .filter(|u| !own.contains(u) && u != STATUS_BROADCAST_JID)
            .collect();
        out.sort();
        out.dedup();
        return out;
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
            let (effective, recipients) = {
                let conn = lock(&deps.db);
                let stored = status::get_status(&conn, &status_id);
                let effective = match stored {
                    Some(row) if !row.privacy.is_empty() => row.privacy.clone(),
                    _ => effective_privacy(&conn, ""),
                };
                let recipients = resolve_recipients(&conn, &effective, &own_jids(deps, &conn));
                (effective, recipients)
            };
            if recipients.is_empty() {
                return Err(ErrorCode::Link);
            }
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
            {
                let conn = lock(&deps.db);
                status::set_muted(&conn, &jid, muted);
            }
            deps.link
                .set_mute(&jid, muted)
                .await
                .map_err(|_| ErrorCode::Link)?;
            Ok(Some(ModelDelta::StatusChanged { sender: jid }))
        }
        _ => Err(ErrorCode::Unsupported),
    }
}

/// Sync actor shim (Task-22 signature): the crate facade is async and the
/// actor dispatch stays sync in this wave, so post/revoke answer
/// `Unsupported` explicitly (see module docs); mute + privacy mode are
/// local persists and land immediately.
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
/// widened to contacts) and signal a reload with an empty sender.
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
    {
        let conn = lock(store);
        status::set_audience(&conn, &mode, &ev.action.user_jid);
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
        revokes: StdMutex<Vec<String>>,
        mutes: StdMutex<Vec<(String, bool)>>,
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
            _data: Vec<u8>,
            _thumb: Vec<u8>,
            _caption: &str,
            _privacy: &str,
            _recipients: Vec<String>,
        ) -> Result<String, String> {
            Ok("FAKE-IMG".into())
        }
        async fn post_video(
            &self,
            _data: Vec<u8>,
            _thumb: Vec<u8>,
            _duration_secs: u32,
            _caption: &str,
            _privacy: &str,
            _recipients: Vec<String>,
        ) -> Result<String, String> {
            Ok("FAKE-VID".into())
        }
        async fn revoke(
            &self,
            status_id: &str,
            _privacy: &str,
            _recipients: Vec<String>,
        ) -> Result<(), String> {
            self.revokes.lock().unwrap().push(status_id.to_string());
            Ok(())
        }
        async fn set_mute(&self, jid: &str, muted: bool) -> Result<(), String> {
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
        assert_eq!(*fake.revokes.lock().unwrap(), vec!["FAKE-ID".to_string()]);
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
}
