#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Dev install of the app icon + desktop file so the running binary (and the
# task switcher/launcher) resolves QIcon::fromTheme(io.github.whatsapp_plasma.WhatsAppPlasma)
# without a full CMake install. Idempotent; user-local only (~/.local/share).
set -uo pipefail
cd "$(dirname "$0")/.."

APP_ID="io.github.whatsapp_plasma.WhatsAppPlasma"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
APP_DIR="$HOME/.local/share/applications"

mkdir -p "$ICON_DIR" "$APP_DIR"
cp "data/$APP_ID.svg" "$ICON_DIR/$APP_ID.svg"
cp "data/$APP_ID.desktop" "$APP_DIR/$APP_ID.desktop"
# F2a item 2: the installed entry must launch THIS repo's debug binary
# (not a stale flatpak `Exec=`), and must never shadow it with X-Flatpak.
BIN="$PWD/target/debug/whatsapp-plasma"
sed -i "s|^Exec=.*|Exec=$BIN|" "$APP_DIR/$APP_ID.desktop"
sed -i "/^X-Flatpak=/d" "$APP_DIR/$APP_ID.desktop"

command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
command -v kbuildsycoca6 >/dev/null 2>&1 && kbuildsycoca6 >/dev/null 2>&1 || true

echo "installed $APP_ID icon + desktop file (log out/in or restart plasmashell if the icon does not appear yet)"
