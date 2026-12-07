# P0 final review (muse-spark-1.3-contributor, 2026-12-07)

Ready to merge: yes. No Critical findings. Integration gate green: 52 tests, 5 offscreen smoke pages, nix-smoke, CPack TGZ/DEB/RPM.

## Important (scheduled for P1)

- `src/backend/actor.rs` — after a resume failure of a paired account, starting a new pairing creates a second registry entry; the paired one lingers inactive. Reuse/resume the paired entry, or route through `Retry`.
- `Command::Retry` is handled by the actor but `AppController` exposes no `retry()` invokable, so the "Try again" action in `Main.qml` is never shown. Expose it or remove the branch.

## Minor (P1 backlog)

- `src/store/mod.rs` reports any `sqlite_master` read error as `WrongKey`.
- `wipe_active` continues after keystore/registry delete failures but still emits `LoggedOut`.
- Corrupt-registry backup overwrites an existing `.bak`; registry save does not fsync the directory.
- `get_or_create_key` check-then-put race (latent).
- Missing tests: `whatsapp.db` wrong key; logout-failure wipe.
- `whatsapp_db_url(paths, _key)` keeps an unused key parameter.
- Pair-code errors rendered with `{:?}`; ban fallback text untranslated.
- Stale comments: `desktop_bridge.rs` (`setAutostart`), `tray.rs` (kde_shim location), `tray.h` missing `<cstddef>`; dead `ErrorCode::AlreadyRunning`; README smoke timeout 15 vs plan 20; homepage URL case differs between `main.rs` and metainfo.

## Follow-ups for P1

1. L1b registers `with_inbound_durability_hook` (+ group and history-sync hooks), persists inside the hook, returns `Err` while not durable, keeps handlers idempotent, monitors `dropped_full`; adds the kill -9 gate and duplicate-redelivery tests.
2. The two Important items above.
3. Human checks not possible offscreen: visible tray (icon, show/hide, Quit, start minimised) and `scripts/live-smoke.sh` against a secondary phone.
4. Confirm the GitHub namespace and URL before publishing.
