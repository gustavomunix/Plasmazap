# cxx-qt 0.8.1 — verified APIs for P0

Verified 2026-12-06 against the real sources in
`~/.local/share/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/` (the user's
`CARGO_HOME`; below abbreviated `$REG`). Spike: `/tmp/opencode/l0v/spike` (lib `spike` +
bin `spike`, one QML module `io.github.whatsapp_plasma.WhatsAppPlasma`), built with rustc
1.100.0, Qt 6.12.0, KF6 6.32.0 (system nixpkgs). Result: `cargo build` exit 0,
`cargo test` exit 0, `QT_QPA_PLATFORM=offscreen ./target/debug/spike --smoke` → `tray
installed: true`, no QML warnings.

## Build environment prerequisites (found by the spike — Task 1 must provide them)

1. **Merged Qt prefix for qmake.** nixpkgs splits Qt per module; `qtbase`'s `qmake -query`
   cannot find `qmlcachegen` (in qtdeclarative) → `qt-build-utils-0.8.1/src/tool/qmlcachegen.rs:41`
   panics. Fix: `qtEnv = pkgs.qt6.env "qt6-merged" [ kdePackages.qtdeclarative kdePackages.qtsvg ];`
   and `shellHook = "export QMAKE=${qtEnv}/bin/qmake";` (a plain `QMAKE =` attribute is
   overwritten by qtbase's setup hook; it must be set in `shellHook`).
2. **`pkgs.lld` in nativeBuildInputs.** Without `lld` on PATH, `qt-build-utils-0.8.1/src/platform.rs:64-67`
   emits `-fuse-ld=gold`, which wins over rustc's default `-fuse-ld=lld`; gold is a single-pass
   linker and fails with `undefined reference to cxx_qt_init_crate_*`.
3. KF6 packages for cxx-kde-frameworks' `build.rs`: kcoreaddons, ki18n, kcrash, kiconthemes,
   kconfigwidgets, kcmutils (it `find_package`s all six unconditionally), plus kstatusnotifieritem
   (and kirigami at runtime).

## §A Threading

Verified: `$REG/cxx-qt-0.8.1/src/lib.rs:192-210` (`trait Threading`, `fn qt_thread(&self) -> CxxQtThread<Self>`),
`$REG/cxx-qt-0.8.1/src/threading.rs:15` (`ThreadingQueueError`, `#[non_exhaustive]`, variants
`ObjectDestroyed`, `InvokeMethodFailed`, `Unknown`), `:68` `impl Clone`, `:88` `unsafe impl Send`,
`:92` `unsafe impl Sync` (both `where T: Threading`), `:102` `pub fn queue<F>(&self, f: F) -> Result<(), crate::ThreadingQueueError>`
where `F: FnOnce(Pin<&mut T>) + Send + 'static`. Re-exported as `cxx_qt::{CxxQtThread, ThreadingQueueError}` (`lib.rs:120`).
Compile-checked: `fn _a<T: Send + Sync + Clone>() {}  _a::<CxxQtThread<AppState>>();`

```rust
// in the bridge module:
impl cxx_qt::Threading for AppState {}

// outside:
use cxx_qt::Threading;
fn start_link(self: Pin<&mut Self>) {
    let thread: cxx_qt::CxxQtThread<qobject::AppState> = self.qt_thread();
    std::thread::spawn(move || {
        let msg = String::from("linking");            // plain Rust data only
        let r: Result<(), cxx_qt::ThreadingQueueError> =
            thread.queue(move |o: Pin<&mut qobject::AppState>| o.set_state(QString::from(&msg)));
        if r.is_err() { /* sink dead → Hub drops it */ }
    });
}
```

Status: confirmed

## §B QAbstractListModel

Verified: `$REG/cxx-qt-gen-0.8.1/src/parser/inherit.rs:14` (`#[inherit]` in `extern "RustQt"`),
`$REG/cxx-qt-gen-0.8.1/src/parser/method.rs:30,78` (`#[cxx_override]`); generated header shows
`rowCount(...) const noexcept override`, `data`, `roleNames() ... override`. Types:
`cxx_qt_lib::{QModelIndex, QVariant, QHash<QHashPair_i32_QByteArray>, QByteArray}`.

```rust
unsafe extern "C++" {
    include!(<QtCore/QAbstractListModel>);  type QAbstractListModel;
    include!("cxx-qt-lib/qmodelindex.h");   type QModelIndex = cxx_qt_lib::QModelIndex;
    include!("cxx-qt-lib/qvariant.h");      type QVariant = cxx_qt_lib::QVariant;
    include!("cxx-qt-lib/qhash.h");
    type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
}
extern "RustQt" {
    #[qobject] #[base = QAbstractListModel] #[qml_element]
    type ChatListModel = super::ChatListModelRust;
    #[inherit] #[cxx_name = "beginInsertRows"]
    unsafe fn begin_insert_rows(self: Pin<&mut ChatListModel>, parent: &QModelIndex, first: i32, last: i32);
    #[inherit] #[cxx_name = "endInsertRows"]   unsafe fn end_insert_rows(self: Pin<&mut ChatListModel>);
    #[inherit] #[cxx_name = "beginResetModel"] unsafe fn begin_reset_model(self: Pin<&mut ChatListModel>);
    #[inherit] #[cxx_name = "endResetModel"]   unsafe fn end_reset_model(self: Pin<&mut ChatListModel>);
    #[qinvokable] #[cxx_override] #[cxx_name = "rowCount"]
    fn row_count(self: &ChatListModel, parent: &QModelIndex) -> i32;
    #[qinvokable] #[cxx_override] fn data(self: &ChatListModel, index: &QModelIndex, role: i32) -> QVariant;
    #[qinvokable] #[cxx_override] #[cxx_name = "roleNames"]
    fn role_names(self: &ChatListModel) -> QHash_i32_QByteArray;
}
// impl: let mut h = QHash::<QHashPair_i32_QByteArray>::default(); h.insert(256, QByteArray::from("name"));
```

Status: confirmed (compiles and the model is instantiated from QML; behaviour not exercised — P1)

## §C C++ files from build.rs

Verified: `$REG/cxx-qt-build-0.8.1/src/lib.rs:603` `qt_module(&str)` (no `Qt` prefix), `:628`
`cpp_file(impl Into<CppFile>)` (`.cpp` → compiled, header → moc; `src/cpp_file.rs:24-40`), `:659`
`unsafe fn cc_builder(FnMut(&mut cc::Build))` for include dirs. Non-Qt libs: `cmake-package`
(`find_package(..).find()?.target(..)?.link()` emits `cargo:rustc-link-lib=dylib=KF6StatusNotifierItem`
plus `-search`; `include_directories` for cc). `cmake-package = "0.3.1"` (0.1.15 emits a broken
`dylib=Qt6::QmlIntegration`, see §F). The `tray.cpp` constructs `KStatusNotifierItem(app_id, &engine)`
and links.

```rust
// build.rs
let t = cmake_package::find_package("KF6StatusNotifierItem").find().unwrap()
    .target("KF6::StatusNotifierItem").unwrap();
t.link();
let incs = t.include_directories.clone();
let b = CxxQtBuilder::new_qml_module(QmlModule::new(APP_ID).qml_files(["src/qml/Main.qml"]))
    .files(["src/bridge.rs", "src/tray.rs"])
    .qt_module("Widgets").qt_module("DBus")
    .cpp_file("cpp/tray.cpp");
unsafe { b.cc_builder(move |cc| { for d in &incs { cc.include(d); } cc.include("cpp"); }) }.build();

// src/tray.rs (plain cxx bridge, cxx-qt-lib types)
#[cxx::bridge] pub mod ffi { unsafe extern "C++" {
    include!("tray.h"); include!("cxx-qt-lib/qstring.h"); include!("cxx-qt-lib/qqmlapplicationengine.h");
    type QString = cxx_qt_lib::QString;
    type QQmlApplicationEngine = cxx_qt_lib::QQmlApplicationEngine;
    fn install_tray(engine: Pin<&mut QQmlApplicationEngine>, app_id: &QString, title: &QString) -> bool;
} }
// cpp/tray.h: bool install_tray(QQmlApplicationEngine &engine, const QString &app_id, const QString &title);
```

Status: confirmed

## §D Library crate + bin

Verified: `$REG/cxx-qt-0.8.1/src/lib.rs:57,60` (`init_crate!`, `init_qml_module!`),
`$REG/cxx-qt-macro-0.8.1/src/lib.rs:48,61`. The argument of `init_crate!` is the **package**
name as cxx-qt-build sees it (`CARGO_PKG_NAME`, symbol `cxx_qt_init_crate_<pkg>`), so keep
`[lib] name` == package name (`whatsappplasma`). With lib and bin in the same package the
build script's whole-archive initialisers reach the bin anyway (the spike loaded the QML
module with both macros commented out), but call both first thing in `main` — harmless and
required as soon as the lib is consumed from another package.
`cargo test` of the lib works with `link_qt_object_files`, **but** the lib must force-link the
crates whose initialisers the build script references, otherwise rust-lld reports
`undefined symbol: cxx_qt_init_crate_cxx_kde_frameworks` / `..._cxx_qt_lib_extras`.

