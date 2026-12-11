// SPDX-License-Identifier: GPL-3.0-or-later
// Full-screen media viewer (T51, Kaidan MediaViewer structure):
// gallery prev/next with counter + author/date + scrollable
// caption, save-to-Downloads (bridge safe-name copy), video
// controls (play/pause/seek/mute/fullscreen), wheel/pinch zoom
// 1..4 over a fixed-dark scrim. View-once opens single-shot via
// openSingle and is consumed on close — never gallery-persisted.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import QtMultimedia as Multimedia
import org.kde.kirigami as Kirigami

Item {
    id: viewer

    // Legacy single-item surface (kept for existing callers/tests).
    property string imageUrl: ""
    property string videoUrl: ""
    property string caption: ""

    // T51 gallery: [{msgId, kind, mediaUrl|url, caption, senderName, tsMs}]
    // (`url` accepted as the mediaUrl alias the probes use).
    property var galleryItems: []
    property int currentIndex: -1
    readonly property var currentItem: viewer.currentIndex >= 0 && viewer.currentIndex < viewer.galleryItems.length ? viewer.galleryItems[viewer.currentIndex] : null
    readonly property string currentUrl: viewer.currentItem !== null
        ? (viewer.currentItem.url ?? viewer.currentItem.mediaUrl ?? "")
        : (viewer.videoUrl !== "" ? viewer.videoUrl : viewer.imageUrl)
    readonly property string currentKind: viewer.currentItem !== null
        ? (viewer.currentItem.kind ?? "")
        : (viewer.videoUrl !== "" ? "video" : "image")
    readonly property bool isVideo: viewer.currentKind === "video"
    readonly property string currentCaption: viewer.currentItem !== null
        ? (viewer.currentItem.caption ?? "")
        : viewer.caption

    property string viewOnceMsgId: ""
    property string saveStatusText: ""
    property real zoomScale: 1
    property bool _muted: false

    signal closed()
    signal saveRequested(string url)
    signal viewOnceClosed(string msgId)

    visible: false

    Accessible.name: i18nc("@info:accessibility", "Media viewer")

    function resetViewState() {
        viewer.zoomScale = 1;
        mediaFlick.contentX = 0;
        mediaFlick.contentY = 0;
        viewer.saveStatusText = "";
    }

    function openGallery(items, index) {
        viewer.galleryItems = items || [];
        viewer.viewOnceMsgId = "";
        viewer.currentIndex = Math.max(0, Math.min(index || 0, Math.max(0, viewer.galleryItems.length - 1)));
        viewer.resetViewState();
        viewer.visible = true;
        viewer.forceActiveFocus();
    }

    function openSingle(url, kind, captionText, msgId) {
        viewer.galleryItems = [];
        viewer.currentIndex = -1;
        viewer.imageUrl = kind === "video" ? "" : url;
        viewer.videoUrl = kind === "video" ? url : "";
        viewer.caption = captionText ?? "";
        viewer.viewOnceMsgId = msgId ?? "";
        viewer.resetViewState();
        viewer.visible = true;
        viewer.forceActiveFocus();
    }

    function closeViewer() {
        const voId = viewer.viewOnceMsgId;
        viewer.viewOnceMsgId = "";
        viewer.visible = false;
        if (voId !== "")
            viewer.viewOnceClosed(voId);
        viewer.closed();
    }

    function nextItem() {
        if (viewer.currentIndex >= 0 && viewer.currentIndex < viewer.galleryItems.length - 1) {
            viewer.currentIndex++;
            viewer.resetViewState();
        }
    }

    function prevItem() {
        if (viewer.currentIndex > 0) {
            viewer.currentIndex--;
            viewer.resetViewState();
        }
    }

    function setZoom(scale) {
        viewer.zoomScale = Math.max(1, Math.min(4, scale));
        if (viewer.zoomScale === 1) {
            mediaFlick.contentX = 0;
            mediaFlick.contentY = 0;
        }
    }

    function formatMs(ms) {
        const total = Math.max(0, Math.floor((ms || 0) / 1000));
        return Math.floor(total / 60) + ":" + String(total % 60).padStart(2, "0");
    }

    function authorDateText() {
        if (!viewer.currentItem)
            return "";
        const name = viewer.currentItem.senderName ?? "";
        const tsMs = viewer.currentItem.tsMs ?? 0;
        const when = tsMs > 0 ? Qt.formatDateTime(new Date(tsMs), Qt.LocaleShortFormat) : "";
        return [name, when].filter(t => t !== "").join(" · ");
    }

    // Escape closes the viewer (M-I22, StoryViewer pattern): focus is
    // forced on open so keys land here instead of reaching the shell's
    // Esc-to-close-chat shortcut while the viewer is up.
    onVisibleChanged: {
        if (viewer.visible)
            viewer.forceActiveFocus();
    }

    Keys.onEscapePressed: (event) => {
        viewer.closeViewer();
        event.accepted = true;
    }
    Keys.onLeftPressed: viewer.prevItem()
    Keys.onRightPressed: viewer.nextItem()

    // T51: scrim always dark, fixed (contrast proof lands T59).
    Rectangle {
        anchors.fill: parent
        color: Qt.rgba(0, 0, 0, 0.92)
    }

    MouseArea {
        anchors.fill: parent
        onClicked: viewer.closeViewer()
    }

    // Zoomed media stage: content sized by zoomScale, flick to pan.
    Flickable {
        id: mediaFlick
        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing
        contentWidth: width * viewer.zoomScale
        contentHeight: height * viewer.zoomScale
        boundsBehavior: Flickable.StopAtBounds
        clip: true

        Item {
            width: mediaFlick.contentWidth
            height: mediaFlick.contentHeight

            Image {
                anchors.fill: parent
                asynchronous: true
                cache: false
                fillMode: Image.PreserveAspectFit
                retainWhileLoading: true
                source: viewer.isVideo ? "" : viewer.currentUrl
                visible: !viewer.isVideo
            }

            Multimedia.VideoOutput {
                id: videoOut
                anchors.fill: parent
                fillMode: Multimedia.VideoOutput.PreserveAspectFit
                visible: viewer.isVideo
            }
        }
    }

    Multimedia.MediaPlayer {
        id: videoPlayer
        source: viewer.visible && viewer.isVideo ? viewer.currentUrl : ""
        videoOutput: videoOut
        audioOutput: Multimedia.AudioOutput {
            muted: viewer._muted
        }
        autoPlay: viewer.visible && viewer.isVideo
    }

    // Wheel zoom (flick pan stays with the Flickable above).
    MouseArea {
        anchors.fill: parent
        z: 4
        acceptedButtons: Qt.NoButton
        onWheel: (wheel) => {
            viewer.setZoom(viewer.zoomScale * (wheel.angleDelta.y > 0 ? 1.12 : 0.89));
            wheel.accepted = true;
        }
    }

    // NOTE(T51): PinchHandler's pinchUpdated signal handler does not
    // compile against the pinned Qt 6.12 QML types (verified in the
    // dev shell), so zoom ships wheel-driven (1..4) + reset button;
    // pinch can land when the handler exists.

    // Prev/next gallery edges.
    QQC2.ToolButton {
        objectName: "prevItemButton"
        anchors.left: parent.left
        anchors.leftMargin: Kirigami.Units.largeSpacing
        anchors.verticalCenter: parent.verticalCenter
        z: 6
        icon.name: "go-previous"
        text: i18nc("@action:button", "Previous media")
        display: QQC2.AbstractButton.IconOnly
        Accessible.name: i18nc("@info:accessibility", "Previous media")
        visible: viewer.galleryItems.length > 1 && viewer.currentIndex > 0
        onClicked: viewer.prevItem()
    }

    QQC2.ToolButton {
        objectName: "nextItemButton"
        anchors.right: parent.right
        anchors.rightMargin: Kirigami.Units.largeSpacing
        anchors.verticalCenter: parent.verticalCenter
        z: 6
        icon.name: "go-next"
        text: i18nc("@action:button", "Next media")
        display: QQC2.AbstractButton.IconOnly
        Accessible.name: i18nc("@info:accessibility", "Next media")
        visible: viewer.galleryItems.length > 1 && viewer.currentIndex < viewer.galleryItems.length - 1
        onClicked: viewer.nextItem()
    }

    // Bottom chrome: counter, author/date, scrollable caption,
    // save status, zoom reset and (for video) transport controls.
    ColumnLayout {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing
        z: 6

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                objectName: "mediaCounter"
                visible: viewer.currentItem !== null
                text: viewer.currentItem !== null ? (viewer.currentIndex + 1) + " / " + viewer.galleryItems.length : ""
                color: Kirigami.Theme.textColor
                Accessible.name: i18nc("@info:accessibility", "Media position in gallery")
            }

            QQC2.Label {
                objectName: "mediaAuthor"
                Layout.fillWidth: true
                elide: Text.ElideRight
                visible: viewer.authorDateText() !== ""
                text: viewer.authorDateText()
                color: Kirigami.Theme.disabledTextColor
                font: Kirigami.Theme.smallFont
                Accessible.name: i18nc("@info:accessibility", "Media author and date")
            }

            QQC2.Label {
                objectName: "saveStatusLabel"
                visible: viewer.saveStatusText !== ""
                text: viewer.saveStatusText
                color: Kirigami.Theme.positiveTextColor
                font: Kirigami.Theme.smallFont
            }

            QQC2.ToolButton {
                objectName: "zoomResetButton"
                visible: viewer.zoomScale > 1
                icon.name: "zoom-out"
                text: i18nc("@action:button", "Reset zoom")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Reset zoom to fit")
                onClicked: viewer.setZoom(1)
            }
        }

        Flickable {
            objectName: "captionScroll"
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(captionLabel.implicitHeight, Kirigami.Units.gridUnit * 4)
            visible: viewer.currentCaption !== ""
            contentHeight: captionLabel.implicitHeight
            boundsBehavior: Flickable.StopAtBounds

            QQC2.Label {
                id: captionLabel
                width: parent.width
                wrapMode: Text.Wrap
                text: viewer.currentCaption
                color: Kirigami.Theme.textColor
                background: Rectangle {
                    radius: Kirigami.Units.smallSpacing
                    color: Kirigami.Theme.backgroundColor
                    opacity: 0.85
                    border.color: Kirigami.Theme.disabledTextColor
                }
            }
        }

        RowLayout {
            objectName: "videoControls"
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: viewer.isVideo

            QQC2.ToolButton {
                id: playPauseButton
                objectName: "playPauseButton"
                icon.name: videoPlayer.playbackState === Multimedia.MediaPlayer.PlayingState ? "media-playback-pause" : "media-playback-start"
                text: i18nc("@action:button", "Play or pause video")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Play or pause video")
                onClicked: videoPlayer.playbackState === Multimedia.MediaPlayer.PlayingState ? videoPlayer.pause() : videoPlayer.play()
            }

            QQC2.Label {
                text: viewer.formatMs(videoPlayer.position)
                color: Kirigami.Theme.textColor
                font: Kirigami.Theme.smallFont
            }

            QQC2.Slider {
                objectName: "seekSlider"
                Layout.fillWidth: true
                from: 0
                to: Math.max(1, videoPlayer.duration)
                value: videoPlayer.position
                Accessible.name: i18nc("@info:accessibility", "Seek video position")
                onMoved: videoPlayer.seek(Math.round(value))
            }

            QQC2.Label {
                text: viewer.formatMs(videoPlayer.duration)
                color: Kirigami.Theme.textColor
                font: Kirigami.Theme.smallFont
            }

            QQC2.ToolButton {
                objectName: "muteButton"
                icon.name: viewer._muted ? "audio-volume-muted" : "audio-volume-high"
                text: i18nc("@action:button", "Mute or unmute video")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Mute or unmute video")
                onClicked: viewer._muted = !viewer._muted
            }

            QQC2.ToolButton {
                objectName: "fullscreenButton"
                icon.name: "view-fullscreen"
                text: i18nc("@action:button", "Fullscreen video")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "Toggle fullscreen video")
                onClicked: {
                    try {
                        const w = viewer.Window.window;
                        if (w)
                            w.visibility === Window.FullScreen ? w.showNormal() : w.showFullScreen();
                    } catch (e) {}
                }
            }
        }
    }

    RowLayout {
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing
        z: 6

        QQC2.ToolButton {
            objectName: "saveMediaButton"
            icon.name: "document-save"
            text: i18nc("@action:button", "Save to Downloads")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Save media to Downloads folder")
            enabled: viewer.currentUrl.indexOf("file://") === 0
            onClicked: viewer.saveRequested(viewer.currentUrl)
        }

        QQC2.ToolButton {
            icon.name: "view-fullscreen"
            text: i18nc("@action:button", "Open externally")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Open in an external application")
            enabled: viewer.currentUrl !== ""
            onClicked: Qt.openUrlExternally(viewer.currentUrl)
        }

        QQC2.ToolButton {
            icon.name: "dialog-close"
            text: i18nc("@action:button", "Close viewer")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Close media viewer")
            onClicked: viewer.closeViewer()
        }
    }
}
