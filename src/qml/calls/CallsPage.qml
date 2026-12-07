// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Calls")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "call-start"
            text: i18nc("@info", "No calls yet")
            explanation: i18nc("@info", "Voice and video calls arrive in phase P6.")
        }
    }
}
