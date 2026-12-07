// SPDX-License-Identifier: GPL-3.0-or-later
// Vertical section rail (Kaidan structure: narrow icon rail; NeoChat chrome:
// labelled entries with an unread badge when wide). Non-chat sections land
// with later lots; selecting one only reports it via `sectionSelected`.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Kirigami.Page {
    id: rail

    signal sectionSelected(string section)

    property string currentSection: "chats"
    property int unreadCount: 0
    // Wide shells (≥65 grid units) show labels; narrower shells are icon-only
    // with tooltips (plan Task 11 adaptive widths).
    property bool labelled: true
    property string profileName: ""

    implicitWidth: Kirigami.Units.gridUnit * (labelled ? 11 : 3)
    implicitHeight: layout.implicitHeight

    Accessible.name: i18nc("@info:accessibility", "Sections")

    ColumnLayout {
        id: layout
        anchors.fill: parent
        spacing: Kirigami.Units.smallSpacing

        Repeater {
            id: sections
            model: [
                { section: "chats", icon: "dialog-messages", label: i18nc("@action:button", "Chats") },
                { section: "updates", icon: "view-refresh", label: i18nc("@action:button", "Updates") },
                { section: "communities", icon: "system-users", label: i18nc("@action:button", "Communities") },
                { section: "calls", icon: "call-start", label: i18nc("@action:button", "Calls") },
                { section: "media", icon: "folder-pictures", label: i18nc("@action:button", "Media") }
            ]
            delegate: QQC2.ToolButton {
                id: entry
                required property var modelData
                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit * 2
                checkable: true
                checked: rail.currentSection === modelData.section
                icon.name: modelData.icon
                text: rail.labelled ? modelData.label : ""
                display: rail.labelled ? QQC2.AbstractButton.TextBesideIcon : QQC2.AbstractButton.IconOnly
                QQC2.ToolTip.text: modelData.label
                QQC2.ToolTip.visible: !rail.labelled && hovered
                Accessible.name: modelData.label
                onClicked: rail.sectionSelected(modelData.section)

                // Unread badge on the Chats entry (theme roles only).
                Rectangle {
                    anchors.top: parent.top
                    anchors.right: parent.right
                    anchors.margins: Kirigami.Units.smallSpacing
                    width: badgeLabel.implicitWidth + Kirigami.Units.smallSpacing
                    height: Kirigami.Units.gridUnit
                    radius: height / 2
                    color: Kirigami.Theme.highlightColor
                    visible: entry.modelData.section === "chats" && rail.unreadCount > 0
                    QQC2.Label {
                        id: badgeLabel
                        anchors.centerIn: parent
                        text: rail.unreadCount > 99 ? i18nc("@info", "99+") : String(rail.unreadCount)
                        color: Kirigami.Theme.highlightedTextColor
                    }
                }
            }
        }

        QQC2.ToolSeparator {
            Layout.fillWidth: true
            orientation: Qt.Horizontal
        }

        QQC2.ToolButton {
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            icon.name: "folder-locked"
            text: rail.labelled ? i18nc("@action:button", "Locked") : ""
            display: rail.labelled ? QQC2.AbstractButton.TextBesideIcon : QQC2.AbstractButton.IconOnly
            QQC2.ToolTip.text: i18nc("@action:button", "Locked")
            QQC2.ToolTip.visible: !rail.labelled && hovered
            Accessible.name: i18nc("@action:button", "Locked chats")
            onClicked: rail.sectionSelected("locked")
        }

        QQC2.ToolButton {
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            icon.name: "archive-insert"
            text: rail.labelled ? i18nc("@action:button", "Archived") : ""
            display: rail.labelled ? QQC2.AbstractButton.TextBesideIcon : QQC2.AbstractButton.IconOnly
            QQC2.ToolTip.text: i18nc("@action:button", "Archived")
            QQC2.ToolTip.visible: !rail.labelled && hovered
            Accessible.name: i18nc("@action:button", "Archived chats")
            onClicked: rail.sectionSelected("archived")
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
        }

        QQC2.ToolButton {
            Layout.alignment: Qt.AlignHCenter
            icon.name: "user"
            text: rail.labelled ? (rail.profileName !== "" ? rail.profileName : i18nc("@info", "Profile")) : ""
            display: rail.labelled ? QQC2.AbstractButton.TextBesideIcon : QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@info:accessibility", "Profile")
            onClicked: rail.sectionSelected("profile")
        }
    }
}
