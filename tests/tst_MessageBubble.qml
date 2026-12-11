import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// W13/T45: sender-name only at group run start, meta/ticks per
// status role, view-once/listened seals, centered system rows.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_MessageBubble.qml
import "../src/qml/chat" as Chat
import "../src/qml/elements" as Elements

TestCase {
    name: "MessageBubble"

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

    function fakeModel(overrides) {
        return Object.assign({
            senderName: "Ana", avatarUrl: "", edited: false, revoked: false,
            starred: false, reactions: [], quotedSender: "", quotedBody: "",
            mediaUrl: "", thumbnail: "", mediaProgress: -1, mediaSize: 0,
            mediaDuration: 14, richData: "", orderId: "", orderStatus: "",
            serverAck: false, played: false, tickIcon: "", tickLabel: "",
            mediaState: "", pinned: false
        }, overrides || {});
    }

    Component {
        id: delegateComponent
        Chat.MessageDelegate { width: 400 }
    }

    function makeDelegate(props) {
        const base = {
            msgId: "m1", sender: "ana@s.whatsapp.net", fromMe: false,
            ts: 1700000000, kind: "text", body: "oi", status: "sent",
            ticks: 2, mediaId: "", quotedId: "", model: fakeModel(),
            index: 0
        };
        const d = delegateComponent.createObject(null, Object.assign(base, props || {}));
        verify(d !== null, "MessageDelegate failed to instantiate");
        wait(30);
        return d;
    }

    function nameLabelVisible(d) {
        const lbl = findDeep(d, function(it) {
            return it.text !== undefined && String(it.text) === "Ana" && it.font !== undefined;
        });
        return lbl !== null && lbl.visible === true;
    }

    // 1:1 never shows the sender name; group shows it only at run start.
    function test_sender_name_group_run_start_only() {
        let one = makeDelegate({ isGroupChat: false, groupBegin: true, model: fakeModel() });
        verify(!nameLabelVisible(one), "1:1 incoming bubble must not show sender name");
        one.destroy();
        let first = makeDelegate({ isGroupChat: true, groupBegin: true, model: fakeModel() });
        verify(nameLabelVisible(first), "group run-start bubble must show sender name");
        first.destroy();
        let second = makeDelegate({ isGroupChat: true, groupBegin: false, model: fakeModel() });
        verify(!nameLabelVisible(second), "group second bubble must not repeat the name");
        second.destroy();
    }

    // Tick icon + accessible name per status role (Listened included).
    function test_tick_roles() {
        const played = makeDelegate({
            fromMe: true, status: "played", ticks: 4, kind: "audio",
            model: fakeModel({ played: true, tickIcon: "blue-double", tickLabel: "Listened" })
        });
        verify(typeof played.tickIconName === "function", "delegate must expose tickIconName(status) (T45)");
        const icon = findByName(played, "tickIcon");
        verify(icon !== null, "tick icon must exist for own messages");
        compare(icon.Accessible.name, "Listened");
        verify(played.tickIconName("played") !== played.tickIconName("sent"),
               "played and sent must use distinct tick icons");
        verify(played.tickIconName("server_ack") !== played.tickIconName("sent"),
               "server_ack must differ from sent");
        verify(played.tickIconName("failed") !== played.tickIconName("sent"),
               "failed must differ from sent");
        played.destroy();
        const sent = makeDelegate({
            fromMe: true, status: "server_ack", ticks: 2,
            model: fakeModel({ serverAck: true, tickIcon: "server", tickLabel: "Received by server" })
        });
        const icon2 = findByName(sent, "tickIcon");
        verify(icon2 !== null, "server_ack tick must exist");
        compare(icon2.Accessible.name, "Received by server");
        sent.destroy();
    }

    // View-once consumed seal + listened seal in the meta row.
    function test_meta_seals() {
        const vo = makeDelegate({
            kind: "image", body: "", mediaId: "vm1",
            model: fakeModel({ richData: "{\"viewOnce\":true,\"opened\":true}" })
        });
        const seal = findByName(vo, "viewOnceSeal");
        verify(seal !== null && seal.visible === true, "opened view-once must carry the consumed seal");
        vo.destroy();
        const audio = makeDelegate({
            kind: "audio", fromMe: true, status: "played", ticks: 4,
            model: fakeModel({ played: true, tickIcon: "blue-double", tickLabel: "Listened", mediaUrl: "file:///tmp/a.ogg" })
        });
        const heard = findByName(audio, "listenedSeal");
        verify(heard !== null && heard.visible === true, "played audio must carry the listened seal");
        audio.destroy();
    }

    // System rows render centered, not as bubbles.
    function test_system_row_centered() {
        const sys = makeDelegate({ kind: "system", body: "Messages are end-to-end encrypted", model: fakeModel() });
        const row = findByName(sys, "systemRow");
        verify(row !== null, "system row must exist (T45)");
        verify(row.visible === true, "system row must be visible");
        const bg = findDeep(sys, function(it) { return it.objectName === "mainBG"; });
        verify(bg !== null, "bubble background must exist but stay hidden for system rows");
        verify(bg.visible === false, "system rows must not render as bubbles");
        sys.destroy();
    }

    Component {
        id: windowedDelegateComponent
        Window {
            property alias delegate: delegateItem
            width: 400
            height: 300
            visible: true
            Chat.MessageDelegate {
                id: delegateItem
                width: 400
                msgId: "m1"
                sender: "ana@s.whatsapp.net"
                fromMe: false
                ts: 1700000000
                kind: "text"
                body: "oi"
                status: "sent"
                ticks: 2
                mediaId: ""
                quotedId: ""
                index: 0
                property var fakeModel: ({})
                model: fakeModel
            }
        }
    }

    function makeWindowed(bodyText) {
        const win = windowedDelegateComponent.createObject(null);
        verify(win !== null, "windowed delegate failed");
        win.delegate.model = fakeModel();
        win.delegate.body = bodyText;
        wait(150);
        return win;
    }

    // Short bubble: one text line + padding only.
    function test_short_bubble_one_line() {
        const w1 = makeWindowed("oi");
        const h1 = w1.delegate.height;
        w1.destroy();
        const w2 = makeWindowed("word ".repeat(30));
        const h2 = w2.delegate.height;
        w2.destroy();
        verify(h1 < Kirigami.Units.gridUnit * 5, "one-line bubble must stay compact, got " + h1);
        verify(h2 > h1, "wrapped bubble must grow beyond one line (" + h2 + " vs " + h1 + ")");
    }

    Component {
        id: bgComponent
        Elements.MessageBackground { width: 200; height: 60 }
    }

    // Bubble colour tokens are named Theme-derived properties.
    function test_bubble_background_tokens() {
        const bg = bgComponent.createObject(null);
        verify(bg !== null, "MessageBackground failed");
        verify(bg.ownBubbleColor !== undefined && bg.otherBubbleColor !== undefined,
               "MessageBackground must expose named bubble tokens (T45)");
        bg.ownBubbleColor = "#ff0000";
        bg.otherBubbleColor = "#00ff00";
        bg.isOwn = true;
        wait(20);
        compare(String(bg.color), "#ff0000");
        bg.isOwn = false;
        wait(20);
        compare(String(bg.color), "#00ff00");
        bg.destroy();
    }
}
