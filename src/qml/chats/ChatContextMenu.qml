// SPDX-License-Identifier: GPL-3.0-or-later
// Row context menu (NeoChat RoomContextMenu idiom). Only Unlock is wired to
// the model today; pin/mute/archive/mark-read emit signals for later lots.
import QtQuick
import QtQuick.Controls as QQC2

QQC2.Menu {
    id: menu

    signal pinRequested(string jid)
    signal muteRequested(string jid)
    signal archiveRequested(string jid)
    signal markReadRequested(string jid)
    signal unlockRequested(string jid)

    property string jid: ""
    property bool locked: false

    QQC2.MenuItem {
        text: i18nc("@action:menu", "Unlock chat")
        icon.name: "object-unlocked"
        visible: menu.locked
        onTriggered: menu.unlockRequested(menu.jid)
    }
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Pin chat")
        icon.name: "pin"
        onTriggered: menu.pinRequested(menu.jid)
    }
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Mute chat")
        icon.name: "audio-volume-muted"
        onTriggered: menu.muteRequested(menu.jid)
    }
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Archive chat")
        icon.name: "archive-insert"
        onTriggered: menu.archiveRequested(menu.jid)
    }
    QQC2.MenuItem {
        text: i18nc("@action:menu", "Mark as read")
        icon.name: "mail-mark-read"
        onTriggered: menu.markReadRequested(menu.jid)
    }
}
