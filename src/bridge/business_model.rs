// SPDX-License-Identifier: GPL-3.0-or-later
//! `BusinessModel`: QML business profile + catalog over `store::business`.
//!
//! One list model, two modes: `fetchProfile(jid)` loads the single
//! profile row (roles `jid`/`name`/`description`/`coverUrl`, mirrored
//! into the `profileName`/`profileDescription`/`profileCoverUrl`/
//! `profileAvatarUrl` properties for the page header card), and
//! `fetchCatalog(jid, after)` loads the cached product rows (roles
//! `id`/`title`/`priceText`/`imageUrl`). Both invokables also dispatch
//! the matching backend `Command` via the hub; `BusinessChanged` deltas
//! reload the affected mode.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QString};
use rusqlite::Connection;

use crate::backend::messages::{Command, DomainEvent, EventSink, ModelDelta, hub};
use crate::bridge::chat_list_model::{COALESCE_WINDOW, Cell, SinkGate, cell_to_variant};
use crate::store::CachedConn;
use crate::store::business::{BusinessProfileRow, CatalogProductRow};

pub const ROLE_JID: i32 = 256;
pub const ROLE_NAME: i32 = 257;
pub const ROLE_DESCRIPTION: i32 = 258;
pub const ROLE_COVER_URL: i32 = 259;
pub const ROLE_ID: i32 = 260;
pub const ROLE_TITLE: i32 = 261;
pub const ROLE_PRICE_TEXT: i32 = 262;
pub const ROLE_IMAGE_URL: i32 = 263;

/// `coverUrl` role value: the stored cover id only when it is a URL.
fn cover_url(row: &BusinessProfileRow) -> String {
    row.cover_id
        .as_deref()
        .filter(|c| c.starts_with("http://") || c.starts_with("https://"))
        .unwrap_or_default()
        .to_string()
}

/// Plain-data model state: one profile and/or the product page.
#[derive(Debug, Default)]
pub struct BusinessState {
    profile: Option<BusinessProfileRow>,
    profile_avatar_url: String,
    products: Vec<CatalogProductRow>,
    catalog_mode: bool,
}

impl BusinessState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn profile(&self) -> Option<&BusinessProfileRow> {
        self.profile.as_ref()
    }

    pub fn products(&self) -> &[CatalogProductRow] {
        &self.products
    }

    pub fn is_catalog_mode(&self) -> bool {
        self.catalog_mode
    }

    /// Load (or clear) the profile for `jid` from the cache.
    pub fn load_profile(&mut self, conn: &Connection, jid: &str) {
        self.catalog_mode = false;
        self.profile = crate::store::business::get_profile(conn, jid);
        self.profile_avatar_url = match &self.profile {
            Some(p) => crate::store::avatars::avatar_url_for(
                conn,
                crate::store::avatars::AvatarOwner::Contact,
                &p.jid,
            ),
            None => String::new(),
        };
    }

    /// Load the cached products for `jid`.
    pub fn load_products(&mut self, conn: &Connection, jid: &str) {
        self.catalog_mode = true;
        self.products = crate::store::business::get_products(conn, jid);
    }

    pub fn clear(&mut self) {
        self.profile = None;
        self.profile_avatar_url.clear();
        self.products.clear();
    }

    pub fn row_count(&self) -> usize {
        if self.catalog_mode {
            self.products.len()
        } else {
            usize::from(self.profile.is_some())
        }
    }

    pub fn cell(&self, idx: usize, role: i32) -> Cell {
        if self.catalog_mode {
            return match self.products.get(idx) {
                Some(p) => match role {
                    ROLE_JID => Cell::Text(p.jid.clone()),
                    ROLE_ID => Cell::Text(p.id.clone()),
                    ROLE_TITLE => Cell::Text(p.title.clone()),
                    ROLE_PRICE_TEXT => Cell::Text(p.price_text.clone()),
                    ROLE_IMAGE_URL => Cell::Text(p.image_url.clone().unwrap_or_default()),
                    _ => Cell::Text(String::new()),
                },
                None => Cell::Text(String::new()),
            };
        }
        match (idx, &self.profile) {
            (0, Some(p)) => match role {
                ROLE_JID => Cell::Text(p.jid.clone()),
                ROLE_NAME => Cell::Text(p.name.clone()),
                ROLE_DESCRIPTION => Cell::Text(p.description.clone()),
                ROLE_COVER_URL => Cell::Text(cover_url(p)),
                _ => Cell::Text(String::new()),
            },
            _ => Cell::Text(String::new()),
        }
    }
}

