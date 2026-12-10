import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// Labs-patterns T3: NavRail unread badge + labelled/icon-only modes.
// NavRail needs no WhatsAppPlasma types, so it loads directly; the
// MessageCounter pill is found structurally (count + maxCount roles).
// Run from the repo root, inside `nix develop`:
//   QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_NavRail.qml
// tests/labs_wave1_qml.rs runs the same command through cargo test.
import "../src/qml/nav" as Nav

TestCase {
    name: "NavRail"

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

    function findAllDeep(item, pred, out) {
        out = out || [];
        if (!item)
            return out;
        if (pred(item))
            out.push(item);
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++)
            findAllDeep(kids[i], pred, out);
        return out;
    }

    function isCounter(it) {
        return it.count !== undefined && it.maxCount !== undefined;
    }

    function visibleCounters(rail) {
        return findAllDeep(rail, function(it) {
            return isCounter(it) && it.visible && it.count > 0;
        });
    }

    Component {
        id: railComponent
        Nav.NavRail {
        }
    }

    function makeRail() {
        const rail = railComponent.createObject(null, { "width": 220, "height": 640 });
        verify(rail !== null, "NavRail failed to instantiate");
        wait(80);
        return rail;
    }

    // Labelled shell: unreadCount > 0 shows exactly one badge pill on
    // the Chats entry carrying the count; zero hides it again.
    function test_badge_visible_when_unread() {
        const rail = makeRail();
        rail.unreadCount = 5;
        wait(80);
        const shown = visibleCounters(rail);
        verify(shown.length === 1, "exactly one badge must show for 5 unread, got " + shown.length);
        compare(shown[0].count, 5);
        compare(String(shown[0].text), "5");

        rail.unreadCount = 150;
        wait(80);
        const capped = visibleCounters(rail);
        verify(capped.length === 1, "badge must stay single above the cap");
        compare(String(capped[0].text), "99+", "badge must cap at 99+");

        rail.unreadCount = 0;
        wait(80);
        verify(visibleCounters(rail).length === 0, "badge must hide at zero unread");
        rail.destroy();
    }

    // Icon-only shells badge the Chats entry's corner instead of the
    // row pill (exactly one visible counter either way).
    function test_badge_visible_icon_only() {
        const rail = makeRail();
        rail.unreadCount = 3;
        rail.labelled = false;
        wait(80);
        const shown = visibleCounters(rail);
        verify(shown.length === 1, "icon-only rail must show one corner badge, got " + shown.length);
        compare(shown[0].count, 3);
        rail.destroy();
    }

    // Every routed section has a rail entry: the labelled stack plus
    // the collapsible More group (locked/archived/starred/blocklist).
    function test_all_sections_present() {
        const rail = makeRail();
        rail.moreExpanded = true;
        wait(80);
        const sections = findAllDeep(rail, function(it) {
            return it.section !== undefined && it.entryLabel !== undefined;
        }).map(function(it) {
            return it.section;
        });
        for (const want of ["chats", "updates", "channels", "communities", "calls", "media", "scheduled", "locked", "archived", "starred", "blocklist"])
            verify(sections.indexOf(want) !== -1, "rail must carry section '" + want + "', got " + sections.join(","));
        rail.destroy();
    }
}
