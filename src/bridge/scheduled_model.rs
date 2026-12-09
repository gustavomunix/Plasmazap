// SPDX-License-Identifier: GPL-3.0-or-later
//! `ScheduledModel`: QML pending-scheduled list over
//! `store::scheduled` (Task 33, local scheduling). Roles follow the
//! brief (`id`, `chat`, `body`, `dueTsMs`, `quotedId`); scheduling and
//! cancelling fire-and-forget `Command`s on the hub (the actor persists
//! locally and the due sweep sends from this device). All reloads use
//! begin/end reset — pending volume is tiny next to chats.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QString};
use rusqlite::Connection;

use crate::backend::messages::{Command, DomainEvent, EventSink, hub, next_req_id};
use crate::bridge::chat_list_model::{COALESCE_WINDOW, Cell, SinkGate, cell_to_variant};
use crate::store::CachedConn;
use crate::store::scheduled::{self, ScheduledRow};

pub const ROLE_ID: i32 = 256;
pub const ROLE_CHAT: i32 = 257;
pub const ROLE_BODY: i32 = 258;
pub const ROLE_DUE_TS_MS: i32 = 259;
pub const ROLE_QUOTED_ID: i32 = 260;

/// Plain-data pending list: `list_pending` output for one chat filter
/// (empty filter = every chat), due-ordered.
#[derive(Debug, Default)]
pub struct ScheduledListState {
    rows: Vec<ScheduledRow>,
}

impl ScheduledListState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load(conn: &Connection, chat_filter: &str) -> Self {
        let filter = (!chat_filter.is_empty()).then_some(chat_filter);
        Self {
            rows: scheduled::list_pending(conn, filter),
        }
    }

    pub fn rows(&self) -> &[ScheduledRow] {
        &self.rows
    }

    pub fn cell(&self, row: usize, role: i32) -> Cell {
        let Some(view) = self.rows.get(row) else {
            return Cell::Text(String::new());
        };
        match role {
            ROLE_ID => Cell::Text(view.id.clone()),
            ROLE_CHAT => Cell::Text(view.chat.clone()),
            ROLE_BODY => Cell::Text(view.body.clone()),
            ROLE_DUE_TS_MS => Cell::Int(view.due_ts_ms),
            ROLE_QUOTED_ID => Cell::Text(view.quoted_id.clone().unwrap_or_default()),
            _ => Cell::Text(String::new()),
        }
    }
}

// Verified list-model shape: notes §B (inherit + overrides), §A (Threading),
// §E (QML element), mirroring `StatusModel`.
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
        type ScheduledModel = super::ScheduledModelRust;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut ScheduledModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut ScheduledModel>);

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &ScheduledModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &ScheduledModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &ScheduledModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_name = "openDatabase"]
        fn open_database(self: Pin<&mut ScheduledModel>, path: &QString, key_hex: &QString)
        -> bool;
        #[qinvokable]
        #[cxx_name = "refreshNow"]
        fn refresh_now(self: Pin<&mut ScheduledModel>);
        /// Scope the list to one chat ("" = every chat).
        #[qinvokable]
        #[cxx_name = "setChatFilter"]
        fn set_chat_filter(self: Pin<&mut ScheduledModel>, chat: &QString);
        /// Persist one local scheduled message for `chat` (sends from
        /// this device at `due_ts_ms`; `quotedId` "" = no quote).
        #[qinvokable]
        #[cxx_name = "schedule"]
        fn schedule(
            self: Pin<&mut ScheduledModel>,
            chat: &QString,
            body: &QString,
            quoted_id: &QString,
            due_ts_ms: i64,
        );
        /// Cancel one pending scheduled message by row id.
        #[qinvokable]
        #[cxx_name = "cancel"]
        fn cancel(self: Pin<&mut ScheduledModel>, id: &QString);
    }

    impl cxx_qt::Threading for ScheduledModel {}
    impl cxx_qt::Initialize for ScheduledModel {}
}

