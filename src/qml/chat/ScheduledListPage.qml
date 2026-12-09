// SPDX-License-Identifier: GPL-3.0-or-later
// Pending scheduled messages (Task 33): local-only list with cancel.
// `chatJid` scopes the list to one chat ("" = every chat, the rail
// section); rows come from the bridge `ScheduledModel` (`id`, `chat`,
// `body`, `dueTsMs`, `quotedId`). Scheduling is local-only: a row due
// while the app was closed sends on next launch.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    // Chat scope ("" = all chats). Hosts/probes may inject a stand-in
    // list via `scheduledListModel` (same role names); the real model
    // stays cancel-capable behind `cancelScheduled`.
    property string chatJid: ""
    property var scheduledListModel: internalModel

    title: i18nc("@title", "Scheduled messages")

    ScheduledModel {
        id: internalModel
        objectName: "scheduledModel"
    }

    function applyChatFilter() {
        if (typeof internalModel.setChatFilter === "function")
            internalModel.setChatFilter(page.chatJid);
    }

    function cancelScheduled(id) {
        if (typeof internalModel.cancel === "function")
            internalModel.cancel(id);
    }

    onChatJidChanged: page.applyChatFilter()
    Component.onCompleted: page.applyChatFilter()

    ColumnLayout {
        anchors.fill: parent
        spacing: Kirigami.Units.smallSpacing

        ListView {
            id: listView
            objectName: "scheduledList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: page.scheduledListModel

            delegate: QQC2.ItemDelegate {
                required property string id
                required property string chat
                required property string body
                required property var dueTsMs
                required property string quotedId
                width: ListView.view.width
                Accessible.name: i18nc("@info:accessibility", "Scheduled for %1", new Date(dueTsMs).toLocaleString(Qt.locale(), Locale.LongFormat))

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0

                        QQC2.Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            text: body
                        }

                        QQC2.Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            font: Kirigami.Theme.smallFont
                            color: Kirigami.Theme.disabledTextColor
                            text: (page.chatJid === "" ? chat + " · " : "") + new Date(dueTsMs).toLocaleString(Qt.locale(), Locale.LongFormat)
                        }
                    }

                    QQC2.ToolButton {
                        icon.name: "edit-delete"
                        text: i18nc("@action:button", "Cancel scheduled message")
                        display: QQC2.AbstractButton.IconOnly
                        Accessible.name: i18nc("@action:button", "Cancel scheduled message")
                        onClicked: page.cancelScheduled(id)
                    }
                }
            }
        }

        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter | Qt.AlignVCenter
            visible: listView.count === 0
            icon.name: "view-calendar"
            text: i18nc("@info", "No scheduled messages yet")
            explanation: i18nc("@info", "Messages scheduled on this device send at the chosen time, or on next launch when due while the app was closed.")
        }
    }
}
