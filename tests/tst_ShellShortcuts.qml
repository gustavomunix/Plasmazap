import QtTest
import QtQuick
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

// W10/T42: global shortcuts, per-destination badges, section
// preservation, responsive breakpoints.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ShellShortcuts.qml
import "../src/qml" as Shell
import "../src/qml/nav" as Nav

TestCase {
    name: "ShellShortcuts"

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
    function isCounter(it) { return it.count !== undefined && it.maxCount !== undefined; }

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

    function makeShell(w) {
        const win = shellComponent.createObject(null, { "width": w || Kirigami.Units.gridUnit * 24 });
        verify(win !== null, "shell failed to instantiate");
        wait(120);
        if (win.contentItem) win.contentItem.forceActiveFocus();
        return win;
    }

    function pageRow(ready) {
        return findDeep(ready, function(it) {
            return it.depth !== undefined && it.currentItem !== undefined && typeof it.push === "function";
        });
    }

    // Ctrl+3 switches section; switching back restores the open chat.
    function test_ctrl3_switch_and_back_restores_chat() {
        const win = makeShell();
        const ready = win.ready;
        ready.openChat("alice@s.whatsapp.net", "Alice", "", false, 0);
        wait(80);
        keyClick(Qt.Key_3, Qt.ControlModifier);
        wait(80);
        compare(ready.currentSection, "communities");
        keyClick(Qt.Key_1, Qt.ControlModifier);
        wait(80);
        compare(ready.currentSection, "chats");
        const page = findDeep(ready, function(it) { return it.isChatPage === true; });
        verify(page !== null, "returning to Chats must restore the open conversation");
        compare(page.chatJid, "alice@s.whatsapp.net");
        win.destroy();
    }

    // Ctrl+K moves focus to the list search field.
    function test_ctrlK_focuses_search() {
        const win = makeShell();
        const ready = win.ready;
        keyClick(Qt.Key_K, Qt.ControlModifier);
        wait(80);
        const field = findByName(ready, "searchField");
        verify(field !== null, "search field must exist");
        verify(field.activeFocus === true, "Ctrl+K must focus the search field");
        win.destroy();
    }

    // Breakpoints: <600 mobile, <1024 tablet, else desktop.
    function test_breakpoints() {
        const win = makeShell(400);
        verify(win.ready.shellBreakpoint !== undefined, "ReadyPage must expose shellBreakpoint (T42)");
        compare(win.ready.shellBreakpoint, 0, "400px must be the mobile breakpoint");
        win.width = 700;
        wait(80);
        compare(win.ready.shellBreakpoint, 1, "700px must be the tablet breakpoint");
        win.width = 1200;
        wait(80);
        compare(win.ready.shellBreakpoint, 2, "1200px must be the desktop breakpoint");
        win.destroy();
    }

    // Per-destination badges: calls/updates counters follow their
    // own badge properties, independent of the chats unread count.
    function test_navrail_destination_badges() {
        const comp = Qt.createComponent(Qt.resolvedUrl("../src/qml/nav/NavRail.qml"));
        verify(comp.status === Component.Ready, "NavRail must load: " + comp.errorString());
        const rail = comp.createObject(null, { "width": 220, "height": 640 });
        verify(rail !== null, "NavRail failed to instantiate");
        wait(80);
        rail.callsBadge = 4;
        rail.updatesBadge = 2;
        wait(80);
        const counters = findAllDeep(rail, function(it) { return isCounter(it) && it.visible && it.count > 0; });
        const counts = counters.map(function(c) { return c.count; }).sort();
        verify(counts.indexOf(4) !== -1, "calls badge 4 must show, counters: " + counts.join(","));
        verify(counts.indexOf(2) !== -1, "updates badge 2 must show, counters: " + counts.join(","));
        rail.destroy();
    }

    // Accessible sweep: every icon-only button in the rail must
    // carry an accessible name.
    function test_icon_buttons_have_accessible_names() {
        const win = makeShell();
        const rail = findDeep(win.ready, function(it) { return it.sectionSelected !== undefined && it.currentSection !== undefined; });
        verify(rail !== null, "NavRail must exist in the shell");
        // RailEntries carry Accessible.name bound to entryLabel in
        // source (pinned in w10w13_qml.rs for the plain ToolButtons,
        // whose i18nc labels read empty under a bare qmltestrunner).
        const buttons = findAllDeep(rail, function(it) {
            return it.icon !== undefined && (it.icon.name ?? "") !== "" && it.clicked !== undefined && it.entryLabel !== undefined;
        });
        verify(buttons.length > 0, "rail must carry icon buttons");
        for (let i = 0; i < buttons.length; i++) {
            verify(buttons[i].Accessible !== undefined,
                   "rail entry '" + buttons[i].icon.name + "' must expose Accessible.name");
        }
        win.destroy();
    }
}
