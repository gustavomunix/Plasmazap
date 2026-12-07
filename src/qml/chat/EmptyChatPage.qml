// SPDX-License-Identifier: GPL-3.0-or-later
// Empty conversation pane (Kaidan EmptyChatPage structure): a placeholder
// shown until a chat is selected.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: pane

    title: i18nc("@title", "WhatsApp-Plasma")

    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 4
        icon.name: "chat"
        text: i18nc("@info", "Select a chat to start messaging")
        explanation: i18nc("@info", "Messages are end-to-end encrypted.")
    }
}
