// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 business backend (Task 22 stub): owns the business-profile,
//! catalog and order `Command`s and the `BusinessStatusUpdate`
//! crate-event intake. Every entry point answers `Unsupported`/`None`
//! until the business lot lands; the actor surfaces that explicitly,
//! never silently.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Handle one business command (`FetchBusinessProfile`, `FetchCatalog`,
/// `FetchOrder`). Stub: `Unsupported`.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}

/// `BusinessStatusUpdate` intake. Stub: no delta yet (the existing
/// `BusinessNameChanged` translation in `translate` still runs).
pub fn on_business_status_update(
    _ev: &whatsapp_rust::types::events::BusinessStatusUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}
