// SPDX-License-Identifier: GPL-3.0-or-later
//! `PrivacyModel`: QML blocklist + privacy-settings surface (Task 29).
//!
//! The blocklist is a `QAbstractListModel` over the `blocked` cache
//! (roles `jid`, `name`, `avatarUrl`, `blockedTsMs`, name-sorted like
//! the contact list). Privacy settings ride along as the cached
//! category→value map, read through the `setting(category)` invokable
//! and written through `setSetting` (the wire strings are the crate's:
//! categories `last`, `online`, `profile`, `status`, `groupadd`,
//! `readreceipts`, `calladd`, `messages`, `defense`). Every mutating
//! invokable only sends its backend `Command`; the model reloads from
//! the store when the matching delta lands, never optimistically.
//!
//! Same Qt face as `contact_model` (notes §B/§E): reloads via reset,
//! fed by `DatabaseReady` and the `BlocklistChanged`/`PrivacyChanged`/
//! `AvatarChanged` deltas through the hub sink.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QString};
use rusqlite::Connection;

use crate::backend::messages::{Command, DomainEvent, EventSink, ModelDelta, hub, next_req_id};
use crate::bridge::chat_list_model::{COALESCE_WINDOW, Cell, SinkGate, cell_to_variant};
use crate::store::{CachedConn, avatars, chats, names, privacy};

pub const ROLE_JID: i32 = 256;
pub const ROLE_NAME: i32 = 257;
pub const ROLE_AVATAR_URL: i32 = 258;
pub const ROLE_BLOCKED_TS_MS: i32 = 259;

/// Plain-data blocklist row, enriched for display.
#[derive(Debug, Clone, PartialEq)]
pub struct BlocklistView {
    pub jid: String,
    pub name: String,
    pub avatar_url: String,
    pub blocked_ts_ms: i64,
}

/// Headless state: blocklist rows plus the settings map.
#[derive(Default)]
pub struct PrivacyState {
    rows: Vec<BlocklistView>,
    settings: Vec<(String, String)>,
    /// T38: a full reload landed (distinguishes "never fetched" and
    /// "server did not send this category" from an empty value).
    loaded: bool,
}

/// T38: crate-proved value list for a privacy category (spike S1:
/// `PrivacyCategory::is_valid_value`); empty for unknown categories
/// so combos never offer a value the crate would ignore.
pub fn valid_privacy_values(category: &str) -> Vec<String> {
    use whatsapp_rust::wacore::iq::privacy::{PrivacyCategory, PrivacyValue};
    let cat = PrivacyCategory::from(category);
    if matches!(cat, PrivacyCategory::Other(_)) {
        return Vec::new();
    }
    [
        "all",
        "contacts",
        "none",
        "contact_blacklist",
        "match_last_seen",
        "known",
        "off",
        "on_standard",
    ]
    .into_iter()
    .filter(|v| cat.is_valid_value(&PrivacyValue::from(*v)))
    .map(str::to_string)
    .collect()
}

pub fn is_valid_privacy_combo(category: &str, value: &str) -> bool {
    valid_privacy_values(category).iter().any(|v| v == value)
}