```rust
// src/lib.rs
extern crate cxx_kde_frameworks;   // force-link for `cargo test` (§D)
extern crate cxx_qt_lib_extras;

// src/main.rs
fn main() {
    cxx_qt::init_crate!(whatsappplasma);
    cxx_qt::init_qml_module!("io.github.whatsapp_plasma.WhatsAppPlasma");
    let mut app = cxx_qt_lib_extras::QApplication::new();
    // ...
}
```

Status: confirmed

## §E QML singleton

Verified: `$REG/cxx-qt-gen-0.8.1/src/parser/qobject.rs:60,142` (`qml_singleton`),
`$REG/cxx-qt-gen-0.8.1/src/parser/externrustqt.rs:43` (`auto_cxx_name` is allowed **only on the
`extern "RustQt"` block**; on the type it fails with `Unsupported attribute!`),
`$REG/cxx-qt-0.8.1/src/lib.rs:397-399` (`trait Initialize: CxxQtType { fn initialize(self: Pin<&mut Self>); }`).
Generated header: `QML_SINGLETON`, `Q_PROPERTY(QString state READ getState WRITE setState NOTIFY stateChanged)`,
`Q_PROPERTY(::std::int32_t unreadCount READ getUnreadCount ...)`, `Q_INVOKABLE void startLink()`.
Rust setters stay snake_case (`set_state`, `set_unread_count`).

