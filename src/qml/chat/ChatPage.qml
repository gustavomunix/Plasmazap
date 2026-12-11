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

    signal sendRequested(string chatJid, string body, string quotedId)
    // P2-4 media plumbing: this page routes them to the MessageModel
    // invokables below (downloadMedia/sendMedia, M-C1); the signals
    // stay for outside observers.
    signal mediaOpenRequested(string chatJid, string msgId, string kind, string mediaId, string mediaUrl, string caption)
    signal mediaDownloadRequested(string chatJid, string mediaId)
    signal mediaSendRequested(string chatJid, string kind, string fileUrl)
    // Forward routes through the picker below (M-I15); the signal
    // stays for outside observers. Star/delete/react/revoke/edit drive
    // the MessageModel invokables directly.
    signal forwardRequested(string chatJid, string msgId)
    signal e2eeInfoRequested(string chatJid)
    // T54: contact-card tap asks the shell to open that chat.
    signal contactCardOpenRequested(string jid)
    // TODO(info-drawers): open the contact/group info drawer once its lot
    // lands; unwired like forward/star/delete above.
    signal infoRequested(string chatJid)

    // Marker for the ready shell's narrow/wide adaptation (Kaidan
    // showProperPageForNarrorWindow idiom): true while this page is on top.
    property bool isChatPage: true

    property string chatJid: ""
    property string chatName: ""
    // Row's pending count at open time, set by ReadyPage.openChat from the
    // row's `unreadCount` role (Task 17): the timeline positions at the
    // first unread and the jump-to-latest button badges this count.
    property int unreadCount: 0
    // Cached picture of the open chat (`file://` URL, "") and whether it
    // is a group: set by ReadyPage.openChat from the row's `avatarUrl`.
    property string chatAvatarUrl: ""
    property bool chatIsGroup: false
    // T41 restante: stored participant count for the group header
    // subtitle ("N members"), resolved by ReadyPage.openChat from
    // contactInfo's participantCount; 0 on 1:1 chats.
    property int chatParticipantCount: 0
    // Presence line under the name, live from the model (T41):
    // `peer_online`/`peer_last_seen` are fed by PresenceChanged for
    // the open chat; typing comes from `peer_typing` (snake_case prop;
    // SubscribePresence fires on openChat, M-I6).
    property bool peerOnline: false
    property string presenceText: ""

    // T41 restante: groups show "N members" under the name (typing
    // still outranks it); 1:1 keeps Online/last-seen.
    readonly property string subtitleText: timelineModel.peer_typing ? page.loc("typing…") : (page.peerOnline ? page.loc("Online") : (page.chatIsGroup && page.chatParticipantCount > 0 ? (typeof i18ncp === "function" ? i18ncp("@info", "%1 member", "%1 members", page.chatParticipantCount) : page.loc("%1 members", page.chatParticipantCount)) : page.presenceText))

    title: page.chatName !== "" ? page.chatName : i18nc("@title", "Chat")

    // Tiled timeline backdrop (Kaidan ImageBackground).
    background: Elements.ImageBackground {}

    // Date pills and sender grouping bind the model's `dayBreak` /
    // `groupBegin` roles directly (M-I21): the previous side-effectful
    // QML computation mutated maps during binding and never recomputed
    // for pooled (`reuseItems`) delegates.

    // T41: guarded i18n (bare qmltestrunner has no ki18n context, so
    // the fallback keeps the English text instead of throwing).
    function loc(fmt, arg) {
        if (typeof i18nc === "function")
            return arg === undefined ? i18nc("@info", fmt) : i18nc("@info", fmt, arg);
        return arg === undefined ? fmt : fmt.replace("%1", arg);
    }

    // "last seen today 09:41" / yesterday / weekday / full date.
    function formatLastSeen(tsSecs) {
        if (!tsSecs || tsSecs <= 0)
            return "";
        const day = new Date(tsSecs * 1000);
        const time = Qt.formatTime(day, Qt.LocaleShortFormat);
        const midnight = new Date(); midnight.setHours(0, 0, 0, 0);
        const dayMidnight = new Date(day); dayMidnight.setHours(0, 0, 0, 0);
        const diff = Math.round((midnight - dayMidnight) / 86400000);
        if (diff <= 0)
            return page.loc("last seen today %1", time);
        if (diff === 1)
            return page.loc("last seen yesterday %1", time);
        const stamp = diff < 7 ? Qt.formatDate(day, "dddd") + " " + time : Qt.formatDate(day, Qt.SystemLocaleShortDate) + " " + time;
        return page.loc("last seen %1", stamp);
    }

    // T44 typing label from the bridge summary (names/kind/count):
    // 1:1 short verb; groups name up to two typists + "+N" overflow.
    function typingLabelText() {
        const kind = timelineModel.typing_kind ?? "";
        const recording = kind === "recording";
        const verb = recording ? page.loc("recording audio") : page.loc("typing");
        const namesRaw = timelineModel.typing_names ?? "";
        const count = timelineModel.typing_count ?? 0;
        if (!page.chatIsGroup || count <= 1 || namesRaw === "")
            return verb + "…";
        const names = namesRaw.split(", ").filter(n => n !== "");
        let shown = names.slice(0, 2).join(", ");
        if (count > 2)
            shown += " +" + (count - 2);
        const plural = count > 1 ? page.loc("are") : page.loc("is");
        return shown + " " + plural + " " + verb + "…";
    }

    // T56 correction: a jump that paging could not resolve is shown
    // honestly instead of a silent -1.
    property bool jumpNotFound: false

    // T44 jump-to-message by id (bridge pages older history until
    // the id loads or history is exhausted).
    function jumpToMessage(msgId) {
        if (typeof timelineModel.jumpToId !== "function")
            return -1;
        const idx = timelineModel.jumpToId(msgId);
        if (idx >= 0) {
            page.jumpNotFound = false;
            timeline.positionViewAtIndex(idx, ListView.Center);
        } else if (msgId !== "") {
            page.jumpNotFound = true;
        }
        return idx;
    }

    // T46 remainder: display-name resolution for detail/guest
    // sheets (contactInfo JSON, JID user-part fallback).
    function displayNameForJid(jid) {
        if (typeof chatListModel.contactInfo === "function") {
            try {
                const info = JSON.parse(chatListModel.contactInfo(jid) || "null");
                if (info && info.displayName && info.displayName !== jid)
                    return info.displayName;
            } catch (e) {}
        }
        const at = String(jid).indexOf("@");
        return at > 0 ? String(jid).slice(0, at) : String(jid);
    }

    property var _reactionRows: []

    function openReactionDetail(msgId) {
        let rows = [];
        if (typeof timelineModel.reactionDetail === "function") {
            try {
                rows = JSON.parse(timelineModel.reactionDetail(page.chatJid, msgId) || "[]");
            } catch (e) {
                rows = [];
            }
        }
        page._reactionRows = rows.map(r => ({
            "name": page.displayNameForJid(r.reactor ?? ""),
            "emoji": r.emoji ?? ""
        }));
        reactionDetailDialog.open();
    }

    property var _guestRows: []

    function openGuestList(eventMsgId) {
        let rows = [];
        if (typeof timelineModel.eventGuests === "function") {
            try {
                rows = JSON.parse(timelineModel.eventGuests(page.chatJid, eventMsgId) || "[]");
            } catch (e) {
                rows = [];
            }
        }
        page._guestRows = rows.map(r => ({
            "name": page.displayNameForJid(r.participant ?? ""),
            "response": r.response ?? ""
        }));
        guestListDialog.open();
    }

    // T49: destructive message ops ask first (named consequence).
    property string _pendingDeleteMsgId: ""
    property bool _pendingDeleteEveryone: false

    function askDeleteConfirmation(msgId, everyone) {
        page._pendingDeleteMsgId = msgId;
        page._pendingDeleteEveryone = everyone;
        deleteConfirmDialog.open();
    }

    function confirmDeleteMessage() {
        const id = page._pendingDeleteMsgId;
        const everyone = page._pendingDeleteEveryone;
        page._pendingDeleteMsgId = "";
        deleteConfirmDialog.close();
        if (id === "")
            return;
        if (everyone)
            timelineModel.revokeMessage(page.chatJid, id);
        else
            timelineModel.deleteMessageForMe(page.chatJid, id);
    }

    // T42 restante: in-conversation search (Ctrl+F / header button).
    // The bridge FTS query returns matching ids scoped to this chat;
    // next/prev cycle through them via jumpToMessage. Matches are
    // re-run on every keystroke (FTS is cheap and local).
    property bool inChatSearchVisible: false
    property var _inChatSearchMatches: []
    property int inChatSearchIndex: -1
    readonly property int inChatSearchMatchCount: page._inChatSearchMatches.length

    function toggleInChatSearch() {
        page.inChatSearchVisible = !page.inChatSearchVisible;
        if (page.inChatSearchVisible) {
            inChatSearchField.forceActiveFocus();
            inChatSearchField.selectAll();
        } else {
            page._inChatSearchMatches = [];
            page.inChatSearchIndex = -1;
        }
    }

    function runInChatSearch() {
        const query = inChatSearchField.text.trim();
        if (query === "" || page.chatJid === "" || typeof timelineModel.searchInChat !== "function") {
            page._inChatSearchMatches = [];
            page.inChatSearchIndex = -1;
            return;
        }
        let ids = [];
        try {
            ids = JSON.parse(timelineModel.searchInChat(page.chatJid, query) || "[]");
        } catch (e) {
            ids = [];
        }
        page._inChatSearchMatches = ids;
        page.inChatSearchIndex = ids.length > 0 ? 0 : -1;
        page.jumpToCurrentMatch();
    }

    function jumpToCurrentMatch() {
        if (page.inChatSearchIndex >= 0 && page.inChatSearchIndex < page._inChatSearchMatches.length)
            page.jumpToMessage(page._inChatSearchMatches[page.inChatSearchIndex]);
    }

    function inChatSearchNext() {
        if (page._inChatSearchMatches.length === 0)
            return;
        page.inChatSearchIndex = (page.inChatSearchIndex + 1) % page._inChatSearchMatches.length;
        page.jumpToCurrentMatch();
    }

    function inChatSearchPrev() {
        if (page._inChatSearchMatches.length === 0)
            return;
        const count = page._inChatSearchMatches.length;
        page.inChatSearchIndex = (page.inChatSearchIndex - 1 + count) % count;
        page.jumpToCurrentMatch();
    }

    function inChatSearchStatusText() {
        if (page.inChatSearchMatchCount === 0)
            return inChatSearchField.text.trim() !== "" ? i18nc("@info", "No results") : "";
        return (page.inChatSearchIndex + 1) + " / " + page.inChatSearchMatchCount;
    }

    // T47: locate a bubble's AudioContent by media id (coordinator).
    function findAudioByMediaId(mediaId) {
        let found = null;
        const walk = (item) => {
            if (!item || found)
                return;
            if (item.mediaId === mediaId && typeof item.pausePlayback === "function"
                && item.playToggle !== undefined) {
                found = item;
                return;
            }
            let kids = (item.children || []).concat(item.data || []);
            if (item.contentItem) kids.push(item.contentItem);
            for (let i = 0; i < kids.length; i++)
                walk(kids[i]);
        };
        walk(timeline);
        return found;
    }

    // T48: drag-drop joins picker/paste in the composer's unified
    // send-confirmation dialog (nothing sends before Confirm).
    function dropUrl(url) {
        if (typeof composer.offerAttachment === "function")
            composer.offerAttachment(typeof composer.kindForUrl === "function" ? composer.kindForUrl(url) : "file", url);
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

        // Opaque page fill (Kaidan SearchBarPage idiom): without it the
        // avatar sits on the tiled timeline backdrop. Separator under it.
        background: Rectangle {
            color: Kirigami.Theme.backgroundColor
            Kirigami.Separator {
                anchors {
                    left: parent.left
                    right: parent.right
                    bottom: parent.bottom
                }
            }
        }

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

            // Kaidan avatarActionButton idiom: avatar + name are ONE hoverable
            // button opening the chat details, with opacity feedback, an
            // ElideMiddle heading and the tightening negative top margin.
            QQC2.AbstractButton {
                id: avatarActionButton
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.leftMargin: -Kirigami.Units.smallSpacing
                hoverEnabled: true
                Accessible.name: page.chatName !== "" ? i18nc("@info:accessibility", "Open details for %1", page.chatName) : i18nc("@info:accessibility", "Open chat details")
                onClicked: page.infoRequested(page.chatJid)

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    Elements.Avatar {
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                        Layout.maximumWidth: Kirigami.Units.gridUnit * 2.5
                        Layout.maximumHeight: Kirigami.Units.gridUnit * 2.5
                        Layout.alignment: Qt.AlignVCenter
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
                            color: (timelineModel.peer_typing || page.peerOnline) ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.disabledTextColor
                            text: page.subtitleText
                            visible: page.subtitleText !== ""
                        }
                    }
                }
            }

            // T57: voice/video calls route through the CallsModel
            // singleton (W9 bridge over the W6 voip facade). Camera
            // capture inside the call card stays honestly refused.
            QQC2.ToolButton {
                objectName: "voiceCallButton"
                icon.name: "call-start"
                text: i18nc("@action:button", "Voice call")
                display: QQC2.AbstractButton.IconOnly
                enabled: page.chatJid !== "" && typeof CallsModel !== "undefined"
                Accessible.name: i18nc("@info:accessibility", "Start voice call")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Voice call")
                QQC2.ToolTip.visible: hovered
                onClicked: CallsModel.placeCall(page.chatJid, false)
            }

            QQC2.ToolButton {
                objectName: "videoCallButton"
                icon.name: "camera-video"
                text: i18nc("@action:button", "Video call")
                display: QQC2.AbstractButton.IconOnly
                enabled: page.chatJid !== "" && typeof CallsModel !== "undefined"
                Accessible.name: i18nc("@info:accessibility", "Start video call")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Video call")
                QQC2.ToolTip.visible: hovered
                onClicked: CallsModel.placeCall(page.chatJid, true)
            }

            // T42 restante: in-conversation search (Ctrl+F / this
            // button) over the bridge FTS query; the bar itself sits
            // under the header row below.
            QQC2.ToolButton {
                icon.name: "system-search"
                text: i18nc("@action:button", "Search in conversation")
                display: QQC2.AbstractButton.IconOnly
                enabled: page.chatJid !== ""
                Accessible.name: i18nc("@info:accessibility", "Search in conversation")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Search in conversation (Ctrl+F)")
                QQC2.ToolTip.visible: hovered
                onClicked: page.toggleInChatSearch()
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
                    // Mute/Clear drive the own ChatListModel below (the
                    // invokables the chat-list context menu uses, M-I24).
                    // Media/search stay disabled (backlog). View contact
                    // opens the info page (F2b wiring + F2a payload).
                    QQC2.MenuItem {
                        icon.name: "user"
                        text: i18nc("@action:button", "View contact")
                        onTriggered: page.infoRequested(page.chatJid)
                    }
                    QQC2.MenuItem {
                        icon.name: "image-x-generic"
                        text: i18nc("@action:button", "Media, links and docs")
                        enabled: false
                    }
                    QQC2.MenuItem {
                        icon.name: "system-search"
                        text: i18nc("@action:button", "Search")
                        enabled: page.chatJid !== ""
                        onTriggered: page.toggleInChatSearch()
                    }
                    QQC2.MenuItem {
                        icon.name: "audio-volume-muted"
                        text: i18nc("@action:button", "Mute notifications")
                        enabled: page.chatJid !== ""
                        onTriggered: chatListModel.muteChat(page.chatJid, 0)
                    }
                    QQC2.MenuSeparator {}
                    QQC2.MenuItem {
                        icon.name: "edit-delete"
                        text: i18nc("@action:button", "Clear chat")
                        enabled: page.chatJid !== ""
                        onTriggered: chatListModel.clearChat(page.chatJid)
                    }
                }
            }
            }

            // T42 restante: in-conversation search bar (Ctrl+F).
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                visible: page.inChatSearchVisible

                QQC2.TextField {
                    id: inChatSearchField
                    objectName: "inChatSearchField"
                    Layout.fillWidth: true
                    placeholderText: i18nc("@info:placeholder", "Search in conversation")
                    Accessible.name: i18nc("@info:accessibility", "Search in conversation")
                    onTextChanged: page.runInChatSearch()
                    onAccepted: page.inChatSearchNext()
                    Keys.onEscapePressed: page.toggleInChatSearch()
                }

                QQC2.Label {
                    text: page.inChatSearchStatusText()
                    visible: text !== ""
                    color: Kirigami.Theme.disabledTextColor
                    Accessible.name: i18nc("@info:accessibility", "Search result position")
                }

                QQC2.ToolButton {
                    icon.name: "go-up"
                    text: i18nc("@action:button", "Previous result")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Previous search result")
                    onClicked: page.inChatSearchPrev()
                }

                QQC2.ToolButton {
                    icon.name: "go-down"
                    text: i18nc("@action:button", "Next result")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Next search result")
                    onClicked: page.inChatSearchNext()
                }

                QQC2.ToolButton {
                    icon.name: "dialog-close"
                    text: i18nc("@action:button", "Close search")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Close in-conversation search")
                    onClicked: page.toggleInChatSearch()
                }
            }

            // T56 correction: honest miss after paging exhausted.
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                visible: page.jumpNotFound

                Kirigami.Icon {
                    source: "dialog-warning-symbolic"
                    width: Kirigami.Units.iconSizes.smallMedium
                    height: Kirigami.Units.iconSizes.smallMedium
                }

                QQC2.Label {
                    objectName: "jumpNotFoundLabel"
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: i18nc("@info", "Message not found in the loaded history.")
                    color: Kirigami.Theme.disabledTextColor
                }

                QQC2.ToolButton {
                    icon.name: "dialog-close"
                    text: i18nc("@action:button", "Dismiss")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Dismiss missing-message notice")
                    onClicked: page.jumpNotFound = false
                }
            }
        }
    }

    MessageModel {
        id: timelineModel
        objectName: "timelineModel"
    }

    // T41 live presence: the bridge pushes online/last-seen for the
    // open chat; guarded bindings keep stub loads warning-free.
    Connections {
        target: timelineModel
        function onPeer_onlineChanged() {
            if (timelineModel.peer_online !== undefined)
                page.peerOnline = timelineModel.peer_online;
        }
        function onPeer_last_seenChanged() {
            if (timelineModel.peer_last_seen !== undefined)
                page.presenceText = page.formatLastSeen(timelineModel.peer_last_seen);
        }
    }

    // PERF-3: the chat window loads on the model's reader thread, so
    // positioning waits for chatLoaded. The callLater keeps the
    // proven one-frame deferral (delegates/layout settled after the
    // model reset) without tying it to the synchronous openChat.
    Connections {
        target: timelineModel
        function onChatLoaded() {
            const unread = page._openUnread;
            Qt.callLater(() => {
                if (unread > 0 && timeline.count > 0) {
                    // Center (not Kaidan's End): a 200-row offscreen probe
                    // proves End always lands on the latest end instead of
                    // showing the unread row, while Center shows it with
                    // context on both sides.
                    timeline.positionViewAtIndex(Math.min(unread - 1, timeline.count - 1), ListView.Center);
                    page._readBaseline = Math.max(0, timeline.count - unread);
                } else if (!timeline.atYEnd) {
                    page.positionViewAtLatestMessage();
                }
            });
        }
    }

    // Local scheduled sends (Task 33): the composer clock button
    // reports (body, quotedId, dueTsMs); this page owns the chat JID.
    ScheduledModel {
        id: scheduledModel
        objectName: "scheduledModel"
    }

    // Own chat-list model (NewChatDialog idiom): the forward picker
    // lists chats from it, and the header menu's Mute/Clear drive it
    // (the invokables ChatListPage's context menu uses).
    ChatListModel {
        id: chatListModel
        objectName: "chatListModel"
    }

    // Message awaiting its forward target in the picker below.
    property string _forwardMsgId: ""

    // Kaidan Main.qml secondaryBackgroundColor formula (theme roles only,
    // so the jump button follows Breeze light/dark like Kaidan's does).
    readonly property color secondaryBackgroundColor: {
        const accent = Kirigami.Theme.textColor;
        return Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(accent.r, accent.g, accent.b, 0.05));
    }

    // Kaidan positionViewAtLatestMessage (:746-748): index 0 is the newest
    // message under BottomToTop.
    // NOTE: this deliberately uses positionViewAtIndex(0, End) and NOT
    // positionViewAtBeginning(). A 200-row offscreen probe proves the
    // latter overshoots the atYEnd threshold by ~18px (atYEnd stays false,
    // so the jump button would stick visible), while End lands exactly on
    // the natural open position with atYEnd true.
    function positionViewAtLatestMessage() {
        timeline.positionViewAtIndex(0, ListView.End);
    }

    // Jid this page instance already opened: onChatJidChanged and
    // Component.onCompleted both call openNewest for the same chat, so the
    // second call is a no-op (each open replays a full model load).
    property string _openedJid: ""

    // PERF-3: unread count captured at open time for the chatLoaded
    // positioning above. Captured before openChat because the load
    // finishes after openChat returns, by when the mark-read it fires
    // may already have cleared the roster row.
    property int _openUnread: 0

    // Newest-first model (index 0 = newest) shown Kaidan-style: index 0
    // at the visual bottom, so the chat opens at the newest message; with
    // unread messages it opens at the first unread instead (Kaidan :717-721
    // intent: the unread rows sit below the viewport, badged on the button).
    // The window itself now loads asynchronously (PERF-3): openChat only
    // starts the load, and the Connections handler above positions the
    // timeline when chatLoaded lands.
    function openNewest() {
        if (page._openedJid === page.chatJid)
            return;
        page._openedJid = page.chatJid;
        page._readBaseline = 0;
        // The counter is the row's value captured by ReadyPage.openChat
        // before any mark-read clears it (Component.onCompleted re-runs
        // this open, so creation-property order does not matter).
        const unread = page.unreadCount;
        page._openUnread = unread;
        page._newBelow = unread;
        if (page.chatJid !== "")
            timelineModel.openChat(page.chatJid);
        // T49: @mention candidates from the stored group roster.
        if (page.chatIsGroup && typeof chatListModel.groupParticipants === "function") {
            try {
                const raw = JSON.parse(chatListModel.groupParticipants(page.chatJid) || "[]");
                composer.mentionCandidates = raw.map(p => ({
                    "jid": p.member ?? "",
                    "name": page.displayNameForJid(p.member ?? "")
                }));
            } catch (e) {
                composer.mentionCandidates = [];
            }
        } else {
            composer.mentionCandidates = [];
        }
        // T48: restore this chat's draft (suppressed typing-out).
        if (typeof chatListModel.getChatDraft === "function" && typeof composer.restoreDraft === "function")
            composer.restoreDraft(chatListModel.getChatDraft(page.chatJid));
    }

    // PERF-2: clear every per-chat transient when this page is reused
    // for another chat (ReadyPage.openChat retargets chatJid in place).
    // Runs before openNewest, which re-stamps _newBelow/_readBaseline
    // from the new chat's unreadCount and re-opens the timeline model
    // (the model itself resets peer_typing/has_more/locked on open).
    // Not per-chat, so untouched: the forward picker's chatListModel
    // roster (the open chat is hidden by binding), scheduledModel
    // (schedule-only here; ScheduledListPage owns its chat filter),
    // and the global quick-reply store in the composer.
    function resetChatState() {
        page._forwardMsgId = "";
        forwardDialog.close();
        reactionDetailDialog.close();
        guestListDialog.close();
        forwardList.currentIndex = -1;
        headerMenu.close();
        mediaViewer.closeViewer();
        mediaViewer.visible = false;
        page.peerOnline = false;
        page.presenceText = "";
        page.inChatSearchVisible = false;
        page.jumpNotFound = false;
        page._inChatSearchMatches = [];
        page.inChatSearchIndex = -1;
        inChatSearchField.text = "";
        page._newBelow = 0;
        page._readBaseline = 0;
        page._openUnread = 0;
        // T48: persist the outgoing chat's draft before the composer
        // clears (per-chat keyed in the store; never leaks across).
        if (page._openedJid !== "" && typeof chatListModel.setChatDraft === "function")
            chatListModel.setChatDraft(page._openedJid, composer.fieldText);
        composer.resetChatState();
    }

    onChatJidChanged: {
        // First open (_openedJid still "") keeps the creation path:
        // fresh state needs no reset and Component.onCompleted
        // re-runs openNewest for the initial chat.
        if (page._openedJid !== "" && page._openedJid !== page.chatJid)
            page.resetChatState();
        page.openNewest();
    }

    Component.onCompleted: {
        if (page.chatJid !== "")
            page.openNewest();
    }

    ListView {
        id: timeline
        objectName: "timeline"
        model: timelineModel
        // Tight inside sender runs; MessageDelegate adds air on groupBegin.
        spacing: Kirigami.Units.smallSpacing / 2
        verticalLayoutDirection: ListView.BottomToTop
        // The delegate keeps its state in required properties, so delegates
        // can be pooled; buffer a screenful each way to avoid re-creating
        // rows while scrolling.
        reuseItems: true
        cacheBuffer: Kirigami.Units.gridUnit * 20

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
            // `model.` prefix: bare role names do not resolve on this
            // required-property delegate (and `groupBegin` would shadow
            // the same-named role anyway).
            showDateHeader: model.dayBreak ?? false
            dateLabel: page.dayLabel(ts)
            showUnreadDivider: page._openUnread > 0 && index === Math.min(page._openUnread - 1, Math.max(0, timeline.count - 1))
            unreadDividerLabel: page.loc("New messages")
            groupBegin: model.groupBegin ?? false
            onReplyRequested: (msgId, senderName, snippet) => {
                composer.replyToBody = snippet ? snippet : msgId;
                composer.replyToSender = senderName;
            }
            onEditRequested: (msgId, body) => {
                // T49: swap the draft out before editing so dismissing
                // the edit restores the in-progress text.
                if (typeof chatListModel.setChatDraft === "function")
                    chatListModel.setChatDraft(page.chatJid, composer.fieldText);
                composer.editingMsgId = msgId;
                composer.editingBody = body;
                if (typeof composer.loadEditText === "function")
                    composer.loadEditText(body);
                else
                    composer.fieldText = body;
            }
            onPinRequested: (msgId, pinned) => {
                if (typeof timelineModel.pinMessage === "function")
                    timelineModel.pinMessage(page.chatJid, msgId, pinned);
            }
            onReactRequested: (msgId, emoji) => timelineModel.reactToMessage(page.chatJid, msgId, emoji)
            onPlayRequested: (mediaId) => {
                // T47 single-player coordinator: bridge returns the
                // previously playing id; pause that bubble in place.
                const prev = timelineModel.playAudio(mediaId);
                if (prev !== "" && prev !== mediaId) {
                    const other = page.findAudioByMediaId(prev);
                    if (other)
                        other.pausePlayback();
                }
            }
            onPlayedRequested: (msgId) => timelineModel.markPlayed(page.chatJid, msgId)
            onRateRequested: (percent) => timelineModel.setAudioRate(percent)
            onPollVoteRequested: (msgId, index) => timelineModel.votePoll(page.chatJid, msgId, String(index))
            onEventRespondRequested: (msgId, response) => timelineModel.respondEvent(page.chatJid, msgId, response, 0)
            onReactionDetailRequested: (msgId) => page.openReactionDetail(msgId)
            onContactCardOpenRequested: (jid) => page.contactCardOpenRequested(jid)
            onCallBackRequested: (peer) => {
                if (typeof CallsModel !== "undefined" && CallsModel.placeCall)
                    CallsModel.placeCall(peer, false);
            }
            onGuestsRequested: (msgId) => page.openGuestList(msgId)
            onForwardRequested: (msgId) => {
                page._forwardMsgId = msgId;
                forwardDialog.open();
            }
            onStarRequested: (msgId) => timelineModel.starMessage(page.chatJid, msgId, !starred)
            // T49: destructive ops confirm first (dialog below).
            onRevokeRequested: (msgId) => page.askDeleteConfirmation(msgId, true)
            onDeleteRequested: (msgId) => page.askDeleteConfirmation(msgId, false)
            onMediaDownloadRequested: (mediaId) => {
                // M-C1: route to the backend download; the bridge reports
                // a refused build on the shared error surface, so the
                // page signal only follows a queued download.
                if (timelineModel.downloadMedia(mediaId))
                    page.mediaDownloadRequested(page.chatJid, mediaId);
            }
            onViewOnceOpenRequested: (msgId) => {
                // M-I4/T51: download first when uncached (the M-C1
                // path), read the payload WITHOUT consuming, show it
                // single-shot; consumption lands when the viewer
                // closes (onViewOnceClosed below). A refused download
                // leaves the row untouched for another try.
                if (mediaId !== "" && mediaUrl === "" && !timelineModel.downloadMedia(mediaId))
                    return;
                let payload = {};
                try {
                    payload = JSON.parse(timelineModel.openViewOnce(page.chatJid, msgId) || "{}");
                } catch (e) {
                    payload = {};
                }
                const url = payload.mediaUrl ?? mediaUrl;
                const voKind = payload.kind ?? kind;
                mediaViewer.openSingle(url, voKind === "video" ? "video" : "image", payload.body ?? body, msgId);
            }
            onRetryRequested: (msgId) => timelineModel.retryMessage(page.chatJid, msgId)
            onOrderRefreshRequested: (msgId) => timelineModel.fetchOrder(page.chatJid, msgId)
            onMediaOpenRequested: (msgId, kind, mediaId, mediaUrl, caption) => {
                page.mediaOpenRequested(page.chatJid, msgId, kind, mediaId, mediaUrl, caption);
                if (kind === "image" || kind === "sticker" || kind === "video") {
                    // T51: gallery over the chat's cached media
                    // (bridge chatMedia, view-once excluded); fall
                    // back to the tapped item alone when the bridge
                    // has no cached gallery row for it yet.
                    let items = [];
                    if (typeof timelineModel.chatMedia === "function") {
                        try {
                            items = JSON.parse(timelineModel.chatMedia(page.chatJid) || "[]");
                        } catch (e) {
                            items = [];
                        }
                    }
                    const at = items.findIndex(it => it.msgId === msgId);
                    if (at >= 0)
                        mediaViewer.openGallery(items, at);
                    else
                        mediaViewer.openSingle(mediaUrl, kind === "video" ? "video" : "image", caption, "");
                } else {
                    Qt.openUrlExternally(mediaUrl);
                }
            }
        }

        // T44 prefetch: page older rows 8 rows before the top instead
        // of waiting for atYBeginning (bridge dedupes per oldest id).
        onContentYChanged: {
            if (timelineModel.has_more && timeline.count > 0) {
                const rowH = timeline.contentHeight / timeline.count;
                if (timeline.contentY < rowH * 8)
                    timelineModel.loadOlder();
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
        // NOTE: cxx-qt exposes qproperty names verbatim (`has_more`, not
        // `hasMore` — verified against plugin.qmltypes and a 200-row
        // offscreen probe where `hasMore` read undefined). The camelCase
        // spelling silently disabled all paging; this restores Task 3's
        // evident intent.
        onAtYBeginningChanged: {
            if (atYBeginning && timelineModel.has_more && timeline.contentHeight > timeline.height)
                timelineModel.loadOlder();
        }

        onCountChanged: {
            if (!timeline.atYEnd && timeline.count > page._readBaseline)
                page._newBelow = timeline.count - page._readBaseline;
            // A short window that cannot fill the viewport would strand
            // has_more with nothing to scroll: keep paging until it fills.
            if (timeline.atYBeginning && timelineModel.has_more && timeline.contentHeight <= timeline.height)
                timelineModel.loadOlder();
        }

        // Jump-to-latest button (Kaidan ChatPage :525-576, exact port):
        // round shadow button floating over the timeline's bottom edge that
        // slides out of view while at the latest end (bottomMargin trick),
        // with the pending count badged on top (MessageCounter). Clicking
        // jumps to the latest message. No `visible` binding: the slide is
        // the hiding, like Kaidan's.
        QQC2.ItemDelegate {
            id: jumpToLatestButton
            objectName: "jumpToLatestButton"
            icon.name: "go-down-symbolic"
            icon.width: Kirigami.Units.iconSizes.small
            background: Kirigami.ShadowedRectangle {
                color: {
                    if (parent.pressed)
                        return Qt.darker(page.secondaryBackgroundColor, 1.05);
                    return parent.hovered ? page.secondaryBackgroundColor : Kirigami.Theme.backgroundColor;
                }
                shadow.color: Qt.darker(color, 1.2)
                shadow.size: 4
                corners {
                    topLeftRadius: height / 2
                    topRightRadius: height / 2
                    bottomLeftRadius: 0
                    bottomRightRadius: 0
                }

                Behavior on color {
                    ColorAnimation {
                        duration: Kirigami.Units.shortDuration
                    }
                }
            }
            topPadding: Kirigami.Units.smallSpacing * 2
            bottomPadding: topPadding
            leftPadding: Kirigami.Units.largeSpacing * 3
            rightPadding: leftPadding
            topInset: 0
            bottomInset: 0
            leftInset: 0
            rightInset: 0
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: timeline.atYEnd ? -height - background.shadow.size - unreadBadge.height : -background.shadow.size
            Accessible.name: i18nc("@action:button", "Jump to latest messages")
            onClicked: page.positionViewAtLatestMessage()

            Behavior on anchors.bottomMargin {
                SmoothedAnimation {}
            }

            Elements.MessageCounter {
                id: unreadBadge
                count: page._newBelow
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.verticalCenter: parent.top
                anchors.verticalCenterOffset: -2
            }
        }

    // T44 typing bubble (3 dots + label), anchored above the composer;
    // it lives outside the ListView so an empty timeline never hides it.
    Rectangle {
        id: typingBubble
        objectName: "typingBubble"
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Kirigami.Units.smallSpacing
        z: 5
        visible: timelineModel.peer_typing === true && !timelineModel.locked
        radius: height / 2
        color: Kirigami.Theme.alternateBackgroundColor
        implicitWidth: typingRow.implicitWidth + Kirigami.Units.largeSpacing * 2
        implicitHeight: typingRow.implicitHeight + Kirigami.Units.smallSpacing * 2
        Accessible.name: page.typingLabelText()

        property real _phase: 0

        NumberAnimation on _phase {
            running: typingBubble.visible
            loops: Animation.Infinite
            from: 0
            to: 1
            duration: 900
        }

        RowLayout {
            id: typingRow
            anchors.centerIn: parent
            spacing: Kirigami.Units.smallSpacing

            Repeater {
                model: 3
                delegate: Rectangle {
                    required property int index
                    implicitWidth: Kirigami.Units.smallSpacing * 1.6
                    implicitHeight: implicitWidth
                    radius: width / 2
                    color: Kirigami.Theme.disabledTextColor
                    opacity: 0.35 + 0.65 * Math.abs(Math.sin((typingBubble._phase * 2 - index * 0.25) * Math.PI))
                }
            }

            QQC2.Label {
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.disabledTextColor
                text: page.typingLabelText()
            }
        }
    }

    }

    property int _newBelow: 0
    property int _readBaseline: 0

    DropArea {
        anchors.fill: parent
        keys: ["text/uri-list"]
        enabled: !timelineModel.locked
        onDropped: (drop) => {
            if (drop.urls && drop.urls.length > 0) {
                page.dropUrl(drop.urls[0].toString());
                drop.acceptProposedAction();
            }
        }
    }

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
        height: implicitHeight
        // T52/D3: offline (logged-out) reading disables sending.
        enabled: !timelineModel.locked && AppController.canSend !== false
        // T48: typing-out + per-chat drafts key off the open chat.
        chatJid: page.chatJid
        onTypingOutRequested: (typing) => {
            if (typeof timelineModel.setTypingOut === "function")
                timelineModel.setTypingOut(page.chatJid, typing);
        }
        onVoiceNoteRequested: (fileUrl) => {
            if (typeof timelineModel.sendVoiceNote === "function")
                timelineModel.sendVoiceNote(page.chatJid, fileUrl);
        }
        // sendRequested stays for outside observers (ReadyPage owns no
        // timeline, so ChatPage drives MessageModel.sendText directly).
        onSendRequested: (body) => {
            // M-I14: sendText() -> bool; only a dispatched send clears
            // the reply/edit strip. Composer.trySend already cleared
            // its field, so restore the text on false and keep the
            // strip for a retry (the bridge reports the failure on
            // the shared error surface).
            if (!timelineModel.sendText(page.chatJid, body, composer.replyToBody, (composer.pendingMentionJids || []).join(","))) {
                composer.fieldText = body;
                return;
            }
            page.sendRequested(page.chatJid, body, composer.replyToBody);
            composer.replyToBody = "";
            composer.replyToSender = "";
            composer.editingBody = "";
            composer.editingMsgId = "";
        }
        onScheduleRequested: (body, quotedId, dueTsMs) => {
            scheduledModel.schedule(page.chatJid, body, quotedId, dueTsMs);
            composer.replyToBody = "";
            composer.replyToSender = "";
        }
        onEditConfirmRequested: (msgId, body) => {
            timelineModel.editMessage(page.chatJid, msgId, body);
            composer.editingBody = "";
            composer.editingMsgId = "";
        }
        // M-C1/T48: attach/drop/paste arrive confirmed (caption +
        // view-once from the dialog) and funnel into sendMedia; the
        // page signal (and the bridge's shared error surface on
        // false) follows the model outcome, never a fake success.
        onFileChosen: (kind, fileUrl, caption, viewOnce) => {
            if (timelineModel.sendMedia(page.chatJid, kind, fileUrl, caption ?? "", viewOnce ?? false))
                page.mediaSendRequested(page.chatJid, kind, fileUrl);
        }
        onPreviewDismissed: {
            const wasEditing = composer.editingMsgId !== "";
            composer.replyToBody = "";
            composer.replyToSender = "";
            composer.editingBody = "";
            composer.editingMsgId = "";
            if (wasEditing && typeof chatListModel.getChatDraft === "function" && typeof composer.restoreDraft === "function")
                composer.restoreDraft(chatListModel.getChatDraft(page.chatJid));
        }
    }

    // Forward picker (M-I15, NewChatDialog idiom): chats from the own
    // ChatListModel; picking one forwards through forwardMessage.
    // Media forwards are refused backend-side (F5a) and surface on the
    // shared error banner — never a fake success here.
    Kirigami.Dialog {
        id: forwardDialog
        title: i18nc("@title", "Forward message")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 22
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            ListView {
                id: forwardList
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(count * Kirigami.Units.gridUnit * 3, Kirigami.Units.gridUnit * 12)
                clip: true
                model: chatListModel

                delegate: QQC2.ItemDelegate {
                    required property var model
                    required property int index

                    width: ListView.view.width
                    // The open chat is not a forward target.
                    visible: model.jid !== page.chatJid
                    height: visible ? implicitHeight : 0
                    Accessible.name: i18nc("@info:accessibility", "Forward to %1", (model.displayName ?? "") !== "" ? model.displayName : ((model.name ?? "") !== "" ? model.name : model.jid))
                    onClicked: {
                        if (timelineModel.forwardMessage(model.jid, page.chatJid, page._forwardMsgId))
                            page.forwardRequested(page.chatJid, page._forwardMsgId);
                        forwardDialog.close();
                    }

                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing

                        Elements.Avatar {
                            Layout.alignment: Qt.AlignVCenter
                            avatarUrl: model.avatarUrl ?? ""
                            displayName: (model.displayName ?? "") !== "" ? model.displayName : ((model.name ?? "") !== "" ? model.name : model.jid)
                            isGroup: (model.kind ?? "") === "group" || (model.kind ?? "") === "community"
                        }

                        Kirigami.Heading {
                            Layout.fillWidth: true
                            level: 4
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            text: (model.displayName ?? "") !== "" ? model.displayName : ((model.name ?? "") !== "" ? model.name : model.jid)
                        }
                    }
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                color: Kirigami.Theme.disabledTextColor
                visible: forwardList.count === 0
                text: i18nc("@info", "No chats yet")
            }
        }
    }

    // T46 remainder: who-reacted sheet over the store's per-reactor
    // rows (opened from the bubble reaction pill).
    Kirigami.Dialog {
        id: reactionDetailDialog
        objectName: "reactionDetailDialog"
        title: i18nc("@title", "Reactions")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 20
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            ListView {
                id: reactionDetailListView
                objectName: "reactionDetailList"
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(count * Kirigami.Units.gridUnit * 3, Kirigami.Units.gridUnit * 12)
                clip: true
                model: page._reactionRows
                header: QQC2.Label {
                    visible: reactionDetailListView.count === 0
                    text: i18nc("@info", "No reactions")
                    color: Kirigami.Theme.disabledTextColor
                }

                delegate: QQC2.ItemDelegate {
                    required property var modelData
                    width: reactionDetailListView.width
                    Accessible.name: i18nc("@info:accessibility", "%1 reacted %2", modelData.name, modelData.emoji)

                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing

                        QQC2.Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            text: modelData.name
                        }
                        QQC2.Label {
                            text: modelData.emoji
                        }
                    }
                }
            }
        }
    }

    // T46 remainder: event guest list over event_responses rows.
    Kirigami.Dialog {
        id: guestListDialog
        objectName: "guestListDialog"
        title: i18nc("@title", "Guests")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 20
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            ListView {
                id: guestListView
                objectName: "guestList"
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(count * Kirigami.Units.gridUnit * 3, Kirigami.Units.gridUnit * 12)
                clip: true
                model: page._guestRows
                header: QQC2.Label {
                    visible: guestListView.count === 0
                    text: i18nc("@info", "No responses yet")
                    color: Kirigami.Theme.disabledTextColor
                }

                delegate: QQC2.ItemDelegate {
                    required property var modelData
                    width: guestListView.width
                    Accessible.name: i18nc("@info:accessibility", "%1: %2", modelData.name, modelData.response)

                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing

                        QQC2.Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            text: modelData.name
                        }
                        QQC2.Label {
                            text: modelData.response
                            color: Kirigami.Theme.disabledTextColor
                        }
                    }
                }
            }
        }
    }

    // T49 delete confirmation (for everyone / for me).
    Kirigami.Dialog {
        id: deleteConfirmDialog
        objectName: "deleteConfirmDialog"
        title: i18nc("@title", "Delete message")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 20
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: page._pendingDeleteEveryone
                    ? i18nc("@info", "Delete this message for everyone in the chat? This cannot be undone.")
                    : i18nc("@info", "Delete this message for you only?")
            }
        }

        footer: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.Button {
                objectName: "deleteCancelButton"
                Layout.fillWidth: true
                text: i18nc("@action:button", "Cancel")
                onClicked: deleteConfirmDialog.close()
            }

            QQC2.Button {
                objectName: "deleteConfirmButton"
                Layout.fillWidth: true
                icon.name: "edit-delete"
                text: i18nc("@action:button", "Delete")
                Accessible.name: i18nc("@info:accessibility", "Confirm delete message")
                onClicked: page.confirmDeleteMessage()
            }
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
            galleryItems = [];
            currentIndex = -1;
        }
        // T51: view-once consumption lands exactly once, on close.
        onViewOnceClosed: (msgId) => {
            if (typeof timelineModel.consumeViewOnce === "function")
                timelineModel.consumeViewOnce(page.chatJid, msgId);
        }
        onSaveRequested: (url) => {
            let saved = "";
            if (typeof timelineModel.saveMediaToDownloads === "function")
                saved = timelineModel.saveMediaToDownloads(url) || "";
            mediaViewer.saveStatusText = saved !== ""
                ? i18nc("@info", "Saved to Downloads/%1", saved)
                : i18nc("@info", "Could not save the file");
        }
    }
}
