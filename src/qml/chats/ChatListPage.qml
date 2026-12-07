// SPDX-License-Identifier: GPL-3.0-or-later
// Chat list column (Kaidan RosterPage structure, NeoChat RoomListPage chrome):
// search field, filter chips driving `ChatListModel.chatFilter`, delegate
// rows with a context menu, and an end-to-end encryption footer.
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

    header: ColumnLayout {
        spacing: Kirigami.Units.smallSpacing

        QQC2.TextField {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            placeholderText: i18nc("@info:placeholder", "Search chats…")
            Accessible.name: i18nc("@info:accessibility", "Search chats")
            onTextChanged: page.searchText = text
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing

            Repeater {
                model: [
                    { filter: 0, label: i18nc("@option:check", "All") },
                    { filter: 1, label: i18nc("@option:check", "Unread") },
                    { filter: 2, label: i18nc("@option:check", "Favorites") },
                    { filter: 3, label: i18nc("@option:check", "Groups") }
                ]
                delegate: QQC2.Button {
                    required property var modelData
                    checkable: true
                    checked: chatModel.chat_filter === modelData.filter
                    text: modelData.label
                    Accessible.name: modelData.label
                    onClicked: chatModel.requestChatFilter(modelData.filter)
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
            icon.name: "chat"
            text: i18nc("@info", "No chats here yet")
            explanation: page.syncProgress >= 0
                ? i18nc("@info", "Syncing chats… %1%", page.syncProgress)
                : i18nc("@info", "Chats will appear once history syncs.")
            visible: roster.count === 0
        }

        delegate: ChatDelegate {
            width: roster.width
            // The store blanks locked names, so local search can only match
            // unlocked rows; locked rows stay visible regardless of the query.
            searchVisible: page.searchText === "" || isLocked || name.toLowerCase().indexOf(page.searchText.toLowerCase()) !== -1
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

    footer: Kirigami.InlineMessage {
        type: Kirigami.MessageType.Information
        width: parent.width
        text: i18nc("@info", "Messages are end-to-end encrypted.")
    }
}
