// SPDX-License-Identifier: GPL-3.0-or-later
// Ready shell (Kaidan openChatView/resetChatView structure): the NeoChat-style
// NavRail stays as the left global element while a Kirigami PageRow holds the
// list/chat columns. Wide shells show list + chat side by side; narrow shells
// show one column and a pushed chat page with the standard Kirigami back
// button. Esc/Alt+Left pop the chat in narrow shells; switching section
// returns to that section's list.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "nav" as Nav
import "chats" as Chats
import "chat" as Chat

Kirigami.Page {
    id: ready

    property string currentSection: "chats"
    // The pushed list page, so the rail badge can follow its unread total.
    property var listPage: null

    function sectionTitle(section) {
        switch (section) {
        case "updates":
            return i18nc("@title", "Updates");
        case "communities":
            return i18nc("@title", "Communities");
        case "calls":
            return i18nc("@title", "Calls");
        case "media":
            return i18nc("@title", "Media");
        case "locked":
            return i18nc("@action:button", "Locked");
        case "archived":
            return i18nc("@action:button", "Archived");
        case "profile":
            return i18nc("@info", "Profile");
        default:
            return i18nc("@title", "Chats");
        }
    }

    // Pages are instantiated synchronously with createObject (parented to
    // the row) and then handed to push as objects. Passing a bare Component
    // lets the PageRow incubate it asynchronously, which Qt reports as
    // "Created graphical object was not placed in the graphics scene".
    function pushContent(comp, props) {
        const obj = comp.createObject(contentRow, props || {});
        if (!obj) {
            console.warn("pushContent: cannot instantiate " + comp);
            return null;
        }
        return contentRow.push(obj);
    }

    // Kaidan MainController.openChatView idiom: reset to the list, then push.
    function selectSection(section) {
        ready.currentSection = section;
        ready.listPage = null;
        while (contentRow.depth > 0)
            contentRow.pop();
        if (section === "chats") {
            ready.listPage = pushContent(chatListComp);
            if (contentRow.wideMode)
                pushContent(emptyChatComp);
        } else {
            pushContent(sectionPageComp, {
                "title": ready.sectionTitle(section)
            });
        }
    }

    function openChat(jid, name) {
        if (ready.currentSection !== "chats")
            ready.currentSection = "chats";
        while (contentRow.depth > 1)
            contentRow.pop();
        pushContent(chatPageComp, {
            "chatJid": jid,
            "chatName": name
        });
    }

    // Kaidan showProperPageForNarrorWindow idiom: in narrow shells the empty
    // pane steps aside for the list; widening restores it behind the list.
    function adaptToWidth() {
        if (ready.currentSection !== "chats" || contentRow.depth === 0)
            return;
        const top = contentRow.currentItem;
        if (!contentRow.wideMode) {
            if (top && top.isEmptyChat === true)
                contentRow.pop();
        } else if (contentRow.depth === 1) {
            pushContent(emptyChatComp);
        }
    }

    Component {
        id: chatListComp
        Chats.ChatListPage {
            onChatSelected: (jid, name) => ready.openChat(jid, name)
        }
    }

    Component {
        id: emptyChatComp
        Chat.EmptyChatPage {
        }
    }

    Component {
        id: chatPageComp
        Chat.ChatPage {
        }
    }

    Component {
        id: sectionPageComp
        Kirigami.ScrollablePage {
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                icon.name: "package"
                text: i18nc("@info", "Coming in a later version")
                explanation: i18nc("@info", "This section arrives with its own update.")
            }
        }
    }

    Component.onCompleted: ready.selectSection("chats")

    Connections {
        target: contentRow
        function onWideModeChanged() {
            ready.adaptToWidth();
        }
    }

    // Narrow-shell back: Esc or Alt+Left pops the pushed chat page. Disabled
    // in wide shells, where both columns stay visible.
    Shortcut {
        sequences: ["Escape", "Alt+Left"]
        context: Qt.WindowShortcut
        enabled: ready.currentSection === "chats" && contentRow.depth > 1 && !contentRow.wideMode
        onActivated: contentRow.pop()
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: AppController.banned
            text: AppController.errorText !== "" ? AppController.errorText : i18nc("@info", "This account is temporarily banned by WhatsApp.")
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: AppController.errorText !== "" && !AppController.banned
            text: AppController.errorText
            actions: [
                Kirigami.Action {
                    text: i18nc("@action:button", "Try again")
                    icon.name: "view-refresh"
                    visible: typeof AppController.retry === "function"
                    onTriggered: AppController.retry()
                }
            ]
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            Nav.NavRail {
                id: rail
                // Pin the rail to its own width: a Kirigami.Page inside a
                // RowLayout otherwise stretches and starves the PageRow.
                Layout.fillHeight: true
                Layout.fillWidth: false
                Layout.preferredWidth: rail.implicitWidth
                Layout.maximumWidth: rail.implicitWidth
                labelled: ready.width >= Kirigami.Units.gridUnit * 65
                unreadCount: ready.listPage ? ready.listPage.unreadTotal : 0
                currentSection: ready.currentSection
                profileName: AppController.phoneNumber
                onSectionSelected: (section) => ready.selectSection(section)
            }

            Kirigami.Separator {
                Layout.fillHeight: true
            }

            Kirigami.PageRow {
                id: contentRow
                Layout.fillWidth: true
                Layout.fillHeight: true
                defaultColumnWidth: Kirigami.Units.gridUnit * 18
            }
        }
    }
}