// Qt face: same QAbstractListModel shape as `contact_model`.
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
        #[qproperty(QString, profile_name)]
        #[qproperty(QString, profile_description)]
        #[qproperty(QString, profile_cover_url)]
        #[qproperty(QString, profile_avatar_url)]
        #[qproperty(QString, catalog_error)]
        type BusinessModel = super::BusinessModelRust;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut BusinessModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut BusinessModel>);
        #[inherit]
        #[cxx_name = "index"]
        unsafe fn index(
            self: &BusinessModel,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &BusinessModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &BusinessModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &BusinessModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_name = "openDatabase"]
        fn open_database(self: Pin<&mut BusinessModel>, path: &QString, key_hex: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "fetchProfile"]
        fn fetch_profile(self: Pin<&mut BusinessModel>, jid: &QString);
        #[qinvokable]
        #[cxx_name = "fetchCatalog"]
        fn fetch_catalog(self: Pin<&mut BusinessModel>, jid: &QString, after: &QString);
        #[qinvokable]
        #[cxx_name = "refreshNow"]
        fn refresh_now(self: Pin<&mut BusinessModel>);
    }

    impl cxx_qt::Threading for BusinessModel {}
    impl cxx_qt::Initialize for BusinessModel {}
}

pub struct BusinessModelRust {
    state: BusinessState,
    db: CachedConn,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
    current_jid: String,
    profile_name: QString,
    profile_description: QString,
    profile_cover_url: QString,
    profile_avatar_url: QString,
    catalog_error: QString,
}

impl Default for BusinessModelRust {
    fn default() -> Self {
        Self {
            state: BusinessState::new(),
            db: CachedConn::new(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
            current_jid: String::new(),
            profile_name: QString::default(),
            profile_description: QString::default(),
            profile_cover_url: QString::default(),
            profile_avatar_url: QString::default(),
            catalog_error: QString::default(),
        }
    }
}

impl qobject::BusinessModel {
    fn db_ptr(mut self: Pin<&mut Self>) -> Option<*const Connection> {
        self.as_mut().rust_mut().db.ptr()
    }

    /// Mirror the loaded profile into the header properties.
    fn sync_profile_props(mut self: Pin<&mut Self>) {
        let (name, desc, cover, avatar) = match self.as_mut().rust_mut().state.profile() {
            Some(p) => (
                p.name.clone(),
                p.description.clone(),
                cover_url(p),
                self.as_mut().rust_mut().state.profile_avatar_url.clone(),
            ),
            None => (String::new(), String::new(), String::new(), String::new()),
        };
        self.as_mut().set_profile_name(QString::from(&name));
        self.as_mut().set_profile_description(QString::from(&desc));
        self.as_mut().set_profile_cover_url(QString::from(&cover));
        self.as_mut().set_profile_avatar_url(QString::from(&avatar));
    }

    fn reload_current(mut self: Pin<&mut Self>, conn: &Connection) {
        let jid = self.as_mut().rust_mut().current_jid.clone();
        let catalog = self.as_mut().rust_mut().state.is_catalog_mode();
        unsafe {
            self.as_mut().begin_reset_model();
        }
        if catalog {
            self.as_mut().rust_mut().state.load_products(conn, &jid);
        } else {
            self.as_mut().rust_mut().state.load_profile(conn, &jid);
        }
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().sync_profile_props();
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
        // SAFETY: cached handle; reload never sets/clears it.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_current(conn);
        true
    }

