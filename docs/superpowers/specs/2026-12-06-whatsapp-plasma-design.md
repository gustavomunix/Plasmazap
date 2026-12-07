# WhatsApp-Plasma — design (2026-12-06)

Status: draft for builder subagents. "User" = decisions the user made ("user's decision"). "Orchestrator's call" = the orchestrator decided
("orchestrator's call"); the builder may challenge these with evidence. Recon inputs (outside git): `labs/recon/backend-api.md`,
`labs/recon/ui-reference.md` (§13), `labs/recon/kde-rust-stack.md`, `labs/recon/ack-order.md` (ack-before-dispatch; §5.2),
`labs/recon/screens/{kaidan.jpg,neochat.png,whatsapp-mac.jpg}`.

## 1. Intent and why

A native WhatsApp client for KDE Plasma 6 that end users install and use every day (user). It is not a dev toy. Today a Plasma user
can choose between the official web app in a browser and Electron wrappers. Both ignore Breeze, the system tray, KNotifications and
adaptive layouts, and both use a lot of memory. `whatsapp-rust` (MIT, v0.8.0, `labs/whatsapp-rust`) implements the multi-device
protocol natively in Rust, so a Rust + cxx-qt + Kirigami app can be fully native. That stack follows the KDE Rust guide
(in-repo mirror: `.agents/skills/kde-plasma-rust/references/rust/`) (user).

## 2. Goals / Non-goals / Anti-goals

Goals
- Surface everything the crate supports (user): messaging, media, receipts/presence, history sync, chat actions, groups, communities,
  newsletters, status, contacts/profile, blocking/privacy, polls/events/labels, and 1:1 audio and video calls.
- Plasma/Breeze look and adaptive desktop layout: 3 columns wide, an icon rail at medium width, single-column with a global
  drawer in narrow windows (user). Desktop only (§3: no Plasma Mobile, no touch-first).
- Notifications arrive while the window is closed: tray icon plus optional autostart (user).
- Durable local history: messages survive restarts, crashes and reconnects. Inbound batches are persisted inside the durability
  hook before any receipt is sent (§5.2); handlers are idempotent and duplicates are expected.
- One linked account in the UI, stored multi-account-ready from day one (§3, §6).

Non-goals. Only things the crate does not support or qualify, plus the explicit platform cuts below; everything else the crate
implements is in scope (user).
- Windows/macOS builds. The crate qualifies only Linux.
- Plasma Mobile and any touch-first mobile UI. Narrow-window single-column is not a mobile port (user).
- aarch64 builds. Desktop x86_64 Linux only (user).
- Acting as the primary device or registering a phone number. The crate only links as a companion device.
- Multi-account UI. One account is shown; per-account storage and a second-instance-ready controller are required, the UI is not
  phased (user).
- Features with no crate API and no protocol seam: payments and Meta Pay, and anything beyond the crate's coverage of WhatsApp business tooling.
  Privacy settings are *not* a non-goal, even though they need raw IQ stanzas (§9).

