# Perf: chat switching and general UI sluggishness — design

User report (verbatim, pt-BR): "por que mexer no app é lento? trocar de conversa e etc? e eu to num i9 4070".
Orchestrator diagnosis (2026-12-09) found four causes; each becomes one requirement.

## Requirements

| ID | Requirement |
|---|---|
| PERF-1 | Dependencies (incl. the bundled SQLCipher C code and all crypto) are compiled optimized in the dev profile, and the release profile is tuned for the shipped binary. |
| PERF-2 | Switching chats reuses the single open `ChatPage` instead of destroying and recreating it (`src/qml/ReadyPage.qml` `openChat`). Per-chat transient state is reset on switch. |
| PERF-3 | `MessageModel.openChat` no longer runs the SQLCipher window load + enrichment on the GUI thread: a worker thread with its own connection loads the window, the GUI thread only applies it. Stale results (user switched again) are dropped. |
| PERF-4 | `MessageBackground.qml` draws the bubble tail with a plain `QtQuick.Shapes` path: no `layer.enabled`, no `MultiEffect`, no offscreen texture per message. Same public API and same look. |

## Decisions

| Question | Decision | Why |
|---|---|---|
| Optimize own crate in dev too? | No: `[profile.dev.package."*"] opt-level = 3` only (deps). Own crate stays opt-level 0. | Hot cost is SQLCipher/crypto/protobuf (deps); own crate stays fast to rebuild. |
| Release profile | `lto = "thin"`, `codegen-units = 16` (default), `debug = "line-tables-only"`, `panic` unchanged. | Good runtime, readable backtraces, moderate build time. |
| Composer draft on switch | Cleared (as today: the page was destroyed). Per-chat drafts are out of scope. | Behaviour parity. |
| Worker connection | One long-lived reader thread per `MessageModel`, owning its own `Connection` from `store::open_app_db` (never the GUI `thread_local` shared handle). Reopen when path/key changes; thread ends when the request channel closes. | rusqlite `Connection` is `!Sync`; WAL allows a concurrent reader; raw-key SQLCipher open has no KDF. |
| Events arriving while a load is in flight | Stay in the backlog; `flush_backlog` applies them right after the window lands. | Avoids applying deltas to an empty/half model. |
| Other sync DB paths (`loadOlder`, starred, refresh) | Out of scope (backlog). | Keep the change reviewable. |
| Tail renderer | `Shape` with `preferredRendererType: Shape.CurveRenderer`, visible only when `showTail`. | Antialiased curve without a layer. |

## Out of scope

Async `loadOlder`/starred/refresh; `ImageContent`/`VideoContent` rounded-corner `MultiEffect`; per-chat drafts; packaging changes.

## Acceptance (in `nix develop`)

`cargo build --locked`, `cargo build --release --locked`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`,
`QT_QPA_PLATFORM=offscreen timeout 15 ./target/debug/whatsapp-plasma --smoke` (no QML warnings, `SMOKE: window shown`, exit 0).
