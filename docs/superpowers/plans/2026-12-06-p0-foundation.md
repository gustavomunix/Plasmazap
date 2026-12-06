# P0 Foundation (dev shell, skeleton, pairing, packaging) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust + cxx-qt + Kirigami app that launches, shows an onboarding page with the unofficial/ban warning, links to WhatsApp by QR or phone code, keeps encrypted per-account data under `accounts/<id>/`, has a tray icon, ships `.desktop` + autostart, and builds as a Flatpak.

**Architecture:** One process (spec §4 A). Qt owns `main`; a multi-thread tokio runtime (`whatsappplasma::runtime()`) runs a per-account `BackendActor` that drives the `whatsapp-rust` `Bot`. QML calls `#[qinvokable]`s that push `Command`s into a `Hub`; the actor emits `DomainEvent`s back through the `Hub`, and each bridge object turns them into property changes on the Qt thread with `CxxQtThread::queue`. The crate is a lib (`src/lib.rs`, all modules) plus a thin bin (`src/main.rs`); `build.rs` auto-discovers bridge files, QML files and C++ files so parallel lots never edit it.

**Tech Stack:** Rust 1.100.0 (edition 2024), cxx 1.0.194, cxx-qt / cxx-qt-lib (`qt_full`) / cxx-qt-lib-extras / cxx-qt-build (`link_qt_object_files`) 0.8.1, cxx-kde-frameworks (git, pinned `rev`), whatsapp-rust v0.8.0 (git tag, features `default + voip + tracing`), tokio, rusqlite (`bundled-sqlcipher`), oo7 (Secret Service / Secret portal), ashpd (Background portal), qrcode, serde/serde_json, getrandom, Kirigami, KirigamiAddons, KStatusNotifierItem (C++ shim), Nix flake dev shell, Corrosion 0.6.1 CMake install, Flatpak `org.kde.Platform` 6.9.

**Spec:** `docs/superpowers/specs/2026-12-06-whatsapp-plasma-design.md` (P0 = §8 "P0"; also §3, §5, §6, §9, §14). Read it alongside this plan.

## Lots and waves

Each lot runs in its own worktree `lot/p0-<lot>` (spec §13.3). A lot only creates/modifies the files it owns. A file listed as a *stub* is created empty by L0b and then owned by the lot named.

| Wave | Lot | Tasks | Files owned | Depends on |
|---|---|---|---|---|
| 1 | L0a shell | 1 | `flake.nix`, `flake.lock`, `rust-toolchain.toml`, `.envrc`, `.gitignore` | — |
| 1 | L0v verify | 2, 3 | `docs/superpowers/notes/cxx-qt-verified.md` (spikes live in `/tmp/opencode/l0v/`, never committed) | — |
| 2 | L0b skeleton | 4, 5, 6 | `Cargo.toml`, `Cargo.lock`, `build.rs`, `src/lib.rs`, `src/main.rs`, `src/backend/mod.rs`, `src/backend/messages.rs`, `src/bridge/mod.rs`, `src/desktop/mod.rs`, `src/qml/Main.qml`, `tests/smoke.sh`; stubs for every file of L0c/L0d/L0f below | L0a, L0v |
| 3 | L0c backend | 7, 8, 9, 10, 11 | `src/backend/{accounts,keystore,actor,session}.rs`, `src/store/mod.rs` | L0b |
| 3 | L0d bridge+UI | 12, 13, 14 | `src/bridge/{app_controller,qr_image}.rs`, `src/qml/onboarding/{WelcomePage,PairQrPage,PairCodePage}.qml` | L0b |
| 3 | L0f desktop | 15, 16 | `src/desktop/{tray,autostart,desktop_bridge}.rs`, `src/cpp/tray.{h,cpp}` (or `src/qml/system/Tray.qml` on the fallback) | L0b |
| 3 | L0e packaging | 17, 18 | `data/io.github.whatsapp_plasma.WhatsAppPlasma.{desktop,svg,metainfo.xml}`, `CMakeLists.txt`, `io.github.whatsapp_plasma.WhatsAppPlasma.json`, `cargo-sources.json`, `scripts/gen-cargo-sources.sh`, `scripts/flatpak-smoke.sh` | L0b |
| 4 | L0i integration | 19, 20 | `src/main.rs`, `src/qml/Main.qml`, `src/qml/ReadyPage.qml`, `scripts/live-smoke.sh`, `README.md`, `cargo-sources.json` (refresh) | all |

Merge order: wave 1 → wave 2 → wave 3 lots in any order (disjoint files) → L0i rebases last. Each wave 3 lot runs the full gate in its own worktree before merge.

## Global Constraints

- All commands run as `nix develop -c <cmd>` from the repo root (the shell from Task 1). Never install anything into the user profile.
- Gate (every task that touches Rust/QML ends with it; every lot before merge):
  1. `nix develop -c cargo build --locked`
  2. `nix develop -c cargo clippy --all-targets -- -D warnings`
  3. `nix develop -c cargo test`
  4. `QT_QPA_PLATFORM=offscreen timeout 20 nix develop -c cargo run -- --smoke` prints `SMOKE: window shown <w>x<h>` and exits 0; `nix develop -c tests/smoke.sh` (Task 6) additionally fails on any QML warning/error on stderr. Pages added in P0 are also smoke-loaded with `--smoke-page=<name>`.
  5. From Task 18 on: `nix develop -c scripts/flatpak-smoke.sh` (flatpak-builder build in `org.kde.Sdk//6.9` + `flatpak run` offscreen `--smoke`) passes.
- Rust: edition 2024, toolchain 1.100.0 (`rust-toolchain.toml`). Qt/KF6 API floor = the Flatpak runtime's (Qt 6.9); the dev shell runs Qt 6.12.0 / KF6 6.32.0 from nixpkgs rev `ddb397fda8b255035d717e1d2b9170f57a8edfc7`.
- cxx-qt 0.8.1 API only (`CxxQtBuilder::new_qml_module(QmlModule::new(uri).qml_files(..)).files(..)`); never the 0.7 API. Any cxx-qt syntax beyond the KDE docs comes from `docs/superpowers/notes/cxx-qt-verified.md` (Task 2) — cite the section in a code comment.
- App id, QML URI and desktop-file name: `io.github.whatsapp_plasma.WhatsAppPlasma` (decided per spec §3 and §11; one constant `APP_ID` in `src/lib.rs`). Binary and KAboutData component name: `whatsapp-plasma` (the crate and lib stay `whatsappplasma`). Display name: `WhatsApp-Plasma`. Never `org.kde.*`, never the WhatsApp logo or Meta artwork.
- qrc path of the root QML: `qrc:/qt/qml/io/github/whatsapp_plasma/WhatsAppPlasma/src/qml/Main.qml`.
- Data root: `$XDG_DATA_HOME/whatsapp-plasma/` on the host (fallback `$HOME/.local/share/whatsapp-plasma/`); under Flatpak, `$XDG_DATA_HOME/io.github.whatsapp_plasma.WhatsAppPlasma/` (the app id; the sandbox data dir is already per-app); registry `accounts.json` there; per account `accounts/<account-id>/{whatsapp.db,app.db,media/}`; directories mode 0700.
- Ownership: `backend/` and `store/` never import cxx-qt; `bridge/` never calls `whatsapp_rust`. Only `Command`s go to the backend and only `DomainEvent`s come back.
- Qt types never leave the Qt thread; closures passed to `queue` carry only plain Rust data. If `queue` returns `Err`, the sink reports itself dead and the `Hub` drops it.
- QML: no literal colours, pixel sizes or fonts (`Kirigami.Theme`, `Kirigami.Units`, `Kirigami.Heading`); every user-visible string through `i18n()`/`i18nc()`; Rust user-visible strings through `cxx_kde_frameworks::ki18n::i18nc`.
- `Cargo.toml` has `[workspace]` with `exclude = [".agents"]`; nothing under `.agents/` or `../labs/` is ever a workspace member, imported, or committed.
- No network in automated tests; the real WhatsApp link is only exercised by `scripts/live-smoke.sh` (Task 20), by a human, with a secondary phone number.
- License GPL-3.0-or-later: every new source file starts with `// SPDX-License-Identifier: GPL-3.0-or-later` (QML/C++ `//`, shell/TOML/Nix `#`).
- One logical change per commit; commit messages in Conventional Commits style.

## Review Focus

