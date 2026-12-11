// SPDX-License-Identifier: GPL-3.0-or-later
//! `ContactModel`: QML contact list over `store::contacts`, fed by
//! `ContactChanged` domain events.
//!
//! Same Qt face as `chat_list_model` (notes §A/§B/§E): only `begin_insert_rows`
//! and `data_changed` on the steady-state path, full reloads via reset. There
//! is no `list_contacts` store query (Task 2 only added `upsert_contact`), so
//! the model reads the `contacts` table directly; display names prefer
//! `saved_name`, then `push_name`, then the JID itself.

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
pub const ROLE_ABOUT: i32 = 258;
/// T38: peer's Meta username (`""` = unknown).
pub const ROLE_USERNAME: i32 = 259;
/// T38: real cached avatar (`file://` URL, empty when none).
pub const ROLE_AVATAR_URL: i32 = 260;
/// T38: business identity present (business name or profile).
pub const ROLE_IS_BUSINESS: i32 = 261;
/// T38: business display name.
pub const ROLE_BUSINESS_NAME: i32 = 262;
/// T38: a cached business profile row exists.
pub const ROLE_HAS_BUSINESS_PROFILE: i32 = 263;

/// Plain-data contact row, sorted by display name (case-insensitive).
#[derive(Debug, Clone, PartialEq)]
pub struct ContactView {
    pub jid: String,
    pub name: String,
    pub about: String,
    pub username: String,
    pub avatar_url: String,
    pub business_name: String,
    pub is_business: bool,
    pub has_business_profile: bool,
}

/// T38: media/link/document rows of one chat for the info drawer
/// (JSON `[{id, kind, mediaId, ts}]`, newest first). `kind_filter`
/// empty lists every media kind; results never cross chats.
pub fn chat_media_json(conn: &Connection, jid: &str, kind_filter: &str) -> String {
    let canon = chats::resolve_canonical(conn, jid);
    let (sql, params): (String, Vec<String>) = if kind_filter.is_empty() {
        (
            "SELECT id, kind, COALESCE(media_id,''), ts FROM messages              WHERE chat = ?1 AND media_id IS NOT NULL ORDER BY ts DESC, rowid DESC LIMIT 200"
                .to_string(),
            vec![canon],
        )
    } else {
        (
            "SELECT id, kind, COALESCE(media_id,''), ts FROM messages              WHERE chat = ?1 AND media_id IS NOT NULL AND kind = ?2 ORDER BY ts DESC, rowid DESC LIMIT 200"
                .to_string(),
            vec![canon, kind_filter.to_string()],
        )
    };
    let items: Vec<serde_json::Value> = conn
        .prepare_cached(&sql)
        .and_then(|mut q| {
            q.query_map(rusqlite::params_from_iter(params.iter()), |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "kind": r.get::<_, String>(1)?,
                    "mediaId": r.get::<_, String>(2)?,
                    "ts": r.get::<_, i64>(3)?,
                }))
            })
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        })
        .unwrap_or_default();
    serde_json::Value::Array(items).to_string()
}

impl ContactView {
    fn display_name(saved: &str, push: &str, jid: &str) -> String {
        if !saved.is_empty() {
            saved.to_string()
        } else if !push.is_empty() {
            push.to_string()
        } else {
            jid.to_string()
        }
    }
}

/// Planned single-row change (same bracketing contract as the other models).
#[derive(Debug, Clone)]
pub enum ContactPlan {
    Insert { row: ContactView, pos: usize },
    Update { row: ContactView, idx: usize },
    Missing,
}

pub struct ContactState {
    rows: Vec<ContactView>,
    ops: Vec<ModelOp>,
    /// Last security code with the JID it was issued for (Task 27
    /// fix): the QML dialog must not show one global value that could
    /// belong to a different contact than the one requested.
    security_code: Option<(String, String)>,
    /// New-chat search filter (Task 27): lowercase prefix matched
    /// against display name, JID and about (plus digit-prefix of the
    /// JID user part for phone-shaped queries). Empty shows all.
    filter: String,
}

