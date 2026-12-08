// SPDX-FileCopyrightText: 2017 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2019 Robert Maerkisch <zatrox@kaidan.im>
// SPDX-FileCopyrightText: 2021 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Unread counter pill (Kaidan elements/MessageCounter.qml, adapted).

import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

QQC2.Label {
    property int count: 0
    property bool muted: false
    // Display cap ("99+" style). Defaults to the legacy 9999+ cap so
    // existing uses are unaffected; chat rows set 99 per C-spec §7.
    property int maxCount: 9999

    color: Kirigami.Theme.backgroundColor
    font.pixelSize: Kirigami.Theme.defaultFont.pixelSize * 0.9
    font.weight: Font.DemiBold
    opacity: count ? 1 : 0
    visible: opacity
    leftPadding: font.pixelSize * 0.45
    rightPadding: leftPadding
    topPadding: leftPadding * 0.3
    bottomPadding: topPadding
    background: Rectangle {
        radius: parent.height * 0.5
        color: parent.muted ? Kirigami.Theme.disabledTextColor : Kirigami.Theme.positiveTextColor
    }
    onCountChanged: {
        // Instead of setting text declaratively, it is set here to prevent it from displaying "0"
        // while fading out because of opacity slowly becoming 0.
        if (count) {
            text = count > maxCount ? maxCount + "+" : count
        }
    }

    Behavior on opacity {
        NumberAnimation {}
    }
}