    fn forget_db(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().db.clear();
        self.as_mut().rust_mut().state.clear();
        self.as_mut().sync_profile_props();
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
        let current = self.as_mut().rust_mut().current_jid.clone();
        let failed = events.iter().find_map(|ev| match ev {
            DomainEvent::Delta(ModelDelta::BusinessFailed { jid, message }) if *jid == current => {
                Some(message.clone())
            }
            _ => None,
        });
        let hit = events.iter().any(|ev| {
            matches!(ev, DomainEvent::Delta(ModelDelta::BusinessChanged { jid }) if *jid == current)
        });
        if !hit && failed.is_none() {
            return;
        }
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: cached handle; reload never sets/clears it.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_current(conn);
        match failed {
            Some(message) => {
                self.as_mut().set_catalog_error(QString::from(&message));
            }
            None => {
                self.as_mut().set_catalog_error(QString::default());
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
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_current(conn);
        true
    }

    fn fetch_profile(mut self: Pin<&mut Self>, jid: &QString) {
        let jid = jid.to_string();
        self.as_mut().rust_mut().current_jid.clone_from(&jid);
        self.as_mut().rust_mut().state.catalog_mode = false;
        let _ = hub().send(Command::FetchBusinessProfile { jid: jid.clone() });
        self.as_mut().try_auto_open();
        if let Some(ptr) = self.as_mut().db_ptr() {
            let conn: &Connection = unsafe { &*ptr };
            self.as_mut().reload_current(conn);
        }
    }

    fn fetch_catalog(mut self: Pin<&mut Self>, jid: &QString, after: &QString) {
        let jid = jid.to_string();
        self.as_mut().rust_mut().current_jid.clone_from(&jid);
        self.as_mut().rust_mut().state.catalog_mode = true;
        let _ = hub().send(Command::FetchCatalog {
            jid: jid.clone(),
            after: after.to_string(),
        });
        self.as_mut().try_auto_open();
        if let Some(ptr) = self.as_mut().db_ptr() {
            let conn: &Connection = unsafe { &*ptr };
            self.as_mut().reload_current(conn);
        }
    }

    fn refresh_now(mut self: Pin<&mut Self>) {
        self.as_mut().flush_backlog();
    }

    fn row_count(&self, _parent: &qobject::QModelIndex) -> i32 {
        i32::try_from(self.rust().state.row_count()).unwrap_or(i32::MAX)
    }

    fn data(&self, index: &qobject::QModelIndex, role: i32) -> qobject::QVariant {
        cell_to_variant(self.rust().state.cell(index.row() as usize, role))
    }

    fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut h = QHash::<QHashPair_i32_QByteArray>::default();
        h.insert(ROLE_JID, QByteArray::from("jid"));
        h.insert(ROLE_NAME, QByteArray::from("name"));
        h.insert(ROLE_DESCRIPTION, QByteArray::from("description"));
        h.insert(ROLE_COVER_URL, QByteArray::from("coverUrl"));
        h.insert(ROLE_ID, QByteArray::from("id"));
        h.insert(ROLE_TITLE, QByteArray::from("title"));
        h.insert(ROLE_PRICE_TEXT, QByteArray::from("priceText"));
        h.insert(ROLE_IMAGE_URL, QByteArray::from("imageUrl"));
        h
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::BusinessModel>,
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

impl cxx_qt::Initialize for qobject::BusinessModel {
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
    use crate::store::business;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const JID: &str = "12345@s.whatsapp.net";

    #[test]
    fn profile_and_product_roles() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        business::upsert_business_profile(
            &conn,
            &BusinessProfileRow {
                jid: JID.into(),
                name: "Acme".into(),
                description: "Widgets".into(),
                cover_id: Some("https://example.invalid/cover.jpg".into()),
            },
        );
        business::upsert_products(
            &conn,
            JID,
            &[CatalogProductRow {
                id: "p1".into(),
                jid: JID.into(),
                title: "Widget".into(),
                price_text: "USD 12.99".into(),
                image_url: Some("https://example.invalid/p1.jpg".into()),
                collection: String::new(),
            }],
        );
        let mut s = BusinessState::new();
        s.load_profile(&conn, JID);
        assert_eq!(s.row_count(), 1);
        assert_eq!(s.cell(0, ROLE_JID), Cell::Text(JID.into()));
        assert_eq!(s.cell(0, ROLE_NAME), Cell::Text("Acme".into()));
        assert_eq!(s.cell(0, ROLE_DESCRIPTION), Cell::Text("Widgets".into()));
        assert_eq!(
            s.cell(0, ROLE_COVER_URL),
            Cell::Text("https://example.invalid/cover.jpg".into())
        );
        s.load_products(&conn, JID);
        assert_eq!(s.row_count(), 1);
        assert_eq!(s.cell(0, ROLE_ID), Cell::Text("p1".into()));
        assert_eq!(s.cell(0, ROLE_TITLE), Cell::Text("Widget".into()));
        assert_eq!(s.cell(0, ROLE_PRICE_TEXT), Cell::Text("USD 12.99".into()));
        assert_eq!(
            s.cell(0, ROLE_IMAGE_URL),
            Cell::Text("https://example.invalid/p1.jpg".into())
        );
    }
}
