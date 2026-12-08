// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 newsletter backend (Task 22 stub): owns the newsletter
//! `Command`s and the `NewsletterLiveUpdate` crate-event intake. Every
//! entry point answers `Unsupported`/`None` until the newsletter lot
//! lands; the actor surfaces that explicitly, never silently.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Handle one newsletter command (`FollowNewsletter`,
/// `UnfollowNewsletter`, `RefreshNewsletters`,
/// `LoadNewsletterMessages`, `SendNewsletterReaction`,
/// `CreateNewsletter`, `UpdateNewsletter`). Stub: `Unsupported`.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}

/// `NewsletterLiveUpdate` intake. Stub: no delta yet.
pub fn on_newsletter_live_update(
    _ev: &whatsapp_rust::types::events::NewsletterLiveUpdate,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}