impl PrivacyState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn rows(&self) -> &[BlocklistView] {
        &self.rows
    }

    pub fn settings(&self) -> &[(String, String)] {
        &self.settings
    }

    /// Cached value for `category` (wire name), or `""` when unset.
    pub fn setting(&self, category: &str) -> String {
        self.settings
            .iter()
            .find(|(c, _)| c == category)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    /// Full reload from the caches, name-sorted (Qt wraps it in reset).
    pub fn replace(&mut self, conn: &Connection) {
        let mut rows: Vec<BlocklistView> = privacy::blocked_all(conn)
            .into_iter()
            .map(|row| {
                let canon = chats::resolve_canonical(conn, &row.jid);
                let avatar = avatars::avatar_url_for(conn, avatars::AvatarOwner::Contact, &canon);
                let avatar = if avatar.is_empty() {
                    avatars::avatar_url_for(conn, avatars::AvatarOwner::Chat, &canon)
                } else {
                    avatar
                };
                BlocklistView {
                    jid: row.jid,
                    name: names::resolve_display_name(conn, &canon),
                    avatar_url: avatar,
                    blocked_ts_ms: row.ts_ms,
                }
            })
            .collect();
        rows.sort_by_key(|r| r.name.to_lowercase());
        self.rows = rows;
        self.settings = privacy::privacy_all(conn);
        self.loaded = true;
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.settings.clear();
        self.loaded = false;
    }

    /// T38: `"ok"` when the category has a cached server value,
    /// `"unavailable"` when never fetched or absent from the map —
    /// an honest unknown, never masquerading as an empty value.
    pub fn setting_state(&self, category: &str) -> &'static str {
        if self.loaded && self.settings.iter().any(|(c, _)| c == category) {
            "ok"
        } else {
            "unavailable"
        }
    }

    pub fn setting_available(&self, category: &str) -> bool {
        self.setting_state(category) == "ok"
    }

    pub fn cell(&self, idx: usize, role: i32) -> Cell {
        let Some(r) = self.rows.get(idx) else {
            return Cell::Text(String::new());
        };
        match role {
            ROLE_JID => Cell::Text(r.jid.clone()),
            ROLE_NAME => Cell::Text(r.name.clone()),
            ROLE_AVATAR_URL => Cell::Text(r.avatar_url.clone()),
            ROLE_BLOCKED_TS_MS => Cell::Int(r.blocked_ts_ms),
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
        type PrivacyModel = super::PrivacyModelRust;
        // (no qproperties: the list plus the invokables below are the
        // whole interface)

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut PrivacyModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut PrivacyModel>);
        #[inherit]
        #[cxx_name = "index"]
        unsafe fn index(
            self: &PrivacyModel,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &PrivacyModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &PrivacyModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &PrivacyModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_name = "openDatabase"]
        fn open_database(self: Pin<&mut PrivacyModel>, path: &QString, key_hex: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "refreshNow"]
        fn refresh_now(self: Pin<&mut PrivacyModel>);

        // Task 29 invokables: each only sends its backend `Command`;
        // the model reloads when the matching delta lands.
        #[qinvokable]
        #[cxx_name = "refreshSettings"]
        fn refresh_settings(self: Pin<&mut PrivacyModel>);
        #[qinvokable]
        #[cxx_name = "setSetting"]
        fn set_setting(self: Pin<&mut PrivacyModel>, category: &QString, value: &QString);
        #[qinvokable]
        #[cxx_name = "setting"]
        fn setting(self: Pin<&mut PrivacyModel>, category: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "settingState"]
        fn setting_state(self: Pin<&mut PrivacyModel>, category: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "settingAvailable"]
        fn setting_available(self: Pin<&mut PrivacyModel>, category: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "validValues"]
        fn valid_values(self: Pin<&mut PrivacyModel>, category: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "block"]
        fn block(self: Pin<&mut PrivacyModel>, jid: &QString);
        #[qinvokable]
        #[cxx_name = "unblock"]
        fn unblock(self: Pin<&mut PrivacyModel>, jid: &QString);
        #[qinvokable]
        #[cxx_name = "refreshBlocklist"]
        fn refresh_blocklist(self: Pin<&mut PrivacyModel>);

        /// The cached settings map changed (reload- or logout-driven);
        /// QML re-reads values through `setting(category)` on receipt.
        /// Verified signal-emit shape against cxx-qt 0.8 (see
        /// `notifier.rs`).
        #[qsignal]
        #[cxx_name = "settingsChanged"]
        fn settings_changed(self: Pin<&mut PrivacyModel>);
    }

    impl cxx_qt::Threading for PrivacyModel {}
    impl cxx_qt::Initialize for PrivacyModel {}
}

