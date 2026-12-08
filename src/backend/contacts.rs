// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 contacts backend (Task 22 stub): owns the contact-search and
//! security-code `Command`s and the `IdentityChange`/`ContactUpdated`
//! crate-event intake. Every entry point answers `Unsupported`/`None`
//! until the contacts lot lands; the actor surfaces that explicitly,
//! never silently.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Handle one contacts command (`SearchContacts`, `SecurityCode`).
/// Stub: `Unsupported`.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}

/// `IdentityChange` intake. Stub: no delta yet.
pub fn on_identity_change(
    _ev: &whatsapp_rust::types::events::IdentityChange,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}

/// `ContactUpdated` intake. Stub: no delta yet (the existing
/// `ContactChanged` translation in `translate` still runs).
pub fn on_contact_updated(
    _ev: &whatsapp_rust::types::events::ContactUpdated,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}
