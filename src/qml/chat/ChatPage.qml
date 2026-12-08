// SPDX-FileCopyrightText: 2017 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2017 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2018 Ilya Bizyaev <bizyaev@zoho.com>
// SPDX-FileCopyrightText: 2019 Xavier <xavi@delape.net>
// SPDX-FileCopyrightText: 2019 Robert Maerkisch <zatrox@kaidan.im>
// SPDX-FileCopyrightText: 2019 Filipe Azevedo <pasnox@gmail.com>
// SPDX-FileCopyrightText: 2019 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: 2019 Yury Gubich <blue@macaw.me>
// SPDX-FileCopyrightText: 2022 Mathis Brüchert <mbb@kaidan.im>
// SPDX-FileCopyrightText: 2022 Tibor Csötönyi <work@taibsu.de>
// SPDX-FileCopyrightText: 2023 Bhavy Airi <airiraghav@gmail.com>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Conversation column (Kaidan ChatPage structure): avatar/name/presence
// header with call actions, end-to-end notice card, date pills, quoted
// replies, delivery ticks, jump-to-bottom with count, composer with
// reply/edit bar, and a locked-chat gate. Kaidan's C++ ChatController/
// MessageModel do not exist here: `timelineModel` is our MessageModel.
// Locked chats stay unloadable in the model (`MessageState` refuses); the
// gate renders the blur plus an unlock action.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

