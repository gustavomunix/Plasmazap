// SPDX-License-Identifier: GPL-3.0-or-later
// Composer (Kaidan ChatPageSendingPane structure, NeoChat SendBar chrome):
// reply/edit preview strip plus an expanding field with attach, voice and
// send actions. Voice and media land in P2; their buttons report intents.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: composer

    signal sendRequested(string body)
    signal attachRequested()
    signal voiceRequested()
    signal previewDismissed()

    property string replyToSender: ""
    property string replyToBody: ""
    property string editingBody: ""

    spacing: Kirigami.Units.smallSpacing

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        type: Kirigami.MessageType.Information
        visible: composer.replyToBody !== "" || composer.editingBody !== ""
        text: composer.editingBody !== "" ? i18nc("@info", "Editing message") : i18nc("@info", "Replying to %1", composer.replyToSender)
        actions: [
            Kirigami.Action {
                icon.name: "dialog-close"
                text: i18nc("@action:button", "Dismiss")
                onTriggered: composer.previewDismissed()
            }
        ]
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        QQC2.ToolButton {
            icon.name: "mail-attachment"
            text: i18nc("@action:button", "Attach")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Attach a file")
            onClicked: composer.attachRequested()
        }

        QQC2.TextField {
            id: field
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "Message…")
            Accessible.name: i18nc("@info:accessibility", "Message text")
            onAccepted: sendButton.clicked()
        }

        QQC2.ToolButton {
            icon.name: "audio-input-microphone"
            text: i18nc("@action:button", "Voice message")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Record a voice message")
            onClicked: composer.voiceRequested()
        }

        QQC2.ToolButton {
            id: sendButton
            icon.name: "mail-send"
            text: i18nc("@action:button", "Send")
            display: QQC2.AbstractButton.IconOnly
            enabled: field.text !== ""
            Accessible.name: i18nc("@action:button", "Send message")
            onClicked: {
                composer.sendRequested(field.text);
                field.text = "";
            }
        }
    }
}
