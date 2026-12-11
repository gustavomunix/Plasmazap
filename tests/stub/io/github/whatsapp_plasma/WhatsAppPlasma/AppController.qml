// SPDX-License-Identifier: GPL-3.0-or-later
// Stub AppController singleton for offscreen qmltestrunner loads:
// ready state, no banner, idle sync; invokables record calls.
pragma Singleton
import QtQuick

QtObject {
    property string state: "ready"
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
    property var calls: []

    function startCodePairing(phone) { calls.push(["startCodePairing", phone]); }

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
