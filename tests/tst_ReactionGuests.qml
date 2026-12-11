import QtTest
import QtQuick

// Closure (T46 remainder): reaction-detail sheet over the store's
// per-reactor rows and the event guest list over event_responses —
// both data sets exist in the store, so both sheets are wired to
// real bridge invokables (reactionDetail / eventGuests).
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ReactionGuests.qml
import "../src/qml/chat" as Chat

TestCase {
    name: "ReactionGuests"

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

    // Tapping the reaction pill opens the detail sheet fed by the
    // bridge's per-reactor rows.
    function test_reaction_pill_opens_detail() {
        const fx = makePage();
        appendRow(fx.model, { msgId: "m1", body: "party", reactions: ["👍 2"] });
        wait(80);
        const area = findByName(fx.page, "reactionPillArea");
        verify(area !== null, "reaction pill click area must exist");
        area.clicked(null);
        wait(50);
        const calls = callsNamed(fx.model, "reactionDetail");
        verify(calls.length === 1 && calls[0][2] === "m1",
               "pill tap must query reactionDetail once for m1, got: " + JSON.stringify(calls));
        const dialog = findByName(fx.page, "reactionDetailDialog");
        verify(dialog !== null && dialog.visible === true, "reaction detail dialog must open");
        const list = findByName(dialog, "reactionDetailList");
        verify(list !== null && list.count === 2,
               "detail list must carry both reactors, count: " + (list ? list.count : -1));
        fx.win.destroy();
    }

    // Event guests button queries eventGuests and lists responses.
    function test_event_guests_lists_responses() {
        const fx = makePage();
        appendRow(fx.model, {
            msgId: "ev1", kind: "event", body: "Launch",
            richData: JSON.stringify({ name: "Launch", going: 1, maybe: 0, declined: 1, myResponse: "" })
        });
        wait(80);
        const button = findByName(fx.page, "eventGuestsButton");
        verify(button !== null, "event guests button must exist");
        button.clicked(null);
        wait(50);
        const calls = callsNamed(fx.model, "eventGuests");
        verify(calls.length === 1 && calls[0][2] === "ev1",
               "guests tap must query eventGuests once for ev1, got: " + JSON.stringify(calls));
        const dialog = findByName(fx.page, "guestListDialog");
        verify(dialog !== null && dialog.visible === true, "guest list dialog must open");
        const list = findByName(dialog, "guestList");
        verify(list !== null && list.count === 2,
               "guest list must carry both responses, count: " + (list ? list.count : -1));
        fx.win.destroy();
    }
}
