import QtTest
import QtQuick

// T56: global search overlay — open, debounced runSearch, hit
// activation emits (chat,id); media filter narrows; MediaPage gallery
// filter hides non-matching kinds.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_GlobalSearch.qml
import "../src/qml/search" as Search
import "../src/qml/media" as Media

TestCase {
    name: "GlobalSearch"

    Component {
        id: overlayComponent
        Window {
            property alias overlay: ov
            width: 800
            height: 600
            visible: true
            Search.GlobalSearchOverlay { id: ov; anchors.fill: parent }
        }
    }

    Component {
        id: mediaComponent
        Window {
            property alias page: mp
            width: 800
            height: 600
            visible: true
            Media.MediaPage { id: mp; anchors.fill: parent }
        }
    }

    function findDeep(item, pred) {
        if (!item) return null;
        if (pred(item)) return item;
        const kids = (item.children || []).concat(item.data || []);
        if (item.contentItem) kids.push(item.contentItem);
        for (let i = 0; i < kids.length; i++) {
            const f = findDeep(kids[i], pred);
            if (f) return f;
        }
        return null;
    }

    function test_open_search_activate() {
        const win = overlayComponent.createObject(null);
        verify(win !== null, "overlay window failed");
        wait(80);
        const signals = [];
        win.overlay.hitActivated.connect(function(chat, id) { signals.push([chat, id]); });
        win.overlay.open();
        verify(win.overlay.visible === true, "overlay visible after open()");
        const field = findDeep(win.overlay, function(it) { return it.objectName === "globalSearchField"; });
        verify(field !== null, "globalSearchField must exist");
        field.text = "needle";
        win.overlay.runSearch();
        verify(win.overlay.hitCount === 2, "expected 2 hits, got: " + win.overlay.hitCount);
        win.overlay.activateHit(0);
        verify(signals.length === 1 && signals[0][0] === "a@s.whatsapp.net" && signals[0][1] === "m1",
               "activateHit must emit (chat,id), got: " + JSON.stringify(signals));
        verify(win.overlay.visible === false, "overlay closes on activate");
        win.destroy();
    }

    function test_pinned_panel_jumps() {
        const win = overlayComponent.createObject(null);
        verify(win !== null, "overlay window failed");
        wait(80);
        const signals = [];
        win.overlay.hitActivated.connect(function(chat, id) { signals.push([chat, id]); });
        win.overlay.open();
        wait(50);
        verify(win.overlay.pinnedCount === 1, "expected 1 pinned, got: " + win.overlay.pinnedCount);
        const list = findDeep(win.overlay, function(it) { return it.objectName === "globalSearchPinned"; });
        verify(list !== null && list.visible === true, "pinned panel must be visible with empty query");
        win.overlay.activatePinned(0);
        verify(signals.length === 1 && signals[0][0] === "a@s.whatsapp.net" && signals[0][1] === "p1",
               "activatePinned must jump by (chat,id), got: " + JSON.stringify(signals));
        win.destroy();
    }

    function test_media_filter_hides_images() {
        const win = mediaComponent.createObject(null);
        verify(win !== null, "MediaPage window failed");
        wait(80);
        verify(typeof win.page.setMediaFilter === "function", "MediaPage must expose setMediaFilter");
        win.page.setMediaFilter("document");
        wait(50);
        verify(win.page.currentFilter === "document", "filter stored");
        const items = win.page.mediaItems;
        verify(items.length === 1 && items[0].kind === "document",
               "document filter must hide images, got: " + JSON.stringify(items));
        win.page.setMediaFilter("all");
        verify(win.page.mediaItems.length === 3, "all filter shows everything");
        win.destroy();
    }
}