impl Default for ContactState {
    fn default() -> Self {
        Self::new()
    }
}

impl ContactState {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            ops: Vec::new(),
            security_code: None,
            filter: String::new(),
        }
    }

    pub fn rows(&self) -> &[ContactView] {
        &self.rows
    }

    fn read_all(conn: &Connection) -> Vec<ContactView> {
        let mut rows = conn
            .prepare(
                "SELECT jid, push_name, saved_name, about, \
                 COALESCE(username,''), COALESCE(business_name,'') FROM contacts",
            )
            .and_then(|mut q| {
                q.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|(jid, push, saved, about, username, business_name)| {
                let canon = chats::resolve_canonical(conn, &jid);
                let mut avatar = crate::store::avatars::avatar_url_for(
                    conn,
                    crate::store::avatars::AvatarOwner::Contact,
                    &canon,
                );
                if avatar.is_empty() {
                    avatar = crate::store::avatars::avatar_url_for(
                        conn,
                        crate::store::avatars::AvatarOwner::Chat,
                        &canon,
                    );
                }
                let has_profile = crate::store::business::get_profile(conn, &canon).is_some();
                ContactView {
                    name: ContactView::display_name(&saved, &push, &jid),
                    jid,
                    about,
                    username,
                    avatar_url: avatar,
                    is_business: has_profile || !business_name.trim().is_empty(),
                    business_name,
                    has_business_profile: has_profile,
                }
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|a| a.name.to_lowercase());
        rows
    }

    /// Record the latest `(jid, grouped code)` pair.
    pub fn note_security_code(&mut self, jid: &str, code: &str) {
        self.security_code = Some((jid.to_string(), code.to_string()));
    }

    /// The recorded `(jid, code)` pair, if any code was delivered.
    pub fn security_code(&self) -> Option<&(String, String)> {
        self.security_code.as_ref()
    }

    /// Set the search filter (stored lowercased/trimmed; the next
    /// `replace` applies it).
    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.trim().to_lowercase();
    }

    fn matches_filter(view: &ContactView, filter: &str) -> bool {
        if filter.is_empty() {
            return true;
        }
        if view.name.to_lowercase().starts_with(filter)
            || view.jid.to_lowercase().starts_with(filter)
            || view.about.to_lowercase().starts_with(filter)
        {
            return true;
        }
        // Phone-shaped filter: digits prefix the JID user part.
        let digits: String = filter.chars().filter(|c| c.is_ascii_digit()).collect();
        !digits.is_empty()
            && view
                .jid
                .split('@')
                .next()
                .is_some_and(|user| user.starts_with(&digits))
    }

    /// Full reload, name-sorted and filter-scoped (Qt wraps it in
    /// begin/end reset).
    pub fn replace(&mut self, conn: &Connection) {
        let filter = self.filter.clone();
        self.rows = Self::read_all(conn)
            .into_iter()
            .filter(|v| Self::matches_filter(v, &filter))
            .collect();
    }

    /// Drop all rows (logout/account wipe); the next auto-open reloads.
    /// The search filter resets too, so a stale query cannot hide rows
    /// for the next account/session.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.ops.clear();
        self.filter.clear();
        self.security_code = None;
    }

    /// Whether the canon JID is currently displayed (used to spot a
    /// row that renamed out of the active filter).
    pub fn contains_jid(&self, jid: &str) -> bool {
        self.rows.iter().any(|r| r.jid == jid)
    }

    pub fn plan_change(&self, conn: &Connection, jid: &str) -> ContactPlan {
        let canon = chats::resolve_canonical(conn, jid);
        let row = Self::read_all(conn)
            .into_iter()
            .find(|r| r.jid == canon && Self::matches_filter(r, &self.filter));
        let Some(row) = row else {
            return ContactPlan::Missing;
        };
        if let Some(idx) = self.rows.iter().position(|r| r.jid == row.jid) {
            return ContactPlan::Update { row, idx };
        }
        let pos = self
            .rows
            .iter()
            .position(|e| row.name.to_lowercase() < e.name.to_lowercase())
            .unwrap_or(self.rows.len());
        ContactPlan::Insert { row, pos }
    }

    pub fn commit_change(&mut self, plan: ContactPlan) {
        match plan {
            ContactPlan::Missing => {}
            ContactPlan::Update { row, idx } => {
                self.rows[idx] = row;
                self.ops.push(ModelOp::DataChanged {
                    first: idx as i32,
                    last: idx as i32,
                });
            }
            ContactPlan::Insert { row, pos } => {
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
            ROLE_ABOUT => Cell::Text(r.about.clone()),
            ROLE_USERNAME => Cell::Text(r.username.clone()),
            ROLE_AVATAR_URL => Cell::Text(r.avatar_url.clone()),
            ROLE_IS_BUSINESS => Cell::Bool(r.is_business),
            ROLE_BUSINESS_NAME => Cell::Text(r.business_name.clone()),
            ROLE_HAS_BUSINESS_PROFILE => Cell::Bool(r.has_business_profile),
            _ => Cell::Text(String::new()),
        }
    }
}

