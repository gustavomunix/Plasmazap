// SPDX-License-Identifier: GPL-3.0-or-later
// Video bubble (Kaidan image-with-play-button structure): poster
// thumbnail with a play affordance and the clip length; tap opens the
// media viewer player. Download and progress mirror ImageContent.
import QtQuick
import QtQuick.Effects
import QtMultimedia as Multimedia
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Item {
    id: root

    property string mediaUrl: ""
    property string thumbnail: ""
    property int mediaProgress: -1
    // Clip length in seconds from the index (0 when unknown).
    property int mediaDuration: 0
    property string caption: ""

    signal downloadRequested()
    signal openRequested()
    // Transfer state ("failed"/"expired" -> retry affordance).
    property string mediaState: ""

    // T47 inline playback state (poster until first play).
    property bool inlinePlaying: false
    readonly property bool _failed: root.mediaState === "failed" || root.mediaState === "expired"
    readonly property bool _playerError: playerLoader.item !== null && playerLoader.item.error !== Multimedia.MediaPlayer.NoError

    function toggleInline() {
        if (!root.cached)
            return;
        root.inlinePlaying = !root.inlinePlaying;
        if (playerLoader.item !== null) {
            if (root.inlinePlaying)
                playerLoader.item.play();
            else
                playerLoader.item.pause();
        }
    }

    function retryInline() {
        root.inlinePlaying = false;
        if (playerLoader.item !== null) {
            playerLoader.item.stop();
            playerLoader.item.source = root.mediaUrl;
        }
    }

    readonly property string posterSource: root.thumbnail !== "" ? root.thumbnail : root.mediaUrl
    readonly property bool cached: root.mediaUrl !== ""
    readonly property bool busy: !root.cached && root.mediaProgress >= 0

    function prettyDuration(totalSecs) {
        const total = Math.max(0, Math.floor(totalSecs));
        const m = Math.floor(total / 60);
        const s = total % 60;
        return m + ":" + (s < 10 ? "0" + s : s);
    }

    implicitWidth: Kirigami.Units.gridUnit * 12
    implicitHeight: content.implicitHeight

    Accessible.name: root.caption !== "" ? i18nc("@info:accessibility", "Video: %1", root.caption) : i18nc("@info:accessibility", "Video")

    ColumnLayout {
        id: content
        anchors.left: parent.left
        anchors.right: parent.right
        spacing: Kirigami.Units.smallSpacing

        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 9

            Loader {
                id: playerLoader
                anchors.fill: parent
                active: root.cached && root.inlinePlaying
                sourceComponent: Multimedia.MediaPlayer {
                    id: inlinePlayer
                    source: root.mediaUrl
                    videoOutput: inlineVideo
                    audioOutput: Multimedia.AudioOutput {}
                    onErrorChanged: root.inlinePlaying = root.inlinePlaying && error === Multimedia.MediaPlayer.NoError
                }
            }
            Multimedia.VideoOutput {
                id: inlineVideo
                anchors.fill: parent
                visible: root.inlinePlaying && root.cached
            }

            Image {
                anchors.fill: parent
                asynchronous: true
                cache: false
                fillMode: Image.PreserveAspectCrop
                retainWhileLoading: true
                visible: !root.inlinePlaying && root.posterSource !== ""
                source: root.posterSource
                sourceSize.width: width
                sourceSize.height: height
                layer {
                    enabled: GraphicsInfo.api !== GraphicsInfo.Software
                    effect: MultiEffect {
                        maskEnabled: true
                        maskSource: roundMask
                        maskThresholdMin: 0.5
                        maskSpreadAtMin: 1
                        autoPaddingEnabled: false
                    }
                }

                Rectangle {
                    id: roundMask
                    width: parent.width
                    height: parent.height
                    layer.enabled: true
                    visible: false
                    radius: Kirigami.Units.smallSpacing
                    color: "black"
                }
            }

            Rectangle {
                anchors.fill: parent
                radius: Kirigami.Units.smallSpacing
                color: Kirigami.Theme.alternateBackgroundColor
                visible: root.posterSource === ""

                Kirigami.Icon {
                    anchors.centerIn: parent
                    width: Kirigami.Units.iconSizes.large
                    height: Kirigami.Units.iconSizes.large
                    source: "video-symbolic"
                }
            }

            // Dim the poster behind the controls (themed overlay only).
            Rectangle {
                anchors.fill: parent
                radius: Kirigami.Units.smallSpacing
                color: Kirigami.Theme.backgroundColor
                opacity: 0.35
                visible: (root.cached || root.posterSource !== "") && !root.busy
            }

            QQC2.ToolButton {
                objectName: root._failed && !root.cached ? "mediaRetryButton" : "videoPlayButton"
                anchors.centerIn: parent
                icon.name: root._failed && !root.cached ? "view-refresh" : (root.inlinePlaying ? "media-playback-pause" : (root.cached || root.posterSource !== "" ? "media-playback-start" : "download"))
                text: root._failed && !root.cached ? i18nc("@action:button", "Retry download") : (root.inlinePlaying ? i18nc("@action:button", "Pause video") : (root.cached || root.posterSource !== "" ? i18nc("@action:button", "Play video") : i18nc("@action:button", "Download video")))
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: text
                visible: !root.busy && !root._playerError
                background: Rectangle {
                    radius: width / 2
                    color: Kirigami.Theme.backgroundColor
                    border.color: Kirigami.Theme.disabledTextColor
                }
                onClicked: {
                    if (root.cached)
                        root.toggleInline();
                    else
                        root.downloadRequested();
                }
            }

            // T47 inline error + retry.
            ColumnLayout {
                anchors.centerIn: parent
                spacing: Kirigami.Units.smallSpacing
                visible: root._playerError

                Kirigami.Icon {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.preferredWidth: Kirigami.Units.iconSizes.large
                    Layout.preferredHeight: Kirigami.Units.iconSizes.large
                    source: "dialog-error"
                }
                QQC2.Label {
                    Layout.alignment: Qt.AlignHCenter
                    text: i18nc("@info", "Couldn't play this video")
                }
                QQC2.Button {
                    objectName: "videoRetryButton"
                    Layout.alignment: Qt.AlignHCenter
                    icon.name: "view-refresh"
                    text: i18nc("@action:button", "Retry")
                    Accessible.name: i18nc("@action:button", "Retry playing video")
                    onClicked: root.retryInline()
                }
            }

            // Fullscreen/viewer affordance, separate from inline play.
            QQC2.ToolButton {
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Kirigami.Units.smallSpacing
                icon.name: "view-fullscreen"
                text: i18nc("@action:button", "Open video viewer")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: text
                visible: root.cached && !root.busy
                background: Rectangle {
                    radius: width / 2
                    color: Kirigami.Theme.backgroundColor
                    border.color: Kirigami.Theme.disabledTextColor
                }
                onClicked: root.openRequested()
            }

            QQC2.Label {
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: Kirigami.Units.smallSpacing
                visible: root.mediaDuration > 0 && !root.busy
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.backgroundColor
                text: root.prettyDuration(root.mediaDuration)
                background: Rectangle {
                    radius: Kirigami.Units.smallSpacing
                    color: Kirigami.Theme.textColor
                    opacity: 0.7
                }
            }

            QQC2.ProgressBar {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: Kirigami.Units.smallSpacing
                from: 0
                to: 100
                value: root.mediaProgress
                visible: root.busy
                Accessible.name: i18nc("@info:accessibility", "Download progress: %1 percent", root.mediaProgress)
            }
        }

        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            visible: root.caption !== ""
            text: root.caption
        }
    }
}
