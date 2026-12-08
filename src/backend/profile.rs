// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 own-profile backend (Task 22 stub): owns the self-profile
//! `Command`s. Every entry point answers `Unsupported` until the
//! profile lot lands; the actor surfaces that explicitly, never silently.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Handle one profile command (`SetSelfName`, `SetSelfAbout`,
/// `SetSelfPhoto`, `RemoveSelfPhoto`). Stub: `Unsupported`.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}
