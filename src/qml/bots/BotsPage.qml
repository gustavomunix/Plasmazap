// SPDX-License-Identifier: GPL-3.0-or-later
// Task 22 stub: the bots list lands with its own lot.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Bots")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "user-identity"
            text: i18nc("@info", "No bots yet")
            explanation: i18nc("@info", "WhatsApp bots arrive in a later version.")
        }
    }
}
