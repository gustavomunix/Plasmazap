// SPDX-License-Identifier: GPL-3.0-or-later
//! `StatusModel`: QML status list over `store::status` (Task 23, P5-1
//! backend; consumed by the Updates page in Task 24). Roles follow the
//! brief (`senderJid`, …, `muted`); the self-status section sorts first.
//! Posting/revoking/muting fire-and-forget `Command`s on the hub (the
//! actor executes them); `markSeen` is local-only, like `favoriteChat`.
//! All reloads use begin/end reset — status volume is tiny next to chats.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QString};
use rusqlite::Connection;

use crate::backend::messages::{Command, DomainEvent, EventSink, hub, next_req_id};
use crate::bridge::chat_list_model::{COALESCE_WINDOW, Cell, SinkGate, cell_to_variant};
use crate::store::CachedConn;
use crate::store::status::{self, StatusRow};

pub const ROLE_SENDER_JID: i32 = 256;
pub const ROLE_SENDER_NAME: i32 = 257;
pub const ROLE_AVATAR_URL: i32 = 258;
pub const ROLE_STATUS_ID: i32 = 259;
pub const ROLE_KIND: i32 = 260;
pub const ROLE_BODY: i32 = 261;
pub const ROLE_MEDIA_URL: i32 = 262;
pub const ROLE_TS_MS: i32 = 263;
pub const ROLE_SEEN: i32 = 264;
pub const ROLE_MUTED: i32 = 265;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// One enriched model row (names/avatars/media resolved at load).
#[derive(Debug, Clone, PartialEq)]
pub struct StatusRowView {
    pub sender_jid: String,
    pub sender_name: String,
    pub avatar_url: String,
    pub status_id: String,
    pub kind: String,
    pub body: String,
    pub media_url: String,
    pub ts_ms: i64,
    pub seen: bool,
    pub muted: bool,
    pub is_own: bool,
}

fn media_url(conn: &Connection, row: &StatusRow) -> String {
    let Some(media_id) = row.media_id.as_deref().filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let Some(media) = crate::store::media::get_media(conn, media_id) else {
        return String::new();
    };
    match media.local_path.as_deref().filter(|p| !p.is_empty()) {
        Some(path) if Path::new(path).exists() => format!("file://{path}"),
        _ => String::new(),
    }
}

/// Plain-data status rows: active statuses at `now_ms`, self section
/// first (own JIDs from the `account` row), then newest first.
#[derive(Debug, Default)]
pub struct StatusListState {
    rows: Vec<StatusRowView>,
}

