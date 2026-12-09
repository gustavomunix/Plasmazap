// SPDX-License-Identifier: GPL-3.0-or-later
//! `NewsletterModel`: QML channel list over `store::newsletters` joined
//! with the `chats`/`messages` timeline rows, fed by
//! `ModelDelta::NewsletterChanged` / `NewsletterMessagesInserted`.
//!
//! Same Qt face as `contact_model` (notes §A/§B/§E): only
//! `begin_insert_rows` and `data_changed` on the steady-state path,
//! full reloads via reset (a left channel leaves via reload, mirroring
//! `ChatListModel`'s `ChatDeleted` handling). Rows sort by recent
//! activity (`chats.last_ts` desc, then name); an in-place update never
//! moves a row, so order converges on the next reload.
//!
//! Commands (`refresh`/`follow`/`unfollow`/`create`/`update`/
//! `loadMessages`/`react`) go to the backend actor over the hub; the
//! resulting store writes come back as deltas above.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString};
use rusqlite::Connection;

use crate::backend::messages::{Command, DomainEvent, EventSink, ModelDelta, hub, next_req_id};
use crate::bridge::chat_list_model::{COALESCE_WINDOW, Cell, ModelOp, SinkGate, cell_to_variant};
use crate::store::{CachedConn, chats};

pub const ROLE_JID: i32 = 256;
pub const ROLE_NAME: i32 = 257;
pub const ROLE_DESCRIPTION: i32 = 258;
pub const ROLE_SUBSCRIBER_COUNT: i32 = 259;
pub const ROLE_AVATAR_URL: i32 = 260;
pub const ROLE_ROLE: i32 = 261;
pub const ROLE_LAST_TS_MS: i32 = 262;
pub const ROLE_PREVIEW: i32 = 263;

/// Plain-data channel row. `last_ts` is store seconds; the `lastTsMs`
/// role converts (the store keeps seconds everywhere).
#[derive(Debug, Clone, PartialEq)]
pub struct NewsletterView {
    pub jid: String,
    pub name: String,
    pub description: String,
    pub subscribers: i64,
    pub avatar_url: String,
    pub role: String,
    pub last_ts: i64,
    pub preview: String,
}

/// Planned single-row change (same bracketing contract as the other models).
#[derive(Debug, Clone)]
pub enum NewsletterPlan {
    Insert { row: NewsletterView, pos: usize },
    Update { row: NewsletterView, idx: usize },
    Missing,
}

pub struct NewsletterState {
    rows: Vec<NewsletterView>,
    ops: Vec<ModelOp>,
}

impl Default for NewsletterState {
    fn default() -> Self {
        Self::new()
    }
}

