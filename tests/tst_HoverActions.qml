import QtTest
import QtQuick

// W13/T50: hover actions on message bubbles (react/reply/copy),
// visible on pointer hover and reachable by keyboard focus.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_HoverActions.qml
import "../src/qml/chat" as Chat

TestCase {
    name: "HoverActions"

    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) if (out.indexOf(data[i]) === -1) out.push(data[i]);
        if (item.contentItem && out.indexOf(item.contentItem) === -1) out.push(item.contentItem);
        if (item.header && out.indexOf(item.header) === -1) out.push(item.header);
        if (item.footer && out.indexOf(item.footer) === -1) out.push(item.footer);
        return out;
    }
    function findDeep(item, pred) {
        if (!item) return null;
        if (pred(item)) return item;
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) {
            const f = findDeep(kids[i], pred);
            if (f) return f;
        }
        return null;
    }
    function findByName(item, name) {
        return findDeep(item, function(it) { return it.objectName === name; });
    }
    function callsNamed(model, name) {
        return model.calls.filter(function(c) { return c[0] === name; });
    }

    Component {
        id: pageComponent
        Window {
            property alias chatPage: page
            width: 600
            height: 800
            visible: true
            Chat.ChatPage {
                id: page
                anchors.fill: parent
                chatJid: "a@s.whatsapp.net"
                chatName: "A"
                chatIsGroup: false
            }
        }
    }

    function makePage() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "ChatPage window failed");
        wait(80);
        const model = findByName(win.chatPage, "timelineModel");
        verify(model !== null, "timelineModel stub must exist");
        model.append({
            msgId: "m1", sender: "x@s.whatsapp.net", fromMe: false,
            ts: 1700000000, kind: "text", body: "hello body", status: "sent",
            ticks: 2, mediaId: "", quotedId: "", dayBreak: true,
            groupBegin: true, senderName: "Ana", avatarUrl: "", edited: false,
            revoked: false, starred: false, reactions: [], quotedSender: "",
            quotedBody: "", mediaUrl: "", thumbnail: "", mediaProgress: -1,
            mediaSize: 0, mediaDuration: 0, richData: "", orderId: "",
            orderStatus: "", pinned: false, waveform: [], animated: false,
            mediaState: "", dayBreak_: false
        });
        wait(80);
        return { win: win, page: win.chatPage, model: model };
    }

    function findDelegate(page) {
        return findDeep(page, function(it) { return it.msgId === "m1" && typeof it.replyRequested === "function"; });
    }

    // Keyboard path: focusing the bubble reveals the actions and
    // the same buttons emit reply/react as the menu would.
    function test_keyboard_focus_reveals_and_emits() {
        const fx = makePage();
        const delegate = findDelegate(fx.page);
        verify(delegate !== null, "message delegate must exist");
        const bar = findByName(delegate, "hoverActions");
        verify(bar !== null, "hover actions bar must exist on the bubble");
        verify(delegate.hoverActionsVisible === false, "actions must start hidden");
        delegate.forceActiveFocus();
        wait(50);
        verify(delegate.hoverActionsVisible === true,
               "keyboard focus must reveal hover actions");
        const composer = findDeep(fx.page, function(it) { return typeof it.trySend === "function" && it.fieldText !== undefined; });
        findByName(bar, "hoverReplyButton").clicked(null);
        wait(30);
        verify(composer.replyToBody === "hello body",
               "hover reply must quote the body, got: " + composer.replyToBody);
        findByName(bar, "hoverReactButton").clicked(null);
        wait(30);
        const reacts = callsNamed(fx.model, "reactToMessage");
        verify(reacts.length === 1 && reacts[0][3] === "👍",
               "hover react must emit thumbs-up once, got: " + JSON.stringify(reacts));
        fx.win.destroy();
    }

    // Pointer path: moving the mouse over the bubble reveals actions.
    function test_pointer_hover_reveals() {
        const fx = makePage();
        const delegate = findDelegate(fx.page);
        verify(delegate !== null, "message delegate must exist");
        verify(delegate.hoverActionsVisible === false, "actions must start hidden");
        mouseMove(delegate, Math.max(10, delegate.width / 2), Math.max(5, delegate.height / 2));
        wait(80);
        verify(delegate.hoverActionsVisible === true,
               "pointer hover must reveal hover actions");
        fx.win.destroy();
    }
}
