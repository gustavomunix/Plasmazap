import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// W14/T48: composer send confirmation (picker/drop/paste unified),
// per-chat drafts A->B->A without leakage, typing-out
// composing/paused, Ctrl+Enter newline, kindForUrl audio/sticker.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ComposerSend.qml
import "../src/qml/chat" as Chat

TestCase {
    name: "ComposerSend"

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
                property int chosenCount: 0
                property var lastChosen: null
                onFileChosen: (kind, fileUrl, caption, viewOnce) => {
                    chosenCount++;
                    lastChosen = { kind: kind, fileUrl: fileUrl, caption: caption, viewOnce: viewOnce };
                }
            }
        }
    }

    // Open popups reparent to the window overlay: search from there.
    function findInWindow(c, name) {
        const root = c.Window ? c.Window.window : c;
        return findByName(root, name);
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

    // Nothing sends before Confirm; caption rides the confirmed send.
    function test_offer_attachment_waits_for_confirm() {
        const c = makeComposer();
        verify(typeof c.offerAttachment === "function", "Composer must expose offerAttachment (T48)");
        c.offerAttachment("photos", "file:///tmp/photo.png");
        wait(50);
        verify(c.chosenCount === 0, "nothing may send before Confirm");
        const dialog = findInWindow(c, "sendConfirmDialog");
        verify(dialog !== null && dialog.visible === true, "send confirmation dialog must open");
        const caption = findInWindow(c, "sendConfirmCaption");
        verify(caption !== null, "caption field must exist");
        caption.text = "look at this";
        const confirm = findInWindow(c, "sendConfirmButton");
        verify(confirm !== null, "Confirm button must exist");
        confirm.clicked();
        wait(50);
        verify(c.chosenCount === 1, "Confirm must emit fileChosen exactly once");
        compare(c.lastChosen.kind, "photos");
        compare(c.lastChosen.fileUrl, "file:///tmp/photo.png");
        compare(c.lastChosen.caption, "look at this");
        verify(c.lastChosen.viewOnce === false, "view-once defaults off");
        c.destroy();
    }

    // Cancel drops the pending attachment without sending.
    function test_offer_attachment_cancel_sends_nothing() {
        const c = makeComposer();
        c.offerAttachment("file", "file:///tmp/doc.pdf");
        wait(50);
        const dialog = findInWindow(c, "sendConfirmDialog");
        const cancel = findInWindow(c, "sendCancelButton");
        verify(cancel !== null, "Cancel button must exist");
        cancel.clicked();
        wait(50);
        verify(c.chosenCount === 0, "Cancel must not send");
        c.destroy();
    }

    // Paste of an image file routes into the same confirmation once.
    function test_paste_image_sends_once_after_confirm() {
        const c = makeComposer();
        verify(typeof c.handlePaste === "function", "Composer must expose handlePaste (T48)");
        c.handlePaste("file:///tmp/pasted.png");
        wait(50);
        verify(c.chosenCount === 0, "paste alone must not send");
        const dialog = findInWindow(c, "sendConfirmDialog");
        verify(dialog !== null && dialog.visible === true, "paste must open the confirmation");
        findInWindow(c, "sendConfirmButton").clicked();
        wait(50);
        verify(c.chosenCount === 1, "confirmed paste must send exactly once");
        compare(c.lastChosen.kind, "photos");
        c.destroy();
    }

    // Ctrl+Enter inserts a newline instead of sending.
    function test_ctrl_enter_inserts_newline() {
        const c = makeComposer();
        const field = findByName(c, "composerField");
        verify(field !== null, "composerField must exist");
        field.text = "ab";
        field.cursorPosition = 2;
        let sent = 0;
        c.sendRequested.connect(() => sent++);
        c.handleReturn({ modifiers: Qt.ControlModifier, accepted: false });
        wait(30);
        verify(sent === 0, "Ctrl+Enter must not send");
        verify(field.text.indexOf("\n") !== -1, "Ctrl+Enter must insert a newline, got: " + JSON.stringify(field.text));
        c.destroy();
    }

    // Audio extensions classify as audio, webp as sticker.
    function test_kind_for_url_audio_and_sticker() {
        const c = makeComposer();
        compare(c.kindForUrl("file:///tmp/a.mp3"), "audio");
        compare(c.kindForUrl("file:///tmp/a.ogg"), "audio");
        compare(c.kindForUrl("file:///tmp/a.opus"), "audio");
        compare(c.kindForUrl("file:///tmp/a.m4a"), "audio");
        compare(c.kindForUrl("file:///tmp/s.webp"), "sticker");
        compare(c.kindForUrl("file:///tmp/p.jpg"), "photos");
        compare(c.kindForUrl("file:///tmp/d.pdf"), "file");
        c.destroy();
    }

    // Typing-out: first keystroke emits composing, clearing emits paused.
    function test_typing_out_composing_and_paused() {
        const c = makeComposer();
        const states = [];
        c.typingOutRequested.connect((typing) => states.push(typing));
        c.chatJid = "a@s.whatsapp.net";
        const field = findByName(c, "composerField");
        field.text = "h";
        wait(50);
        verify(states.indexOf(true) !== -1, "typing must emit composing, got: " + JSON.stringify(states));
        field.text = "";
        wait(50);
        verify(states.length >= 2 && states[states.length - 1] === false,
               "clearing must emit paused last, got: " + JSON.stringify(states));
        c.destroy();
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
                chatIsGroup: false
            }
        }
    }

    function findComposer(page) {
        return findDeep(page, function(it) { return typeof it.trySend === "function" && it.fieldText !== undefined; });
    }

    // Drafts are per-chat: A(draft) -> B empty -> A restores, no leak.
    function test_drafts_per_chat_no_leak() {
        const win = pageComponent.createObject(null);
        verify(win !== null, "ChatPage window failed");
        wait(80);
        const page = win.chatPage;
        const composer = findComposer(page);
        verify(composer !== null, "composer must exist in ChatPage");
        composer.fieldText = "draft for A";
        wait(30);
        page.chatJid = "b@s.whatsapp.net";
        wait(80);
        verify(composer.fieldText === "",
               "switching to B must show an empty composer, got: " + JSON.stringify(composer.fieldText));
        composer.fieldText = "draft for B";
        wait(30);
        page.chatJid = "a@s.whatsapp.net";
        wait(80);
        verify(composer.fieldText === "draft for A",
               "returning to A must restore its draft, got: " + JSON.stringify(composer.fieldText));
        page.chatJid = "b@s.whatsapp.net";
        wait(80);
        verify(composer.fieldText === "draft for B",
               "returning to B must restore its own draft, got: " + JSON.stringify(composer.fieldText));
        win.destroy();
    }
}
