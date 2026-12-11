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
// compact search + filter + favourite + new-chat, no big title), filters
// (All/Unread/Favorites/Groups) in the filter-button menu with the active
// filter indicated on the button, rows with a context menu, and an
// end-to-end-encrypted footer. The Locked and Archived sidebar entries reuse
// this page with `listMode` filtering the rows; text search goes through
// the model (`setSearchText`, labs-patterns T1/T2) instead of hiding
// delegates locally, so it composes with the chip/label filters.
import QtCore
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../labels" as Labels

Kirigami.ScrollablePage {
    id: page

    // Resizable list column (NeoChat RoomListPage idiom): the shell's PageRow
    // honours these ColumnView hints, so dragging the column's right edge
    // resizes the list and the conversation takes the remaining width. The
    // rail keeps a fixed width (it sets no such hints).
    Kirigami.ColumnView.interactiveResizeEnabled: true
    Kirigami.ColumnView.minimumWidth: Kirigami.Units.gridUnit * 14
    Kirigami.ColumnView.maximumWidth: Kirigami.Units.gridUnit * 30
    Kirigami.ColumnView.preferredWidth: listWidthStore.listWidth
    Kirigami.ColumnView.onInteractiveResizingChanged: {
        // Persist the dragged width when the drag ends (Kaidan/NeoChat keep
        // their widths the same way); programmatic changes never write.
        if (!Kirigami.ColumnView.interactiveResizing)
            listWidthStore.listWidth = Kirigami.ColumnView.preferredWidth;
    }

    // Chosen list width, kept across restarts (QSettings via the app's
    // organization/application name).
    Settings {
        id: listWidthStore
        category: "ChatList"
        property int listWidth: Kirigami.Units.gridUnit * 20
    }

    // `unread` carries the row's `unreadCount` role so the pushed chat page
    // can badge the pending count and open at the first unread (Task 17);
    // it is read from `model` in delegate scope, no bridge change needed.
    signal chatSelected(string jid, string name, string avatarUrl, bool isGroup, double unread)
    signal newGroupRequested
    signal settingsRequested
    signal showStarredRequested
    // Row "View contact" target: ReadyPage pushes the contact info page.
    signal contactInfoRequested(string jid)

    // "all" (default), "locked" (only locked rows) or "archived"
    // (model Archived filter). Set by the sidebar More section.
    property string listMode: "all"
    property string searchText: ""
    property int unreadTotal: chatModel.total_unread
    // Number of unread chats (ChatListModel.unread_chats, F1b): the rail
    // badge and the tray count follow this, not the message sum above. The
    // undefined guard keeps page-only smoke warning-free until that
    // qproperty lands; it is a no-op afterwards (an int is never undefined).
    property int unreadChats: chatModel.unread_chats === undefined ? 0 : chatModel.unread_chats
    // T42 per-destination badges (missed calls / mentions) for the
    // shell rail; guarded like unreadChats for stub loads.
    property int missedCalls: chatModel.missed_calls === undefined ? 0 : chatModel.missed_calls
    property int unreadMentions: chatModel.unread_mentions === undefined ? 0 : chatModel.unread_mentions
    // History-sync progress (0-100); -1 while idle so the empty state falls
    // back to the static string. Fed by the backend SyncProgress delta path.
    property int syncProgress: -1

    // Label filter state (ChatListModel.setLabelFilter): "" = no label
    // filter; availableLabels mirrors the store via labels() JSON.
    property string activeLabelId: ""
    property var availableLabels: []

    function refreshLabels() {
        if (typeof chatModel.labels !== "function")
            return;
        try {
            page.availableLabels = JSON.parse(chatModel.labels() || "[]");
        } catch (e) {
            page.availableLabels = [];
        }
    }

    function setActiveLabelFilter(labelId) {
        page.activeLabelId = labelId ?? "";
        chatModel.setLabelFilter(page.activeLabelId);
    }

    // Rows draw edge to edge like the macOS app; the header and footer keep
    // their own inner margins.
    padding: 0

    // Breeze overlay scrollbar (auto-hide floating handle, Kaidan
    // RosterPage has no custom styling either): the default interactive
    // groove permanently reserves ~14px and shrinks the rows, while the
    // overlay handle leaves the flickable at full width. Wheel/touch
    // scrolling is unaffected; only dragging the scrollbar itself goes away.
    verticalScrollBarInteractive: false

    title: page.listMode === "archived" ? i18nc("@title", "Archived") : page.listMode === "locked" ? i18nc("@action:button", "Locked") : i18nc("@title", "Chats")

    // Filter labels mirror the model's ChatFilter ordinals
    // (0 All, 1 Unread, 2 Favorites, 3 Groups, 4 Archived).
    function filterLabel(filter) {
        switch (filter) {
        case 1: return i18nc("@option:check", "Unread");
        case 2: return i18nc("@option:check", "Favorites");
        case 3: return i18nc("@option:check", "Groups");
        case 4: return i18nc("@option:check", "Archived");
        case 5: return i18nc("@option:check", "Pinned");
        default: return i18nc("@option:check", "All");
        }
    }

    function chipLabel(filter) {
        if (filter === 1 && page.unreadChats > 0)
            return i18nc("@option:check", "Unread (%1)", page.unreadChats);
        return page.filterLabel(filter);
    }

    // T43: 150ms debounce — fast typing collapses into one reload.
    Timer {
        id: searchDebounce
        interval: 150
        repeat: false
        onTriggered: {
            if (typeof chatModel.setSearchText === "function")
                chatModel.setSearchText(page.searchText);
        }
    }

    function clearSearch() {
        const field = page.findByObjectName(page, "searchField");
        if (field)
            field.clear();
        else
            page.searchText = "";
        searchDebounce.stop();
        if (typeof chatModel.setSearchText === "function")
            chatModel.setSearchText("");
    }

    function findByObjectName(item, name) {
        if (!item)
            return null;
        if (item.objectName === name)
            return item;
        let kids = (item.children || []).concat(item.data || []);
        if (item.contentItem) kids.push(item.contentItem);
        if (item.header) kids.push(item.header);
        if (item.footer) kids.push(item.footer);
        for (let i = 0; i < kids.length; i++) {
            const f = page.findByObjectName(kids[i], name);
            if (f) return f;
        }
        return null;
    }

    Component.onCompleted: {
        if (page.listMode === "archived")
            chatModel.requestChatFilter(4);
        page.refreshLabels();
    }

    // Single toolbar-height header row (Kaidan SearchBarPage idiom): menu +
    // compact search field + filter + favourite + new-chat. No big title;
    // the WhatsApp filters (All/Unread/Favorites/Groups) live in the filter
    // button menu (Kaidan RosterFilteringArea style), with the active filter
    // indicated on the button.
    header: QQC2.Control {
        leftPadding: Kirigami.Units.smallSpacing * 3
        rightPadding: Kirigami.Units.smallSpacing * 3
        topPadding: Kirigami.Units.smallSpacing
        bottomPadding: Kirigami.Units.smallSpacing
        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.ToolButton {
                icon.name: "application-menu"
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Chat list options")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Chat list options")
                QQC2.ToolTip.visible: hovered
                onClicked: listMenu.popup()
            }

            Kirigami.SearchField {
                id: searchField
                objectName: "searchField"
                Layout.fillWidth: true
                implicitHeight: Kirigami.Units.gridUnit * 2
                placeholderText: i18nc("@info:placeholder", "Search")
                Accessible.name: i18nc("@info:accessibility", "Search chats")
                // Model-backed search (labs-patterns T1): the model
                // filters its rows and reloads; Esc below clears via
                // clear(), which re-fires this with the empty text.
                // The typeof guard keeps page-only loads warning-free
                // against stubs without the invokable.
                onTextChanged: {
                    page.searchText = text;
                    searchDebounce.restart();
                }
                Keys.onEscapePressed: {
                    clear();
                    roster.currentIndex = -1;
                }
                // Pill shape like Kaidan's ListViewSearchField; theme roles
                // only so it follows Breeze light/dark.
                background: Rectangle {
                    color: Kirigami.Theme.alternateBackgroundColor
                    radius: height / 2
                    border.width: 1
                    border.color: Qt.rgba(Kirigami.Theme.disabledTextColor.r, Kirigami.Theme.disabledTextColor.g, Kirigami.Theme.disabledTextColor.b, 0.35)
                }
            }

            QQC2.ToolButton {
                icon.name: "view-filter"
                display: QQC2.AbstractButton.IconOnly
                highlighted: chatModel.chat_filter !== 0
                Accessible.name: i18nc("@info:accessibility", "Filter chats (%1)", page.filterLabel(chatModel.chat_filter))
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Filter chats (%1)", page.filterLabel(chatModel.chat_filter))
                QQC2.ToolTip.visible: hovered
                onClicked: filterMenu.popup()
            }

            // Same filter as Filter menu > Favorites (chat_filter 2): a
            // checked star is exactly the active Favorites filter, an
            // unchecked star is back to All. Never navigates: starred
            // messages live in the Starred section and the ⋯ menu.
            QQC2.ToolButton {
                id: starredButton
                checkable: true
                checked: chatModel.chat_filter === 2
                icon.name: checked ? "starred-symbolic" : "rating-unrated"
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Show favorite chats")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Show favorite chats")
                QQC2.ToolTip.visible: hovered
                onClicked: chatModel.requestChatFilter(chatModel.chat_filter === 2 ? 0 : 2)
            }

            QQC2.ToolButton {
                icon.name: "list-add"
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "New chat")
                QQC2.ToolTip.text: i18nc("@action:button", "New chat")
                QQC2.ToolTip.visible: hovered
                onClicked: newChatDialog.open()
            }
            }

            // T43 visible filter chips (All/Unread(n)/Favorites/
            // Groups/Pinned); labels/locked stay in the ⋯/filter menus.
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                visible: page.listMode === "all"

                Repeater {
                    model: [0, 1, 2, 3, 5]

                    delegate: QQC2.Button {
                        required property int modelData
                        objectName: "filterChip" + modelData
                        Layout.fillWidth: true
                        checkable: true
                        checked: chatModel.chat_filter === modelData && page.activeLabelId === ""
                        text: page.chipLabel(modelData)
                        Accessible.name: page.chipLabel(modelData)
                        onClicked: {
                            page.setActiveLabelFilter("");
                            chatModel.requestChatFilter(modelData);
                        }
                    }
                }
            }
        }
    }

    // Kaidan filter-button menu: the WhatsApp filters (All/Unread/Favorites/Groups),
    // then one entry per label (setLabelFilter) and a clear entry.
    QQC2.Menu {
        id: filterMenu
        onAboutToShow: page.refreshLabels()
        Repeater {
            model: [0, 1, 2, 3]
            delegate: QQC2.MenuItem {
                required property int modelData
                checkable: true
                checked: chatModel.chat_filter === modelData && page.activeLabelId === ""
                text: page.filterLabel(modelData)
                onTriggered: {
                    page.setActiveLabelFilter("");
                    chatModel.requestChatFilter(modelData);
                }
            }
        }
        QQC2.MenuSeparator {
            visible: page.availableLabels.length > 0 || page.activeLabelId !== ""
        }
        Repeater {
            model: page.availableLabels
            delegate: QQC2.MenuItem {
                required property var modelData
                checkable: true
                checked: page.activeLabelId === String(modelData.id)
                text: modelData.name ?? ""
                icon.name: "tag"
                onTriggered: page.setActiveLabelFilter(String(modelData.id))
            }
        }
        QQC2.MenuItem {
            visible: page.activeLabelId !== ""
            checkable: true
            checked: page.activeLabelId === ""
            text: i18nc("@option:check", "All labels")
            onTriggered: page.setActiveLabelFilter("")
        }
    }

    // ⋯ menu per C-spec §12. Items without backend support stay disabled
    // (never fake data); Archived/Starred navigate, New group and
    // Settings forward to the shell, Manage labels opens the editor.
    QQC2.Menu {
        id: listMenu
        QQC2.MenuItem {
            text: i18nc("@action:menu", "New group")
            icon.name: "list-add"
            onTriggered: page.newGroupRequested()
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
        QQC2.MenuItem {
            text: i18nc("@action:menu", "Manage labels")
            icon.name: "tag"
            onTriggered: {
                labelEditor.targetJid = "";
                labelEditor.targetLabelIds = [];
                labelEditor.open();
            }
        }
        QQC2.MenuSeparator {
        }
        QQC2.MenuItem {
            text: i18nc("@action:menu", "Settings")
            icon.name: "settings-configure"
            onTriggered: page.settingsRequested()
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
        objectName: "chatModel"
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
        objectName: "roster"
        model: chatModel
        currentIndex: -1
        // T43 keyboard nav: Up/Down move + ensureVisible, Return opens
        // the highlighted conversation through chatSelected.
        Keys.onDownPressed: (event) => {
            roster.currentIndex = Math.min(roster.count - 1, roster.currentIndex + 1);
            if (roster.currentIndex >= 0)
                roster.positionViewAtIndex(roster.currentIndex, ListView.Contain);
            event.accepted = true;
        }
        Keys.onUpPressed: (event) => {
            roster.currentIndex = Math.max(0, roster.currentIndex - 1);
            if (roster.currentIndex >= 0)
                roster.positionViewAtIndex(roster.currentIndex, ListView.Contain);
            event.accepted = true;
        }
        Keys.onReturnPressed: (event) => {
            const item = roster.currentItem;
            if (item && item.chatOpened !== undefined)
                item.clicked();
            event.accepted = true;
        }
        Keys.onEnterPressed: (event) => {
            const item = roster.currentItem;
            if (item && item.chatOpened !== undefined)
                item.clicked();
            event.accepted = true;
        }
        // The row keeps its state in required properties, so delegates can
        // be pooled; buffer a screenful each way to avoid re-creating rows
        // while scrolling.
        reuseItems: true
        cacheBuffer: Kirigami.Units.gridUnit * 20

        ColumnLayout {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 2
            spacing: Kirigami.Units.largeSpacing
            visible: roster.count === 0

            Kirigami.PlaceholderMessage {
                Layout.fillWidth: true
                icon.name: "dialog-messages"
                text: page.listMode === "archived" ? i18nc("@info", "No archived chats") : page.listMode === "locked" ? i18nc("@info", "No locked chats") : i18nc("@info", "No chats here yet")
                explanation: page.syncProgress >= 0 ? i18nc("@info", "Syncing chats… %1%", page.syncProgress) : i18nc("@info", "Chats will appear once history syncs.")
            }

            // T43 empty-state actions.
            RowLayout {
                Layout.alignment: Qt.AlignHCenter
                spacing: Kirigami.Units.smallSpacing

                QQC2.Button {
                    objectName: "emptyClearSearch"
                    visible: page.searchText !== ""
                    text: i18nc("@action:button", "Clear search")
                    Accessible.name: i18nc("@info:accessibility", "Clear search")
                    onClicked: page.clearSearch()
                }
                QQC2.Button {
                    objectName: "emptyShowAll"
                    visible: chatModel.chat_filter !== 0 || page.activeLabelId !== ""
                    text: i18nc("@action:button", "Show all")
                    Accessible.name: i18nc("@info:accessibility", "Show all chats")
                    onClicked: {
                        page.setActiveLabelFilter("");
                        chatModel.requestChatFilter(page.listMode === "archived" ? 4 : 0);
                    }
                }
                QQC2.Button {
                    objectName: "emptyNewChat"
                    visible: page.listMode === "all"
                    text: i18nc("@action:button", "New chat")
                    Accessible.name: i18nc("@info:accessibility", "Start a new chat")
                    onClicked: newChatDialog.open()
                }
            }
        }

        delegate: ChatDelegate {
            width: roster.width
            // Text search is model-side now (setSearchText): the model
            // only holds matching rows, so delegates never hide for the
            // query. In "locked" mode only locked rows show; archived
            // rows are already excluded by the model filter in
            // "archived" mode.
            searchVisible: page.listMode === "locked" ? isLocked : true
            onChatOpened: (jid, name, avatarUrl, isGroup) => {
                roster.currentIndex = index;
                page.chatSelected(jid, name, avatarUrl, isGroup, model.unreadCount);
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

    // Kaidan ContactAdditionDialog idiom: the + button opens this modal;
    // a started chat opens through the usual chatSelected path, and the
    // new-group entry forwards to the shell's group-create page.
    NewChatDialog {
        id: newChatDialog
        onChatStarted: (jid, name) => page.chatSelected(jid, name, "", false, 0)
        onGroupCreateRequested: page.newGroupRequested()
    }

    // Label editor (Task 32): manage mode from the ⋯ menu, apply mode
    // from the row context menu. Writes go straight to this page's
    // ChatListModel label invokables; reads use the editor's own
    // model (NewChatDialog precedent). The row model carries label
    // names only (no ids role), so apply opens with nothing
    // pre-selected rather than guessing ids by name.
    Labels.LabelEditor {
        id: labelEditor
        onCreateRequested: (name, color) => chatModel.createLabel(name, color)
        onRenameRequested: (id, name, color) => chatModel.renameLabel(id, name, color)
        onDeleteRequested: (id) => chatModel.deleteLabel(id)
        onApplyRequested: (jid, labelIds) => chatModel.applyChatLabels(jid, labelIds.join(","))
    }

    ChatContextMenu {
        id: rowMenu
        // Task 13: row actions run through the model invokables (link →
        // store → list). Unlock also lifts the per-session cover at once so
        // the row reveals without waiting for the app-state echo.
        // Favorites follow the F2a contract (ChatListModel.favoriteChat):
        // the typeof guard keeps clicks warning-free until it lands.
        onFavoriteRequested: (jid) => { if (typeof chatModel.favoriteChat === "function") chatModel.favoriteChat(jid, true); }
        onUnfavoriteRequested: (jid) => { if (typeof chatModel.favoriteChat === "function") chatModel.favoriteChat(jid, false); }
        onLabelsRequested: (jid) => labelEditor.openForChat(jid, [])
        onViewContactRequested: (jid) => page.contactInfoRequested(jid)
        onUnlockRequested: (jid) => { if (chatModel.unlockChat(jid)) chatModel.lockChat(jid, false); }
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