```rust
#[auto_cxx_name]
extern "RustQt" {
    #[qobject] #[qml_element] #[qml_singleton]
    #[qproperty(QString, state)]
    #[qproperty(i32, unread_count)]          // QML: unreadCount
    type AppState = super::AppStateRust;
    #[qinvokable] fn start_link(self: Pin<&mut AppState>);   // QML: startLink()
}
impl cxx_qt::Threading for AppState {}
impl cxx_qt::Initialize for AppState {}
// outside the bridge:
impl cxx_qt::Initialize for qobject::AppState {
    fn initialize(mut self: Pin<&mut Self>) { self.as_mut().set_state(QString::from("init")); }
}
// QML: import io.github.whatsapp_plasma.WhatsAppPlasma  …  title: AppState.state
```

Status: confirmed

## §F cxx-kde-frameworks coverage

HEAD of `https://invent.kde.org/libraries/cxx-kde-frameworks.git` today is
`092cf13ab1f259abfc5a1bc8f2bbc1b63a7c9af9`, but it requires **cxx-qt 0.10** (commit `5c51af4`,
2026-09-16) and fails resolution against cxx-qt 0.8.1 (`links = "cxx-qt"` conflict). The last
cxx-qt-0.8 commit is **`3dd32391c08b8d8dd078cdcc5bd09f250149008c`** (2026-05-05). At that rev
its `build.rs` uses `cmake-package 0.1.x` (lock resolves 0.1.15), which against Qt 6.12 emits
`cargo:rustc-link-lib=dylib=Qt6::QmlIntegration` → rustc 1.100 error *"renaming of the library
`Qt6` was specified"*. Upstream fixed it with `9fb5f1c chore: bump cmake-package-rs` (0.3.1),
only on the 0.10 line. The spike built after a local patch of rev `3dd3239` with only
`cmake-package = "0.3.1"` changed (no source changes needed), wired via
`[patch."https://invent.kde.org/libraries/cxx-kde-frameworks.git"] cxx-kde-frameworks = { path = .. }`.

