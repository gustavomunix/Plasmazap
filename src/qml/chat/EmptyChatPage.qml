// SPDX-License-Identifier: GPL-3.0-or-later
// Empty conversation pane (Kaidan EmptyChatPage structure): the tiled chat
// backdrop with a centred Breeze illustration, a prompt, and the
// end-to-end-encryption note until a chat is selected.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

import "../elements" as Elements

Kirigami.Page {
    id: pane

    // Marker for the ready shell's narrow/wide adaptation (Kaidan
    // showProperPageForNarrorWindow idiom): true while this page is on top.
    property bool isEmptyChat: true

    title: i18nc("@title", "Plasmazap")

    background: Elements.ImageBackground {}

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(parent.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 24)
        spacing: Kirigami.Units.largeSpacing

        Kirigami.Icon {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 4
            Layout.preferredHeight: Kirigami.Units.gridUnit * 4
            source: "dialog-messages"
            Accessible.name: i18nc("@info:accessibility", "No chat selected")
        }

        QQC2.Label {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            font.bold: true
            text: i18nc("@info", "Select a chat to start messaging")
        }

        Elements.SystemNotice {
            Layout.fillWidth: true
            iconName: "object-locked"
            highlighted: true
            text: i18nc("@info", "Your personal messages are end-to-end encrypted.")
        }
    }
}