1. **Secret Service unavailable, locked or the user cancels the unlock prompt** → no unencrypted `app.db` is ever created, the app stays on onboarding showing an inline error, nothing crashes. Test: `actor_keystore_failure_emits_error_and_creates_no_db` (Task 10).
2. **Relaunch after a successful link, and a corrupt `accounts.json`** → relaunch resumes the paired account without onboarding; a corrupt registry is renamed to `accounts.json.bak`, never deleted, and the app starts fresh. Tests: `actor_resumes_paired_account` (Task 10), `corrupt_registry_is_backed_up` (Task 7).
3. **Phone numbers as people type them** (`+55 (11) 98765-4321`, spaces, leading `00`) → normalised to digits; fewer than 7 or more than 15 digits shows an inline error and sends no command. Test: `normalize_phone_cases` (Task 13).
4. **Second launch while one instance runs** (autostart plus a manual start) → the second process must not open the same DBs; it exits 0 with a message. Test: `instance_lock_is_exclusive` (Task 7), wired in Task 19.
5. **Logout and server-side `LoggedOut`** → only that account's directory and keystore entry are removed, the registry entry goes, other accounts stay, UI returns to onboarding. Test: `logout_wipes_only_that_account` (Task 10).

---

### Task 1: Nix dev shell pinned to the system Qt/KF6

**Files:**
- Create: `flake.nix`, `flake.lock`, `rust-toolchain.toml`, `.envrc`
- Modify: `.gitignore`

**Interfaces:**
- Consumes: nothing.
- Produces: `devShells.x86_64-linux.default` exporting `QMAKE`, `QML_IMPORT_PATH`, `QML2_IMPORT_PATH`, `QT_PLUGIN_PATH`, `XDG_DATA_DIRS`, `KF6_INCLUDE_DIR`, `KF6_LIB_DIR` (consumed by `build.rs`, Task 4).