pub struct PrivacyModelRust {
    state: PrivacyState,
    /// Lazily-opened, reused handle (same contract as `ContactModel`).
    db: CachedConn,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for PrivacyModelRust {
    fn default() -> Self {
        Self {
            state: PrivacyState::new(),
            db: CachedConn::new(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl qobject::PrivacyModel {
    /// Raw cached handle for one call sequence. SAFETY: the handle is only
    /// replaced by `db.set` or dropped by `db.clear`; no method holding the
    /// derived `&Connection` calls those before it is done.
    fn db_ptr(mut self: Pin<&mut Self>) -> Option<*const Connection> {
        self.as_mut().rust_mut().db.ptr()
    }

    fn reload_reset(mut self: Pin<&mut Self>, conn: &Connection) {
        let before = self.as_ref().rust().state.settings().to_vec();
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.replace(conn);
        unsafe {
            self.as_mut().end_reset_model();
        }
        if before != self.as_ref().rust().state.settings() {
            self.as_mut().settings_changed();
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

    /// Forget the database (logout/account wipe) and empty everything.
    fn forget_db(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().db.clear();
        let had_settings = !self.as_mut().rust_mut().state.settings().is_empty();
        if self.as_mut().rust_mut().state.rows().is_empty() && !had_settings {
            return;
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.clear();
        unsafe {
            self.as_mut().end_reset_model();
        }
        if had_settings {
            self.as_mut().settings_changed();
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
                    | DomainEvent::ContactChanged { .. }
                    | DomainEvent::BusinessNameChanged { .. }
                    | DomainEvent::Delta(ModelDelta::BlocklistChanged)
                    | DomainEvent::Delta(ModelDelta::PrivacyChanged)
                    | DomainEvent::Delta(ModelDelta::AvatarChanged { .. })
            )
        });
        if !relevant {
            return;
        }
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; the reload path
        // never calls `db.set`/`db.clear`.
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

    fn refresh_settings(self: Pin<&mut Self>) {
        let _ = self;
        hub().send(Command::RefreshPrivacy {
            req_id: next_req_id(),
        });
    }

    fn set_setting(self: Pin<&mut Self>, category: &QString, value: &QString) {
        let _ = self;
        hub().send(Command::SetPrivacy {
            req_id: next_req_id(),
            category: category.to_string(),
            value: value.to_string(),
        });
    }

    fn setting(mut self: Pin<&mut Self>, category: &QString) -> QString {
        // Drain pending deltas first so the answer reflects the store.
        self.as_mut().flush_backlog();
        QString::from(
            self.as_ref()
                .rust()
                .state
                .setting(&category.to_string())
                .as_str(),
        )
    }

    fn setting_state(mut self: Pin<&mut Self>, category: &QString) -> QString {
        self.as_mut().flush_backlog();
        QString::from(
            self.as_ref()
                .rust()
                .state
                .setting_state(&category.to_string()),
        )
    }

    fn setting_available(mut self: Pin<&mut Self>, category: &QString) -> bool {
        self.as_mut().flush_backlog();
        self.as_ref()
            .rust()
            .state
            .setting_available(&category.to_string())
    }

    fn valid_values(self: Pin<&mut Self>, category: &QString) -> QString {
        let _ = self;
        QString::from(
            valid_privacy_values(&category.to_string())
                .join(",")
                .as_str(),
        )
    }

    fn block(self: Pin<&mut Self>, jid: &QString) {
        let _ = self;
        hub().send(Command::BlockUser {
            req_id: next_req_id(),
            jid: jid.to_string(),
        });
    }

    fn unblock(self: Pin<&mut Self>, jid: &QString) {
        let _ = self;
        hub().send(Command::UnblockUser {
            jid: jid.to_string(),
        });
    }

    fn refresh_blocklist(self: Pin<&mut Self>) {
        let _ = self;
        hub().send(Command::RefreshBlocklist {
            req_id: next_req_id(),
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
        h.insert(ROLE_AVATAR_URL, QByteArray::from("avatarUrl"));
        h.insert(ROLE_BLOCKED_TS_MS, QByteArray::from("blockedTsMs"));
        h
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::PrivacyModel>,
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

impl cxx_qt::Initialize for qobject::PrivacyModel {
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
    use super::{
        PrivacyState, ROLE_AVATAR_URL, ROLE_BLOCKED_TS_MS, ROLE_JID, ROLE_NAME,
        is_valid_privacy_combo, valid_privacy_values,
    };
    use crate::bridge::chat_list_model::Cell;
    use crate::store::contacts::{ContactRow, upsert_contact};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn state_rows_sorted_with_roles_and_settings() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "b@s.whatsapp.net".into(),
                saved_name: "Beta".into(),
                ..ContactRow::default()
            },
        );
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "a@s.whatsapp.net".into(),
                saved_name: "Ann".into(),
                ..ContactRow::default()
            },
        );
        crate::store::privacy::set_blocked(&conn, "b@s.whatsapp.net", true).unwrap();
        crate::store::privacy::set_blocked(&conn, "a@s.whatsapp.net", true).unwrap();
        crate::store::privacy::set_privacy(&conn, "last", "contacts").unwrap();

        let mut s = PrivacyState::new();
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.name.clone()).collect::<Vec<_>>(),
            ["Ann", "Beta"]
        );
        assert_eq!(s.cell(0, ROLE_JID), Cell::Text("a@s.whatsapp.net".into()));
        assert_eq!(s.cell(1, ROLE_NAME), Cell::Text("Beta".into()));
        assert_eq!(s.cell(0, ROLE_AVATAR_URL), Cell::Text(String::new()));
        assert!(matches!(s.cell(0, ROLE_BLOCKED_TS_MS), Cell::Int(ts) if ts > 0));
        assert_eq!(s.setting("last"), "contacts");
        assert_eq!(s.setting("online"), "");
        assert_eq!(s.settings(), [("last".to_string(), "contacts".to_string())]);
    }
    #[test]
    fn t38_unavailable_is_not_an_empty_value() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::privacy::set_privacy(&conn, "last", "contacts").unwrap();
        let mut s = PrivacyState::new();
        // Never loaded: honest unavailable, not a blank combo value.
        assert_eq!(s.setting_state("last"), "unavailable");
        s.replace(&conn);
        assert_eq!(s.setting_state("last"), "ok");
        assert_eq!(s.setting("last"), "contacts");
        // Loaded but the server never sent `online`: still unavailable.
        assert_eq!(s.setting_state("online"), "unavailable");
    }

    #[test]
    fn t38_valid_values_are_the_crates_not_the_pages() {
        // `messages` exists (S1) with all|contacts only; blacklist is
        // never valid there or on `calladd`.
        assert_eq!(valid_privacy_values("messages"), ["all", "contacts"]);
        assert!(!valid_privacy_values("calladd").contains(&"contact_blacklist".to_string()));
        assert!(valid_privacy_values("last").contains(&"contact_blacklist".to_string()));
        assert_eq!(valid_privacy_values("readreceipts"), ["all", "none"]);
        assert!(valid_privacy_values("bogus").is_empty());
        assert!(!is_valid_privacy_combo("messages", "contact_blacklist"));
        assert!(is_valid_privacy_combo("last", "contact_blacklist"));
    }
}
