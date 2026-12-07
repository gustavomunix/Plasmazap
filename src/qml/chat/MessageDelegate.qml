// SPDX-License-Identifier: GPL-3.0-or-later
// One message bubble (Kaidan ChatMessage structure, NeoChat Bubble chrome):
// tail-side alignment by `fromMe`, quoted strip, status ticks, date pill and
// a reactions slot. Reactions/media variants land in P2.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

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

    property bool showDateHeader: false
    property string dateLabel: ""
    property var reactions: []
    property bool locked: false

    // Width comes from the timeline; height follows the wrapped content.
    height: column.implicitHeight

    Accessible.name: fromMe ? i18nc("@info:accessibility", "Your message: %1", body) : i18nc("@info:accessibility", "Message from %1: %2", sender, body)

    ColumnLayout {
        id: column
        width: parent.width
        spacing: Kirigami.Units.smallSpacing

        // Date pill (Kaidan `nextDate` section equivalent, NeoChat
        // `ListSectionHeader` chrome). ChatPage sets `showDateHeader` for the
        // first message of each day.
        QQC2.Label {
            Layout.alignment: Qt.AlignHCenter
            visible: message.showDateHeader
            text: message.dateLabel
            color: Kirigami.Theme.disabledTextColor
            background: Rectangle {
                color: Kirigami.Theme.backgroundColor
                radius: height / 2
            }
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
                // Kaidan tail equivalent: the sending side keeps a sharper
                // outer corner. Full tail shapes land with P2 polish.
                topRightRadius: message.fromMe ? 0 : Kirigami.Units.smallSpacing
                topLeftRadius: message.fromMe ? Kirigami.Units.smallSpacing : 0
                color: message.fromMe ? Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(Kirigami.Theme.highlightColor.r, Kirigami.Theme.highlightColor.g, Kirigami.Theme.highlightColor.b, 0.25)) : Kirigami.Theme.alternateBaseColor
                border.color: Kirigami.Theme.disabledTextColor
                opacity: message.locked ? 0.6 : 1.0

                ColumnLayout {
                    id: bubbleContent
                    anchors.fill: parent
                    anchors.margins: Kirigami.Units.largeSpacing
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        Layout.fillWidth: true
                        visible: !message.fromMe && message.sender !== ""
                        elide: Text.ElideRight
                        color: Kirigami.Theme.highlightColor
                        text: message.locked ? "" : message.sender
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
                            text: Qt.formatTime(new Date(message.ts * 1000), Qt.SystemLocaleShortDate)
                        }

                        // WA double-tick read model on Kaidan's delivery icon:
                        // ✓ sent, ✓✓ delivered, blue ✓✓ read.
                        QQC2.Label {
                            visible: message.fromMe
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