pub struct ScheduledModelRust {
    state: ScheduledListState,
    chat_filter: String,
    db: CachedConn,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for ScheduledModelRust {
    fn default() -> Self {
        Self {
            state: ScheduledListState::new(),
            chat_filter: String::new(),
            db: CachedConn::new(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl qobject::ScheduledModel {
    /// SAFETY (all uses): the handle is only replaced by `db.set`
    /// (`open_database`, `try_auto_open`) or dropped by `db.clear`
    /// (`forget_db`); no method holding the derived `&Connection` calls
    /// those before it is done.
    fn db_ptr(mut self: Pin<&mut Self>) -> Option<*const Connection> {
        self.as_mut().rust_mut().db.ptr()
    }

    fn reload_reset(mut self: Pin<&mut Self>, conn: &Connection) {
        let filter = self.as_mut().rust_mut().chat_filter.clone();
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state = ScheduledListState::load(conn, &filter);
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
        self.as_mut().rust_mut().db.clear();
        if self.as_mut().rust_mut().state.rows().is_empty() {
            return;
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state = ScheduledListState::new();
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
        let relevant = events.iter().any(|ev| {
            matches!(
                ev,
                DomainEvent::DatabaseReady
                    | DomainEvent::Delta(
                        crate::backend::messages::ModelDelta::ScheduledChanged { .. }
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

    fn set_chat_filter(mut self: Pin<&mut Self>, chat: &QString) {
        self.as_mut().rust_mut().chat_filter = chat.to_string();
        self.as_mut().try_auto_open();
        if let Some(ptr) = self.as_mut().db_ptr() {
            // SAFETY: `ptr` is this model's cached handle; `reload_reset`
            // never calls `db.set`/`db.clear`.
            let conn: &Connection = unsafe { &*ptr };
            self.as_mut().reload_reset(conn);
        }
    }

    fn schedule(
        mut self: Pin<&mut Self>,
        chat: &QString,
        body: &QString,
        quoted_id: &QString,
        due_ts_ms: i64,
    ) {
        let quoted = quoted_id.to_string();
        hub().send(Command::ScheduleMessage {
            req_id: next_req_id(),
            chat: chat.to_string(),
            body: body.to_string(),
            quoted_id: (!quoted.is_empty()).then_some(quoted),
            due_ts_ms,
        });
        self.as_mut().flush_backlog();
    }

    fn cancel(mut self: Pin<&mut Self>, id: &QString) {
        hub().send(Command::CancelScheduled { id: id.to_string() });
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
        h.insert(ROLE_ID, QByteArray::from("id"));
        h.insert(ROLE_CHAT, QByteArray::from("chat"));
        h.insert(ROLE_BODY, QByteArray::from("body"));
        h.insert(ROLE_DUE_TS_MS, QByteArray::from("dueTsMs"));
        h.insert(ROLE_QUOTED_ID, QByteArray::from("quotedId"));
        h
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::ScheduledModel>,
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

impl cxx_qt::Initialize for qobject::ScheduledModel {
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

    fn seed(conn: &Connection, id: &str, chat: &str, body: &str, due: i64, quoted: Option<&str>) {
        scheduled::insert_scheduled(
            conn,
            &ScheduledRow {
                id: id.into(),
                chat: chat.into(),
                body: body.into(),
                quoted_id: quoted.map(str::to_string),
                due_ts_ms: due,
                done: false,
            },
        );
    }

    #[test]
    fn pending_rows_due_ordered_with_roles() {
        let conn = open();
        seed(&conn, "s2", "a@s.whatsapp.net", "second", 2000, None);
        seed(&conn, "s1", "a@s.whatsapp.net", "first", 1000, Some("q9"));
        seed(&conn, "s3", "b@s.whatsapp.net", "other chat", 1500, None);
        // Done rows never list.
        conn.execute("UPDATE scheduled_local SET done = 1 WHERE id = 's3'", [])
            .unwrap();
        let state = ScheduledListState::load(&conn, "");
        assert_eq!(state.rows().len(), 2);
        assert_eq!(state.cell(0, ROLE_ID), Cell::Text("s1".into()));
        assert_eq!(
            state.cell(0, ROLE_CHAT),
            Cell::Text("a@s.whatsapp.net".into())
        );
        assert_eq!(state.cell(0, ROLE_BODY), Cell::Text("first".into()));
        assert_eq!(state.cell(0, ROLE_DUE_TS_MS), Cell::Int(1000));
        assert_eq!(state.cell(0, ROLE_QUOTED_ID), Cell::Text("q9".into()));
        assert_eq!(state.cell(1, ROLE_ID), Cell::Text("s2".into()));
        assert_eq!(state.cell(1, ROLE_QUOTED_ID), Cell::Text(String::new()));
        assert_eq!(state.cell(99, ROLE_BODY), Cell::Text(String::new()));
        // Per-chat filter scopes the list.
        let filtered = ScheduledListState::load(&conn, "b@s.whatsapp.net");
        assert!(filtered.rows().is_empty());
    }
}
