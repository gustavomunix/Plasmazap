# Perf chat switch — implementation plan

Spec: `docs/superpowers/specs/2026-12-09-perf-chat-switch-design.md` (requirements PERF-1..4, Decisions table is binding).

Lots (partitioned by file): l1-cargo = Task 1; l2-chat = Task 2 then Task 3 (both touch `ChatPage.qml`); l3-bubble = Task 4.

## Global Constraints

- Work inside `nix develop` (toolchain, Qt, KF6). Gate before reporting: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, and `QT_QPA_PLATFORM=offscreen timeout 15 ./target/debug/whatsapp-plasma --smoke` with zero QML warnings on stderr.
- No hardcoded colours/styling in QML: `Kirigami.Theme` / `Kirigami.Units` only. User-visible strings through `i18n()`/`i18nc()`.
- Conventional commits (`perf(...)`, `test(...)`, `build(...)`), one logical change per commit.
- Do only your task. Never `git stash`. Never edit `../labs/`.
- Before Rust/cxx-qt/QML/Kirigami work read `.agents/skills/kde-plasma-rust/SKILL.md` and the reference it points to.

### Task 1: Optimized dependency and release profiles (PERF-1)

**Files:** `Cargo.toml` (only; plus `README.md` one short "Run fast" note).

**Change:** add
```toml
[profile.dev.package."*"]
opt-level = 3

[profile.release]
lto = "thin"
debug = "line-tables-only"
```
Do not change the own crate's dev opt-level. Do not touch dependencies or `Cargo.lock`.

**Proof (put outputs in the report):**
1. `cargo build --locked -vv 2>&1 | grep -m3 -E 'sqlite3\.c|sqlcipher'` (or the `cc` invocation for `libsqlite3-sys`) shows `-O3` (before: `-O0`). If a clean rebuild of that crate is needed, `cargo clean -p libsqlite3-sys` first.
2. `cargo build --release --locked` succeeds; report wall time and binary size.
3. Micro-benchmark: add an `#[ignore]` test `perf_open_window_bench` in `src/bridge/message_model.rs` tests is NOT allowed (other lot owns that file). Instead run `cargo test --locked` timing before/after (`time cargo test --locked -- --test-threads=1 2>&1 | tail -3`) and report both numbers.
4. Full gate green.

**Commit:** `build(cargo): optimize dependencies in dev and tune release profile`.

### Task 2: Reuse the open ChatPage on chat switch (PERF-2)

**Files:** `src/qml/ReadyPage.qml`, `src/qml/chat/ChatPage.qml`, `src/qml/chat/Composer.qml` (only if a reset function is needed), one new/updated test under `tests/`.

**Change:**
- `ReadyPage.openChat(jid, name, avatarUrl, isGroup, unread)`: if the content row already holds a `ChatPage` (`isChatPage === true`) at depth index 1, pop anything above it (e.g. contact info) and update that page in place, setting `unreadCount`, `chatName`, `chatAvatarUrl`, `chatIsGroup` **before** `chatJid` (`onChatJidChanged` → `openNewest` reads `unreadCount`). Re-selecting the same jid is a no-op. Otherwise (no chat page yet, or a non-chat section page) keep today's pop + `pushContent(chatPageComp, …)` path.
- `ChatPage`: on `chatJid` change reset every per-chat transient state. Audit `ChatPage.qml`, `Composer.qml` and the components they own, and list in the report each per-chat property and how it is reset. At least: composer text, reply-to (`replyToSender`/`replyToBody`), editing (`editingBody`/`editingMsgId`), quick-reply state (`_qrDismissed`, `_lastSlashToken`), `_forwardMsgId`, open `forwardDialog`/`mediaViewer`/`headerMenu` closed, `peerOnline`/`presenceText`, `_newBelow`/`_readBaseline`, any search/selection state, and the scheduled-model/chat-list filters bound to the chat.
- Keep `Component.onCompleted` behaviour for the first open.

**Test (RED first):** extend the existing offscreen QML test harness (see `tests/*_qml.rs` and `tests/tst_*.qml` for the pattern, fixture `tests/fixtures/`) with `chat_switch_reuses_page`: open chat A through `ReadyPage.openChat`, type composer text and set a reply, open chat B; assert the `contentRow.currentItem` is the **same object**, `contentRow.depth` unchanged, `chatJid === B`, composer text and reply empty, `timeline` model chat is B. Second case: contact-info page pushed on top of A, then open B → depth back to 2, same ChatPage object.

**Commit(s):** `test(qml): chat switch reuses ChatPage`, `perf(qml): reuse ChatPage on chat switch`.

### Task 3: Load the chat window off the GUI thread (PERF-3)

**Files:** `src/bridge/message_model.rs`, `src/qml/chat/ChatPage.qml`, tests that relied on a synchronous `openChat` (update them to wait for the load), `src/store/*` only if a `Send` helper is strictly needed (explain).

