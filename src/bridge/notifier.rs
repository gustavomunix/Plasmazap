// SPDX-License-Identifier: GPL-3.0-or-later
//! Notification suppression rules (plan Task 14).
//!
//! Pure Qt-free logic so the rule is unit-tested here; `Notifier.qml`
//! mirrors the same suppressions before calling `sendEvent()`.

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
}
