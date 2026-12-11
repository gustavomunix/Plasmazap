// SPDX-FileCopyrightText: 2021 Jan Blackquill <uhhadd@gmail.com>
// SPDX-FileCopyrightText: 2021 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2023 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Bubble background with a tail on the sender side (`showTail` = first
// bubble of a sender run, Kaidan ChatMessage.isGroupBegin idiom). The tail
// is one QtQuick.Shapes Shape in the `tailSize`-wide strip beside `mainBG`:
// straight outer edge, concave quad sweeping into `mainBG` — no layer
// renders (the old Kaidan tailBase/tailMask/MultiEffect mask stack forced
// an offscreen pass per bubble). The message object (isOwn/encryption/
// trust/delivery metaInfo, `dummy` padding label) does not exist here —
// our delegate renders time/ticks itself, so this is background-only with
// plain `isOwn`/`color` properties. Colours come from Theme roles only:
// Kaidan's `rightMessageBubbleColor`/`primaryBackgroundColor` roles do not
// exist here, so own bubbles tint the theme background and others use
// `alternateBackgroundColor` (the closest Theme role to the palette the
// delegate used before this port).
import QtQuick
import QtQuick.Shapes
import org.kde.kirigami as Kirigami

Item {
    id: root

    property bool isOwn: false
    property bool showTail: true
    property real tailSize: Kirigami.Units.largeSpacing
    property real cornerRadius: Kirigami.Units.largeSpacing
    // T45 named bubble tokens (Theme roles only, no ad-hoc tints
    // beyond the token definitions themselves).
    property color ownBubbleColor: Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(Kirigami.Theme.positiveTextColor.r, Kirigami.Theme.positiveTextColor.g, Kirigami.Theme.positiveTextColor.b, 0.2))
    property color otherBubbleColor: Kirigami.Theme.alternateBackgroundColor
    property color color: root.isOwn ? root.ownBubbleColor : root.otherBubbleColor
    // T59: text tokens paired with the bubble tokens (WCAG AA tested
    // in bridge::app_controller BUBBLE_TOKEN_PAIRS, both modes).
    property color ownTextColor: Kirigami.Theme.textColor
    property color otherTextColor: Kirigami.Theme.textColor

    Shape {
        id: tailShape
        objectName: "tailShape"
        preferredRendererType: Shape.CurveRenderer
        antialiasing: true
        visible: root.showTail
        width: root.tailSize
        height: root.tailSize * 2
        anchors.top: parent.top
        x: root.isOwn ? root.width - width : 0

        ShapePath {
            strokeWidth: -1
            fillColor: root.color

            PathMove {
                x: root.isOwn ? 0 : tailShape.width
                y: 0
            }
            PathLine {
                x: root.isOwn ? tailShape.width : 0
                y: 0
            }
            PathLine {
                x: root.isOwn ? tailShape.width : 0
                y: tailShape.height * 0.5
            }
            PathQuad {
                controlX: root.isOwn ? tailShape.width : 0
                controlY: tailShape.height
                x: root.isOwn ? 0 : tailShape.width
                y: tailShape.height
            }
        }
    }

    Rectangle {
        id: mainBG
        objectName: "mainBG"
        radius: root.cornerRadius
        color: root.color
        anchors.fill: parent
        anchors.leftMargin: root.isOwn ? 0 : root.tailSize
        anchors.rightMargin: root.isOwn ? root.tailSize : 0
    }
}
