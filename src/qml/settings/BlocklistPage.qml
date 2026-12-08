// SPDX-License-Identifier: GPL-3.0-or-later
// Task 22 stub: the blocklist lands with its own lot.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Blocklist")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "im-ban-user"
            text: i18nc("@info", "No blocked contacts yet")
            explanation: i18nc("@info", "Blocked contacts arrive in a later version.")
        }
    }
}
