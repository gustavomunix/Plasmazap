// SPDX-FileCopyrightText: 2017 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2019 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: 2022 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2022 Bhavy Airi <airiragahv@gmail.com>
// SPDX-FileCopyrightText: 2023 Filipe Azevedo <pasnox@gmail.com>
// SPDX-FileCopyrightText: 2023 Tibor Csötönyi <work@taibsu.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// One chat row (Kaidan RosterItemDelegate structure): avatar with initials
// fallback, group icon + bold name + small time on the first row, last-message
// preview with unread counter (Kaidan MessageCounter) on the second. The new
// model roles (displayName, lastMessage, lastMessageIsOwn,
// lastMessageSenderName) land in parallel, so they are read through guarded
// access (model.lastMessage ?? …) and degrade without warnings until the
// backend provides them. Locked rows render obscured.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.components as Components

import "../elements" as Elements

QQC2.ItemDelegate {
    id: delegate

    signal chatOpened(string jid, string name)
    signal unlockRequested(string jid)
    signal contextRequested(string jid, bool locked)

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
    // until the backend provides them.
    readonly property string lastPreview: delegate.model.lastMessage ?? ""
    readonly property bool lastIsOwn: delegate.model.lastMessageIsOwn ?? false
    readonly property string lastSender: delegate.model.lastMessageSenderName ?? ""
    readonly property bool isGroup: delegate.kind === "group" || delegate.kind === "community"

    visible: searchVisible
    height: searchVisible ? implicitHeight : 0
    Accessible.name: delegate.displayTitle

    contentItem: RowLayout {
        spacing: Kirigami.Units.largeSpacing

        Components.Avatar {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            name: delegate.displayTitle
            visible: !delegate.isLocked
        }
        Kirigami.Icon {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            source: "object-locked"
            visible: delegate.isLocked
        }

        ColumnLayout {
            Layout.fillWidth: true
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
                    color: Kirigami.Theme.disabledTextColor
                    font.weight: Font.Light
                    font.pixelSize: Kirigami.Theme.defaultFont.pixelSize * 0.95
                    text: delegate.lastTs > 0 ? Qt.formatDateTime(new Date(delegate.lastTs * 1000), Qt.SystemLocaleShortDate) : ""
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                // Preview prefix (Kaidan RosterItemDelegate idiom: "You:" for
                // own messages, "<sender>:" for group peers).
                QQC2.Label {
                    visible: text !== ""
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    Layout.maximumWidth: Kirigami.Units.gridUnit * 6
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
                    visible: delegate.pinned
                    Accessible.name: i18nc("@info:accessibility", "Pinned")
                }

                Kirigami.Icon {
                    source: "notifications-disabled-symbolic"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    visible: delegate.isMuted
                    Accessible.name: i18nc("@info:accessibility", "Muted")
                }

                // Unread counter pill (Kaidan MessageCounter: accent fill,
                // muted chats dimmed).
                Elements.MessageCounter {
                    count: Math.round(delegate.unreadCount)
                    muted: delegate.isMuted
                    Accessible.name: i18nc("@info:accessibility", "%1 unread messages", Math.round(delegate.unreadCount))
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
        width: Kirigami.Units.gridUnit * 2
        height: Kirigami.Units.gridUnit * 2
        source: "object-locked"
        visible: delegate.isLocked
        Accessible.name: i18nc("@info:accessibility", "Locked. Activate to unlock.")
    }

    onClicked: {
        if (delegate.isLocked)
            delegate.unlockRequested(delegate.jid);
        else
            delegate.chatOpened(delegate.jid, delegate.displayTitle);
    }
    onPressAndHold: delegate.contextRequested(delegate.jid, delegate.isLocked)

    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: delegate.contextRequested(delegate.jid, delegate.isLocked)
    }
}
