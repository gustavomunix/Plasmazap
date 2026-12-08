// SPDX-FileCopyrightText: 2021 Jan Blackquill <uhhadd@gmail.com>
// SPDX-FileCopyrightText: 2021 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2023 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Bubble background with a real tail (Kaidan MessageBackground structure):
// `tailBase` + `tailMask` + `MultiEffect` cut the tail out of the main
// rounded rect on the sender side (`showTail` = first bubble of a sender
// run, Kaidan ChatMessage.isGroupBegin idiom). Adaptations to Kaidan: the
// message object (isOwn/encryption/trust/delivery metaInfo, `dummy` padding
// label) does not exist here — our delegate renders time/ticks itself, so
// this is background-only with plain `isOwn`/`color` properties. Colours
// come from Theme roles only: Kaidan's `rightMessageBubbleColor`/
// `primaryBackgroundColor` roles do not exist here, so own bubbles tint the
// theme background and others use `alternateBackgroundColor` (the closest
// Theme role to the palette the delegate used before this port).
import QtQuick
import QtQuick.Effects
import org.kde.kirigami as Kirigami

Item {
    id: root

    property bool isOwn: false
    property bool showTail: true
    property real tailSize: Kirigami.Units.largeSpacing
    property real cornerRadius: Kirigami.Units.largeSpacing
    property color color: root.isOwn ? Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(Kirigami.Theme.positiveTextColor.r, Kirigami.Theme.positiveTextColor.g, Kirigami.Theme.positiveTextColor.b, 0.2)) : Kirigami.Theme.alternateBackgroundColor

    clip: true

    Item {
        id: tailBase
        clip: true
        visible: false
        anchors {
            top: parent.top
            bottom: parent.bottom
            left: root.isOwn ? mainBG.right : parent.left
            right: root.isOwn ? parent.right : mainBG.left
            leftMargin: root.isOwn ? -root.tailSize : -root.tailSize * 2
            rightMargin: root.isOwn ? -root.tailSize * 2 : -root.tailSize
        }

        Rectangle {
            color: mainBG.color
            anchors.fill: parent
            anchors.bottomMargin: mainBG.radius
            anchors.leftMargin: root.isOwn ? -root.tailSize : 0
            anchors.rightMargin: root.isOwn ? 0 : -root.tailSize
        }
    }

    Item {
        id: tailMask
        visible: false
        width: tailBase.width
        height: tailBase.height
        layer.enabled: true
        layer.smooth: true

        Kirigami.ShadowedRectangle {
            anchors.fill: parent
            anchors.leftMargin: root.isOwn ? root.tailSize : 0
            anchors.rightMargin: root.isOwn ? 0 : root.tailSize
            width: root.tailSize * 3
            color: "black"
            corners {
                topLeftRadius: root.isOwn ? root.tailSize * 10 : 0
                topRightRadius: root.isOwn ? 0 : root.tailSize * 10
                bottomRightRadius: 0
                bottomLeftRadius: 0
            }
        }
    }

    MultiEffect {
        source: root.showTail ? tailBase : null
        maskEnabled: true
        maskSource: tailMask
        maskInverted: true
        maskThresholdMin: 0.5
        maskSpreadAtMin: 1.0
        anchors.fill: tailBase
    }

    Rectangle {
        id: mainBG
        radius: root.cornerRadius
        color: root.color
        anchors.fill: parent
        anchors.leftMargin: root.isOwn ? 0 : root.tailSize
        anchors.rightMargin: root.isOwn ? root.tailSize : 0
    }
}
