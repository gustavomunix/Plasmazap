// SPDX-License-Identifier: GPL-3.0-or-later
// Stub NotifierBridge singleton for offscreen qmltestrunner loads.
pragma Singleton
import QtQuick

QtObject {
    property var calls: []

    signal messageArrived(string chatJid, string title, string body)

    function reply(chatJid, text) { calls.push(["reply", chatJid, text]); }
    function markRead(chatJid) { calls.push(["markRead", chatJid]); }
}
