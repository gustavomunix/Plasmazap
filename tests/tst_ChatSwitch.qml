import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// PERF-2 chat-switch reuse proofs. ReadyPage/ChatPage cannot load under a
// bare qmltestrunner (their WhatsAppPlasma types register in-process in
// the app), so this test runs against the stub module in tests/stub/
// (recipe: tst_ChatMedia). Run from the repo root, inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ChatSwitch.qml
// tests/l2_chat_qml.rs runs the same command through cargo test.
import "../src/qml" as Shell

TestCase {
    name: "ChatSwitch"

    // Walk visual children, the `data` list (non-visual children such
    // as model objects) and contentItem reparents (tst_ChatMedia idiom).
    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++)
            out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) {
            if (out.indexOf(data[i]) === -1)
                out.push(data[i]);
        }
        if (item.contentItem && out.indexOf(item.contentItem) === -1)
            out.push(item.contentItem);
        return out;
    }

    function findDeep(item, pred) {
        if (!item)
            return null;
        if (pred(item))
            return item;
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) {
            const found = findDeep(kids[i], pred);
            if (found)
                return found;
        }
        return null;
    }

    function findByName(item, name) {
        return findDeep(item, function(it) {
            return it.objectName === name;
        });
    }

    // The window stays narrower than 2 * defaultColumnWidth (18 grid
    // units each) at any gridUnit, so contact info pushes a page
    // instead of opening the wide-shell dialog.
    Component {
        id: shellComponent
        Window {
            property alias ready: readyPage
            width: Kirigami.Units.gridUnit * 24
            height: Kirigami.Units.gridUnit * 30
            visible: true

            Shell.ReadyPage {
                id: readyPage
                anchors.fill: parent
            }
        }
    }

    function makeShell() {
        const win = shellComponent.createObject(null);
        verify(win !== null, "shell window failed to instantiate");
        wait(80);
        const row = findDeep(win.ready, function(it) {
            return it.depth !== undefined && it.currentItem !== undefined && typeof it.push === "function";
        });
        verify(row !== null, "content PageRow must exist");
        return { "win": win, "row": row };
    }

    function findComposer(page) {
        return findDeep(page, function(it) {
            return it.fieldText !== undefined && it.replyToBody !== undefined;
        });
    }

    function dirtyComposer(page) {
        const composer = findComposer(page);
        verify(composer !== null, "Composer must exist inside ChatPage");
        composer.fieldText = "draft for the previous chat";
        composer.replyToBody = "m001";
        composer.replyToSender = "Alice";
        composer.editingBody = "edited body";
        composer.editingMsgId = "m002";
        page._forwardMsgId = "m003";
        page.peerOnline = true;
        page.presenceText = "last seen recently";
        return composer;
    }

    function verifyComposerClean(composer, label) {
        verify(composer.fieldText === "", label + ": composer text must reset, got '" + composer.fieldText + "'");
        verify(composer.replyToBody === "", label + ": reply body must reset");
        verify(composer.replyToSender === "", label + ": reply sender must reset");
        verify(composer.editingBody === "", label + ": editing body must reset");
        verify(composer.editingMsgId === "", label + ": editing id must reset");
    }

    // PERF-2: switching chats reuses the open ChatPage in place: same
    // object, same depth, per-chat transient state reset, timeline
    // model re-opened on the new chat.
    function test_chat_switch_reuses_page() {
        const shell = makeShell();
        const ready = shell.win.ready;
        const row = shell.row;

        ready.openChat("alice@s.whatsapp.net", "Alice", "", false, 2);
        const pageA = row.currentItem;
        verify(pageA !== null && pageA.isChatPage === true, "first open must push a ChatPage");
        verify(row.depth === 2, "depth must be 2 after first open, got " + row.depth);
        verify(pageA.chatJid === "alice@s.whatsapp.net", "first chat must be Alice");

        const composer = dirtyComposer(pageA);
        ready.openChat("team@g.us", "Team Plasma", "", true, 1);

        verify(row.currentItem === pageA, "chat switch must reuse the same ChatPage object");
        verify(row.depth === 2, "depth must stay 2 on switch, got " + row.depth);
        verify(pageA.chatJid === "team@g.us", "chatJid must be the new chat, got " + pageA.chatJid);
        verify(pageA.chatName === "Team Plasma", "chatName must update before chatJid, got " + pageA.chatName);
        verify(pageA.chatIsGroup === true, "chatIsGroup must update");
        verify(pageA.unreadCount === 1, "unreadCount must update before chatJid, got " + pageA.unreadCount);
        verifyComposerClean(composer, "switch");
        verify(pageA._forwardMsgId === "", "forward target must reset");
        verify(pageA.peerOnline === false, "peerOnline must reset");
        verify(pageA.presenceText === "", "presenceText must reset");

        const timeline = findByName(pageA, "timeline");
        verify(timeline !== null, "timeline must exist");
        verify(timeline.model.chat_jid === "team@g.us", "timeline model must open the new chat, got " + timeline.model.chat_jid);

        // Re-selecting the same jid is a no-op: same page, draft kept.
        composer.fieldText = "keep this draft";
        ready.openChat("team@g.us", "Team Plasma", "", true, 1);
        verify(row.currentItem === pageA, "same-jid reselect must keep the same page");
        verify(composer.fieldText === "keep this draft", "same-jid reselect must not reset the composer");

        shell.win.destroy();
    }

    // PERF-2: a contact-info page pushed on top of chat A is popped by
    // the next openChat, landing back on the same ChatPage (depth 2).
    function test_chat_switch_from_contact_info() {
        const shell = makeShell();
        const ready = shell.win.ready;
        const row = shell.row;

        ready.openChat("alice@s.whatsapp.net", "Alice", "", false, 2);
        const pageA = row.currentItem;
        verify(row.depth === 2, "depth must be 2 after first open, got " + row.depth);
        const composer = dirtyComposer(pageA);

        ready.openContactInfo("alice@s.whatsapp.net");
        wait(40);
        verify(row.depth === 3, "contact info must push a third page, got depth " + row.depth);
        verify(row.currentItem !== pageA, "contact info must be on top");

        ready.openChat("team@g.us", "Team Plasma", "", true, 1);
        verify(row.currentItem === pageA, "switch from contact info must reuse the same ChatPage");
        verify(row.depth === 2, "depth must be back to 2, got " + row.depth);
        verify(pageA.chatJid === "team@g.us", "chatJid must be the new chat");
        verifyComposerClean(composer, "switch from contact info");

        shell.win.destroy();
    }
}
