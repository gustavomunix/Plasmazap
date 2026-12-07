// SPDX-FileCopyrightText: 2024 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Quoted-message strip (Kaidan ReferencedMessage structure): an accent bar
// plus the quoted sender and snippet. Snippet lookup lands with a later lot;
// until then the quoted id is shown as a fallback caption.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

RowLayout {
    id: strip

    property string quotedId: ""
    property string quotedSender: ""
    property string quotedBody: ""

    spacing: Kirigami.Units.smallSpacing
    visible: strip.quotedId !== ""

    Accessible.name: i18nc("@info:accessibility", "Quoted message")

    Rectangle {
        Layout.preferredWidth: Kirigami.Units.smallSpacing
        Layout.fillHeight: true
        Layout.minimumHeight: Kirigami.Units.gridUnit
        color: Kirigami.Theme.highlightColor
    }

    ColumnLayout {
        Layout.fillWidth: true
        spacing: 0

        QQC2.Label {
            Layout.fillWidth: true
            elide: Text.ElideRight
            color: Kirigami.Theme.highlightColor
            text: strip.quotedSender !== "" ? strip.quotedSender : i18nc("@info", "Quoted message")
        }

        QQC2.Label {
            Layout.fillWidth: true
            elide: Text.ElideRight
            maximumLineCount: 2
            color: Kirigami.Theme.disabledTextColor
            text: strip.quotedBody !== "" ? strip.quotedBody : strip.quotedId
        }
    }
}
