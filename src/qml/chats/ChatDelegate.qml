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
// fallback, group icon + bold name + time on the first row, last-message
// preview with unread counter (Kaidan MessageCounter) on the second. The
// model exposes no preview roles yet, so preview/prefix read them via
// guarded access (model.lastMessage ?? …) and degrade without warnings
// until the backend provides them. Locked rows render obscured.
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

    // Guarded preview: these roles do not exist yet and read as undefined.
    readonly property string lastPreview: model.lastMessage ?? ""
    readonly property bool lastIsDraft: model.lastMessageIsDraft ?? false
    readonly property bool lastIsOwn: model.lastMessageIsOwn ?? false
    readonly property string lastSender: model.lastMessageGroupChatSenderName ?? ""
    readonly property bool isGroup: delegate.kind === "group" || delegate.kind === "community"

    visible: searchVisible
    height: searchVisible ? implicitHeight : 0
    Accessible.name: isLocked ? i18nc("@info:accessibility", "Locked chat") : name

    contentItem: RowLayout {
        spacing: Kirigami.Units.largeSpacing

        Components.Avatar {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            name: delegate.isLocked ? "" : delegate.name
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
                    source: "system-users"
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
                    text: delegate.name !== "" ? delegate.name : i18nc("@info", "Locked chat")
                }

                QQC2.Label {
                    color: Kirigami.Theme.disabledTextColor
                    font.weight: Font.Light
                    text: delegate.lastTs > 0 ? Qt.formatDateTime(new Date(delegate.lastTs * 1000), Qt.SystemLocaleShortDate) : ""
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                // Preview prefix (Draft:/Me:/sender:) lights up once the
                // backend provides the roles; empty until then.
                QQC2.Label {
                    visible: text !== ""
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    Layout.maximumWidth: Kirigami.Units.gridUnit * 6
                    color: delegate.lastIsDraft ? Kirigami.Theme.activeTextColor : Kirigami.Theme.disabledTextColor
                    font.italic: delegate.lastIsDraft
                    text: {
                        if (delegate.lastIsDraft)
                            return i18nc("@info:prefix", "Draft:");
                        if (delegate.lastIsOwn)
                            return i18nc("@info:prefix", "Me:");
                        if (delegate.lastSender !== "")
                            return i18nc("@info:prefix", "%1:", delegate.lastSender);
                        return "";
                    }
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    color: delegate.lastIsDraft ? Kirigami.Theme.activeTextColor : Kirigami.Theme.disabledTextColor
                    font.italic: !delegate.isLocked && delegate.lastPreview === "" && delegate.lastTs <= 0
                    text: {
                        if (delegate.isLocked)
                            return i18nc("@info", "Unlock to view this chat");
                        if (delegate.lastPreview !== "")
                            return delegate.lastPreview;
                        if (delegate.lastTs <= 0)
                            return i18nc("@info", "No messages yet");
                        return delegate.kind;
                    }
                }

                Kirigami.Icon {
                    source: "pin"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    visible: delegate.pinned
                    Accessible.name: i18nc("@info:accessibility", "Pinned")
                }

                Kirigami.Icon {
                    source: "audio-volume-muted"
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
            delegate.chatOpened(delegate.jid, delegate.name);
    }
    onPressAndHold: delegate.contextRequested(delegate.jid, delegate.isLocked)

    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: delegate.contextRequested(delegate.jid, delegate.isLocked)
    }
}
