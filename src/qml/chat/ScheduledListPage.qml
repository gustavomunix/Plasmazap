// SPDX-License-Identifier: GPL-3.0-or-later
// Task 22 stub: the scheduled-messages list lands with its own lot.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Scheduled messages")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "view-calendar"
            text: i18nc("@info", "No scheduled messages yet")
            explanation: i18nc("@info", "Scheduled messages arrive in a later version.")
        }
    }
}
