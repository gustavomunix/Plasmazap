// SPDX-License-Identifier: GPL-3.0-or-later
// Stub CallsModel singleton (T57): records call commands, serves canned history.
pragma Singleton
import QtQuick

QtObject {
    property string call_id: ""
    property string peer: ""
    property string phase: ""
    property bool video: false
    property bool muted: false
    property string roster_json: "[]"
    property string waiting_call_id: ""
    property string waiting_peer: ""
    property string waitingCallId: ""
    property string waitingPeer: ""
    property string error_text: ""
    // camelCase mirrors (real cxx-qt QML names)
    property string callId: ""
    property string errorText: ""
    property string rosterJson: "[]"
    signal callStateChanged()
    property var calls: []

    function placeCall(p, v) { calls.push(["placeCall", p, v]); return true; }
    function acceptCall(id) { calls.push(["acceptCall", id]); return true; }
    function declineCall(id) { calls.push(["declineCall", id]); return true; }
    function endCall(id) { calls.push(["endCall", id]); return true; }
    function setMuted(id, m) { calls.push(["setMuted", id, m]); return true; }
    function setCamera(id, on) { calls.push(["setCamera", id, on]); calls.push(["setCameraRefused", id, on]); return false; }
    function callHistory(missedOnly, limit) {
        calls.push(["callHistory", missedOnly, limit]);
        const all = [
            { id: "c1", peer: "ana@s.whatsapp.net", peerName: "Ana", video: false, direction: "in", outcome: "completed", started: 1700000000, duration: 65, durationLabel: "1:05" },
            { id: "c2", peer: "bob@s.whatsapp.net", peerName: "Bob", video: true, direction: "in", outcome: "missed", started: 1700001000, duration: 0, durationLabel: "0:00" }
        ];
        return JSON.stringify(missedOnly ? all.filter(function(c) { return c.outcome === "missed"; }) : all);
    }
    function joinCallLink(link) {
        calls.push(["joinCallLink", link]);
        if (String(link).indexOf("call.whatsapp.com/") === -1) {
            error_text = "That is not a valid call link.";
            errorText = error_text;
            return false;
        }
        error_text = "Joining a call by link is not available yet.";
        errorText = error_text;
        return false;
    }
}
