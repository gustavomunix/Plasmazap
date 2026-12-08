// SPDX-License-Identifier: GPL-3.0-or-later
// Task 22 stub: business profiles and catalogs land with their own lot.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Business")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "office-report"
            text: i18nc("@info", "No business profiles yet")
            explanation: i18nc("@info", "Business profiles and catalogs arrive in a later version.")
        }
    }
}