// Qt face: notes §B/§E, same shape as `chat_list_model`.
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
        // Task 27: last security code delivered by the backend
        // (`SecurityCode` delta), grouped digits or empty.
        #[qproperty(QString, security_code)]
        #[qproperty(QString, security_code_jid)]
        type ContactModel = super::ContactModelRust;

        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut ContactModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut ContactModel>);
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut ContactModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut ContactModel>);
        #[inherit]
        #[cxx_name = "index"]
        unsafe fn index(
            self: &ContactModel,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;
        #[inherit]
        #[cxx_name = "dataChanged"]
        unsafe fn data_changed(
            self: Pin<&mut ContactModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
        );

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &ContactModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &ContactModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &ContactModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_name = "openDatabase"]
        fn open_database(self: Pin<&mut ContactModel>, path: &QString, key_hex: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "refreshNow"]
        fn refresh_now(self: Pin<&mut ContactModel>);

        // Task 27: new-chat search. Filters the local list at once and
        // asks the backend for phone/username hits; `searchDone`
        // fires when the backend's `ContactSearchDone` delta lands
        // (after the filtered reload), `securityCode` carries the
        // grouped code for the verification dialog.
        #[qinvokable]
        #[cxx_name = "search"]
        fn search(self: Pin<&mut ContactModel>, query: &QString);

        #[qinvokable]
        #[cxx_name = "chatMedia"]
        fn chat_media(self: Pin<&mut ContactModel>, jid: &QString, kind: &QString) -> QString;

        #[qsignal]
        #[cxx_name = "searchDone"]
        fn search_done(self: Pin<&mut ContactModel>);
    }

    impl cxx_qt::Threading for ContactModel {}
    impl cxx_qt::Initialize for ContactModel {}
}

