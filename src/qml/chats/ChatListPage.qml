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
// Chat list column (Kaidan RosterPage structure): a compact search field up
// top with the filters behind a toolbar filter button (filter dialog), rows
// with a context menu, and an empty state. Kaidan's RosterFilterModel has
// no counterpart here, so filtering stays delegate-local (`searchVisible`):
// the model exposes no text-filter invokable, so there is no model/proxy
// side to drive.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    signal chatSelected(string jid, string name)

    title: i18nc("@title", "Chats")
    property string searchText: ""
    property int unreadTotal: chatModel.total_unread
    // History-sync progress (0-100); -1 while idle so the empty state falls
    // back to the static string. Fed by the backend SyncProgress delta path.
    property int syncProgress: -1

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

    header: RowLayout {
        spacing: Kirigami.Units.smallSpacing

        Kirigami.SearchField {
            id: searchField
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            placeholderText: i18nc("@info:placeholder", "Search chats…")
            Accessible.name: i18nc("@info:accessibility", "Search chats")
            onTextChanged: page.searchText = text
            Keys.onEscapePressed: {
                clear();
                roster.currentIndex = -1;
            }
        }

        QQC2.ToolButton {
            Layout.rightMargin: Kirigami.Units.largeSpacing
            icon.name: "filter-symbolic"
            text: i18nc("@action:button", "Filter")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Filter chats (currently: %1)", page.filterLabel(chatModel.chat_filter))
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Filter chats (currently: %1)", page.filterLabel(chatModel.chat_filter))
            QQC2.ToolTip.visible: hovered
            onClicked: filterDialog.open()
        }
    }

    QQC2.Dialog {
        id: filterDialog
        title: i18nc("@title:dialog", "Filter chats")
        modal: true
        standardButtons: QQC2.Dialog.Close
        ColumnLayout {
            spacing: Kirigami.Units.smallSpacing
            Repeater {
                model: [0, 1, 2, 3, 4]
                delegate: QQC2.RadioButton {
                    required property int modelData
                    checked: chatModel.chat_filter === modelData
                    text: page.filterLabel(modelData)
                    Accessible.name: text
                    onClicked: {
                        chatModel.requestChatFilter(modelData);
                        filterDialog.close();
                    }
                }
            }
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
            text: i18nc("@info", "No chats here yet")
            explanation: page.syncProgress >= 0
                ? i18nc("@info", "Syncing chats… %1%", page.syncProgress)
                : i18nc("@info", "Chats will appear once history syncs.")
            visible: roster.count === 0
        }

        delegate: ChatDelegate {
            width: roster.width
            // Locked rows stay visible regardless of the query; the rest
            // match the resolved title (displayName, name or phone number).
            searchVisible: page.searchText === "" || isLocked || displayTitle.toLowerCase().indexOf(page.searchText.toLowerCase()) !== -1
            onChatOpened: (jid, name) => page.chatSelected(jid, name)
            onUnlockRequested: (jid) => chatModel.unlockChat(jid)
            onContextRequested: (jid, locked) => {
                rowMenu.jid = jid;
                rowMenu.locked = locked;
                rowMenu.popup();
            }
        }
    }

    ChatContextMenu {
        id: rowMenu
        onUnlockRequested: (jid) => chatModel.unlockChat(jid)
    }
}
