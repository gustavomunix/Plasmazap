import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// F2b.1 regression test: the Composer Pane collapsed to padding height
// because its RowLayout was anchored (fill) next to a sibling DropArea, so
// no text box was visible. The Pane must size from its single input row.
import "../src/qml/chat" as Chat

TestCase {
    name: "Composer"

    Component {
        id: composerComponent
        Chat.Composer {
        }
    }

    function makeComposer() {
        const c = composerComponent.createObject(null, {
            width: 400
        });
        verify(c !== null, "Composer failed to instantiate");
        return c;
    }

    // The composer must be at least one input row tall.
    function test_composer_has_visible_height() {
        const c = makeComposer();
        verify(c.height >= Kirigami.Units.gridUnit * 2,
            "composer must be at least one row tall, got: " + c.height);
        c.destroy();
    }

    // qmltestrunner exposes no findChild: walk the visual tree instead
    // (the Pane reparents the row into its contentItem, still reachable).
    function findByName(item, name) {
        if (item.objectName === name)
            return item;
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) {
            const found = findByName(kids[i], name);
            if (found)
                return found;
        }
        return null;
    }

    // F4: at width 600 the field must fill the row (Kaidan
    // ChatPageSendingPane messageArea Layout.fillWidth inside a
    // pane-filling layout), not shrink to its placeholder width.
    function test_composer_field_fills_width_600() {
        const c = composerComponent.createObject(null, {
            width: 600
        });
        verify(c !== null, "Composer failed to instantiate");
        wait(30);
        const field = findByName(c, "composerField");
        verify(field !== null, "composerField must exist");
        // Pane ancestor (owns leftPadding/rightPadding).
        let pane = field.parent;
        while (pane && pane.leftPadding === undefined)
            pane = pane.parent;
        verify(pane !== null, "composer Pane must exist");
        const row = field.parent;
        let others = 0;
        let visibleCount = 0;
        const kids = row.children || [];
        for (let i = 0; i < kids.length; i++) {
            if (!kids[i].visible)
                continue;
            visibleCount++;
            if (kids[i] !== field)
                others += kids[i].width;
        }
        const expected = 600 - pane.leftPadding - pane.rightPadding - others - row.spacing * (visibleCount - 1) - 1;
        verify(field.width >= expected, "composerField must fill the 600px row: width " + field.width + " < expected " + expected + " (row width " + row.width + ", pane width " + pane.width + ")");
        c.destroy();
    }

    // The text field must exist, be visible and take vertical space.
    function test_composer_field_visible() {
        const c = makeComposer();
        const field = findByName(c, "composerField");
        verify(field !== null, "composerField must exist");
        verify(field.visible, "composerField must be visible");
        verify(field.height > 0, "composerField must have height, got: " + field.height);
        c.destroy();
    }
}
