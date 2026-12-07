// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Notifications")

    Kirigami.PlaceholderMessage {
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing * 4
        icon.name: "preferences-desktop-notification"
        text: i18nc("@info", "No notification settings yet")
        explanation: i18nc("@info", "Per-chat notification settings arrive in phase P3.")
    }
}
