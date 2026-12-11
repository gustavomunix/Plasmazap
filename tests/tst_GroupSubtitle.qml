import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// T41 restante: group header subtitle "N members" — ReadyPage
// resolves participantCount from contactInfo at openChat time and
// ChatPage renders it under the group name; typing outranks it and
// 1:1 presence is untouched.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_GroupSubtitle.qml
import "../src/qml" as Shell

TestCase {
    name: "GroupSubtitle"

    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) if (out.indexOf(data[i]) === -1) out.push(data[i]);
        if (item.contentItem && out.indexOf(item.contentItem) === -1) out.push(item.contentItem);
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

    Component {
        id: shellComponent
        Window {
            property alias ready: readyPage
            width: Kirigami.Units.gridUnit * 24
            height: Kirigami.Units.gridUnit * 30
            visible: true
            Shell.ReadyPage { id: readyPage; anchors.fill: parent }
        }
    }

    function makeShell() {
        const win = shellComponent.createObject(null);
        verify(win !== null, "shell failed to instantiate");
        wait(100);
        return win;
    }

    function openPage(win, jid, name, isGroup) {
        win.ready.openChat(jid, name, "", isGroup, 0);
        wait(80);
        const page = findDeep(win.ready, function(it) { return it.isChatPage === true; });
        verify(page !== null, "ChatPage must be open");
        return page;
    }

    // Group open resolves the member count into the header subtitle.
    function test_group_subtitle_shows_member_count() {
        const win = makeShell();
        const page = openPage(win, "123@g.us", "Family", true);
        verify(page.chatParticipantCount === 12,
               "openChat must pass participantCount=12 (stub), got: " + page.chatParticipantCount);
        verify(page.subtitleText.indexOf("12") !== -1 && page.subtitleText.indexOf("members") !== -1,
               "group subtitle must read '12 members', got: " + page.subtitleText);
        win.destroy();
    }

    // Typing outranks the member count; 1:1 keeps presence text.
    function test_typing_outranks_and_1to1_unchanged() {
        const win = makeShell();
        const page = openPage(win, "123@g.us", "Family", true);
        const model = findByName(page, "timelineModel");
        verify(model !== null, "timelineModel stub must exist");
        model.peer_typing = true;
        wait(50);
        verify(page.subtitleText.indexOf("typing") !== -1,
               "typing must outrank member count, got: " + page.subtitleText);
        model.peer_typing = false;
        const dm = openPage(win, "alice@s.whatsapp.net", "Alice", false);
        verify(dm.chatParticipantCount === 0, "1:1 chat must carry no participant count");
        verify(dm.subtitleText.indexOf("members") === -1,
               "1:1 subtitle must not show members, got: " + dm.subtitleText);
        win.destroy();
    }
}
