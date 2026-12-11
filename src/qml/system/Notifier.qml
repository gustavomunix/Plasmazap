// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import org.kde.kirigami.layouts as KL
import org.kde.notification as KNotif

/// Per-message notifications with inline reply + mark-read, incoming-call
/// prompt (Accept/Decline UI only — calls land in P6), missed-call and
/// group-event pings (plan Task 14).
///
/// Suppression mirrors `bridge::notifier::should_notify` (muted → only on
/// mention; open+focused → silent; locked → never): see `shouldNotify()`.
/// Standalone-loadable: `tests/smoke.sh system/Notifier` instantiates this
/// file directly, so it takes no dependency on Main.qml or the chat models —
/// the chat UI drives it through properties and signals.
Item {
    id: notifier

    // Dummies so a PageRow push() (tests/smoke.sh --smoke-page) finds the
    // same attached header/footer every Kirigami Page has; inert otherwise.
    KL.ColumnView.globalHeader: Item {}
    KL.ColumnView.globalFooter: Item {}

    objectName: "notifier"

    /// JID of the chat currently open in the window ("" when none).
    property string openChatJid: ""
    /// Whether the window is focused (drives the open+focused suppression).
    property bool windowFocused: false
    /// Total unread across chats; forwarded to the tray badge by the host.
    property int unreadCount: 0

    /// Inline reply submitted from a message notification.
    signal replySent(string chatJid, string text)
    /// Mark-read action invoked from a message notification.
    signal markReadRequested(string chatJid)
    /// Notification activated/opened (T41): the shell opens this chat.
    signal messageClicked(string chatJid)
    /// Incoming-call Accept pressed (UI only; the call itself lands in P6).
    signal acceptCallRequested(string callId)
    /// Incoming-call Decline pressed.
    signal declineCallRequested(string callId)

    /// QML mirror of `bridge::notifier::should_notify`: per-chat version of
    /// the Rust rule (`open_focused` here = this chat open and window focused).
    function shouldNotify(chatJid, muted, locked, isMention) {
        if (locked)
            return false;
        if (chatJid !== "" && chatJid === openChatJid && windowFocused)
            return false;
        if (muted && !isMention)
            return false;
        return true;
    }

    /// Fires a message notification unless suppressed. Returns true when sent.
    /// `sound` (T55 pref from the bridge): off lowers urgency so
    /// servers stay silent; undefined keeps the event default.
    function notifyMessage(chatJid, title, body, muted, locked, isMention, sound) {
        if (!shouldNotify(chatJid, muted, locked, isMention))
            return false;
        const props = { "title": title, "text": body };
        if (sound === false) {
            try {
                props.urgency = KNotif.Notification.LowUrgency;
            } catch (e) {}
        }
        const n = messageTemplate.createObject(notifier, props);
        if (!n)
            return false;
        n.chatJid = chatJid;
        n.sendEvent();
        return true;
    }

    /// Persistent incoming-call prompt; closing it needs the call id.
    function showIncomingCall(callId, callerName) {
        hideIncomingCall();
        const n = callTemplate.createObject(notifier, {
            "title": i18nc("@title:notification", "Incoming call"),
            "text": i18nc("@info:notification", "Call from %1", callerName)
        });
        if (!n)
            return false;
        n.callId = callId;
        incomingCall = n;
        n.sendEvent();
        return true;
    }

    function hideIncomingCall() {
        if (incomingCall) {
            incomingCall.close();
            incomingCall = null;
        }
    }

    function notifyMissedCall(callerName) {
        const n = missedCallTemplate.createObject(notifier, {
            "text": i18nc("@info:notification", "Missed call from %1", callerName)
        });
        if (!n)
            return false;
        n.sendEvent();
        return true;
    }

    function notifyGroupEvent(title, body) {
        const n = groupTemplate.createObject(notifier, {
            "title": title,
            "text": body
        });
        if (!n)
            return false;
        n.sendEvent();
        return true;
    }

    property var incomingCall: null

    Component {
        id: messageTemplate
        KNotif.Notification {
            // Event ids match data/io.github.whatsapp_plasma.WhatsAppPlasma.notifyrc.
            componentName: "io.github.whatsapp_plasma.WhatsAppPlasma"
            eventId: "newMessage"
            iconName: "io.github.whatsapp_plasma.WhatsAppPlasma"
            autoDelete: true

            property string chatJid: ""

            replyAction {
                objectName: "replyAction"
                label: i18nc("@action:notification", "Reply")
                placeholderText: i18nc("@info:notification", "Reply…")
                submitButtonText: i18nc("@action:notification", "Send")
                submitButtonIconName: "mail-reply-all"
                // Servers without inline-reply support fall back to a
                // regular action that focuses the chat instead of failing.
                fallbackBehavior: KNotif.NotificationReplyAction.UseRegularAction
                onReplied: (text) => {
                    notifier.replySent(chatJid, text);
                }
                onActivated: {
                    notifier.markReadRequested(chatJid);
                }
            }
            actions: [
                KNotif.NotificationAction {
                    objectName: "openChatAction"
                    label: i18nc("@action:notification", "Open chat")
                    onActivated: {
                        notifier.messageClicked(chatJid);
                    }
                },
                KNotif.NotificationAction {
                    label: i18nc("@action:notification", "Mark as read")
                    onActivated: {
                        notifier.markReadRequested(chatJid);
                    }
                }
            ]
        }
    }

    Component {
        id: callTemplate
        KNotif.Notification {
            componentName: "io.github.whatsapp_plasma.WhatsAppPlasma"
            eventId: "incomingCall"
            iconName: "call-start"
            flags: KNotif.Notification.Persistent
            urgency: KNotif.Notification.HighUrgency
            autoDelete: false

            property string callId: ""

            actions: [
                KNotif.NotificationAction {
                    label: i18nc("@action:notification", "Accept")
                    onActivated: {
                        notifier.acceptCallRequested(callId);
                    }
                },
                KNotif.NotificationAction {
                    label: i18nc("@action:notification", "Decline")
                    onActivated: {
                        notifier.declineCallRequested(callId);
                        notifier.hideIncomingCall();
                    }
                }
            ]
        }
    }

    Component {
        id: missedCallTemplate
        KNotif.Notification {
            componentName: "io.github.whatsapp_plasma.WhatsAppPlasma"
            eventId: "missedCall"
            iconName: "call-stop"
            title: i18nc("@title:notification", "Missed call")
            autoDelete: true
        }
    }

    Component {
        id: groupTemplate
        KNotif.Notification {
            componentName: "io.github.whatsapp_plasma.WhatsAppPlasma"
            eventId: "groupEvent"
            iconName: "io.github.whatsapp_plasma.WhatsAppPlasma"
            autoDelete: true
        }
    }
}
