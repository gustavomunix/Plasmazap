// SPDX-License-Identifier: GPL-3.0-or-later
// Bot directory (Task 35, display-only): the Task-35 BotsModel rows in a
// Kaidan RosterItemDelegate-shaped list (avatar + Heading name +
// secondary description line). The crate facade only lists bots, so
// rows are not clickable and no chat opening is faked. Refresh (header
// button and on completion) re-fetches the directory; a failed
// refresh keeps the rows and shows the model's
// error text inline.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Bots")

    // Rows draw edge to edge like the chat list; the header keeps its
    // own inner margins (ChatListPage idiom).
    padding: 0

    BotsModel {
        id: nativeBotsModel
        objectName: "nativeBotsModel"
    }

    // Probe seam (BlocklistPage idiom): runtime probes substitute a
    // ListModel of bot rows; null in production.
    property var listModelOverride: null

    Component.onCompleted: nativeBotsModel.refresh()

    header: QQC2.Control {
        leftPadding: Kirigami.Units.smallSpacing * 3
        rightPadding: Kirigami.Units.smallSpacing * 3
        topPadding: Kirigami.Units.smallSpacing
        bottomPadding: Kirigami.Units.smallSpacing
        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Item {
                Layout.fillWidth: true
            }

            QQC2.ToolButton {
                icon.name: "view-refresh"
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Refresh bots")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Refresh bots")
                QQC2.ToolTip.visible: hovered
                onClicked: nativeBotsModel.refresh()
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: nativeBotsModel.errorText !== ""
            text: nativeBotsModel.errorText
        }

        ListView {
            id: list
            objectName: "botsList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            model: page.listModelOverride !== null ? page.listModelOverride : nativeBotsModel
            visible: list.count > 0
            clip: true

            delegate: Item {
                id: rowDelegate

                required property string jid
                required property string name
                required property string avatarUrl
                required property string description

                width: ListView.view.width
                implicitHeight: rowLayout.implicitHeight + Kirigami.Units.largeSpacing * 2

                Accessible.name: rowDelegate.name

                RowLayout {
                    id: rowLayout
                    anchors.fill: parent
                    anchors.margins: Kirigami.Units.largeSpacing
                    spacing: Kirigami.Units.largeSpacing

                    Elements.Avatar {
                        Layout.alignment: Qt.AlignVCenter
                        displayName: rowDelegate.name
                        avatarUrl: rowDelegate.avatarUrl
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter
                        spacing: 0

                        Kirigami.Heading {
                            Layout.fillWidth: true
                            level: 4
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            text: rowDelegate.name
                        }

                        QQC2.Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            color: Kirigami.Theme.disabledTextColor
                            font: Kirigami.Theme.smallFont
                            visible: rowDelegate.description !== ""
                            text: rowDelegate.description
                        }
                    }
                }

                Kirigami.Separator {
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                }
            }
        }
    }

    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 2
        visible: list.count === 0
        icon.name: "user-identity"
        text: i18nc("@info", "No bots yet")
        explanation: i18nc("@info", "Bots available to this account will appear here. Use the refresh button to fetch the directory again.")
    }
}
