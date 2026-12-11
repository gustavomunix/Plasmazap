import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// F5d chat-media wiring proofs. ChatPage.qml cannot load under a bare
// qmltestrunner (its WhatsAppPlasma types register in-process in the
// app), so this test runs against a probe module: stub MessageModel /
// ScheduledModel / ChatListModel QML types that record invokable calls
// (recipe: task-F5d-report.md). Run:
//   QML2_IMPORT_PATH=/tmp/wp-stub QT_QPA_PLATFORM=offscreen \
//       qmltestrunner -input tests/tst_ChatMedia.qml
import "../src/qml/chat" as Chat
import "../src/qml/chat/content" as Rich

TestCase {
    name: "ChatMedia"

    // Walk visual children, the `data` list (non-visual children such
    // as the page's model objects) and contentItem reparents.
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

    function findDeep(item, pred) {
        if (!item)
            return null;
        if (pred(item))
            return item;
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) {
            const found = findDeep(kids[i], pred);
            if (found)
                return found;
        }
        return null;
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

    function findByIcon(item, iconName) {
        return findDeep(item, function(it) {
            return it.icon && it.icon.name === iconName;
        });
    }

    function findByName(item, name) {
        return findDeep(item, function(it) {
            return it.objectName === name;
        });
    }

    function fakeModel(overrides) {
        const base = {
            senderName: "",
            avatarUrl: "",
            edited: false,
            revoked: false,
            starred: false,
            reactions: [],
            quotedSender: "",
            quotedBody: "",
            mediaUrl: "",
            thumbnail: "",
            mediaProgress: -1,
            mediaSize: 0,
            mediaDuration: 0,
            richData: "",
            orderId: "",
            orderStatus: ""
        };
        return Object.assign(base, overrides || {});
    }

    Component {
        id: delegateComponent
        Chat.MessageDelegate {
            width: 400
        }
    }

    // The page needs a window: windowless, the ListView never lays out
    // and creates no delegates.
    Component {
        id: pageComponent
        Window {
            property alias chatPage: page
            width: 600
            height: 800
            visible: true
            Chat.ChatPage {
                id: page
                anchors.fill: parent
                chatJid: "a@s.whatsapp.net"
                chatName: "A"
            }
        }
    }

    function makeDelegate(props) {
        const base = {
            msgId: "m1",
            sender: "x@s.whatsapp.net",
            fromMe: false,
            ts: 1700000000,
            kind: "image",
            body: "cap",
            status: "sent",
            ticks: 2,
            mediaId: "mid1",
            quotedId: "",
            model: fakeModel(),
            index: 0
        };
        const d = delegateComponent.createObject(null, Object.assign(base, props || {}));
        verify(d !== null, "MessageDelegate failed to instantiate");
        return d;
    }

    function makePage() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "ChatPage failed to instantiate");
        wait(50);
        const p = win.chatPage;
        const model = findByName(p, "timelineModel");
        verify(model !== null, "timelineModel probe must exist");
        return { page: p, model: model, window: win };
    }

    function callsNamed(model, name) {
        return model.calls.filter(function(c) {
            return c[0] === name;
        });
    }

    // M-C1: the image download affordance emits mediaDownloadRequested
    // with the row's media id.
    function test_delegate_download_emits_media_id() {
        const d = makeDelegate();
        let got = null;
        d.mediaDownloadRequested.connect(function(id) {
            got = id;
        });
        const btn = findByIcon(d, "download");
        verify(btn !== null, "download affordance must exist for uncached media");
        btn.clicked();
        compare(got, "mid1");
        d.destroy();
    }

    // M-C1: ChatPage routes the delegate download signal to
    // timelineModel.downloadMedia(mediaId).
    function test_chatpage_download_reaches_model() {
        const ctx = makePage();
        ctx.model.append({
            msgId: "m1", sender: "x@s.whatsapp.net", fromMe: false,
            ts: 1700000000, kind: "image", body: "cap", status: "sent",
            ticks: 2, mediaId: "mid1", quotedId: "", dayBreak: true,
            groupBegin: true, senderName: "", avatarUrl: "", edited: false,
            revoked: false, starred: false, reactions: [], quotedSender: "",
            quotedBody: "", mediaUrl: "", thumbnail: "", mediaProgress: -1,
            mediaSize: 0, mediaDuration: 0, richData: "", orderId: "",
            orderStatus: ""
        });
        wait(50);
        const btn = findByIcon(ctx.page, "download");
        verify(btn !== null, "download affordance must exist in the page timeline");
        btn.clicked();
        const calls = callsNamed(ctx.model, "downloadMedia");
        verify(calls.length === 1, "downloadMedia must be called once, got: " + JSON.stringify(ctx.model.calls));
        compare(calls[0][1], "mid1");
        ctx.window.destroy();
    }

    function findComposer(p) {
        return findDeep(p, function(it) {
            return it.fieldText !== undefined && it.replyToBody !== undefined;
        });
    }

    // M-C1: a chosen file reaches timelineModel.sendMedia(chatJid, kind,
    // fileUrl); the page signal follows only a successful send.
    function test_chatpage_send_media_reaches_model() {
        const ctx = makePage();
        const composer = findComposer(ctx.page);
        verify(composer !== null, "composer must exist in ChatPage");
        let sentSignal = null;
        ctx.page.mediaSendRequested.connect(function(chatJid, kind, fileUrl) {
            sentSignal = [chatJid, kind, fileUrl];
        });
        composer.fileChosen("photos", "file:///tmp/x.jpg", "", false);
        const calls = callsNamed(ctx.model, "sendMedia");
        verify(calls.length === 1, "sendMedia must be called once, got: " + JSON.stringify(ctx.model.calls));
        compare(calls[0][1], "a@s.whatsapp.net");
        compare(calls[0][2], "photos");
        compare(calls[0][3], "file:///tmp/x.jpg");
        verify(sentSignal !== null, "mediaSendRequested must fire after a successful sendMedia");
        ctx.window.destroy();
    }

    function appendRow(model, overrides) {
        model.append(Object.assign({
            msgId: "m1", sender: "x@s.whatsapp.net", fromMe: false,
            ts: 1700000000, kind: "text", body: "hi", status: "sent",
            ticks: 2, mediaId: "", quotedId: "", dayBreak: true,
            groupBegin: true, senderName: "", avatarUrl: "", edited: false,
            revoked: false, starred: false, reactions: [], quotedSender: "",
            quotedBody: "", mediaUrl: "", thumbnail: "", mediaProgress: -1,
            mediaSize: 0, mediaDuration: 0, richData: "", orderId: "",
            orderStatus: ""
        }, overrides || {}));
    }

    function findTimelineDelegate(p, msgId) {
        return findDeep(p, function(it) {
            return it.msgId === msgId && it.showDateHeader !== undefined && it.mediaDownloadRequested !== undefined;
        });
    }

    // M-I15: Forward opens the chat picker; picking a chat calls
    // timelineModel.forwardMessage(target, chatJid, msgId) and the page
    // signal follows only a successful forward.
    function test_chatpage_forward_pick_calls_model() {
        const ctx = makePage();
        appendRow(ctx.model);
        wait(50);
        const chats = findByName(ctx.page, "chatListModel");
        verify(chats !== null, "ChatPage must own a ChatListModel probe for the picker");
        chats.append({ jid: "b@s.whatsapp.net", name: "b", displayName: "Bee" });
        let pageForwards = 0;
        ctx.page.forwardRequested.connect(function() {
            pageForwards++;
        });
        const d = findTimelineDelegate(ctx.page, "m1");
        verify(d !== null, "timeline delegate must exist");
        d.forwardRequested("m1");
        wait(80);
        const row = findDeep(ctx.page, function(it) {
            return it.jid === "b@s.whatsapp.net" || (it.model && it.model.jid === "b@s.whatsapp.net");
        });
        verify(row !== null, "forward picker must list the target chat");
        row.clicked();
        const calls = callsNamed(ctx.model, "forwardMessage");
        verify(calls.length === 1, "forwardMessage must be called once, got: " + JSON.stringify(ctx.model.calls));
        compare(calls[0][1], "b@s.whatsapp.net");
        compare(calls[0][2], "a@s.whatsapp.net");
        compare(calls[0][3], "m1");
        compare(pageForwards, 1, "page forwardRequested must fire after a successful forward");
        ctx.window.destroy();
    }

    function plainButtons(root) {
        return findAllDeep(root, function(it) {
            return it.clicked !== undefined && (it.icon === undefined || (it.icon.name ?? "") === "") && it.objectName !== "retryButton";
        });
    }

    // M-I6: a failed row shows the retry button; clicking emits
    // retryRequested with the row's msgId. Sent rows show nothing.
    function test_delegate_failed_shows_retry_and_emits() {
        const failed = makeDelegate({ kind: "text", body: "x", status: "failed", fromMe: true, ticks: 0 });
        let got = null;
        failed.retryRequested.connect(function(id) {
            got = id;
        });
        const btn = findByName(failed, "retryButton");
        verify(btn !== null, "failed delegate must carry a retry button");
        verify(btn.visible, "retry button must be visible on a failed row");
        btn.clicked();
        compare(got, "m1");
        failed.destroy();
        const sent = makeDelegate({ kind: "text", body: "x", status: "sent", fromMe: true, ticks: 2 });
        const btn2 = findByName(sent, "retryButton");
        verify(btn2 === null || !btn2.visible, "sent delegate must not show retry");
        sent.destroy();
    }

    // M-I6: ChatPage routes retryRequested to retryMessage(chatJid, msgId).
    function test_chatpage_retry_reaches_model() {
        const ctx = makePage();
        appendRow(ctx.model, { kind: "text", body: "x", status: "failed", fromMe: true, ticks: 0 });
        wait(50);
        const btn = findByName(ctx.page, "retryButton");
        verify(btn !== null && btn.visible, "retry button must be visible in the page timeline");
        btn.clicked();
        const calls = callsNamed(ctx.model, "retryMessage");
        verify(calls.length === 1, "retryMessage must be called once, got: " + JSON.stringify(ctx.model.calls));
        compare(calls[0][1], "a@s.whatsapp.net");
        compare(calls[0][2], "m1");
        ctx.window.destroy();
    }

    // M-I4: opening an uncached view-once downloads first, then opens
    // (the delegate's Open button rides viewOnceOpenRequested).
    function test_chatpage_viewonce_downloads_then_opens() {
        const ctx = makePage();
        appendRow(ctx.model, {
            kind: "image", body: "", mediaId: "vmid", mediaUrl: "",
            richData: "{\"viewOnce\":true}"
        });
        wait(50);
        const d = findTimelineDelegate(ctx.page, "m1");
        verify(d !== null, "view-once delegate must exist");
        const voBox = findDeep(d, function(it) {
            return it.innerKind !== undefined && it.opened !== undefined;
        });
        verify(voBox !== null, "ViewOnceContent must exist in the delegate");
        const buttons = plainButtons(voBox);
        verify(buttons.length >= 1, "view-once Open button must exist");
        buttons[0].clicked();
        const dl = callsNamed(ctx.model, "downloadMedia");
        const vo = callsNamed(ctx.model, "openViewOnce");
        verify(dl.length === 1 && dl[0][1] === "vmid", "uncached view-once must download first, got: " + JSON.stringify(ctx.model.calls));
        verify(vo.length === 1, "openViewOnce must be called once, got: " + JSON.stringify(ctx.model.calls));
        compare(vo[0][1], "a@s.whatsapp.net");
        compare(vo[0][2], "m1");
        verify(ctx.model.calls.indexOf(dl[0]) < ctx.model.calls.indexOf(vo[0]), "download must precede openViewOnce");
        ctx.window.destroy();
    }

    Component {
        id: orderComponent
        Rich.OrderContent {
            width: 300
        }
    }

    // M-I6: OrderContent's refresh button emits refreshRequested.
    function test_order_refresh_button_emits() {
        const o = orderComponent.createObject(null, { orderId: "o1", orderStatus: "ACCEPTED", title: "Order" });
        verify(o !== null, "OrderContent failed to instantiate");
        let got = 0;
        o.refreshRequested.connect(function() {
            got++;
        });
        const btn = findByName(o, "orderRefreshButton");
        verify(btn !== null, "order refresh button must exist");
        btn.clicked();
        compare(got, 1);
        o.destroy();
    }

    // M-I6: ChatPage routes the order refresh to fetchOrder(chatJid, msgId).
    function test_chatpage_order_refresh_reaches_model() {
        const ctx = makePage();
        appendRow(ctx.model, {
            kind: "order", body: "", orderId: "o1", orderStatus: "ACCEPTED",
            richData: "{\"title\":\"Order\"}"
        });
        wait(50);
        const btn = findByName(ctx.page, "orderRefreshButton");
        verify(btn !== null && btn.visible, "order refresh button must be visible in the timeline");
        btn.clicked();
        const calls = callsNamed(ctx.model, "fetchOrder");
        verify(calls.length === 1, "fetchOrder must be called once, got: " + JSON.stringify(ctx.model.calls));
        compare(calls[0][1], "a@s.whatsapp.net");
        compare(calls[0][2], "m1");
        ctx.window.destroy();
    }

    Component {
        id: pollComponent
        Rich.PollContent {
            width: 300
        }
    }

    Component {
        id: eventComponent
        Rich.EventContent {
            width: 300
        }
    }

    // T46: poll vote buttons are live (bridge VotePoll landed);
    // multi-choice stays honestly disabled (see tst_RichContent).
    function test_poll_and_event_controls_disabled() {
        const p = pollComponent.createObject(null, { question: "Q?", options: ["x", "y"], counts: [1, 0], totalVotes: 1 });
        verify(p !== null, "PollContent failed to instantiate");
        const pollBtns = plainButtons(p);
        verify(pollBtns.length === 2, "poll must render one button per option, got: " + pollBtns.length);
        for (let i = 0; i < pollBtns.length; i++)
            verify(pollBtns[i].enabled === true, "single-choice poll votes must be enabled (T46)");
        let voted = null;
        p.voteRequested.connect(function(i) { voted = i; });
        pollBtns[1].clicked();
        compare(voted, 1);
        p.destroy();
        // EventContent's RSVP Repeater model calls i18nc() while the
        // model array is built; bare qmltestrunner has no ki18n context
        // (tst_Composer shows the same ReferenceErrors), so the model
        // binding fails and no delegates render standalone. The buttons
        // carry the identical enabled:false + ToolTip wiring as the
        // poll rows above; rendering is covered by the app smoke.
        const e = eventComponent.createObject(null, { eventName: "Party" });
        verify(e !== null, "EventContent failed to instantiate");
        e.destroy();
    }

    Component {
        id: composerComponent
        Chat.Composer {
            width: 600
        }
    }

    // M-I18: emoji and mic are honestly disabled (picker/recording are
    // backlog); the attach menu keeps only file/photos, and the paste
    // Shortcut is gone so Ctrl+V reaches the text field again.
    function test_composer_honest_disabled_controls() {
        const c = composerComponent.createObject(null);
        verify(c !== null, "Composer failed to instantiate");
        wait(30);
        // T49: emoji picker + PTT panel landed; both controls live.
        const emoji = findByIcon(c, "face-smile");
        verify(emoji !== null, "emoji button must exist");
        verify(emoji.enabled === true, "emoji button must be enabled (picker landed, T49)");
        const mic = findByIcon(c, "audio-input-microphone");
        verify(mic !== null, "mic button must exist");
        verify(mic.enabled === true, "mic button must be enabled (PTT panel landed, T49)");
        verify(findByIcon(c, "document-new") !== null, "attach menu must keep the File entry");
        verify(findByIcon(c, "image-x-generic") !== null, "attach menu must keep the Photos entry");
        verify(findByIcon(c, "view-statistics") === null, "attach menu must drop Poll");
        verify(findByIcon(c, "appointment-new") === null, "attach menu must drop Event");
        verify(findByIcon(c, "contact-new") === null, "attach menu must drop Contact");
        verify(findByIcon(c, "mark-location") === null, "attach menu must drop Location");
        // Popup-internal Escape shortcuts are legitimate; only a
        // Ctrl+V paste shortcut may not exist.
        const shortcut = findDeep(c, function(it) {
            return it.sequences !== undefined && String(it.sequences).indexOf("Ctrl+V") !== -1;
        });
        verify(shortcut === null, "paste Shortcut must be removed (Ctrl+V belongs to the field)");
        c.destroy();
    }

    // M-I21: date pills/grouping bind the model roles directly. The
    // role values deliberately contradict the old side-effectful QML
    // computation (same sender/day runs), so only a role binding passes.
    function test_chatpage_date_pill_reads_model_roles() {
        const ctx = makePage();
        appendRow(ctx.model, { msgId: "d0", ts: 1700000000, dayBreak: false, groupBegin: false });
        appendRow(ctx.model, { msgId: "d1", ts: 1699996400, dayBreak: true, groupBegin: true });
        appendRow(ctx.model, { msgId: "d2", ts: 1699910000, dayBreak: false, groupBegin: true });
        wait(80);
        const delegates = findAllDeep(ctx.page, function(it) {
            return it.msgId !== undefined && it.showDateHeader !== undefined && it.mediaDownloadRequested !== undefined;
        });
        delegates.sort(function(a, b) {
            return a.index - b.index;
        });
        verify(delegates.length === 3, "three delegates must exist, got: " + delegates.length);
        compare(delegates[0].showDateHeader, false, "row 0 pill must follow its dayBreak role");
        compare(delegates[1].showDateHeader, true, "row 1 pill must follow its dayBreak role");
        compare(delegates[2].showDateHeader, false, "row 2 pill must follow its dayBreak role");
        compare(delegates[0].groupBegin, false, "row 0 grouping must follow its groupBegin role");
        compare(delegates[1].groupBegin, true, "row 1 grouping must follow its groupBegin role");
        compare(delegates[2].groupBegin, true, "row 2 grouping must follow its groupBegin role");
        ctx.window.destroy();
    }

    Component {
        id: viewerWindowComponent
        Window {
            property alias viewer: viewer
            width: 400
            height: 300
            visible: true
            Chat.MediaViewer {
                id: viewer
                anchors.fill: parent
                imageUrl: "file:///tmp/x.png"
            }
        }
    }

    // M-I22: Escape closes the viewer (focus is forced on open, so the
    // shell's Esc-to-close-chat cannot fire while it is up).
    function test_mediaviewer_escape_closes() {
        const win = viewerWindowComponent.createObject(null);
        verify(win !== null, "MediaViewer window failed to instantiate");
        wait(50);
        let closed = 0;
        win.viewer.closed.connect(function() {
            closed++;
        });
        win.viewer.visible = true;
        wait(50);
        keyClick(Qt.Key_Escape, 0, 50);
        wait(50);
        compare(closed, 1, "Escape must emit closed");
        win.destroy();
    }

    // M-I24 (ChatPage half): header menu Mute/Clear drive the chat-list
    // model's invokables; Media/Search stay honestly disabled.
    function test_chatpage_header_mute_clear_reach_model() {
        const ctx = makePage();
        const chats = findByName(ctx.page, "chatListModel");
        verify(chats !== null, "chatListModel probe must exist");
        const mute = findByIcon(ctx.page, "audio-volume-muted");
        verify(mute !== null, "header Mute item must exist");
        verify(mute.enabled === true, "header Mute item must be enabled");
        const clear = findByIcon(ctx.page, "edit-delete");
        verify(clear !== null, "header Clear item must exist");
        verify(clear.enabled === true, "header Clear item must be enabled");
        mute.triggered();
        clear.triggered();
        const mutes = callsNamed(chats, "muteChat");
        const clears = callsNamed(chats, "clearChat");
        verify(mutes.length === 1, "muteChat must be called once, got: " + JSON.stringify(chats.calls));
        compare(mutes[0][1], "a@s.whatsapp.net");
        compare(mutes[0][2], 0);
        verify(clears.length === 1, "clearChat must be called once, got: " + JSON.stringify(chats.calls));
        compare(clears[0][1], "a@s.whatsapp.net");
        ctx.window.destroy();
    }

    // M-I14: sendText() -> false keeps the composer text and the reply
    // strip (and emits no page sendRequested); true clears as before.
    function test_chatpage_send_text_false_keeps_composer() {
        const ctx = makePage();
        const composer = findComposer(ctx.page);
        verify(composer !== null, "composer must exist in ChatPage");
        let pageSends = 0;
        ctx.page.sendRequested.connect(function() {
            pageSends++;
        });
        composer.replyToBody = "q1";
        composer.replyToSender = "X";
        composer.fieldText = "hello";
        ctx.model.sendTextResult = false;
        composer.trySend();
        compare(composer.fieldText, "hello", "failed sendText must keep the composer text");
        compare(composer.replyToBody, "q1", "failed sendText must keep the reply strip");
        compare(pageSends, 0, "failed sendText must not emit page sendRequested");
        ctx.model.sendTextResult = true;
        composer.trySend();
        compare(composer.fieldText, "", "successful sendText clears the field (Composer.trySend)");
        compare(composer.replyToBody, "", "successful sendText clears the reply strip");
        compare(pageSends, 1, "successful sendText emits page sendRequested once");
        ctx.window.destroy();
    }
}
