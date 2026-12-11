import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// W12/T44: typing delegate (group names + overflow, recording
// distinct, empty chat still shows it), oldest-prefetch lookahead,
// unread divider, jump-to-message, drag-drop preview.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ChatTyping.qml
import "../src/qml/chat" as Chat

TestCase {
    name: "ChatTyping"

    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) if (out.indexOf(data[i]) === -1) out.push(data[i]);
        if (item.contentItem && out.indexOf(item.contentItem) === -1) out.push(item.contentItem);
        if (item.header && out.indexOf(item.header) === -1) out.push(item.header);
        if (item.footer && out.indexOf(item.footer) === -1) out.push(item.footer);
        const acts = item.actions || [];
        for (let i = 0; i < acts.length; i++) if (out.indexOf(acts[i]) === -1) out.push(acts[i]);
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
    function findAllDeep(item, pred, out) {
        out = out || [];
        if (!item) return out;
        if (pred(item)) out.push(item);
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) findAllDeep(kids[i], pred, out);
        return out;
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
                chatIsGroup: true
            }
        }
    }

    function makePage() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "ChatPage window failed");
        wait(80);
        const model = findByName(win.chatPage, "timelineModel");
        verify(model !== null, "timelineModel stub must exist");
        return { win: win, page: win.chatPage, model: model };
    }

    function appendRow(model, overrides) {
        model.append(Object.assign({
            msgId: "m1", sender: "x@s.whatsapp.net", fromMe: false,
            ts: 1700000000, kind: "text", body: "hi", status: "sent",
            ticks: 2, mediaId: "", quotedId: "", dayBreak: true,
            groupBegin: true, senderName: "", avatarUrl: "", edited: false,
            revoked: false, starred: false, reactions: [], quotedSender: "",
            quotedBody: "", mediaUrl: "", thumbnail: "", mediaProgress: -1,
            mediaSize: 0, mediaDuration: 0, richData: "", orderId: "",
            orderStatus: ""
        }, overrides || {}));
    }

    // Group with 3 typists shows "Ana, Marcos +1".
    function test_group_typing_label_overflow() {
        const ctx = makePage();
        verify(typeof ctx.page.typingLabelText === "function", "ChatPage must expose typingLabelText() (T44)");
        ctx.model.typing_names = "Ana, Marcos, Zoe";
        ctx.model.typing_count = 3;
        ctx.model.typing_kind = "typing";
        ctx.model.peer_typing = true;
        wait(30);
        const label = ctx.page.typingLabelText();
        verify(label.indexOf("Ana, Marcos +1") !== -1, "expected overflow label, got: " + label);
        verify(label.indexOf("typing") !== -1, "label must carry the verb, got: " + label);
        ctx.model.typing_kind = "recording";
        const rec = ctx.page.typingLabelText();
        verify(rec.indexOf("recording") !== -1, "recording must be distinct, got: " + rec);
        ctx.win.destroy();
    }

    // Empty chat + typing: the bubble still shows (no empty-state swallow).
    function test_empty_chat_typing_bubble_visible() {
        const ctx = makePage();
        ctx.model.peer_typing = true;
        ctx.model.typing_names = "Ana";
        ctx.model.typing_count = 1;
        ctx.model.typing_kind = "typing";
        wait(50);
        const bubble = findByName(ctx.page, "typingBubble");
        verify(bubble !== null, "typing bubble must exist (T44)");
        verify(bubble.visible === true, "typing bubble must show even with zero messages");
        ctx.win.destroy();
    }

    // Prefetch fires before atYBeginning (lookahead 8 rows).
    function test_prefetch_before_beginning() {
        const ctx = makePage();
        for (let i = 0; i < 30; i++)
            appendRow(ctx.model, { msgId: "m" + i });
        wait(80);
        ctx.model.has_more = true;
        ctx.model.calls = [];
        const timeline = findByName(ctx.page, "timeline");
        verify(timeline !== null, "timeline must exist");
        timeline.contentY = 40;
        wait(80);
        const calls = callsNamed(ctx.model, "loadOlder");
        verify(calls.length >= 1, "prefetch must call loadOlder before atYBeginning, calls: " + JSON.stringify(ctx.model.calls));
        verify(timeline.atYBeginning === false, "contentY=40 must not be atYBeginning yet");
        ctx.win.destroy();
    }

    // Unread divider sits only on the first unread row.
    function test_unread_divider_only_first_unread() {
        const ctx = makePage();
        for (let i = 0; i < 5; i++)
            appendRow(ctx.model, { msgId: "m" + i, groupBegin: i === 0 });
        ctx.page._openUnread = 2;
        wait(80);
        const marked = findAllDeep(ctx.page, function(it) {
            return it.msgId !== undefined && it.showUnreadDivider !== undefined && it.showUnreadDivider === true;
        });
        verify(marked.length === 1, "exactly one divider row must show, got: " + marked.length);
        // Newest-first: first unread (topmost unread) is index unread-1.
        compare(marked[0].index, 1);
        ctx.win.destroy();
    }

    // Jump-to-message resolves the id through the model.
    function test_jump_to_message_calls_model() {
        const ctx = makePage();
        for (let i = 0; i < 5; i++)
            appendRow(ctx.model, { msgId: "m" + i });
        wait(80);
        verify(typeof ctx.page.jumpToMessage === "function", "ChatPage must expose jumpToMessage(id) (T44)");
        ctx.model.calls = [];
        ctx.page.jumpToMessage("m3");
        wait(50);
        const calls = callsNamed(ctx.model, "jumpToId");
        verify(calls.length === 1 && calls[0][1] === "m3",
               "jumpToId must be called with the id, got: " + JSON.stringify(ctx.model.calls));
        ctx.win.destroy();
    }

    // T48: dropped file opens the composer's unified send
    // confirmation; Confirm sends through the composer fileChosen
    // path exactly once (supersedes the T44 drop-preview bar).
    function test_drop_preview_then_confirm_sends() {
        const ctx = makePage();
        verify(typeof ctx.page.dropUrl === "function", "ChatPage must expose dropUrl(url) (T44)");
        ctx.page.dropUrl("file:///tmp/photo.png");
        wait(50);
        const dialog = findByName(ctx.page, "sendConfirmDialog");
        verify(dialog !== null && dialog.visible === true, "drop must open the send confirmation before sending");
        verify(callsNamed(ctx.model, "sendMedia").length === 0, "nothing must send before Confirm");
        const confirm = findByName(ctx.page, "sendConfirmButton");
        verify(confirm !== null, "sendConfirmButton must exist");
        confirm.clicked();
        wait(50);
        const sends = callsNamed(ctx.model, "sendMedia");
        verify(sends.length === 1, "Confirm must send once, got: " + JSON.stringify(ctx.model.calls));
        compare(sends[0][2], "photos");
        ctx.win.destroy();
    }
}