Bindings at `3dd3239` (`src/lib.rs`): `kcoreaddons`, `kcrash`, `ki18n`, `kiconthemes`,
`kconfigwidgets`, `kcmutils`.
- KCrash: `cxx_kde_frameworks::kcrash::KCrash::initialize()` — yes.
- KAboutData: `cxx_kde_frameworks::kcoreaddons::{KAboutData, KAboutPerson, KAboutLicense}` (`from`, `set_application_data`, `setup_command_line`, `process_command_line`) — yes.
- KI18n: `cxx_kde_frameworks::ki18n::{i18n, i18nc, i18np, i18ncp, …}` (`&str` args → `QString`), `KLocalizedString`, `setup_localized_context(Pin<&mut QQmlEngine>)` — yes.
- KNotifications — **no** (C++ shim needed).
- KStatusNotifierItem — **no** (C++ shim, §C).
- KDBusService — **no** (C++ shim or no single-instance via D-Bus).

```rust
use cxx_qt::casting::Upcast;
use cxx_kde_frameworks::{kcrash::KCrash, ki18n::{i18nc, setup_localized_context}};
KCrash::initialize();
let _t: QString = i18nc("@title", "WhatsApp-Plasma");
if let Some(mut engine) = engine.as_mut() {
    setup_localized_context(engine.as_mut().upcast_pin());   // Pin<&mut QQmlEngine>
}
```

Status: fallback — pin `rev = "3dd32391c08b8d8dd078cdcc5bd09f250149008c"` **plus** a cmake-package
0.3.1 patch (vendored copy or fork) — or move the project to cxx-qt 0.10 + HEAD `092cf13`. Decision
for the orchestrator/user; P0 cannot use the plain git dependency as written.

## §G QML engine helpers

Verified: `$REG/cxx-qt-lib-0.8.1/src/qml/qqmlapplicationengine.rs` — has `load`, `load_data`,
`add_import_path`, `set_initial_properties(self: Pin<&mut Self>, &QMap_QString_QVariant)` (`:61-65`),
signals `object_created`/`object_creation_failed`, `#[base = QQmlEngine]` (`:82`, upcast via
`cxx_qt::casting::Upcast::upcast_pin`). **No `root_objects()`**.
`$REG/cxx-qt-lib-0.8.1/src/gui/qguiapplication.rs` — **no `set_quit_on_last_window_closed`**
(has `set_desktop_file_name`, `set_application_name`, `set_organization_*`, `exec`). Fallback,
compiled in the spike: a one-line C++ helper in the §C shim.

```rust
// cpp/tray.cpp
//   void set_quit_on_last_window_closed(bool quit) { QGuiApplication::setQuitOnLastWindowClosed(quit); }
// src/tray.rs, same cxx bridge as §C:
fn set_quit_on_last_window_closed(quit: bool);
// main.rs, after QApplication::new():
spike::tray::ffi::set_quit_on_last_window_closed(false);
// root object: use object_created signal or a singleton set from QML instead of root_objects().
```

Status: fallback (set_initial_properties confirmed; root_objects / quitOnLastWindowClosed via C++ shim)

## §H Encryption

