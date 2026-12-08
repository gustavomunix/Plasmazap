// SPDX-License-Identifier: GPL-3.0-or-later
// Row context menu (NeoChat RoomContextMenu idiom, items per C-spec §12).
// Only Unlock is wired to the model today (ChatListModel exposes just
// requestChatFilter/unlockChat/refreshNow); every other entry emits a
// signal for a later lot — nothing is faked, nothing writes the store.
import QtQuick
import QtQuick.Controls as QQC2

QQC2.Menu {
    id: menu

    signal pinRequested(string jid)
    signal unpinRequested(string jid)
    signal muteRequested(string jid)
    signal unmuteRequested(string jid)
    signal archiveRequested(string jid)
    signal unarchiveRequested(string jid)
    signal markReadRequested(string jid)
    signal markUnreadRequested(string jid)
    signal favoriteRequested(string jid)
    signal unfavoriteRequested(string jid)
    signal viewContactRequested(string jid)
    signal clearChatRequested(string jid)
    signal unlockRequested(string jid)

    property string jid: ""
    property bool locked: false
    property bool pinned: false
    property bool muted: false
    property bool archived: false
    property bool favorite: false
    property bool hasUnread: false

    QQC2.MenuItem {
        text: i18nc("@action:menu", "Unlock chat")
        icon.name: "object-unlocked"
        visible: menu.locked
        onTriggered: menu.unlockRequested(menu.jid)
    }
    QQC2.MenuItem {
        // TODO: no pin/unpin invokable on ChatListModel yet.
        text: menu.pinned ? i18nc("@action:menu", "Unpin chat") : i18nc("@action:menu", "Pin chat")
        icon.name: "pin-symbolic"
        visible: !menu.locked
        onTriggered: menu.pinned ? menu.unpinRequested(menu.jid) : menu.pinRequested(menu.jid)
    }
    QQC2.MenuItem {
        // TODO: no mute/unmute invokable on ChatListModel yet.
        text: menu.muted ? i18nc("@action:menu", "Unmute chat") : i18nc("@action:menu", "Mute chat")
        icon.name: menu.muted ? "audio-volume-high" : "audio-volume-muted"
        visible: !menu.locked
        onTriggered: menu.muted ? menu.unmuteRequested(menu.jid) : menu.muteRequested(menu.jid)
    }
    QQC2.MenuItem {
        // TODO: no archive/unarchive invokable on ChatListModel yet.
        text: menu.archived ? i18nc("@action:menu", "Unarchive chat") : i18nc("@action:menu", "Archive chat")
        icon.name: menu.archived ? "archive-remove" : "archive-insert"
        visible: !menu.locked
        onTriggered: menu.archived ? menu.unarchiveRequested(menu.jid) : menu.archiveRequested(menu.jid)
    }
    QQC2.MenuItem {
        // TODO: no mark-read invokable on ChatListModel yet.
        text: menu.hasUnread ? i18nc("@action:menu", "Mark as read") : i18nc("@action:menu", "Mark as unread")
        icon.name: menu.hasUnread ? "mail-mark-read" : "mail-mark-unread"
        visible: !menu.locked
        onTriggered: menu.hasUnread ? menu.markReadRequested(menu.jid) : menu.markUnreadRequested(menu.jid)
    }
    QQC2.MenuItem {
        // TODO: no favorite invokable on ChatListModel yet.
        text: menu.favorite ? i18nc("@action:menu", "Remove from favorites") : i18nc("@action:menu", "Add to favorites")
        icon.name: "emblem-favorite"
        visible: !menu.locked
        onTriggered: menu.favorite ? menu.unfavoriteRequested(menu.jid) : menu.favoriteRequested(menu.jid)
    }
    QQC2.MenuSeparator {
        visible: !menu.locked
    }
    QQC2.MenuItem {
        // TODO: contact info page has no backend support yet.
        text: i18nc("@action:menu", "View contact")
        icon.name: "user"
        visible: !menu.locked
        onTriggered: menu.viewContactRequested(menu.jid)
    }
    QQC2.MenuItem {
        // Disabled: chat export has no backend support (never fake data).
        text: i18nc("@action:menu", "Export chat")
        icon.name: "document-send"
        visible: !menu.locked
        enabled: false
    }
    QQC2.MenuItem {
        // TODO: clear-chat has no backend support yet.
        text: i18nc("@action:menu", "Clear chat")
        icon.name: "edit-delete"
        visible: !menu.locked
        onTriggered: menu.clearChatRequested(menu.jid)
    }
}
