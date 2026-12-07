// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Updates")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "news-subscribe"
            text: i18nc("@info", "No updates yet")
            explanation: i18nc("@info", "Status stories and channels arrive in phase P5.")
        }
    }
}
