// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 privacy/blocking backend (Task 22 stub): owns the blocklist
//! and privacy-settings `Command`s. Every entry point answers
//! `Unsupported` until the privacy lot lands; the actor surfaces that
//! explicitly, never silently.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Handle one privacy command (`BlockUser`, `UnblockUser`,
/// `RefreshBlocklist`, `SetPrivacy`, `RefreshPrivacy`).
/// Stub: `Unsupported`.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}
