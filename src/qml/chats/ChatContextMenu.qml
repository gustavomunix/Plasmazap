// SPDX-License-Identifier: GPL-3.0-or-later
// Row context menu (NeoChat RoomContextMenu idiom, items per C-spec §12).
// Chat actions (pin/mute/archive/read/lock/clear/delete) call straight
// into ChatListModel invokables (Task 13); favorite/view-contact stay
// signals for their own lots — never faked, never writing the store.
import QtQuick
import QtQuick.Controls as QQC2

QQC2.Menu {
    id: menu

    signal pinRequested(string jid)
    signal unpinRequested(string jid)
    // durationSecs: mute length in seconds; 0 or negative mutes always.
    signal muteRequested(string jid, int durationSecs)
    signal unmuteRequested(string jid)
    signal archiveRequested(string jid)
    signal unarchiveRequested(string jid)
    signal markReadRequested(string jid)
    signal markUnreadRequested(string jid)
    signal lockRequested(string jid)
    signal unlockRequested(string jid)
    signal favoriteRequested(string jid)
    signal unfavoriteRequested(string jid)
    signal labelsRequested(string jid)
    signal viewContactRequested(string jid)
    signal clearChatRequested(string jid)
    signal deleteRequested(string jid)

    property string jid: ""
    property bool locked: false
    property bool pinned: false
    property bool muted: false
    property bool archived: false
    property bool favorite: false
    property bool hasUnread: false

    QQC2.MenuItem {
        // Server-side unlock (Task 13); the Locked section updates off the
        // app-state echo.
        text: i18nc("@action:menu", "Unlock chat")
        icon.name: "object-unlocked"
        visible: menu.locked
        onTriggered: menu.unlockRequested(menu.jid)
    }
    QQC2.MenuItem {
        // Server-side lock (Task 13).
        text: i18nc("@action:menu", "Lock chat")
        icon.name: "object-locked"
        visible: !menu.locked
        onTriggered: menu.lockRequested(menu.jid)
    }
    QQC2.MenuItem {
        text: menu.pinned ? i18nc("@action:menu", "Unpin chat") : i18nc("@action:menu", "Pin chat")
        icon.name: "pin-symbolic"
        visible: !menu.locked
        onTriggered: menu.pinned ? menu.unpinRequested(menu.jid) : menu.pinRequested(menu.jid)
    }
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Unmute chat")
        icon.name: "audio-volume-high"
        visible: !menu.locked && menu.muted
        onTriggered: menu.unmuteRequested(menu.jid)
    }
    // Timed mute (Task 13): 8 hours, 1 week, or always. Flat items: nested
    // menus have unreliable conditional visibility across styles.
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Mute for 8 hours")
        icon.name: "audio-volume-muted"
        visible: !menu.locked && !menu.muted
        onTriggered: menu.muteRequested(menu.jid, 8 * 3600)
    }
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Mute for 1 week")
        icon.name: "audio-volume-muted"
        visible: !menu.locked && !menu.muted
        onTriggered: menu.muteRequested(menu.jid, 7 * 24 * 3600)
    }
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Mute always")
        icon.name: "audio-volume-muted"
        visible: !menu.locked && !menu.muted
        onTriggered: menu.muteRequested(menu.jid, 0)
    }
    QQC2.MenuItem {
        text: menu.archived ? i18nc("@action:menu", "Unarchive chat") : i18nc("@action:menu", "Archive chat")
        icon.name: menu.archived ? "archive-remove" : "archive-insert"
        visible: !menu.locked
        onTriggered: menu.archived ? menu.unarchiveRequested(menu.jid) : menu.archiveRequested(menu.jid)
    }
    QQC2.MenuItem {
        text: menu.hasUnread ? i18nc("@action:menu", "Mark as read") : i18nc("@action:menu", "Mark as unread")
        icon.name: menu.hasUnread ? "mail-mark-read" : "mail-mark-unread"
        visible: !menu.locked
        onTriggered: menu.hasUnread ? menu.markReadRequested(menu.jid) : menu.markUnreadRequested(menu.jid)
    }
    QQC2.MenuItem {
        // Favorites run through ChatListModel.favoriteChat (F2a contract).
        text: menu.favorite ? i18nc("@action:menu", "Remove from favorites") : i18nc("@action:menu", "Add to favorites")
        icon.name: "emblem-favorite"
        visible: !menu.locked
        onTriggered: menu.favorite ? menu.unfavoriteRequested(menu.jid) : menu.favoriteRequested(menu.jid)
    }
    QQC2.MenuItem {
        // Opens the label editor in apply mode for this chat (the
        // host wires its signals to ChatListModel label writes).
        text: i18nc("@action:menu", "Labels")
        icon.name: "tag"
        visible: !menu.locked
        onTriggered: menu.labelsRequested(menu.jid)
    }
    QQC2.MenuSeparator {
        visible: !menu.locked
    }
    QQC2.MenuItem {
        // Opens the contact info page (payload via ChatListModel.contactInfo,
        // F2a contract; the page degrades to a placeholder until it lands).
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
        text: i18nc("@action:menu", "Clear chat")
        icon.name: "edit-delete"
        visible: !menu.locked
        onTriggered: menu.clearChatRequested(menu.jid)
    }
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Delete chat")
        icon.name: "edit-delete"
        visible: !menu.locked
        onTriggered: menu.deleteRequested(menu.jid)
    }
}
