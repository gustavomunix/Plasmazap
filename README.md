# WhatsApp-Plasma

A native WhatsApp client for KDE Plasma, written in Rust (cxx-qt) with a
Kirigami/QML UI.

> **Unofficial client.** This project is not affiliated with, sponsored, or
> endorsed by WhatsApp or Meta. Using an unofficial client **can get your
> account banned** — WhatsApp detects and penalises third-party clients,
> including temporary and permanent bans. **Always test with a secondary
> phone number**, never the number you depend on.

## Status (P0)

P0 covers the app shell and account lifecycle: onboarding pairing over QR
code or phone number, session restore on relaunch, close-to-tray with tray
quit, single-instance guard, autostart request, and logout.

## Status (alpha — P1 chats)

Alpha adds text chats end to end on top of the P0 shell: conversation list
with All/Unread/Favorites/Groups/Archived filters, chat pages with windowed
history, date pills, ticks and reactions display, send with optimistic
pending rows (`pending → sent → server_ack → delivered → read`, failed with
retry), mark-read, typing/presence for the open chat, encrypted history
sync with durability hooks (a receipt is only covered once the batch is
durable, so a crash replays instead of losing), full-text search, and
per-message notifications with inline reply and mark-read.

**Alpha does not do yet:** media/voice/poll messages (text only; timeline
delegates for the rest land in P2), calls (P6 — the notification actions
are UI only), status/updates/communities/media pages (placeholders), group
info management, or message edits beyond display. The store schema is v1
(`accounts/<id>/app.db`, `user_version = 2`).

## Requirements

Minimum supported platform is the **KDE Plasma 6.6 LTS** stack. Code and
packaging must not assume anything newer:

- Qt >= 6.10.0
- KF6 >= 6.22.0
- KirigamiAddons >= 0.10.0

Development happens in the Nix dev shell, which provides the pinned
toolchain plus everything above:

```sh
nix develop
```

### Run fast

Debug builds compile dependencies (including the bundled SQLCipher C code)
at `opt-level = 3` (`[profile.dev.package."*"]` in `Cargo.toml`); the app
crate itself stays unoptimized for fast iteration. For a fast binary use
`cargo build --release` (thin LTO, line-tables-only debug info).

## Acceptance gate

Run these on every change, in the dev shell:

```sh
cargo build --locked
cargo clippy --all-targets -- -D warnings
cargo test
```

Offscreen smoke test — loads `Main.qml` with no QML warnings or errors on
stderr, logs `SMOKE: window shown <w>x<h>`, and exits 0:

```sh
QT_QPA_PLATFORM=offscreen timeout 15 ./target/debug/whatsapp-plasma --smoke
```

Pages added in a phase are also smoke-loaded one by one:

```sh
./tests/smoke.sh <page>...
```

P1 adds the fixture gate — seed replay proof plus every P1 page, then the
kill-9 no-loss gate:

```sh
./tests/smoke-p1.sh
./scripts/kill9-gate.sh
```

Packaging check — builds the Nix package and runs the same offscreen smoke
test against `./result/bin/whatsapp-plasma`:

```sh
nix build .#default
./scripts/nix-smoke.sh <page>...
```

## Manual live check

`scripts/live-smoke.sh` is the manual P0 check against a real secondary
phone. It refuses to run without a TTY, builds the app, and sandboxes all
state under `~/.local/share/wap-live-smoke` and `~/.config/wap-live-smoke`
(the real profile is never touched). It walks through QR linking, relaunch
without QR, close-to-tray, the single-instance guard, logout, and
phone-number linking, verifying the on-disk state after each step, and
prints a PASS/FAIL summary:

```sh
./scripts/live-smoke.sh
```

### Live text-chat extension (alpha, manual)

`scripts/live-smoke.sh` stops at pairing; extend the same walkthrough by
hand with the secondary phone paired:

1. Send a text from the phone → it appears in the conversation list (unread
   badge) and the chat page.
2. Reply from the app → the phone shows the message; the row advances to
   `read` once the phone reads it.
3. Mark-read from the app → the unread badge clears.
4. `kill -9` the app mid-receive, restart → the message is present (the
   receipt was withheld until the batch was durable, so the batch
   redelivered instead of being lost).

## Packaging

- **Nix:** `nix build .#default` produces the wrapped
  `whatsapp-plasma` binary.
- **Distros:** CPack builds `TGZ`, `DEB`, and `RPM` packages from
  `CMakeLists.txt` (Debian/Ubuntu and Fedora dependency lists included).
- **Flatpak** is experimental and lives under `packaging/flatpak/`. It is
  not part of the release packaging.

## Data layout

Single data root (every module resolves it through
`backend::accounts::data_root`):

- On the host: `$XDG_DATA_HOME/whatsapp-plasma`
- Under Flatpak only: `$XDG_DATA_HOME/<app-id>`
  (`io.github.whatsapp_plasma.WhatsAppPlasma`)

Inside the root:

- `accounts.json` — registry: `{version, active, accounts: [{id, pn,
  paired, created_unix}]}`. A corrupt file is moved aside to
  `accounts.json.bak` and treated as empty.
- `accounts/<id>/whatsapp.db` — protocol state, SQLCipher-encrypted (key
  applied via `SqliteDatabaseConfig::with_connection_init`, never in the
  connection URL).
- `accounts/<id>/app.db` — app settings store, SQLCipher-encrypted.
- `accounts/<id>/media/` — per-account media.
- `instance.lock` — single-instance lock (`flock`). A second launch prints
  `WhatsApp-Plasma is already running` and exits 0.

All directories are created mode `0700`. Neither database file starts with
the plaintext SQLite magic (`SQLite format 3`); `scripts/live-smoke.sh`
checks both headers.

## P0 deviations from the original plan

Where the implementation deliberately differs from earlier drafts:

- The QR code is drawn by a QML `Canvas` (`PairQrPage.qml`, theme colours)
  from the matrix computed in `src/bridge/qr_image.rs`, not by a QImage
  provider.
- `Command` and `DomainEvent` live in `src/backend/messages.rs`.
- The `accounts.json` registry, per-account paths, and the instance lock
  live in `src/backend/accounts.rs`.
- The system tray was moved from P1 to P0 (`src/desktop/tray.rs`,
  `src/cpp/tray.{h,cpp}`).
- KDE integration (about data, i18n context, crash handler) goes through
  our own small C++ shim (`src/cpp/kde_shim.{h,cpp}`,
  `src/bridge/kde_shim.rs`, compiled by `build.rs`), not cxx-kde-frameworks.
- All cxx-qt bridges live in `src/bridge/`.
- The autostart invokable is `requestAutostart` (`src/bridge/desktop.rs`).
- `whatsapp.db` is encrypted via
  `SqliteDatabaseConfig::with_connection_init` (`src/backend/session.rs`),
  so both databases are verified non-plaintext.
- One data root for the whole app: `$XDG_DATA_HOME/whatsapp-plasma` on the
  host, the app-id directory only under Flatpak.
- Release packaging is Nix plus CPack `TGZ`/`DEB`/`RPM`; Flatpak stays
  experimental under `packaging/flatpak/`.

## License

GPL-3.0-or-later. See `Cargo.toml`.
