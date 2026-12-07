# P1 backlog (from independent reviews, 2026-12-07 — none merge-blocking)

Source: workflow reviews L1a/L1b/L1c/L1f/L1d/L1d2/L1e + final xhigh review on the integration branch. Verdict: no BLOCKERs. Human checks at the end.

## Runtime wiring left for later lots (biggest P1 follow-ups)
- Notifier.qml never instantiated; replySent/markReadRequested have no Hub/send consumers — `src/qml/Main.qml`. Nothing fires at runtime. Needs Main.qml wiring + consumers.
- Tray unread badge never updates — `src/desktop/tray.rs:14-21`, `src/cpp/tray.cpp:121`. Only `install_tray` exposed; needs `set_unread` wrapper fed from unreadTotal.
- Rail emits updates/communities/calls/media but Main.qml routes none to the new pages — `src/qml/nav/NavRail.qml:36`, `src/qml/Main.qml:217`. Intentional per Main.qml comment; wiring is a later lot.

## UI polish / text
- ChatDelegate pin/mute uses emoji glyphs — `src/qml/chats/ChatDelegate.qml:76`. Polish: use icon.name.
- Composer reply preview shows empty sender name — `src/qml/chat/ChatPage.qml:126` (`replyToBody` set, `replyToSender` never).
- Rail lacks Starred entry vs plan Task 11 More menu — `src/qml/nav/NavRail.qml:93`.
- Locked-row cover is 0.72-opacity rect, metadata (lastTs/unread) visible — `src/qml/chats/ChatDelegate.qml:116`. Blur + hide markers when locked.
- Bare PlaceholderMessage settings pages import unused FormCard — `src/qml/settings/{Notifications,Privacy,Storage}Page.qml`.
- ContactInfoDrawer placeholder claims phase P4; 1:1 contacts belong to P5-L5c — `src/qml/info/ContactInfoDrawer.qml:26`.

## Correctness nits (small, targeted)
- Corrupt registry rename overwrites prior .bak; save_registry has no dir fsync — `src/backend/accounts.rs:84`.
- Keystore get_or_create_key check-then-put races on concurrent first-create — `src/backend/keystore.rs:66`.
- wipe_active emits LoggedOut after registry/keystore failures — `src/backend/actor.rs:308`.
- User-facing errors use Debug formatting — `src/backend/translate.rs:206,218`.
- ErrorCode::AlreadyRunning dead variant — `src/backend/messages.rs:52`.
- Media cache leaves .id.tmp behind on failure; no fsync before rename — `src/store/media.rs:92-94` (self-healing on retry).
- Launcher-override output cleanliness unpinned by test — `src/desktop/autostart.rs:298` (only autostart entry validated).

## Docs / hygiene
- HOMEPAGE/namespace case mismatch unconfirmed (P0 follow-up 4) — `src/main.rs:17`, `data/*.metainfo.xml:10`, `nix/package.nix:119`.
- README smoke timeout 15 vs plan 20 — `README.md:65`.

## Human checks (not automatable here)
- Live text-chat against a real secondary phone (`scripts/live-smoke.sh` extension).
- Tray icon/badge/show-hide/quit + notification visuals in a real Plasma session.
- Desktop-file-validate on the generated launcher override (tool absent in CI env).
- KF6 6.22-floor QML API check for NotificationReplyAction/fallbackBehavior.