impl NewsletterState {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            ops: Vec::new(),
        }
    }

    pub fn rows(&self) -> &[NewsletterView] {
        &self.rows
    }

    pub fn contains(&self, jid: &str) -> bool {
        self.rows.iter().any(|r| r.jid == jid)
    }

    fn read_all(conn: &Connection) -> Vec<NewsletterView> {
        conn.prepare_cached(
            "SELECT n.jid, n.name, n.description, n.subscribers,
                    COALESCE(n.picture_id, ''),
                    n.role,
                    COALESCE(c.last_ts, 0),
                    COALESCE((SELECT body FROM messages WHERE chat = n.jid AND revoked = 0
                              ORDER BY ts DESC, rowid DESC LIMIT 1), '')
             FROM newsletters n
             LEFT JOIN chats c ON c.jid = n.jid
             ORDER BY COALESCE(c.last_ts, 0) DESC, n.name COLLATE NOCASE ASC, n.jid ASC",
        )
        .and_then(|mut q| {
            q.query_map([], |r| {
                Ok(NewsletterView {
                    jid: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    subscribers: r.get(3)?,
                    avatar_url: r.get(4)?,
                    role: r.get(5)?,
                    last_ts: r.get(6)?,
                    preview: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
    }

    /// Full reload, recency-sorted (Qt wraps it in begin/end reset).
    pub fn replace(&mut self, conn: &Connection) {
        self.rows = Self::read_all(conn);
    }

    /// Drop all rows (logout/account wipe); the next auto-open reloads.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.ops.clear();
    }

    /// `a` sorts strictly before `b` (the `read_all` order).
    fn sorts_before(a: &NewsletterView, b: &NewsletterView) -> bool {
        if a.last_ts != b.last_ts {
            return a.last_ts > b.last_ts;
        }
        let an = a.name.to_lowercase();
        let bn = b.name.to_lowercase();
        an < bn || (an == bn && a.jid < b.jid)
    }

    pub fn plan_change(&self, conn: &Connection, jid: &str) -> NewsletterPlan {
        let canon = chats::resolve_canonical(conn, jid);
        let row = Self::read_all(conn).into_iter().find(|r| r.jid == canon);
        let Some(row) = row else {
            return NewsletterPlan::Missing;
        };
        if let Some(idx) = self.rows.iter().position(|r| r.jid == row.jid) {
            return NewsletterPlan::Update { row, idx };
        }
        let pos = self
            .rows
            .iter()
            .position(|e| Self::sorts_before(&row, e))
            .unwrap_or(self.rows.len());
        NewsletterPlan::Insert { row, pos }
    }

    pub fn commit_change(&mut self, plan: NewsletterPlan) {
        match plan {
            NewsletterPlan::Missing => {}
            NewsletterPlan::Update { row, idx } => {
                self.rows[idx] = row;
                self.ops.push(ModelOp::DataChanged {
                    first: idx as i32,
                    last: idx as i32,
                });
            }
            NewsletterPlan::Insert { row, pos } => {
                self.rows.insert(pos, row);
                self.ops.push(ModelOp::BeginInsertRows {
                    first: pos as i32,
                    last: pos as i32,
                });
            }
        }
    }

    pub fn take_ops(&mut self) -> Vec<ModelOp> {
        std::mem::take(&mut self.ops)
    }

    pub fn cell(&self, idx: usize, role: i32) -> Cell {
        let Some(r) = self.rows.get(idx) else {
            return Cell::Text(String::new());
        };
        match role {
            ROLE_JID => Cell::Text(r.jid.clone()),
            ROLE_NAME => Cell::Text(r.name.clone()),
            ROLE_DESCRIPTION => Cell::Text(r.description.clone()),
            ROLE_SUBSCRIBER_COUNT => Cell::Int(r.subscribers),
            ROLE_AVATAR_URL => Cell::Text(r.avatar_url.clone()),
            ROLE_ROLE => Cell::Text(r.role.clone()),
            ROLE_LAST_TS_MS => Cell::Int(r.last_ts.saturating_mul(1000)),
            ROLE_PREVIEW => Cell::Text(r.preview.clone()),
            _ => Cell::Text(String::new()),
        }
    }
}

// Qt face: notes §B/§E, same shape as `contact_model`.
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
        type NewsletterModel = super::NewsletterModelRust;
        // (no qproperties: the list is the whole interface)

        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut NewsletterModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut NewsletterModel>);
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut NewsletterModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut NewsletterModel>);
        #[inherit]
        #[cxx_name = "index"]
        unsafe fn index(
            self: &NewsletterModel,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;
        #[inherit]
        #[cxx_name = "dataChanged"]
        unsafe fn data_changed(
            self: Pin<&mut NewsletterModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
        );

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &NewsletterModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &NewsletterModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &NewsletterModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_name = "openDatabase"]
        fn open_database(
            self: Pin<&mut NewsletterModel>,
            path: &QString,
            key_hex: &QString,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "refreshNow"]
        fn refresh_now(self: Pin<&mut NewsletterModel>);
        #[qinvokable]
        #[cxx_name = "refresh"]
        fn refresh(self: Pin<&mut NewsletterModel>);
        #[qinvokable]
        #[cxx_name = "follow"]
        fn follow(self: Pin<&mut NewsletterModel>, jid: &QString);
        #[qinvokable]
        #[cxx_name = "unfollow"]
        fn unfollow(self: Pin<&mut NewsletterModel>, jid: &QString);
        #[qinvokable]
        #[cxx_name = "create"]
        fn create(self: Pin<&mut NewsletterModel>, name: &QString, description: &QString);
        #[qinvokable]
        #[cxx_name = "update"]
        fn update(
            self: Pin<&mut NewsletterModel>,
            jid: &QString,
            name: &QString,
            description: &QString,
        );
        #[qinvokable]
        #[cxx_name = "loadMessages"]
        fn load_messages(self: Pin<&mut NewsletterModel>, jid: &QString);
        #[qinvokable]
        #[cxx_name = "react"]
        fn react(self: Pin<&mut NewsletterModel>, jid: &QString, msg_id: &QString, emoji: &QString);
    }

    impl cxx_qt::Threading for NewsletterModel {}
    impl cxx_qt::Initialize for NewsletterModel {}
}

