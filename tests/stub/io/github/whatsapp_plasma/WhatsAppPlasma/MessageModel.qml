// SPDX-License-Identifier: GPL-3.0-or-later
// Stub MessageModel for offscreen qmltestrunner loads (tst_ChatSwitch,
// tst_ChatMedia recipe): records invokables and mirrors the real
// bridge's snake_case properties ChatPage reads.
import QtQuick

ListModel {
    property string chat_jid: ""
    property bool locked: false
    property bool has_more: false
    property bool peer_typing: false
    property bool peer_online: false
    property string typing_names: ""
    property string typing_kind: ""
    property int typing_count: 0
    property int peer_last_seen: 0
    property bool loading: false
    signal chatLoaded()
    property bool sendTextResult: true
    property bool sendMediaResult: true
    property bool downloadMediaResult: true
    property bool forwardResult: true
    property bool openViewOnceResult: true
    property bool retryResult: true
    property bool fetchOrderResult: true
    property var calls: []

    function openChat(jid) {
        calls.push(["openChat", jid]);
        chat_jid = jid;
        // The real model emits chatLoaded once its reader-thread
        // window lands; the stub is synchronous, so emit inline.
        chatLoaded();
    }
    function sendText(chatJid, body, quotedId, mentionedJids) {
        calls.push(["sendText", chatJid, body, quotedId, mentionedJids]);
        return sendTextResult;
    }
    // T49: pin + voice-note recording.
    function pinMessage(chatJid, targetId, pinned) { calls.push(["pinMessage", chatJid, targetId, pinned]); return true; }
    function sendVoiceNote(chatJid, fileUrl) { calls.push(["sendVoiceNote", chatJid, fileUrl]); return true; }
    function sendMedia(chatJid, kind, fileUrl, caption, viewOnce) {
        calls.push(["sendMedia", chatJid, kind, fileUrl, caption, viewOnce]);
        return sendMediaResult;
    }
    // T48: typing-out recording (composing/paused observations).
    function setTypingOut(chatJid, typing) {
        calls.push(["setTypingOut", chatJid, typing]);
        return true;
    }
    function downloadMedia(mediaId) {
        calls.push(["downloadMedia", mediaId]);
        return downloadMediaResult;
    }
    function forwardMessage(toJid, fromJid, msgId) {
        calls.push(["forwardMessage", toJid, fromJid, msgId]);
        return forwardResult;
    }
    // T51: canned gallery + save recording.
    function chatMedia(chatJid) {
        calls.push(["chatMedia", chatJid]);
        return JSON.stringify([
            { msgId: "a", kind: "image", mediaUrl: "file:///tmp/a.jpg", caption: "first", senderName: "Ana", tsMs: 1700000000000 },
            { msgId: "b", kind: "image", mediaUrl: "file:///tmp/b.jpg", caption: "second", senderName: "Bob", tsMs: 1700000100000 },
            { msgId: "c", kind: "video", mediaUrl: "file:///tmp/c.mp4", caption: "third", senderName: "Ana", tsMs: 1700000200000 }
        ]);
    }
    // T56: canned global search / gallery / links mirroring bridge JSON.
    function globalSearch(query, chatJid, hasMedia, limit) {
        calls.push(["globalSearch", query, chatJid, hasMedia, limit]);
        const all = [
            { chat: "a@s.whatsapp.net", id: "m1", snippet: "hello needle world", sender: "Ana", ts: 1700000000 },
            { chat: "b@s.whatsapp.net", id: "m9", snippet: "another needle photo", sender: "Bob", ts: 1700000100 }
        ];
        const hits = all.filter(function(h) {
            return h.snippet.indexOf(query) !== -1 && (!hasMedia || h.id === "m9");
        });
        return JSON.stringify(query === "" ? [] : hits);
    }
    function globalPinned(limit) {
        calls.push(["globalPinned", limit]);
        return JSON.stringify([
            { chat: "a@s.whatsapp.net", id: "p1", snippet: "pinned hello", sender: "Ana", ts: 1700000000 }
        ]);
    }
    function globalMedia(filter, limit) {
        calls.push(["globalMedia", filter, limit]);
        const all = [
            { msgId: "a", chat: "a@s.whatsapp.net", kind: "image", mediaUrl: "file:///tmp/a.jpg", caption: "first", senderName: "Ana", tsMs: 1700000000000 },
            { msgId: "b", chat: "a@s.whatsapp.net", kind: "document", mediaUrl: "file:///tmp/b.pdf", caption: "doc", senderName: "Ana", tsMs: 1700000100000 },
            { msgId: "c", chat: "a@s.whatsapp.net", kind: "video", mediaUrl: "file:///tmp/c.mp4", caption: "clip", senderName: "Bob", tsMs: 1700000200000 }
        ];
        const keep = all.filter(function(m) { return filter === "" || filter === "all" || m.kind === filter; });
        return JSON.stringify(keep);
    }
    function chatLinks(chatJid, limit) {
        calls.push(["chatLinks", chatJid, limit]);
        return JSON.stringify([{ chat: chatJid, id: "m1", link: "https://example.com/page", ts: 1700000000 }]);
    }
    function saveMediaToDownloads(fileUrl) {
        calls.push(["saveMediaToDownloads", fileUrl]);
        return "saved.jpg";
    }
    function openViewOnce(chatJid, msgId) {
        calls.push(["openViewOnce", chatJid, msgId]);
        return openViewOnceResult;
    }
    function retryMessage(chatJid, msgId) {
        calls.push(["retryMessage", chatJid, msgId]);
        return retryResult;
    }
    function fetchOrder(chatJid, msgId) {
        calls.push(["fetchOrder", chatJid, msgId]);
        return fetchOrderResult;
    }
    function reactToMessage(a, b, c) { calls.push(["reactToMessage", a, b, c]); }
    function starMessage(a, b, c) { calls.push(["starMessage", a, b, c]); }
    function revokeMessage(a, b) { calls.push(["revokeMessage", a, b]); }
    function deleteMessageForMe(a, b) { calls.push(["deleteMessageForMe", a, b]); }
    function editMessage(a, b, c) { calls.push(["editMessage", a, b, c]); }
    function unlockChat(jid) { calls.push(["unlockChat", jid]); return true; }
    function loadOlder() { calls.push(["loadOlder"]); }
    function votePoll(chatJid, pollId, option) { calls.push(["votePoll", chatJid, pollId, option]); return true; }
    property string playAudioPrev: ""
    function playAudio(mediaId) { calls.push(["playAudio", mediaId]); return playAudioPrev; }
    function pauseAudio(mediaId) { calls.push(["pauseAudio", mediaId]); }
    function setAudioRate(percent) { calls.push(["setAudioRate", percent]); }
    function markPlayed(chatJid, msgId) { calls.push(["markPlayed", chatJid, msgId]); return true; }
    function respondEvent(chatJid, eventId, response, extraGuests) { calls.push(["respondEvent", chatJid, eventId, response, extraGuests]); return true; }
    function jumpToId(msgId) {
        calls.push(["jumpToId", msgId]);
        for (let i = 0; i < count; i++) {
            if (get(i).msgId === msgId)
                return i;
        }
        return -1;
    }
    function markChatRead(jid) { calls.push(["markChatRead", jid]); }
    // Closure (T46 remainder): canned per-reactor detail + guest
    // rows mirroring the real bridge JSON shapes.
    function reactionDetail(chatJid, msgId) {
        calls.push(["reactionDetail", chatJid, msgId]);
        return JSON.stringify([
            { reactor: "111@s.whatsapp.net", emoji: "👍", ts: 1700000000 },
            { reactor: "222@s.whatsapp.net", emoji: "❤️", ts: 1700000100 }
        ]);
    }
    function eventGuests(chatJid, eventMsgId) {
        calls.push(["eventGuests", chatJid, eventMsgId]);
        return JSON.stringify([
            { participant: "111@s.whatsapp.net", response: "going", ts: 1700000000 },
            { participant: "333@s.whatsapp.net", response: "declined", ts: 1700000200 }
        ]);
    }
    // T42 restante: FTS-shaped substring search over the stub rows,
    // returning the JSON id array the real bridge produces.
    function searchInChat(chatJid, query) {
        calls.push(["searchInChat", chatJid, query]);
        const ids = [];
        if (query !== "") {
            for (let i = 0; i < count; i++) {
                const row = get(i);
                if (String(row.body || "").indexOf(query) !== -1)
                    ids.push(row.msgId);
            }
        }
        return JSON.stringify(ids);
    }
}
