// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// New-chat modal (Kaidan ContactAdditionDialog idiom: phone/JID plus an
// optional name, confirmed with a start action): ensures the dm row through
// ChatListModel.startChat and reports the canonical JID, or an inline
// error when the input is undialable. The new-group entry opens the
// existing group-create UI (backend create lands with its own lot).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.Dialog {
    id: root

    // Canonical JID of the ensured dm row plus the display name for it.
    signal chatStarted(string jid, string name)
    signal groupCreateRequested

    title: i18nc("@title", "New chat")
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 22
    maximumWidth: preferredWidth
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
    onOpened: phoneField.forceActiveFocus()

    ChatListModel {
        id: chatModel
        objectName: "newChatModel"
    }

    function tryStart() {
        if (typeof chatModel.startChat !== "function")
            return;
        const jid = chatModel.startChat(phoneField.text, nameField.text);
        if (jid === "") {
            errorMessage.visible = true;
            return;
        }
        errorMessage.visible = false;
        const typed = phoneField.text.trim();
        const named = nameField.text.trim();
        root.chatStarted(jid, named !== "" ? named : typed);
        root.close();
    }

    ColumnLayout {
        width: Kirigami.Units.gridUnit * 18
        spacing: Kirigami.Units.smallSpacing

        QQC2.Label {
            Layout.fillWidth: true
            text: i18nc("@label", "Phone number")
        }

        QQC2.TextField {
            id: phoneField
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "+55 11 99999-0000")
            inputMethodHints: Qt.ImhDialableCharactersOnly
            Accessible.name: i18nc("@info:accessibility", "Phone number")
            onAccepted: root.tryStart()
            onTextChanged: errorMessage.visible = false
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            text: i18nc("@label", "Name (optional)")
        }

        QQC2.TextField {
            id: nameField
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "Ann")
            Accessible.name: i18nc("@info:accessibility", "Contact name (optional)")
            onAccepted: root.tryStart()
        }

        Kirigami.InlineMessage {
            id: errorMessage
            Layout.fillWidth: true
            visible: false
            type: Kirigami.MessageType.Error
            text: i18nc("@info", "Enter a valid phone number.")
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
        }

        QQC2.ToolButton {
            Layout.fillWidth: true
            icon.name: "user-group-new"
            text: i18nc("@action:button", "New group")
            Accessible.name: i18nc("@info:accessibility", "Create a new group")
            onClicked: {
                root.groupCreateRequested();
                root.close();
            }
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
                Accessible.name: i18nc("@info:accessibility", "Cancel new chat")
                onClicked: root.close()
            }

            QQC2.Button {
                icon.name: "dialog-ok"
                text: i18nc("@action:button", "Start chat")
                highlighted: true
                enabled: phoneField.text.trim() !== ""
                Accessible.name: i18nc("@info:accessibility", "Start chat")
                onClicked: root.tryStart()
            }
        }
    }
}
