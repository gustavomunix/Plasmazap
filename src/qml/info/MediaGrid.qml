// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Per-chat media grid (shared photos and files land here in phase P2).
// A page root so it can be pushed on its own; info drawers embed it as content.
Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Media")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "folder-pictures"
            text: i18nc("@info", "No media in this chat yet")
            explanation: i18nc("@info", "Media shared in this chat appears here. Media sharing arrives in phase P2.")
        }
    }
}
