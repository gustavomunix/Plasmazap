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

**P0 does not do chats or messages yet.** There is no conversation list, no
message sending or receiving, and no media or notifications for chats.
That is P1 work.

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