pub struct ContactModelRust {
    security_code: QString,
    security_code_jid: QString,
    state: ContactState,
    /// Lazily-opened, reused handle (F1b item 7.1): one `open_p1` per
    /// model, not one per flush/reload.
    db: CachedConn,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for ContactModelRust {
    fn default() -> Self {
        Self {
            security_code: QString::default(),
            security_code_jid: QString::default(),
            state: ContactState::new(),
            db: CachedConn::new(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl qobject::ContactModel {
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
        let DomainEvent::ContactChanged { jid, .. } = ev else {
            return;
        };
        let plan = self.as_mut().rust_mut().state.plan_change(conn, jid);
        match plan {
            ContactPlan::Missing => {
                // A displayed row that renamed out of the active
                // filter (plan is filter-scoped) must not stay stale:
                // full reload, the only removal primitive this model
                // has (no ModelOp remove variant in the shared enum).
                let canon = chats::resolve_canonical(conn, jid);
                if self.as_mut().rust_mut().state.contains_jid(&canon) {
                    self.as_mut().reload_reset(conn);
                }
            }
            ContactPlan::Update { row, idx } => {
                self.as_mut()
                    .rust_mut()
                    .state
                    .commit_change(ContactPlan::Update { row, idx });
                let _ = self.as_mut().rust_mut().state.take_ops();
                let invalid = QModelIndex::default();
                unsafe {
                    let top = self.as_mut().index(idx as i32, 0, &invalid);
                    let bottom = self.as_mut().index(idx as i32, 0, &invalid);
                    self.as_mut().data_changed(&top, &bottom);
                }
            }
            ContactPlan::Insert { row, pos } => {
                let at = pos as i32;
                let invalid = QModelIndex::default();
                unsafe {
                    self.as_mut().begin_insert_rows(&invalid, at, at);
                }
                self.as_mut()
                    .rust_mut()
                    .state
                    .commit_change(ContactPlan::Insert { row, pos });
                let _ = self.as_mut().rust_mut().state.take_ops();
                unsafe {
                    self.as_mut().end_insert_rows();
                }
            }
        }
    }

    /// Claim the actor-published database when this model has none yet
    /// (mirrors `ChatListModel::try_auto_open`; explicit `openDatabase`
    /// calls always win).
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
        // Task 27 deltas that need no DB (security code, search-done
        // signal) must not be dropped just because no database is open
        // yet; row traffic still waits for a handle.
        // SAFETY: `ptr` is this model's cached handle; the apply path
        // never calls `db.set`/`db.clear` (only `forget_db` does, and it
        // already returned above).
        let conn: Option<&Connection> = self.as_mut().db_ptr().map(|ptr| unsafe { &*ptr });
        for ev in &events {
            match ev {
                // Task 27: backend search finished — reload the
                // filtered list (remote hits were upserted there),
                // then tell QML the search completed.
                DomainEvent::Delta(ModelDelta::ContactSearchDone { .. }) => {
                    if let Some(conn) = conn {
                        self.as_mut().reload_reset(conn);
                    }
                    self.as_mut().search_done();
                }
                DomainEvent::Delta(ModelDelta::SecurityCode { jid, code }) => {
                    self.as_mut().rust_mut().state.note_security_code(jid, code);
                    self.as_mut().set_security_code_jid(QString::from(jid));
                    self.as_mut().set_security_code(QString::from(code));
                }
                _ => {
                    if let Some(conn) = conn {
                        self.as_mut().apply_one(conn, ev);
                    }
                }
            }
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

    fn chat_media(mut self: Pin<&mut Self>, jid: &QString, kind: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        // SAFETY: same cached-handle contract as `open_database`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&chat_media_json(conn, &jid.to_string(), &kind.to_string()))
    }

    fn search(mut self: Pin<&mut Self>, query: &QString) {
        let query = query.to_string();
        self.as_mut().rust_mut().state.set_filter(&query);
        self.as_mut().try_auto_open();
        if let Some(ptr) = self.as_mut().db_ptr() {
            // SAFETY: same cached-handle contract as `open_database`.
            let conn: &Connection = unsafe { &*ptr };
            self.as_mut().reload_reset(conn);
        }
        // Empty query = clear the filter only; the backend would
        // answer with an empty result anyway, so skip the roundtrip.
        // (Debouncing phone-shaped keystrokes is the QML caller's job.)
        if !query.trim().is_empty() {
            hub().send(Command::SearchContacts {
                req_id: next_req_id(),
                query,
            });
        }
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
        h.insert(ROLE_NAME, QByteArray::from("displayName"));
        h.insert(ROLE_ABOUT, QByteArray::from("about"));
        h.insert(ROLE_USERNAME, QByteArray::from("username"));
        h.insert(ROLE_AVATAR_URL, QByteArray::from("avatarUrl"));
        h.insert(ROLE_IS_BUSINESS, QByteArray::from("isBusiness"));
        h.insert(ROLE_BUSINESS_NAME, QByteArray::from("businessName"));
        h.insert(
            ROLE_HAS_BUSINESS_PROFILE,
            QByteArray::from("hasBusinessProfile"),
        );
        h
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::ContactModel>,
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
            // Parked: schedule one trailing flush per burst (F1b item 7.5)
            // so the last event is never stranded without further traffic.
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

impl cxx_qt::Initialize for qobject::ContactModel {
    fn initialize(mut self: Pin<&mut Self>) {
        let sink = Arc::new(QtSink {
            thread: self.as_mut().qt_thread(),
            gate: self.as_mut().rust_mut().gate.clone(),
            backlog: self.as_mut().rust_mut().backlog.clone(),
        });
        hub().subscribe(sink);
        // Same late-startup story as `ChatListModel`: claim the database now
        // when already published, else on `DatabaseReady`/flush re-check.
        self.as_mut().try_auto_open();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::contacts::{self, ContactRow};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn contact(jid: &str, push: &str, saved: &str) -> contacts::ContactRow {
        contacts::ContactRow {
            jid: jid.into(),
            push_name: push.into(),
            saved_name: saved.into(),
            ..ContactRow::default()
        }
    }

    #[test]
    fn display_name_prefers_saved_then_push_then_jid() {
        assert_eq!(ContactView::display_name("Saved", "Push", "j"), "Saved");
        assert_eq!(ContactView::display_name("", "Push", "j"), "Push");
        assert_eq!(ContactView::display_name("", "", "j"), "j");
    }

    #[test]
    fn reload_lists_sorted_and_change_upserts_single_op() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        contacts::upsert_contact(&conn, &contact("b@x", "Beta", ""));
        contacts::upsert_contact(&conn, &contact("a@x", "Ann", "Annie"));
        let mut s = ContactState::new();
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.name.clone()).collect::<Vec<_>>(),
            ["Annie", "Beta"]
        );
        // New contact inserts sorted with a single insert op.
        contacts::upsert_contact(&conn, &contact("c@x", "Cat", "Aaron"));
        let plan = s.plan_change(&conn, "c@x");
        assert!(matches!(plan, ContactPlan::Insert { pos: 0, .. }));
        s.commit_change(plan);
        assert_eq!(s.rows()[0].jid, "c@x");
        assert_eq!(
            s.take_ops(),
            [ModelOp::BeginInsertRows { first: 0, last: 0 }]
        );
        // Known contact updates in place with a single dataChanged op.
        contacts::upsert_contact(&conn, &contact("b@x", "Beta II", ""));
        let plan = s.plan_change(&conn, "b@x");
        assert!(matches!(plan, ContactPlan::Update { .. }));
        s.commit_change(plan);
        assert_eq!(s.rows()[2].name, "Beta II");
        assert_eq!(s.take_ops(), [ModelOp::DataChanged { first: 2, last: 2 }]);
        assert_eq!(s.cell(0, ROLE_NAME), Cell::Text("Aaron".into()));
    }

    #[test]
    fn search_filter_matches_name_jid_and_phone_digits() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        contacts::upsert_contact(
            &conn,
            &contacts::ContactRow {
                jid: "5511987654321@s.whatsapp.net".to_string(),
                push_name: "Ann Push".to_string(),
                saved_name: "Annie".to_string(),
                about: "busy".to_string(),
                ..ContactRow::default()
            },
        );
        contacts::upsert_contact(&conn, &contact("beta@x", "Beta", ""));
        let mut s = ContactState::new();
        s.set_filter("ann");
        s.replace(&conn);
        assert_eq!(s.rows().len(), 1);
        assert_eq!(s.rows()[0].name, "Annie");
        // Phone-shaped filter matches the JID user part digits.
        s.set_filter("+55 11");
        s.replace(&conn);
        assert_eq!(s.rows().len(), 1);
        assert_eq!(s.rows()[0].jid, "5511987654321@s.whatsapp.net");
        // Clearing the filter restores the full list.
        s.set_filter("");
        s.replace(&conn);
        assert_eq!(s.rows().len(), 2);
        assert!(s.contains_jid("beta@x"));
        assert!(!s.contains_jid("ghost@x"));
        // clear() also resets the filter (logout must not hide rows
        // for the next session).
        s.set_filter("ann");
        s.clear();
        s.replace(&conn);
        assert_eq!(s.rows().len(), 2);
    }

    #[test]
    fn security_code_pair_retains_its_jid() {
        let mut s = ContactState::new();
        assert_eq!(s.security_code(), None);
        s.note_security_code("5511987654321@s.whatsapp.net", "12345 67890");
        assert_eq!(
            s.security_code(),
            Some(&(
                "5511987654321@s.whatsapp.net".to_string(),
                "12345 67890".to_string()
            ))
        );
        s.clear();
        assert_eq!(s.security_code(), None);
    }

    #[test]
    fn unknown_contact_plans_missing() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let s = ContactState::new();
        assert!(matches!(
            s.plan_change(&conn, "ghost@x"),
            ContactPlan::Missing
        ));
    }
    #[test]
    fn t38_contact_roles_username_avatar_business() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        contacts::upsert_contact(
            &conn,
            &ContactRow {
                jid: "biz@s.whatsapp.net".into(),
                saved_name: "Shop".into(),
                business_name: "Shop LLC".into(),
                username: "shopuser".into(),
                ..ContactRow::default()
            },
        );
        let media = dir.path().join("media");
        let path =
            crate::store::avatars::write_avatar(&media, "biz@s.whatsapp.net", "pic1", b"\xff\xd8s")
                .unwrap();
        crate::store::avatars::record_avatar(
            &conn,
            crate::store::avatars::AvatarOwner::Contact,
            "biz@s.whatsapp.net",
            "pic1",
            &path,
        );
        crate::store::business::upsert_business_profile(
            &conn,
            &crate::store::business::BusinessProfileRow {
                jid: "biz@s.whatsapp.net".into(),
                name: "Shop LLC".into(),
                description: "things".into(),
                cover_id: None,
            },
        );
        let mut s = ContactState::new();
        s.replace(&conn);
        assert_eq!(s.rows().len(), 1);
        assert!(matches!(s.cell(0, ROLE_USERNAME, ), Cell::Text(ref v) if v == "shopuser"));
        let avatar = s.cell(0, ROLE_AVATAR_URL);
        assert!(
            matches!(&avatar, Cell::Text(v) if v.starts_with("file://")),
            "{avatar:?}"
        );
        assert!(matches!(s.cell(0, ROLE_IS_BUSINESS,), Cell::Bool(true)));
        assert!(matches!(s.cell(0, ROLE_BUSINESS_NAME, ), Cell::Text(ref v) if v == "Shop LLC"));
        assert!(matches!(
            s.cell(0, ROLE_HAS_BUSINESS_PROFILE,),
            Cell::Bool(true)
        ));
    }

    #[test]
    fn t38_chat_media_query_only_chat_and_kind() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let msg =
            |chat: &str, id: &str, kind: &str, media: &str| crate::store::messages::MessageRow {
                chat: chat.into(),
                id: id.into(),
                sender: "peer@s.whatsapp.net".into(),
                ts: 10,
                kind: kind.into(),
                body: String::new(),
                media_id: Some(media.into()),
                ..Default::default()
            };
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: "a@s.whatsapp.net".into(),
                ..Default::default()
            },
        );
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: "b@s.whatsapp.net".into(),
                ..Default::default()
            },
        );
        crate::store::messages::upsert_message(
            &conn,
            &msg("a@s.whatsapp.net", "m1", "image", "img-a"),
        );
        crate::store::messages::upsert_message(
            &conn,
            &msg("a@s.whatsapp.net", "m2", "video", "vid-a"),
        );
        crate::store::messages::upsert_message(
            &conn,
            &msg("b@s.whatsapp.net", "m3", "image", "img-b"),
        );
        let v: serde_json::Value =
            serde_json::from_str(&chat_media_json(&conn, "a@s.whatsapp.net", "image")).unwrap();
        let ids: Vec<&str> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["m1"]);
        assert_eq!(v[0]["mediaId"], "img-a");
    }
}