impl StatusListState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load(conn: &Connection, now_ms: i64) -> Self {
        let own: HashSet<String> = status::own_jids(conn)
            .into_iter()
            .map(|j| crate::store::chats::resolve_canonical(conn, &j))
            .collect();
        let mut names: HashMap<String, String> = HashMap::new();
        let mut avatars: HashMap<String, String> = HashMap::new();
        let mut mutes: HashMap<String, bool> = HashMap::new();
        let mut views: Vec<StatusRowView> = Vec::new();
        for row in status::list_statuses(conn, now_ms) {
            let sender = row.sender_jid.clone();
            let sender_name = names
                .entry(sender.clone())
                .or_insert_with(|| crate::store::names::resolve_sender_name(conn, &sender))
                .clone();
            let avatar_url = avatars
                .entry(sender.clone())
                .or_insert_with(|| {
                    let url = crate::store::avatars::avatar_url_for(
                        conn,
                        crate::store::avatars::AvatarOwner::Contact,
                        &sender,
                    );
                    let url = if url.is_empty() {
                        crate::store::avatars::avatar_url_for(
                            conn,
                            crate::store::avatars::AvatarOwner::Chat,
                            &sender,
                        )
                    } else {
                        url
                    };
                    // Self rows resolve through the account picture.
                    if url.is_empty()
                        && own.contains(&crate::store::chats::resolve_canonical(conn, &sender))
                    {
                        crate::store::avatars::self_avatar_url(conn)
                    } else {
                        url
                    }
                })
                .clone();
            let muted = *mutes
                .entry(sender.clone())
                .or_insert_with(|| status::is_muted(conn, &sender));
            let url = media_url(conn, &row);
            views.push(StatusRowView {
                sender_jid: row.sender_jid.clone(),
                sender_name,
                avatar_url,
                status_id: row.status_id.clone(),
                kind: row.kind.clone(),
                body: row.body.clone(),
                media_url: url,
                ts_ms: row.ts_ms,
                seen: row.seen,
                muted,
                is_own: own.contains(&crate::store::chats::resolve_canonical(conn, &sender)),
            });
        }
        // Stable partition: self rows first, each side newest-first.
        let (mut own_rows, other_rows): (Vec<_>, Vec<_>) = views.into_iter().partition(|v| {
            own.contains(&crate::store::chats::resolve_canonical(conn, &v.sender_jid))
        });
        let mut rows = std::mem::take(&mut own_rows);
        rows.extend(other_rows);
        Self { rows }
    }

    pub fn rows(&self) -> &[StatusRowView] {
        &self.rows
    }

    pub fn cell(&self, row: usize, role: i32) -> Cell {
        let Some(view) = self.rows.get(row) else {
            return Cell::Text(String::new());
        };
        match role {
            ROLE_SENDER_JID => Cell::Text(view.sender_jid.clone()),
            ROLE_SENDER_NAME => Cell::Text(view.sender_name.clone()),
            ROLE_AVATAR_URL => Cell::Text(view.avatar_url.clone()),
            ROLE_STATUS_ID => Cell::Text(view.status_id.clone()),
            ROLE_KIND => Cell::Text(view.kind.clone()),
            ROLE_BODY => Cell::Text(view.body.clone()),
            ROLE_MEDIA_URL => Cell::Text(view.media_url.clone()),
            ROLE_TS_MS => Cell::Int(view.ts_ms),
            ROLE_SEEN => Cell::Bool(view.seen),
            ROLE_MUTED => Cell::Bool(view.muted),
            _ => Cell::Text(String::new()),
        }
    }

    /// Per-sender rollup as JSON for the Updates page (Task 24): QML
    /// cannot random-access a `QAbstractListModel`, so the page pulls
    /// this grouped snapshot (the `contactInfo` JSON precedent) instead
    /// of re-grouping flat rows. Senders keep model order (self first,
    /// then newest first); each sender's statuses are oldest-first
    /// (story-viewer order). Entry keys: `senderJid`, `senderName`,
    /// `avatarUrl`, `isOwn`, `muted`, `latestTsMs`, `unseenCount`,
    /// `statuses` (`statusId`, `kind`, `body`, `mediaUrl`, `tsMs`,
    /// `seen`).
    pub fn senders_json(&self) -> String {
        let mut order: Vec<&str> = Vec::new();
        let mut by_sender: HashMap<&str, Vec<&StatusRowView>> = HashMap::new();
        for view in &self.rows {
            if !by_sender.contains_key(view.sender_jid.as_str()) {
                order.push(&view.sender_jid);
            }
            by_sender.entry(&view.sender_jid).or_default().push(view);
        }
        let senders: Vec<serde_json::Value> = order
            .iter()
            .filter_map(|jid| {
                let mut rows = by_sender.remove(jid)?.clone();
                rows.sort_by_key(|v| v.ts_ms);
                let first = rows.first()?;
                let latest = rows.iter().map(|v| v.ts_ms).max().unwrap_or(first.ts_ms);
                Some(serde_json::json!({
                    "senderJid": first.sender_jid,
                    "senderName": first.sender_name,
                    "avatarUrl": first.avatar_url,
                    "isOwn": first.is_own,
                    "muted": first.muted,
                    "latestTsMs": latest,
                    "unseenCount": rows.iter().filter(|v| !v.seen).count(),
                    "statuses": rows.iter().map(|v| serde_json::json!({
                        "statusId": v.status_id,
                        "kind": v.kind,
                        "body": v.body,
                        "mediaUrl": v.media_url,
                        "tsMs": v.ts_ms,
                        "seen": v.seen,
                    })).collect::<Vec<_>>(),
                }))
            })
            .collect();
        serde_json::Value::Array(senders).to_string()
    }
}

