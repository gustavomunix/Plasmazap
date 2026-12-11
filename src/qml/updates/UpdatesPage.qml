// SPDX-License-Identifier: GPL-3.0-or-later
// Updates page (Task 24): WhatsApp status list in Kaidan tokens —
// "My status" self row on top, then recent updates, then the collapsed
// muted section. Rows are per sender (ringed avatar, name, latest-update
// time, unseen badge); tapping one opens the story viewer, the ⋯ menu
// mutes/unmutes (and deletes the latest own status). Sender data comes
// from StatusModel.sendersJson() (QML cannot random-access a
// QAbstractListModel); a probe ListModel with the same roles is grouped
// client-side by the same shape.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements
import "../chats/ChatTime.js" as ChatTime

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Updates")

    // Shell navigation: the header channels entry switches the shell
    // to the Channels section (ReadyPage owns section routing).
    signal channelsRequested

    // Model override for probes/tests; null uses the page's own
    // StatusModel (the real app path).
    property var statusModel: null
    readonly property var effectiveModel: page.statusModel !== null && page.statusModel !== undefined ? page.statusModel : internalModel

    // Per-sender rollup (see reloadSenders): entries carry senderJid,
    // senderName, avatarUrl, isOwn, muted, latestTsMs, unseenCount and
    // statuses (oldest-first, each statusId/kind/body/mediaUrl/tsMs/seen).
    property var senderData: []
    property bool mutedExpanded: false

    readonly property var ownSender: {
        const found = page.senderData.find(s => s.isOwn);
        return found !== undefined ? found : null;
    }
    readonly property var recentSenders: page.senderData.filter(s => !s.isOwn && !s.muted)
    readonly property var mutedSenders: page.senderData.filter(s => !s.isOwn && s.muted)

    function sendersFromListModel(m) {
        const byJid = new Map();
        for (let i = 0; i < m.count; ++i) {
            const row = m.get(i);
            if (!byJid.has(row.senderJid)) {
                byJid.set(row.senderJid, {
                    "senderJid": row.senderJid,
                    "senderName": row.senderName ?? "",
                    "avatarUrl": row.avatarUrl ?? "",
                    "isOwn": row.isOwn ?? false,
                    "muted": row.muted ?? false,
                    "statuses": []
                });
            }
            byJid.get(row.senderJid).statuses.push({
                "statusId": row.statusId ?? "",
                "kind": row.kind ?? "text",
                "body": row.body ?? "",
                "mediaUrl": row.mediaUrl ?? "",
                "tsMs": row.tsMs ?? 0,
                "seen": row.seen ?? false
            });
        }
        const out = [];
        byJid.forEach(s => {
            s.statuses.sort((a, b) => a.tsMs - b.tsMs);
            s.latestTsMs = s.statuses.reduce((mx, st) => Math.max(mx, st.tsMs), 0);
            s.unseenCount = s.statuses.filter(st => !st.seen).length;
            out.push(s);
        });
        // Self first, then newest update first (the model's own order).
        out.sort((a, b) => (b.isOwn - a.isOwn) || (b.latestTsMs - a.latestTsMs));
        return out;
    }

    function reloadSenders() {
        const m = page.effectiveModel;
        if (m && typeof m.sendersJson === "function") {
            try {
                page.senderData = JSON.parse(m.sendersJson() || "[]");
            } catch (e) {
                page.senderData = [];
            }
        } else if (m && typeof m.get === "function") {
            page.senderData = page.sendersFromListModel(m);
        } else {
            page.senderData = [];
        }
    }

    // WhatsApp row time (ChatDelegate.chatTime buckets, in ms): today
    // HH:mm, Yesterday, short weekday within a week, short date after.
    // The 2-arg Qt.formatDate(day, "ddd") form is required (see
    // ChatDelegate.qml note).
    function timeLabel(tsMs) {
        if (!(tsMs > 0))
            return "";
        const day = new Date(tsMs);
        switch (ChatTime.dateKind(Math.floor(tsMs / 1000), Date.now())) {
        case 1:
            return Qt.formatTime(day, Qt.LocaleShortFormat);
        case 2:
            return i18nc("@info", "Yesterday");
        case 3:
            return Qt.formatDate(day, "ddd");
        case 4:
            return Qt.formatDate(day, Qt.LocaleShortDate);
        default:
            return "";
        }
    }

    // Phone-derived names must not become avatar initials (Elements.Avatar
    // falls back to the person icon for "").
    function isPhoneLike(name) {
        return /^\+?[0-9][0-9\s().-]*$/.test(name);
    }

    function openViewer(sender) {
        if (!sender || !sender.statuses || sender.statuses.length === 0)
            return;
        const items = sender.statuses.map(st => ({
            "statusId": st.statusId,
            "kind": st.kind,
            "body": st.body,
            "mediaUrl": st.mediaUrl,
            "tsMs": st.tsMs,
            "seen": st.seen,
            "senderJid": sender.senderJid,
            "senderName": sender.senderName,
            "avatarUrl": sender.avatarUrl,
            // T53: viewer reply/revoke/text-style inputs.
            "isOwn": sender.isOwn ?? false,
            "backgroundArgb": st.backgroundArgb ?? 0,
            "font": st.font ?? 0
        }));
        const viewer = storyViewerComp.createObject(page, {
            "items": items,
            "statusModel": page.effectiveModel
        });
        if (!viewer) {
            console.warn("openViewer: cannot instantiate StoryViewer");
            return;
        }
        viewer.finished.connect(() => {
            const stack = page.Window.window ? page.Window.window.pageStack : null;
            if (stack && stack.currentItem === viewer)
                stack.pop();
        });
        const stack = page.Window.window ? page.Window.window.pageStack : null;
        if (stack)
            stack.push(viewer);
    }

    function openSenderMenu(sender, x, y) {
        senderMenu.jid = sender.senderJid;
        senderMenu.muted = sender.muted ?? false;
        senderMenu.isOwn = sender.isOwn ?? false;
        senderMenu.latestStatusId = sender.statuses && sender.statuses.length > 0 ? sender.statuses[sender.statuses.length - 1].statusId : "";
        senderMenu.popup(x, y);
    }

    StatusModel {
        id: internalModel
        objectName: "statusModel"
    }

    Connections {
        target: page.effectiveModel
        ignoreUnknownSignals: true
        function onModelReset() { page.reloadSenders(); }
        function onDataChanged() { page.reloadSenders(); }
        function onCountChanged() { page.reloadSenders(); }
        function onRowsInserted() { page.reloadSenders(); }
        function onRowsRemoved() { page.reloadSenders(); }
    }

    Component.onCompleted: page.reloadSenders()
    onVisibleChanged: if (visible) page.reloadSenders()

    // Toolbar-height header (ChatListPage idiom): title + add-status.
    header: QQC2.Control {
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing
        topPadding: Kirigami.Units.smallSpacing
        bottomPadding: Kirigami.Units.smallSpacing
        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Heading {
                Layout.fillWidth: true
                level: 2
                text: i18nc("@title", "Updates")
            }

            QQC2.ToolButton {
                icon.name: "rss"
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Open channels")
                QQC2.ToolTip.text: i18nc("@action:button", "Channels")
                QQC2.ToolTip.visible: hovered
                onClicked: page.channelsRequested()
            }

            QQC2.ToolButton {
                icon.name: "list-add"
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Add status update")
                QQC2.ToolTip.text: i18nc("@action:button", "Add status update")
                QQC2.ToolTip.visible: hovered
                onClicked: composer.open()
            }
        }
    }

    // Ringed avatar (brief: Kirigami.Avatar + outline; Elements.Avatar is
    // the app's KirigamiAddons Avatar wrapper, the ring is a themed
    // border circle around it — positive while unseen, disabled once
    // seen, dimmed for muted senders).
    Component {
        id: avatarRingComp

        Item {
            property string avatarUrl: ""
            property string displayName: ""
            property bool ringUnseen: false
            property bool ringMuted: false

            implicitWidth: Kirigami.Units.gridUnit * 2.5
            implicitHeight: Kirigami.Units.gridUnit * 2.5

            Rectangle {
                anchors.fill: parent
                radius: width / 2
                color: "transparent"
                border.width: 2
                border.color: parent.ringUnseen ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.disabledTextColor
                opacity: parent.ringMuted ? 0.55 : 1
            }

            Elements.Avatar {
                anchors.fill: parent
                anchors.margins: Kirigami.Units.smallSpacing / 2 + 2
                avatarUrl: parent.avatarUrl
                displayName: parent.displayName
            }
        }
    }

    // One sender row (Kaidan RosterItemDelegate structure): ringed
    // avatar, name + latest time, unseen badge, ⋯ menu. Muted rows are
    // only instantiated by the muted section, which also adds unmute.
    Component {
        id: senderRowComp

        QQC2.ItemDelegate {
            id: row

            required property var modelData
            required property int index

            Layout.fillWidth: true
            onClicked: page.openViewer(modelData)
            Accessible.name: modelData.senderName

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.RightButton
                onClicked: (mouse) => page.openSenderMenu(row.modelData, mouse.x, mouse.y)
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.largeSpacing

                Loader {
                    Layout.alignment: Qt.AlignVCenter
                    sourceComponent: avatarRingComp
                    onLoaded: {
                        item.avatarUrl = row.modelData.avatarUrl ?? "";
                        item.displayName = page.isPhoneLike(row.modelData.senderName ?? "") ? "" : (row.modelData.senderName ?? "");
                        item.ringUnseen = (row.modelData.unseenCount ?? 0) > 0;
                        item.ringMuted = row.modelData.muted ?? false;
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0

                    Kirigami.Heading {
                        Layout.fillWidth: true
                        level: 4
                        elide: Text.ElideRight
                        maximumLineCount: 1
                        text: row.modelData.senderName
                    }

                    QQC2.Label {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        maximumLineCount: 1
                        font: Kirigami.Theme.smallFont
                        color: Kirigami.Theme.disabledTextColor
                        text: page.timeLabel(row.modelData.latestTsMs ?? 0)
                    }
                }

                Kirigami.Icon {
                    Layout.alignment: Qt.AlignVCenter
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    source: "audio-volume-muted"
                    visible: row.modelData.muted ?? false
                }

                Elements.MessageCounter {
                    Layout.alignment: Qt.AlignVCenter
                    count: row.modelData.unseenCount ?? 0
                    maxCount: 99
                }

                QQC2.ToolButton {
                    Layout.alignment: Qt.AlignVCenter
                    icon.name: "view-more-symbolic"
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Status options for %1", row.modelData.senderName)
                    onClicked: page.openSenderMenu(row.modelData, width, 0)
                }
            }
        }
    }

    Component {
        id: sectionLabelComp

        QQC2.Label {
            // Not `required`: the loaders assign in onLoaded, which
            // tripped the required-property check at creation.
            property string labelText: ""

            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.topMargin: Kirigami.Units.largeSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            font.pixelSize: Kirigami.Theme.smallFont.pixelSize
            font.weight: Font.DemiBold
            color: Kirigami.Theme.disabledTextColor
            text: labelText
        }
    }

    ColumnLayout {
        spacing: 0

        Loader {
            Layout.fillWidth: true
            sourceComponent: sectionLabelComp
            onLoaded: item.labelText = i18nc("@title", "My status")
        }

        // Self row: own latest status (tap opens the viewer) or the
        // add-status affordance (tap opens the composer); the round +
        // button always opens the composer.
        QQC2.ItemDelegate {
            id: ownRow

            Layout.fillWidth: true
            Accessible.name: i18nc("@info:accessibility", "My status")
            onClicked: page.ownSender ? page.openViewer(page.ownSender) : composer.open()

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.RightButton
                enabled: page.ownSender !== null
                onClicked: (mouse) => page.openSenderMenu(page.ownSender, mouse.x, mouse.y)
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.largeSpacing

                Item {
                    Layout.alignment: Qt.AlignVCenter
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5

                    Loader {
                        id: ownRingLoader
                        anchors.fill: parent
                        sourceComponent: avatarRingComp
                        // Rebind after every load/reload: plain assignments
                        // would freeze at first data.
                        onLoaded: ownRingLoader.applyOwn()
                        function applyOwn() {
                            if (!item)
                                return;
                            item.avatarUrl = page.ownSender ? (page.ownSender.avatarUrl ?? "") : (AppController.self_avatar_url ?? "");
                            const nm = page.ownSender ? (page.ownSender.senderName ?? "") : (AppController.self_name ?? "");
                            item.displayName = page.isPhoneLike(nm) ? "" : nm;
                            item.ringUnseen = page.ownSender ? (page.ownSender.unseenCount ?? 0) > 0 : false;
                        }
                    }

                    Connections {
                        target: page
                        function onOwnSenderChanged() { ownRingLoader.applyOwn(); }
                    }

                    QQC2.RoundButton {
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        implicitWidth: Kirigami.Units.iconSizes.medium
                        implicitHeight: Kirigami.Units.iconSizes.medium
                        icon.name: "list-add"
                        icon.color: Kirigami.Theme.backgroundColor
                        display: QQC2.AbstractButton.IconOnly
                        Accessible.name: i18nc("@info:accessibility", "Add status update")
                        background: Rectangle {
                            radius: width / 2
                            color: Kirigami.Theme.positiveTextColor
                        }
                        onClicked: composer.open()
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0

                    Kirigami.Heading {
                        Layout.fillWidth: true
                        level: 4
                        elide: Text.ElideRight
                        maximumLineCount: 1
                        text: page.ownSender ? page.ownSender.senderName : i18nc("@info", "My status")
                    }

                    QQC2.Label {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        maximumLineCount: 1
                        font: Kirigami.Theme.smallFont
                        color: Kirigami.Theme.disabledTextColor
                        text: page.ownSender ? page.timeLabel(page.ownSender.latestTsMs ?? 0) : i18nc("@info", "Tap to add a status update")
                    }
                }
            }
        }

        Loader {
            Layout.fillWidth: true
            sourceComponent: sectionLabelComp
            visible: page.recentSenders.length > 0
            onLoaded: item.labelText = i18nc("@title", "Recent updates")
        }

        Repeater {
            model: page.recentSenders
            delegate: senderRowComp
        }

        Kirigami.PlaceholderMessage {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            width: Math.min(page.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 24)
            icon.name: "news-subscribe"
            text: i18nc("@info", "No status updates yet")
            explanation: i18nc("@info", "Status updates from your contacts will appear here. Add your own above.")
            visible: page.recentSenders.length === 0 && page.mutedSenders.length === 0 && page.ownSender === null
        }

        // Muted section: collapsed by default; expanding shows the
        // muted senders (their ⋯ menu unmutes). Hidden entirely when
        // nobody is muted.
        QQC2.ItemDelegate {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            visible: page.mutedSenders.length > 0
            Accessible.name: i18nc("@info:accessibility", "Muted updates")
            onClicked: page.mutedExpanded = !page.mutedExpanded

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label {
                    Layout.fillWidth: true
                    font.pixelSize: Kirigami.Theme.smallFont.pixelSize
                    font.weight: Font.DemiBold
                    color: Kirigami.Theme.disabledTextColor
                    text: i18nc("@title", "Muted updates")
                }

                Kirigami.Icon {
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    source: page.mutedExpanded ? "go-down" : "go-next"
                }
            }
        }

        // Repeater.visible does not hide delegates (they live in the
        // layout, not the Repeater), so collapse via the model instead.
        Repeater {
            model: page.mutedExpanded ? page.mutedSenders : []
            delegate: senderRowComp
        }
    }

    QQC2.Menu {
        id: senderMenu

        property string jid: ""
        property bool muted: false
        property bool isOwn: false
        property string latestStatusId: ""

        QQC2.MenuItem {
            text: senderMenu.muted ? i18nc("@action:menu", "Unmute updates") : i18nc("@action:menu", "Mute updates")
            icon.name: senderMenu.muted ? "audio-volume-high" : "audio-volume-muted"
            onTriggered: {
                if (page.effectiveModel && typeof page.effectiveModel.setMute === "function")
                    page.effectiveModel.setMute(senderMenu.jid, !senderMenu.muted);
            }
        }

        QQC2.MenuItem {
            text: i18nc("@action:menu", "Delete latest status")
            icon.name: "delete"
            visible: senderMenu.isOwn && senderMenu.latestStatusId !== ""
            onTriggered: {
                if (page.effectiveModel && typeof page.effectiveModel.revoke === "function")
                    page.effectiveModel.revoke(senderMenu.latestStatusId);
            }
        }
    }

    StatusComposer {
        id: composer
        statusModel: page.effectiveModel
    }

    Component {
        id: storyViewerComp

        StoryViewer {
        }
    }
}
