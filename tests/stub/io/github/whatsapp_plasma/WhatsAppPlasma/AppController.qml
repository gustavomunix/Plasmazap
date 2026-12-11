// SPDX-License-Identifier: GPL-3.0-or-later
// Stub AppController singleton for offscreen qmltestrunner loads:
// ready state, no banner, idle sync; invokables record calls.
pragma Singleton
import QtQuick

QtObject {
    property string state: "ready"
    property string version: "9.9.9-test"
    property bool banned: false
    property string errorText: ""
    property int syncProgress: -1
    property string phoneNumber: ""
    property string selfAvatarUrl: ""
    property string selfName: ""
    property string selfAbout: ""
    // Pairing states (labs-patterns T4): PairCodePage binds these.
    property string pairCode: ""
    property bool qrExhausted: false
    // T52 wall-clock pairing props (real bridge: qr/pair issued+expiry).
    property int qrSide: 0
    property string qrModules: ""
    property int qrTimeoutSecs: 0
    property var qrExpiresAtMs: 0
    property var qrIssuedAtMs: 0
    property var pairExpiresAtMs: 0
    property var pairIssuedAtMs: 0
    property bool canSend: true
    property var calls: []
    property int font_zoom_percent: 100
    function applyFontZoomPercent(p) { calls.push(["applyFontZoomPercent", p]); font_zoom_percent = p; }

    function startCodePairing(phone) { calls.push(["startCodePairing", phone]); }
    function startQrPairing() { calls.push(["startQrPairing"]); }
    function logout() { calls.push(["logout"]); }

    function retry() { calls.push(["retry"]); }
    function reconnectSession() { calls.push(["reconnectSession"]); }
    function securityCode(jid) { calls.push(["securityCode", jid]); }
    function blockUser(jid) { calls.push(["blockUser", jid]); }
    function unblockUser(jid) { calls.push(["unblockUser", jid]); }
    function reportSpam(jid) { calls.push(["reportSpam", jid]); }
    function setSelfName(name) { calls.push(["setSelfName", name]); }
    function setSelfAbout(about) { calls.push(["setSelfAbout", about]); }
    function setSelfPhoto(url) { calls.push(["setSelfPhoto", url]); }
    function removeSelfPhoto() { calls.push(["removeSelfPhoto"]); }
}