Kirigami.ScrollablePage {
    id: page

    signal sendRequested(string chatJid, string body)
    // P2-4 media plumbing (Task 11 commands run behind these; the send
    // lot routes them to the backend, like sendRequested above).
    signal mediaOpenRequested(string chatJid, string msgId, string kind, string mediaId, string mediaUrl, string caption)
    signal mediaDownloadRequested(string chatJid, string mediaId)
    signal mediaSendRequested(string chatJid, string kind, string fileUrl)
    // TODO(backend): forward/star/delete and the E2EE "learn more" page
    // have no facade yet; these stay unwired until their lot lands.
    signal forwardRequested(string chatJid, string msgId)
    signal starRequested(string chatJid, string msgId)
    signal deleteRequested(string chatJid, string msgId)
    signal e2eeInfoRequested(string chatJid)
    // TODO(info-drawers): open the contact/group info drawer once its lot
    // lands; unwired like forward/star/delete above.
    signal infoRequested(string chatJid)

    // Marker for the ready shell's narrow/wide adaptation (Kaidan
    // showProperPageForNarrorWindow idiom): true while this page is on top.
    property bool isChatPage: true

    property string chatJid: ""
    property string chatName: ""
    // Cached picture of the open chat (`file://` URL, "") and whether it
    // is a group: set by ReadyPage.openChat from the row's `avatarUrl`.
    property string chatAvatarUrl: ""
    property bool chatIsGroup: false
    property bool peerTyping: false
    // Presence line under the name when the backend provides it
    // ("Online", "last seen …"); empty hides the subtitle.
    property bool peerOnline: false
    property string presenceText: ""

    readonly property string subtitleText: page.peerTyping ? i18nc("@info", "typing…") : (page.peerOnline ? i18nc("@info", "Online") : page.presenceText)

    title: page.chatName !== "" ? page.chatName : i18nc("@title", "Chat")

    // Tiled timeline backdrop (Kaidan ImageBackground).
    background: Elements.ImageBackground {}

    // First-seen row per day drives the date pills. Model resets (openChat)
    // clear it; delegates are created in row order on first fill.
    property var _firstIndexForDay: ({})
    // Sender/side/day recorded per row so group begin/end (Kaidan
    // ChatMessage.isGroupBegin/isGroupEnd) is computed in QML/JS by
    // comparing with the neighbouring row; the model exposes no such roles.
    property var _rowInfo: ({})

    function dayKey(ts) {
        return Qt.formatDate(new Date(ts * 1000), Qt.locale(), "yyyy-MM-dd");
    }

    function isDayBreak(index, ts) {
        const key = page.dayKey(ts);
        if (page._firstIndexForDay[key] === undefined) {
            page._firstIndexForDay[key] = index;
            return true;
        }
        return page._firstIndexForDay[key] === index;
    }

    // WA-style day labels: Today / Yesterday / weekday / full date.
    function dayLabel(ts) {
        const day = new Date(ts * 1000);
        const midnight = new Date();
        midnight.setHours(0, 0, 0, 0);
        const dayMidnight = new Date(day);
        dayMidnight.setHours(0, 0, 0, 0);
        const diff = Math.round((midnight - dayMidnight) / 86400000);
        if (diff <= 0)
            return i18nc("@info", "Today");
        if (diff === 1)
            return i18nc("@info", "Yesterday");
        if (diff < 7)
            return Qt.formatDate(day, Qt.locale(), "dddd");
        return Qt.formatDate(day, Qt.SystemLocaleLongDate);
    }

    function resetDays() {
        page._firstIndexForDay = ({});
        page._rowInfo = ({});
    }

    // True when this row starts a new visual group: a day break, a sender
    // (or side) change, or no recorded neighbour (out-of-order creation).
    function isGroupBegin(index, sender, fromMe, ts) {
        const day = page.dayKey(ts);
        page._rowInfo[index] = {
            sender: sender,
            fromMe: fromMe,
            day: day
        };
        const prev = page._rowInfo[index - 1];
        if (prev === undefined)
            return true;
        return prev.day !== day || prev.sender !== sender || prev.fromMe !== fromMe;
    }

    // Padded header row (Kaidan SearchBarPage toolbar idiom): avatar + name
    // are ONE hoverable button opening the chat details, with an ElideMiddle
    // heading; voice, video and search actions sit at the right edge before
    // the overflow menu. The old Layout.* margins were dead (a page header
    // is not in a layout), so the avatar touched the header edges; real
    // Control padding gives every side breathing room.
    header: QQC2.Control {
        topPadding: Kirigami.Units.smallSpacing
        bottomPadding: Kirigami.Units.smallSpacing
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            // Kaidan avatarActionButton idiom: avatar + name are ONE hoverable
            // button opening the chat details, with opacity feedback, an
            // ElideMiddle heading and the tightening negative top margin.
            QQC2.AbstractButton {
                id: avatarActionButton
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.topMargin: -Kirigami.Units.mediumSpacing
                Layout.leftMargin: -Kirigami.Units.smallSpacing
                hoverEnabled: true
                Accessible.name: page.chatName !== "" ? i18nc("@info:accessibility", "Open details for %1", page.chatName) : i18nc("@info:accessibility", "Open chat details")
                onClicked: page.infoRequested(page.chatJid)

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    Elements.Avatar {
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                        avatarUrl: page.chatAvatarUrl
                        displayName: page.chatName
                        isGroup: page.chatIsGroup
                        opacity: avatarActionButton.hovered ? 0.7 : 1

                        Behavior on opacity {
                            NumberAnimation {}
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0

                        Kirigami.Heading {
                            Layout.fillWidth: true
                            level: 2
                            elide: Text.ElideMiddle
                            text: page.chatName !== "" ? page.chatName : i18nc("@info", "Chat")
                            opacity: avatarActionButton.hovered ? 0.7 : 1

                            Behavior on opacity {
                                NumberAnimation {}
                            }
                        }

                        QQC2.Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            font: Kirigami.Theme.smallFont
                            color: (page.peerTyping || page.peerOnline) ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.disabledTextColor
                            text: page.subtitleText
                            visible: page.subtitleText !== ""
                        }
                    }
                }
            }

            // TODO(backend): voice/video calls need the voip facade; the
            // buttons stay disabled with an explanatory tooltip until then.
            QQC2.ToolButton {
                icon.name: "call-start"
                text: i18nc("@action:button", "Voice call")
                display: QQC2.AbstractButton.IconOnly
                enabled: false
                Accessible.name: i18nc("@info:accessibility", "Voice call (not yet supported)")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Voice calls are not yet supported")
                QQC2.ToolTip.visible: hovered
            }

            QQC2.ToolButton {
                icon.name: "camera-video"
                text: i18nc("@action:button", "Video call")
                display: QQC2.AbstractButton.IconOnly
                enabled: false
                Accessible.name: i18nc("@info:accessibility", "Video call (not yet supported)")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Video calls are not yet supported")
                QQC2.ToolTip.visible: hovered
            }

            // TODO(backend): in-chat search has no backend support; the
            // button stays disabled with an explanatory tooltip until then.
            QQC2.ToolButton {
                icon.name: "system-search"
                text: i18nc("@action:button", "Search in conversation")
                display: QQC2.AbstractButton.IconOnly
                enabled: false
                Accessible.name: i18nc("@info:accessibility", "Search in conversation (not yet supported)")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Searching in conversations is not yet supported")
                QQC2.ToolTip.visible: hovered
            }

            QQC2.ToolButton {
                id: headerMenuButton
                icon.name: "overflow-menu"
                text: i18nc("@action:button", "Conversation options")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Conversation options")
                onClicked: headerMenu.popup(headerMenuButton, 0, headerMenuButton.height)

                QQC2.Menu {
                    id: headerMenu
                    // TODO(backend/info-drawers): every entry below awaits its
                    // target (contact/group info, media overview, in-chat
                    // search, mute, clear-chat); disabled until those land.
                    QQC2.MenuItem {
                        icon.name: "user"
                        text: i18nc("@action:button", "View contact")
                        enabled: false
                    }
                    QQC2.MenuItem {
                        icon.name: "image-x-generic"
                        text: i18nc("@action:button", "Media, links and docs")
                        enabled: false
                    }
                    QQC2.MenuItem {
                        icon.name: "system-search"
                        text: i18nc("@action:button", "Search")
                        enabled: false
                    }
                    QQC2.MenuItem {
                        icon.name: "audio-volume-muted"
                        text: i18nc("@action:button", "Mute notifications")
                        enabled: false
                    }
                    QQC2.MenuSeparator {}
                    QQC2.MenuItem {
                        icon.name: "edit-delete"
                        text: i18nc("@action:button", "Clear chat")
                        enabled: false
                    }
                }
            }
        }
    }

    MessageModel {
        id: timelineModel
    }

    // Newest-first model (index 0 = newest) shown Kaidan-style: index 0
    // at the visual bottom, so the chat opens at the newest message.
    function openNewest() {
        page._newBelow = 0;
        page._readBaseline = 0;
        if (page.chatJid !== "")
            timelineModel.openChat(page.chatJid);
        // The model reset returns the view to the beginning (index 0);
        // re-assert after layout so a kept position can never strand us
        // mid-history (Kaidan positionViewAtLatestMessage idiom).
        Qt.callLater(() => timeline.positionViewAtBeginning());
    }

    onChatJidChanged: {
        page.resetDays();
        page.openNewest();
    }

    Component.onCompleted: {
        if (page.chatJid !== "")
            page.openNewest();
    }

    ListView {
        id: timeline
        model: timelineModel
        // Tight inside sender runs; MessageDelegate adds air on groupBegin.
        spacing: Kirigami.Units.smallSpacing / 2
        verticalLayoutDirection: ListView.BottomToTop

        // End-to-end notice scrolls with the oldest messages (footer lands
        // at the top end under BottomToTop; a header would sit below the
        // newest message).
        footer: Elements.SystemNotice {
            width: timeline.width
            iconName: "object-locked"
            highlighted: true
            text: i18nc("@info", "Messages are end-to-end encrypted. No one outside of this chat can read them. <a href=\"e2ee\">Click to learn more.</a>")
            onLinkActivated: (link) => page.e2eeInfoRequested(page.chatJid)
        }

        footerPositioning: ListView.InlineFooter

        delegate: MessageDelegate {
            width: timeline.width
            locked: timelineModel.locked
            isGroupChat: page.chatIsGroup
            showDateHeader: page.isDayBreak(index, ts)
            dateLabel: page.dayLabel(ts)
            groupBegin: page.isGroupBegin(index, sender, fromMe, ts)
            onReplyRequested: (msgId, senderName) => {
                composer.replyToBody = msgId;
                composer.replyToSender = senderName;
            }
            onEditRequested: (msgId, body) => composer.editingBody = body
            onForwardRequested: (msgId) => page.forwardRequested(page.chatJid, msgId)
            onStarRequested: (msgId) => page.starRequested(page.chatJid, msgId)
            onDeleteRequested: (msgId) => page.deleteRequested(page.chatJid, msgId)
            onMediaDownloadRequested: (mediaId) => {
                page.mediaDownloadRequested(page.chatJid, mediaId);
            }
            onMediaOpenRequested: (msgId, kind, mediaId, mediaUrl, caption) => {
                page.mediaOpenRequested(page.chatJid, msgId, kind, mediaId, mediaUrl, caption);
                if (kind === "image" || kind === "sticker") {
                    mediaViewer.imageUrl = mediaUrl;
                    mediaViewer.videoUrl = "";
                    mediaViewer.caption = caption;
                    mediaViewer.visible = true;
                } else if (kind === "video") {
                    mediaViewer.imageUrl = "";
                    mediaViewer.videoUrl = mediaUrl;
                    mediaViewer.caption = caption;
                    mediaViewer.visible = true;
                } else {
                    Qt.openUrlExternally(mediaUrl);
                }
            }
        }

        // Under BottomToTop the newest message sits at the visual bottom,
        // which is the view's end: atYEnd means "at newest" (verified with
        // a 200-row probe), so the pill bookkeeping below is unchanged.
        onAtYEndChanged: {
            if (atYEnd) {
                page._newBelow = 0;
                page._readBaseline = timeline.count;
            } else {
                page._readBaseline = Math.min(page._readBaseline, timeline.count);
            }
        }

        // Scrolling up reaches the oldest held row (the view's beginning):
        // page in the next window. Appending at the end keeps the viewport
        // stable, so the reading position is preserved.
        onAtYBeginningChanged: {
            if (atYBeginning && timelineModel.hasMore && timeline.contentHeight > timeline.height)
                timelineModel.loadOlder();
        }

        onCountChanged: {
            if (!timeline.atYEnd && timeline.count > page._readBaseline)
                page._newBelow = timeline.count - page._readBaseline;
            // A short window that cannot fill the viewport would strand
            // hasMore with nothing to scroll: keep paging until it fills.
            if (timeline.atYBeginning && timelineModel.hasMore && timeline.contentHeight <= timeline.height)
                timelineModel.loadOlder();
        }

        // Jump-to-bottom pill, centred (Kaidan ChatInfo + MessageCounter
        // idiom): pending count plus a go-down affordance.
        QQC2.ItemDelegate {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Kirigami.Units.largeSpacing
            icon.name: "go-down-symbolic"
            text: page._newBelow > 0 ? i18nc("@info", "%1 new messages", page._newBelow) : i18nc("@action:button", "Jump to latest")
            Accessible.name: i18nc("@action:button", "Jump to latest messages")
            visible: !timeline.atYEnd && timeline.count > 0
            onClicked: timeline.positionViewAtBeginning()
        }
    }

    property int _newBelow: 0
    property int _readBaseline: 0

    // Locked-chat gate: the model withholds rows until `unlockChat`.
    Rectangle {
        anchors.fill: parent
        color: Kirigami.Theme.backgroundColor
        opacity: 0.72
        visible: timelineModel.locked
    }
    ColumnLayout {
        anchors.centerIn: parent
        spacing: Kirigami.Units.largeSpacing
        visible: timelineModel.locked

        Kirigami.Icon {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 3
            Layout.preferredHeight: Kirigami.Units.gridUnit * 3
            source: "object-locked"
        }

        QQC2.Label {
            Layout.alignment: Qt.AlignHCenter
            text: i18nc("@info", "This chat is locked")
        }

        QQC2.Button {
            Layout.alignment: Qt.AlignHCenter
            icon.name: "object-unlocked"
            text: i18nc("@action:button", "Unlock chat")
            Accessible.name: i18nc("@action:button", "Unlock this chat for this session")
            onClicked: timelineModel.unlockChat(page.chatJid)
        }
    }

    footer: Composer {
        id: composer
        width: parent.width
        enabled: !timelineModel.locked
        onSendRequested: (body) => page.sendRequested(page.chatJid, body)
        onFileChosen: (kind, fileUrl) => page.mediaSendRequested(page.chatJid, kind, fileUrl)
        onPreviewDismissed: {
            composer.replyToBody = "";
            composer.replyToSender = "";
            composer.editingBody = "";
        }
    }

    // Full-screen media viewer overlay (P2-4).
    MediaViewer {
        id: mediaViewer
        anchors.fill: parent
        z: 10
        onClosed: {
            visible = false;
            imageUrl = "";
            videoUrl = "";
            caption = "";
        }
    }
}
