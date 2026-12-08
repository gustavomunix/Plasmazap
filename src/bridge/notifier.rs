// SPDX-License-Identifier: GPL-3.0-or-later
//! Notification bridge (P1-1): QML `Notifier` signals → backend `Command`s,
//! plus the suppression rules (plan Task 14).
//!
//! Pure Qt-free logic so the rule is unit-tested here; `Notifier.qml`
//! mirrors the same suppressions before calling `sendEvent()`.

use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};

use cxx_qt::Threading;
use cxx_qt_lib::QString;

use crate::backend::messages::{Command, hub};

/// First request id for notification replies. The composer send is still
/// unwired, so this counter is the single `SendText` id source for now.
static NEXT_REQ_ID: AtomicU64 = AtomicU64::new(1);

/// Build the send for an inline notification reply, or `None` when the text
/// carries nothing: blank replies never reach the hub.
pub fn reply_command(chat: &str, text: &str, req_id: u64) -> Option<Command> {
    let body = text.trim();
    if body.is_empty() {
        return None;
    }
    Some(Command::SendText {
        req_id,
        chat: chat.to_owned(),
        body: body.to_owned(),
        quoted_id: None,
    })
}

/// Build the mark-read for a notification action: receipts cover every
/// inbound row up to `up_to_ts` (store timestamps are unix seconds).
pub fn mark_read_command(chat: &str, up_to_ts: i64) -> Command {
    Command::MarkRead {
        chat: chat.to_owned(),
        up_to_ts,
    }
}

// notes §E (QML singleton, auto_cxx_name on the block).
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type NotifierBridge = super::NotifierBridgeRust;

        #[qinvokable]
        fn reply(self: Pin<&mut NotifierBridge>, chat_jid: &QString, text: &QString);
        #[qinvokable]
        fn mark_read(self: Pin<&mut NotifierBridge>, chat_jid: &QString);
    }

    impl cxx_qt::Threading for NotifierBridge {}
}

#[derive(Default)]
pub struct NotifierBridgeRust;

impl qobject::NotifierBridge {
    fn reply(self: Pin<&mut Self>, chat_jid: &QString, text: &QString) {
        let Some(cmd) = reply_command(
            &chat_jid.to_string(),
            &text.to_string(),
            NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed),
        ) else {
            return;
        };
        hub().send(cmd);
    }

    fn mark_read(self: Pin<&mut Self>, chat_jid: &QString) {
        hub().send(mark_read_command(
            &chat_jid.to_string(),
            crate::bridge::chat_list_model::now_secs(),
        ));
    }
}

/// Chat state relevant to notification suppression.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatNotifyState {
    /// The chat is muted (fires only on mention).
    pub muted: bool,
    /// The chat is open in the focused window.
    pub open_focused: bool,
    /// The chat is locked (content hidden until auth).
    pub locked: bool,
}

/// Whether a message notification may fire for a chat in `state`.
///
/// Suppressed when the chat is open+focused or locked; a locked chat never
/// fires (not even on mention — the preview would leak content past the
/// lock); a muted chat fires only on mention.
pub fn should_notify(state: &ChatNotifyState, is_mention: bool) -> bool {
    if state.open_focused || state.locked {
        return false;
    }
    if state.muted && !is_mention {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(muted: bool, open_focused: bool, locked: bool) -> ChatNotifyState {
        ChatNotifyState { muted, open_focused, locked }
    }

    #[test]
    fn notifier_suppression_rules() {
        // Muted chat stays silent …
        assert!(!should_notify(&state(true, false, false), false));
        // … unless the message mentions the user.
        assert!(should_notify(&state(true, false, false), true));
        // Open+focused chat stays silent (already looking at it).
        assert!(!should_notify(&state(false, true, false), false));
        assert!(!should_notify(&state(false, true, false), true));
        // Locked chat never fires: the preview would leak past the lock.
        assert!(!should_notify(&state(false, false, true), false));
        assert!(!should_notify(&state(false, false, true), true));
        // Plain chat fires.
        assert!(should_notify(&state(false, false, false), false));
    }

    /// Pins the inline-reply feature: `Notifier.qml` must wire the
    /// `org.kde.notification` reply action (plan Task 14).
    #[test]
    fn reply_action_present_in_qml() {
        let qml = include_str!("../qml/system/Notifier.qml");
        assert!(qml.contains("replyAction"), "Notifier.qml must wire the inline-reply action");
    }

    #[test]
    fn reply_builds_send_text_command() {
        let cmd = super::reply_command("peer@s.whatsapp.net", "hello", 7).unwrap();
        assert_eq!(
            cmd,
            crate::backend::messages::Command::SendText {
                req_id: 7,
                chat: "peer@s.whatsapp.net".into(),
                body: "hello".into(),
                quoted_id: None,
            }
        );
    }

    #[test]
    fn reply_drops_blank_text() {
        assert!(super::reply_command("peer@s.whatsapp.net", "   ", 7).is_none());
        assert!(super::reply_command("peer@s.whatsapp.net", "", 7).is_none());
    }

    #[test]
    fn mark_read_builds_mark_read_command() {
        let cmd = super::mark_read_command("peer@s.whatsapp.net", 1_700_000_000);
        assert_eq!(
            cmd,
            crate::backend::messages::Command::MarkRead {
                chat: "peer@s.whatsapp.net".into(),
                up_to_ts: 1_700_000_000,
            }
        );
    }
}
