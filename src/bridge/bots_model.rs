// SPDX-License-Identifier: GPL-3.0-or-later
//! `BotsModel`: QML bot directory over the backend's in-memory cache
//! (Task 35).
//!
//! Display-only: the pinned crate facade only lists bots
//! (`Client::bots().list()`), so rows carry `jid`, `name`,
//! `avatarUrl` and `description` and opening a chat is never faked.
//! The directory is transient (no store file): `refresh()` sends
//! `Command::RefreshBots`, the backend caches the fetched rows in
//! memory, and the `BotsChanged` delta reloads them here. A failed
//! refresh keeps the previous rows and surfaces `errorText` for the
//! page's inline message.
//!
//! Same Qt face as `contact_model` (notes §B/§E): reloads via reset,
//! fed by deltas through the hub sink with the shared coalesce gate.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QString};

use crate::backend::bots::{BotEntry, cached_bots};
use crate::backend::messages::{
    Command, DomainEvent, ErrorCode, EventSink, ModelDelta, hub, next_req_id,
};
use crate::bridge::chat_list_model::{COALESCE_WINDOW, Cell, SinkGate, cell_to_variant};

pub const ROLE_JID: i32 = 256;
pub const ROLE_NAME: i32 = 257;
pub const ROLE_AVATAR_URL: i32 = 258;
pub const ROLE_DESCRIPTION: i32 = 259;

/// Headless directory state: cached rows plus the last refresh error
/// (kept alongside the rows so a failed refresh never blanks the page).
#[derive(Debug, Default)]
pub struct BotsState {
    rows: Vec<BotEntry>,
    last_error: Option<ErrorCode>,
}

impl BotsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn rows(&self) -> &[BotEntry] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn last_error(&self) -> Option<ErrorCode> {
        self.last_error.clone()
    }

    /// Replace the rows from a successful fetch (clears the error).
    pub fn replace(&mut self, rows: Vec<BotEntry>) {
        self.rows = rows;
        self.last_error = None;
    }

    /// Drop all rows and the error (logout/account wipe).
    pub fn clear(&mut self) {
        self.rows.clear();
        self.last_error = None;
    }

    /// Record a failed refresh; rows stay on screen.
    pub fn note_error(&mut self, error: ErrorCode) {
        self.last_error = Some(error);
    }

    /// Forget the recorded error (optimistic clear when retrying).
    pub fn clear_error(&mut self) {
        self.last_error = None;
    }

    pub fn cell(&self, idx: usize, role: i32) -> Cell {
        let Some(r) = self.rows.get(idx) else {
            return Cell::Text(String::new());
        };
        match role {
            ROLE_JID => Cell::Text(r.jid.clone()),
            ROLE_NAME => Cell::Text(r.name.clone()),
            ROLE_AVATAR_URL => Cell::Text(r.avatar_url.clone()),
            ROLE_DESCRIPTION => Cell::Text(r.description.clone()),
            _ => Cell::Text(String::new()),
        }
    }
}

/// User-visible refresh-failure text (`""` while there is no error).
fn error_text_for(error: Option<ErrorCode>) -> String {
    match error {
        None => String::new(),
        Some(_) => crate::kde_shim::ffi::kde_i18nc(
            "@info",
            "Could not refresh the bot directory. Check your connection and try again.",
        )
        .to_string(),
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

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QString, error_text)]
        type BotsModel = super::BotsModelRust;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut BotsModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut BotsModel>);
        #[inherit]
        #[cxx_name = "index"]
        unsafe fn index(
            self: &BotsModel,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &BotsModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &BotsModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &BotsModel) -> QHash_i32_QByteArray;

        /// Ask the backend to re-fetch the directory; the model
        /// reloads when the `BotsChanged` delta lands, never
        /// optimistically.
        #[qinvokable]
        #[cxx_name = "refresh"]
        fn refresh(self: Pin<&mut BotsModel>);
    }

    impl cxx_qt::Threading for BotsModel {}
    impl cxx_qt::Initialize for BotsModel {}
}

