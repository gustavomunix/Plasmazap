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
// C-spec §7): fixed-height row with a gridUnit*2.5 avatar, semibold name,
// WhatsApp time column and a single-line preview with ticks and unread
// badge. Rows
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
    readonly property bool isGroup: delegate.kind === "group" || delegate.kind === "community"
    readonly property bool hasRealName: !delegate.isFallbackName

    // WhatsApp time column: today HH:mm (locale), Yesterday, weekday for the
    // last 7 days, short date otherwise. Green only while unread.
    function chatTime(ts) {
        if (!(ts > 0))
            return "";
        const day = new Date(ts * 1000);
        const now = new Date();
        const midnight = new Date(now);
        midnight.setHours(0, 0, 0, 0);
        const dayMidnight = new Date(day);
        dayMidnight.setHours(0, 0, 0, 0);
        const diff = Math.round((midnight - dayMidnight) / 86400000);
        if (diff <= 0)
            return Qt.formatTime(day, Qt.LocaleShortFormat);
        if (diff === 1)
            return i18nc("@info", "Yesterday");
        if (diff < 7)
            return Qt.formatDate(day, Qt.locale(), "dddd");
        return Qt.formatDate(day, Qt.LocaleShortDate);
    }

    visible: searchVisible
    // Fixed row height (~4.5 grid units); layouts honor implicitHeight
    // while the ListView uses the explicit height binding.
    implicitHeight: Kirigami.Units.gridUnit * 4.5
    height: searchVisible ? implicitHeight : 0
    highlighted: ListView.isCurrentItem
    Accessible.name: delegate.displayTitle

    contentItem: RowLayout {
        spacing: Kirigami.Units.largeSpacing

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
                    // Fixed narrow date column: every row reserves the same
                    // width so the name column elides consistently. Type per
                    // Kaidan RosterItemDelegate (disabled colour, light
                    // weight, default font at 0.95); unread rows go green.
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 4
                    Layout.maximumWidth: Kirigami.Units.gridUnit * 4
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

                // Own-message tick before the preview (C-spec §7): a Breeze
                // icon, never an emoji glyph. The model exposes no read
                // state yet, so a sent tick is shown; TODO: swap to a
                // read-state icon once a message-status role lands.
                Kirigami.Icon {
                    Layout.alignment: Qt.AlignVCenter
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                    source: "mail-sent-symbolic"
                    visible: delegate.lastIsOwn && delegate.lastPreview !== "" && !delegate.isLocked
                    Accessible.name: i18nc("@info:accessibility", "Sent")
                }

                // Preview prefix (Kaidan RosterItemDelegate idiom: "You:" for
                // own messages, "<sender>:" for group peers).
                QQC2.Label {
                    visible: text !== ""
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
                    color: delegate.lastPreview !== "" ? Kirigami.Theme.textColor : Kirigami.Theme.disabledTextColor
                    font.weight: delegate.lastPreview !== "" && delegate.unreadCount > 0 ? Font.Normal : Font.Light
                    font.italic: delegate.lastPreview === ""
                    text: {
                        if (delegate.isLocked)
                            return i18nc("@info", "Unlock to view this chat");
                        if (delegate.lastPreview !== "")
                            return delegate.lastPreview;
                        return i18nc("@info", "No messages yet");
                    }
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
                    Accessible.name: delegate.isLocked ? "" : i18nc("@info:accessibility", "%1 unread messages", Math.round(delegate.unreadCount))
                }
            }
        }
    }

    // Hairline between rows (C-spec §7).
    Kirigami.Separator {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        visible: delegate.searchVisible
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
