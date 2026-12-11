import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// W13/T46: poll vote + multi-choice honest disable, event RSVP +
// clickable coords, business display-only, animated sticker,
// multi-vCard, live-location label.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_RichContent.qml
import "../src/qml/chat" as Chat
import "../src/qml/chat/content" as Rich
import "../src/qml/chat/media" as Media

TestCase {
    name: "RichContent"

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
    function plainButtons(root) {
        return findAllDeep(root, function(it) {
            return it.clicked !== undefined && (it.icon === undefined || (it.icon.name ?? "") === "");
        });
    }

    Component {
        id: pollComponent
        Rich.PollContent { width: 300 }
    }

    // Single-choice vote emits and highlights; revote moves it.
    function test_poll_vote_emits_and_highlights() {
        const p = pollComponent.createObject(null, { question: "Q?", options: ["x", "y"], counts: [1, 0], totalVotes: 1, myVote: -1 });
        verify(p !== null, "PollContent failed");
        const btns = plainButtons(p);
        verify(btns.length === 2, "one button per option, got " + btns.length);
        verify(btns[0].enabled === true, "single-choice vote buttons must be enabled (T46)");
        let got = null;
        p.voteRequested.connect(function(i) { got = i; });
        btns[1].clicked();
        compare(got, 1);
        verify(p.highlightedVote === 1, "pending vote must highlight, got " + p.highlightedVote);
        p.myVote = 1;
        wait(30);
        compare(p.highlightedVote, 1);
        btns[0].clicked();
        compare(got, 0);
        verify(p.highlightedVote === 0, "revote must move the highlight");
        p.destroy();
    }

    // Multi-choice stays honestly disabled with a notice.
    function test_poll_multi_disabled_notice() {
        const p = pollComponent.createObject(null, { question: "Q?", options: ["x", "y"], counts: [0, 0], totalVotes: 0, multiChoice: true });
        verify(p !== null, "PollContent failed");
        const btns = plainButtons(p);
        verify(btns.length === 2 && btns[0].enabled === false, "multi-choice votes must be disabled");
        const notice = findByName(p, "pollMultiNotice");
        verify(notice !== null && notice.visible === true, "multi-choice notice must show");
        p.destroy();
    }

    Component {
        id: eventComponent
        Rich.EventContent { width: 300 }
    }

    // Event coords are clickable into maps when lat/lng known.
    function test_event_coords_clickable() {
        const e = eventComponent.createObject(null, {
            eventName: "Party", latitude: -23.55, longitude: -46.63,
            mapsUrl: "https://www.openstreetmap.org/?mlat=-23.55&mlon=-46.63"
        });
        verify(e !== null, "EventContent failed");
        wait(30);
        const coords = findByName(e, "eventCoords");
        verify(coords !== null, "coords item must exist when lat/lng set (T46)");
        verify(coords.visible === true, "coords must show");
        e.destroy();
    }

    Component {
        id: businessComponent
        Rich.BusinessContent { width: 300 }
    }

    // Business buttons are disabled with a notice; product card shows.
    function test_business_display_only() {
        const b = businessComponent.createObject(null, {
            header: "Sale", body: "50% off this week", footer: "Shop",
            buttons: ["Buy now", "Track order"],
            productName: "Shoes", productPrice: "$42"
        });
        verify(b !== null, "BusinessContent failed to instantiate");
        wait(30);
        const btns = plainButtons(b);
        verify(btns.length === 2, "one button per business label, got " + btns.length);
        verify(btns[0].enabled === false, "business buttons must stay disabled (display-only)");
        const notice = findByName(b, "businessNotice");
        verify(notice !== null && notice.visible === true, "business notice must show");
        const product = findByName(b, "businessProduct");
        verify(product !== null && product.visible === true, "product card must show");
        b.destroy();
    }

    Component {
        id: stickerComponent
        Media.StickerContent { width: 90; height: 90 }
    }

    // Animated sticker plays; reduce-motion pauses it.
    function test_sticker_animation_reduce_motion() {
        const s = stickerComponent.createObject(null, { mediaUrl: "file:///tmp/sticker.webp", thumbnail: "" });
        verify(s !== null, "StickerContent failed");
        wait(30);
        const anim = findDeep(s, function(it) { return it.playing !== undefined && it.frameCount !== undefined; });
        verify(anim !== null, "AnimatedImage must back the sticker (T46)");
        s.reduceMotion = true;
        wait(30);
        verify(anim.playing === false, "reduce-motion must pause sticker animation");
        s.packName = "Animals";
        wait(30);
        const pack = findByName(s, "stickerPack");
        verify(pack !== null && pack.visible === true, "pack label must show when packName set");
        s.destroy();
    }

    Component {
        id: contactComponent
        Rich.ContactCardContent { width: 300 }
    }

    // Multi-vCard renders every bundled card.
    function test_contact_multicard_vcards() {
        const c = contactComponent.createObject(null, {
            displayName: "Ana",
            phones: ["111"],
            vcards: [{ "name": "Ana", "phones": ["111"] }, { "name": "Bruno", "phones": ["222"] }]
        });
        verify(c !== null, "ContactCardContent failed");
        wait(30);
        const bruno = findDeep(c, function(it) { return it.text !== undefined && String(it.text).indexOf("Bruno") !== -1; });
        verify(bruno !== null, "second vCard name must render");
        c.destroy();
    }

    Component {
        id: locationComponent
        Rich.LocationContent { width: 300 }
    }

    function test_location_live_label() {
        const l = locationComponent.createObject(null, { placeName: "Here", latitude: 1, longitude: 2, liveLocation: true });
        verify(l !== null, "LocationContent failed");
        const live = findByName(l, "liveLocationLabel");
        verify(live !== null && live.visible === true, "live location label must show when liveLocation set");
        l.destroy();
    }

    // Delegate converts the bridge myVote array into the poll highlight.
    function test_delegate_poll_myvote_array() {
        const comp = Qt.createComponent(Qt.resolvedUrl("../src/qml/chat/MessageDelegate.qml"));
        verify(comp.status === Component.Ready, "MessageDelegate must load: " + comp.errorString());
        const d = comp.createObject(null, {
            width: 400, msgId: "p1", sender: "a@s.whatsapp.net", fromMe: false,
            ts: 1700000000, kind: "poll", body: "Q?", status: "sent", ticks: 2,
            mediaId: "", quotedId: "", index: 0,
            model: {
                senderName: "", avatarUrl: "", edited: false, revoked: false,
                starred: false, reactions: [], quotedSender: "", quotedBody: "",
                mediaUrl: "", thumbnail: "", mediaProgress: -1, mediaSize: 0,
                mediaDuration: 0, orderId: "", orderStatus: "",
                richData: "{\"options\":[\"a\",\"b\"],\"counts\":[1,0],\"total\":1,\"myVote\":[1]}"
            }
        });
        verify(d !== null, "delegate failed");
        wait(50);
        const poll = findDeep(d, function(it) { return it.highlightedVote !== undefined; });
        verify(poll !== null, "PollContent must exist in the delegate");
        compare(poll.highlightedVote, 1);
        d.destroy();
    }
}
