// SPDX-FileCopyrightText: 2023 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Date pill (Kaidan elements/ChatInfo.qml, adapted): Kaidan's
// `primaryBackgroundColor` custom theme role does not exist here, so the
// pill uses `Kirigami.Theme.backgroundColor`.

import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

QQC2.Label {
    font.weight: Font.Medium
    wrapMode: Text.Wrap
    horizontalAlignment: Text.AlignHCenter
    leftPadding: font.pixelSize * 0.7
    rightPadding: leftPadding
    topPadding: leftPadding * 0.4
    bottomPadding: topPadding
    background: Kirigami.ShadowedRectangle {
        color: Kirigami.Theme.backgroundColor
        radius: parent.height * 0.5
        shadow.color: Qt.darker(color, 1.2)
        shadow.size: 4
    }
}