**Reference implementation:** threading pattern in `src/bridge/newsletter_model.rs` (`impl cxx_qt::Threading`, `qt_thread()`, `std::thread::spawn`, `thread.queue(|mut o| …)`), DB open `store::open_app_db(path, key_hex)` in `src/store/mod.rs`.

**Interfaces (exact):**
- Pure, worker-runnable: `pub fn load_window(conn: &Connection, jid: &str, authed: &HashSet<String>) -> LoadedWindow` with `pub struct LoadedWindow { pub canon: String, pub rows: Vec<MessageView>, pub has_more: bool, pub locked: bool, pub mark_read: Option<Command> }` (`Send`). It does what `MessageState::open` does today (canonicalise, lock check, `page_messages(…, PAGE_SIZE)`, `enrich_window`) plus `open_mark_read_command`.
- `MessageState::begin_open(&mut self, jid: &str) -> u64` (clears rows, bumps and returns `generation`, sets `loading = true`), `MessageState::finish_open(&mut self, generation: u64, w: LoadedWindow) -> bool` (false and no change when `generation` is stale; otherwise installs rows, `recompute_breaks`, `loading = false`). Keep `MessageState::open(conn, jid)` as the synchronous wrapper `begin_open` + `load_window` + `finish_open` so existing unit tests keep working.
- `MessageModel`: `impl cxx_qt::Threading`; new Q_PROPERTY `loading: bool`; new signal `chatLoaded()`. A lazily-started reader thread owns its own `Connection` (reopen when path/key differ), receives `LoadRequest { generation, jid, authed, path, key_hex }` via `std::sync::mpsc`, and queues `apply_loaded(generation, window)` back to the GUI thread. `apply_loaded`: drop if stale; else `begin_reset_model` → `finish_open` → `end_reset_model` → `sync_props` → send `mark_read` + presence commands (moved from `open_chat`) → emit `chatLoaded` → `flush_backlog()`.
- `open_chat`: `flush_backlog`; `begin_reset_model` → `begin_open` → `end_reset_model`; `sync_props`; send request. No DB read on the GUI thread on this path.
- `flush_backlog` while `loading`: do not drain timeline events (keep them for after the load); logout/needs-onboarding events still handled immediately (and bump generation so an in-flight result is dropped).
- If the database is not configured or the worker cannot open it: fall back to today's synchronous load (and log once).
- `ChatPage.openNewest`: the positioning that today runs in `Qt.callLater` right after `openChat` moves to a `Connections { target: timelineModel; function onChatLoaded() {…} }` handler; it must use the `unread` captured at open time.

**Tests (RED first, in `message_model.rs` tests):** `load_window_matches_sync_open` (same rows/has_more as `open`), `finish_open_drops_stale_generation`, `locked_chat_window_is_empty_until_authed`, `backlog_held_while_loading` (an incoming message for the chat during loading is applied after `finish_open`, not lost and not duplicated), plus one test that runs `load_window` on a spawned thread with its own `open_app_db` connection against a seeded temp DB. Update any QML/offscreen test that asserted rows right after `openChat` to wait for `chatLoaded`/`loading == false`.

**Commit(s):** `refactor(timeline): split chat open into load_window/finish_open`, `perf(timeline): load chat window on a reader thread`, `perf(qml): position timeline on chatLoaded`.

### Task 4: Cheap bubble tail without layers (PERF-4)

**Files:** `src/qml/elements/MessageBackground.qml`, new `tests/tst_MessageBackground.qml` (+ registration wherever `tst_*.qml` are wired, e.g. `CMakeLists.txt`/a `tests/*_qml.rs` runner — follow the existing pattern), nothing else.

**Change:** remove `tailBase`, `tailMask`, `MultiEffect`, `layer.*` and the `QtQuick.Effects` import. Draw the tail with `import QtQuick.Shapes`: one `Shape` (`preferredRendererType: Shape.CurveRenderer`, `visible: root.showTail`) with a `ShapePath` (`strokeWidth: -1`, `fillColor: root.color`) occupying the `tailSize`-wide strip on the sender side (right for `isOwn`, left otherwise), flush with the top, height ≈ `tailSize * 2`, outer edge straight, inner edge a concave curve (`PathQuad`/`PathArc`) so it reads like today's tail joining `mainBG`. Keep `mainBG` exactly as today (margins, radius, colour). Public API unchanged: `isOwn`, `showTail`, `tailSize`, `cornerRadius`, `color`. Drop root `clip: true` if nothing overflows.

**Test (RED first):** `tst_MessageBackground.qml`: for `isOwn` true/false and `showTail` true/false assert: no child has `layer.enabled`, no `MultiEffect` in the tree, tail `Shape` visible iff `showTail`, tail x on the correct side, `mainBG` margins unchanged.
**Visual proof:** render both variants offscreen (`grabToImage`) to PNGs under `$TMPDIR`, attach paths in the report, plus the same render from the base commit for comparison.

**Commit(s):** `test(qml): MessageBackground has no layers`, `perf(qml): draw bubble tail with a Shape instead of MultiEffect`.
