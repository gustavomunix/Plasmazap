// SPDX-License-Identifier: GPL-3.0-or-later
// Starred messages page (WhatsApp macOS starred list): every starred row
// across chats, newest first, with sender, snippet and time plus an unstar
// action. The list is a second MessageModel in Starred mode (`openStarred`);
// refresh deltas re-read held rows in place.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: starred

    // Right-pane view next to the live list: take the remaining width.
    Kirigami.ColumnView.fillWidth: true

    title: i18nc("@title", "Starred")

    MessageModel {
        id: starredModel
        objectName: "starredModel"
    }

    Component.onCompleted: starredModel.openStarred()

    ListView {
        id: list
        anchors.fill: parent
        model: starredModel
        spacing: Kirigami.Units.smallSpacing
        visible: list.count > 0

        delegate: QQC2.ItemDelegate {
            required property string msgId
            required property string senderName
            required property string body
            required property double ts
            required property string chat
            required property int index

            width: ListView.view.width

            contentItem: ColumnLayout {
                spacing: 0

                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    font.weight: Font.Medium
                    color: Kirigami.Theme.highlightColor
                    text: senderName
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    maximumLineCount: 2
                    wrapMode: Text.Wrap
                    text: body !== "" ? body : i18nc("@info", "(unsupported message — update to view)")
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        color: Kirigami.Theme.disabledTextColor
                        font: Kirigami.Theme.smallFont
                        text: Qt.formatDateTime(new Date(ts * 1000), Qt.SystemLocaleShortDate)
                    }
                    Item {
                        Layout.fillWidth: true
                    }
                    QQC2.ToolButton {
                        icon.name: "rating"
                        text: i18nc("@action:button", "Unstar")
                        display: QQC2.AbstractButton.IconOnly
                        Accessible.name: i18nc("@info:accessibility", "Unstar this message")
                        onClicked: starredModel.starMessage(chat, msgId, false)
                    }
                }
            }
        }
    }

    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 2
        visible: list.count === 0
        icon.name: "rating"
        text: i18nc("@info", "No starred messages yet")
        explanation: i18nc("@info", "Star messages from any chat to find them here.")
    }
}
