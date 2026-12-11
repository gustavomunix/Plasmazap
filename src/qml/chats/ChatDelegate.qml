// SPDX-FileCopyrightText: 2017 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2019 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: 2022 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2022 Bhavy Airi <airiragahv@gmail.com>
// SPDX-FileCopyrightText: 2023 Filipe Azevedo <pasnox@gmail.com>
// SPDX-FileCopyrightText: 2023 Tibor Csötönyi <work@taibsu.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// One chat row (Kaidan RosterItemDelegate structure, macOS presentation per
// C-spec §7): content-height row with a gridUnit*2.5 avatar, semibold name,
// WhatsApp time column and a single-line preview with ticks and unread
// badge. No separators between rows (Kaidan has none). Rows
// without a real name show a person/group icon, never phone-derived
// initials. The new model roles (displayName, lastMessage, lastMessageIsOwn,
// lastMessageSenderName, isFallbackName) land in parallel, so they are read
// through guarded access and degrade without warnings until the backend
// provides them. Locked rows render obscured.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

import "../elements" as Elements
import "ChatTime.js" as ChatTime

QQC2.ItemDelegate {
    id: delegate

    signal chatOpened(string jid, string name, string avatarUrl, bool isGroup)
    signal unlockRequested(string jid)
    signal contextRequested(string jid, bool locked, bool pinned, bool muted, bool archived, bool favorite, bool hasUnread)

    required property string jid
    required property string name
    required property string kind
    required property double lastTs
    required property double unreadCount
    required property bool isMuted
    required property bool isLocked
    required property bool pinned
    required property bool archived
    required property bool favorite
    // Exposes the row object so roles the backend does not provide yet read as undefined.
    required property var model
    required property int index
    property bool searchVisible: true
    property string searchText: ""

    // Phone-number fallback: the user part of the JID ("alice" from
    // "alice@s.whatsapp.net"), used when no display name is available.
    readonly property string phoneFallback: {
        const at = delegate.jid.indexOf("@");
        const bare = at >= 0 ? delegate.jid.slice(0, at) : delegate.jid;
        const colon = bare.indexOf(":");
        return colon >= 0 ? bare.slice(colon + 1) : bare;
    }

    // Title: the new displayName role when present, else the legacy name,
    // else the phone number. "Locked chat" only while locked.
    readonly property string displayTitle: {
        if (delegate.isLocked)
            return i18nc("@info", "Locked chat");
        const display = delegate.model.displayName ?? "";
        if (display !== "")
            return display;
        if (delegate.name !== "")
            return delegate.name;
        return delegate.phoneFallback;
    }

    // Guarded preview: these roles land in parallel and read as undefined
    // until the backend provides them. `isFallbackName` defaults to true so
    // unknown rows never render phone-derived initials.
    readonly property string lastPreview: delegate.model.lastMessage ?? ""
    readonly property bool lastIsOwn: delegate.model.lastMessageIsOwn ?? false
    readonly property string lastSender: delegate.model.lastMessageSenderName ?? ""
    readonly property bool isFallbackName: delegate.model.isFallbackName ?? true
    // Cached picture (`file://` URL, "") from the Task 5 `avatarUrl` role;
    // "" until the backend provides it. Locked rows hide it like every
    // other preview role.
    readonly property string avatarUrl: delegate.model.avatarUrl ?? ""
    // Label chips (Task 32): the Task 31 `labelNames`/`labelColors` roles,
    // parallel QStringLists. Locked rows hide them like every other role
    // (the model empties them too; the guard here keeps probes honest).
    readonly property var labelNames: delegate.isLocked ? [] : (delegate.model.labelNames ?? [])
    readonly property var labelColors: delegate.isLocked ? [] : (delegate.model.labelColors ?? [])
    readonly property bool isGroup: delegate.kind === "group" || delegate.kind === "community"
    readonly property bool hasRealName: !delegate.isFallbackName

    // WhatsApp time column (buckets from ChatTime.dateKind, tested in
    // tests/tst_ChatTime.qml): today HH:mm (locale), Yesterday, SHORT
    // weekday name within 7 days, short locale date otherwise — the full
    // names stole the name's width. Green only while unread. NOTE: the
    // custom format must use the 2-arg Qt.formatDate(day, "ddd") form: the
    // 3-arg (day, Qt.locale(), "ddd") overload does not exist and silently
    // falls back to the long date ("domingo, 6 de dezembro de 2026").
    function chatTime(ts) {
        const day = new Date(ts * 1000);
        switch (ChatTime.dateKind(ts, Date.now())) {
        case 1:
            return Qt.formatTime(day, Qt.LocaleShortFormat);
        case 2:
            return i18nc("@info", "Yesterday");
        case 3:
            return Qt.formatDate(day, "ddd");
        case 4:
            return Qt.formatDate(day, Qt.LocaleShortDate);
        default:
            return "";
        }
    }

    // T43 guarded i18n (bare qmltestrunner has no ki18n context).
    function loc(fmt, arg) {
        if (typeof i18nc === "function")
            return arg === undefined ? i18nc("@info", fmt) : i18nc("@info", fmt, arg);
        return arg === undefined ? fmt : fmt.replace("%1", arg);
    }

    // T43 rich preview roles (Task 37 bridge): kind precedence is
    // typing > draft > message; previewText carries the bridge label
    // (`(You) …`, `Voice m:ss`, media glyphs); draft is trimmed here.
    readonly property string previewKind: delegate.isLocked ? "" : (delegate.model.previewKind ?? "")
    readonly property string draftText: delegate.isLocked ? "" : (delegate.model.draft ?? "")
    readonly property string previewBody: delegate.model.previewText ?? delegate.lastPreview
    readonly property string lastStatus: delegate.isLocked ? "" : (delegate.model.lastMessageStatus ?? "")
    readonly property bool isChannel: delegate.isLocked ? false : (delegate.model.isChannel ?? false)
    readonly property int unreadMention: delegate.isLocked ? 0 : (delegate.model.unreadMention ?? 0)
    readonly property string parentCommunity: delegate.model.parentCommunity ?? ""

    function previewLine() {
        if (delegate.isLocked)
            return delegate.loc("Unlock to view this chat");
        if (delegate.previewKind === "typing")
            return delegate.loc("typing…");
        if (delegate.previewKind === "recording")
            return delegate.loc("recording audio…");
        const draft = delegate.draftText.trim();
        if (delegate.previewKind === "draft" && draft !== "")
            return delegate.loc("Draft: %1", draft);
        if (delegate.previewBody !== "")
            return delegate.previewBody;
        return delegate.loc("No messages yet");
    }

    readonly property bool previewIsTyping: delegate.previewKind === "typing" || delegate.previewKind === "recording"
    readonly property bool previewIsDraft: delegate.previewKind === "draft" && delegate.draftText.trim() !== ""

    // T43 ticks from the real last-message status (Task 37 role).
    function tickIcon(status) {
        return status === "failed" ? "dialog-error" : "emblem-ok-symbolic";
    }
    function tickLabel(status) {
        switch (status) {
        case "read": return delegate.loc("Read");
        case "played": return delegate.loc("Listened");
        case "delivered": return delegate.loc("Delivered");
        case "server_ack": return delegate.loc("Received by server");
        case "failed": return delegate.loc("Send failed");
        case "pending": return delegate.loc("Sending");
        default: return delegate.loc("Sent");
        }
    }

    // Label dot colour: the wire carries only a palette index (0..21,
    // no RGB), so the dot cycles Theme roles instead of hardcoding the
    // WhatsApp palette (repo rule: colours come from Kirigami.Theme).
    function labelDotColor(colorText) {
        const roles = [Kirigami.Theme.highlightColor, Kirigami.Theme.positiveTextColor, Kirigami.Theme.textColor, Kirigami.Theme.disabledTextColor, Kirigami.Theme.negativeTextColor];
        let idx = parseInt(colorText ?? "", 10);
        if (isNaN(idx))
            idx = 0;
        return roles[Math.abs(idx) % roles.length];
    }

    visible: searchVisible
    // Content-driven height (Kaidan ClickableItemDelegate idiom: avatar +
    // delegate paddings define the row); the explicit binding only collapses
    // filtered-out rows.
    height: searchVisible ? implicitHeight : 0
    highlighted: ListView.isCurrentItem
    Accessible.name: delegate.displayTitle

    contentItem: RowLayout {
        spacing: Kirigami.Units.largeSpacing

        // T43 community child rows indent under their parent.
        Item {
            Layout.preferredWidth: Kirigami.Units.largeSpacing
            Layout.preferredHeight: 1
            visible: delegate.parentCommunity !== ""
        }

        // Round picture (Kaidan RosterItemDelegate row size:
        // font-relative gridUnit*2.5 so it tracks large-text settings):
        // cached picture when the row has one, initials for real names,
        // person/group icon otherwise — never initials taken from a phone
        // number. Locked rows show the lock instead.
        Elements.Avatar {
            Layout.alignment: Qt.AlignVCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
            avatarUrl: delegate.isLocked ? "" : delegate.avatarUrl
            displayName: delegate.hasRealName ? delegate.displayTitle : ""
            isGroup: delegate.isGroup
            visible: !delegate.isLocked
        }
        Kirigami.Icon {
            Layout.alignment: Qt.AlignVCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
            source: "object-locked"
            visible: delegate.isLocked
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignVCenter
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Icon {
                    source: "system-users-symbolic"
                    Layout.preferredWidth: nameLabel.height
                    Layout.preferredHeight: nameLabel.height
                    visible: delegate.isGroup
                    Accessible.name: i18nc("@info:accessibility", "Group chat")
                }

                Kirigami.Icon {
                    source: "news-subscribe"
                    Layout.preferredWidth: nameLabel.height
                    Layout.preferredHeight: nameLabel.height
                    visible: delegate.isChannel
                    Accessible.name: delegate.loc("Channel")
                }

                Kirigami.Heading {
                    id: nameLabel
                    Layout.fillWidth: true
                    level: 4
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    font.weight: delegate.unreadCount > 0 ? Font.Medium : Font.Normal
                    text: delegate.displayTitle
                }

                QQC2.Label {
                    // Date sized to its content (Kaidan RosterItemDelegate:
                    // no fixed column, text sized by the formatted string),
                    // capped at ~40% of the row so it never elides the name
                    // below ~60%. Type per Kaidan (disabled colour, light
                    // weight, default font at 0.95); unread rows go green.
                    Layout.maximumWidth: Math.max(Kirigami.Units.gridUnit * 3, delegate.width * 0.4)
                    horizontalAlignment: Text.AlignRight
                    elide: Text.ElideRight
                    color: delegate.unreadCount > 0 ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.disabledTextColor
                    font.weight: delegate.unreadCount > 0 ? Font.Medium : Font.Light
                    font.pixelSize: Kirigami.Theme.defaultFont.pixelSize * 0.95
                    text: delegate.chatTime(delegate.lastTs)
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                // Own-message tick before the preview (C-spec §7): Kaidan's
                // message-state icon (MessageModel DeliveryStateIcon for
                // Sent/Delivered), never an emoji glyph or a queued-mail
                // glyph. The model exposes no read state yet, so every own
                // message shows the sent tick; TODO: tint with
                // Theme.focusColor once a message-status role lands.
                Kirigami.Icon {
                    Layout.alignment: Qt.AlignVCenter
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                    source: delegate.tickIcon(delegate.lastStatus)
                    color: (delegate.lastStatus === "read" || delegate.lastStatus === "played") ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
                    visible: delegate.lastIsOwn && delegate.lastPreview !== "" && !delegate.isLocked && !delegate.previewIsTyping
                    Accessible.name: delegate.tickLabel(delegate.lastStatus)
                }

                // Preview prefix (Kaidan RosterItemDelegate idiom: "You:" for
                // own messages, "<sender>:" for group peers).
                // Prefix only on the fallback path: previewText already
                // carries `(You) …` / sender prefixes from the bridge.
                QQC2.Label {
                    visible: text !== "" && !delegate.previewIsTyping && !delegate.previewIsDraft
                             && (delegate.model.previewText === undefined || delegate.model.previewText === "")
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    Layout.maximumWidth: Kirigami.Units.gridUnit * 6
                    // Keep the gap to the preview constant whether the
                    // prefix elides or not (Kaidan RosterItemDelegate idiom).
                    Layout.rightMargin: implicitWidth > width ? -Kirigami.Units.smallSpacing : 0
                    color: Kirigami.Theme.disabledTextColor
                    text: {
                        if (delegate.lastPreview === "")
                            return "";
                        if (delegate.lastIsOwn)
                            return i18nc("@info:prefix", "You:");
                        if (delegate.lastSender !== "")
                            return i18nc("@info:prefix", "%1:", delegate.lastSender);
                        return "";
                    }
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    wrapMode: Text.NoWrap
                    color: {
                        if (delegate.previewIsTyping)
                            return Kirigami.Theme.positiveTextColor;
                        if (delegate.previewIsDraft)
                            return Kirigami.Theme.negativeTextColor;
                        return delegate.lastPreview !== "" ? Kirigami.Theme.textColor : Kirigami.Theme.disabledTextColor;
                    }
                    font.weight: delegate.lastPreview !== "" && delegate.unreadCount > 0 ? Font.Normal : Font.Light
                    font.italic: delegate.lastPreview === "" && !delegate.previewIsTyping
                    text: delegate.previewLine()
                }

                // T43 mention seal (@) for unread mentions.
                QQC2.Label {
                    Layout.alignment: Qt.AlignVCenter
                    visible: delegate.unreadMention > 0 && !delegate.isLocked
                    font.weight: Font.Bold
                    color: Kirigami.Theme.highlightColor
                    text: "@"
                    Accessible.name: (typeof i18ncp === "function" ? i18ncp("@info:accessibility", "%1 unread mention", "%1 unread mentions", delegate.unreadMention) : delegate.loc("%1 unread mentions", delegate.unreadMention))
                }

                Kirigami.Icon {
                    source: "pin-symbolic"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    visible: delegate.pinned && !delegate.isLocked
                    Accessible.name: i18nc("@info:accessibility", "Pinned")
                }

                Kirigami.Icon {
                    source: "notifications-disabled-symbolic"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    visible: delegate.isMuted && !delegate.isLocked
                    Accessible.name: i18nc("@info:accessibility", "Muted")
                }

                // Unread counter pill (Kaidan MessageCounter: accent fill,
                // muted chats dimmed), capped at 99+ like the macOS app.
                // Locked rows hide the count: the cover owns that state.
                Elements.MessageCounter {
                    count: delegate.isLocked ? 0 : Math.round(delegate.unreadCount)
                    muted: delegate.isMuted
                    maxCount: 99
                    Accessible.name: delegate.isLocked ? "" : (typeof i18ncp === "function" ? i18ncp("@info:accessibility", "%1 unread message", "%1 unread messages", Math.round(delegate.unreadCount)) : i18nc("@info:accessibility", "%1 unread messages", Math.round(delegate.unreadCount)))
                }
            }

            // Label chips (Task 32, WhatsApp macOS: colour dot + name):
            // pill rows per Kaidan ChatInfo/MessageCounter idiom (radius
            // height/2, Theme roles, smallFont). Capped at three chips
            // plus a "+N more" tail so a heavily labelled row keeps its
            // height. Hidden entirely without labels.
            RowLayout {
                id: labelChips
                objectName: "labelChips"
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                visible: delegate.labelNames.length > 0

                Repeater {
                    model: delegate.labelNames.slice(0, 3)
                    delegate: Rectangle {
                        required property string modelData
                        required property int index
                        objectName: "labelChip"
                        property string chipText: modelData
                        radius: height / 2
                        color: Kirigami.Theme.alternateBackgroundColor
                        implicitWidth: chipInner.implicitWidth + Kirigami.Units.smallSpacing * 2
                        implicitHeight: chipInner.implicitHeight + Kirigami.Units.smallSpacing
                        Accessible.name: i18nc("@info:accessibility", "Label %1", modelData)

                        RowLayout {
                            id: chipInner
                            anchors.fill: parent
                            anchors.leftMargin: Kirigami.Units.smallSpacing
                            anchors.rightMargin: Kirigami.Units.smallSpacing
                            spacing: Kirigami.Units.smallSpacing

                            Rectangle {
                                Layout.preferredWidth: Kirigami.Units.smallSpacing
                                Layout.preferredHeight: Kirigami.Units.smallSpacing
                                Layout.alignment: Qt.AlignVCenter
                                radius: width / 2
                                color: delegate.labelDotColor(delegate.labelColors[index] ?? "")
                            }

                            QQC2.Label {
                                Layout.maximumWidth: Kirigami.Units.gridUnit * 6
                                elide: Text.ElideRight
                                font: Kirigami.Theme.smallFont
                                text: modelData
                            }
                        }
                    }
                }

                QQC2.Label {
                    visible: delegate.labelNames.length > 3
                    font: Kirigami.Theme.smallFont
                    color: Kirigami.Theme.disabledTextColor
                    text: i18nc("@info", "+%1 more", delegate.labelNames.length - 3)
                }

                Item {
                    Layout.fillWidth: true
                }
            }
        }
    }

    // Obscuring overlay while locked (blur-equivalent without effect imports).
    Rectangle {
        anchors.fill: parent
        color: Kirigami.Theme.backgroundColor
        opacity: 0.72
        visible: delegate.isLocked
    }
    Kirigami.Icon {
        anchors.centerIn: parent
        width: Kirigami.Units.iconSizes.large
        height: Kirigami.Units.iconSizes.large
        source: "object-locked"
        visible: delegate.isLocked
        Accessible.name: i18nc("@info:accessibility", "Locked. Activate to unlock.")
    }

    onClicked: {
        if (delegate.isLocked)
            delegate.unlockRequested(delegate.jid);
        else
            delegate.chatOpened(delegate.jid, delegate.displayTitle, delegate.avatarUrl, delegate.isGroup);
    }
    function requestContext() {
        delegate.contextRequested(delegate.jid, delegate.isLocked, delegate.pinned, delegate.isMuted, delegate.archived, delegate.favorite, delegate.unreadCount > 0);
    }

    onPressAndHold: delegate.requestContext()

    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: delegate.requestContext()
    }
}