pub struct BotsModelRust {
    state: BotsState,
    error_text: QString,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for BotsModelRust {
    fn default() -> Self {
        Self {
            state: BotsState::new(),
            error_text: QString::default(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl qobject::BotsModel {
    fn sync_error(mut self: Pin<&mut Self>) {
        let text = error_text_for(self.rust().state.last_error());
        self.as_mut().set_error_text(QString::from(text));
    }

    /// Reload the rows from the backend cache between resets and
    /// re-sync the error property (success clears it).
    fn reload_reset(mut self: Pin<&mut Self>) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.replace(cached_bots());
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().sync_error();
    }

    fn clear_reset(mut self: Pin<&mut Self>) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.clear();
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().sync_error();
    }

    fn flush_backlog(mut self: Pin<&mut Self>) {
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
            self.as_mut().clear_reset();
            return;
        }
        for ev in &events {
            let DomainEvent::Delta(ModelDelta::BotsChanged { error, .. }) = ev else {
                continue;
            };
            match error {
                None => self.as_mut().reload_reset(),
                Some(e) => {
                    self.as_mut().rust_mut().state.note_error(e.clone());
                    self.as_mut().sync_error();
                }
            }
        }
    }

    fn refresh(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().state.clear_error();
        self.as_mut().sync_error();
        hub().send(Command::RefreshBots {
            req_id: next_req_id(),
        });
    }

    fn row_count(&self, _parent: &qobject::QModelIndex) -> i32 {
        i32::try_from(self.rust().state.len()).unwrap_or(i32::MAX)
    }

    fn data(&self, index: &qobject::QModelIndex, role: i32) -> qobject::QVariant {
        cell_to_variant(self.rust().state.cell(index.row() as usize, role))
    }

    fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut h = QHash::<QHashPair_i32_QByteArray>::default();
        h.insert(ROLE_JID, QByteArray::from("jid"));
        h.insert(ROLE_NAME, QByteArray::from("name"));
        h.insert(ROLE_AVATAR_URL, QByteArray::from("avatarUrl"));
        h.insert(ROLE_DESCRIPTION, QByteArray::from("description"));
        h
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::BotsModel>,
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

impl cxx_qt::Initialize for qobject::BotsModel {
    fn initialize(mut self: Pin<&mut Self>) {
        let sink = Arc::new(QtSink {
            thread: self.as_mut().qt_thread(),
            gate: self.as_mut().rust_mut().gate.clone(),
            backlog: self.as_mut().rust_mut().backlog.clone(),
        });
        hub().subscribe(sink);
        // Show whatever the backend already cached (a refresh from an
        // earlier visit to this section this process); the page's own
        // refresh() on completion fetches fresh rows.
        self.as_mut().reload_reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::chat_list_model::Cell;

    fn sample_rows() -> Vec<BotEntry> {
        vec![
            BotEntry {
                jid: "10000000000000@bot".to_string(),
                name: "persona-default".to_string(),
                avatar_url: String::new(),
                description: String::new(),
            },
            BotEntry {
                jid: "20000000000000@bot".to_string(),
                name: "Try me".to_string(),
                avatar_url: "file:///tmp/bot.png".to_string(),
                description: "A handy bot".to_string(),
            },
        ]
    }

    #[test]
    fn bots_state_cells_by_role() {
        let mut state = BotsState::new();
        assert!(state.is_empty());
        state.replace(sample_rows());
        assert_eq!(state.len(), 2);
        assert_eq!(
            state.cell(0, ROLE_JID),
            Cell::Text("10000000000000@bot".to_string())
        );
        assert_eq!(state.cell(1, ROLE_NAME), Cell::Text("Try me".to_string()));
        assert_eq!(
            state.cell(1, ROLE_AVATAR_URL),
            Cell::Text("file:///tmp/bot.png".to_string())
        );
        assert_eq!(
            state.cell(1, ROLE_DESCRIPTION),
            Cell::Text("A handy bot".to_string())
        );
        // Out-of-range rows and unknown roles read as empty, never panic.
        assert_eq!(state.cell(9, ROLE_NAME), Cell::Text(String::new()));
        assert_eq!(state.cell(0, 999), Cell::Text(String::new()));
        assert_eq!(state.last_error(), None);
    }

    #[test]
    fn bots_state_error_keeps_rows_and_replace_clears_it() {
        let mut state = BotsState::new();
        state.replace(sample_rows());
        state.note_error(ErrorCode::Link);
        assert_eq!(state.last_error(), Some(ErrorCode::Link));
        assert_eq!(state.len(), 2);

        state.replace(sample_rows());
        assert_eq!(state.last_error(), None);
        assert_eq!(state.len(), 2);
    }
}