Verified against the **v0.8.0 tag checkout** (`~/.local/share/cargo/git/checkouts/whatsapp-rust-6e26428647c827f3/f326af6`,
commit `f326af669b36263a23ecbf682ab64580098b1faa`; `labs/whatsapp-rust` is `v0.8.0-32-g224e31c5`, so its
line numbers differ).

Re-confirmed / corrected facts:
- `SqliteStore::open(database_url: &str)` takes only a URL — tag `storages/sqlite-storage/src/sqlite_store.rs:1613`
  (labs: `:1658`). Re-exported as `whatsapp_rust::store::SqliteStore` (not at the crate root).
- **Correction:** `SqliteDatabaseConfig` (`:1183`) *does* carry a key path: `pub connection_init: Option<ConnectionInitHook>`
  (`:1245`), set via `SqliteDatabaseConfig::with_connection_init(F)` (`:1335`). `ConnectionInitHook` (`:1109`) is
  `Arc<dyn Fn(&mut diesel::SqliteConnection) -> Result<(), Box<dyn Error + Send + Sync>> + Send + Sync>`, documented as
  running first on every pooled connection "before any of the store's own pragmas … WAL setup and migrations" — explicitly
  for SQLCipher `PRAGMA key`. Re-exported as `whatsapp_rust::store::{ConnectionInitHook, SqliteDatabase, SqliteDatabaseConfig}`.
  Present in labs HEAD too (`:1109`, `:1243`). The `pool.rs:183` customizer is `pub(crate)` as stated but irrelevant.
- The storage pulls `libsqlite3-sys 0.40.0` with `bundled` (`storages/sqlite-storage/Cargo.toml:22,37`); diesel 2.4.1 also
  depends on it. `rusqlite 0.43.0` (also 0.42) requires `libsqlite3-sys ^0.40.0`; 0.40.x requires `^0.38` and fails
  resolution (`links = "sqlite3"` conflict).
- `cargo tree -i libsqlite3-sys` → **one** `libsqlite3-sys v0.40.0` (dependents: diesel 2.4.1, rusqlite 0.43.0,
  whatsapp-rust-sqlite-storage). Features unify to `bundled` + `bundled-sqlcipher`; `libsqlite3-sys-0.40.0/build.rs:141`
  picks the SQLCipher source when `bundled-sqlcipher` is on → the whole binary links **SQLCipher 4.20.0 community**
  (sqlite 3.54.1; `PRAGMA cipher_version` from rusqlite = `4.20.0 community`). Also a plain path without key stays
  plaintext (`SQLite format 3`), as expected.
- Build needs **OpenSSL headers/libs** (`sqlcipher.c:115478 #include <openssl/crypto.h>`): add `pkgs.openssl` to the dev
  shell; the Flatpak SDK provides OpenSSL (else use feature `bundled-sqlcipher-vendored-openssl`).
- Diesel opens with `SQLITE_OPEN_URI` (`diesel-2.4.1/src/sqlite/connection/raw.rs:127`); SQLCipher reads
  `hexkey`/`key`/`textkey` URI parameters at open (`sqlcipher-src-420…/sqlcipher/sqlcipher.c:197778-197806`).

Spike (`/tmp/opencode/l0v/spike/examples/sqlcipher.rs`, 32-byte key as 64 hex chars), each run creates the store
(migrations ran, 245760-byte file), then reopens with a wrong and the right key:

| open with | `head -c 16` | wrong key | right key |
|---|---|---|---|
| `/tmp/…/x-none.db` | `SQLite format 3` | — | — |
| `file:/tmp/…/x-key.db?key=<hex>` | random bytes | `Err(database connection error)` | ok |
| `file:/tmp/…/x-hexkey.db?hexkey=<hex>` | random bytes | `Err(database connection error)` | ok |
| plain path + `with_connection_init` hook | random bytes | `Err` | ok |

**WHATSAPP_DB: uri-key** — `file:<abs-path>?hexkey=<64 hex chars>` works with `SqliteStore::open`.