/// Settle a pending status-media upload from a drained event batch:
/// `Some(Ok(media_id))` on the upload's `MediaReady`, `Some(Err(()))`
/// on its failed `SendResult`, `None` while still in flight (or when
/// no upload is pending). The actor emits `MediaReady` before the
/// correlated `SendResult`, so the first matching event wins.
fn upload_outcome(events: &[DomainEvent], pending_req: u64) -> Option<Result<String, ()>> {
    if pending_req == 0 {
        return None;
    }
    for ev in events {
        match ev {
            DomainEvent::Delta(crate::backend::messages::ModelDelta::MediaReady { media_id }) => {
                return Some(Ok(media_id.clone()));
            }
            DomainEvent::Delta(crate::backend::messages::ModelDelta::SendResult {
                req_id,
                error: Some(_),
            }) if *req_id == pending_req => return Some(Err(())),
            _ => {}
        }
    }
    None
}

// Verified list-model shape: notes §B (inherit + overrides), §A (Threading),
// §E (QML element), mirroring `ChatListModel`.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        type QAbstractListModel;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        /// Media-cache id of the last settled status upload ("" until
        /// one lands; Task 24 composer polls this after
        /// `uploadMediaForStatus`).
        #[qproperty(QString, uploaded_media_id)]
        /// True while a status-media upload is in flight.
        #[qproperty(bool, upload_pending)]
        type StatusModel = super::StatusModelRust;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut StatusModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut StatusModel>);

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &StatusModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &StatusModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &StatusModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_name = "openDatabase"]
        fn open_database(self: Pin<&mut StatusModel>, path: &QString, key_hex: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "refreshNow"]
        fn refresh_now(self: Pin<&mut StatusModel>);
        #[qinvokable]
        #[cxx_name = "postText"]
        fn post_text(
            self: Pin<&mut StatusModel>,
            body: &QString,
            background_argb: i32,
            font: i32,
            privacy: &QString,
        );
        #[qinvokable]
        #[cxx_name = "postImage"]
        fn post_image(
            self: Pin<&mut StatusModel>,
            media_id: &QString,
            caption: &QString,
            privacy: &QString,
        );
        #[qinvokable]
        #[cxx_name = "postVideo"]
        fn post_video(
            self: Pin<&mut StatusModel>,
            media_id: &QString,
            caption: &QString,
            privacy: &QString,
        );
        #[qinvokable]
        #[cxx_name = "revoke"]
        fn revoke(self: Pin<&mut StatusModel>, status_id: &QString);
        #[qinvokable]
        #[cxx_name = "setMute"]
        fn set_mute(self: Pin<&mut StatusModel>, jid: &QString, muted: bool);
        #[qinvokable]
        #[cxx_name = "markSeen"]
        fn mark_seen(self: Pin<&mut StatusModel>, sender_jid: &QString);
        /// Task 24: per-sender rollup JSON (see
        /// [`super::StatusListState::senders_json`]).
        #[qinvokable]
        #[cxx_name = "sendersJson"]
        fn senders_json(self: &StatusModel) -> QString;
        /// Task 24: import a picked local file into the media cache
        /// (`Command::UploadMedia`); completion lands in
        /// `uploadedMediaId` / `uploadPending`.
        #[qinvokable]
        #[cxx_name = "uploadMediaForStatus"]
        fn upload_media_for_status(
            self: Pin<&mut StatusModel>,
            path: &QString,
            kind: &QString,
            mime: &QString,
        );
    }

    impl cxx_qt::Threading for StatusModel {}
    impl cxx_qt::Initialize for StatusModel {}
}

