// SPDX-License-Identifier: GPL-3.0-or-later
// Sidebar like the WhatsApp macOS app (screenshots 7/8/9, C-spec §5):
// labelled entries with an unread badge on Chats, a collapsible "More"
// group (Locked, Archived, Starred) and a footer with the avatar, "You"
// and an edit entry. Rendering is Kirigami + Breeze only. Narrow shells
// collapse to NeoChat-style icon-only entries with tooltips.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.components as Components

import "../elements" as Elements

Kirigami.Page {
    id: rail

    signal sectionSelected(string section)

    property string currentSection: "chats"
    property int unreadCount: 0
    property int archivedCount: 0
    // T42 per-destination badges (ChatListModel destination totals).
    property int callsBadge: 0
    property int updatesBadge: 0
    // Mobile bottom-bar mode (T42): horizontal icon row, no footer.
    property bool horizontal: false
    // Wide shells show labels; narrower shells are icon-only
    // with tooltips (plan Task 11 adaptive widths).
    property bool labelled: true
    property string profileName: ""
    // Own cached picture (`file://` URL, "") from AppController.selfAvatarUrl.
    property string profileAvatarUrl: ""
    property bool moreExpanded: false

    implicitWidth: horizontal ? Kirigami.Units.gridUnit * 20 : Kirigami.Units.gridUnit * (labelled ? 11 : 3)
    // Kirigami.Page pads by a full gridUnit on each side, which ate most of
    // the icon-only rail; keep a small, even inset instead.
    padding: Kirigami.Units.smallSpacing
    implicitHeight: horizontal ? Kirigami.Units.gridUnit * 3.5 : layout.implicitHeight

    Accessible.name: i18nc("@info:accessibility", "Sections")

    // One sidebar entry. In labelled shells the badge/count sits at the
    // right edge like the macOS app; icon-only shells show tooltips.
    component RailEntry: QQC2.ToolButton {
        id: entry
        required property string section
        required property string entryIcon
        required property string entryLabel
        property int count: 0
        property bool showCount: false
        Layout.fillWidth: true
        Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
        checkable: true
        checked: rail.currentSection === entry.section
        icon.name: entry.entryIcon
        text: rail.labelled ? entry.entryLabel : ""
        display: rail.labelled ? QQC2.AbstractButton.TextBesideIcon : QQC2.AbstractButton.IconOnly
        QQC2.ToolTip.text: entry.entryLabel
        QQC2.ToolTip.visible: !rail.labelled && hovered
        Accessible.name: entry.entryLabel
        onClicked: rail.sectionSelected(entry.section)

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing
            Kirigami.Icon {
                source: entry.icon.name
                // Icon-only rail: take the full row so the icon is centred.
                Layout.fillWidth: !rail.labelled
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                color: entry.checked ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
            }
            QQC2.Label {
                Layout.fillWidth: true
                visible: rail.labelled
                elide: Text.ElideRight
                font.weight: entry.checked ? Font.Medium : Font.Normal
                color: entry.checked ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
                text: entry.entryLabel
            }
            // Chats unread pill at the right edge (same MessageCounter as
            // the chat rows: filled accent, "99+" above 99, hidden at 0).
            Elements.MessageCounter {
                visible: rail.labelled && entry.showCount && entry.count > 0
                count: entry.count
                maxCount: 99
                Accessible.name: (typeof i18ncp === "function" ? i18ncp("@info:accessibility", "%1 unread chat", "%1 unread chats", entry.count) : i18nc("@info:accessibility", "%1 unread chats", entry.count))
            }
            // Other entries keep the neutral text count.
            QQC2.Label {
                visible: rail.labelled && entry.showCount && entry.count > 0 && entry.section !== "chats" && entry.section !== "calls" && entry.section !== "updates"
                font.weight: Font.Medium
                color: Kirigami.Theme.textColor
                text: entry.count > 99 ? i18nc("@info", "99+") : String(entry.count)
                Accessible.name: i18nc("@info:accessibility", "%1 items", entry.count)
            }
        }

        // Icon-only shells: the row shows no count, so badge the entry's
        // top-right corner instead (at least 1 grid unit wide). Anchored
        // to the entry itself: the icon is not a sibling, so anchoring to
        // it warns ("isn't a parent or sibling").
        Elements.MessageCounter {
            anchors.top: parent.top
            anchors.right: parent.right
            anchors.topMargin: Kirigami.Units.smallSpacing / 2
            anchors.rightMargin: Kirigami.Units.smallSpacing / 2
            visible: !rail.labelled && entry.showCount && entry.count > 0
            count: entry.count
            maxCount: 99
            width: Math.max(implicitWidth, Kirigami.Units.gridUnit)
            z: 1
            Accessible.name: (typeof i18ncp === "function" ? i18ncp("@info:accessibility", "%1 unread chat", "%1 unread chats", entry.count) : i18nc("@info:accessibility", "%1 unread chats", entry.count))
        }

        background: Rectangle {
            radius: Kirigami.Units.smallSpacing
            color: Kirigami.Theme.highlightColor
            opacity: entry.checked ? 0.18 : 0
        }
    }

    ColumnLayout {
        id: layout
        anchors.fill: parent
        spacing: Kirigami.Units.smallSpacing
        visible: !rail.horizontal

        RailEntry {
            section: "chats"
            entryIcon: "dialog-messages"
            entryLabel: i18nc("@action:button", "Chats")
            count: rail.unreadCount
            showCount: true
        }
        RailEntry {
            section: "updates"
            entryIcon: "news-subscribe"
            entryLabel: i18nc("@action:button", "Updates")
            count: rail.updatesBadge
            showCount: true
        }
        RailEntry {
            section: "channels"
            entryIcon: "rss"
            entryLabel: i18nc("@action:button", "Channels")
        }
        RailEntry {
            section: "communities"
            entryIcon: "system-users"
            entryLabel: i18nc("@action:button", "Communities")
        }
        RailEntry {
            section: "calls"
            entryIcon: "call-start"
            entryLabel: i18nc("@action:button", "Calls")
            count: rail.callsBadge
            showCount: true
        }
        RailEntry {
            section: "media"
            entryIcon: "folder-pictures"
            entryLabel: i18nc("@action:button", "Media")
        }
        RailEntry {
            section: "scheduled"
            entryIcon: "view-calendar"
            entryLabel: i18nc("@action:button", "Scheduled")
        }
        // Task 22 stub sections (PlaceholderMessage pages until their lots).
        RailEntry {
            section: "bots"
            entryIcon: "user-identity"
            entryLabel: i18nc("@action:button", "Bots")
        }
        RailEntry {
            section: "business"
            entryIcon: "office-report"
            entryLabel: i18nc("@action:button", "Business")
        }

        // Collapsible "More" group (Locked, Archived, Starred): the expander
        // stays present in both shells (icon-only in narrow shells, entries
        // separated by a line) and reveals the same entries.
        Kirigami.Separator {
            Layout.fillWidth: true
            visible: !rail.labelled
        }

        // Same height as the section entries above, so the rail reads as one
        // evenly spaced stack (NeoChat SpaceDrawer idiom).
        QQC2.ToolButton {
            id: moreButton
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
            icon.name: rail.moreExpanded ? "arrow-down" : "arrow-right"
            // No own label: the inner Label below is the single text
            // source, and IconOnly + an empty background stop the style
            // from painting its own icon/label behind the contentItem.
            text: ""
            display: QQC2.AbstractButton.IconOnly
            QQC2.ToolTip.text: i18nc("@action:button", "More")
            QQC2.ToolTip.visible: !rail.labelled && hovered
            Accessible.name: i18nc("@info:accessibility", "More sections")
            onClicked: rail.moreExpanded = !rail.moreExpanded

            background: Item {}

            // Same left-aligned icon column + label as RailEntry above
            // (same spacing, icon size, height): the default ToolButton
            // contentItem centres its content, which pushed this row right
            // of the Chats/Updates rows.
            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing
                Kirigami.Icon {
                    source: moreButton.icon.name
                    Layout.fillWidth: !rail.labelled
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                    color: Kirigami.Theme.textColor
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    visible: rail.labelled
                    elide: Text.ElideRight
                    color: Kirigami.Theme.textColor
                    text: i18nc("@action:button", "More")
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: rail.moreExpanded
            RailEntry {
                section: "locked"
                entryIcon: "object-locked"
                entryLabel: i18nc("@action:button", "Locked")
            }
            RailEntry {
                section: "archived"
                entryIcon: "archive-insert"
                entryLabel: i18nc("@action:button", "Archived")
                count: rail.archivedCount
                showCount: true
            }
            RailEntry {
                section: "starred"
                entryIcon: "rating"
                entryLabel: i18nc("@action:button", "Starred")
            }
            RailEntry {
                section: "blocklist"
                entryIcon: "im-ban-user-symbolic"
                entryLabel: i18nc("@action:button", "Blocklist")
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
        }

        // Footer: avatar + "You" + edit entry (opens Settings; per-page
        // editing backend lands with its own phase — see each page's TODO).
        // Icon-only shells show just the avatar button (the pencil would
        // clip); the avatar itself carries the edit action and tooltip.
        RowLayout {
            visible: rail.labelled
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.bottomMargin: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing
            Components.Avatar {
                Layout.preferredWidth: Kirigami.Units.iconSizes.medium
                Layout.preferredHeight: Kirigami.Units.iconSizes.medium
                source: rail.profileAvatarUrl
                name: rail.profileName !== "" ? rail.profileName : i18nc("@info", "You")
            }
            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                text: rail.profileName !== "" ? rail.profileName : i18nc("@info", "You")
            }
            QQC2.ToolButton {
                icon.name: "document-edit"
                display: QQC2.AbstractButton.IconOnly
                QQC2.ToolTip.text: i18nc("@action:button", "Settings")
                QQC2.ToolTip.visible: hovered
                Accessible.name: i18nc("@info:accessibility", "Open settings")
                onClicked: rail.sectionSelected("settings")
            }
        }
        QQC2.ToolButton {
            visible: !rail.labelled
            Layout.alignment: Qt.AlignHCenter
            Layout.bottomMargin: Kirigami.Units.largeSpacing
            padding: Kirigami.Units.smallSpacing
            display: QQC2.AbstractButton.IconOnly
            QQC2.ToolTip.text: i18nc("@action:button", "Settings")
            QQC2.ToolTip.visible: hovered
            Accessible.name: i18nc("@info:accessibility", "Open settings")
            onClicked: rail.sectionSelected("settings")
            // Sized wrapper: an Avatar as a bare contentItem fills the whole
            // button (gridUnit*3 wide), far past the 22px icon box of the
            // labelled footer. Pin it to iconSizes.medium and center it.
            contentItem: Item {
                implicitWidth: Kirigami.Units.iconSizes.medium
                implicitHeight: Kirigami.Units.iconSizes.medium
                Components.Avatar {
                    anchors.centerIn: parent
                    width: Kirigami.Units.iconSizes.medium
                    height: Kirigami.Units.iconSizes.medium
                    source: rail.profileAvatarUrl
                    name: rail.profileName !== "" ? rail.profileName : i18nc("@info", "You")
                }
            }
        }
    }

    // T42 mobile bottom bar: the primary destinations in one row.
    RowLayout {
        anchors.fill: parent
        spacing: Kirigami.Units.smallSpacing
        visible: rail.horizontal

        RailEntry { section: "chats"; entryIcon: "dialog-messages"; entryLabel: i18nc("@action:button", "Chats"); count: rail.unreadCount; showCount: true }
        RailEntry { section: "updates"; entryIcon: "news-subscribe"; entryLabel: i18nc("@action:button", "Updates"); count: rail.updatesBadge; showCount: true }
        RailEntry { section: "communities"; entryIcon: "system-users"; entryLabel: i18nc("@action:button", "Communities") }
        RailEntry { section: "calls"; entryIcon: "call-start"; entryLabel: i18nc("@action:button", "Calls"); count: rail.callsBadge; showCount: true }
        RailEntry { section: "media"; entryIcon: "folder-pictures"; entryLabel: i18nc("@action:button", "Media") }

        QQC2.ToolButton {
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
            icon.name: "settings-configure"
            display: QQC2.AbstractButton.IconOnly
            QQC2.ToolTip.text: i18nc("@action:button", "Settings")
            QQC2.ToolTip.visible: hovered
            Accessible.name: i18nc("@info:accessibility", "Open settings")
            onClicked: rail.sectionSelected("settings")
        }
    }
}
