// SPDX-FileCopyrightText: 2017 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2017 Ilya Bizyaev <bizyaev@zoho.com>
// SPDX-FileCopyrightText: 2019 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2019 Xavier <xavi@delape.net>
// SPDX-FileCopyrightText: 2019 Filipe Azevedo <pasnox@gmail.com>
// SPDX-FileCopyrightText: 2019 caca hueto <cacahueto@olomono.de>
// SPDX-FileCopyrightText: 2019 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: 2020 Yury Gubich <blue@macaw.me>
// SPDX-FileCopyrightText: 2022 Bhavy Airi <airiragahv@gmail.com>
// SPDX-FileCopyrightText: 2023 Bhavy Airi <airiraghav@gmail.com>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// One message bubble (Kaidan ChatMessage structure): tail-side alignment
// by `fromMe` with a sharp outer corner on the group's first bubble,
// quoted strip, status ticks, date pill (Kaidan ChatInfo) and a reactions
// slot. Reactions/media variants land in P2.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

import "../elements" as Elements

Item {
    id: message

    signal replyRequested(string msgId)
    signal editRequested(string msgId, string body)

    required property string msgId
    required property string sender
    required property bool fromMe
    required property double ts
    required property string kind
    required property string body
    required property string status
    required property double ticks
    required property string mediaId
    required property string quotedId
    // Exposes the row object so roles the backend does not provide yet read as undefined.
    required property var model
    required property int index

    // Guarded sender name: the new senderName role lands in parallel and
    // reads as undefined until the backend provides it.
    readonly property string senderDisplay: (message.model.senderName ?? "") !== "" ? message.model.senderName : message.sender

    property bool showDateHeader: false
    property string dateLabel: ""
    // First bubble of a sender run (Kaidan ChatMessage.isGroupBegin, set by
    // ChatPage from the neighbouring row); sharpens the tail-side corner.
    property bool groupBegin: true
    property var reactions: []
    property bool locked: false

    // Per-sender tint from theme roles only (Kaidan Utils.userColor idiom:
    // a hash of the sender id mapped onto theme hues).
    function senderColor(key) {
        const palette = [Kirigami.Theme.highlightColor, Kirigami.Theme.positiveTextColor,
                         Kirigami.Theme.negativeTextColor, Kirigami.Theme.neutralTextColor,
                         Kirigami.Theme.activeTextColor];
        const name = key ?? "";
        let h = 0;
        for (let i = 0; i < name.length; ++i)
            h = (h * 31 + name.charCodeAt(i)) >>> 0;
        return palette[h % palette.length];
    }

    // Width comes from the timeline; height follows the wrapped content.
    height: column.implicitHeight

    Accessible.name: fromMe ? i18nc("@info:accessibility", "Your message: %1", body) : i18nc("@info:accessibility", "Message from %1: %2", senderDisplay, body)

    ColumnLayout {
        id: column
        width: parent.width
        spacing: Kirigami.Units.smallSpacing

        // Date pill (Kaidan ChatInfo). ChatPage sets `showDateHeader` for
        // the first message of each day.
        Elements.ChatInfo {
            Layout.alignment: Qt.AlignHCenter
            visible: message.showDateHeader
            text: message.dateLabel
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 0

            Item {
                Layout.fillWidth: true
                visible: message.fromMe
            }

            Rectangle {
                Layout.preferredWidth: Math.min(bubbleContent.implicitWidth + Kirigami.Units.largeSpacing * 2, message.width - Kirigami.Units.gridUnit * 4)
                Layout.preferredHeight: bubbleContent.implicitHeight + Kirigami.Units.largeSpacing
                radius: Kirigami.Units.smallSpacing
                // Kaidan tail equivalent: the first bubble of a sender run
                // keeps a sharp outer corner on its side.
                topRightRadius: message.fromMe && message.groupBegin ? 0 : Kirigami.Units.smallSpacing
                topLeftRadius: !message.fromMe && message.groupBegin ? 0 : Kirigami.Units.smallSpacing
                color: message.fromMe ? Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(Kirigami.Theme.highlightColor.r, Kirigami.Theme.highlightColor.g, Kirigami.Theme.highlightColor.b, 0.1)) : Kirigami.Theme.alternateBaseColor
                border.color: Kirigami.Theme.disabledTextColor
                opacity: message.locked ? 0.6 : 1.0

                ColumnLayout {
                    id: bubbleContent
                    anchors.fill: parent
                    anchors.margins: Kirigami.Units.largeSpacing
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        Layout.fillWidth: true
                        visible: !message.fromMe && message.senderDisplay !== ""
                        elide: Text.ElideRight
                        font.weight: Font.Medium
                        color: message.senderColor(message.senderDisplay)
                        text: message.locked ? "" : message.senderDisplay
                    }

                    ReferencedMessage {
                        Layout.fillWidth: true
                        quotedId: message.quotedId
                        visible: message.quotedId !== "" && !message.locked
                    }

                    QQC2.Label {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: message.locked ? i18nc("@info", "Unlock to view this message") : (message.kind === "text" || message.body !== "" ? message.body : i18nc("@info", "(unsupported message — update to view)"))
                    }

                    RowLayout {
                        Layout.alignment: Qt.AlignRight
                        spacing: Kirigami.Units.smallSpacing

                        QQC2.Label {
                            color: Kirigami.Theme.disabledTextColor
                            font: Kirigami.Theme.smallFont
                            text: Qt.formatTime(new Date(message.ts * 1000), Qt.SystemLocaleShortDate)
                        }

                        // WA double-tick read model on Kaidan's delivery icon:
                        // ✓ sent, ✓✓ delivered, blue ✓✓ read.
                        QQC2.Label {
                            visible: message.fromMe
                            font: Kirigami.Theme.smallFont
                            color: message.ticks >= 4 ? Kirigami.Theme.highlightColor : Kirigami.Theme.disabledTextColor
                            text: message.ticks >= 3 ? "✓✓" : (message.ticks >= 1 ? "✓" : (message.status === "failed" ? "!" : "…"))
                            Accessible.name: message.status === "failed" ? i18nc("@info:accessibility", "Send failed") : i18nc("@info:accessibility", "Delivery status: %1", message.status)
                        }
                    }

                    RowLayout {
                        visible: message.reactions.length > 0
                        spacing: Kirigami.Units.smallSpacing
                        Repeater {
                            model: message.reactions
                            delegate: QQC2.Label {
                                required property var modelData
                                text: String(modelData)
                            }
                        }
                    }
                }
            }

            Item {
                Layout.fillWidth: true
                visible: !message.fromMe
            }
        }
    }
}
