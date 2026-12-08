// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 labels/quick-replies backend (Task 22 stub): owns the label
//! and quick-reply `Command`s and the `LabelEditUpdate`,
//! `LabelAssociationUpdate`, `MessageLabelAssociationUpdate` and
//! `QuickReplyUpdate` crate-event intake. Every entry point answers
//! `Unsupported`/`None` until the labels lot lands; the actor surfaces
//! that explicitly, never silently.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Handle one labels command (`CreateLabel`, `DeleteLabel`,
/// `ApplyChatLabels`, `SetQuickReply`, `DeleteQuickReply`).
/// Stub: `Unsupported`.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}

/// `LabelEditUpdate` intake. Stub: no delta yet.
pub fn on_label_edit_update(
    _ev: &whatsapp_rust::types::events::LabelEditUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}

/// `LabelAssociationUpdate` intake. Stub: no delta yet.
pub fn on_label_association_update(
    _ev: &whatsapp_rust::types::events::LabelAssociationUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}

/// `MessageLabelAssociationUpdate` intake. Stub: no delta yet.
pub fn on_message_label_association_update(
    _ev: &whatsapp_rust::types::events::MessageLabelAssociationUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}

/// `QuickReplyUpdate` intake. Stub: no delta yet.
pub fn on_quick_reply_update(
    _ev: &whatsapp_rust::types::events::QuickReplyUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}
