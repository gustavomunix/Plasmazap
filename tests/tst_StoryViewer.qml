import QtTest
import QtQuick
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma as WA

// W16/T53: StoryViewer complete — real video duration (no 5s cut),
// per-segment seen, private quoted reply for others' segments,
// own-segment revoke, text-status styling; composer audience
// picker over the persisted server audience (D5).
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_StoryViewer.qml
import "../src/qml/updates" as Updates

TestCase {
    name: "StoryViewerTest"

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

    property var _retain: []

    Component {
        id: statusModelComp
        WA.StatusModel {
        }
    }

    function makeModel() {
        const m = statusModelComp.createObject(null);
        verify(m !== null, "stub StatusModel failed");
        _retain.push(m);
        return m;
    }

    Component {
        id: viewerComponent
        Window {
            property alias viewer: inner
            width: 600
            height: 800
            visible: true
            Updates.StoryViewer {
                id: inner
                anchors.fill: parent
                property int finishedCount: 0
                onFinished: finishedCount++
            }
        }
    }

    function makeViewer(items, model) {
        const win = viewerComponent.createObject(null);
        verify(win !== null, "StoryViewer window failed");
        _retain.push(win);
        wait(60);
        const v = win.viewer;
        v.items = items;
        v.statusModel = model;
        v.startAtUnseen();
        wait(30);
        return v;
    }

    function seg(id, extra) {
        return Object.assign({
            statusId: id, kind: "image", body: "", mediaUrl: "file:///tmp/x.jpg",
            tsMs: 1700000000000, seen: false, senderJid: "111@s.whatsapp.net",
            senderName: "Ana", avatarUrl: "", isOwn: false
        }, extra || {});
    }

    // A 12s video segment must not advance at the old fixed 5s.
    function test_video_duration_not_advanced_at_5s() {
        const model = makeModel();
        const v = makeViewer([seg("v1", { kind: "video", mediaUrl: "file:///tmp/v.mp4", durationMs: 12000 })], model);
        verify(typeof v.advanceIfElapsed === "function", "viewer must expose advanceIfElapsed (T53)");
        verify(v.effectiveDurationMs === 12000,
               "effective duration must follow the video, got: " + v.effectiveDurationMs);
        v.elapsedMs = 5000;
        v.advanceIfElapsed();
        verify(v.currentIndex === 0 && v.finishedCount === 0,
               "12s video must not advance at 5s");
        v.elapsedMs = 12000;
        v.advanceIfElapsed();
        verify(v.finishedCount === 1, "video must end at its real duration");
    }

    // Segment entry marks that segment seen; reply posts a quoted DM.
    function test_segment_seen_and_private_reply() {
        const model = makeModel();
        const v = makeViewer([seg("s1"), seg("s2")], model);
        wait(30);
        const seen = callsNamed(model, "markSeenSegment");
        verify(seen.length >= 1 && seen[0][1] === "s1",
               "first segment must mark itself seen, got: " + JSON.stringify(seen));
        const field = findByName(v, "statusReplyField");
        verify(field !== null && field.visible === true, "reply field must show for others' status");
        field.text = "nice shot";
        findByName(v, "statusReplyButton").clicked(null);
        wait(30);
        const replies = callsNamed(model, "sendStatusReply");
        verify(replies.length === 1 && replies[0][1] === "111@s.whatsapp.net"
               && replies[0][2] === "s1" && replies[0][3] === "nice shot",
               "reply must DM the sender quoted, got: " + JSON.stringify(replies));
        verify(field.text === "", "reply field must clear after send");
        v.nextSegment();
        wait(30);
        const seen2 = callsNamed(model, "markSeenSegment");
        verify(seen2.length >= 2 && seen2[seen2.length - 1][1] === "s2",
               "second segment must mark itself seen");
    }

    // Revoking the middle own segment calls revoke once and finishes.
    function test_revoke_own_middle_segment() {
        const model = makeModel();
        const v = makeViewer([seg("s1", { isOwn: true }), seg("s2", { isOwn: true }), seg("s3", { isOwn: true })], model);
        v.nextSegment();
        const btn = findByName(v, "revokeSegmentButton");
        verify(btn !== null && btn.visible === true, "revoke must show on own segment");
        verify(findByName(v, "statusReplyField").visible === false,
               "reply must never show on own status");
        btn.clicked(null);
        wait(30);
        const revokes = callsNamed(model, "revoke");
        verify(revokes.length === 1 && revokes[0][1] === "s2",
               "revoke must target the current segment, got: " + JSON.stringify(revokes));
        verify(v.finishedCount === 1, "revoke must close the viewer");
    }

    // Text status renders on its protocol background colour.
    function test_text_status_background() {
        const model = makeModel();
        const v = makeViewer([seg("t1", { kind: "text", body: "hello status", mediaUrl: "", backgroundArgb: 0xFF1E6E4F, font: 3 })], model);
        const bg = findByName(v, "textStatusBackground");
        verify(bg !== null && bg.visible === true, "text background must show");
        // 0x1E6E4F: green channel (0x6E) dominates red (0x1E).
        verify(bg.color.g > bg.color.r,
               "background must carry the protocol colour, got: " + bg.color);
    }

    Component {
        id: composerComponent
        Window {
            property alias composer: inner
            width: 700
            height: 700
            visible: true
            Updates.StatusComposer {
                id: inner
                x: 10
                y: 10
            }
        }
    }

    // Audience picker offers the persisted denylist (except) mode
    // and blocks nothing valid; contacts stays the default.
    function test_audience_picker_persisted_denylist() {
        const model = makeModel();
        model.audienceJson = JSON.stringify({ mode: "denylist", count: 2 });
        const win = composerComponent.createObject(null);
        verify(win !== null, "StatusComposer window failed");
        _retain.push(win);
        wait(60);
        const c = win.composer;
        c.statusModel = model;
        verify(typeof c.refreshAudience === "function", "composer must expose refreshAudience (T53)");
        c.refreshAudience();
        wait(30);
        const values = c.privacyOptionValues();
        verify(values.indexOf("contacts") !== -1, "contacts must stay available");
        verify(values.indexOf("denylist") !== -1,
               "persisted denylist must be selectable, got: " + JSON.stringify(values));
        verify(values.indexOf("allowlist") === -1,
               "allowlist must stay unselectable without a persisted list");
        const at = values.indexOf("denylist");
        const combo = findByName(c, "privacyCombo");
        verify(combo !== null, "privacy combo must exist");
        combo.currentIndex = at;
        verify(c.privacyValue() === "denylist",
               "picking except-mode must post as denylist, got: " + c.privacyValue());
        verify(c.audienceNoticeText().indexOf("except") !== -1,
               "notice must name the except audience, got: " + c.audienceNoticeText());
        win.destroy();
    }
}
