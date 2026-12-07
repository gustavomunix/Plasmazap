// SPDX-License-Identifier: GPL-3.0-or-later
// One chat row (Kaidan RosterItemDelegate structure, NeoChat RoomDelegate
// chrome). Locked rows render obscured until `unlockChat`: the store already
// blanks the name, so the delegate covers the whole row plus a lock marker.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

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
    property bool searchVisible: true
    property string searchText: ""

    visible: searchVisible
    height: searchVisible ? implicitHeight : 0
    Accessible.name: isLocked ? i18nc("@info:accessibility", "Locked chat") : name

    contentItem: RowLayout {
        spacing: Kirigami.Units.largeSpacing

        // Initial circle (avatar images have no QML provider in P1; the
        // store blanks locked names, so locked rows show a lock marker).
        Rectangle {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            radius: width / 2
            color: Kirigami.Theme.alternateBaseColor
            border.color: Kirigami.Theme.disabledTextColor
            QQC2.Label {
                anchors.centerIn: parent
                visible: !delegate.isLocked
                text: delegate.name !== "" ? delegate.name.charAt(0).toUpperCase() : "?"
            }
            Kirigami.Icon {
                anchors.centerIn: parent
                width: Kirigami.Units.gridUnit
                height: Kirigami.Units.gridUnit
                source: "object-locked"
                visible: delegate.isLocked
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label {
                    Layout.fillWidth: true
                    font.bold: delegate.unreadCount > 0
                    elide: Text.ElideRight
                    text: delegate.name !== "" ? delegate.name : i18nc("@info", "Locked chat")
                }

                QQC2.Label {
                    visible: delegate.pinned
                    text: "📌"
                    Accessible.name: i18nc("@info:accessibility", "Pinned")
                }

                QQC2.Label {
                    visible: delegate.isMuted
                    text: "🔇"
                    Accessible.name: i18nc("@info:accessibility", "Muted")
                }

                QQC2.Label {
                    color: Kirigami.Theme.disabledTextColor
                    text: delegate.lastTs > 0 ? Qt.formatDateTime(new Date(delegate.lastTs * 1000), Qt.SystemLocaleShortDate) : ""
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                color: Kirigami.Theme.disabledTextColor
                text: delegate.isLocked ? i18nc("@info", "Unlock to view this chat") : delegate.kind
            }
        }

        Rectangle {
            Layout.preferredWidth: badgeText.implicitWidth + Kirigami.Units.smallSpacing
            Layout.preferredHeight: Kirigami.Units.gridUnit
            radius: height / 2
            color: Kirigami.Theme.highlightColor
            visible: delegate.unreadCount > 0
            QQC2.Label {
                id: badgeText
                anchors.centerIn: parent
                text: delegate.unreadCount > 99 ? i18nc("@info", "99+") : String(Math.round(delegate.unreadCount))
                color: Kirigami.Theme.highlightedTextColor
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

    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: delegate.contextRequested(delegate.jid, delegate.isLocked)
    }
}
