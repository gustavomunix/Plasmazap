import QtTest
import QtQuick
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

// W10/T41: live presence (MessageModel peer_online/peer_last_seen ->
// ChatPage header), disconnect banner with Reconnect, notification
// click opens the chat, E2EE link opens the security dialog.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_ReadyPresence.qml
// tests/w10w13_qml.rs runs the same command through cargo test.
import "../src/qml" as Shell
import "../src/qml/chat" as Chat

TestCase {
    name: "ReadyPresence"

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
    function findByName(item, name) {
        return findDeep(item, function(it) { return it.objectName === name; });
    }

    Component {
        id: shellComponent
        Window {
            property alias ready: readyPage
            width: Kirigami.Units.gridUnit * 24
            height: Kirigami.Units.gridUnit * 30
            visible: true
            Shell.ReadyPage { id: readyPage; anchors.fill: parent }
        }
    }

    function makeShell() {
        const win = shellComponent.createObject(null);
        verify(win !== null, "shell failed to instantiate");
        wait(100);
        return win;
    }

    // Presence event with ts -> header shows "last seen today 09:41".
    function test_presence_last_seen_formats_today() {
        const win = makeShell();
        const ready = win.ready;
        ready.openChat("alice@s.whatsapp.net", "Alice", "", false, 0);
        wait(80);
        const page = findDeep(ready, function(it) { return it.isChatPage === true; });
        verify(page !== null, "ChatPage must be open");
        const model = findByName(page, "timelineModel");
        verify(model !== null, "timelineModel stub must exist");
        verify(model.peer_last_seen !== undefined, "stub/real model must expose peer_last_seen (T41)");
        const d = new Date();
        d.setHours(9, 41, 0, 0);
        model.peer_online = false;
        model.peer_last_seen = Math.floor(d.getTime() / 1000);
        wait(50);
        verify(page.presenceText.indexOf("09:41") !== -1,
               "presenceText must carry the last-seen time, got: " + page.presenceText);
        verify(page.subtitleText.indexOf("09:41") !== -1,
               "subtitle must show last seen, got: " + page.subtitleText);
        model.peer_online = true;
        wait(50);
        verify(page.peerOnline === true, "peerOnline must follow the model");
        win.destroy();
    }

    // Disconnected state shows the banner; its action asks the
    // controller to reconnect.
    function test_disconnect_banner_and_reconnect() {
        const win = makeShell();
        AppController.state = "disconnected";
        AppController.errorText = "connection lost";
        AppController.calls = [];
        wait(80);
        const banner = findByName(win.ready, "disconnectBanner");
        verify(banner !== null, "disconnect banner must exist");
        verify(banner.visible === true, "banner must show while disconnected");
        // Find the banner action button and trigger it via any
        // clickable descendant carrying an icon.name.
        const btn = findDeep(banner, function(it) {
            return it.triggered !== undefined && it.icon !== undefined && (it.icon.name ?? "") === "view-refresh";
        });
        verify(btn !== null, "banner must carry a Reconnect action");
        if (btn.triggered !== undefined && btn.clicked === undefined)
            btn.triggered();
        else
            btn.clicked();
        const calls = AppController.calls.filter(function(c) { return c[0] === "reconnectSession"; });
        verify(calls.length === 1, "reconnectSession must be called once, got: " + JSON.stringify(AppController.calls));
        AppController.state = "ready";
        AppController.errorText = "";
        wait(50);
        verify(banner.visible === false, "banner must hide when back to ready");
        win.destroy();
    }

    // Notification click opens the right conversation.
    function test_notification_click_opens_chat() {
        const win = makeShell();
        const ready = win.ready;
        verify(typeof ready.openChatFromNotification === "function",
               "ReadyPage must expose openChatFromNotification (T41)");
        ready.openChatFromNotification("bob@s.whatsapp.net");
        wait(80);
        const page = findDeep(ready, function(it) { return it.isChatPage === true; });
        verify(page !== null, "a ChatPage must be on top after notification click");
        compare(page.chatJid, "bob@s.whatsapp.net");
        win.destroy();
    }

    Component {
        id: chatComponent
        Window {
            property alias chatPage: page
            width: 600
            height: 800
            visible: true
            Chat.ChatPage {
                id: page
                anchors.fill: parent
                chatJid: "alice@s.whatsapp.net"
                chatName: "Alice"
            }
        }
    }

    // The E2EE footer link emits e2eeInfoRequested (consumed by
    // ReadyPage's security dialog, pinned in w10w13_qml.rs).
    function test_e2ee_link_emits_request() {
        const win = chatComponent.createObject(null);
        verify(win !== null, "ChatPage window failed");
        wait(80);
        let got = null;
        win.chatPage.e2eeInfoRequested.connect(function(jid) { got = jid; });
        const notice = findDeep(win.chatPage, function(it) {
            return it.linkActivated !== undefined && it.maximumCardWidth !== undefined;
        });
        verify(notice !== null, "E2EE notice must exist in the timeline footer");
        notice.linkActivated("e2ee");
        compare(got, "alice@s.whatsapp.net");
        win.destroy();
    }
}
