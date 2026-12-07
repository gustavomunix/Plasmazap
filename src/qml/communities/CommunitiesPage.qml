// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Communities")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "system-users"
            text: i18nc("@info", "No communities yet")
            explanation: i18nc("@info", "Communities arrive in phase P4.")
        }
    }
}
