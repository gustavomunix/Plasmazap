// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 settings-sync backend (Task 22 stub): owns the
//! link-previews `Command` and the `FavoritesUpdate` /
//! `UnarchiveChatsSettingUpdate` crate-event intake. Every entry point
//! answers `Unsupported`/`None` until the settings-sync lot lands; the
//! actor surfaces that explicitly, never silently.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Handle one settings-sync command (`SetLinkPreviewsDisabled`).
/// Stub: `Unsupported`.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}

/// `FavoritesUpdate` intake. Stub: no delta yet.
pub fn on_favorites_update(
    _ev: &whatsapp_rust::types::events::FavoritesUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}

/// `UnarchiveChatsSettingUpdate` intake. Stub: no delta yet.
pub fn on_unarchive_chats_setting_update(
    _ev: &whatsapp_rust::types::events::UnarchiveChatsSettingUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}
