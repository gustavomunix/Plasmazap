// SPDX-License-Identifier: GPL-3.0-or-later
// Message bubble menu (C-spec §12): Reply, Copy, React, Forward, Star,
// Edit (own only), Delete for everyone (own only), Delete for me.
// Reply/Edit redeliver the delegate's existing signals; Copy uses a hidden
// TextEdit against the system clipboard; React/Star/Delete/Revoke redeliver
// to the ChatPage, which drives them through the MessageModel invokables.
import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

QQC2.Menu {
    id: contextMenu

    required property string msgId
    required property string body
    required property bool fromMe
    required property bool starred
    // T49: pin state from the row's pinned role (menu label follows).
    property bool pinned: false

    // First http(s) URL in the body (OpenLink affordance).
    readonly property string linkUrl: {
        const m = body.match(/https?:\/\/[^\s]+/);
        return m ? m[0] : "";
    }

    signal replyRequested(string msgId)
    signal pinRequested(string msgId, bool pinned)
    signal editRequested(string msgId, string body)
    signal reactRequested(string msgId, string emoji)
    signal forwardRequested(string msgId)
    signal starRequested(string msgId)
    signal revokeRequested(string msgId)
    signal deleteRequested(string msgId)

    // System clipboard path: TextEdit.copy() talks to QClipboard directly.
    TextEdit {
        id: clipboardHelper
        visible: false
    }

    QQC2.MenuItem {
        icon.name: "mail-reply-sender"
        text: i18nc("@action:button", "Reply")
        onTriggered: contextMenu.replyRequested(contextMenu.msgId)
    }

    QQC2.MenuItem {
        icon.name: "edit-copy"
        text: i18nc("@action:button", "Copy")
        onTriggered: {
            clipboardHelper.text = contextMenu.body;
            clipboardHelper.selectAll();
            clipboardHelper.copy();
        }
    }

    // Kaidan reaction picker idiom: quick emojis inline, no separate page.
    // The six WA quick reactions (plain text items: Breeze ships no emoji
    // glyph icons, so no icon.name here).
    QQC2.Menu {
        icon.name: "face-smile"
        title: i18nc("@action:button", "React")

        QQC2.MenuItem {
            text: "👍"
            Accessible.name: i18nc("@info:accessibility", "React with thumbs up")
            onTriggered: contextMenu.reactRequested(contextMenu.msgId, "👍")
        }
        QQC2.MenuItem {
            text: "❤️"
            Accessible.name: i18nc("@info:accessibility", "React with heart")
            onTriggered: contextMenu.reactRequested(contextMenu.msgId, "❤️")
        }
        QQC2.MenuItem {
            text: "😂"
            Accessible.name: i18nc("@info:accessibility", "React with laughter")
            onTriggered: contextMenu.reactRequested(contextMenu.msgId, "😂")
        }
        QQC2.MenuItem {
            text: "😮"
            Accessible.name: i18nc("@info:accessibility", "React with surprise")
            onTriggered: contextMenu.reactRequested(contextMenu.msgId, "😮")
        }
        QQC2.MenuItem {
            text: "😢"
            Accessible.name: i18nc("@info:accessibility", "React with sadness")
            onTriggered: contextMenu.reactRequested(contextMenu.msgId, "😢")
        }
        QQC2.MenuItem {
            text: "🙏"
            Accessible.name: i18nc("@info:accessibility", "React with folded hands")
            onTriggered: contextMenu.reactRequested(contextMenu.msgId, "🙏")
        }
    }

    QQC2.MenuItem {
        icon.name: "mail-forwarded"
        text: i18nc("@action:button", "Forward")
        onTriggered: contextMenu.forwardRequested(contextMenu.msgId)
    }

    // T49: pin/unpin (bridge Task 39) + open the first body link.
    QQC2.MenuItem {
        objectName: "pinMenuItem"
        icon.name: "pin"
        text: contextMenu.pinned ? i18nc("@action:button", "Unpin") : i18nc("@action:button", "Pin")
        Accessible.name: i18nc("@info:accessibility", "Pin or unpin this message")
        onTriggered: contextMenu.pinRequested(contextMenu.msgId, !contextMenu.pinned)
    }

    QQC2.MenuItem {
        objectName: "openLinkMenuItem"
        icon.name: "globe"
        text: i18nc("@action:button", "Open link")
        visible: contextMenu.linkUrl !== ""
        onTriggered: Qt.openUrlExternally(contextMenu.linkUrl)
    }

    QQC2.MenuItem {
        icon.name: "rating"
        text: contextMenu.starred ? i18nc("@action:button", "Unstar") : i18nc("@action:button", "Star")
        onTriggered: contextMenu.starRequested(contextMenu.msgId)
    }

    QQC2.MenuItem {
        icon.name: "document-edit"
        text: i18nc("@action:button", "Edit")
        visible: contextMenu.fromMe
        onTriggered: contextMenu.editRequested(contextMenu.msgId, contextMenu.body)
    }

    QQC2.MenuSeparator {
    }

    QQC2.MenuItem {
        icon.name: "edit-delete"
        text: i18nc("@action:button", "Delete for everyone")
        visible: contextMenu.fromMe
        onTriggered: contextMenu.revokeRequested(contextMenu.msgId)
    }

    QQC2.MenuItem {
        icon.name: "edit-delete-shred"
        text: i18nc("@action:button", "Delete for me")
        onTriggered: contextMenu.deleteRequested(contextMenu.msgId)
    }
}
