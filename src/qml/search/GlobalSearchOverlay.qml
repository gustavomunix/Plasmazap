// SPDX-License-Identifier: GPL-3.0-or-later
// T56/W17: global search overlay (Ctrl+Shift+F) over the store FTS
// (search_hits). Typing is debounced 220ms; activating a hit emits
// hitActivated(chat, id) and the shell opens the conversation and
// jumps by id (jump outside the loaded window is the shell's honest
// pagination signal — see ReadyPage.onHitActivated).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Item {
    id: overlay
    objectName: "globalSearchOverlay"
    visible: false
    z: 50

    signal hitActivated(string chatJid, string msgId)

    property var hits: []
    property var pinned: []
    property bool mediaOnly: false
    readonly property int hitCount: overlay.hits.length
    readonly property int pinnedCount: overlay.pinned.length

    MessageModel {
        id: searchModel
        objectName: "globalSearchModel"
    }

    function open() {
        overlay.visible = true;
        overlay.loadPinned();
        searchField.forceActiveFocus();
    }

    // T56 correction: pinned panel (store pinned_messages via the
    // bridge) beside the starred list; refreshes on open.
    function loadPinned() {
        overlay.pinned = [];
        if (typeof searchModel.globalPinned !== "function")
            return;
        try {
            overlay.pinned = JSON.parse(searchModel.globalPinned(50) || "[]");
        } catch (e) {
            overlay.pinned = [];
        }
    }

    function activatePinned(index) {
        if (index < 0 || index >= overlay.pinned.length)
            return;
        const hit = overlay.pinned[index];
        overlay.close();
        overlay.hitActivated(hit.chat, hit.id);
    }

    function close() {
        overlay.visible = false;
        overlay.hits = [];
    }

    function runSearch() {
        const query = searchField.text.trim();
        if (query === "" || typeof searchModel.globalSearch !== "function") {
            overlay.hits = [];
            return;
        }
        try {
            overlay.hits = JSON.parse(searchModel.globalSearch(query, "", overlay.mediaOnly, 50) || "[]");
        } catch (e) {
            overlay.hits = [];
        }
    }

    function activateHit(index) {
        if (index < 0 || index >= overlay.hits.length)
            return;
        const hit = overlay.hits[index];
        overlay.close();
        overlay.hitActivated(hit.chat, hit.id);
    }

    Timer {
        id: debounce
        interval: 220
        repeat: false
        onTriggered: overlay.runSearch()
    }

    Rectangle {
        anchors.fill: parent
        color: Kirigami.Theme.backgroundColor
        opacity: 0.97

        MouseArea {
            anchors.fill: parent
            onClicked: overlay.close()
        }
    }

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(parent.width * 0.7, Kirigami.Units.gridUnit * 36)
        spacing: Kirigami.Units.largeSpacing

        Kirigami.Heading {
            Layout.fillWidth: true
            level: 2
            text: i18nc("@title", "Search everywhere")
        }

        QQC2.TextField {
            id: searchField
            objectName: "globalSearchField"
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "Search messages")
            Accessible.name: i18nc("@info:accessibility", "Global search")
            onTextChanged: debounce.restart()
            onAccepted: overlay.activateHit(0)
            Keys.onEscapePressed: overlay.close()
        }

        QQC2.CheckBox {
            id: mediaOnlyBox
            objectName: "globalSearchMediaOnly"
            text: i18nc("@option:check", "Only messages with media")
            checked: overlay.mediaOnly
            onCheckedChanged: {
                overlay.mediaOnly = checked;
                overlay.runSearch();
            }
        }

        ListView {
            id: hitList
            objectName: "globalSearchHits"
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 16
            clip: true
            model: overlay.hits
            delegate: QQC2.ItemDelegate {
                required property var modelData
                required property int index
                width: ListView.view.width
                text: modelData.snippet ?? ""
                onClicked: overlay.activateHit(index)
            }
        }

        Kirigami.Heading {
            Layout.fillWidth: true
            level: 3
            visible: overlay.pinnedCount > 0 && searchField.text.trim() === ""
            text: i18nc("@title:group", "Pinned messages")
        }

        ListView {
            id: pinnedList
            objectName: "globalSearchPinned"
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 8
            visible: overlay.pinnedCount > 0 && searchField.text.trim() === ""
            clip: true
            model: overlay.pinned
            delegate: QQC2.ItemDelegate {
                required property var modelData
                required property int index
                width: ListView.view.width
                text: modelData.snippet ?? ""
                onClicked: overlay.activatePinned(index)
            }
        }

        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            visible: overlay.hitCount === 0 && searchField.text.trim() !== ""
            icon.name: "system-search"
            text: i18nc("@info", "No results")
        }
    }
}