pub struct StatusModelRust {
    uploaded_media_id: QString,
    upload_pending: bool,
    /// `req_id` of the in-flight status-media upload (0 = none).
    pending_upload_req: u64,
    state: StatusListState,
    db: CachedConn,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for StatusModelRust {
    fn default() -> Self {
        Self {
            uploaded_media_id: QString::default(),
            upload_pending: false,
            pending_upload_req: 0,
            state: StatusListState::new(),
            db: CachedConn::new(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl qobject::StatusModel {
    /// SAFETY (all uses): the handle is only replaced by `db.set`
    /// (`open_database`, `try_auto_open`) or dropped by `db.clear`
    /// (`forget_db`); no method holding the derived `&Connection` calls
    /// those before it is done.
    fn db_ptr(mut self: Pin<&mut Self>) -> Option<*const Connection> {
        self.as_mut().rust_mut().db.ptr()
    }

    fn reload_reset(mut self: Pin<&mut Self>, conn: &Connection) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state = StatusListState::load(conn, now_ms());
        unsafe {
            self.as_mut().end_reset_model();
        }
    }

    fn try_auto_open(mut self: Pin<&mut Self>) -> bool {
        if self.as_mut().rust_mut().db.is_configured() {
            return false;
        }
        let Some((path, key)) = crate::store::active_db::active_db() else {
            return false;
        };
        self.as_mut()
            .rust_mut()
            .db
            .set(&path.to_string_lossy(), &key);
        let Some(ptr) = self.as_mut().db_ptr() else {
            self.as_mut().rust_mut().db.clear();
            return false;
        };
        // SAFETY: `ptr` is this model's cached handle; `reload_reset`
        // never calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
        true
    }

    fn forget_db(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().pending_upload_req = 0;
        self.as_mut().set_upload_pending(false);
        self.as_mut().rust_mut().db.clear();
        if self.as_mut().rust_mut().state.rows().is_empty() {
            return;
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state = StatusListState::new();
        unsafe {
            self.as_mut().end_reset_model();
        }
    }

    fn flush_backlog(mut self: Pin<&mut Self>) {
        self.as_mut().try_auto_open();
        let events = self
            .as_mut()
            .rust_mut()
            .backlog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect::<Vec<_>>();
        // Settle a pending status-media upload first: its `MediaReady`
        // batch carries no status delta, so the relevance gate below
        // would otherwise drop it.
        let pending = self.as_mut().rust_mut().pending_upload_req;
        if let Some(outcome) = upload_outcome(&events, pending) {
            self.as_mut().rust_mut().pending_upload_req = 0;
            self.as_mut().set_upload_pending(false);
            if let Ok(media_id) = outcome {
                self.as_mut()
                    .set_uploaded_media_id(QString::from(media_id.as_str()));
            }
        }
        if events.is_empty() {
            return;
        }
        if events.iter().any(|ev| {
            matches!(
                ev,
                DomainEvent::LoggedOut { .. } | DomainEvent::NeedsOnboarding
            )
        }) {
            self.as_mut().forget_db();
            return;
        }
        let relevant = events.iter().any(|ev| {
            matches!(
                ev,
                DomainEvent::DatabaseReady
                    | DomainEvent::Delta(
                        crate::backend::messages::ModelDelta::StatusChanged { .. }
                            | crate::backend::messages::ModelDelta::StatusPosted { .. }
                    )
            )
        });
        if !relevant {
            return;
        }
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; this path never
        // calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
    }

    fn open_database(mut self: Pin<&mut Self>, path: &QString, key_hex: &QString) -> bool {
        self.as_mut()
            .rust_mut()
            .db
            .set(&path.to_string(), &key_hex.to_string());
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: `ptr` is this model's cached handle; `reload_reset`
        // never calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
        true
    }

    fn refresh_now(mut self: Pin<&mut Self>) {
        self.as_mut().flush_backlog();
    }

    fn post_text(
        mut self: Pin<&mut Self>,
        body: &QString,
        background_argb: i32,
        font: i32,
        privacy: &QString,
    ) {
        hub().send(Command::PostStatusText {
            req_id: next_req_id(),
            body: body.to_string(),
            background_argb: background_argb as u32,
            font,
            privacy: privacy.to_string(),
        });
        self.as_mut().flush_backlog();
    }

    fn post_image(
        mut self: Pin<&mut Self>,
        media_id: &QString,
        caption: &QString,
        privacy: &QString,
    ) {
        hub().send(Command::PostStatusImage {
            req_id: next_req_id(),
            media_id: media_id.to_string(),
            caption: caption.to_string(),
            privacy: privacy.to_string(),
        });
        self.as_mut().flush_backlog();
    }

    fn post_video(
        mut self: Pin<&mut Self>,
        media_id: &QString,
        caption: &QString,
        privacy: &QString,
    ) {
        hub().send(Command::PostStatusVideo {
            req_id: next_req_id(),
            media_id: media_id.to_string(),
            caption: caption.to_string(),
            privacy: privacy.to_string(),
        });
        self.as_mut().flush_backlog();
    }

    fn revoke(mut self: Pin<&mut Self>, status_id: &QString) {
        hub().send(Command::RevokeStatus {
            req_id: next_req_id(),
            status_id: status_id.to_string(),
        });
        self.as_mut().flush_backlog();
    }

    fn set_mute(mut self: Pin<&mut Self>, jid: &QString, muted: bool) {
        hub().send(Command::SetStatusMute {
            jid: jid.to_string(),
            muted,
        });
        self.as_mut().flush_backlog();
    }

    /// Local-only seen marking (no `Command` exists for it): write the
    /// flag, then reload like the backlog path.
    fn mark_seen(mut self: Pin<&mut Self>, sender_jid: &QString) {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; neither
        // `mark_sender_seen` nor `reload_reset` calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        status::mark_sender_seen(conn, &sender_jid.to_string());
        self.as_mut().reload_reset(conn);
    }

    fn senders_json(&self) -> QString {
        QString::from(self.rust().state.senders_json().as_str())
    }

    /// Task 24: import a picked file into the media cache so the
    /// composer can post it via `postImage`/`postVideo`. The actor
    /// uploads and indexes it (`upload_new`); completion settles in
    /// `flush_backlog` as `uploadedMediaId` (success) or
    /// `uploadPending: false` with an empty id (failure).
    fn upload_media_for_status(
        mut self: Pin<&mut Self>,
        path: &QString,
        kind: &QString,
        mime: &QString,
    ) {
        let req_id = next_req_id();
        self.as_mut().rust_mut().pending_upload_req = req_id;
        self.as_mut().set_uploaded_media_id(QString::default());
        self.as_mut().set_upload_pending(true);
        hub().send(Command::UploadMedia {
            req_id,
            path: path.to_string(),
            kind: kind.to_string(),
            mime: mime.to_string(),
        });
        self.as_mut().flush_backlog();
    }

    fn row_count(&self, _parent: &qobject::QModelIndex) -> i32 {
        i32::try_from(self.rust().state.rows().len()).unwrap_or(i32::MAX)
    }

    fn data(&self, index: &qobject::QModelIndex, role: i32) -> qobject::QVariant {
        cell_to_variant(self.rust().state.cell(index.row() as usize, role))
    }

    fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut h = QHash::<QHashPair_i32_QByteArray>::default();
        h.insert(ROLE_SENDER_JID, QByteArray::from("senderJid"));
        h.insert(ROLE_SENDER_NAME, QByteArray::from("senderName"));
        h.insert(ROLE_AVATAR_URL, QByteArray::from("avatarUrl"));
        h.insert(ROLE_STATUS_ID, QByteArray::from("statusId"));
        h.insert(ROLE_KIND, QByteArray::from("kind"));
        h.insert(ROLE_BODY, QByteArray::from("body"));
        h.insert(ROLE_MEDIA_URL, QByteArray::from("mediaUrl"));
        h.insert(ROLE_TS_MS, QByteArray::from("tsMs"));
        h.insert(ROLE_SEEN, QByteArray::from("seen"));
        h.insert(ROLE_MUTED, QByteArray::from("muted"));
        h
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::StatusModel>,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl EventSink for QtSink {
    fn emit(&self, ev: DomainEvent) -> bool {
        let admitted = self
            .gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .admit(Instant::now());
        self.backlog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ev);
        if !admitted {
            if self
                .gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .claim_trailing()
            {
                let thread = self.thread.clone();
                let gate = self.gate.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(COALESCE_WINDOW);
                    gate.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear_trailing();
                    let _ = thread.queue(|mut o| o.as_mut().flush_backlog());
                });
            }
            return true;
        }
        self.thread
            .queue(|mut o| o.as_mut().flush_backlog())
            .is_ok()
    }
}

impl cxx_qt::Initialize for qobject::StatusModel {
    fn initialize(mut self: Pin<&mut Self>) {
        let sink = Arc::new(QtSink {
            thread: self.as_mut().qt_thread(),
            gate: self.as_mut().rust_mut().gate.clone(),
            backlog: self.as_mut().rust_mut().backlog.clone(),
        });
        hub().subscribe(sink);
        self.as_mut().try_auto_open();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn open() -> Connection {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        std::mem::forget(dir);
        conn
    }

    fn seed_status(conn: &Connection, id: &str, sender: &str, ts_ms: i64, body: &str) {
        crate::store::status::upsert_status(
            conn,
            &crate::store::status::StatusRow {
                status_id: id.into(),
                sender_jid: sender.into(),
                ts_ms,
                kind: "text".into(),
                body: body.into(),
                media_id: None,
                privacy: "contacts".into(),
                revoked: false,
                expired: false,
                seen: false,
                recipients: Vec::new(),
            },
        );
    }

    #[test]
    fn self_status_rows_first() {
        let conn = open();
        let avatar_dir = tempfile::tempdir().unwrap();
        let avatar_path = avatar_dir.path().join("self.jpg");
        std::fs::write(&avatar_path, b"\xff\xd8fake").unwrap();
        std::mem::forget(avatar_dir);
        conn.execute(
            "INSERT INTO account(id, pn, avatar_path) VALUES ('acc', '5511000000000', ?1)",
            [avatar_path.to_string_lossy().into_owned()],
        )
        .unwrap();
        let now_ms = 1_800_000_000_000i64;
        seed_status(&conn, "other1", "a@s.whatsapp.net", now_ms, "newer other");
        seed_status(
            &conn,
            "own1",
            "5511000000000@s.whatsapp.net",
            now_ms - 3_600_000,
            "mine",
        );
        let state = StatusListState::load(&conn, now_ms);
        assert_eq!(state.rows().len(), 2);
        assert_eq!(
            state.rows()[0].status_id,
            "own1",
            "self section sorts first"
        );
        assert_eq!(state.rows()[1].status_id, "other1");
        assert_eq!(
            state.cell(0, ROLE_SENDER_JID),
            Cell::Text("5511000000000@s.whatsapp.net".into())
        );
        assert_eq!(state.cell(0, ROLE_STATUS_ID), Cell::Text("own1".into()));
        assert_eq!(state.cell(1, ROLE_BODY), Cell::Text("newer other".into()));
        // Self rows take the account picture as their avatar.
        assert_eq!(
            state.cell(0, ROLE_AVATAR_URL),
            Cell::Text(format!("file://{}", avatar_path.to_string_lossy()))
        );
    }

    #[test]
    fn muted_seen_and_name_roles() {
        let conn = open();
        conn.execute(
            "INSERT INTO contacts(jid, saved_name) VALUES ('a@s.whatsapp.net', 'Ann')",
            [],
        )
        .unwrap();
        let now_ms = 1_800_000_000_000i64;
        seed_status(&conn, "s1", "a@s.whatsapp.net", now_ms, "hi");
        crate::store::status::set_muted(&conn, "a@s.whatsapp.net", true);
        assert!(crate::store::status::mark_sender_seen(
            &conn,
            "a@s.whatsapp.net"
        ));
        let state = StatusListState::load(&conn, now_ms);
        assert_eq!(state.rows().len(), 1);
        assert_eq!(state.cell(0, ROLE_SENDER_NAME), Cell::Text("Ann".into()));
        assert_eq!(state.cell(0, ROLE_MUTED), Cell::Bool(true));
        assert_eq!(state.cell(0, ROLE_SEEN), Cell::Bool(true));
        assert_eq!(state.cell(0, ROLE_KIND), Cell::Text("text".into()));
        assert_eq!(state.cell(99, ROLE_BODY), Cell::Text(String::new()));
    }

    #[test]
    fn senders_json_groups_by_sender_own_first() {
        let conn = open();
        conn.execute(
            "INSERT INTO account(id, pn) VALUES ('acc', '5511000000000')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO contacts(jid, saved_name) VALUES ('a@s.whatsapp.net', 'Ann')",
            [],
        )
        .unwrap();
        let now_ms = 1_800_000_000_000i64;
        // Ann: two statuses (older seen, newer unseen); self: one.
        seed_status(
            &conn,
            "a-old",
            "a@s.whatsapp.net",
            now_ms - 7_200_000,
            "old",
        );
        seed_status(
            &conn,
            "a-new",
            "a@s.whatsapp.net",
            now_ms - 3_600_000,
            "new",
        );
        seed_status(
            &conn,
            "own1",
            "5511000000000@s.whatsapp.net",
            now_ms - 10_800_000,
            "mine",
        );
        conn.execute("UPDATE statuses SET seen = 1 WHERE status_id = 'a-old'", [])
            .unwrap();
        crate::store::status::set_muted(&conn, "a@s.whatsapp.net", true);
        let state = StatusListState::load(&conn, now_ms);
        let v: serde_json::Value = serde_json::from_str(&state.senders_json()).expect("valid JSON");
        let arr = v.as_array().expect("sender array");
        assert_eq!(arr.len(), 2, "one entry per sender: {v}");
        // Self sender first even though its status is the oldest.
        assert_eq!(arr[0]["senderJid"], "5511000000000@s.whatsapp.net");
        assert_eq!(arr[0]["isOwn"], true);
        assert_eq!(arr[0]["statuses"][0]["statusId"], "own1");
        // Ann: grouped, muted, one unseen, statuses oldest-first (viewer order).
        assert_eq!(arr[1]["senderJid"], "a@s.whatsapp.net");
        assert_eq!(arr[1]["senderName"], "Ann");
        assert_eq!(arr[1]["isOwn"], false);
        assert_eq!(arr[1]["muted"], true);
        assert_eq!(arr[1]["unseenCount"], 1);
        assert_eq!(arr[1]["latestTsMs"], now_ms - 3_600_000);
        assert_eq!(arr[1]["statuses"].as_array().unwrap().len(), 2);
        assert_eq!(arr[1]["statuses"][0]["statusId"], "a-old");
        assert_eq!(arr[1]["statuses"][0]["seen"], true);
        assert_eq!(arr[1]["statuses"][1]["statusId"], "a-new");
        assert_eq!(arr[1]["statuses"][1]["seen"], false);
        assert_eq!(arr[1]["statuses"][1]["body"], "new");
    }

    #[test]
    fn upload_completion_matches_pending_request() {
        use crate::backend::messages::{ErrorCode, ModelDelta};
        let ready = vec![DomainEvent::Delta(ModelDelta::MediaReady {
            media_id: "abc123".into(),
        })];
        assert!(matches!(
            upload_outcome(&ready, 7),
            Some(Ok(id)) if id == "abc123"
        ));
        // No pending upload: a stray MediaReady is not ours.
        assert!(upload_outcome(&ready, 0).is_none());
        let failed = vec![DomainEvent::Delta(ModelDelta::SendResult {
            req_id: 7,
            error: Some(ErrorCode::Storage),
        })];
        assert!(matches!(upload_outcome(&failed, 7), Some(Err(()))));
        // A SendResult for another request does not settle ours.
        let other = vec![DomainEvent::Delta(ModelDelta::SendResult {
            req_id: 8,
            error: Some(ErrorCode::Storage),
        })];
        assert!(upload_outcome(&other, 7).is_none());
    }
}
