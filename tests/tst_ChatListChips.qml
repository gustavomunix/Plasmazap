import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// W11/T43: visible filter chips, debounced search, keyboard nav,
// rich previews (typing>draft>message), empty-state actions.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ChatListChips.qml
import "../src/qml/chats" as Chats

TestCase {
    name: "ChatListChips"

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
    function findByName(item, name) {
        return findDeep(item, function(it) { return it.objectName === name; });
    }
    function callsNamed(model, name) {
        return model.calls.filter(function(c) { return c[0] === name; });
    }

    Component {
        id: pageComponent
        Window {
            property alias listPage: chatListPage
            width: Kirigami.Units.gridUnit * 24
            height: Kirigami.Units.gridUnit * 30
            visible: true
            Chats.ChatListPage { id: chatListPage; anchors.fill: parent }
        }
    }

    function makePage() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "ChatListPage window failed");
        wait(100);
        const model = findByName(win.listPage, "chatModel");
        verify(model !== null, "chatModel stub must exist");
        return { win: win, page: win.listPage, model: model };
    }

    function row(jid, name, extra) {
        return Object.assign({
            "jid": jid, "name": name, "displayName": name, "kind": "dm",
            "lastTs": 1700000000, "unreadCount": 0, "isMuted": false,
            "isLocked": false, "pinned": false, "archived": false, "favorite": false,
            "lastMessage": "hello", "lastMessageIsOwn": false, "lastMessageSenderName": "",
            "isFallbackName": false, "avatarUrl": "", "labelNames": [], "labelColors": [],
            "previewKind": "message", "draft": "", "previewText": "hello",
            "lastMessageStatus": "", "isChannel": false, "unreadMention": 0,
            "parentCommunity": ""
        }, extra || {});
    }

    // Chip Unread filters and shows the count.
    function test_chip_unread_filters() {
        const ctx = makePage();
        const chip = findByName(ctx.page, "filterChip1");
        verify(chip !== null, "visible Unread chip must exist (T43)");
        chip.clicked();
        wait(50);
        const calls = callsNamed(ctx.model, "requestChatFilter");
        verify(calls.length >= 1 && calls[calls.length - 1][1] === 1,
               "Unread chip must request filter 1, got: " + JSON.stringify(ctx.model.calls));
        ctx.win.destroy();
    }

    // Fast typing collapses into one model reload (150ms debounce).
    function test_search_debounce_single_reload() {
        const ctx = makePage();
        const field = findByName(ctx.page, "searchField");
        verify(field !== null, "search field must exist");
        ctx.model.calls = [];
        field.text = "a";
        field.text = "al";
        field.text = "ali";
        wait(300);
        const calls = callsNamed(ctx.model, "setSearchText");
        verify(calls.length === 1, "debounced search must fire once, got: " + JSON.stringify(ctx.model.calls));
        compare(calls[0][1], "ali");
        ctx.win.destroy();
    }

    // Down, Down, Return opens the second conversation.
    function test_keyboard_down_down_return_opens_second() {
        const ctx = makePage();
        ctx.model.append(row("a@s.whatsapp.net", "A"));
        ctx.model.append(row("b@s.whatsapp.net", "B"));
        ctx.model.append(row("c@s.whatsapp.net", "C"));
        wait(80);
        let opened = null;
        ctx.page.chatSelected.connect(function(jid) { opened = jid; });
        const roster = findByName(ctx.page, "roster");
        verify(roster !== null, "roster must exist");
        roster.forceActiveFocus();
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Down);
        wait(50);
        compare(roster.currentIndex, 1);
        keyClick(Qt.Key_Return);
        wait(50);
        compare(opened, "b@s.whatsapp.net");
        ctx.win.destroy();
    }

    Component {
        id: delegateComponent
        Chats.ChatDelegate { width: 400 }
    }

    function makeDelegate(modelExtra) {
        const base = {
            jid: "a@s.whatsapp.net", name: "A", kind: "group", lastTs: 1700000000,
            unreadCount: 0, isMuted: false, isLocked: false, pinned: false,
            archived: false, favorite: false, index: 0,
            model: Object.assign({
                displayName: "A", lastMessage: "hello", lastMessageIsOwn: false,
                lastMessageSenderName: "", isFallbackName: false, avatarUrl: "",
                labelNames: [], labelColors: [], previewKind: "message", draft: "",
                previewText: "hello", lastMessageStatus: "read", isChannel: false,
                unreadMention: 0, parentCommunity: ""
            }, modelExtra || {})
        };
        const d = delegateComponent.createObject(null, base);
        verify(d !== null, "ChatDelegate failed to instantiate");
        return d;
    }

    // Preview precedence: typing beats draft; whitespace draft ignored;
    // voice preview text passes through.
    function test_preview_precedence() {
        verify(typeof makeDelegate({}).previewLine === "function", "delegate must expose previewLine() (T43)");
        let d = makeDelegate({ previewKind: "typing", draft: "draft text" });
        verify(d.previewLine().indexOf("typing") !== -1, "typing must win over draft, got: " + d.previewLine());
        d.destroy();
        d = makeDelegate({ previewKind: "draft", draft: "   ", previewText: "hello" });
        compare(d.previewLine(), "hello");
        d.destroy();
        d = makeDelegate({ previewKind: "draft", draft: "call me", previewText: "hello" });
        verify(d.previewLine().indexOf("call me") !== -1, "draft must show, got: " + d.previewLine());
        d.destroy();
        d = makeDelegate({ previewText: "Voice 0:14" });
        compare(d.previewLine(), "Voice 0:14");
        d.destroy();
        d = makeDelegate({ previewKind: "recording" });
        verify(d.previewLine().indexOf("recording") !== -1, "recording must show distinct verb, got: " + d.previewLine());
        d.destroy();
    }

    // Empty state offers Clear search while a query runs.
    function test_empty_state_clear_search_action() {
        const ctx = makePage();
        const field = findByName(ctx.page, "searchField");
        field.text = "zzzz";
        wait(300);
        const btn = findByName(ctx.page, "emptyClearSearch");
        verify(btn !== null, "empty state must offer Clear search (T43)");
        verify(btn.visible === true, "Clear search must show while searching");
        btn.clicked();
        wait(300);
        compare(field.text, "");
        ctx.win.destroy();
    }
}
