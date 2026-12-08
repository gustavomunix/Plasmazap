// SPDX-License-Identifier: GPL-3.0-or-later
// One message bubble (Kaidan ChatMessage structure): tail-side alignment
// by `fromMe` with a real tail on the group's first bubble
// (`MessageBackground`, Kaidan tailBase/tailMask mask port), quoted strip,
// status ticks, date pill (Kaidan ChatInfo) and an overlaid reactions pill.
// Colours come from Theme roles only: own bubbles are the theme background
// tinted with `positiveTextColor`, others use `alternateBackgroundColor`.
// Right-click / press-and-hold opens the bubble menu.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

import "../elements" as Elements
import "media" as Media

Item {
    id: message

    // Carries the resolved sender name so the composer reply strip can
    // show "Replying to <sender>" (P1-5); the quoted id stays the caption
    // until the snippet lookup lands with its own lot.
    signal replyRequested(string msgId, string senderName)
    signal editRequested(string msgId, string body)
    // TODO(backend): forward needs a chat picker; ChatPage redelivers it
    // for the lot that wires forward_message (backend handles the rest).
    signal forwardRequested(string msgId)
    signal starRequested(string msgId)
    signal deleteRequested(string msgId)
    signal reactRequested(string msgId, string emoji)
    signal revokeRequested(string msgId)
    // Task 11 transfers run behind these: tap the download affordance to
    // fetch, tap cached media to open the viewer / external app.
    // `caption` is the message body (empty for stickers/voice notes).
    signal mediaOpenRequested(string msgId, string kind, string mediaId, string mediaUrl, string caption)
    signal mediaDownloadRequested(string mediaId)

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

    // Guarded sender name: the senderName role reads as undefined until the
    // backend provides it.
    readonly property string senderDisplay: (message.model.senderName ?? "") !== "" ? message.model.senderName : message.sender
    // Whether the open chat is a group (set by ChatPage): only group
    // threads show the sender picture beside the bubble.
    property bool isGroupChat: false
    // Cached picture of the sender (`file://` URL, "") from the Task 5
    // message `avatarUrl` role; "" until the backend provides it.
    readonly property string senderAvatarUrl: message.model.avatarUrl ?? ""
    // Message-ops roles (Task 19): edited/revoked/starred markers, the
    // aggregated reaction pills, and the quoted sender/snippet; "" / false
    // / [] until the backend provides them.
    readonly property bool edited: message.model.edited ?? false
    readonly property bool revoked: message.model.revoked ?? false
    readonly property bool starred: message.model.starred ?? false
    readonly property var reactions: message.model.reactions ?? []
    readonly property string quotedSender: message.model.quotedSender ?? ""
    readonly property string quotedBody: message.model.quotedBody ?? message.quotedId
    // Media attachments from the Task 11 roles; "" / -1 / 0 until the
    // backend provides them.
    readonly property string mediaUrl: message.model.mediaUrl ?? ""
    readonly property string mediaThumbnail: message.model.thumbnail ?? ""
    readonly property int mediaProgress: message.model.mediaProgress ?? -1
    readonly property int mediaSize: message.model.mediaSize ?? 0
    readonly property int mediaDuration: message.model.mediaDuration ?? 0
    // Kinds with a media branch below (Task 11 translate kinds).
    readonly property bool hasMedia: ["image", "video", "audio", "document", "sticker"].indexOf(message.kind) !== -1

    property bool showDateHeader: false
    property string dateLabel: ""
    // First bubble of a sender run (Kaidan ChatMessage.isGroupBegin, set by
    // ChatPage from the neighbouring row); sharpens the tail-side corner.
    property bool groupBegin: true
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

    MessageContextMenu {
        id: bubbleMenu
        msgId: message.msgId
        body: message.body
        fromMe: message.fromMe
        starred: message.starred
        onReplyRequested: (id) => message.replyRequested(id, message.senderDisplay)
        onEditRequested: (id, text) => message.editRequested(id, text)
        onReactRequested: (id, emoji) => message.reactRequested(id, emoji)
        onForwardRequested: (id) => message.forwardRequested(id)
        onStarRequested: (id) => message.starRequested(id)
        onRevokeRequested: (id) => message.revokeRequested(id)
        onDeleteRequested: (id) => message.deleteRequested(id)
    }

    ColumnLayout {
        id: column
        width: parent.width
        spacing: Kirigami.Units.smallSpacing

        // Extra air between sender runs; ListView spacing stays tight so
        // bubbles of one run sit close together.
        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: message.groupBegin ? Kirigami.Units.largeSpacing / 2 : 0
            visible: message.groupBegin
        }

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

            // Group sender picture (Kaidan ChatMessage avatar idiom): the
            // sender's cached picture on the first bubble of their run;
            // later bubbles keep a same-size spacer so text stays aligned.
            // Own messages and 1:1 chats never show it.
            Elements.Avatar {
                Layout.alignment: Qt.AlignTop
                Layout.preferredWidth: Kirigami.Units.gridUnit * 1.5
                Layout.preferredHeight: Kirigami.Units.gridUnit * 1.5
                avatarUrl: message.senderAvatarUrl
                displayName: message.senderDisplay
                visible: !message.fromMe && message.isGroupChat && message.groupBegin
            }
            Item {
                Layout.preferredWidth: Kirigami.Units.gridUnit * 1.5
                visible: !message.fromMe && message.isGroupChat && !message.groupBegin
            }

            Item {
                id: bubble
                Layout.preferredWidth: Math.min(bubbleContent.implicitWidth + Kirigami.Units.largeSpacing * 2 + tailBackground.tailSize, message.width * 0.7)
                Layout.preferredHeight: bubbleContent.implicitHeight + Kirigami.Units.largeSpacing
                opacity: message.locked ? 0.6 : 1.0

                // Real Kaidan tail: the main rect stays inset by `tailSize`
                // on the sender side and the mask cuts the tail there on the
                // group's first bubble (`showTail`).
                Elements.MessageBackground {
                    id: tailBackground
                    anchors.fill: parent
                    isOwn: message.fromMe
                    showTail: message.groupBegin
                }

                MouseArea {
                    anchors.fill: parent
                    acceptedButtons: Qt.RightButton
                    onClicked: (mouse) => {
                        if (mouse.button === Qt.RightButton)
                            bubbleMenu.popup();
                    }
                    onPressAndHold: bubbleMenu.popup()
                }

                ColumnLayout {
                    id: bubbleContent
                    anchors.fill: parent
                    anchors.leftMargin: Kirigami.Units.largeSpacing + (message.fromMe ? 0 : tailBackground.tailSize)
                    anchors.rightMargin: Kirigami.Units.largeSpacing + (message.fromMe ? tailBackground.tailSize : 0)
                    anchors.topMargin: Kirigami.Units.largeSpacing
                    anchors.bottomMargin: Kirigami.Units.largeSpacing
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
                        quotedSender: message.quotedSender
                        quotedBody: message.quotedBody
                        visible: message.quotedId !== "" && !message.locked
                    }

                    // Media branch (P2-4): one Kaidan-style bubble per
                    // kind; the body doubles as caption / file name.
                    Media.ImageContent {
                        Layout.fillWidth: true
                        visible: !message.locked && message.kind === "image"
                        mediaUrl: message.mediaUrl
                        thumbnail: message.mediaThumbnail
                        mediaProgress: message.mediaProgress
                        caption: message.body
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onOpenRequested: message.mediaOpenRequested(message.msgId, message.kind, message.mediaId, message.mediaUrl, message.body)
                    }

                    Media.VideoContent {
                        Layout.fillWidth: true
                        visible: !message.locked && message.kind === "video"
                        mediaUrl: message.mediaUrl
                        thumbnail: message.mediaThumbnail
                        mediaProgress: message.mediaProgress
                        mediaDuration: message.mediaDuration
                        caption: message.body
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onOpenRequested: message.mediaOpenRequested(message.msgId, message.kind, message.mediaId, message.mediaUrl, message.body)
                    }

                    Media.AudioContent {
                        Layout.fillWidth: true
                        visible: !message.locked && message.kind === "audio"
                        mediaUrl: message.mediaUrl
                        mediaProgress: message.mediaProgress
                        mediaDuration: message.mediaDuration
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                    }

                    Media.FileContent {
                        Layout.fillWidth: true
                        visible: !message.locked && message.kind === "document"
                        fileName: message.body
                        mediaSize: message.mediaSize
                        mediaProgress: message.mediaProgress
                        cached: message.mediaUrl !== ""
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onOpenRequested: message.mediaOpenRequested(message.msgId, message.kind, message.mediaId, message.mediaUrl, message.body)
                    }

                    Media.StickerContent {
                        visible: !message.locked && message.kind === "sticker"
                        mediaUrl: message.mediaUrl
                        thumbnail: message.mediaThumbnail
                        mediaProgress: message.mediaProgress
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onOpenRequested: message.mediaOpenRequested(message.msgId, message.kind, message.mediaId, message.mediaUrl, message.body)
                    }

                    QQC2.Label {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        visible: {
                            if (message.locked || message.kind === "revoked")
                                return true;
                            // Image/video/document/sticker branches render
                            // the body themselves (caption / file name).
                            if (message.hasMedia && message.kind !== "audio")
                                return false;
                            if (message.kind === "audio")
                                return message.body !== "";
                            return true;
                        }
                        text: {
                            if (message.locked)
                                return i18nc("@info", "Unlock to view this message");
                            if (message.kind === "revoked" || message.revoked)
                                return i18nc("@info", "This message was deleted");
                            if (message.kind === "text" || message.body !== "")
                                return message.body;
                            return i18nc("@info", "(unsupported message — update to view)");
                        }
                    }

                    RowLayout {
                        Layout.alignment: Qt.AlignRight
                        spacing: Kirigami.Units.smallSpacing

                        // Starred marker (Breeze `rating` emblem, verified in
                        // emblems/22) before the time.
                        Kirigami.Icon {
                            Layout.preferredWidth: Kirigami.Units.iconSizes.small
                            Layout.preferredHeight: Kirigami.Units.iconSizes.small
                            source: "rating"
                            visible: message.starred && !message.locked
                            Accessible.name: i18nc("@info:accessibility", "Starred message")
                        }

                        QQC2.Label {
                            color: Kirigami.Theme.disabledTextColor
                            font: Kirigami.Theme.smallFont
                            text: Qt.formatTime(new Date(message.ts * 1000), Qt.SystemLocaleShortDate)
                        }

                        // Edited marker (Kaidan MetaInfo edited idiom).
                        QQC2.Label {
                            visible: message.edited && !message.locked
                            color: Kirigami.Theme.disabledTextColor
                            font: Kirigami.Theme.smallFont
                            text: i18nc("@info", "(edited)")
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
                }

                // Reactions ride the bubble's bottom edge, WA-style.
                Rectangle {
                    anchors.top: parent.bottom
                    anchors.topMargin: -height / 2
                    anchors.right: parent.right
                    anchors.rightMargin: Kirigami.Units.largeSpacing
                    visible: message.reactions.length > 0
                    radius: height / 2
                    color: Kirigami.Theme.backgroundColor
                    border.color: Kirigami.Theme.disabledTextColor
                    implicitWidth: reactionRow.implicitWidth + Kirigami.Units.smallSpacing * 2
                    implicitHeight: reactionRow.implicitHeight + Kirigami.Units.smallSpacing

                    RowLayout {
                        id: reactionRow
                        anchors.centerIn: parent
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
