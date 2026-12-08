// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 status backend (Task 22 stub): owns the status `Command`s and
//! the `StatusPrivacyUpdate`/`UserStatusMuteUpdate` crate-event intake.
//! Every entry point answers `Unsupported`/`None` until the status lot
//! lands; the actor surfaces that explicitly, never silently.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Handle one status command (`PostStatus*`, `RevokeStatus`,
/// `SetStatusPrivacy`, `SetStatusMute`). Stub: `Unsupported`.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}

/// `StatusPrivacyUpdate` intake. Stub: no delta yet.
pub fn on_status_privacy_update(
    _ev: &whatsapp_rust::types::events::StatusPrivacyUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}

/// `UserStatusMuteUpdate` intake. Stub: no delta yet.
pub fn on_user_status_mute_update(
    _ev: &whatsapp_rust::types::events::UserStatusMuteUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}
