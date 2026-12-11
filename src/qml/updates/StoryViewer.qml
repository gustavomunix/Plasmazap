// SPDX-License-Identifier: GPL-3.0-or-later
// Story viewer (Task 24): full-page timed status segments — progress
// pill per segment, tap left/right thirds for prev/next, press-and-hold
// pauses, Esc/back closes. Opening marks the sender seen once
// (StatusModel.markSeen, first frame). Reply is omitted in v1: there is
// no status-reply backend path to post to, so no fake field is shown.
// Segment order is the caller's (oldest first); playback starts at the
// first unseen segment when there is one.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import QtMultimedia as Multimedia
import org.kde.kirigami as Kirigami

import "../elements" as Elements

Kirigami.Page {
    id: viewer

    signal finished()

    // Segments oldest-first: {statusId, kind, body, mediaUrl, tsMs,
    // seen, senderJid, senderName, avatarUrl}.
    property var items: []
    // StatusModel (or a probe fake) for markSeen; null disables it.
    property var statusModel: null
    // Per-segment display time; video segments share the same clock in
    // v1 (no duration role exists on the model).
    property int segmentDurationMs: 5000

    property int currentIndex: 0
    property int elapsedMs: 0
    // True while the user press-and-holds a tap zone.
    property bool held: false
    property bool seenMarked: false

    readonly property var current: viewer.items.length > 0 && viewer.currentIndex >= 0 && viewer.currentIndex < viewer.items.length ? viewer.items[viewer.currentIndex] : null
    // T53: video segments run their real duration (player-reported,
    // or an item-provided durationMs), never the fixed 5s clock.
    readonly property int effectiveDurationMs: {
        if (!viewer.current || viewer.current.kind !== "video")
            return viewer.segmentDurationMs;
        const itemMs = viewer.current.durationMs ?? 0;
        if (itemMs > 0)
            return itemMs;
        return videoPlayer.duration > 0 ? videoPlayer.duration : viewer.segmentDurationMs;
    }
    readonly property real segmentProgress: viewer.effectiveDurationMs > 0 ? Math.min(1, viewer.elapsedMs / viewer.effectiveDurationMs) : 0

    // Declared here so the duration binding above can reference it.
    Multimedia.MediaPlayer {
        id: videoPlayer
        source: viewer.current && viewer.current.kind === "video" ? (viewer.current.mediaUrl ?? "") : ""
        videoOutput: videoOut
        autoPlay: viewer.visible
    }

    // Press-and-hold pauses playback too, not only the segment
    // clock (MediaPlayer has no paused property in Qt 6).
    Connections {
        target: viewer
        function onHeldChanged() {
            if (viewer.held)
                videoPlayer.pause();
            else if (viewer.current && viewer.current.kind === "video")
                videoPlayer.play();
        }
    }

    // Own chrome (segments + sender header): no global toolbar.
    globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None
    padding: 0
    title: current ? current.senderName : ""

    function startAtUnseen() {
        let idx = viewer.items.findIndex(it => !it.seen);
        viewer.currentIndex = idx >= 0 ? idx : 0;
        viewer.elapsedMs = 0;
        viewer.markCurrentSegmentSeen();
    }

    function nextSegment() {
        if (viewer.currentIndex + 1 < viewer.items.length) {
            viewer.currentIndex += 1;
            viewer.elapsedMs = 0;
            viewer.markCurrentSegmentSeen();
        } else {
            viewer.close();
        }
    }

    function prevSegment() {
        // Well into a segment, "previous" restarts it (WhatsApp idiom).
        if (viewer.segmentProgress > 0.25 || viewer.currentIndex === 0) {
            viewer.elapsedMs = 0;
        } else {
            viewer.currentIndex -= 1;
            viewer.elapsedMs = 0;
            viewer.markCurrentSegmentSeen();
        }
    }

    // T53: advance once the elapsed clock crosses the segment's
    // effective duration (real video length for video segments).
    function advanceIfElapsed() {
        if (viewer.items.length === 0 || viewer.current === null)
            return;
        if (viewer.elapsedMs >= viewer.effectiveDurationMs)
            viewer.nextSegment();
    }

    // T53: mark-seen per segment (Task 40), not per sender.
    function markCurrentSegmentSeen() {
        if (!viewer.current || !viewer.statusModel || typeof viewer.statusModel.markSeenSegment !== "function")
            return;
        viewer.statusModel.markSeenSegment(viewer.current.statusId ?? "");
    }

    function argbColor(argb) {
        const hex = (argb >>> 0).toString(16).padStart(8, "0");
        return "#" + hex;
    }

    readonly property bool textBgVisible: viewer.current !== null && viewer.current.kind === "text" && (viewer.current.backgroundArgb ?? 0) !== 0

    // T53: private quoted reply to the current sender (never own
    // segments, never broadcast lists — the invokable refuses those).
    function sendReply() {
        if (!viewer.current || viewer.current.isOwn)
            return;
        const field = replyField;
        const text = field.text.trim();
        if (text === "" || !viewer.statusModel || typeof viewer.statusModel.sendStatusReply !== "function")
            return;
        const ok = viewer.statusModel.sendStatusReply(viewer.current.senderJid ?? "", viewer.current.statusId ?? "", text);
        if (ok !== false)
            field.text = "";
    }

    function revokeCurrentSegment() {
        if (!viewer.current || !viewer.current.isOwn)
            return;
        if (viewer.statusModel && typeof viewer.statusModel.revoke === "function")
            viewer.statusModel.revoke(viewer.current.statusId ?? "");
        viewer.close();
    }

    function close() {
        tickTimer.stop();
        viewer.finished();
    }

    function markSeenOnce() {
        viewer.markCurrentSegmentSeen();
    }

    function timeLabel(tsMs) {
        if (!(tsMs > 0))
            return "";
        const day = new Date(tsMs);
        const now = new Date();
        const sameDay = day.getFullYear() === now.getFullYear() && day.getMonth() === now.getMonth() && day.getDate() === now.getDate();
        return sameDay ? Qt.formatTime(day, Qt.LocaleShortFormat) : Qt.formatDate(day, Qt.LocaleShortDate);
    }

    Timer {
        id: tickTimer

        interval: 50
        repeat: true
        running: viewer.visible && !viewer.held && viewer.items.length > 0
        onTriggered: {
            viewer.elapsedMs += interval;
            viewer.advanceIfElapsed();
        }
    }

    Component.onCompleted: {
        viewer.startAtUnseen();
        viewer.forceActiveFocus();
    }

    Keys.onEscapePressed: (event) => {
        viewer.close();
        event.accepted = true;
    }
    Keys.onLeftPressed: viewer.prevSegment()
    Keys.onRightPressed: viewer.nextSegment()

    Rectangle {
        anchors.fill: parent
        color: Kirigami.Theme.alternateBackgroundColor
    }

    // Tap zones: press pauses (hold), a quick tap navigates by third.
    // Declared before the header overlay so header buttons stay clickable.
    MouseArea {
        id: tapZone

        property double pressX: 0
        property double pressMs: 0

        anchors.fill: parent
        onPressed: (mouse) => {
            pressX = mouse.x;
            pressMs = Date.now();
            viewer.held = true;
        }
        onReleased: (mouse) => {
            viewer.held = false;
            if (Date.now() - pressMs < 250) {
                if (mouse.x < width / 3)
                    viewer.prevSegment();
                else if (mouse.x > width * 2 / 3)
                    viewer.nextSegment();
            }
        }
        onCanceled: viewer.held = false
    }

    // Segment content.
    Item {
        anchors.fill: parent
        anchors.topMargin: Kirigami.Units.gridUnit * 4
        anchors.bottomMargin: Kirigami.Units.gridUnit * 3
        visible: viewer.current !== null

        Image {
            anchors.fill: parent
            anchors.margins: Kirigami.Units.largeSpacing * 2
            asynchronous: true
            cache: false
            fillMode: Image.PreserveAspectFit
            retainWhileLoading: true
            source: viewer.current && viewer.current.kind === "image" ? (viewer.current.mediaUrl ?? "") : ""
            visible: source !== ""
        }

        Multimedia.VideoOutput {
            id: videoOut
            anchors.fill: parent
            anchors.margins: Kirigami.Units.largeSpacing * 2
            fillMode: Multimedia.VideoOutput.PreserveAspectFit
            visible: viewer.current !== null && viewer.current.kind === "video"
        }

        // T53: text-status protocol background canvas.
        Rectangle {
            objectName: "textStatusBackground"
            anchors.fill: parent
            anchors.margins: Kirigami.Units.largeSpacing * 2
            radius: Kirigami.Units.largeSpacing
            visible: viewer.textBgVisible
            color: viewer.argbColor(viewer.current ? (viewer.current.backgroundArgb ?? 0) : 0)
        }

        Kirigami.Icon {
            anchors.centerIn: parent
            width: Kirigami.Units.iconSizes.huge
            height: Kirigami.Units.iconSizes.huge
            source: viewer.current && viewer.current.kind === "video" ? "video-symbolic" : "image-x-generic"
            visible: viewer.current !== null && viewer.current.kind !== "text" && (viewer.current.mediaUrl ?? "") === ""
        }

        Kirigami.Heading {
            anchors.centerIn: parent
            width: Math.min(parent.width - Kirigami.Units.largeSpacing * 4, Kirigami.Units.gridUnit * 30)
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            level: viewer.current && (viewer.current.font ?? 0) !== 0 ? 1 : 2
            color: viewer.textBgVisible ? Qt.rgba(1, 1, 1, 1) : Kirigami.Theme.textColor
            text: viewer.current && viewer.current.kind === "text" ? (viewer.current.body ?? "") : ""
            visible: text !== ""
        }
    }

    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: Math.min(parent.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 24)
        icon.name: "news-subscribe"
        text: i18nc("@info", "No status updates")
        visible: viewer.current === null
    }

    // Top overlay: segment pills + sender header + close.
    ColumnLayout {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            Repeater {
                Layout.fillWidth: true
                model: viewer.items

                delegate: QQC2.ProgressBar {
                    id: segmentBar

                    required property var modelData
                    required property int index

                    Layout.fillWidth: true
                    from: 0
                    to: 1
                    value: index < viewer.currentIndex ? 1 : index > viewer.currentIndex ? 0 : viewer.segmentProgress
                    Accessible.name: i18nc("@info:accessibility", "Status %1 of %2", index + 1, viewer.items.length)
                    background: Rectangle {
                        implicitHeight: Kirigami.Units.smallSpacing / 2
                        radius: height / 2
                        color: Kirigami.Theme.disabledTextColor
                        opacity: 0.45
                    }
                    contentItem: Rectangle {
                        implicitHeight: Kirigami.Units.smallSpacing / 2
                        radius: height / 2
                        color: Kirigami.Theme.backgroundColor
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            visible: viewer.current !== null

            Elements.Avatar {
                Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
                Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                avatarUrl: viewer.current ? (viewer.current.avatarUrl ?? "") : ""
                displayName: viewer.current ? (viewer.current.senderName ?? "") : ""
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0

                Kirigami.Heading {
                    Layout.fillWidth: true
                    level: 4
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    text: viewer.current ? viewer.current.senderName : ""
                }

                QQC2.Label {
                    font: Kirigami.Theme.smallFont
                    color: Kirigami.Theme.disabledTextColor
                    text: viewer.current ? viewer.timeLabel(viewer.current.tsMs ?? 0) : ""
                }
            }

            // T53: revoke any own segment from inside the viewer.
            QQC2.ToolButton {
                objectName: "revokeSegmentButton"
                icon.name: "edit-delete"
                display: QQC2.AbstractButton.IconOnly
                visible: viewer.current !== null && viewer.current.isOwn === true
                Accessible.name: i18nc("@info:accessibility", "Delete this status segment")
                QQC2.ToolTip.text: i18nc("@action:button", "Delete segment")
                QQC2.ToolTip.visible: hovered
                onClicked: viewer.revokeCurrentSegment()
            }

            QQC2.ToolButton {
                icon.name: "dialog-close"
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Close status viewer")
                QQC2.ToolTip.text: i18nc("@action:button", "Close")
                QQC2.ToolTip.visible: hovered
                onClicked: viewer.close()
            }
        }
    }

    // T53: private reply bar for other people's segments.
    RowLayout {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing
        visible: viewer.current !== null && viewer.current.isOwn !== true
        z: 6

        QQC2.TextField {
            id: replyField
            objectName: "statusReplyField"
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "Reply privately…")
            Accessible.name: i18nc("@info:accessibility", "Reply to this status")
            onAccepted: viewer.sendReply()
        }

        QQC2.ToolButton {
            objectName: "statusReplyButton"
            icon.name: "mail-reply-sender"
            text: i18nc("@action:button", "Send reply")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@info:accessibility", "Send private reply")
            enabled: replyField.text.trim() !== ""
            onClicked: viewer.sendReply()
        }
    }

    // Caption under media segments (the status body), MediaViewer idiom.
    QQC2.Label {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Kirigami.Units.gridUnit * 3.5
        anchors.leftMargin: Kirigami.Units.largeSpacing
        anchors.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        color: Kirigami.Theme.textColor
        visible: viewer.current !== null && viewer.current.kind !== "text" && (viewer.current.body ?? "") !== ""
        text: viewer.current ? (viewer.current.body ?? "") : ""
    }
}
