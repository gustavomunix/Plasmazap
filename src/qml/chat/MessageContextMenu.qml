// SPDX-License-Identifier: GPL-3.0-or-later
// Message bubble menu (C-spec §12): Reply, Copy, Forward, Star, Edit (own
// messages only), Delete. Reply/Edit redeliver the delegate's existing
// signals; Copy uses a hidden TextEdit against the system clipboard.
// Forward/Star/Delete have no backend facade yet, so they emit signals
// marked TODO for the lot that wires `forward_message`/`star_message`/
// `revoke_message` (backend-api.md §93-98).
import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

QQC2.Menu {
    id: contextMenu

    required property string msgId
    required property string body
    required property bool fromMe

    signal replyRequested(string msgId)
    signal editRequested(string msgId, string body)
    // TODO(backend): wire to forward_message / star_message / revoke_message.
    signal forwardRequested(string msgId)
    signal starRequested(string msgId)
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

    QQC2.MenuItem {
        icon.name: "mail-forwarded"
        text: i18nc("@action:button", "Forward")
        onTriggered: contextMenu.forwardRequested(contextMenu.msgId)
    }

    QQC2.MenuItem {
        icon.name: "rating"
        text: i18nc("@action:button", "Star")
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
        text: i18nc("@action:button", "Delete")
        onTriggered: contextMenu.deleteRequested(contextMenu.msgId)
    }
}
