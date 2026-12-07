// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Storage")

    Kirigami.PlaceholderMessage {
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing * 4
        icon.name: "drive-harddisk"
        text: i18nc("@info", "No storage details yet")
        explanation: i18nc("@info", "Storage management arrives with the media cache in phase P2.")
    }
}