Anti-goals (must never happen)
- An Electron or webview UI, or any embedded web.whatsapp.com.
- A hardcoded non-Plasma look. All colours come from `Kirigami.Theme`. WhatsApp green (#25D366) is only an optional accent override.
- Losing messages. No receipt is sent for a batch the store has not durably persisted: the write happens inside the durability
  hook, which returns `Err` while not durable (§5.2). The UI still updates only after commit.
- Unencrypted data at rest. Both DBs and the media cache are encrypted (§6).
- Blocking the UI thread. No network, DB or codec work runs on the Qt main thread.

## 3. Constraints

- Language and stack (user): Rust (edition 2024 and toolchain 1.100.0, the upstream pin). The docs' `kirigami/setup-rust` uses edition
  2024, cxx 1.0.194 and cxx-qt/cxx-qt-lib (`qt_full`)/cxx-qt-lib-extras/cxx-qt-build (`link_qt_object_files`) **0.8.1**, with the
  `CxxQtBuilder::new_qml_module(QmlModule::new(uri).qml_files(..)).files(..)` API; do not mix it with the 0.7 API. Also Kirigami,
  KirigamiAddons, and a small C++ shim (`src/cpp/kde_shim.{h,cpp}`, compiled by build.rs like `tray.cpp`) for KCrash,
  KAboutData and KI18n (user's decision: cxx-kde-frameworks dropped, §11).
- Backend (user): `whatsapp-rust` as a path dependency (`../labs/whatsapp-rust`) or a git dependency pinned to a tag or rev.
  Never vendor or copy it. Features: `default + voip + tracing`.
- Accounts (user's decision): ONE account in the UI, but all per-account data lives under
  `<data root>/accounts/<account-id>/` (§6; `whatsapp.db`, `app.db`, media cache) from day one, with an account
  registry at the top level of the data root (§6). `AppController`/`BackendActor` are designed so a second instance
  could be added later. Multi-account UI is not phased.
- Encryption at rest (user's decision): everything is encrypted. `app.db` uses SQLCipher (rusqlite `bundled-sqlcipher` or
  equivalent); the media cache is encrypted per file (AEAD). The key is generated on first run and stored in the Secret
  Service / KWallet (via the Secret portal under Flatpak). The crate's `whatsapp.db` is encrypted via
  `SqliteDatabaseConfig::with_connection_init` (PRAGMA key; §9, §12). Locked chats
  additionally require user auth to view. Encryption ships in P0/P1, not P3.
- Target (user's decision): desktop Linux x86_64 only. Narrow layout exists only for small windows; no aarch64, no
  touch-first, no Plasma Mobile (a non-goal, §2).
- Minimum supported platform (user's decision): KDE Plasma **6.6 LTS**. The app must not use APIs newer than what Plasma 6.6
  requires: Qt ≥ **6.10.0**, KF6 ≥ **6.22.0**, KirigamiAddons ≥ **0.10.0** (per `plasma-workspace` v6.6.0 `CMakeLists.txt`:
  `QT_MIN_VERSION`, `KF6_MIN_VERSION`, `KF6KirigamiAddons 0.10.0`; source:
  `https://invent.kde.org/plasma/plasma-workspace/-/raw/v6.6.0/CMakeLists.txt`). As a whole the LTS stack is Plasma 6.6 +
  KDE Frameworks 6.24 + KDE Gear 25.12 (KDE "Bullet-Proof" LTS initiative, supported to ~2029). CMake `find_package` calls
  pin these floors (`Qt6 6.10`, `KF6 6.22`, `KF6KirigamiAddons 0.10.0`).
- Packaging (user's decision): MVP packaging = Nix package (`nix/package.nix`, `flake.nix` `packages.default`) plus
  tarball/`.deb`/`.rpm` via CPack. Flatpak is NOT in the MVP: it lives under `packaging/flatpak/` as experimental,
  unbuilt, and out of all gates.
- Local env: NixOS 26.11, system Qt 6.12.0, KF6 6.32.0. cmake, pkg-config, ECM, KNotifications/KStatusNotifierItem/KI18n/KCrash dev
  files and kirigami-addons QML are missing from the profile, so everything builds inside the dev shell (§5.6).
- Repo layout (user): code in `source-code/` (its own git repo), scratch and research in `labs/` (outside git).
- Execution (user): Opus-low subagents in parallel worktrees, load-balanced across two Claude accounts. The orchestrator only
  coordinates. One logical change per commit.
- Legal: unofficial client. Do not use the WhatsApp logo or Meta artwork (orchestrator's call). The product name is "WhatsApp-Plasma"
  (user's decision). The app id is `io.github.whatsapp_plasma.WhatsAppPlasma` (orchestrator's call: reverse-DNS under the namespace
  `whatsapp_plasma`; dashes are not allowed in the last component, hence the CamelCase; it must not be `org.kde.*`, because this is not a KDE project). Onboarding states that the client is unofficial and that Meta may ban the account (orchestrator's call).
- License: **GPL-3.0-or-later** (orchestrator's call). We borrow and adapt QML from NeoChat and Kaidan, which are GPL-licensed (mostly
  GPL-2.0-or-later/GPL-3.0-or-later; check each file's SPDX header when borrowing and keep upstream copyright plus SPDX lines).
  whatsapp-rust (MIT), cxx-qt (MIT/Apache) and Kirigami (LGPL) are all compatible.

## 4. Approaches

- **A. Single process (chosen by user).** One binary. Qt runs on the main thread. A multi-threaded tokio runtime owns its own
  `std::thread`. A tray icon keeps the process alive when the window closes, and an optional autostart `.desktop` entry starts it at
  login (minimised to tray).
  - Pros: one codebase, one language, no IPC schema, and the simplest packaging (one Nix package + CPack).
  - Cons: a UI crash also kills the connection (mitigated by KCrash restart), and the process stays resident.
- **B. Daemon + frontend over D-Bus (rejected by user).** This gives a cleaner lifecycle, but every feature has to be specified twice
  (D-Bus API and UI), which doubles the surface for the "everything" scope. The Flatpak would also need a D-Bus service.
- **C. C++/QML UI + Rust lib (rejected by user).** This means two languages and a hand-maintained FFI, with no gain over cxx-qt. A
  small C++ shim is still allowed for KF6 APIs that lack Rust bindings (§5.5).

## 5. Architecture

### 5.1 Threads

```
main thread (Qt)                          tokio thread (multi-thread rt)
QApplication + QQmlApplicationEngine      BackendActor (owns Arc<Client>, Bot handle)
bridge QObjects / list models  <──queue── Store writer (rusqlite, one connection)
   │ #[qinvokable]                        media workers, voip pipelines (P6/P7)
   └──── Command (mpsc::UnboundedSender) ──►
```

- Qt owns `main` (no `#[tokio::main]`). The runtime is created in `main.rs` before `app.exec()` and is reachable from a
  `OnceLock<Runtime>`.
- Qt types are never touched off the main thread. Closures passed to `CxxQtThread::queue` carry only plain Rust data (String, Vec,
  DTO structs), and conversion to QString/QVariant happens inside the closure. If `queue` returns `Err`, that QObject is gone: drop it
  from the subscriber set.

### 5.2 Event flow (orchestrator's call; durability per `labs/recon/ack-order.md`)

The crate sends the delivery receipt BEFORE `on_message`/`on_event` runs, so persisting in the handler is too late: a crash
between receipt and persist loses the message by default. The only gate is the durability hook, which withholds the receipt
while it returns `Err`. Hence:

`whatsapp_rust` inbound batch → durability hook (`with_inbound_durability_hook`, `Bot` `src/bot.rs:1391-1404` / `Client`
builder `src/client/builder.rs:475-488`): persist the batch to `app.db` in `on_messages` and return `Err` while not durable
(suppresses the receipt; the server redelivers, so at-least-once) → on success the crate dispatches `Event` →
`BackendActor::on_event` (via `client.subscribe()` or `on_event`) → translate to `DomainEvent` → `Store` transaction
(batched: HistorySync/offline replay in chunks of ~500 rows per txn) → after commit, emit a `ModelDelta` (`ChatUpserted`,
`MessagesInserted{chat, rows}`, `ReceiptChanged`, `PresenceChanged`, …) → `qt_thread.queue(...)` on the `AppController` → it
routes the delta to the live models (`ChatListModel`, the open `MessageModel`s), which call `begin_insert_rows`/`data_changed`.
Group notifications and history sync use their own durability hooks (`with_group_notification_durability_hook`,
`src/bot.rs:1410`; history-sync hooks, `src/bot.rs:1433-1467`) with the same persist-or-`Err` contract.

Rules:
- The hook persists; the handler never does. `on_event` handlers are read-only plus notify: they translate, upsert idempotently
  (duplicates are expected under at-least-once) and emit deltas. Write first, notify second. Models never hold state the store
  does not have.
- Every handler path is idempotent (upserts keyed by the message key; the dispatch gate dedupes resends). The actor monitors
  `EventDeliveryStats.dropped_full`: a full Bot mailbox drops events the receipt already covered, which must surface, never hide.
- The actor coalesces deltas for each Qt tick (≤ 1 queue call per 16 ms per model) so a history-sync burst cannot flood the event loop.
- Notifications (KNotification) are raised from the delta handler on the Qt thread. They are suppressed when the chat is muted, open
  and focused, or locked.

### 5.3 Command flow (orchestrator's call)

QML calls a `#[qinvokable]` on a bridge object, for example `ChatController.sendText(chatJid, text, replyToId)`. That pushes
`Command::SendText{..}` with a request id into an `mpsc::UnboundedSender<Command>`. The actor matches the command and calls the crate.
Results come back as `CommandResult{req_id, Ok|Err(code,msg)}` through the same delta path. Optimistic UI: outgoing messages are
inserted into the store as `pending` before the send and updated on `SendResult`/`ServerAck`/`Receipt`. Failed sends stay visible with
a retry action.

### 5.4 Module layout (orchestrator's call)

```
source-code/
  AGENTS.md  CLAUDE.md -> AGENTS.md  .agents/skills/ (exist; methodology + reference docs, §13–14)
  Cargo.toml  build.rs  flake.nix  flake.lock  CMakeLists.txt (install only, Corrosion, per rust-app)  rust-toolchain.toml  README.md
  data/  io.github.whatsapp_plasma.WhatsAppPlasma.{desktop,metainfo.xml,svg}  autostart/  chat-background.svg (own art)
  src/
    main.rs               QApplication, KCrash, KAboutData, KI18n, engine load, runtime start
    backend/              tokio side, no Qt types
      mod.rs actor.rs     BackendActor, Command, DomainEvent, ModelDelta (per-account instance; no global account state,
                          so a second instance can be added later)
      session.rs          Bot builder, pairing, lifecycle, reconnect, per-account paths + registry, durability hooks (§5.2),
                          logout wipe of that account only
      keystore.rs         key generation + Secret Service / KWallet access (Secret portal under Flatpak) for SQLCipher/AEAD
      translate.rs        crate Event -> DomainEvent (+ wa::Message -> MessageContent)
      send.rs media.rs history.rs groups.rs community.rs newsletter.rs status.rs contacts.rs privacy.rs calls/…
    store/                rusqlite, migrations, queries; no Qt, no crate network types
      mod.rs schema.rs migrations/ chats.rs messages.rs contacts.rs media.rs labels.rs calls.rs
    bridge/               #[cxx_qt::bridge] files only (each listed in build.rs)
      notifier.rs         bridge signals for qml/system/Notifier.qml (§5.5)
      app_controller.rs   singleton: connection state, pairing QR/code, the one account, settings, command sink
                          (no multi-account UI; structured so a second backend instance can attach later)
      chat_list_model.rs  chat_filter (All/Unread/Favorites/Groups/Archived/Locked/Starred via roles)
      message_model.rs    one per open chat, windowed paging (load older on scroll)
      contact_model.rs group_model.rs status_model.rs newsletter_model.rs call_model.rs media_model.rs
      qr_image.rs         QR -> QImage provider (qrcode crate)
    cpp/                  tray.{h,cpp} KStatusNotifierItem shim (§5.5); notify.* only if the QML API falls short
    qml/                  see §7
  tests/                  store tests, translate tests, headless smoke
```

Ownership rule: `backend/` and `store/` never import cxx-qt, and `bridge/` never calls the crate directly. Only `Command`s go across.

### 5.5 Notifications and tray (orchestrator's call)

Revised after reading the KDE docs (`notifications/index.md`, §14). They document the same API from C++ *and QML*
(`org.kde.notification` QML types). They also require a `<appname>.notifyrc` installed with
`install(FILES … DESTINATION ${KDE_INSTALL_KNOTIFYRCDIR})`, whose name matches `QCoreApplication::applicationName` or `setComponentName`.
- **Notifications are raised in QML** (`qml/system/Notifier.qml`), driven by bridge signals. They cover per-message notifications with a
  reply action (`KNotificationReplyAction` in the docs, inline reply), "mark read", and a persistent "incoming call" notification with
  Accept/Decline. Events: `message`, `mention`, `incomingCall`, `missedCall`, `groupEvent`. No C++ is needed. If a needed type is
  missing from the QML module (verify reply action and pixmap in KF6 6.32), use the documented C++ API in the shim below.
- **Tray**: the docs name two options, `KStatusNotifierItem` (C++ only; no Rust or QML binding) and Qt's `SystemTrayIcon`
  (`Qt.labs.platform`, QML). Primary: KStatusNotifierItem through a small C++ shim (`src/cpp/tray.{h,cpp}`, compiled through the
  cxx-qt-build C++ hooks and exposed via `unsafe extern "C++"`). It provides an unread overlay, Show/Hide on activate, Quit and DND.
  Fallback: `SystemTrayIcon` from QML. That removes all C++ but loses the overlay and Plasma's activate semantics.
- `ksni`/`notify-rust` are dropped: they would bypass `.notifyrc` and Plasma's per-app notification settings.
- Closing the window hides it when the tray is enabled. Quit is only possible from the tray/menu. Session restore is in
  `labs/develop-kde-org/content/docs/features/additional-features/session-management` (KMainWindow-centric; for a QML app only the "start minimised" flag applies).

### 5.6 Nix dev shell and packaging (orchestrator's call)

`flake.nix` with `devShells.default`, pinned to the same nixpkgs rev as the system (26.11, ddb397f) so that Qt 6.12.0/KF6 6.32.0
match the running Plasma, and Qt is not mixed in one process. Packages: rust toolchain from `rust-toolchain.toml` (fenix or
rust-overlay, pinned to a release tag), cmake, pkg-config, qt6.{qtbase,qtdeclarative,qtwayland,qtmultimedia}, kdePackages.{extra-cmake-modules,
kirigami, kirigami-addons, ki18n, kcoreaddons, kcrash, knotifications, kstatusnotifieritem, qqc2-desktop-style, breeze, breeze-icons}, corrosion,
libopus, pipewire, openh264/ffmpeg (P6+), sqlite, sqlcipher. The shell exports `QMAKE`, `QML_IMPORT_PATH`, `QT_PLUGIN_PATH`
and `XDG_DATA_DIRS`. A Nix package (`nix/package.nix`, `packages.default`, built with `wrapQtAppsHook`) plus CPack
TGZ/DEB/RPM ships from P0.
Minimum Qt/KF6/KirigamiAddons API level = the Plasma 6.6 floor (Qt 6.10, KF6 6.22, KirigamiAddons 0.10.0; §3): no API newer
than what the floor ships, even though the Nix shell runs Qt 6.12/KF6 6.32. The shell being newer is a known risk with a
mitigation (§9). The Flatpak manifest is experimental only (`packaging/flatpak/`, unbuilt, out of all gates).

## 6. Data store (orchestrator's call)

Data root (user's decision): `$XDG_DATA_HOME/whatsapp-plasma/` on the host. Under the experimental Flatpak build only
(`packaging/flatpak/`) it is `$XDG_DATA_HOME/io.github.whatsapp_plasma.WhatsAppPlasma/` (orchestrator's call: the app id, so
the path matches the plan; the sandbox data dir is already per-app).

Per-account layout (user's decision) under the data root, `accounts/<account-id>/`, from day one:
`whatsapp.db` (the crate's `SqliteStore`: crypto and protocol state only), `app.db` (the app's own store: rusqlite, WAL,
`user_version` migrations), and `media/` (encrypted media cache; evictable, re-downloadable via `media_reupload`). An account
registry lives at the top level of the data root (§6). Downloaded files the user saves go to `xdg-download`.

Encryption at rest (user's decision): everything is encrypted. `app.db` uses SQLCipher (rusqlite `bundled-sqlcipher` or
equivalent); each media file is encrypted (per-file AEAD). The key is generated on first run and kept in the Secret Service /
KWallet (via the Secret portal under Flatpak). The crate's `whatsapp.db` is encrypted via
`SqliteDatabaseConfig::with_connection_init` (PRAGMA key; resolved by the L0v spike, §12). Locked chats
additionally require user auth to view (enforced in P1; lock/unlock actions land in P3).

High-level schema (each JID is stored in canonical form. LID↔PN is resolved through the crate's mapping, and `jid_alias` dedupes chats.)
- `account(id, pn, lid, push_name, about, avatar_path, paired_at)`
- `chats(jid PK, kind{dm,group,community,newsletter,status,broadcast}, name, avatar_id, last_msg_key, last_ts, unread, unread_mention,
  pinned_ts, muted_until, archived, locked, favorite, ephemeral_secs, draft, parent_community, read_only, cleared_ts)`
- `messages(chat, id, sender, from_me, ts, server_ts, kind, body, content_blob (proto bytes, so new types render later), quoted_chat,
  quoted_id, edited_ts, revoked, status{pending,sent,server_ack,delivered,read,played,failed}, starred, view_once, expires_at,
  media_id, PK(chat,id,from_me,sender))` plus an FTS5 table `messages_fts(body)`
- `message_edits(chat,id,ts,body)`, `reactions(chat,msg_id,reactor,emoji,ts)`, `receipts(chat,msg_id,participant,kind,ts)` for group detail
- `poll_votes(chat,poll_id,voter,options_hash,ts)` and `event_responses(...)`. Decryption uses the crate's `msg_secrets`.
- `media(id PK, mime, size, sha256, enc_sha256, direct_path, media_key, local_path, thumb_blob, duration, width, height, waveform, state)`
- `contacts(jid PK, push_name, saved_name, business_name, about, avatar_id, blocked, is_on_wa)`, `jid_alias(alias, canonical)`
- `groups(jid PK, subject, description, owner, created, announce, locked, approval, add_mode)` and `group_participants(jid, member, role)`
- `labels(id, name, color, deleted)`, `chat_labels`, `message_labels`
- `status_items(id, author, ts, expires, media_id, viewed)` and `newsletters(jid, name, role, muted, subscribers, …)`
- `calls(id, peer, group, video, direction, outcome, started, duration)` and `settings(key, value)`

Invariants: idempotent upserts keyed by the message key (history sync, live delivery and durability-hook redelivery overlap;
duplicates are expected). Retention is unbounded by default. Logout wipes that account's directory (both DBs and its media
cache) after confirmation; other accounts are untouched and its registry entry is removed.

## 7. UI structure

Information architecture comes from WhatsApp Mac (3 columns). Content look follows Kaidan, chrome follows NeoChat (user). The full
element→reference table is `ui-reference.md` §13; the builder copies the references from there. N = NeoChat, K = Kaidan.

```
qml/Main.qml                Kirigami.ApplicationWindow; state machine Onboarding | Pairing | Syncing | Ready (N Main.qml)
qml/onboarding/             WelcomePage (unofficial/ban warning, accept), PairQrPage (QR + countdown), PairCodePage (phone → code)
qml/nav/NavRail.qml         option A: embedded in ChatListPage as RowLayout{rail; Separator; list} (N RoomListPage:114, SpaceDrawer)
                            Chats, Updates, Communities, Calls, Media, More▾(Locked, Archived, Starred), profile footer (N UserInfoDesktop)
qml/chats/ChatListPage.qml  header (menu, title, "+" new chat), SearchField, chips All/Unread/Favorites/Groups (Kirigami.Chip,
                            ButtonGroup), ChatDelegate (K RosterItemDelegate + N RoundedItemDelegate), ChatContextMenu (N RoomContextMenu),
                            E2E footer, PlaceholderMessage
qml/chat/ChatPage.qml       header avatar/name/typing + call buttons (K ToolbarCallButton), own SVG background (K ImageBackground pattern),
                            date pills (K ChatPage sections), E2E card, MessageDelegate (K ChatMessage + MessageBackground tail/ticks),
                            ReferencedMessage, LinkPreview (N), File/Image/Audio components (K MediumPreview, Audio), reactions (K),
                            "New" divider, jump-to-bottom with count, Composer (K ChatPageSendingPane: reply/edit bar, mic⇄send,
                            hold-to-record) + AttachPopup (File, Photos & videos, Poll, Event, Contact; N SendBar menu, NewPollDialog),
                            EmojiPicker (N + tones), DropArea/paste (N RoomPage)
qml/chat/EmptyChatPage.qml  K EmptyChatPage
qml/info/                   ContactInfoDrawer / GroupInfoDrawer (N RoomDrawer as contextDrawer), MediaGrid (K MediaOverview)
qml/updates/ qml/communities/ qml/calls/ qml/media/ qml/settings/ (FormCard pages: account, privacy, notifications, storage, about)
qml/call/CallWindow.qml     separate window: remote video, self preview, mute/cam/share/hangup, group grid, waiting room
qml/system/Notifier.qml     KNotifications QML (§5.5)
```

Adaptive behaviour (desktop only; narrow = small windows, not a mobile port):
- `wideScreen` (≥ ~65 gu): labelled rail, list at 20–24 gu, conversation fills the rest, docked info drawer.
- Medium width: icon-only rail and a modal drawer.
- Narrow windows: the rail moves into `globalDrawer`, the pageStack becomes SingleColumn (list → chat push), and EmptyChatPage is skipped.
  No touch-first patterns, no mobile form factors.

Launcher name (user's decision; Settings > General, P1):
- Options: `WhatsApp-Plasma` (default) and `WhatsApp`. The setting tooltip says it is a local cosmetic choice; the default name stays `WhatsApp-Plasma`.
- Choosing `WhatsApp` writes a user-level override `io.github.whatsapp_plasma.WhatsAppPlasma.desktop` (same basename as the installed file) into
  `$XDG_DATA_HOME/applications/` with `Name=WhatsApp`; GenericName, Comment, Exec and Icon are unchanged. Switching back deletes the override.
  The installed desktop file is never edited.
- Under the experimental Flatpak build (`packaging/flatpak/`) `$XDG_DATA_HOME` is the sandbox's own directory, so the override
  would go to the host's `~/.local/share/applications/`, needing `--filesystem=xdg-data/applications:create` in that manifest's
  finish-args. Out of all gates while Flatpak stays experimental.

Colours:
- Own bubble: `Qt.tint(background, highlight@0.1)`.
- Other bubble: `Theme.backgroundColor`.
- Accent: `Theme.highlightColor`.
- Optional accent override in settings.

All strings go through `i18n()`/`i18nc()`.

## 8. Phased delivery

Common acceptance gate for every phase (orchestrator's call: most stable and AI-friendly setup):
1. `cargo build --locked`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test`
4. A **headless smoke test** (`tests/smoke.sh` or an ignored-by-default integration test): `QT_QPA_PLATFORM=offscreen timeout 15 ./target/debug/<bin>
   --smoke`. It must load Main.qml without QML warnings/errors on stderr, create the window, log `SMOKE: window shown <w>x<h>` from
   the `onVisibleChanged`/`frameSwapped` hook, and exit 0. Compiling is not enough. A missing QML import counts as a failure.
5. `--smoke` uses a temp XDG dir and does not connect. Phases that add pages also smoke-load each new page with
   `--smoke-page=<name>` against a fixture store (`tests/fixtures/app.db` seeded by a Rust test helper).
6. `nix build .#default` succeeds; `./result/bin/whatsapp-plasma --smoke` passes with the same `SMOKE:`/stderr contract
   as step 4; and `cpack -G TGZ` (from the CMake/CPack build dir) succeeds. Flatpak (`packaging/flatpak/`) is experimental:
   unbuilt and out of all gates.
Alpha ships after P1; every later phase ships an installable build (Nix package + TGZ smoke).

Lots inside a phase run in parallel worktrees. File ownership is exclusive per lot. Shared files (`build.rs`, `Cargo.toml`, `bridge/mod.rs`,
`Main.qml`) are touched only by the phase's "integration" lot, which merges last.

### P0 — dev shell, skeleton, login, packaging
- L0a shell: `flake.nix`, `flake.lock`, `rust-toolchain.toml`, `.envrc`. Gate: `nix develop -c qmake6 -query QT_VERSION` = 6.12.0.
- L0b skeleton: `Cargo.toml`, `build.rs`, `main.rs` (KCrash/KAboutData/KI18n via `src/cpp/kde_shim`), `qml/Main.qml`, `tests/smoke.sh`, `--smoke`.
- L0v cxx-qt verification (first, before L0c/L0d code against it): spike each **Unverified** item of §14.2 against the
  cxx-qt 0.8 book/examples (threading/`queue`, list-model subclass, C++ build hooks, cxx-kde-frameworks coverage) and record
  confirmed syntax or the fallback in §14.2.
- L0c backend core: `backend/{mod,actor,session,keystore}.rs`. Covers the Bot builder, the per-account store paths
  (`accounts/<account-id>/`, top-level registry), key generation + Secret Service / KWallet access (Secret portal under
  Flatpak), SQLCipher open of `app.db`, pairing events, connect/logout (that account only), and `Command`/`DomainEvent`
  types with unit tests on a mock sink.
- L0d bridge+UI pairing: `bridge/{app_controller,qr_image}.rs`, `qml/onboarding/*` (warning page, QR with refresh, pair code).
- L0e packaging (user's decision): `.desktop` file, icon placeholder (own art, no WhatsApp logo), XDG autostart entry
  (or the Background portal under Flatpak), `nix/package.nix` + `packages.default`, and CPack TGZ/DEB/RPM. Gate: step 6 of
  the common gate (`nix build` + offscreen smoke of `./result/bin/whatsapp-plasma`, `cpack -G TGZ`) passes on the P0 skeleton.
  Flatpak is experimental only (`packaging/flatpak/`, unbuilt).
- Integration: wires L0b to L0e. Gate also includes a manual pair against a real phone (orchestrator checks once).

### P1 — chats, text, receipts, history, notifications (alpha ships after this phase)
- L1a store: `store/*` schema v1 (chats, messages, contacts, receipts, account, jid_alias), migrations, idempotent upsert tests.
  Opens the per-account `app.db` via SQLCipher with the P0 keystore key; `whatsapp.db` encrypted if `SqliteStore` takes a key
  (§12), otherwise flagged (§9).
- L1b translate+history+durability: `backend/{translate,history}.rs`. Registers `with_inbound_durability_hook` (persist the
  batch to `app.db` in `on_messages`, `Err` while not durable), `with_group_notification_durability_hook` and the history-sync
  hooks (§5.2); `on_event` handlers stay read-only/notify and idempotent (duplicates expected); monitor
  `EventDeliveryStats.dropped_full`. Messages/HistorySync/Receipt/ContactUpdate → store. Batching and progress events. Tests
  with fixture protos, including duplicate redelivery leaving row counts unchanged.
- L1c models: `bridge/{chat_list_model,message_model,contact_model}.rs`, delta coalescing, paging.
- L1d UI: `qml/nav/*`, `qml/chats/*`, `qml/chat/{ChatPage,EmptyChatPage,MessageDelegate,Composer}.qml` (text only), adaptive
  desktop layout, and the Settings > General page with the launcher name setting (§7). Locked chats require user auth to view (mechanism per §12; lock/unlock actions stay P3).
- L1e notify/tray: `qml/system/Notifier.qml`, `data/io.github.whatsapp_plasma.WhatsAppPlasma.notifyrc` (+ CMake install rule), `src/cpp/tray.*`, `bridge/notifier.rs`,
  close-to-tray, inline reply, unread badge. (`.desktop`, icon, autostart, Nix package and CPack already shipped in P0.)
- L1f send/receipts/presence: `backend/send.rs`, mark-read on view, typing in/out, presence subscribe for the open chat.
  Encrypted media cache (per-file AEAD) lands here with the text path.
- Gate: common gate (including step 6) plus a smoke-page for chat list/chat on the fixture, plus a store test proving
  that replaying the same history twice leaves the row counts unchanged, plus a kill -9 test: receive a message, `kill -9`
  between receive and persist, restart, and the message is present (receipt was withheld by the hook).

### P2 — media
- L2a upload/download: `backend/media.rs`, `store/media.rs`, on the P1 encrypted per-account cache. Handles progress deltas, reupload on expiry, and thumbnails (image crate).
- L2b voice notes: record (PipeWire/QtMultimedia) to opus/ogg with a waveform, plus playback with `mark_as_played`.
- L2c stickers: webp/animated webp rendering, sticker packs, favourites events.
- L2d UI: File/Image/Video/Audio delegates, AttachPopup (File, Photos & videos), drag & drop and paste, media viewer, link previews
  (respecting `DisableLinkPreviewsUpdate`).

### P3 — chat actions and rich messages
- L3a app-state actions: archive/pin/mute/lock/star/mark-read/delete/clear (both directions), the Locked folder (viewing already
  requires user auth since P1, §6; the auth mechanism choice stays per §12), filters.
- L3b message ops: edit (with history), revoke, delete-for-me, react (aggregated), reply/quote, forward, mentions picker.
- L3c structured content: polls (create/vote/aggregate), events (create/respond), location (static map tile or OSM link), contact
  cards (vCard), view-once (single open, then purge), disappearing timers (expiry sweep in the actor).
- L3d UI: context menus, QuickActions hover bar, reply/edit composer modes, the AttachPopup Poll/Event/Contact entries, and the
  Starred page.
- L3e pinned/kept messages and comments: `pin_message`/`unpin_message`/`keep_message` (pinned banner in the chat header) and
  `client.comments()` threads on messages.

### P4 — groups and communities
- L4a `backend/groups.rs` and store groups/participants, `GroupUpdate` handling, and system messages in the timeline.
- L4b group UI: create, info drawer, participants with roles, invite link/QR, join by link, settings (announce/locked/approval/add mode/
  ephemeral), membership requests.
- L4c communities: `backend/community.rs`, the Communities page (community → announcement + subgroups), create/link/unlink/join.

### P5 — updates, contacts, profile, privacy, labels
- L5a status: `backend/status.rs`, the Updates page (status ring list), a story viewer with timed progress, and posting text/image/video
  with privacy.
- L5b newsletters: follow/unfollow, read-only channel timeline, reactions/polls, plus admin create/update for owned channels.
- L5c contacts/profile: new-chat contact search (`is_on_whatsapp`, username), own profile edit (name/about/photo), avatars cache,
  security code, and identity-change notices.
- L5d privacy/blocking: a blocklist page. Privacy settings (last seen, read receipts, etc.) need raw IQs via `send_node` because the
  crate has no module for them. They are spec'd and tested in isolation, and the builder may ship read-only first.
- L5e labels and quick replies: label editor, label chips in the chat list, and quick replies in the composer.

### P5b — scheduled messages, business, bots, passkey, misc
- L5f scheduled messages: `client.scheduled()` prepare→publish/unschedule, `Scheduled*` events, a "schedule send" composer action, and
  a per-chat scheduled list.
- L5g business: `client.business()` business profile view (hours, address, cover photo), catalog/collections browser, order messages
  rendered in the timeline, and own business profile edit when the account is a business account. Also `BusinessStatusUpdate`.
- L5h bots and safety: `client.bots().list()` (Meta AI chats), `spam_report` (report & block), and passkey pairing (feature `passkey`,
  `PairPasskey*` events) as an extra onboarding path.
- L5i settings sync: `app_state_settings`, favourite/recent stickers, `UnarchiveChatsSettingUpdate`, and `UserStatusMuteUpdate`.

### P6 — audio calls
- L6a audio I/O: PipeWire (`pipewire-rs`) capture and playout implementing `AudioSource`/`AudioSink` (16 kHz mono, 20 ms PCM frames),
  device selection.
- L6b call control: `backend/calls/*` covering incoming ring (notification with accept/decline), outgoing, mute, hangup, `MissedCall`,
  `CallEndedElsewhere`, and the call log (store `calls`, `CallLog*` events).
- L6c UI: CallWindow (audio), the Calls page, and the header call button.
- L6d group audio calls: `group_call`/`group_call_by_id`, `preaccept`/`accept_group_invite`, `invite_participant`/`ring_participant`,
  raise hand, `announce_muted`, and waiting room (`admit`/`deny_waiting_user`, `set_approval_required`). Uses a mixer over the
  per-participant sinks.
- L6e call links: `create_call_link`/`preview_call_link`/`join_call_link`, share link from the Calls page, and opening `call.whatsapp.com`
  links (URL handler in the `.desktop` file in P8).
- Gate: a loopback test with fake source/sink (1:1 and 3-party) plus the smoke test.

### P7 — video calls and screen share
- L7a video in: camera via PipeWire/xdg camera portal, then an H.264 Annex-B encoder (openh264 first, VA-API optional) feeding `VideoSource`.
- L7b video out: an H.264 decoder (openh264/ffmpeg) to a QVideoFrame/QSGTexture item in QML.
- L7c screen share: xdg-desktop-portal ScreenCast → PipeWire stream → encoder → `start_screen_share`.
- L7d UI: video tiles, self preview, upgrade audio→video (`accept_video`), and keyframe requests.
- L7e group video: multi-stream decode, a speaker/grid layout, and screen share in group calls and call-link calls.

### P8 — install polish (Nix package, `.desktop`, icon, autostart, CPack already shipped in P0; each earlier phase ships an installable build)
- L8a Flatpak (experimental, unbuilt): files under `packaging/flatpak/` only; no gate.
- L8b desktop integration remainder: metainfo, `x-scheme-handler` for `whatsapp:`/call links (P6), remaining install rules —
  `.notifyrc` and the tray already exist from P1.
- L8c i18n polish: `Messages.sh`/extraction, po layout, and ki18n domain.
- L8d packaging polish: `nix/package.nix` upkeep, CPack DEB/RPM metadata, install-path review.
- Gate: `nix build` + offscreen smoke of `./result/bin/whatsapp-plasma` and `cpack -G TGZ`, same as every phase's step 6.

## 9. Known risks

- **cxx-qt details not covered by the KDE docs** (see §14 for the confirmed/unverified split). Threading, list models, C++ hooks and
  extra Qt modules are checked by the P0 lot L0v (§8) before any lot codes against them.
- **Dev shell newer than the supported floor.** The dev-shell Qt must be exactly the system's 6.12.0, otherwise loading system
  Kirigami crashes — but the app must not use APIs newer than the Plasma 6.6 floor (Qt 6.10, KF6 6.22, KirigamiAddons 0.10.0).
  Mitigation: CMake `find_package` floors (§3) plus a later CI/gate job on a distro shipping Plasma 6.6 (user's decision).
- **Encryption gaps (user's decision; `whatsapp.db` resolved by the L0v spike).** `whatsapp.db` is encrypted via
  `SqliteDatabaseConfig::with_connection_init` (PRAGMA key) with rusqlite 0.43 + a single libsqlite3-sys 0.40 (SQLCipher).
  Secret-portal behaviour for the key under Flatpak vs KWallet on the host must be tested in P0, not assumed.
- **At-least-once duplicates.** The durability hook redelivers; every handler, model and notification path must be idempotent or the
  user sees double messages. `EventDeliveryStats.dropped_full` must be monitored: a full Bot mailbox drops events the receipt already
  covered, which is loss by another name.
- **Privacy settings gap.** There is no facade for last seen, read receipts, profile photo or groups-add privacy. This needs raw IQ
  stanzas that are protocol-fragile, and they can break on server changes.
- **Ban risk.** Using an unofficial client can lead to temporary or permanent bans (`TemporaryBan` event). Show the warning at onboarding,
  surface the event clearly, and avoid aggressive presence/polling.
- **History sync volume.** Large imports can starve the UI or the DB. Mitigate with batching, a WAL DB, paged models and a progress UI.
- **LID/PN duplication.** Two chats can appear for the same person if aliasing is not applied at the store boundary.
- **Calls stack weight.** libopus, rtc-*, H.264 licensing (openh264 binary from Cisco vs a source build) and portal availability. Video
  is the most likely phase to slip.
- **cxx-kde-frameworks dropped (user's decision).** KCrash/KAboutData/KI18n go through our own `src/cpp/kde_shim` (~100 lines
  of C++ to maintain); revisit when moving to cxx-qt 0.10.
- **Upstream crate churn** (v0.8, edition 2024, toolchain 1.100). Pin a tag or rev, and update deliberately.

## 10. Testing strategy

- `store/` and `backend/translate` are pure Rust and unit-tested with fixture protos and in-memory SQLite (SQLCipher buildable
  in tests; duplicate redelivery leaves row counts unchanged).
- The actor is tested with a fake command sink and an event injector. The network is never used in CI.
- No-loss is tested end to end in P1: the kill -9 gate (§8) plus idempotency tests for every handler path.
- Bridge/QML: the offscreen smoke test per page against the fixture DB, failing on any `qml:` warning.
- Manual checklist per phase against a real secondary phone number (never the user's main number for experiments).

## 11. Decisions log

| Decision | Owner |
|---|---|
| Native Plasma 6 client for end users; Rust + cxx-qt + Kirigami per KDE Rust guide | user |
| whatsapp-rust as path/git dep, full feature surface incl. audio+video calls | user |
| Approach A single process, tray + autostart; B and C rejected | user |
| UI: Kaidan + NeoChat look, WA Mac IA, theme colours, adaptive 3/2/1 | user |
| Code in `source-code/`, scratch in `labs/`; Opus-low parallel subagents across two accounts | user |
| Own SQLite app store (schema §6) | orchestrator's call |
| Cover everything the crate implements; non-goals only for what it lacks | user |
| Superpowers methodology; KDE developer docs are the authoritative reference | user |
| KNotifications from QML + `.notifyrc` (documented); tray via KStatusNotifierItem C++ shim, Qt SystemTrayIcon fallback | orchestrator's call |
| Nix flake dev shell pinned to system Qt 6.12 / KF6 6.32 | orchestrator's call |
| Module layout backend/ store/ bridge/ qml/ cpp/ | orchestrator's call |
| Event flow store-first then queue; command flow invokable → mpsc → actor | orchestrator's call |
| Product name "WhatsApp-Plasma" (display name, window title, About page, tray tooltip, `.desktop` Name) | user's decision |
| App id `io.github.whatsapp_plasma.WhatsAppPlasma` (reverse-DNS; no dashes in the last component), binary `whatsapp-plasma`, data root `$XDG_DATA_HOME/whatsapp-plasma/` (app id under Flatpak) | orchestrator's call |
| Launcher name setting (`WhatsApp-Plasma` default or `WhatsApp` via a user-level `.desktop` override; `xdg-data/applications:create` only matters for the experimental Flatpak build) | user's decision |
| No WA logo, ban warning | orchestrator's call |
| License GPL-3.0-or-later | orchestrator's call |
| Single account in UI; per-account dirs + registry from day one; second-instance-ready controller; no multi-account UI phase | user's decision |
| Encryption at rest (SQLCipher app.db, AEAD media, Secret Service/KWallet key, locked chats need auth; P0/P1) | user's decision |
| Desktop-only x86_64; narrow layout for small windows only; no aarch64/touch-first/Plasma Mobile | user's decision |
| Nix package + .desktop/icon/autostart/CPack in P0; nix-build + TGZ smoke gate; Flatpak experimental under `packaging/flatpak/`; alpha after P1, installable build each phase | user's decision (supersedes the earlier Flatpak/dual-Qt gate) |
| Minimum supported platform = Plasma 6.6 LTS (Qt ≥ 6.10.0, KF6 ≥ 6.22.0, KirigamiAddons ≥ 0.10.0); dev-shell-newer risk + CI-on-a-6.6-distro mitigation | user's decision |
| cxx-kde-frameworks dropped; KCrash/KAboutData/KI18n via `src/cpp/kde_shim` (revisit at cxx-qt 0.10) | user's decision |
| All cxx-qt bridges live in `src/bridge/`; Desktop singleton invokable is `requestAutostart` | user's decision |
| `whatsapp.db` encrypted via `SqliteDatabaseConfig::with_connection_init` (PRAGMA key) | user's decision |
| No message loss via inbound/group/history-sync durability hooks; idempotent handlers; kill -9 P1 gate | orchestrator's call |

## 12. Left to the builder

- Confirming the GitHub namespace `whatsapp_plasma` in the app id before publishing (ask the user before publishing). The product name is decided (§11).
- The exact cxx-qt 0.8 syntax for the items still unverified in §14.2 (verified in P0 by L0v), and whether the KNotifications QML module covers reply
  actions and pixmaps at the Plasma 6.6 floor (KF6 6.22).
- Paging sizes, the coalescing interval, the DB index set, and FTS tokenizer choice.
- The Locked-chats auth mechanism (polkit vs app passcode): auth itself is required to view locked chats from P1 (§6); only the
  mechanism is the builder's choice. Also the map tile provider for location, and the H.264 encoder/decoder choice.
- The privacy-settings IQ shapes (from the crate source or upstream oxidezap/client).
- RESOLVED (L0v spike): the crate's `whatsapp.db` is encrypted via `SqliteDatabaseConfig::with_connection_init` (PRAGMA key)
  with rusqlite 0.43 + a single libsqlite3-sys 0.40 (SQLCipher). Wire the P0 keystore key through (§9).
- Multi-account UI is decided: not phased (user's decision). The builder only keeps `AppController`/`BackendActor` per-account
  instance state so a second instance can attach later — no second-account UI work.

## 13. Development methodology (user)

The project follows **Superpowers** (`/home/gusmunix/Developer/Workflow/SuperPowers`, skills in `skills/`). Flow per phase:

1. **brainstorming**: this document is its output. The user signs off before any plan is written.
2. **writing-plans**: one plan per phase at `docs/superpowers/plans/YYYY-MM-DD-pN-<slug>.md`. Each lot is a task with owned
   files, red/green test steps, commit points and its gate commands. Plans are written for a context-free implementer (YAGNI, DRY).
3. **using-git-worktrees**: one worktree and branch per lot (`lot/pN-<lot>`), created from the phase base. The integration lot
   rebases last.
4. **subagent-driven-development / dispatching-parallel-agents**: Opus-low implementers, one per lot, load-balanced across the two
   Claude accounts (the less-used one first). The orchestrator only dispatches, tracks and merges. One logical change per commit.
5. **test-driven-development**: tests come first for `store/` (schema, idempotent upserts, migrations), `backend/` (translate,
   actor with fake client/event injector), and `bridge/` models (row inserts and role data via a model tester). QML pages get smoke
   tests against fixtures.
6. **requesting-code-review / receiving-code-review**: each lot gets an independent reviewer subagent *from the other account*. Findings
   are verified technically before they are applied, never accepted performatively.
7. **verification-before-completion**: no lot or phase is "done" without fresh gate output: build, clippy, tests and the offscreen
   launch smoke (§8). Evidence is pasted into the lot report.
8. **finishing-a-development-branch**: merge into `main` after the gate passes on the merged tree, then remove the worktree and branch.
- **systematic-debugging** is mandatory for any failure (build, test, smoke, runtime): reproduce, find the root cause, then fix. No
  guess-patching.

`source-code/AGENTS.md` (with `CLAUDE.md` symlinked to it) already exists, with the skills vendored in `.agents/skills/`
(Superpowers plus the `kde-plasma-rust` reference skill). It tells every agent to:
- load the Superpowers skills from `.agents/skills/`,
- follow the current phase plan and its file ownership,
- treat `.agents/skills/kde-plasma-rust/references/` (§14) as the authoritative KDE reference, and this spec as the design,
- run the gate before claiming completion, and keep atomic commits.

## 14. Reference docs (authoritative)

The KDE developer docs are authoritative for everything Plasma/Kirigami/Rust (user). They are mirrored in-repo under
`.agents/skills/kde-plasma-rust/references/`; paths below are relative to it unless noted (`labs/develop-kde-org/content/` is the
upstream checkout). Where this spec and the docs disagree, the documented scheme wins unless §14.2 says otherwise.

### 14.1 Where to look, by concern

| Concern | Path(s) |
|---|---|
| Project layout, build.rs, main.rs, Cargo, Corrosion CMake install, metadata | `rust/rust-app/index.md` + `rust/rust-app/simplemdviewer_final/` (full reference tree) |
| Minimal Kirigami+Rust (current versions, edition 2024) | `kirigami/setup-rust/{index.md,build.rs,Cargo.toml,CMakeLists.txt,src/}` |
| KCrash / KAboutData / KI18n from Rust | `rust/rust-bindings/{index.md,main.rs,Cargo.toml,CMakeLists.txt,Main.qml}` |
| Mixed C++/Rust (for the tray shim if the cxx-qt-build C++ hooks fail) | `rust/rust-mixed/index.md` |
| Flatpak for Rust apps | `rust/rust-flatpak/index.md`, manifest `rust/rust-app/simplemdviewer_final/org.kde.simplemdviewer.json`; general `flatpak/{manifest,packaging,integration,publishing}.md` (portals, locale, theming, Flathub) |
| Kirigami pages, pageStack/PageRow, columns | `kirigami/{introduction-pages,components-pagerow_pagestack,components-scrollablepages_listviews}/` |
| Drawers (rail/global/context) | `kirigami/components-drawers/` |
| Lists, delegates, chips (filter chips) | `kirigami/{introduction-listviews,components-listview,components-chips,addons-delegates}/` |
| Actions, toolbars, dialogs, inline messages, cards, progress | `kirigami/{introduction-actions,components-actions,components-actiontoolbar,introduction-dialogs,components-dialogs,components-inlinemessages,components-card,components-progressbars}/` |
| Forms and settings pages, About page | `kirigami/{addons-introduction,addons-about,components-formlayouts}/` |
| Connecting backend objects and models to QML (C++ shapes, mirrored in cxx-qt) | `kirigami/{advanced-connect_backend,advanced-connect_models}/` |
| Colours and typography (theme only) | `kirigami/{style-colors,style-typography}/` |
| Notifications, `.notifyrc`, reply action, QML API pointer | `notifications/index.md` |
| Tray (KStatusNotifierItem vs Qt SystemTrayIcon) | `kirigami/addons-delegates/index.md` (pointer), api.kde.org KStatusNotifierItem |
| `.desktop` file, translations, install | `desktop-file/_index.md` |
| Icons | `icons/features/_index.md`, upstream `labs/develop-kde-org/content/hig/icons/` |
| Settings storage (if KConfig is used for prefs instead of the `settings` table) | `configuration/{introduction,kconfig_xt}.md` |
| D-Bus (only if needed later) | `dbus/` |
| Design: HIG | `hig/{kde_app_design,layout_and_nav,displaying_content,getting_input,status_changes,text_and_labels,accessibility,simple_by_default,powerful_when_needed}.md` |
| i18n in QML | `rust/rust-bindings/index.md` (ki18n), `i18n/translations-i18n.md` (i18nc conventions, extraction) |
| GUI tests beyond the smoke test (optional, AT-SPI) | `gui-tests/index.md` |
| Common pitfalls | `pitfalls/_index.md` |

### 14.2 Verification of recon items marked "[cxx-qt book]" (checked against these docs on 2026-12-06)

| Item | Status |
|---|---|
| cxx-qt 0.8.x versions, `qt_full`, `link_qt_object_files`, `new_qml_module`/`QmlModule::new(..).qml_file(s)`, `.files([...])` | **Confirmed** (rust-app, setup-rust). setup-rust uses 0.8.1 and edition 2024, so use those. |
| qrc load path `qrc:/qt/qml/<uri as path>/src/qml/Main.qml`, `QQuickStyle` org.kde.desktop fallback, `QApplication` from -extras | **Confirmed** (rust-app main.rs) |
| `#[auto_cxx_name]`, `#[qproperty]`, `#[qinvokable]` on a QObject | **Confirmed** (rust-app mdconverter.rs) |
| KCrash/KAboutData/KI18n via our own `src/cpp/kde_shim.{h,cpp}` (user's decision: cxx-kde-frameworks dropped as unversioned) | **Confirmed** (rust-bindings API shape; shim compiled by build.rs like `tray.cpp`) |
| Corrosion v0.6.1 CMake install | **Confirmed** (rust-app). Flatpak references (runtime, cargo-sources generator) are experimental only (`packaging/flatpak/`, unbuilt) |
| KNotifications usable from QML; `.notifyrc` install via `KDE_INSTALL_KNOTIFYRCDIR` | **Confirmed** (knotification). This changes §5.5. |
| KStatusNotifierItem from Rust | **Confirmed absent**: no Rust/QML binding is documented. It stays a C++ shim, with SystemTrayIcon as the documented alternative. |
| `cxx_qt::Threading`, `qt_thread()`, `CxxQtThread::queue` and its error type | **Unverified** (not in the KDE docs). Check the cxx-qt 0.8 book. |
| QAbstractListModel subclass (`#[base = ...]`, `#[inherit]` begin/end_insert_rows, `#[cxx_override]` rowCount/data/roleNames) | **Unverified**. The docs show only the C++ model (advanced-connect_models). Check the cxx-qt book and `examples/qml_features`. |
| `CxxQtBuilder` C++ file hooks (`cc_builder`/`cpp_file`), `.qt_module(..)`, linking KF6 libs from build.rs | **Unverified**. The docs' fallback is the documented rust-mixed CMake route. |
| cxx-kde-frameworks coverage beyond KCrash/KCoreAddons/KI18n | **Unverified**. The docs only point at the repo. |

Consequences:
- The project layout follows rust-app exactly: cargo builds and runs, and `CMakeLists.txt` with Corrosion does the install of the binary,
  `.desktop`, metainfo, icon and `.notifyrc`.
- The experimental Flatpak manifest under `packaging/flatpak/` is modelled on `org.kde.simplemdviewer.json`; it is unbuilt and out of all gates.
- The tray shim uses the cxx-qt-build hooks if they are verified, otherwise the rust-mixed CMake layout.
