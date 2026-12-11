// SPDX-License-Identifier: GPL-3.0-or-later
// Stub Desktop singleton (T58): language + autostart/launcher recording.
pragma Singleton
import QtQuick

QtObject {
    property bool autostart: false
    property string errorText: ""
    property string launcherName: "Plasmazap"
    property string language: ""
    property var calls: []

    function requestAutostart(enabled) { calls.push(["requestAutostart", enabled]); autostart = enabled; }
    function requestLauncherName(index) { calls.push(["requestLauncherName", index]); launcherName = index === 1 ? "WhatsApp" : "Plasmazap"; }
    function requestLanguage(locale) { calls.push(["requestLanguage", locale]); language = locale; }
}
