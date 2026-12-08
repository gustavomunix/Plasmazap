// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Shared contact/group info body (Kaidan DetailsContent idiom): avatar,
// name, phone, about and flags over the F2a JSON keys. Used by the contact
// info page (narrow shells) and the contact info dialog (wide shells).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

import "../elements" as Elements

ColumnLayout {
    id: root

    // Backend payload (F2a keys) or null while contactInfo is unavailable.
    property var info: null

    spacing: Kirigami.Units.smallSpacing
    visible: root.info !== null

    Elements.Avatar {
        Layout.alignment: Qt.AlignHCenter
        Layout.topMargin: Kirigami.Units.largeSpacing * 2
        Layout.preferredWidth: Kirigami.Units.gridUnit * 5
        Layout.preferredHeight: Kirigami.Units.gridUnit * 5
        avatarUrl: root.info !== null ? root.info.avatarUrl : ""
        displayName: root.info !== null ? root.info.displayName : ""
        isGroup: root.info !== null ? root.info.isGroup : false
    }

    Kirigami.Heading {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        level: 2
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideMiddle
        text: root.info !== null ? root.info.displayName : ""
    }

    QQC2.Label {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
        color: Kirigami.Theme.disabledTextColor
        text: root.info !== null ? root.info.phone : ""
        visible: root.info !== null && root.info.phone !== ""
    }

    QQC2.Label {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        text: root.info !== null ? root.info.about : ""
        visible: root.info !== null && root.info.about !== ""
    }

    Kirigami.Separator {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        Layout.topMargin: Kirigami.Units.smallSpacing
        Layout.bottomMargin: Kirigami.Units.smallSpacing
        visible: root.info !== null && (root.info.isBusiness || root.info.blocked || root.info.isGroup)
    }

    QQC2.Label {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        color: Kirigami.Theme.disabledTextColor
        font: Kirigami.Theme.smallFont
        text: root.info !== null && root.info.isGroup ? i18nc("@info", "%1 participants", root.info.participantCount) : ""
        visible: root.info !== null && root.info.isGroup
    }

    QQC2.Label {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        color: Kirigami.Theme.disabledTextColor
        font: Kirigami.Theme.smallFont
        text: i18nc("@info", "Business account")
        visible: root.info !== null && root.info.isBusiness
    }

    QQC2.Label {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        color: Kirigami.Theme.disabledTextColor
        font: Kirigami.Theme.smallFont
        text: i18nc("@info", "Blocked")
        visible: root.info !== null && root.info.blocked
    }
}
