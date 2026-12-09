import QtTest
import QtQuick
import QtQuick.Shapes
import org.kde.kirigami as Kirigami

// PERF-4 (chat-switch plan): the bubble tail must be a plain Shape, not the
// Kaidan mask stack (tailBase + tailMask layer + MultiEffect) that forces an
// offscreen layer render per bubble. For isOwn true/false and showTail
// true/false: no descendant enables a layer, no MultiEffect anywhere, the
// tail Shape is visible iff showTail and sits in the tailSize strip on the
// sender side flush with the top, and mainBG keeps its margins.
// Run:
//   QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_MessageBackground.qml
import "../src/qml/elements" as Elements

TestCase {
    name: "MessageBackground"

    Component {
        id: bgComponent
        Elements.MessageBackground {
        }
    }

    // Walk visual children plus `data` (same shape as tst_Labels).
    function collectAll(item, out) {
        out.push(item);
        let kids = (item.children || []).concat(item.data || []);
        if (item.contentItem && item.contentItem !== item)
            kids.push(item.contentItem);
        for (let i = 0; i < kids.length; i++) {
            if (kids.indexOf(kids[i]) === i)
                collectAll(kids[i], out);
        }
        return out;
    }

    // Reading a property a QML type does not have is undefined, not an
    // exception, but stay defensive like tst_Labels.findByIcon.
    function readProp(item, name) {
        try {
            return item[name];
        } catch (e) {
            return undefined;
        }
    }

    function findByObjectName(item, name) {
        const all = collectAll(item, []);
        for (let i = 0; i < all.length; i++) {
            if (all[i].objectName === name)
                return all[i];
        }
        return null;
    }

    // mainBG carries objectName in the Shape implementation; on the old
    // mask implementation the same rect is the only rounded Rectangle, so
    // the margin guard below is meaningful (and green) on both sides.
    function findMainBG(item) {
        const named = findByObjectName(item, "mainBG");
        if (named)
            return named;
        const all = collectAll(item, []);
        for (let i = 0; i < all.length; i++) {
            const r = readProp(all[i], "radius");
            if (typeof r === "number" && r > 0)
                return all[i];
        }
        return null;
    }

    function makeBg(isOwn, showTail) {
        const bg = bgComponent.createObject(null, {
            "width": 200,
            "height": 90,
            "isOwn": isOwn,
            "showTail": showTail
        });
        verify(bg !== null, "MessageBackground failed to instantiate");
        wait(30);
        return bg;
    }

    function near(a, b) {
        return Math.abs(a - b) < 0.5;
    }

    // The perf point: nothing in the tree may force a layer render, and the
    // MultiEffect mask stack must be gone entirely.
    function test_no_layers_no_multieffect() {
        const cases = [[true, true], [true, false], [false, true], [false, false]];
        for (let c = 0; c < cases.length; c++) {
            const bg = makeBg(cases[c][0], cases[c][1]);
            const all = collectAll(bg, []);
            for (let i = 0; i < all.length; i++) {
                const layer = readProp(all[i], "layer");
                verify(!layer || !layer.enabled,
                       "no item may have layer.enabled (isOwn=" + cases[c][0] + ", showTail=" + cases[c][1] + ")");
                verify(readProp(all[i], "maskEnabled") === undefined,
                       "no MultiEffect may remain in the tree (isOwn=" + cases[c][0] + ", showTail=" + cases[c][1] + ")");
            }
            bg.destroy();
        }
    }

    // One CurveRenderer Shape in the tailSize strip on the sender side:
    // right for own bubbles, left otherwise, flush with the top, visible
    // iff showTail.
    function test_tail_shape_geometry() {
        const cases = [[true, true], [true, false], [false, true], [false, false]];
        for (let c = 0; c < cases.length; c++) {
            const isOwn = cases[c][0];
            const showTail = cases[c][1];
            const bg = makeBg(isOwn, showTail);
            const tail = findByObjectName(bg, "tailShape");
            verify(tail !== null, "tail Shape must exist (isOwn=" + isOwn + ", showTail=" + showTail + ")");
            compare(tail.visible, showTail);
            compare(tail.preferredRendererType, Shape.CurveRenderer);
            verify(near(tail.width, bg.tailSize), "tail width must be tailSize, got " + tail.width + " vs " + bg.tailSize);
            verify(near(tail.height, bg.tailSize * 2), "tail height must be 2*tailSize, got " + tail.height);
            const topLeft = tail.mapToItem(bg, 0, 0);
            verify(near(topLeft.y, 0), "tail must be flush with the top, y=" + topLeft.y);
            if (isOwn) {
                verify(near(topLeft.x + tail.width, bg.width),
                       "own tail must hug the right edge, right=" + (topLeft.x + tail.width) + " vs " + bg.width);
            } else {
                verify(near(topLeft.x, 0), "other tail must hug the left edge, x=" + topLeft.x);
            }
            bg.destroy();
        }
    }

    // mainBG geometry is unchanged by the tail rewrite: inset by tailSize
    // on the sender side only, full height otherwise.
    function test_mainbg_margins_unchanged() {
        const cases = [true, false];
        for (let c = 0; c < cases.length; c++) {
            const isOwn = cases[c];
            const bg = makeBg(isOwn, true);
            const main = findMainBG(bg);
            verify(main !== null, "mainBG must exist (isOwn=" + isOwn + ")");
            verify(near(main.y, 0) && near(main.height, bg.height), "mainBG must span the full height");
            verify(near(main.width, bg.width - bg.tailSize), "mainBG width must leave the tailSize strip");
            if (isOwn) {
                verify(near(main.x, 0), "own mainBG must start at the left edge, x=" + main.x);
            } else {
                verify(near(main.x, bg.tailSize), "other mainBG must be inset by tailSize, x=" + main.x);
            }
            bg.destroy();
        }
    }
}
