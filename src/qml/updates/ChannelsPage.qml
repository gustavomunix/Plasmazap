// SPDX-License-Identifier: GPL-3.0-or-later
// Task 22 stub: the channels (newsletter) list lands with its own lot.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Channels")

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "news-subscribe"
            text: i18nc("@info", "No channels yet")
            explanation: i18nc("@info", "Channels arrive in a later version.")
        }
    }
}
