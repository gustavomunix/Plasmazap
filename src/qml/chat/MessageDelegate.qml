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
import "content" as Rich

Item {
    id: message

    // Carries the resolved sender name so the composer reply strip can
    // show "Replying to <sender>" (P1-5); the quoted id stays the caption
    // until the snippet lookup lands with its own lot.
    // T49: snippet carries the full quoted body (complete quote).
    signal replyRequested(string msgId, string senderName, string snippet)
    signal pinRequested(string msgId, bool pinned)
    signal editRequested(string msgId, string body)
    // Task 20 rich actions: the vote/respond/open send lots run behind
    // these; forward/star/delete/revoke are wired by message ops
    // (ChatPage drives them through the bridge invokables).
    signal pollVoteRequested(string msgId, int index)
    signal eventRespondRequested(string msgId, string response)
    signal viewOnceOpenRequested(string msgId)
    signal forwardRequested(string msgId)
    signal starRequested(string msgId)
    signal deleteRequested(string msgId)
    signal reactRequested(string msgId, string emoji)
    signal revokeRequested(string msgId)
    // T46 remainder: reaction pill tap -> per-reactor detail sheet;
    // event guests tap -> RSVP list sheet (both over store rows).
    signal reactionDetailRequested(string msgId)
    signal contactCardOpenRequested(string jid)
    signal guestsRequested(string msgId)
    // Task 11 transfers run behind these: tap the download affordance to
    // fetch, tap cached media to open the viewer / external app.
    // `caption` is the message body (empty for stickers/voice notes).
    signal mediaOpenRequested(string msgId, string kind, string mediaId, string mediaUrl, string caption)
    signal mediaDownloadRequested(string mediaId)
    // Failed outbound rows (M-I6): the retry affordance in the meta row.
    signal retryRequested(string msgId)
    // T47 audio coordination: play request (media id), one-shot
    // played emission, persisted playback rate.
    signal playRequested(string mediaId)
    signal playedRequested(string msgId)
    signal rateRequested(int percent)
    // Order card refresh (M-I6): OrderContent's button redelivered.
    signal orderRefreshRequested(string msgId)
    // T57: conversation call-log row tap -> call back (ChatPage places).
    signal callBackRequested(string peer)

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
    readonly property var mediaWaveform: message.model.waveform ?? []
    readonly property bool mediaAnimated: message.model.animated ?? false
    readonly property string mediaState: message.model.mediaState ?? ""
    // Kinds with a media branch below (Task 11 translate kinds).
    readonly property bool hasMedia: ["image", "video", "audio", "document", "sticker"].indexOf(message.kind) !== -1
    // Structured payload for Task 20 rich kinds (`richData` model role:
    // poll options/counts, event details, location coords, vCard phones,
    // view-once state). Missing until the bridge lot lands — every read
    // defaults so the timeline never breaks.
    readonly property var richData: {
        try {
            const raw = message.model.richData ?? "";
            if (raw === "" || raw === undefined)
                return {};
            return JSON.parse(raw);
        } catch (e) {
            return {};
        }
    }
    // A view-once row renders the open-once placeholder instead of its
    // inner content (media branches and text alike).
    readonly property bool isBusinessKind: ["interactive", "template", "nativeflow", "carousel", "buttons", "list", "product", "payment"].indexOf(message.kind) !== -1
    readonly property bool isViewOnce: message.richData.viewOnce === true
    readonly property bool viewOnceOpened: message.richData.opened === true
    // Task 34 order-card roles; "" until the backend provides them.
    readonly property string orderId: message.model.orderId ?? ""
    readonly property string orderStatus: message.model.orderStatus ?? ""

    property bool showDateHeader: false
    property string dateLabel: ""
    // T44: unread divider on the first unread row (set by ChatPage).
    property bool showUnreadDivider: false
    property string unreadDividerLabel: ""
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

    // T45 guarded i18n (bare qmltestrunner has no ki18n context).
    function loc(fmt, arg) {
        if (typeof i18nc === "function")
            return arg === undefined ? i18nc("@info:accessibility", fmt) : i18nc("@info:accessibility", fmt, arg);
        return arg === undefined ? fmt : fmt.replace("%1", arg);
    }

    // T45 tick roles from the bridge (Task 39): explicit icon/label
    // per status, with a QML fallback map when roles are absent.
    readonly property string tickIconRole: message.model.tickIcon ?? ""
    readonly property string tickLabelRole: message.model.tickLabel ?? ""
    readonly property bool serverAck: message.model.serverAck ?? false
    readonly property bool played: message.model.played ?? false

    // Breeze names verified against the shipped icon theme:
    // clock / checkmark / mail-sent / emblem-ok / dialog-ok / error.
    function tickIconName(status) {
        switch (status) {
        case "pending": return "clock-symbolic";
        case "failed": return "dialog-error";
        case "read":
        case "played": return "dialog-ok-symbolic";
        case "delivered": return "emblem-ok-symbolic";
        case "server_ack": return "mail-sent-symbolic";
        default: return "checkmark-symbolic";
        }
    }

    function tickAccessibleName() {
        if (message.tickLabelRole !== "")
            return message.tickLabelRole;
        switch (message.status) {
        case "pending": return message.loc("Sending");
        case "server_ack": return message.loc("Received by server");
        case "delivered": return message.loc("Delivered");
        case "read": return message.loc("Read");
        case "played": return message.loc("Listened");
        case "failed": return message.loc("Send failed");
        default: return message.loc("Sent");
        }
    }

    readonly property bool isSystemRow: message.kind === "system"

    // Width comes from the timeline; height follows the wrapped content.
    height: column.implicitHeight

    Accessible.name: fromMe ? i18nc("@info:accessibility", "Your message: %1", body) : i18nc("@info:accessibility", "Message from %1: %2", senderDisplay, body)

    // T50 hover actions: shown on pointer hover over the bubble or
    // while the bubble (or one of its action buttons) holds focus,
    // so keyboard users reach the same react/reply/copy actions.
    activeFocusOnTab: true
    readonly property bool hoverActionsVisible: !message.isSystemRow && !message.locked
        && (bubbleHover.hovered || message.activeFocus
            || hoverReactButton.activeFocus || hoverReplyButton.activeFocus || hoverCopyButton.activeFocus)

    HoverHandler {
        id: bubbleHover
    }

    // Clipboard path for the hover copy action (menu idiom).
    TextEdit {
        id: bubbleClipboard
        visible: false
    }

    MessageContextMenu {
        id: bubbleMenu
        msgId: message.msgId
        body: message.body
        fromMe: message.fromMe
        starred: message.starred
        pinned: message.model.pinned ?? false
        onReplyRequested: (id) => message.replyRequested(id, message.senderDisplay, message.body)
        onPinRequested: (id, pinned) => message.pinRequested(id, pinned)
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

        // T44 unread divider (centered pill between separators).
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: message.showUnreadDivider && !message.locked

            Kirigami.Separator {
                Layout.fillWidth: true
            }
            Rectangle {
                radius: height / 2
                color: Kirigami.Theme.alternateBackgroundColor
                implicitWidth: dividerLabel.implicitWidth + Kirigami.Units.smallSpacing * 2
                implicitHeight: dividerLabel.implicitHeight + Kirigami.Units.smallSpacing / 2

                QQC2.Label {
                    id: dividerLabel
                    anchors.centerIn: parent
                    font: Kirigami.Theme.smallFont
                    color: Kirigami.Theme.disabledTextColor
                    text: message.unreadDividerLabel
                }
            }
            Kirigami.Separator {
                Layout.fillWidth: true
            }
        }

        // Date pill (Kaidan ChatInfo). ChatPage sets `showDateHeader` for
        // the first message of each day.
        Elements.ChatInfo {
            Layout.alignment: Qt.AlignHCenter
            visible: message.showDateHeader
            text: message.dateLabel
        }

        // T45 system rows: centered pill, never a bubble.
        RowLayout {
            objectName: "systemRow"
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: message.isSystemRow

            Kirigami.Separator {
                Layout.fillWidth: true
            }
            Rectangle {
                radius: height / 2
                color: Kirigami.Theme.alternateBackgroundColor
                implicitWidth: systemLabel.implicitWidth + Kirigami.Units.largeSpacing * 2
                implicitHeight: systemLabel.implicitHeight + Kirigami.Units.smallSpacing

                QQC2.Label {
                    id: systemLabel
                    anchors.centerIn: parent
                    font: Kirigami.Theme.smallFont
                    color: Kirigami.Theme.disabledTextColor
                    text: message.body
                    Accessible.name: message.body
                }
            }
            Kirigami.Separator {
                Layout.fillWidth: true
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 0
            visible: !message.isSystemRow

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
                    visible: !message.isSystemRow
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

                // T50 hover actions pill (top corner opposite the
                // tail): quick react, reply, copy.
                Rectangle {
                    objectName: "hoverActions"
                    z: 5
                    anchors.top: parent.top
                    anchors.topMargin: Kirigami.Units.smallSpacing / 2
                    anchors.left: message.fromMe ? parent.left : undefined
                    anchors.leftMargin: Kirigami.Units.smallSpacing
                    anchors.right: message.fromMe ? undefined : parent.right
                    anchors.rightMargin: Kirigami.Units.smallSpacing
                    visible: message.hoverActionsVisible
                    radius: height / 2
                    color: Kirigami.Theme.backgroundColor
                    border.color: Kirigami.Theme.disabledTextColor
                    implicitWidth: hoverActionsRow.implicitWidth + Kirigami.Units.smallSpacing * 2
                    implicitHeight: hoverActionsRow.implicitHeight + Kirigami.Units.smallSpacing

                    RowLayout {
                        id: hoverActionsRow
                        anchors.centerIn: parent
                        spacing: Kirigami.Units.smallSpacing

                        QQC2.ToolButton {
                            id: hoverReactButton
                            objectName: "hoverReactButton"
                            text: "👍"
                            display: QQC2.AbstractButton.TextOnly
                            activeFocusOnTab: true
                            Accessible.name: i18nc("@info:accessibility", "React with thumbs up")
                            onClicked: message.reactRequested(message.msgId, "👍")
                        }

                        QQC2.ToolButton {
                            id: hoverReplyButton
                            objectName: "hoverReplyButton"
                            icon.name: "mail-reply-sender"
                            text: i18nc("@action:button", "Reply")
                            display: QQC2.AbstractButton.IconOnly
                            activeFocusOnTab: true
                            Accessible.name: i18nc("@info:accessibility", "Reply to this message")
                            onClicked: message.replyRequested(message.msgId, message.senderDisplay, message.body)
                        }

                        QQC2.ToolButton {
                            id: hoverCopyButton
                            objectName: "hoverCopyButton"
                            icon.name: "edit-copy"
                            text: i18nc("@action:button", "Copy")
                            display: QQC2.AbstractButton.IconOnly
                            activeFocusOnTab: true
                            Accessible.name: i18nc("@info:accessibility", "Copy message text")
                            onClicked: {
                                bubbleClipboard.text = message.body;
                                bubbleClipboard.selectAll();
                                bubbleClipboard.copy();
                            }
                        }
                    }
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
                        visible: !message.fromMe && message.isGroupChat && message.groupBegin && message.senderDisplay !== "" && !message.locked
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
                        visible: !message.locked && !message.isViewOnce && message.kind === "image"
                        mediaUrl: message.mediaUrl
                        thumbnail: message.mediaThumbnail
                        mediaProgress: message.mediaProgress
                        animated: message.mediaAnimated
                        mediaState: message.mediaState
                        caption: message.body
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onOpenRequested: message.mediaOpenRequested(message.msgId, message.kind, message.mediaId, message.mediaUrl, message.body)
                    }

                    Media.VideoContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.kind === "video"
                        mediaUrl: message.mediaUrl
                        thumbnail: message.mediaThumbnail
                        mediaProgress: message.mediaProgress
                        mediaDuration: message.mediaDuration
                        mediaState: message.mediaState
                        caption: message.body
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onOpenRequested: message.mediaOpenRequested(message.msgId, message.kind, message.mediaId, message.mediaUrl, message.body)
                    }

                    Media.AudioContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.kind === "audio"
                        mediaUrl: message.mediaUrl
                        mediaProgress: message.mediaProgress
                        mediaDuration: message.mediaDuration
                        mediaId: message.mediaId
                        waveform: message.mediaWaveform
                        mediaState: message.mediaState
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onPlayRequested: (id) => message.playRequested(id)
                        onPlayedRequested: message.playedRequested(message.msgId)
                        onRateRequested: (percent) => message.rateRequested(percent)
                    }

                    Media.FileContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.kind === "document"
                        fileName: message.body
                        mediaSize: message.mediaSize
                        mediaProgress: message.mediaProgress
                        mediaUrl: message.mediaUrl
                        caption: message.richData.caption ?? ""
                        cached: message.mediaUrl !== ""
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onOpenRequested: message.mediaOpenRequested(message.msgId, message.kind, message.mediaId, message.mediaUrl, message.body)
                    }

                    Media.StickerContent {
                        visible: !message.locked && !message.isViewOnce && message.kind === "sticker"
                        mediaUrl: message.mediaUrl
                        thumbnail: message.mediaThumbnail
                        mediaProgress: message.mediaProgress
                        packName: message.richData.pack ?? message.richData.stickerPackName ?? ""
                        onDownloadRequested: message.mediaDownloadRequested(message.mediaId)
                        onOpenRequested: message.mediaOpenRequested(message.msgId, message.kind, message.mediaId, message.mediaUrl, message.body)
                    }

                    // Task 20 rich branches: poll/event/location/contact
                    // cards from the `richData` model role (undefined until
                    // the bridge lot lands — every read defaults). Signal
                    // rows (`poll_vote`/`event_response`) never reach the
                    // timeline: the store folds them on intake.
                    // T57: conversation call-log row (kind `call` from
                    // the Task 32 projection); tap calls back.
                    QQC2.ItemDelegate {
                        Layout.fillWidth: true
                        visible: !message.locked && message.kind === "call"
                        icon.name: "call-start"
                        text: message.body
                        Accessible.name: i18nc("@info:accessibility", "Call back")
                        onClicked: message.callBackRequested(message.sender)
                    }

                    Rich.PollContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.kind === "poll"
                        question: message.body
                        options: message.richData.options ?? []
                        counts: message.richData.counts ?? []
                        totalVotes: message.richData.total ?? 0
                        // Bridge `myVote` is an index array (multi
                        // ballots included): first pick highlights,
                        // >1 entries mark the poll multi-choice.
                        myVote: {
                            const mv = message.richData.myVote ?? -1;
                            return Array.isArray(mv) ? (mv.length > 0 ? mv[0] : -1) : mv;
                        }
                        multiChoice: Array.isArray(message.richData.myVote) && message.richData.myVote.length > 1
                        onVoteRequested: (index) => message.pollVoteRequested(message.msgId, index)
                    }

                    Rich.EventContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.kind === "event"
                        eventName: message.body
                        description: message.richData.description ?? ""
                        startMs: message.richData.startMs ?? -1
                        endMs: message.richData.endMs ?? -1
                        locationName: message.richData.locationName ?? ""
                        joinLink: message.richData.joinLink ?? ""
                        goingCount: message.richData.going ?? 0
                        maybeCount: message.richData.maybe ?? 0
                        declinedCount: message.richData.declined ?? 0
                        myResponse: message.richData.myResponse ?? ""
                        latitude: message.richData.lat ?? 0
                        longitude: message.richData.lng ?? 0
                        mapsUrl: message.richData.mapsUrl ?? ""
                        onRespondRequested: (response) => message.eventRespondRequested(message.msgId, response)
                        onGuestsRequested: message.guestsRequested(message.msgId)
                    }

                    Rich.LocationContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.kind === "location"
                        placeName: message.body
                        address: message.richData.address ?? ""
                        latitude: message.richData.lat ?? 0
                        longitude: message.richData.lng ?? 0
                        mapsUrl: message.richData.mapsUrl ?? ""
                        liveLocation: message.richData.live === true
                    }

                    Rich.ContactCardContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.kind === "contact"
                        displayName: message.body
                        phones: message.richData.phones ?? []
                        vcards: message.richData.vcards ?? []
                        extraCount: Math.max(0, (message.richData.count ?? 1) - 1)
                        onOpenRequested: (jid) => message.contactCardOpenRequested(jid)
                    }

                    // T46 business display-only branch (template/
                    // buttons/list/interactive/nativeflow/carousel/
                    // product/payment kinds from the W2 projection).
                    Rich.BusinessContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.isBusinessKind
                        header: message.richData.header ?? ""
                        body: message.body
                        footer: message.richData.footer ?? ""
                        buttons: message.richData.buttons ?? []
                        productName: message.kind === "product" ? message.body : ""
                        isPayment: message.kind === "payment"
                    }

                    // Task 34 order card (kind `order`): fields ride the
                    // `richData` role; the token never reaches QML.
                    Rich.OrderContent {
                        Layout.fillWidth: true
                        visible: !message.locked && !message.isViewOnce && message.kind === "order"
                        orderId: message.orderId
                        orderStatus: message.orderStatus
                        title: message.richData.title ?? message.body
                        message: message.richData.message ?? ""
                        itemCount: message.richData.itemCount ?? 0
                        totalText: message.richData.totalText ?? ""
                        onRefreshRequested: message.orderRefreshRequested(message.msgId)
                    }

                    Rich.ViewOnceContent {
                        Layout.fillWidth: true
                        visible: !message.locked && message.isViewOnce
                        innerKind: message.kind
                        opened: message.viewOnceOpened
                        onOpenRequested: message.viewOnceOpenRequested(message.msgId)
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        id: bodyLabel
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        wrapMode: Text.Wrap
                        visible: {
                            if (message.locked || message.kind === "revoked")
                                return true;
                            // Rich branches (Task 20) render the body
                            // themselves; view-once rows show the
                            // placeholder instead of any inner text.
                            if (message.isViewOnce)
                                return false;
                            if (["poll", "event", "location", "contact", "order", "call"].indexOf(message.kind) !== -1)
                                return false;
                            if (message.isBusinessKind)
                                return false;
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
                        Layout.alignment: Qt.AlignBottom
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

                        // Failed-send retry (M-I6): only failed rows
                        // carry it; ChatPage drives retryMessage.
                        QQC2.ToolButton {
                            objectName: "retryButton"
                            visible: message.status === "failed" && !message.locked
                            icon.name: "view-refresh"
                            text: i18nc("@action:button", "Retry")
                            display: QQC2.AbstractButton.IconOnly
                            Accessible.name: i18nc("@info:accessibility", "Retry sending this message")
                            onClicked: message.retryRequested(message.msgId)
                        }

                        // T45 view-once consumed seal.
                        Kirigami.Icon {
                            objectName: "viewOnceSeal"
                            Layout.preferredWidth: Kirigami.Units.iconSizes.small
                            Layout.preferredHeight: Kirigami.Units.iconSizes.small
                            source: "object-locked"
                            visible: message.isViewOnce && message.viewOnceOpened && !message.locked
                            Accessible.name: message.loc("Opened")
                        }

                        // T45 listened seal (played voice notes).
                        Kirigami.Icon {
                            objectName: "listenedSeal"
                            Layout.preferredWidth: Kirigami.Units.iconSizes.small
                            Layout.preferredHeight: Kirigami.Units.iconSizes.small
                            source: "audio-input-microphone"
                            visible: message.played && message.kind === "audio" && !message.locked
                            Accessible.name: message.loc("Listened")
                        }

                        // T45 ticks: Kirigami.Icon per status role
                        // (pending/failed and sent/server_ack distinct),
                        // blue for read/played via the highlight token.
                        Kirigami.Icon {
                            objectName: "tickIcon"
                            Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                            Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                            visible: message.fromMe && !message.locked
                            source: message.tickIconName(message.status)
                            color: (message.status === "read" || message.status === "played") ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
                            Accessible.name: message.tickAccessibleName()
                        }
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

                    // T46 remainder: tap the pill for who reacted.
                    MouseArea {
                        objectName: "reactionPillArea"
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        Accessible.name: i18nc("@info:accessibility", "See who reacted")
                        onClicked: message.reactionDetailRequested(message.msgId)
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
