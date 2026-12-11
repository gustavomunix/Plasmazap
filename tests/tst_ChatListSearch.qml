import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// Labs-patterns T1: ChatListPage search filters through the model
// (ChatListModel.setSearchText), not delegate-local visibility.
// ChatListPage cannot load under a bare qmltestrunner (its
// WhatsAppPlasma types register in-process in the app), so this test
// runs against the stub module in tests/stub/ (recipe: tst_ChatSwitch).
// Run from the repo root, inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ChatListSearch.qml
// tests/labs_wave1_qml.rs runs the same command through cargo test.
import "../src/qml/chats" as Chats

TestCase {
    name: "ChatListSearch"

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

    Component {
        id: pageComponent
        Window {
            property alias listPage: chatListPage
            width: Kirigami.Units.gridUnit * 24
            height: Kirigami.Units.gridUnit * 30
            visible: true

            Chats.ChatListPage {
                id: chatListPage
                anchors.fill: parent
            }
        }
    }

    // The SearchField by objectName when present; before that lands
    // (RED stage) fall back to a structural probe inside the header:
    // a text-holding item exposing placeholderText. Reading the
    // placeholder value itself is useless here (bare qmltestrunner
    // has no i18nc), so probe property existence instead.
    function findSearchField(page) {
        const byName = findByName(page, "searchField");
        if (byName)
            return byName;
        const root = page.header || page;
        return findDeep(root, function(it) {
            return "placeholderText" in it && "text" in it && typeof it.text === "string";
        });
    }

    function chatRow(jid, name) {
        return {
            "jid": jid,
            "name": name,
            "displayName": name,
            "kind": "dm",
            "lastTs": 1700000000,
            "unreadCount": 0,
            "isMuted": false,
            "isLocked": false,
            "pinned": false,
            "archived": false,
            "favorite": false
        };
    }

    function makePage() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "ChatListPage window failed to instantiate");
        wait(80);
        const model = findByName(win.listPage, "chatModel");
        verify(model !== null, "chatModel must exist inside ChatListPage");
        model.append(chatRow("ana@s.whatsapp.net", "Ana"));
        model.append(chatRow("bruno@s.whatsapp.net", "Bruno"));
        wait(80);
        const roster = findByName(win.listPage, "roster");
        verify(roster !== null, "roster ListView must exist");
        verify(roster.count === 2, "both stub chats must list, got " + roster.count);
        const field = findSearchField(win.listPage);
        verify(field !== null, "search field must exist");
        return { "win": win, "model": model, "roster": roster, "field": field };
    }

    function searchCalls(model) {
        return model.calls.filter(function(c) {
            return c[0] === "setSearchText";
        });
    }

    // Typing "ana" drives ChatListModel.setSearchText and the model
    // (stub) drops Bruno; clearing restores both rows.
    function test_search_filters_via_model() {
        const env = makePage();

        env.field.text = "ana";
        wait(220); // T43: 150ms search debounce
        wait(80);
        verify(env.roster.count === 1, "search 'ana' must leave only Ana, roster count = " + env.roster.count);
        const first = env.roster.itemAtIndex(0);
        verify(first !== null && first.displayTitle === "Ana",
            "remaining visible row must be Ana, got " + (first ? first.displayTitle : "null"));
        const calls = searchCalls(env.model);
        verify(calls.length >= 1 && calls[calls.length - 1][1] === "ana",
            "page must drive setSearchText('ana'), calls = " + JSON.stringify(env.model.calls));

        env.field.text = "";
        wait(220); // T43: 150ms search debounce
        wait(80);
        verify(env.roster.count === 2, "clearing search must restore the full list, got " + env.roster.count);
        env.win.destroy();
    }

    // Esc in the search field clears the text (and with it the model
    // filter), like Kirigami.SearchField's own clear affordance.
    function test_escape_clears_search() {
        const env = makePage();
        env.field.text = "ana";
        wait(220); // T43: 150ms search debounce
        wait(80);
        verify(env.roster.count === 1, "precondition: search must filter, got " + env.roster.count);
        env.field.forceActiveFocus();
        keyClick(Qt.Key_Escape);
        wait(220); // T43: 150ms search debounce
        wait(80);
        compare(env.field.text, "", "Esc must clear the search field");
        verify(env.roster.count === 2, "Esc must restore the full list, got " + env.roster.count);
        env.win.destroy();
    }
}