- [ ] **Step 1: `rust-toolchain.toml`**: `channel = "1.100.0"`, `components = ["rustfmt", "clippy"]` (same as whatsapp-rust upstream).
- [ ] **Step 2: `flake.nix`**. Inputs: `nixpkgs.url = "github:NixOS/nixpkgs/ddb397fda8b255035d717e1d2b9170f57a8edfc7"` (the system rev; nixpkgs' rustc is 1.99.1, too old) and `rust-overlay.url = "github:oxalica/rust-overlay"` with `inputs.nixpkgs.follows = "nixpkgs"` (no release tags exist; `flake.lock` pins the rev). Toolchain: `rust-bin.fromRustupToolchainFile ./rust-toolchain.toml`. `devShells.x86_64-linux.default = mkShell` with packages: toolchain, `cmake`, `pkg-config`, `corrosion`, `openssl`, `sqlite`, `sqlcipher`, `libopus`, `pipewire`, `qt6.{qtbase,qtdeclarative,qtwayland,qtmultimedia,qtsvg}`, `kdePackages.{extra-cmake-modules,kirigami,kirigami-addons,ki18n,kcoreaddons,kcrash,knotifications,kstatusnotifieritem,qqc2-desktop-style,breeze,breeze-icons}`, `flatpak-builder`, `appstream`, `desktop-file-utils`, `(python3.withPackages (p: [p.aiohttp p.pyyaml p.tomlkit]))` (flatpak-cargo-generator, Task 18). `shellHook`/env: `QMAKE=${qt6.qtbase}/bin/qmake`; `QML_IMPORT_PATH` and `QML2_IMPORT_PATH` = `lib.makeSearchPath qt6.qtbase.qtQmlPrefix [qtdeclarative kirigami kirigami-addons qqc2-desktop-style ki18n knotifications kcoreaddons breeze]`; `QT_PLUGIN_PATH` = `lib.makeSearchPath qt6.qtbase.qtPluginPrefix [qtbase qtwayland qtsvg qqc2-desktop-style breeze kirigami]`; `XDG_DATA_DIRS` prefixed with `breeze-icons/share` and `shared-mime-info/share`; `KF6_INCLUDE_DIR=${kdePackages.kstatusnotifieritem.dev}/include/KF6`; `KF6_LIB_DIR=${kdePackages.kstatusnotifieritem}/lib`.
- [ ] **Step 3: `.envrc`**: `use flake`. `.gitignore` adds `/target`, `/build-dir`, `/.flatpak-builder`, `/repo`, `.direnv/`.
- [ ] **Step 4: Lock and verify**
  Run: `nix flake lock && nix develop -c qmake6 -query QT_VERSION` → Expected: `6.12.0`.
  Run: `nix develop -c rustc --version` → Expected: starts with `rustc 1.100.0`.
  Run: `nix develop -c sh -c 'ls $KF6_INCLUDE_DIR/KStatusNotifierItem/KStatusNotifierItem && echo $QML_IMPORT_PATH | tr : "\n" | grep -c kirigami'` → Expected: the header path, then a count ≥ 1.
- [ ] **Step 5: Commit**: `git add flake.nix flake.lock rust-toolchain.toml .envrc .gitignore && git commit -m "build: nix dev shell pinned to system Qt 6.12 / KF6 6.32"`

### Task 2: Verify cxx-qt 0.8 APIs against the real crate sources

**Files:**
- Create: `docs/superpowers/notes/cxx-qt-verified.md`
- Scratch (never committed): `/tmp/opencode/l0v/spike/`

**Interfaces:**
- Consumes: nothing (wave 1; Task 1's shell may not exist yet). Use an ad-hoc shell: `nix shell nixpkgs#rustup nixpkgs#qt6.qtbase nixpkgs#qt6.qtdeclarative nixpkgs#pkg-config nixpkgs#cmake nixpkgs#kdePackages.kstatusnotifieritem nixpkgs#kdePackages.kstatusnotifieritem.dev -c ...` (the registry `nixpkgs` is the system rev on NixOS).
- Produces: `cxx-qt-verified.md` with these exact sections, each holding a compiling snippet copied from the spike, the source file:line it was verified against (`~/.cargo/registry/src/*/cxx-qt-0.8.1/...` or the book URL), and a `Status: confirmed | fallback` line. Later tasks cite them as `notes §A`…`§G`:
  - **§A Threading**: `impl cxx_qt::Threading for X {}` in the bridge, `self.qt_thread()` signature, `CxxQtThread<T>::queue(F) -> Result<(), ThreadingQueueError>` (exact error type path), whether `CxxQtThread` is `Send + Sync + Clone`.
  - **§B QAbstractListModel**: a minimal `#[qobject] #[base = QAbstractListModel]` with `#[inherit]` `begin_insert_rows`/`end_insert_rows`/`begin_reset_model`/`end_reset_model`, `#[cxx_override]` `row_count`/`data`/`role_names` — exact attribute syntax and the `QModelIndex`/`QVariant`/`QHash<i32,QByteArray>` types (P1 needs it; P0 only records it).
  - **§C C++ files from build.rs**: how 0.8.1 `CxxQtBuilder` compiles an extra `.cpp` (e.g. `.cpp_file(..)` / `.cc_builder(|cc| ..)` — whatever exists), how to add include dirs and link a non-Qt lib (`cargo:rustc-link-lib=KF6StatusNotifierItem`), how to request extra Qt modules (`Widgets`, `DBus`), and how a Rust `unsafe extern "C++"` block declares `fn install_tray(engine: Pin<&mut QQmlApplicationEngine>, app_id: &QString, title: &QString) -> bool` taking cxx-qt-lib's `QQmlApplicationEngine`. Spike: a 10-line `tray.cpp` that constructs a `KStatusNotifierItem` must compile and link. If it cannot, `Status: fallback` and record the QML `SystemTrayIcon` (`Qt.labs.platform`) route instead.
  - **§D Library crate + bin**: whether a QML module built in a lib target and used from the bin needs `cxx_qt::init_crate!`/`cxx_qt::init_qml_module!` (exact macro and where to call it) and whether `cargo test` of the lib works with `link_qt_object_files`.
  - **§E QML singleton**: exact attributes for a QObject registered as a QML singleton (`#[qml_element] #[qml_singleton]`), `#[qproperty(QString, state)]` naming with `#[auto_cxx_name]`, and `impl cxx_qt::Initialize` signature.
  - **§F cxx-kde-frameworks coverage**: the commit hash to pin (`rev =`, today's HEAD of `https://invent.kde.org/libraries/cxx-kde-frameworks.git`), and which of KCrash, KAboutData, KI18n (`i18nc`, `setup_localized_context`), KNotifications, KStatusNotifierItem, KDBusService it binds (list module paths).
  - **§G QML engine helpers**: whether cxx-qt-lib 0.8.1 `QQmlApplicationEngine` exposes `root_objects()` / `set_initial_properties`; and `QGuiApplication::set_quit_on_last_window_closed` availability.

- [ ] **Step 1: Create the spike crate** in `/tmp/opencode/l0v/spike` with the exact `Cargo.toml` of `.agents/skills/kde-plasma-rust/references/kirigami/setup-rust/Cargo.toml` plus `cxx-kde-frameworks` (git) and `cargo fetch`; also `cargo doc --no-deps -p cxx-qt -p cxx-qt-build -p cxx-qt-lib` for reading.
- [ ] **Step 2: For each of §A–§G write the smallest snippet into the spike, build it** (`cargo build` in the ad-hoc shell) until it compiles, or record why it cannot.
  Expected: `cargo build` exit 0 for each confirmed item.
- [ ] **Step 3: Write `cxx-qt-verified.md`** with sections §A–§G as above (snippets ≤ 25 lines each).
- [ ] **Step 4: Commit**: `git add docs/superpowers/notes/cxx-qt-verified.md && git commit -m "docs: verified cxx-qt 0.8 APIs for P0"`

### Task 3: Verify storage encryption and pin the non-Qt crate versions

**Files:**
- Modify: `docs/superpowers/notes/cxx-qt-verified.md` (append §H, §I)

**Interfaces:**
- Consumes: Task 2's spike dir.
- Produces: **§H Encryption** and **§I Pinned versions**, consumed by Tasks 4, 8, 11, 16.

- [ ] **Step 1: §H — `SqliteStore` cipher key.** Facts already read (record and re-confirm): `SqliteStore::open(database_url: &str)` (`labs/whatsapp-rust/storages/sqlite-storage/src/sqlite_store.rs:1658`) takes only a URL; `SqliteDatabaseConfig` (`:1183`) has no key field; the r2d2 `connection_customizer` in `pool.rs:183` is `pub(crate)`. The storage pulls `libsqlite3-sys 0.40.0` with `bundled`. Spike in `/tmp/opencode/l0v/spike`: add `whatsapp-rust = { git = "https://github.com/oxidezap/whatsapp-rust", tag = "v0.8.0" }` and `rusqlite` with feature `bundled-sqlcipher` at the version whose `libsqlite3-sys` is `0.40.x`, `cargo tree -i libsqlite3-sys` must show ONE version. Then test: with feature unification the whole binary links SQLCipher; open `SqliteStore` on a URL of the form `file:/tmp/x.db?key=<hex>` (SQLCipher URI key) and check `head -c 16 /tmp/x.db` is not `SQLite format 3`. Record exactly one outcome: `WHATSAPP_DB: uri-key` (URI form that worked) or `WHATSAPP_DB: plaintext-gap` (with the fallback proposal: upstream PR exposing a connection customizer; the user decides, spec §12).
- [ ] **Step 2: §I — pin versions.** Resolve and record exact versions (latest compatible with rustc 1.100 and the single `libsqlite3-sys`): `tokio` (features `rt-multi-thread,macros,sync,time`), `rusqlite` (`bundled-sqlcipher`), `oo7` (default tokio features), `ashpd` (tokio, feature for `background`), `qrcode` (no default features), `serde` (`derive`), `serde_json`, `getrandom` (record whether the API is `getrandom::fill`), `async-trait`, `thiserror`, `log`, `env_logger`, `tempfile` (dev), `libc` (for `flock`). For oo7 and ashpd also record the 3-line usage verified from their docs.rs/source: oo7 `Keyring::new().await`, `create_item(label, &attrs, secret, replace)`, `search_items(&attrs)`, `delete(&attrs)`; ashpd `Background::request().reason(..).auto_start(true).command(&[..]).send().await?.response()?`.
- [ ] **Step 3: Commit**: `git commit -am "docs: storage encryption findings and pinned crate versions"`

### Task 4: Cargo crate, auto-discovering build.rs, lib and bin entry points

**Files:**
- Create: `Cargo.toml`, `Cargo.lock`, `build.rs`, `src/lib.rs`, `src/main.rs`, `src/backend/mod.rs`, `src/bridge/mod.rs`, `src/desktop/mod.rs`, `src/qml/Main.qml`
- Create empty stubs (owned later): `src/backend/{accounts,keystore,actor,session}.rs`, `src/store/mod.rs`, `src/bridge/{app_controller,qr_image}.rs`, `src/desktop/{tray,autostart,desktop_bridge}.rs` (each just the SPDX line)

**Interfaces:**
- Consumes: Task 1 shell env; notes §C, §D, §E, §F, §I.
- Produces: `pub const APP_ID: &str = "io.github.whatsapp_plasma.WhatsAppPlasma";` `pub const BIN_NAME: &str = "whatsapp-plasma";` `pub fn runtime() -> &'static tokio::runtime::Runtime` (lazy `OnceLock`, multi-thread, thread name `wap-tokio`) in `src/lib.rs`; `pub mod backend; pub mod bridge; pub mod desktop; pub mod store;`. `backend/mod.rs`: `pub mod accounts; pub mod actor; pub mod keystore; pub mod messages; pub mod session;`. `bridge/mod.rs`: `pub mod app_controller; pub mod qr_image;`. `desktop/mod.rs`: `pub mod autostart; pub mod desktop_bridge; pub mod tray;`. The build.rs discovery rules below.

- [ ] **Step 1: `Cargo.toml`**: `[package] name = "whatsappplasma"`, `edition = "2024"`, `license = "GPL-3.0-or-later"`, `rust-version = "1.100"`; `[lib] path = "src/lib.rs"`, `[[bin]] name = "whatsapp-plasma" path = "src/main.rs"`; `[workspace]` with `exclude = [".agents"]`. Dependencies copied from `references/kirigami/setup-rust/Cargo.toml` (cxx 1.0.194, cxx-qt 0.8.1, cxx-qt-lib 0.8.1 `qt_full`, cxx-qt-lib-extras 0.8.1, build-dep cxx-qt-build 0.8.1 `link_qt_object_files`), `cxx-kde-frameworks = { git = "https://invent.kde.org/libraries/cxx-kde-frameworks.git", rev = "<notes §F>" }`, `whatsapp-rust = { git = "https://github.com/oxidezap/whatsapp-rust", tag = "v0.8.0", features = ["voip", "tracing"] }` (git, not path, so worktrees and Flatpak resolve it), and every crate of notes §I at its pinned version.
- [ ] **Step 2: `build.rs`**: `CxxQtBuilder::new_qml_module(QmlModule::new("io.github.whatsapp_plasma.WhatsAppPlasma").qml_files(<all *.qml under src/qml, sorted>)).files(<every .rs under src/ whose text contains "#[cxx_qt::bridge">)`; if `src/cpp/*.cpp` exist, compile them with the notes §C hook, add include dirs `$KF6_INCLUDE_DIR/KStatusNotifierItem` (default `/usr/include/KF6`), link-search `$KF6_LIB_DIR` when set, link `KF6StatusNotifierItem`, Qt modules `Widgets` and `DBus`. Emit `cargo:rerun-if-changed=src` and `cargo:rerun-if-env-changed=KF6_INCLUDE_DIR`/`KF6_LIB_DIR`. Add any lib→bin init macro from notes §D.
- [ ] **Step 3: `src/main.rs`** per `references/rust/rust-bindings/main.rs`: `QApplication::new()`, `KCrash::initialize()`, `KLocalizedString::set_application_domain("whatsapp-plasma")`, `QGuiApplication::set_desktop_file_name(APP_ID)`, the `QQuickStyle` `org.kde.desktop` fallback, `KAboutData::from("whatsapp-plasma", i18nc("@title", "WhatsApp-Plasma"), "0.1.0", i18nc("@info", "Unofficial WhatsApp client for Plasma"), License::GPL_V3)`, `ki18n::setup_localized_context`, load the qrc path from Global Constraints, `app.exec()`. Parse args before Qt: `--smoke`, `--smoke-page=<name>`, `--minimized` (unknown args ignored; QML reads `Qt.application.arguments` itself).
- [ ] **Step 4: `src/qml/Main.qml`**: `Kirigami.ApplicationWindow { id: root; title: i18nc("@title:window", "WhatsApp-Plasma"); property bool trayActive: false; visible: false }` with an initial `Kirigami.Page` placeholder; `Component.onCompleted: Qt.callLater(() => root.show())`. Smoke hook: if `Qt.application.arguments` contains `--smoke` or a `--smoke-page=<name>` arg, on the first `onFrameSwapped` print `console.info("SMOKE: window shown " + width + "x" + height)` then `Qt.quit()`; with `--smoke-page=<name>`, first `pageStack.push(Qt.resolvedUrl(name + ".qml"))` and print after that page's `Component.onCompleted`. If the push fails, print `SMOKE: page failed <name>` and `Qt.exit(1)`.
- [ ] **Step 5: Verify**: run gate steps 1–4. Expected: build/clippy/test pass; `SMOKE: window shown` printed, exit 0.
- [ ] **Step 6: Commit**: `git add -A Cargo.toml Cargo.lock build.rs src && git commit -m "feat: cargo skeleton with auto-discovering build.rs and Kirigami window"`

### Task 5: Command / DomainEvent types and the Hub

**Files:**
- Create: `src/backend/messages.rs`

**Interfaces:**
- Consumes: `tokio::sync::mpsc`.
- Produces (all `pub`, all `Debug + Clone + PartialEq`):
  - `enum PairMode { Qr, Code { phone: String } }` (phone = digits only, normalised by the bridge)
  - `enum Command { StartPairing(PairMode), Logout, Shutdown }`
  - `enum DomainEvent { NeedsOnboarding, QrCode { code: String, timeout_secs: u64 }, QrExhausted, PairCode { code: String, timeout_secs: u64 }, PairCodeError { message: String }, Paired { account_id: String, pn: Option<String> }, Connecting, Connected, Disconnected, LoggedOut { account_id: String }, TemporaryBan { message: String }, Error { code: ErrorCode, message: String } }`
  - `enum ErrorCode { Keystore, Storage, Link, AlreadyRunning }`
  - `trait EventSink: Send + Sync { fn emit(&self, ev: DomainEvent) -> bool; }` (`false` = sink is gone)
  - `struct Hub` with `fn new() -> Self`, `fn set_command_sender(&self, tx: mpsc::UnboundedSender<Command>)`, `fn send(&self, cmd: Command) -> bool` (false when no sender or closed), `fn subscribe(&self, sink: Arc<dyn EventSink>)`, and `impl EventSink for Hub` (broadcast; drops sinks returning false; returns true). `pub fn hub() -> &'static Hub` (process-global `OnceLock`; per-account hubs can be added later).

- [ ] **Step 1: Write failing tests** in `messages.rs` `#[cfg(test)]`: `hub_send_without_sender_returns_false`; `hub_send_reaches_receiver` (`set_command_sender`, `send(Command::Logout)`, `rx.try_recv() == Ok(Command::Logout)`); `hub_drops_dead_sinks` (sink A returns true, sink B returns false; emit twice; B called once, A twice).
- [ ] **Step 2: Run**: `nix develop -c cargo test backend::messages` → FAIL (types missing).
- [ ] **Step 3: Implement** (sinks in `Mutex<Vec<Arc<dyn EventSink>>>`; never hold the lock while calling `emit`: clone the vec, emit, then retain).
- [ ] **Step 4: Run** the same command → PASS; then clippy.
- [ ] **Step 5: Commit**: `git commit -m "feat: command/event types and hub between bridge and backend"`

### Task 6: Offscreen smoke script that fails on QML warnings

**Files:**
- Create: `tests/smoke.sh` (executable)

**Interfaces:**
- Consumes: the `--smoke` / `--smoke-page=` contract of Task 4.
- Produces: `tests/smoke.sh [page...]` — runs `--smoke` and then `--smoke-page=<page>` for each argument; exit 0 only if every run exits 0, stdout+stderr contains `SMOKE: window shown`, and stderr has no line matching `qml:|\.qml:[0-9]+|QML |ReferenceError|TypeError|is not installed|is not a type|Cannot assign` except the `SMOKE:` lines.

- [ ] **Step 1: Write the script**: `cargo build --locked`, then for each run `QT_QPA_PLATFORM=offscreen timeout 20 ./target/debug/whatsapp-plasma <args> 2>err.log >out.log`; print the offending lines on failure. `--smoke` sets a temp `XDG_DATA_HOME`/`XDG_CONFIG_HOME` (implemented in Task 19's `main.rs`; until then the script itself exports `XDG_DATA_HOME=$(mktemp -d)` and `XDG_CONFIG_HOME=$(mktemp -d)`).
- [ ] **Step 2: Prove it catches warnings**: temporarily add `Text { text: undefinedThing }` to `Main.qml`, run `nix develop -c tests/smoke.sh` → Expected: exit ≠ 0 and the `ReferenceError` line printed. Revert.
- [ ] **Step 3: Run**: `nix develop -c tests/smoke.sh` → Expected: exit 0.
- [ ] **Step 4: Commit**: `git add tests/smoke.sh && git commit -m "test: offscreen smoke script failing on QML warnings"`

### Task 7: Account paths, registry and the single-instance lock

**Files:**
- Modify (stub → owned): `src/backend/accounts.rs`

**Interfaces:**
- Consumes: `APP_ID`.
- Produces:
  - `pub fn data_root() -> PathBuf` (`$XDG_DATA_HOME/<APP_ID>`, fallback `$HOME/.local/share/<APP_ID>`)
  - `pub struct AccountPaths { pub dir: PathBuf, pub whatsapp_db: PathBuf, pub app_db: PathBuf, pub media: PathBuf }`, `pub fn account_paths(root: &Path, id: &str) -> AccountPaths` (`root/accounts/<id>/{whatsapp.db,app.db,media}`)
  - `#[derive(Serialize, Deserialize)] pub struct AccountEntry { pub id: String, pub pn: Option<String>, pub paired: bool, pub created_unix: u64 }`; `pub struct Registry { pub version: u32 /* = 1 */, pub active: Option<String>, pub accounts: Vec<AccountEntry> }`
  - `pub fn load_registry(root: &Path) -> io::Result<Registry>` (missing → empty; unparsable → rename to `accounts.json.bak`, log a warning, return empty)
  - `pub fn save_registry(root: &Path, reg: &Registry) -> io::Result<()>` (write `accounts.json.tmp`, fsync, rename)
  - `pub fn new_account_id() -> String` (16 random bytes, lowercase hex, 32 chars)
  - `pub fn create_account_dir(root: &Path, id: &str) -> io::Result<AccountPaths>` (dirs 0700, creates `media/`)
  - `pub fn remove_account(root: &Path, reg: &mut Registry, id: &str) -> io::Result<()>` (deletes the dir, removes the entry, clears `active` if it was it, saves)
  - `pub struct InstanceLock(File)`; `pub fn acquire_instance_lock(root: &Path) -> io::Result<Option<InstanceLock>>` (`flock(LOCK_EX|LOCK_NB)` on `root/instance.lock`; `None` when held elsewhere)

- [ ] **Step 1: Failing tests** (all on `tempfile::tempdir()`): `registry_roundtrip`; `missing_registry_is_empty`; `corrupt_registry_is_backed_up` (write `{nope`, load → empty, `accounts.json.bak` exists with `{nope`); `account_paths_layout` (exact file names); `account_dir_is_private` (mode `0o700`); `remove_account_leaves_others` (two accounts, remove one, other dir and entry intact); `new_account_id_is_32_hex`; `instance_lock_is_exclusive` (first `Some`, second `None`, after drop `Some` again).
- [ ] **Step 2: Run**: `nix develop -c cargo test backend::accounts` → FAIL.
- [ ] **Step 3: Implement** (`libc::flock`, `std::os::unix::fs::PermissionsExt`).
- [ ] **Step 4: Run** → PASS; clippy.
- [ ] **Step 5: Commit**: `git commit -m "feat: per-account paths, registry and single-instance lock"`

### Task 8: Keystore (Secret Service / Secret portal) behind a trait

**Files:**
- Modify (stub → owned): `src/backend/keystore.rs`

**Interfaces:**
- Consumes: notes §I (oo7 API), `APP_ID`.
- Produces:
  - `pub struct DbKey(pub [u8; 32])` with `fn to_hex(&self) -> String` (64 lowercase hex chars; `Debug` prints `DbKey(<redacted>)`)
  - `#[async_trait] pub trait SecretStore: Send + Sync { async fn get(&self, account_id: &str) -> Result<Option<DbKey>, KeystoreError>; async fn put(&self, account_id: &str, key: &DbKey) -> Result<(), KeystoreError>; async fn delete(&self, account_id: &str) -> Result<(), KeystoreError>; }`
  - `pub async fn get_or_create_key(store: &dyn SecretStore, account_id: &str) -> Result<DbKey, KeystoreError>` (random 32 bytes on first use)
  - `pub struct Oo7Store` (real; attributes `{"application": APP_ID, "account": id, "purpose": "app-db"}`, label `"WhatsApp-Plasma database key"`; `oo7::Keyring::new()` picks the Secret portal inside Flatpak and the host Secret Service (KWallet) otherwise)
  - `pub struct MemoryStore` (`#[derive(Default)]`, `Mutex<HashMap>`, plus `pub fn failing() -> MemoryStore` whose every call returns `KeystoreError::Unavailable`) — public so the actor tests (Task 10) use it
  - `#[derive(thiserror::Error, Debug)] pub enum KeystoreError { #[error("secret service unavailable: {0}")] Unavailable(String), #[error("stored key is malformed")] Malformed }`

- [ ] **Step 1: Failing tests** on `MemoryStore`: `get_or_create_generates_then_reuses` (two calls → same key); `keys_differ_per_account`; `delete_removes`; `failing_store_propagates_unavailable`; `debug_redacts_key` (`format!("{:?}", key)` contains no hex of the key).
- [ ] **Step 2: Run**: `nix develop -c cargo test backend::keystore` → FAIL.
- [ ] **Step 3: Implement** both stores. `Oo7Store` is not unit-tested (needs a session bus); it is exercised by `scripts/live-smoke.sh`.
- [ ] **Step 4: Run** → PASS; clippy.
- [ ] **Step 5: Commit**: `git commit -m "feat: database key storage via Secret Service with in-memory fake"`

### Task 9: SQLCipher open of app.db

**Files:**
- Modify (stub → owned): `src/store/mod.rs`

**Interfaces:**
- Consumes: `DbKey::to_hex` (Task 8; until merged, take `key_hex: &str`).
- Produces: `pub fn open_app_db(path: &Path, key_hex: &str) -> Result<rusqlite::Connection, StoreError>` — runs `PRAGMA key = "x'<hex>'"` first, then `SELECT count(*) FROM sqlite_master` (wrong key → `StoreError::WrongKey`), `PRAGMA journal_mode = WAL`, `PRAGMA foreign_keys = ON`; if `user_version` = 0 creates `settings(key TEXT PRIMARY KEY, value TEXT NOT NULL)` and sets `user_version = 1`. P1 adds schema v2+ on top. `#[derive(thiserror::Error, Debug)] pub enum StoreError { WrongKey, Sqlite(#[from] rusqlite::Error) }`.

- [ ] **Step 1: Failing tests**: `opens_and_persists` (write a settings row, reopen with same key, read it); `wrong_key_is_rejected` (`matches!(err, StoreError::WrongKey)`); `file_is_not_plaintext` (first 16 bytes ≠ `b"SQLite format 3\0"`); `user_version_is_1`.
- [ ] **Step 2: Run**: `nix develop -c cargo test store::` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS; clippy.
- [ ] **Step 5: Commit**: `git commit -m "feat: SQLCipher-encrypted app.db open with key check"`

### Task 10: BackendActor with a fake link

**Files:**
- Modify (stub → owned): `src/backend/actor.rs`

**Interfaces:**
- Consumes: Tasks 5, 7, 8, 9.
- Produces:
  - `#[async_trait] pub trait LinkDriver: Send + Sync { async fn start(&self, paths: &AccountPaths, key: &DbKey, mode: Option<PairMode>, events: mpsc::UnboundedSender<DomainEvent>) -> Result<(), String>; async fn logout(&self) -> Result<(), String>; async fn stop(&self); }` (`mode: None` = resume an already-paired account)
  - `pub struct ActorDeps { pub root: PathBuf, pub link: Arc<dyn LinkDriver>, pub keys: Arc<dyn SecretStore>, pub sink: Arc<dyn EventSink> }`
  - `pub async fn run_actor(deps: ActorDeps, commands: mpsc::UnboundedReceiver<Command>)` — returns after `Command::Shutdown` or when the command channel closes.
- Behaviour (decided here):
  - Start: `load_registry`. If `active` is a `paired` account → key via `get_or_create_key`, `open_app_db` (then drop the connection; P1 keeps it), emit `Connecting`, `link.start(paths, key, None, tx)`. Otherwise emit `NeedsOnboarding`.
  - `StartPairing(mode)`: reuse the active unpaired account or create one (`new_account_id`, `create_account_dir`, registry entry `paired:false`, `active = id`, save). Key first: on `KeystoreError` emit `Error{code: Keystore, ..}`, remove the just-created account dir, and stop (no `app.db` is created without a key). Then `open_app_db`, `link.stop()`, `link.start(.., Some(mode), tx)`.
  - Link events (`select!` on commands and the link's receiver): forward every event to `sink`; on `Paired{pn,..}` set `paired = true`, `pn`, save registry and re-emit with the real `account_id`; on `LoggedOut` (server side) wipe that account (`remove_account` + `keys.delete`) then emit `LoggedOut{account_id}` and `NeedsOnboarding`.
  - `Logout`: `link.logout()` then the same wipe and emits. `Shutdown`: `link.stop()` and return.

- [ ] **Step 1: Failing tests** (`#[tokio::test]`, temp root, `MemoryStore`, a `FakeLink` recording calls and holding the `events` sender so the test can inject events, a `VecSink` collecting events):
  - `fresh_start_needs_onboarding` → first event `NeedsOnboarding`, no `accounts/` entries.
  - `pairing_creates_account_and_encrypted_db` → after `StartPairing(Qr)`: one registry entry `paired:false`, `app.db` exists and is not plaintext, `FakeLink.start` called with `Some(PairMode::Qr)`.
  - `paired_event_marks_registry` → inject `Paired{account_id:"".into(), pn:Some("5511987654321".into())}` → registry entry `paired:true`, pn set; sink got `Paired` with the real id.
  - `actor_resumes_paired_account` → registry pre-seeded paired → events start with `Connecting`, `FakeLink.start` called with `None`.
  - `actor_keystore_failure_emits_error_and_creates_no_db` → `MemoryStore::failing()`, `StartPairing(Qr)` → `Error{code: Keystore,..}`, no `app.db` anywhere under root, registry has no entries.
  - `logout_wipes_only_that_account` → two registry accounts (B inactive with its dir), `Logout` → A's dir and key gone, B's dir and entry intact, events end with `LoggedOut{A}`, `NeedsOnboarding`.
  - `server_logged_out_wipes_account` → inject `LoggedOut` from the link → same wipe.
- [ ] **Step 2: Run**: `nix develop -c cargo test backend::actor` → FAIL.
- [ ] **Step 3: Implement** `run_actor`.
- [ ] **Step 4: Run** → PASS; clippy.
- [ ] **Step 5: Commit**: `git commit -m "feat: backend actor for pairing, resume and logout"`

### Task 11: Real link driver on the whatsapp-rust Bot

**Files:**
- Modify (stub → owned): `src/backend/session.rs`

**Interfaces:**
- Consumes: `LinkDriver` (Task 10), notes §H (`WHATSAPP_DB` outcome), whatsapp-rust v0.8.0: `Bot::builder().with_backend(SqliteStore::open(url).await?)`, `.on_qr_code(|code: String, timeout: Duration| ..)`, `.on_pair_code(|code, timeout| ..)`, `.on_pair_code_error(|err: PairingCodeError, client| ..)`, `.on_connected(|client| ..)`, `.on_logged_out(|ev: LoggedOut| ..)`, `.on_event(..)` for `PairSuccess`, `PairingQrCodesExhausted`, `Disconnected`, `TemporaryBan`, `.with_pair_code(PairCodeOptions { phone_number, ..Default::default() })`, `.with_push_name("WhatsApp-Plasma")`, `.build().await` → `Bot`, `bot.client()`, `bot.spawn()` → `BotHandle` (`shutdown()`), `client.logout()`. Check field names in `labs/whatsapp-rust/wacore/src/types/events.rs` and `src/bot.rs:1222-1330` (reading only; never copy code).
- Produces: `pub struct WaLink` with `pub fn new() -> Self`, `impl LinkDriver for WaLink`; `pub fn whatsapp_db_url(paths: &AccountPaths, key: &DbKey) -> String` — `uri-key` outcome: the URI form recorded in notes §H; `plaintext-gap`: `paths.whatsapp_db` as a plain path, plus a `log::warn!` once at start naming spec §9.

- [ ] **Step 1: Failing test**: `whatsapp_db_url_points_into_account_dir` (URL contains `accounts/<id>/whatsapp.db`; for `uri-key` also contains the key hex; for `plaintext-gap` does not).
- [ ] **Step 2: Run**: `nix develop -c cargo test backend::session` → FAIL.
- [ ] **Step 3: Implement** `WaLink`: `start` builds and `spawn`s the bot (stores the `BotHandle` and `Arc<Client>` in a `tokio::sync::Mutex<Option<..>>`), maps crate callbacks to `DomainEvent` (`timeout.as_secs()`; `PairSuccess` → `Paired{account_id: String::new(), pn: Some(<jid user>)}`; the actor fills the id); `stop` = `shutdown()` on the handle; `logout` = `client.logout().await` mapped to `String` errors. Register no durability hook in P0 (P1 L1b owns that; P0 receives no messages into `app.db`).
- [ ] **Step 4: Run** → PASS; full gate 1–3.
- [ ] **Step 5: Commit**: `git commit -m "feat: whatsapp-rust link driver for QR and phone-code pairing"`

### Task 12: QR module matrix

**Files:**
- Modify (stub → owned): `src/bridge/qr_image.rs`

**Interfaces:**
- Consumes: `qrcode` crate (notes §I).
- Produces: `pub fn qr_matrix(payload: &str) -> Option<(u32, String)>` — side length in modules and a row-major string of `'1'` (dark) / `'0'` (light), length = side², no quiet zone (QML draws it). `None` for an empty payload. (Spec §5.4 names a QImage provider; a matrix drawn by a QML `Canvas` with theme colours avoids a C++ image provider — deviation recorded in Task 20's README.)

- [ ] **Step 1: Failing tests**: `matrix_is_square` (`s.len() == side*side`, side ≥ 21); `matrix_has_finder_pattern` (top-left 7×7: row 0 all `'1'`, row 1 = `1000001`); `empty_payload_is_none`; a realistic payload of 4 comma-separated base64 segments (~160 chars) encodes.
- [ ] **Step 2: Run**: `nix develop -c cargo test bridge::qr_image` → FAIL.
- [ ] **Step 3: Implement** with `qrcode::QrCode::new` and `to_colors()`.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit**: `git commit -m "feat: QR payload to module matrix"`

### Task 13: AppController QML singleton

**Files:**
- Modify (stub → owned): `src/bridge/app_controller.rs`

**Interfaces:**
- Consumes: `hub()`, `Command`, `PairMode`, `DomainEvent`, `EventSink` (Task 5); `qr_matrix` (Task 12); notes §A (Threading), §E (singleton).
- Produces, QML (`import io.github.whatsapp_plasma.WhatsAppPlasma`), singleton `AppController`:
  - properties: `state: QString` (`"onboarding" | "pairing" | "syncing" | "ready"`), `qrSide: i32`, `qrModules: QString`, `qrTimeoutSecs: i32`, `qrExhausted: bool`, `pairCode: QString` (formatted `ABCD-EFGH`), `phoneNumber: QString` (own number once paired, digits), `errorText: QString`, `banned: bool`
  - invokables: `startQrPairing()`, `startCodePairing(phone: QString) -> bool` (false + `errorText` set when the number is invalid; no command sent), `logout()`, `clearError()`
  - Rust (pure, testable): `pub struct ControllerState { pub state: &'static str, pub qr: Option<(u32, String)>, pub qr_timeout_secs: u64, pub qr_exhausted: bool, pub pair_code: String, pub phone: String, pub error: String, pub banned: bool }` (`Default` = `"onboarding"`), `pub fn reduce(s: &mut ControllerState, ev: &DomainEvent)`, `pub fn normalize_phone(input: &str) -> Option<String>`, `pub fn format_pair_code(code: &str) -> String`.
- Mapping in `reduce`: `NeedsOnboarding`/`LoggedOut` → `onboarding` and clear qr/code/phone; `QrCode` → `pairing`, set qr + timeout, `qr_exhausted=false`; `QrExhausted` → `qr_exhausted=true`; `PairCode` → `pairing`, `pair_code`; `PairCodeError{message}` → `error = message`; `Paired{pn}` → `syncing`, `phone = pn`; `Connecting` → `syncing` unless already `ready`; `Connected` → `ready`; `TemporaryBan` → `banned=true`, error set; `Error{message}` → error set (state unchanged); `Disconnected` → unchanged.
- In `Initialize`: subscribe a `QtSink(CxxQtThread<AppController>)` to `hub()`; `emit` queues a closure that runs `reduce` on the object's Rust state and sets the changed properties; `emit` returns `false` when `queue` returns `Err`.

- [ ] **Step 1: Failing tests** (pure Rust): `normalize_phone_cases` — `"+55 (11) 98765-4321"` → `Some("5511987654321")`, `"0055 11 98765 4321"` → `Some("5511987654321")`, `"123456"` → `None`, `"1234567890123456"` → `None`, `"55abc11"` → `None`; `format_pair_code("ABCDEFGH") == "ABCD-EFGH"`; `reduce_full_qr_flow` (NeedsOnboarding → QrCode → Paired → Connected ends `ready` with phone set); `reduce_logout_clears` ; `reduce_connecting_does_not_downgrade_ready`; `reduce_ban_sets_flag`.
- [ ] **Step 2: Run**: `nix develop -c cargo test bridge::app_controller` → FAIL.
- [ ] **Step 3: Implement** the pure functions, then the `#[cxx_qt::bridge]` QObject (syntax from notes §A/§E, cited in a comment).
- [ ] **Step 4: Run** → PASS; gate 1–4.
- [ ] **Step 5: Commit**: `git commit -m "feat: AppController singleton with pairing state machine"`

### Task 14: Onboarding pages (warning, QR, phone code)

**Files:**
- Modify (stub → owned): none. Create: `src/qml/onboarding/WelcomePage.qml`, `src/qml/onboarding/PairQrPage.qml`, `src/qml/onboarding/PairCodePage.qml`

**Interfaces:**
- Consumes: `AppController` (Task 13). References: `references/kirigami/{introduction-pages,components-inlinemessages,components-controls,style-colors}/`, HIG `hig/status_changes.md`.
- Produces: three `Kirigami.Page`s. `WelcomePage` emits `signal accepted(string method)` with `"qr"` or `"code"`; `PairQrPage` and `PairCodePage` emit `signal useOtherMethod()`. Main.qml (Task 19) does the navigation.

- [ ] **Step 1: `WelcomePage.qml`**: title `i18nc("@title", "Welcome")`; `Kirigami.InlineMessage { type: Kirigami.MessageType.Warning; visible: true; text: i18nc("@info", "WhatsApp-Plasma is an unofficial client. It is not made or endorsed by WhatsApp or Meta. Using it may get your WhatsApp account temporarily or permanently banned.") }`; a `QQC2.CheckBox` `i18nc("@option:check", "I understand the risk")`; two buttons enabled only when checked: `i18nc("@action:button", "Link with QR code")` → `accepted("qr")`, `i18nc("@action:button", "Link with phone number")` → `accepted("code")`.
- [ ] **Step 2: `PairQrPage.qml`**: on `Component.onCompleted` call `AppController.startQrPairing()`. A square `Canvas` (size `Kirigami.Units.gridUnit * 14`) paints `AppController.qrModules` with a quiet zone of 4 modules; dark modules use whichever of `Kirigami.Theme.textColor`/`Kirigami.Theme.backgroundColor` is darker (`Kirigami.ColorUtils.brightnessForColor`), light modules the other, so the code is dark-on-light under any theme; repaint on `qrModulesChanged`. Countdown label from `qrTimeoutSecs` with a 1 s `Timer`, restarted on each new code. Instructions `i18nc("@info", "On your phone open WhatsApp → Settings → Linked devices → Link a device, then scan this code.")`. When `qrExhausted` or the countdown hits 0: a "Refresh code" button → `startQrPairing()`. `Kirigami.InlineMessage` (Error) bound to `errorText`. Link button `i18nc("@action:button", "Link with phone number instead")` → `useOtherMethod()`.
- [ ] **Step 3: `PairCodePage.qml`**: `QQC2.TextField` (`inputMethodHints: Qt.ImhDialableCharactersOnly`, placeholder `i18nc("@info:placeholder", "Phone number with country code")`); "Get code" calls `startCodePairing(text)`; when `pairCode !== ""` show it in `Kirigami.Heading { level: 1 }` with a copy button and `i18nc("@info", "On your phone open WhatsApp → Linked devices → Link with phone number, and enter this code.")`; error `InlineMessage` bound to `errorText`; `useOtherMethod()` link to QR.
- [ ] **Step 4: Smoke-load each page**: `nix develop -c tests/smoke.sh onboarding/WelcomePage onboarding/PairQrPage onboarding/PairCodePage` → Expected: exit 0, no QML warnings. (With no backend running, `startQrPairing` sends nothing; `Hub::send` returns false and the page shows its empty state.)
- [ ] **Step 5: Commit**: `git add src/qml/onboarding && git commit -m "feat: onboarding pages with ban warning, QR and phone-code linking"`

### Task 15: Tray icon via KStatusNotifierItem shim

**Files:**
- Create: `src/cpp/tray.h`, `src/cpp/tray.cpp`
- Modify (stub → owned): `src/desktop/tray.rs`
- Fallback only (notes §C `Status: fallback`): create `src/qml/system/Tray.qml` instead of the C++ files.

**Interfaces:**
- Consumes: notes §C (hook + extern syntax), `KF6_INCLUDE_DIR`/`KF6_LIB_DIR` handled by build.rs (Task 4).
- Produces: `pub fn install_tray(engine: Pin<&mut QQmlApplicationEngine>) -> bool` in `src/desktop/tray.rs` (wraps the C++ `bool wap_install_tray(QQmlApplicationEngine&, const QString& appId, const QString& title)`). C++ behaviour: take the first root object that is a `QWindow`; create a `KStatusNotifierItem(appId, qApp)` with `setIconByName(appId)`, `setTitle(title)`, `setCategory(KStatusNotifierItem::Communications)`, `setStatus(KStatusNotifierItem::Active)`, `setAssociatedWindow(window)` (Plasma's show/hide on activate; standard Quit action stays enabled); `QGuiApplication::setQuitOnLastWindowClosed(false)`; `window->setProperty("trayActive", true)`; return false (and touch nothing) if there is no window.
- Fallback contract: `Tray.qml` is a `Qt.labs.platform.SystemTrayIcon` with Show/Hide and Quit menu items; `install_tray` then only sets `trayActive` and returns `SystemTrayIcon.available`.

- [ ] **Step 1: Write the shim** (SPDX header; `#include <KStatusNotifierItem>`).
- [ ] **Step 2: Build**: `nix develop -c cargo build --locked` → Expected: compiles and links `KF6StatusNotifierItem`.
- [ ] **Step 3: Manual check (record result in the commit body)**: temporarily call `install_tray` after `engine.load` in a scratch branch of `main.rs`, run `nix develop -c cargo run`, confirm the icon appears in the Plasma tray, left click hides/shows the window, Quit exits. Revert the scratch call (Task 19 wires it).
- [ ] **Step 4: Gate 1–4.**
- [ ] **Step 5: Commit**: `git commit -m "feat: KStatusNotifierItem tray shim"`

### Task 16: Autostart (XDG autostart or Background portal) and Desktop bridge

**Files:**
- Modify (stubs → owned): `src/desktop/autostart.rs`, `src/desktop/desktop_bridge.rs`

**Interfaces:**
- Consumes: `runtime()`, `APP_ID`, `BIN_NAME`, ashpd (notes §I), notes §A/§E.
- Produces:
  - `pub fn in_flatpak() -> bool` (`FLATPAK_ID` env set)
  - `pub fn autostart_desktop_entry() -> String` — exactly:
    ```
    [Desktop Entry]
    Type=Application
    Name=WhatsApp-Plasma
    Exec=whatsapp-plasma --minimized
    Icon=io.github.whatsapp_plasma.WhatsAppPlasma
    X-KDE-autostart-phase=2
    X-GNOME-Autostart-enabled=true
    NoDisplay=true
    ```
  - `pub fn autostart_path(config_home: &Path) -> PathBuf` (`<config_home>/autostart/io.github.whatsapp_plasma.WhatsAppPlasma.desktop`)
  - `pub fn set_host_autostart(config_home: &Path, enabled: bool) -> io::Result<()>` / `pub fn host_autostart_enabled(config_home: &Path) -> bool`
  - `pub async fn set_autostart(enabled: bool) -> Result<(), String>` (Flatpak → ashpd Background request with `auto_start(enabled)`, command `["whatsapp-plasma", "--minimized"]`, reason `i18nc("@info", "Receive messages while the window is closed")` converted to `String`; host → `set_host_autostart` on `$XDG_CONFIG_HOME` or `~/.config`)
  - QML singleton `Desktop`: property `autostart: bool` (host: `host_autostart_enabled` at init; Flatpak: the portal cannot be queried, so the last accepted value is kept in `<data_root>/desktop.json` as `{"autostart": bool}`), invokable `setAutostart(enabled: bool)` which runs `set_autostart` on `runtime()` and queues the result back (on error keep the old value and set `errorText: QString`).

- [ ] **Step 1: Failing tests**: `host_autostart_roundtrip` (temp config dir: enable → file exists with exact content; `host_autostart_enabled` true; disable → file gone); `desktop_entry_validates` (write the entry to a temp file and run `desktop-file-validate` via `std::process::Command`; skip with a printed note if the tool is absent).
- [ ] **Step 2: Run**: `nix develop -c cargo test desktop::autostart` → FAIL.
- [ ] **Step 3: Implement** both files.
- [ ] **Step 4: Run** → PASS; gate 1–4.
- [ ] **Step 5: Commit**: `git commit -m "feat: autostart via XDG autostart or the Background portal"`

### Task 17: Desktop file, icon, metainfo and CMake install

**Files:**
- Create: `data/io.github.whatsapp_plasma.WhatsAppPlasma.desktop`, `data/io.github.whatsapp_plasma.WhatsAppPlasma.svg`, `data/io.github.whatsapp_plasma.WhatsAppPlasma.metainfo.xml`, `CMakeLists.txt`

**Interfaces:**
- Consumes: `references/desktop-file/_index.md`, `references/rust/rust-app/simplemdviewer_final/CMakeLists.txt`, `references/icons/features/_index.md`.
- Produces: installable files used by the Flatpak (Task 18).

- [ ] **Step 1: `.desktop`**: `Name=WhatsApp-Plasma`, `GenericName=Messaging Client`, `Comment=Unofficial WhatsApp client for Plasma`, `Exec=whatsapp-plasma`, `Icon=io.github.whatsapp_plasma.WhatsAppPlasma`, `Type=Application`, `Terminal=false`, `Categories=Network;InstantMessaging;Chat;Qt;KDE;`, `StartupNotify=true`, `StartupWMClass=whatsapp-plasma`.
- [ ] **Step 2: Icon**: own art, 128×128 viewBox scalable SVG: a rounded speech bubble with three dots in Breeze-style flat colours (icons are artwork, not UI styling, so literal colours are allowed here). No phone handset, no WhatsApp glyph or green #25D366 circle.
- [ ] **Step 3: metainfo**: `<component type="desktop-application">`, id `io.github.whatsapp_plasma.WhatsAppPlasma`, `metadata_license` `CC0-1.0`, `project_license` `GPL-3.0-or-later`, name, summary, a description paragraph stating it is unofficial, `<launchable type="desktop-id">io.github.whatsapp_plasma.WhatsAppPlasma.desktop</launchable>`, `<content_rating type="oars-1.1"><content_attribute id="social-chat">intense</content_attribute></content_rating>`, one `<release version="0.1.0" date="2026-12-06"/>`.
- [ ] **Step 4: `CMakeLists.txt`**: copy the simplemdviewer_final file, renaming the project to `whatsapp-plasma`, adding `ecm_find_qmlmodule(org.kde.kirigamiaddons.formcard REQUIRED)`, `find_package(KF6 REQUIRED COMPONENTS QQC2DesktopStyle StatusNotifierItem)`, install of `${CMAKE_BINARY_DIR}/whatsapp-plasma` and the three data files.
- [ ] **Step 5: Verify**: `nix develop -c desktop-file-validate data/*.desktop` → no output; `nix develop -c appstreamcli validate --no-net data/*.metainfo.xml` → `Validation was successful`; `nix develop -c sh -c 'cmake -B /tmp/opencode/wap-cmake -DCMAKE_INSTALL_PREFIX=/tmp/opencode/wap-prefix && cmake --build /tmp/opencode/wap-cmake && cmake --install /tmp/opencode/wap-cmake'` → binary, desktop, metainfo and icon under the prefix.
- [ ] **Step 6: Commit**: `git add data CMakeLists.txt && git commit -m "feat: desktop file, own icon, metainfo and CMake install"`

### Task 18: Flatpak manifest and runtime smoke

**Files:**
- Create: `io.github.whatsapp_plasma.WhatsAppPlasma.json`, `scripts/gen-cargo-sources.sh`, `cargo-sources.json`, `scripts/flatpak-smoke.sh`

**Interfaces:**
- Consumes: `references/rust/rust-flatpak/index.md`, `references/rust/rust-app/simplemdviewer_final/org.kde.simplemdviewer.json`, `references/flatpak/{manifest,integration}.md`; Task 17's CMake.
- Produces: gate step 5 (`scripts/flatpak-smoke.sh`).

- [ ] **Step 1: Manifest**: copy `org.kde.simplemdviewer.json` exactly (runtime `org.kde.Platform` `6.9`, `org.kde.Sdk`, `org.freedesktop.Sdk.Extension.rust-stable`, `append-path`, Corrosion module tag `v0.6.1`, `cargo-sources.json` + `dir` + the `.cargo/config.toml` shell source), drop `desktop-file-name-suffix`, set `id` `io.github.whatsapp_plasma.WhatsAppPlasma`, `command` `whatsapp-plasma`, add a `kstatusnotifieritem` check note (it ships in the KDE runtime 6.9; if `find_package` fails, add it as a module from its KDE tarball). `finish-args`: `--share=ipc`, `--share=network`, `--socket=wayland`, `--socket=fallback-x11`, `--device=dri`, `--socket=pulseaudio`, `--filesystem=xdg-run/pipewire-0`, `--filesystem=xdg-download`, `--filesystem=xdg-data/applications:create`, `--talk-name=org.kde.StatusNotifierWatcher`, `--talk-name=org.freedesktop.Notifications`. (Camera, ScreenCast, Secret and Background are portals and need no finish-arg.) `xdg-data/applications:create` is for the P1 launcher name setting (spec §7): the override `.desktop` file goes to the host's `~/.local/share/applications/`. Trade-off: the app gets write access to that host directory, limited in use to that one override file. The P8 finish-args review (spec L8a) re-checks it.
- [ ] **Step 2: `scripts/gen-cargo-sources.sh`**: downloads `flatpak-cargo-generator.py` from `https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/<commit>/cargo/flatpak-cargo-generator.py` (pin the commit hash current at execution time and check a `sha256sum` constant in the script) into `/tmp/opencode/`, then `python3 … Cargo.lock -o cargo-sources.json`. Run it via `nix develop -c scripts/gen-cargo-sources.sh`; commit the generated `cargo-sources.json`.
- [ ] **Step 3: `scripts/flatpak-smoke.sh`**: `flatpak install --user --noninteractive flathub org.kde.Platform//6.9 org.kde.Sdk//6.9 org.freedesktop.Sdk.Extension.rust-stable//24.08` (idempotent), `flatpak-builder --user --install --force-clean build-dir io.github.whatsapp_plasma.WhatsAppPlasma.json`, then `timeout 30 flatpak run --env=QT_QPA_PLATFORM=offscreen io.github.whatsapp_plasma.WhatsAppPlasma --smoke`, applying the same stdout/stderr checks as `tests/smoke.sh` (duplicate the regex; `tests/smoke.sh` is owned by L0b and is not edited). Note: the runtime's `rust-stable` must be ≥ 1.95 (whatsapp-rust MSRV); the script prints `rustc --version` from the SDK and fails with a clear message if older.
- [ ] **Step 4: Run**: `nix develop -c scripts/flatpak-smoke.sh` → Expected: `SMOKE: window shown`, exit 0.
- [ ] **Step 5: Commit**: `git add io.github.whatsapp_plasma.WhatsAppPlasma.json cargo-sources.json scripts && git commit -m "build: Flatpak manifest on KDE runtime 6.9 with offscreen smoke"`

### Task 19: Wire runtime, actor, tray and onboarding flow in main.rs and Main.qml

**Files:**
- Modify: `src/main.rs`, `src/qml/Main.qml`
- Create: `src/qml/ReadyPage.qml`

**Interfaces:**
- Consumes: `runtime()`, `hub()`, `run_actor`, `ActorDeps`, `WaLink`, `Oo7Store`, `acquire_instance_lock`, `data_root` (L0c); `AppController` (L0d); `install_tray`, `Desktop` (L0f).
- Produces: the P0 app.

- [ ] **Step 1: `main.rs`** order: parse args; if `--smoke`/`--smoke-page`, set `XDG_DATA_HOME`/`XDG_CONFIG_HOME` to a fresh temp dir (kept for the process lifetime) and do NOT start the actor; else `acquire_instance_lock(&data_root())` → `None` ⇒ print `"WhatsApp-Plasma is already running"` to stderr (log line, not UI), exit 0. Init `env_logger`. Create `mpsc::unbounded_channel`, `hub().set_command_sender(tx)`, `runtime().spawn(run_actor(ActorDeps{ root: data_root(), link: Arc::new(WaLink::new()), keys: Arc::new(Oo7Store), sink: Arc::new(HubSink) /* forwards to hub() */ }, rx))`. Then the Task 4 Qt setup, `engine.load`, and unless smoke: `install_tray(engine)`. After `app.exec()` returns: `hub().send(Command::Shutdown)` and give the runtime ≤ 2 s (`shutdown_timeout`).
- [ ] **Step 2: `Main.qml`** state machine on `AppController.state`: `onboarding` → `pageStack.replace` WelcomePage (its `accepted("qr"|"code")` pushes PairQrPage/PairCodePage; their `useOtherMethod()` swaps); `pairing` keeps the current pair page; `syncing` → a `Kirigami.Page` with `QQC2.BusyIndicator` and `i18nc("@info", "Linking…")`; `ready` → `ReadyPage`. `onClosing: (close) => { if (root.trayActive) { close.accepted = false; root.hide() } }`. Show logic: `Component.onCompleted: Qt.callLater(() => { if (!(Qt.application.arguments.includes("--minimized") && root.trayActive)) root.show() })`. Keep Task 4's smoke hook; with `--smoke`, state stays `onboarding` so the smoke covers WelcomePage.
- [ ] **Step 3: `ReadyPage.qml`**: `Kirigami.PlaceholderMessage` `i18nc("@info", "Linked as +%1", AppController.phoneNumber)` with explanatory text that chats arrive in the next version; a `QQC2.Switch` `i18nc("@option:check", "Start at login, minimised to the tray")` bound to `Desktop.autostart` → `Desktop.setAutostart(checked)`; a "Log out" button that opens a `Kirigami.PromptDialog` (`i18nc("@info", "Log out and delete this account's local data?")`) and calls `AppController.logout()` on accept; a `Kirigami.InlineMessage` (Error) when `AppController.banned`.
- [ ] **Step 4: Gate** 1–4 plus `nix develop -c tests/smoke.sh onboarding/WelcomePage onboarding/PairQrPage onboarding/PairCodePage ReadyPage` and gate 5 (`nix develop -c scripts/gen-cargo-sources.sh && nix develop -c scripts/flatpak-smoke.sh`, committing the refreshed `cargo-sources.json`). `tests/smoke.sh` keeps its own `XDG_*` exports (harmless duplicate).
- [ ] **Step 5: Commit**: `git add src/main.rs src/qml cargo-sources.json && git commit -m "feat: wire backend actor, tray and onboarding flow"`

### Task 20: Manual live-pairing smoke script and README

**Files:**
- Create: `scripts/live-smoke.sh`, `README.md`

**Interfaces:**
- Consumes: the finished app.
- Produces: the manual P0 check the orchestrator runs once against a real secondary phone (spec §8 "Integration").

- [ ] **Step 1: `scripts/live-smoke.sh`** (interactive; refuses to run without a TTY): builds, uses `XDG_DATA_HOME=$HOME/.local/share/wap-live-smoke` and `XDG_CONFIG_HOME=$HOME/.config/wap-live-smoke` (never the real profile). Prompts in order, each followed by automatic checks where possible:
  1. "Accept the warning and link with QR using a SECONDARY phone; close the app when it shows 'Linked as'" → check `accounts.json` has one entry with `paired: true`; `accounts/<id>/whatsapp.db` and `app.db` exist; `app.db` first 16 bytes ≠ `SQLite format 3`; report `whatsapp.db` plaintext/encrypted per notes §H.
  2. Relaunch → "Did it reach 'Linked as' without a QR?" (y/n).
  3. "Close the window" → check the process is still alive (tray) via `pgrep -f whatsapp-plasma`; "Quit from the tray".
  4. Launch twice → check the second exits 0 with "already running".
  5. "Log out from the app" → check `accounts/<id>` is gone and `accounts.json` has no entries.
  6. Repeat 1 with "Link with phone number" instead of QR.
  Prints a PASS/FAIL summary.
- [ ] **Step 2: `README.md`**: what it is (unofficial; ban warning), `nix develop`, gate commands, Flatpak build, `scripts/live-smoke.sh`, data layout, the P0 deviations: QR drawn by QML `Canvas` instead of a QImage provider; `Command`/`DomainEvent` live in `backend/messages.rs`; registry code in `backend/accounts.rs`; tray moved from P1 to P0; `whatsapp.db` encryption status per notes §H.
- [ ] **Step 3: Verify**: `nix develop -c sh -n scripts/live-smoke.sh` (syntax) and the full gate 1–5 on the merged tree.
- [ ] **Step 4: Commit**: `git add scripts/live-smoke.sh README.md && git commit -m "docs: README and manual live-pairing smoke script"`