pub struct NewsletterModelRust {
    state: NewsletterState,
    /// Lazily-opened, reused handle (same contract as `ContactModel`).
    db: CachedConn,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for NewsletterModelRust {
    fn default() -> Self {
        Self {
            state: NewsletterState::new(),
            db: CachedConn::new(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl qobject::NewsletterModel {
    /// Raw cached handle for one call sequence. SAFETY: the handle is only
    /// replaced by `db.set` or dropped by `db.clear`; no method holding the
    /// derived `&Connection` calls those before it is done.
    fn db_ptr(mut self: Pin<&mut Self>) -> Option<*const Connection> {
        self.as_mut().rust_mut().db.ptr()
    }

    fn reload_reset(mut self: Pin<&mut Self>, conn: &Connection) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.replace(conn);
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_reset_model();
        }
    }

    fn apply_one(mut self: Pin<&mut Self>, conn: &Connection, ev: &DomainEvent) {
        let jid = match ev {
            DomainEvent::Delta(ModelDelta::NewsletterChanged { jid })
            | DomainEvent::Delta(ModelDelta::NewsletterMessagesInserted { jid, .. }) => jid,
            _ => return,
        };
        let plan = self.as_mut().rust_mut().state.plan_change(conn, jid);
        match plan {
            NewsletterPlan::Missing => {
                // Left channel (or swept): reload so the row drops,
                // mirroring `ChatListModel`'s `ChatDeleted` handling.
                let canon = chats::resolve_canonical(conn, jid);
                if self.as_mut().rust_mut().state.contains(&canon) {
                    self.as_mut().reload_reset(conn);
                }
            }
            NewsletterPlan::Update { row, idx } => {
                self.as_mut()
                    .rust_mut()
                    .state
                    .commit_change(NewsletterPlan::Update { row, idx });
                let _ = self.as_mut().rust_mut().state.take_ops();
                let invalid = QModelIndex::default();
                unsafe {
                    let top = self.as_mut().index(idx as i32, 0, &invalid);
                    let bottom = self.as_mut().index(idx as i32, 0, &invalid);
                    self.as_mut().data_changed(&top, &bottom);
                }
            }
            NewsletterPlan::Insert { row, pos } => {
                let at = pos as i32;
                let invalid = QModelIndex::default();
                unsafe {
                    self.as_mut().begin_insert_rows(&invalid, at, at);
                }
                self.as_mut()
                    .rust_mut()
                    .state
                    .commit_change(NewsletterPlan::Insert { row, pos });
                let _ = self.as_mut().rust_mut().state.take_ops();
                unsafe {
                    self.as_mut().end_insert_rows();
                }
            }
        }
    }

    /// Claim the actor-published database when this model has none yet
    /// (mirrors `ContactModel::try_auto_open`).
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

    /// Forget the database (logout/account wipe) and empty the list.
    fn forget_db(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().db.clear();
        if self.as_mut().rust_mut().state.rows().is_empty() {
            return;
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.clear();
        let _ = self.as_mut().rust_mut().state.take_ops();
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
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; the apply path
        // never calls `db.set`/`db.clear` (only `forget_db` does, and it
        // already returned above).
        let conn: &Connection = unsafe { &*ptr };
        for ev in &events {
            self.as_mut().apply_one(conn, ev);
        }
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

    fn refresh(self: Pin<&mut Self>) {
        hub().send(Command::RefreshNewsletters {
            req_id: next_req_id(),
        });
    }

    fn follow(self: Pin<&mut Self>, jid: &QString) {
        hub().send(Command::FollowNewsletter {
            req_id: next_req_id(),
            jid: jid.to_string(),
        });
    }

    fn unfollow(self: Pin<&mut Self>, jid: &QString) {
        hub().send(Command::UnfollowNewsletter {
            jid: jid.to_string(),
        });
    }

    fn create(self: Pin<&mut Self>, name: &QString, description: &QString) {
        hub().send(Command::CreateNewsletter {
            req_id: next_req_id(),
            name: name.to_string(),
            description: description.to_string(),
        });
    }

    fn update(self: Pin<&mut Self>, jid: &QString, name: &QString, description: &QString) {
        hub().send(Command::UpdateNewsletter {
            req_id: next_req_id(),
            jid: jid.to_string(),
            name: name.to_string(),
            description: description.to_string(),
        });
    }

    fn load_messages(self: Pin<&mut Self>, jid: &QString) {
        hub().send(Command::LoadNewsletterMessages {
            jid: jid.to_string(),
            before_ts_ms: 0,
            count: 50,
        });
    }

    fn react(self: Pin<&mut Self>, jid: &QString, msg_id: &QString, emoji: &QString) {
        hub().send(Command::SendNewsletterReaction {
            jid: jid.to_string(),
            msg_id: msg_id.to_string(),
            emoji: emoji.to_string(),
        });
    }

    fn row_count(&self, _parent: &qobject::QModelIndex) -> i32 {
        i32::try_from(self.rust().state.rows().len()).unwrap_or(i32::MAX)
    }

    fn data(&self, index: &qobject::QModelIndex, role: i32) -> qobject::QVariant {
        cell_to_variant(self.rust().state.cell(index.row() as usize, role))
    }

    fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut h = QHash::<QHashPair_i32_QByteArray>::default();
        h.insert(ROLE_JID, QByteArray::from("jid"));
        h.insert(ROLE_NAME, QByteArray::from("name"));
        h.insert(ROLE_DESCRIPTION, QByteArray::from("description"));
        h.insert(ROLE_SUBSCRIBER_COUNT, QByteArray::from("subscriberCount"));
        h.insert(ROLE_AVATAR_URL, QByteArray::from("avatarUrl"));
        h.insert(ROLE_ROLE, QByteArray::from("role"));
        h.insert(ROLE_LAST_TS_MS, QByteArray::from("lastTsMs"));
        h.insert(ROLE_PREVIEW, QByteArray::from("preview"));
        h
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::NewsletterModel>,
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
            // Parked: schedule one trailing flush per burst (same
            // contract as `ContactModel`'s sink).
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

impl cxx_qt::Initialize for qobject::NewsletterModel {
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
    use crate::store::newsletters::{self, NewsletterRow};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn seed(conn: &rusqlite::Connection, jid: &str, name: &str, role: &str, subs: i64) {
        newsletters::upsert_newsletter(
            conn,
            &NewsletterRow {
                jid: jid.into(),
                name: name.into(),
                description: "about".into(),
                invite_code: None,
                subscribers: subs,
                picture_id: Some("/v/pic.enc".into()),
                role: role.into(),
            },
        );
        newsletters::ensure_newsletter_chat(conn, jid, name);
    }

    fn seed_message(conn: &rusqlite::Connection, jid: &str, id: &str, ts: i64, body: &str) {
        conn.execute(
            "INSERT INTO messages(chat, id, sender, ts, kind, body)
             VALUES (?1, ?2, ?1, ?3, 'text', ?4)",
            rusqlite::params![jid, id, ts, body],
        )
        .unwrap();
        conn.execute(
            "UPDATE chats SET last_ts = max(last_ts, ?2) WHERE jid = ?1",
            rusqlite::params![jid, ts],
        )
        .unwrap();
    }

    #[test]
    fn reload_sorted_by_recency_and_roles() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, "111@newsletter", "Older", "subscriber", 10);
        seed(&conn, "222@newsletter", "Newer", "owner", 20);
        seed_message(&conn, "111@newsletter", "1", 100, "old post");
        seed_message(&conn, "222@newsletter", "9", 200, "fresh post");

        let mut s = NewsletterState::new();
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.as_str()).collect::<Vec<_>>(),
            ["222@newsletter", "111@newsletter"]
        );
        // Roles: recency in ms, counts, avatar, preview from the timeline.
        assert_eq!(s.cell(0, ROLE_JID), Cell::Text("222@newsletter".into()));
        assert_eq!(s.cell(0, ROLE_NAME), Cell::Text("Newer".into()));
        assert_eq!(s.cell(0, ROLE_DESCRIPTION), Cell::Text("about".into()));
        assert_eq!(s.cell(0, ROLE_SUBSCRIBER_COUNT), Cell::Int(20));
        assert_eq!(s.cell(0, ROLE_AVATAR_URL), Cell::Text("/v/pic.enc".into()));
        assert_eq!(s.cell(0, ROLE_ROLE), Cell::Text("owner".into()));
        assert_eq!(s.cell(0, ROLE_LAST_TS_MS), Cell::Int(200_000));
        assert_eq!(s.cell(0, ROLE_PREVIEW), Cell::Text("fresh post".into()));
        assert_eq!(s.cell(1, ROLE_PREVIEW), Cell::Text("old post".into()));
    }

    #[test]
    fn plan_insert_update_and_missing_after_delete() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, "111@newsletter", "Daily", "subscriber", 1);
        let mut s = NewsletterState::new();
        s.replace(&conn);

        // Brand-new channel with the newest activity inserts at the head.
        seed(&conn, "222@newsletter", "Breaking", "subscriber", 2);
        seed_message(&conn, "222@newsletter", "5", 500, "just in");
        let plan = s.plan_change(&conn, "222@newsletter");
        assert!(matches!(plan, NewsletterPlan::Insert { pos: 0, .. }));
        s.commit_change(plan);
        assert_eq!(s.rows()[0].jid, "222@newsletter");
        assert_eq!(
            s.take_ops(),
            [ModelOp::BeginInsertRows { first: 0, last: 0 }]
        );

        // Metadata refresh updates the known row in place.
        seed(&conn, "111@newsletter", "Daily XL", "subscriber", 3);
        let plan = s.plan_change(&conn, "111@newsletter");
        assert!(matches!(plan, NewsletterPlan::Update { idx: 1, .. }));
        s.commit_change(plan);
        assert_eq!(s.rows()[1].name, "Daily XL");
        assert_eq!(s.take_ops(), [ModelOp::DataChanged { first: 1, last: 1 }]);

        // Left channel: plan reports Missing while the state still holds
        // the row (the Qt face then reloads). Unknown JIDs report too.
        assert!(newsletters::delete_newsletter(&conn, "111@newsletter"));
        assert!(matches!(
            s.plan_change(&conn, "111@newsletter"),
            NewsletterPlan::Missing
        ));
        assert!(matches!(
            s.plan_change(&conn, "404@newsletter"),
            NewsletterPlan::Missing
        ));
        assert!(s.contains("111@newsletter"));
    }

