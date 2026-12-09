// SPDX-License-Identifier: GPL-3.0-or-later
// Stub ScheduledModel for offscreen qmltestrunner loads.
import QtQuick

QtObject {
    property var calls: []

    signal chatChanged(string chat)

    function schedule(chatJid, body, quotedId, dueTsMs) {
        calls.push(["schedule", chatJid, body, quotedId, dueTsMs]);
    }
    function setChatFilter(jid) { calls.push(["setChatFilter", jid]); }
    function cancel(id) { calls.push(["cancel", id]); }
}