Recommended over the URI form, though (same outcome, verified above): the public hook, because the URI form puts
the key in a string the store keeps (`database_path` = `parse_database_path(url)` at `:1820`, which strips the query
but leaves the `file:` prefix — breaks the snapshot path) and that can end up in logs:

```rust
use diesel::RunQueryDsl;   // diesel = { version = "2.4", default-features = false, features = ["sqlite"] }
use whatsapp_rust::store::{SqliteDatabase, SqliteDatabaseConfig};
let cfg = SqliteDatabaseConfig::default().with_connection_init(move |conn| {
    diesel::sql_query(format!("PRAGMA key = \"x'{hex}'\";")).execute(conn)?;  // raw 32-byte key
    diesel::sql_query("SELECT count(*) FROM sqlite_master;").execute(conn)?;  // verify; wrong key → Err
    Ok(())
});
let store = SqliteDatabase::open(path, cfg).await?.store(1);
```

For `app.db` (rusqlite): `conn.pragma_update(None, "key", format!("x'{hex}'"))` as the first statement, same library.
Note: SQLCipher prints `ERROR CORE … hmac check failed` to stderr on a wrong key (`PRAGMA cipher_log_level = NONE` or
`cipher_log` settings silence it) — relevant for the stderr-strict smoke test.

Status: confirmed (no upstream PR needed)

## §I Pinned versions

Resolved 2026-12-06 with `cargo add` in an edition-2024 crate with `rust-version = "1.100"` (MSRV-aware resolver) next to
`whatsapp-rust` tag v0.8.0; `cargo build` exit 0 with all of them and the usage below (`/tmp/opencode/l0v/pins`).

```toml
tokio = { version = "1.54.1", features = ["rt-multi-thread", "macros", "sync", "time"] }
rusqlite = { version = "0.43.0", features = ["bundled-sqlcipher"] }   # libsqlite3-sys 0.40.0, single copy
oo7 = "0.7.3"                       # default = ["tokio", "native_crypto"]
ashpd = { version = "0.14.3", features = ["background"] }   # default = ["tokio"]; `background` gates desktop::background
qrcode = { version = "0.15.0", default-features = false }  # QrCode::new / width / to_colors; add "svg" for render::svg
serde = { version = "1.0.229", features = ["derive"] }
serde_json = "1.0.156"
getrandom = "0.4.3"                 # API: getrandom::fill(&mut [u8]) -> Result<(), Error>  (src/lib.rs:87)
async-trait = "0.1.92"
thiserror = "2.0.21"
log = "0.4.35"
env_logger = "0.11.12"
libc = "0.2.191"
diesel = { version = "2.4", default-features = false, features = ["sqlite"] }  # only for the §H hook (2.4.1 in tree)
[dev-dependencies]
tempfile = "3.27.0"
```

oo7 0.7.3 (`src/keyring.rs:56,248,286,311`; `Secret: From<&str|String|Vec<u8>|&[u8]>`; attributes: `HashMap`/arrays of `(K,V)`):

```rust
let keyring = oo7::Keyring::new().await?;
let attrs = HashMap::from([("app", APP_ID), ("account", account_id)]);
keyring.create_item("WhatsApp-Plasma database key", &attrs, hex_key, true).await?;   // replace = true
let items = keyring.search_items(&attrs).await?;  let s: oo7::Secret = items[0].secret().await?;
keyring.delete(&attrs).await?;
```

ashpd 0.14.3 (`src/desktop/background.rs:116,245,261,271,277`; `Request::response` `src/desktop/request.rs:266`):

```rust
use ashpd::desktop::background::Background;
let r = Background::request().reason("Receive messages in the background").auto_start(true)
    .command(&["whatsapp-plasma", "--background"]).send().await?.response()?;
let (_auto, _bg) = (r.auto_start(), r.run_in_background());
```

oo7 and ashpd share zbus 6.6.0 (one copy). Duplicates in tree: getrandom 0.2/0.3/0.4 (transitive, harmless).

Status: confirmed
