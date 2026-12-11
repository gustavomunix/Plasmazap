import QtTest
import QtQuick

// T42 restante: Ctrl+F in-conversation search — the ChatPage search
// bar runs MessageModel.searchInChat, cycles matches through
// jumpToId and reports "n of m". ReadyPage owns the Ctrl+F chord.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_InChatSearch.qml
import "../src/qml/chat" as Chat

TestCase {
    name: "InChatSearch"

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
        return { win: win, page: win.chatPage, model: model };
    }

    function appendRow(model, id, body) {
        model.append({
            msgId: id, sender: "x@s.whatsapp.net", fromMe: false,
            ts: 1700000000, kind: "text", body: body, status: "sent",
            ticks: 2, mediaId: "", quotedId: "", dayBreak: false,
            groupBegin: true, senderName: "", avatarUrl: "", edited: false,
            revoked: false, starred: false, reactions: [], quotedSender: "",
            quotedBody: "", mediaUrl: "", thumbnail: "", mediaProgress: -1,
            mediaSize: 0, mediaDuration: 0, richData: "", orderId: "",
            orderStatus: ""
        });
    }

    // Ctrl+F surface: toggle shows the bar and focuses the field;
    // typing runs searchInChat once per query and jumps to a hit.
    function test_toggle_shows_bar_and_search_jumps() {
        const fx = makePage();
        appendRow(fx.model, "m1", "hello needle world");
        appendRow(fx.model, "m2", "nothing here");
        appendRow(fx.model, "m3", "another needle");
        verify(typeof fx.page.toggleInChatSearch === "function",
               "ChatPage must expose toggleInChatSearch (Ctrl+F target)");
        fx.page.toggleInChatSearch();
        wait(50);
        verify(fx.page.inChatSearchVisible === true, "search bar must be visible after toggle");
        const field = findByName(fx.page, "inChatSearchField");
        verify(field !== null, "inChatSearchField must exist");
        verify(field.activeFocus === true, "search field must take focus on toggle");
        field.text = "needle";
        wait(50);
        const searches = callsNamed(fx.model, "searchInChat");
        verify(searches.length >= 1, "typing must call searchInChat, got: " + JSON.stringify(fx.model.calls));
        verify(fx.page.inChatSearchMatchCount === 2,
               "expected 2 matches, got: " + fx.page.inChatSearchMatchCount);
        const jumps = callsNamed(fx.model, "jumpToId");
        verify(jumps.length >= 1, "first hit must jump via jumpToId");
        fx.win.destroy();
    }

    // T56 correction: a jump the bridge cannot resolve (outside the
    // loaded history even after paging) shows the honest notice
    // instead of failing silently; a hit clears it.
    function test_jump_miss_shows_notice() {
        const fx = makePage();
        appendRow(fx.model, "m1", "hello there");
        const miss = fx.page.jumpToMessage("ghost-id");
        verify(miss === -1, "missing id must report -1, got: " + miss);
        verify(fx.page.jumpNotFound === true, "miss must set jumpNotFound");
        const label = findByName(fx.page, "jumpNotFoundLabel");
        verify(label !== null && label.visible === true, "jump notice must be visible");
        // (label text is i18nc-bound; the stub has no i18nc, so the
        // visible notice itself is the assertion here.)
        const hit = fx.page.jumpToMessage("m1");
        verify(hit >= 0, "loaded id must jump, got: " + hit);
        verify(fx.page.jumpNotFound === false, "hit must clear the notice");
        fx.win.destroy();
    }

    // Next/prev cycle wraps; empty query clears matches without jumping.
    function test_next_prev_cycle_and_clear() {
        const fx = makePage();
        appendRow(fx.model, "m1", "needle one");
        appendRow(fx.model, "m2", "needle two");
        fx.page.toggleInChatSearch();
        const field = findByName(fx.page, "inChatSearchField");
        field.text = "needle";
        wait(50);
        verify(fx.page.inChatSearchMatchCount === 2, "setup: 2 matches expected");
        fx.page.inChatSearchNext();
        fx.page.inChatSearchNext();
        fx.page.inChatSearchPrev();
        const jumps = callsNamed(fx.model, "jumpToId");
        verify(jumps.length >= 3, "next/prev must jump, got: " + JSON.stringify(jumps));
        field.text = "";
        wait(50);
        verify(fx.page.inChatSearchMatchCount === 0, "clearing the query clears matches");
        fx.page.toggleInChatSearch();
        verify(fx.page.inChatSearchVisible === false, "second toggle hides the bar");
        fx.win.destroy();
    }
}
