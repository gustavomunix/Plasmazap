import QtTest
import QtQuick

// T57: CallCard drag/clamp + mute/end emit once; CallsPage All/Missed
// filtering; invalid call link never joins (stub records refusal).
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_Calls.qml
import "../src/qml/calls" as Calls
import io.github.whatsapp_plasma.WhatsAppPlasma

TestCase {
    name: "Calls"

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

    Component {
        id: cardComponent
        Window {
            property alias card: cc
            width: 800
            height: 600
            visible: true
            Calls.CallCard { id: cc; x: 700; y: 500; callId: "c1"; peerName: "Ana"; phase: "active" }
        }
    }

    Component {
        id: pageComponent
        Window {
            property alias page: cp
            width: 800
            height: 600
            visible: true
            Calls.CallsPage { id: cp; anchors.fill: parent }
        }
    }

    function test_card_clamp_and_controls_once() {
        const win = cardComponent.createObject(null);
        verify(win !== null, "CallCard window failed");
        wait(80);
        win.card.x = -50;
        win.card.y = 9999;
        win.card.clampToParent();
        verify(win.card.x >= 0 && win.card.y <= win.height - win.card.height,
               "clamp must keep card inside parent, got " + win.card.x + "," + win.card.y);
        const events = [];
        win.card.muteToggled.connect(function(m) { events.push(["mute", m]); });
        win.card.endRequested.connect(function() { events.push(["end"]); });
        const mute = findDeep(win.card, function(it) { return it.objectName === "callMuteButton"; });
        verify(mute !== null && mute.enabled, "mute button must exist/enabled");
        mute.clicked();
        const end = findDeep(win.card, function(it) { return it.objectName === "callEndButton"; });
        end.clicked();
        verify(events.length === 2 && events[0][0] === "mute" && events[0][1] === true && events[1][0] === "end",
               "mute/end must emit once each, got: " + JSON.stringify(events));
        win.destroy();
    }

    // T57 correction: waiting strip emits accept/decline with the
    // waiting id; group roster renders a grid from roster_json;
    // screen-share/add-participant stay disabled.
    function test_waiting_strip_roster_and_disabled_actions() {
        const win = cardComponent.createObject(null);
        verify(win !== null, "CallCard window failed");
        wait(80);
        const events = [];
        win.card.waitingAcceptRequested.connect(function(id) { events.push(["waccept", id]); });
        win.card.waitingDeclineRequested.connect(function(id) { events.push(["wdecline", id]); });
        win.card.rosterJson = JSON.stringify(["a@s.whatsapp.net", "b@s.whatsapp.net", "c@s.whatsapp.net"]);
        wait(50);
        verify(win.card.isGroup === true, "3-seat roster must be a group");
        verify(win.card.roster.length === 3, "roster parsed from roster_json, got: " + win.card.roster.length);
        const grid = findDeep(win.card, function(it) { return it.objectName === "callRosterGrid"; });
        verify(grid !== null && grid.visible === true, "roster grid must be visible for groups");
        verify(grid.count === 3, "roster grid must have 3 cells, got: " + (grid ? grid.count : -1));
        win.card.waitingCallId = "c2";
        win.card.waitingPeer = "bob@s.whatsapp.net";
        wait(50);
        const strip = findDeep(win.card, function(it) { return it.objectName === "callWaitingStrip"; });
        verify(strip !== null && strip.visible === true, "waiting strip must show while parked");
        const waccept = findDeep(win.card, function(it) { return it.objectName === "callWaitingAcceptButton"; });
        const wdecline = findDeep(win.card, function(it) { return it.objectName === "callWaitingDeclineButton"; });
        verify(waccept !== null && wdecline !== null, "waiting accept/decline buttons must exist");
        waccept.clicked();
        wdecline.clicked();
        verify(events.length === 2 && events[0][0] === "waccept" && events[0][1] === "c2" && events[1][0] === "wdecline" && events[1][1] === "c2",
               "waiting buttons must emit once each with waiting id, got: " + JSON.stringify(events));
        const share = findDeep(win.card, function(it) { return it.objectName === "callScreenShareButton"; });
        const add = findDeep(win.card, function(it) { return it.objectName === "callAddParticipantButton"; });
        verify(share !== null && share.enabled === false, "screen-share must be disabled");
        verify(add !== null && add.enabled === false, "add-participant must be disabled");
        win.destroy();
    }

    Component {
        id: ringtoneComponent
        Window {
            property alias ring: rp
            width: 400
            height: 300
            visible: true
            Calls.RingtonePlayer { id: rp; callId: "c1"; phase: "incoming" }
        }
    }

    // T57 correction: ringtone rings only while ringing (incoming/
    // outgoing), stops on active/end; idle never rings.
    function test_ringtone_rings_only_while_ringing() {
        const win = ringtoneComponent.createObject(null);
        verify(win !== null, "RingtonePlayer window failed");
        wait(80);
        verify(win.ring.shouldRing === true, "incoming live call must ring");
        win.ring.phase = "outgoing";
        verify(win.ring.shouldRing === true, "outgoing live call must ring");
        win.ring.phase = "active";
        verify(win.ring.shouldRing === false, "accepted call must stop ringing");
        win.ring.phase = "incoming";
        win.ring.callId = "";
        verify(win.ring.shouldRing === false, "no live call must not ring");
        win.destroy();
    }

    function test_history_missed_filter_and_bad_link() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "CallsPage window failed");
        wait(80);
        verify(win.page.callItems.length === 2, "All shows 2 calls, got: " + win.page.callItems.length);
        win.page.setMissedOnly(true);
        verify(win.page.callItems.length === 1 && win.page.callItems[0].outcome === "missed",
               "Missed filter must keep only missed, got: " + JSON.stringify(win.page.callItems));
        const before = CallsModel.calls.length;
        const ok = CallsModel.joinCallLink("https://example.com/not-a-call");
        verify(ok === false, "invalid link must not join");
        verify(CallsModel.error_text.indexOf("not a valid call link") !== -1,
               "invalid link must explain refusal, got: " + CallsModel.error_text);
        verify(CallsModel.calls.length === before + 1, "join attempt recorded once");
        win.destroy();
    }
}
