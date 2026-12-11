// SPDX-License-Identifier: GPL-3.0-or-later
// Stub StatusModel for offscreen qmltestrunner loads: recording
// invokables mirroring the real bridge (seen-by-segment, quoted
// reply, revoke, persisted-audience read).
import QtQuick

ListModel {
    property var calls: []
    // Test-settable audienceInfo payload (real bridge: persisted mode+count).
    property string audienceJson: "{\"mode\":\"contacts\",\"count\":0}"
    property bool sendReplyResult: true

    function postText(body, bg, font, privacy) { calls.push(["postText", body, bg, font, privacy]); }
    function postImage(mediaId, caption, privacy) { calls.push(["postImage", mediaId, caption, privacy]); }
    function postVideo(mediaId, caption, privacy) { calls.push(["postVideo", mediaId, caption, privacy]); }
    function revoke(statusId) { calls.push(["revoke", statusId]); }
    function setMute(jid, muted) { calls.push(["setMute", jid, muted]); }
    function markSeen(senderJid) { calls.push(["markSeen", senderJid]); return true; }
    function markSeenSegment(statusId) { calls.push(["markSeenSegment", statusId]); return true; }
    function sendStatusReply(senderJid, statusId, text) {
        calls.push(["sendStatusReply", senderJid, statusId, text]);
        return sendReplyResult;
    }
    function audienceInfo() { calls.push(["audienceInfo"]); return audienceJson; }
    function sendersJson() { return "[]"; }
    function uploadMediaForStatus(path, kind, mime) { calls.push(["uploadMediaForStatus", path, kind, mime]); }
    function cancelStatusUpload() { calls.push(["cancelStatusUpload"]); }
}
