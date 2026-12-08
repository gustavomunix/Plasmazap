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
    readonly property real segmentProgress: viewer.segmentDurationMs > 0 ? Math.min(1, viewer.elapsedMs / viewer.segmentDurationMs) : 0

    // Own chrome (segments + sender header): no global toolbar.
    globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None
    padding: 0
    title: current ? current.senderName : ""

    function startAtUnseen() {
        let idx = viewer.items.findIndex(it => !it.seen);
        viewer.currentIndex = idx >= 0 ? idx : 0;
        viewer.elapsedMs = 0;
    }

    function nextSegment() {
        if (viewer.currentIndex + 1 < viewer.items.length) {
            viewer.currentIndex += 1;
            viewer.elapsedMs = 0;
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
        }
    }

    function close() {
        tickTimer.stop();
        viewer.finished();
    }

    function markSeenOnce() {
        if (viewer.seenMarked || !viewer.current)
            return;
        viewer.seenMarked = true;
        if (viewer.statusModel && typeof viewer.statusModel.markSeen === "function")
            viewer.statusModel.markSeen(viewer.current.senderJid ?? "");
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
            if (viewer.elapsedMs >= viewer.segmentDurationMs)
                viewer.nextSegment();
        }
    }

    Component.onCompleted: {
        viewer.startAtUnseen();
        viewer.markSeenOnce();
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

        Loader {
            anchors.fill: parent
            anchors.margins: Kirigami.Units.largeSpacing * 2
            active: viewer.current !== null && viewer.current.kind === "video" && (viewer.current.mediaUrl ?? "") !== ""
            sourceComponent: Item {
                Multimedia.MediaPlayer {
                    id: videoPlayer

                    source: viewer.current ? viewer.current.mediaUrl : ""
                    videoOutput: output
                    autoPlay: true
                }
                // Press-and-hold pauses playback too, not only the
                // segment clock (MediaPlayer has no paused property in
                // Qt 6; drive play()/pause()).
                Connections {
                    target: viewer
                    function onHeldChanged() {
                        if (viewer.held)
                            videoPlayer.pause();
                        else
                            videoPlayer.play();
                    }
                }
                Multimedia.VideoOutput {
                    id: output

                    anchors.fill: parent
                    fillMode: Multimedia.VideoOutput.PreserveAspectFit
                }
                Component.onDestruction: videoPlayer.stop()
            }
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
            level: 2
            color: Kirigami.Theme.textColor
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

    // Caption under media segments (the status body), MediaViewer idiom.
    QQC2.Label {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        color: Kirigami.Theme.textColor
        visible: viewer.current !== null && viewer.current.kind !== "text" && (viewer.current.body ?? "") !== ""
        text: viewer.current ? (viewer.current.body ?? "") : ""
    }
}
