// SPDX-License-Identifier: GPL-3.0-or-later
// Create/edit-channel modal (Kaidan Dialog idiom over the NewChatDialog
// shape: `Kirigami.Dialog`, `gridUnit * 22` preferred width, Cancel/OK
// button row). One dialog serves both flows: `editJid === ""` creates a
// channel owned by the user, a set `editJid` edits that owned channel.
// The owner/admin role gate lives in the backend; this dialog only
// collects name + description and reports `saveRequested`.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Kirigami.Dialog {
    id: root

    // `jid` is "" for create, the channel JID for edit.
    signal saveRequested(string jid, string name, string description)

    // Create passes ""; edit passes the channel JID plus its current
    // name/description as field seeds (copied into the fields on open).
    property string editJid: ""
    property string channelName: ""
    property string channelDescription: ""

    readonly property bool editing: root.editJid !== ""

    title: root.editing ? i18nc("@title", "Edit channel") : i18nc("@title", "Create channel")
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 22
    maximumWidth: preferredWidth
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
    onOpened: {
        nameField.text = root.channelName;
        descriptionField.text = root.channelDescription;
        errorMessage.visible = false;
        nameField.forceActiveFocus();
    }

    function trySave() {
        const name = nameField.text.trim();
        if (name === "") {
            errorMessage.visible = true;
            return;
        }
        errorMessage.visible = false;
        root.saveRequested(root.editJid, name, descriptionField.text.trim());
        root.close();
    }

    ColumnLayout {
        width: Kirigami.Units.gridUnit * 18
        spacing: Kirigami.Units.smallSpacing

        QQC2.Label {
            Layout.fillWidth: true
            text: i18nc("@label", "Channel name")
        }

        QQC2.TextField {
            id: nameField
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "Daily news")
            Accessible.name: i18nc("@info:accessibility", "Channel name")
            onAccepted: root.trySave()
            onTextChanged: errorMessage.visible = false
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            text: i18nc("@label", "Description (optional)")
        }

        QQC2.TextField {
            id: descriptionField
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "What this channel posts about")
            Accessible.name: i18nc("@info:accessibility", "Channel description")
            onAccepted: root.trySave()
        }

        Kirigami.InlineMessage {
            id: errorMessage
            Layout.fillWidth: true
            visible: false
            type: Kirigami.MessageType.Error
            text: i18nc("@info", "Enter a channel name.")
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing

            Item {
                Layout.fillWidth: true
            }

            QQC2.Button {
                icon.name: "dialog-cancel"
                text: i18nc("@action:button", "Cancel")
                Accessible.name: i18nc("@info:accessibility", "Cancel channel %1", root.editing ? i18nc("@info:accessibility", "edit") : i18nc("@info:accessibility", "creation"))
                onClicked: root.close()
            }

            QQC2.Button {
                icon.name: "dialog-ok"
                text: root.editing ? i18nc("@action:button", "Save") : i18nc("@action:button", "Create channel")
                highlighted: true
                enabled: nameField.text.trim() !== ""
                Accessible.name: i18nc("@info:accessibility", "Save channel")
                onClicked: root.trySave()
            }
        }
    }
}
