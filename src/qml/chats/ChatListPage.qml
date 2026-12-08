// SPDX-FileCopyrightText: 2016 Marzanna <MRZA-MRZA@users.noreply.github.com>
// SPDX-FileCopyrightText: 2016 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2019 Robert Maerkisch <zatrox@kaidan.im>
// SPDX-FileCopyrightText: 2019 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2019 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: 2020 caca hueto <cacahueto@olomono.de>
// SPDX-FileCopyrightText: 2020 Mathis Brüchert <mbblp@protonmail.ch>
// SPDX-FileCopyrightText: 2022 Bhavy Airi <airiragahv@gmail.com>
// SPDX-FileCopyrightText: 2023 Filipe Azevedo <pasnox@gmail.com>
// SPDX-FileCopyrightText: 2023 Tibor Csötönyi <work@taibsu.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Chat list column (Kaidan RosterPage/SearchBarPage structure, macOS
// presentation per C-spec §6): one toolbar-height header row (⋯ menu +
// compact search + filter + favourite + new-chat, no big title), inline
// single-select filter chips (All/Unread/Favorites/Groups, mirrored in the
// filter-button menu), rows with a context menu, and an
// end-to-end-encrypted footer. The Locked and Archived sidebar entries reuse
// this page with `listMode` filtering the rows; the model exposes no text
// filter, so search stays delegate-local.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    signal chatSelected(string jid, string name, string avatarUrl, bool isGroup)
    signal newChatRequested
    signal showStarredRequested

    // "all" (default), "locked" (only locked rows) or "archived"
    // (model Archived filter). Set by the sidebar More section.
    property string listMode: "all"
    property string searchText: ""
    property int unreadTotal: chatModel.total_unread
    // History-sync progress (0-100); -1 while idle so the empty state falls
    // back to the static string. Fed by the backend SyncProgress delta path.
    property int syncProgress: -1

    // Rows draw edge to edge like the macOS app; the header and footer keep
    // their own inner margins.
    padding: 0

    title: page.listMode === "archived" ? i18nc("@title", "Archived") : page.listMode === "locked" ? i18nc("@action:button", "Locked") : i18nc("@title", "Chats")

    // Filter labels mirror the model's ChatFilter ordinals
    // (0 All, 1 Unread, 2 Favorites, 3 Groups, 4 Archived).
    function filterLabel(filter) {
        switch (filter) {
        case 1: return i18nc("@option:check", "Unread");
        case 2: return i18nc("@option:check", "Favorites");
        case 3: return i18nc("@option:check", "Groups");
        case 4: return i18nc("@option:check", "Archived");
        default: return i18nc("@option:check", "All");
        }
    }

    Component.onCompleted: {
        if (page.listMode === "archived")
            chatModel.requestChatFilter(4);
    }

    // Single toolbar-height header row (Kaidan SearchBarPage idiom): menu +
    // compact search field + filter + favourite + new-chat. No big title;
    // the WhatsApp filters (All/Unread/Favorites/Groups) are exposed through
    // the filter button menu, mirroring the chips below.
    header: QQC2.Control {
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing
        topPadding: Kirigami.Units.smallSpacing
        bottomPadding: Kirigami.Units.smallSpacing
        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                QQC2.ToolButton {
                    icon.name: "overflow-menu"
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Chat list options")
                    QQC2.ToolTip.text: i18nc("@info:tooltip", "Chat list options")
                    QQC2.ToolTip.visible: hovered
                    onClicked: listMenu.popup()
                }

                Kirigami.SearchField {
                    id: searchField
                    Layout.fillWidth: true
                    placeholderText: i18nc("@info:placeholder", "Search")
                    Accessible.name: i18nc("@info:accessibility", "Search chats")
                    onTextChanged: page.searchText = text
                    Keys.onEscapePressed: {
                        clear();
                        roster.currentIndex = -1;
                    }
                }

                QQC2.ToolButton {
                    icon.name: "filter-symbolic"
                    display: QQC2.AbstractButton.IconOnly
                    highlighted: chatModel.chat_filter !== 0
                    Accessible.name: i18nc("@info:accessibility", "Filter chats")
                    QQC2.ToolTip.text: i18nc("@info:tooltip", "Filter chats")
                    QQC2.ToolTip.visible: hovered
                    onClicked: filterMenu.popup()
                }

                QQC2.ToolButton {
                    icon.name: "rating"
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Starred chats")
                    QQC2.ToolTip.text: i18nc("@info:tooltip", "Starred chats")
                    QQC2.ToolTip.visible: hovered
                    onClicked: page.showStarredRequested()
                }

                QQC2.ToolButton {
                    icon.name: "list-add"
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "New chat")
                    QQC2.ToolTip.text: i18nc("@action:button", "New chat")
                    QQC2.ToolTip.visible: hovered
                    // TODO: contact picker has no backend support yet.
                    onClicked: page.newChatRequested()
                }
            }

            // Inline single-select filter chips (C-spec §6, WAFilterPills):
            // "All" is the default. Hidden for the Locked/Archived modes,
            // which already define what the list shows. Pill styling follows
            // the theme roles: highlighted pill when active, alternate fill
            // at rest.
            RowLayout {
                visible: page.listMode === "all"
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                Repeater {
                    model: [0, 1, 2, 3]
                    delegate: QQC2.ToolButton {
                        id: chip
                        required property int modelData
                        checkable: true
                        checked: chatModel.chat_filter === modelData
                        text: page.filterLabel(modelData)
                        Accessible.name: text
                        onClicked: chatModel.requestChatFilter(modelData)
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 1.75
                        leftPadding: Kirigami.Units.largeSpacing
                        rightPadding: Kirigami.Units.largeSpacing
                        contentItem: QQC2.Label {
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            elide: Text.ElideRight
                            color: chip.checked ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            font.weight: chip.checked ? Font.Medium : Font.Normal
                            text: chip.text
                        }
                        background: Rectangle {
                            radius: height / 2
                            color: chip.checked ? Kirigami.Theme.highlightColor : Kirigami.Theme.alternateBackgroundColor
                            opacity: !chip.checked && chip.hovered ? 0.8 : 1
                        }
                    }
                }
            }
        }
    }

    // Kaidan filter-button menu: the same WhatsApp filters as the chips.
    QQC2.Menu {
        id: filterMenu
        Repeater {
            model: [0, 1, 2, 3]
            delegate: QQC2.MenuItem {
                required property int modelData
                checkable: true
                checked: chatModel.chat_filter === modelData
                text: page.filterLabel(modelData)
                onTriggered: chatModel.requestChatFilter(modelData)
            }
        }
    }

    // ⋯ menu per C-spec §12. Items without backend support stay disabled
    // with a TODO (never fake data); Archived/Starred navigate.
    QQC2.Menu {
        id: listMenu
        QQC2.MenuItem {
            // Disabled: group creation has no backend support.
            text: i18nc("@action:menu", "New group")
            icon.name: "list-add"
            enabled: false
        }
        QQC2.MenuItem {
            // Disabled: community creation has no backend support.
            text: i18nc("@action:menu", "New community")
            icon.name: "system-users"
            enabled: false
        }
        QQC2.MenuSeparator {
        }
        QQC2.MenuItem {
            text: i18nc("@action:menu", "Archived")
            icon.name: "archive-insert"
            onTriggered: chatModel.requestChatFilter(4)
        }
        QQC2.MenuItem {
            text: i18nc("@action:menu", "Starred")
            icon.name: "rating"
            onTriggered: page.showStarredRequested()
        }
        QQC2.MenuSeparator {
        }
        QQC2.MenuItem {
            // Disabled: settings navigation lands with the settings lot.
            text: i18nc("@action:menu", "Settings")
            icon.name: "settings-configure"
            enabled: false
        }
        QQC2.MenuItem {
            // Disabled: logout has no backend support (destructive — never fake).
            text: i18nc("@action:menu", "Log out")
            icon.name: "object-unlocked"
            enabled: false
        }
    }

    footer: RowLayout {
        spacing: Kirigami.Units.smallSpacing
        Kirigami.Icon {
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.preferredWidth: Kirigami.Units.iconSizes.small
            Layout.preferredHeight: Kirigami.Units.iconSizes.small
            source: "object-locked"
        }
        QQC2.Label {
            Layout.fillWidth: true
            Layout.rightMargin: Kirigami.Units.largeSpacing
            wrapMode: Text.Wrap
            font.pixelSize: Kirigami.Theme.smallFont.pixelSize
            color: Kirigami.Theme.disabledTextColor
            text: i18nc("@info", "Your personal messages are end-to-end encrypted")
        }
    }

    ChatListModel {
        id: chatModel
    }

    // Feeds `page.syncProgress` from the controller's `sync_progress`
    // property (-1 idle, else 0-100) so the empty state shows live progress.
    Connections {
        target: AppController
        function onSyncProgressChanged() {
            page.syncProgress = AppController.syncProgress;
        }
    }

    ListView {
        id: roster
        model: chatModel
        currentIndex: -1

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 2
            icon.name: "dialog-messages"
            text: page.listMode === "archived" ? i18nc("@info", "No archived chats") : page.listMode === "locked" ? i18nc("@info", "No locked chats") : i18nc("@info", "No chats here yet")
            explanation: page.syncProgress >= 0 ? i18nc("@info", "Syncing chats… %1%", page.syncProgress) : i18nc("@info", "Chats will appear once history syncs.")
            visible: roster.count === 0
        }

        delegate: ChatDelegate {
            width: roster.width
            // Locked rows stay visible regardless of the query; the rest
            // match the resolved title (displayName, name or phone number).
            // In "locked" mode only locked rows show; archived rows are
            // already excluded by the model filter in "archived" mode.
            searchVisible: (page.listMode === "locked" ? isLocked : true) && (page.searchText === "" || isLocked || displayTitle.toLowerCase().indexOf(page.searchText.toLowerCase()) !== -1)
            onChatOpened: (jid, name, avatarUrl, isGroup) => {
                roster.currentIndex = index;
                page.chatSelected(jid, name, avatarUrl, isGroup);
            }
            onUnlockRequested: (jid) => chatModel.unlockChat(jid)
            onContextRequested: (jid, locked, pinned, muted, archived, favorite, hasUnread) => {
                rowMenu.jid = jid;
                rowMenu.locked = locked;
                rowMenu.pinned = pinned;
                rowMenu.muted = muted;
                rowMenu.archived = archived;
                rowMenu.favorite = favorite;
                rowMenu.hasUnread = hasUnread;
                rowMenu.popup();
            }
        }
    }

    ChatContextMenu {
        id: rowMenu
        // Task 13: row actions run through the model invokables (link →
        // store → list). Unlock also lifts the per-session cover at once so
        // the row reveals without waiting for the app-state echo.
        onUnlockRequested: (jid) => { chatModel.unlockChat(jid); chatModel.lockChat(jid, false); }
        onLockRequested: (jid) => chatModel.lockChat(jid, true)
        onPinRequested: (jid) => chatModel.pinChat(jid, true)
        onUnpinRequested: (jid) => chatModel.pinChat(jid, false)
        onMuteRequested: (jid, durationSecs) => chatModel.muteChat(jid, durationSecs)
        onUnmuteRequested: (jid) => chatModel.unmuteChat(jid)
        onArchiveRequested: (jid) => chatModel.archiveChat(jid, true)
        onUnarchiveRequested: (jid) => chatModel.archiveChat(jid, false)
        onMarkReadRequested: (jid) => chatModel.markChatRead(jid, true)
        onMarkUnreadRequested: (jid) => chatModel.markChatRead(jid, false)
        onClearChatRequested: (jid) => chatModel.clearChat(jid)
        onDeleteRequested: (jid) => chatModel.deleteChat(jid)
    }
}
