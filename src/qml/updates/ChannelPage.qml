// SPDX-License-Identifier: GPL-3.0-or-later
// One channel (read-only timeline, WhatsApp macOS channels): channel
// header with subscriber count and Follow/Following, posts in the chat
// bubble look (`MessageBackground` tail, date pills, `ImageBackground`
// backdrop) with NO composer, a reaction button row under each post
// (`NewsletterModel.react`), and polls through the shared `PollContent`
// (plain tally text when a poll carries no options). Admins (owner/admin
// role) get Edit channel in the header menu; post edit/revoke stays with
// the backend newsletter commands, which have no QML surface yet.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements
import "../chat/content" as Rich
import "../chat/media" as Media

Kirigami.ScrollablePage {
    id: page

    // Not `backRequested`: Kirigami.Page already owns that signal.
    signal returnToListRequested
    signal unfollowRequested(string jid)
    // Poll voting has no invokable on either model yet (same unwired
    // seam as ChatPage); the signal carries the intent to the shell.
    signal pollVoteRequested(string msgId, int index)

    property string channelJid: ""
    property string channelName: ""
    property string channelDescription: ""
    property string channelAvatarUrl: ""
    property int subscriberCount: 0
    property string channelRole: ""
    // True while the user follows this channel (the list only holds
    // subscribed rows, so opening from there sets it).
    property bool following: false
    // True when hosted inside ChannelsPage (back returns to the list);
    // a shell-pushed page keeps the default false.
    property bool showBackButton: false

    readonly property bool isOwned: page.channelRole === "owner" || page.channelRole === "admin"
    readonly property string subscriberText: page.subscriberCount === 1 ? i18nc("@info", "1 subscriber") : (page.subscriberCount > 0 ? i18nc("@info", "%1 subscribers", page.subscriberCount) : "")

    title: page.channelName !== "" ? page.channelName : i18nc("@title", "Channel")

    background: Elements.ImageBackground {}

    MessageModel {
        id: timelineModel
        objectName: "channelTimelineModel"
    }

    NewsletterModel {
        id: newsletterModel
        objectName: "channelNewsletterModel"
    }

    // Day pills and group air come from the model's dayBreak/
    // groupBegin roles (F5c), not from delegate-side side effects:
    // pooled delegates made first-seen bookkeeping order-dependent.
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

    property string _openedJid: ""

    function openChannel() {
        if (page._openedJid === page.channelJid)
            return;
        page._openedJid = page.channelJid;
        if (page.channelJid === "")
            return;
        timelineModel.openChat(page.channelJid);
        newsletterModel.loadMessages(page.channelJid);
        Qt.callLater(() => {
            if (timeline.count > 0 && !timeline.atYEnd)
                timeline.positionViewAtIndex(0, ListView.End);
        });
    }

    onChannelJidChanged: page.openChannel()

    Component.onCompleted: page.openChannel()

    function followChannel() {
        if (page.channelJid === "")
            return;
        newsletterModel.follow(page.channelJid);
        page.following = true;
    }

    function unfollowChannel() {
        if (page.channelJid === "")
            return;
        const jid = page.channelJid;
        newsletterModel.unfollow(jid);
        page.following = false;
        page.unfollowRequested(jid);
    }

    // Channel header (ChatPage header idiom): back (when embedded),
    // avatar + name + subscribers/description, Follow/Following, and
    // the owned-only options menu. No call/search actions: channels
    // are read-only broadcast.
    header: QQC2.Control {
        topPadding: Kirigami.Units.smallSpacing
        bottomPadding: Kirigami.Units.smallSpacing
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing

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

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.ToolButton {
                icon.name: "go-previous"
                text: i18nc("@action:button", "Back")
                display: QQC2.AbstractButton.IconOnly
                visible: page.showBackButton
                Accessible.name: i18nc("@info:accessibility", "Back to channels")
                onClicked: page.returnToListRequested()
            }

            Elements.Avatar {
                Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
                Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                Layout.maximumWidth: Kirigami.Units.gridUnit * 2.5
                Layout.maximumHeight: Kirigami.Units.gridUnit * 2.5
                Layout.alignment: Qt.AlignVCenter
                avatarUrl: page.channelAvatarUrl
                displayName: page.channelName
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0

                Kirigami.Heading {
                    Layout.fillWidth: true
                    level: 2
                    elide: Text.ElideMiddle
                    text: page.channelName !== "" ? page.channelName : i18nc("@info", "Channel")
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    font: Kirigami.Theme.smallFont
                    color: Kirigami.Theme.disabledTextColor
                    text: page.subscriberText
                    visible: page.subscriberText !== ""
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    maximumLineCount: 2
                    wrapMode: Text.Wrap
                    font: Kirigami.Theme.smallFont
                    color: Kirigami.Theme.disabledTextColor
                    text: page.channelDescription
                    visible: page.channelDescription !== ""
                }
            }

            QQC2.Button {
                id: followButton
                icon.name: page.following ? "news-unsubscribe" : "news-subscribe"
                text: page.following ? i18nc("@action:button", "Following") : i18nc("@action:button", "Follow")
                Accessible.name: page.following ? i18nc("@info:accessibility", "Following this channel. Activate to unfollow.") : i18nc("@info:accessibility", "Follow this channel")
                onClicked: {
                    if (page.following)
                        unfollowMenu.popup(followButton, 0, followButton.height);
                    else
                        page.followChannel();
                }

                QQC2.Menu {
                    id: unfollowMenu
                    QQC2.MenuItem {
                        icon.name: "news-unsubscribe"
                        text: i18nc("@action:button", "Unfollow")
                        onTriggered: page.unfollowChannel()
                    }
                }
            }

            QQC2.ToolButton {
                id: headerMenuButton
                icon.name: "overflow-menu"
                text: i18nc("@action:button", "Channel options")
                display: QQC2.AbstractButton.IconOnly
                visible: page.isOwned
                Accessible.name: i18nc("@info:accessibility", "Channel options")
                onClicked: headerMenu.popup(headerMenuButton, 0, headerMenuButton.height)

                QQC2.Menu {
                    id: headerMenu
                    QQC2.MenuItem {
                        icon.name: "document-edit"
                        text: i18nc("@action:button", "Edit channel")
                        onTriggered: editDialog.open()
                    }
                }
            }
        }
    }

    ChannelDialog {
        id: editDialog
        editJid: page.channelJid
        channelName: page.channelName
        channelDescription: page.channelDescription
        onSaveRequested: (savedJid, savedName, savedDescription) => {
            newsletterModel.update(savedJid, savedName, savedDescription);
            page.channelName = savedName;
            page.channelDescription = savedDescription;
        }
    }

    ListView {
        id: timeline
        objectName: "channelTimeline"
        anchors.fill: parent
        model: timelineModel
        spacing: Kirigami.Units.smallSpacing / 2
        verticalLayoutDirection: ListView.BottomToTop
        reuseItems: true
        cacheBuffer: Kirigami.Units.gridUnit * 20

        onAtYBeginningChanged: {
            if (atYBeginning && timelineModel.has_more && timeline.contentHeight > timeline.height)
                timelineModel.loadOlder();
        }

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 2
            visible: timeline.count === 0
            icon.name: "news-subscribe"
            text: i18nc("@info", "No posts yet")
            explanation: i18nc("@info", "Posts from this channel will appear here.")
        }

        // One post bubble (MessageDelegate look, left-aligned channel
        // voice): tail bubble, body or poll, time/(edited) meta, then
        // the reaction row (aggregated reactions + react button).
        delegate: Item {
            required property string msgId
            required property string kind
            required property string body
            required property double ts
            required property var model
            required property int index

            readonly property var richData: {
                try {
                    const raw = model.richData ?? "";
                    if (raw === "" || raw === undefined)
                        return {};
                    return JSON.parse(raw);
                } catch (e) {
                    return {};
                }
            }
            readonly property var reactions: model.reactions ?? []
            readonly property bool edited: model.edited ?? false
            readonly property bool revoked: model.revoked ?? false
            readonly property bool hasPollOptions: (richData.options ?? []).length > 0
            readonly property bool dayBreak: model.dayBreak ?? false
            readonly property bool groupBegin: model.groupBegin ?? false
            readonly property string mediaId: model.mediaId ?? ""
            readonly property string mediaUrl: model.mediaUrl ?? ""
            readonly property string mediaThumbnail: model.thumbnail ?? ""
            readonly property int mediaProgress: model.mediaProgress ?? -1
            readonly property int mediaDuration: model.mediaDuration ?? 0
            readonly property double mediaSize: model.mediaSize ?? 0
            readonly property bool isMediaKind: kind === "image" || kind === "video" || kind === "audio" || kind === "document" || kind === "sticker"

            width: timeline.width
            height: postColumn.implicitHeight

            ColumnLayout {
                id: postColumn
                width: parent.width
                spacing: Kirigami.Units.smallSpacing

                Item {
                    Layout.fillWidth: true
                    Layout.preferredHeight: Kirigami.Units.largeSpacing / 2
                    visible: groupBegin
                }

                Elements.ChatInfo {
                    Layout.alignment: Qt.AlignHCenter
                    visible: dayBreak
                    text: page.dayLabel(ts)
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 0

                    Item {
                        id: bubble
                        Layout.preferredWidth: Math.min(bubbleContent.implicitWidth + Kirigami.Units.largeSpacing * 2 + tailBackground.tailSize, timeline.width * 0.7)
                        Layout.preferredHeight: bubbleContent.implicitHeight + Kirigami.Units.largeSpacing

                        Elements.MessageBackground {
                            id: tailBackground
                            anchors.fill: parent
                            isOwn: false
                            showTail: groupBegin
                        }

                        ColumnLayout {
                            id: bubbleContent
                            anchors.fill: parent
                            anchors.leftMargin: Kirigami.Units.largeSpacing + tailBackground.tailSize
                            anchors.rightMargin: Kirigami.Units.largeSpacing
                            anchors.topMargin: Kirigami.Units.largeSpacing
                            anchors.bottomMargin: Kirigami.Units.largeSpacing
                            spacing: Kirigami.Units.smallSpacing

                            // Poll options stay disabled in-channel:
                            // the vote send has no backend surface yet
                            // (backlog), so taps must not fake a ballot.
                            Rich.PollContent {
                                Layout.fillWidth: true
                                visible: kind === "poll" && hasPollOptions && !revoked
                                enabled: false
                                question: body
                                options: richData.options ?? []
                                counts: richData.counts ?? []
                                totalVotes: richData.total ?? 0
                                myVote: richData.myVote ?? -1
                            }

                            // Plain tally fallback: a poll row without
                            // options still shows its question and the
                            // aggregate ballot count as text.
                            QQC2.Label {
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                visible: kind === "poll" && !hasPollOptions && !revoked
                                text: (richData.total ?? 0) > 0 ? i18nc("@info", "%1 — %2 votes", body, richData.total) : body
                            }

                            // Media posts reuse the chat media bubbles
                            // read-only (download via the timeline
                            // model's downloadMedia); the body doubles
                            // as caption / file name there.
                            Media.ImageContent {
                                Layout.fillWidth: true
                                visible: !revoked && kind === "image"
                                mediaUrl: mediaUrl
                                thumbnail: mediaThumbnail
                                mediaProgress: mediaProgress
                                caption: body
                                onDownloadRequested: timelineModel.downloadMedia(mediaId)
                            }

                            Media.VideoContent {
                                Layout.fillWidth: true
                                visible: !revoked && kind === "video"
                                mediaUrl: mediaUrl
                                thumbnail: mediaThumbnail
                                mediaProgress: mediaProgress
                                mediaDuration: mediaDuration
                                caption: body
                                onDownloadRequested: timelineModel.downloadMedia(mediaId)
                            }

                            Media.AudioContent {
                                Layout.fillWidth: true
                                visible: !revoked && kind === "audio"
                                mediaUrl: mediaUrl
                                mediaProgress: mediaProgress
                                mediaDuration: mediaDuration
                                onDownloadRequested: timelineModel.downloadMedia(mediaId)
                            }

                            Media.FileContent {
                                Layout.fillWidth: true
                                visible: !revoked && kind === "document"
                                fileName: body
                                mediaSize: mediaSize
                                mediaProgress: mediaProgress
                                cached: mediaUrl !== ""
                                onDownloadRequested: timelineModel.downloadMedia(mediaId)
                            }

                            Media.StickerContent {
                                visible: !revoked && kind === "sticker"
                                mediaUrl: mediaUrl
                                thumbnail: mediaThumbnail
                                mediaProgress: mediaProgress
                                onDownloadRequested: timelineModel.downloadMedia(mediaId)
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                visible: revoked || (kind !== "poll" && !isMediaKind)
                                text: {
                                    if (revoked)
                                        return i18nc("@info", "This post was deleted");
                                    if (body !== "")
                                        return body;
                                    return i18nc("@info", "(unsupported post — update to view)");
                                }
                            }

                            RowLayout {
                                Layout.alignment: Qt.AlignRight
                                spacing: Kirigami.Units.smallSpacing

                                QQC2.Label {
                                    color: Kirigami.Theme.disabledTextColor
                                    font: Kirigami.Theme.smallFont
                                    text: Qt.formatTime(new Date(ts * 1000), Qt.SystemLocaleShortDate)
                                }

                                QQC2.Label {
                                    visible: edited && !revoked
                                    color: Kirigami.Theme.disabledTextColor
                                    font: Kirigami.Theme.smallFont
                                    text: i18nc("@info", "(edited)")
                                }
                            }

                            RowLayout {
                                Layout.alignment: Qt.AlignLeft
                                spacing: Kirigami.Units.smallSpacing
                                visible: !revoked

                                Repeater {
                                    model: reactions
                                    delegate: QQC2.Label {
                                        required property var modelData
                                        font: Kirigami.Theme.smallFont
                                        text: String(modelData)
                                    }
                                }

                                QQC2.ToolButton {
                                    id: reactButton
                                    icon.name: "face-smile"
                                    text: i18nc("@action:button", "React")
                                    display: QQC2.AbstractButton.IconOnly
                                    Accessible.name: i18nc("@info:accessibility", "React to this post")
                                    onClicked: reactMenu.popup(reactButton, 0, reactButton.height)

                                    QQC2.Menu {
                                        id: reactMenu
                                        // Kaidan quick-reaction idiom: the
                                        // six WA quick reactions inline.
                                        QQC2.MenuItem {
                                            text: "👍"
                                            Accessible.name: i18nc("@info:accessibility", "React with thumbs up")
                                            onTriggered: newsletterModel.react(page.channelJid, msgId, "👍")
                                        }
                                        QQC2.MenuItem {
                                            text: "❤️"
                                            Accessible.name: i18nc("@info:accessibility", "React with heart")
                                            onTriggered: newsletterModel.react(page.channelJid, msgId, "❤️")
                                        }
                                        QQC2.MenuItem {
                                            text: "😂"
                                            Accessible.name: i18nc("@info:accessibility", "React with laughter")
                                            onTriggered: newsletterModel.react(page.channelJid, msgId, "😂")
                                        }
                                        QQC2.MenuItem {
                                            text: "😮"
                                            Accessible.name: i18nc("@info:accessibility", "React with surprise")
                                            onTriggered: newsletterModel.react(page.channelJid, msgId, "😮")
                                        }
                                        QQC2.MenuItem {
                                            text: "😢"
                                            Accessible.name: i18nc("@info:accessibility", "React with sadness")
                                            onTriggered: newsletterModel.react(page.channelJid, msgId, "😢")
                                        }
                                        QQC2.MenuItem {
                                            text: "🙏"
                                            Accessible.name: i18nc("@info:accessibility", "React with folded hands")
                                            onTriggered: newsletterModel.react(page.channelJid, msgId, "🙏")
                                        }
                                    }
                                }
                            }
                        }
                    }

                    Item {
                        Layout.fillWidth: true
                    }
                }
            }
        }
    }
}
