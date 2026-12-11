// SPDX-License-Identifier: GPL-3.0-or-later
// Stub ContactModel for offscreen qmltestrunner loads.
import QtQuick

ListModel {
    property string security_code_jid: ""
    property string security_code: ""
    property string securityCodeJid: ""
    property string securityCode: ""
    property var calls: []

    signal searchDone()

    function search(query) { calls.push(["search", query]); }
}
