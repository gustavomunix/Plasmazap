import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// W14/T49: composer @mentions (popup + JIDs), emoji picker at the
// cursor, PTT panel guards (<1s refused, preview before send),
// message menu Pin/OpenLink, complete reply quote, edit draft swap,
// delete confirmations.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ComposerRich.qml
import "../src/qml/chat" as Chat

TestCase {
    name: "ComposerRich"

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

    Component {
        id: composerComponent
        Window {
            property alias composer: inner
            width: 700
            height: 400
            visible: true
            Chat.Composer {
                id: inner
                anchors.fill: parent
                property int voiceCount: 0
                property string voiceUrl: ""
                onVoiceNoteRequested: (fileUrl) => {
                    voiceCount++;
                    voiceUrl = fileUrl;
                }
            }
        }
    }

    // Retain every window on the TestCase: an unreferenced Window is
    // GC'd mid-test (destroying the composer under a wait()).
    property var _retainedWindows: []
    function makeComposer() {
        const win = composerComponent.createObject(null);
        verify(win !== null, "Composer window failed");
        _retainedWindows.push(win);
        wait(50);
        return win.composer;
    }

    // @mention popup filters candidates; picking inserts @Name and
    // records the JID for the wire mentionedJid list.
    function test_mention_popup_inserts_and_records_jid() {
        const c = makeComposer();
        c.mentionCandidates = [
            { jid: "111@s.whatsapp.net", name: "Ana" },
            { jid: "222@s.whatsapp.net", name: "Andre" },
            { jid: "333@s.whatsapp.net", name: "Bob" }
        ];
        const field = findByName(c, "composerField");
        field.text = "hi @an";
        field.cursorPosition = field.text.length;
        wait(50);
        verify(c.mentionAvailable === true, "mention popup must be available for @an");
        verify(c.mentionMatchCount === 2, "expected 2 matches (Ana/Andre), got: " + c.mentionMatchCount);
        c.handleReturn({ modifiers: 0, accepted: false });
        wait(30);
        verify(field.text.indexOf("@Ana") !== -1, "pick must insert @Ana, got: " + field.text);
        verify(c.pendingMentionJids.indexOf("111@s.whatsapp.net") !== -1,
               "picked JID must be recorded, got: " + JSON.stringify(c.pendingMentionJids));
        c.destroy();
    }

    // Emoji inserts at the cursor replacing the current selection.
    function test_emoji_inserts_at_cursor_replacing_selection() {
        const c = makeComposer();
        const field = findByName(c, "composerField");
        field.text = "abc";
        field.select(0, 2);
        wait(30);
        c.insertEmoji("😀");
        wait(30);
        verify(field.text === "😀c", "emoji must replace selection, got: " + field.text);
        c.destroy();
    }

    // PTT: <1s refused with warning; >=1s previews, then sends once.
    function test_ptt_short_refused_and_preview_send() {
        const c = makeComposer();
        verify(typeof c.startPtt === "function", "Composer must expose the PTT panel (T49)");
        c.startPtt();
        verify(c._pttState === "recording", "startPtt must enter recording");
        c._pttElapsedMs = 400;
        c.releasePtt();
        wait(30);
        verify(c._pttState === "idle", "short release must discard back to idle");
        const warn = findByName(c, "pttTooShortLabel");
        verify(warn !== null && warn.visible === true, "too-short warning must show");
        verify(c.voiceCount === 0, "short PTT must not send");
        c.startPtt();
        c._pttElapsedMs = 2500;
        c.releasePtt();
        verify(c._pttState === "preview", "long release must land in preview, got: " + c._pttState);
        verify(c.voiceCount === 0, "preview must not send before confirm");
        c.confirmPttSend();
        wait(30);
        verify(c.voiceCount === 1, "confirmed PTT must emit voiceNoteRequested once");
        verify(c.voiceUrl.indexOf(".wav") !== -1, "PTT file must be a WAV capture, got: " + c.voiceUrl);
        c.destroy();
    }

    // PTT cancel discards without sending.
    function test_ptt_cancel_discards() {
        const c = makeComposer();
        c.startPtt();
        c._pttElapsedMs = 3000;
        c.cancelPtt();
        verify(c._pttState === "idle" && c.voiceCount === 0, "cancel must discard silently");
        c.destroy();
    }

    Component {
        id: menuComponent
        Window {
            property alias menu: theMenu
            width: 400
            height: 300
            visible: true
            Chat.MessageContextMenu {
                id: theMenu
                msgId: "m1"
                body: "see https://example.com/x now"
                fromMe: false
                starred: false
                pinned: false
            }
        }
    }

    // Menu carries Pin (emits toggled state) and OpenLink for URLs.
    function test_menu_pin_and_open_link() {
        const win = menuComponent.createObject(null);
        verify(win !== null, "menu window failed");
        wait(50);
        const menu = win.menu;
        const pins = [];
        menu.pinRequested.connect((id, pinned) => pins.push([id, pinned]));
        const pinItem = findByName(menu, "pinMenuItem");
        verify(pinItem !== null, "Pin menu item must exist");
        pinItem.triggered(null);
        verify(pins.length === 1 && pins[0][0] === "m1" && pins[0][1] === true,
               "Pin must emit (m1, true), got: " + JSON.stringify(pins));
        const linkItem = findByName(menu, "openLinkMenuItem");
        verify(linkItem !== null, "OpenLink menu item must exist");
        // MenuItem.visible is menu-managed while closed; the binding
        // source of truth is linkUrl extraction from the body.
        verify(menu.linkUrl === "https://example.com/x",
               "OpenLink URL must extract from body, got: " + menu.linkUrl);
        win.destroy();
    }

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
                chatIsGroup: true
            }
        }
    }

    function makePage() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "ChatPage window failed");
        wait(80);
        const model = findByName(win.chatPage, "timelineModel");
        verify(model !== null, "timelineModel stub must exist");
        return { win: win, page: win.chatPage, model: model };
    }

    function appendRow(model, overrides) {
        model.append(Object.assign({
            msgId: "m1", sender: "x@s.whatsapp.net", fromMe: false,
            ts: 1700000000, kind: "text", body: "hello body", status: "sent",
            ticks: 2, mediaId: "", quotedId: "", dayBreak: true,
            groupBegin: true, senderName: "Ana", avatarUrl: "", edited: false,
            revoked: false, starred: false, reactions: [], quotedSender: "",
            quotedBody: "", mediaUrl: "", thumbnail: "", mediaProgress: -1,
            mediaSize: 0, mediaDuration: 0, richData: "", orderId: "",
            orderStatus: "", pinned: false
        }, overrides || {}));
    }

    function findComposer(page) {
        return findDeep(page, function(it) { return typeof it.trySend === "function" && it.fieldText !== undefined; });
    }
    function findDelegate(page) {
        return findDeep(page, function(it) { return it.msgId === "m1" && typeof it.replyRequested === "function"; });
    }

    // Reply strip carries sender + full body snippet (complete quote).
    function test_reply_strip_complete_quote() {
        const fx = makePage();
        appendRow(fx.model, {});
        wait(80);
        const delegate = findDelegate(fx.page);
        verify(delegate !== null, "message delegate must exist");
        delegate.replyRequested("m1", "Ana", "hello body");
        wait(30);
        const composer = findComposer(fx.page);
        verify(composer.replyToBody === "hello body",
               "reply strip must carry the body snippet, got: " + composer.replyToBody);
        verify(composer.replyToSender === "Ana", "reply strip must carry the sender");
        fx.win.destroy();
    }

    // Editing swaps the draft out and restores it on dismiss.
    function test_edit_swaps_draft_and_restores() {
        const fx = makePage();
        appendRow(fx.model, { fromMe: true, body: "original text" });
        wait(80);
        const composer = findComposer(fx.page);
        composer.fieldText = "my draft";
        const delegate = findDelegate(fx.page);
        verify(delegate !== null, "message delegate must exist");
        delegate.editRequested("m1", "original text");
        wait(30);
        verify(composer.fieldText === "original text",
               "edit must load the body into the field, got: " + composer.fieldText);
        composer.previewDismissed();
        wait(30);
        verify(composer.fieldText === "my draft",
               "dismissing edit must restore the draft, got: " + composer.fieldText);
        fx.win.destroy();
    }

    // Delete asks first: nothing reaches the model until confirmed.
    function test_delete_requires_confirmation() {
        const fx = makePage();
        appendRow(fx.model, {});
        wait(80);
        const delegate = findDelegate(fx.page);
        verify(delegate !== null, "message delegate must exist");
        delegate.deleteRequested("m1");
        wait(50);
        verify(callsNamed(fx.model, "deleteMessageForMe").length === 0,
               "delete must not reach the model before confirmation");
        const dialog = findByName(fx.page, "deleteConfirmDialog");
        verify(dialog !== null && dialog.visible === true, "delete confirmation must open");
        findByName(fx.page, "deleteConfirmButton").clicked(null);
        wait(30);
        const calls = callsNamed(fx.model, "deleteMessageForMe");
        verify(calls.length === 1 && calls[0][2] === "m1",
               "confirmed delete must reach the model once, got: " + JSON.stringify(calls));
        fx.win.destroy();
    }
}