    #[test]
    fn equal_activity_tiebreaks_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, "111@newsletter", "beta", "subscriber", 1);
        seed(&conn, "222@newsletter", "Alpha", "subscriber", 1);
        seed_message(&conn, "111@newsletter", "1", 100, "b");
        seed_message(&conn, "222@newsletter", "1", 100, "a");
        let mut s = NewsletterState::new();
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["Alpha", "beta"]
        );
        // A third channel at the same instant inserts between them.
        seed(&conn, "333@newsletter", "alpha-2", "subscriber", 1);
        seed_message(&conn, "333@newsletter", "1", 100, "a2");
        let plan = s.plan_change(&conn, "333@newsletter");
        assert!(matches!(plan, NewsletterPlan::Insert { pos: 1, .. }));
    }

    #[test]
    fn preview_skips_revoked_newest_message() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn, "111@newsletter", "Daily", "subscriber", 1);
        seed_message(&conn, "111@newsletter", "1", 100, "kept post");
        conn.execute(
            "INSERT INTO messages(chat, id, sender, ts, kind, body, revoked)
             VALUES ('111@newsletter', '2', '111@newsletter', 200, 'text', '', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE chats SET last_ts = 200 WHERE jid = '111@newsletter'",
            [],
        )
        .unwrap();
        let mut s = NewsletterState::new();
        s.replace(&conn);
        assert_eq!(s.cell(0, ROLE_PREVIEW), Cell::Text("kept post".into()));
        assert_eq!(s.cell(0, ROLE_LAST_TS_MS), Cell::Int(200_000));
    }
}
