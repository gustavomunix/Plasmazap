// SPDX-License-Identifier: GPL-3.0-or-later
// Image bubble (Kaidan RoundedImage structure): rounded thumbnail that
// fills while cached, a download affordance while remote, and a progress
// bar while the Task 11 transfer runs. Tap opens the media viewer.
import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Item {
    id: root

    // `file://` local copy ("" until `MediaReady`) and `data:` thumbnail.
    property string mediaUrl: ""
    property string thumbnail: ""
    // In-flight transfer percent, -1 when nothing is tracked.
    property int mediaProgress: -1
    // Caption (the message body) shown under the picture.
    property string caption: ""
    // Animated-media flag (GIF/sticker meta): AnimatedImage with
    // tap-to-play/pause (T47, no eternal autoplay).
    property bool animated: false
    // Transfer state ("failed"/"expired" -> retry affordance).
    property string mediaState: ""
    readonly property bool _failed: root.mediaState === "failed" || root.mediaState === "expired"
    property bool gifPlaying: false

    function toggleGif() {
        if (root.animated)
            root.gifPlaying = !root.gifPlaying;
    }

    signal downloadRequested()
    signal openRequested()

    readonly property string effectiveSource: root.mediaUrl !== "" ? root.mediaUrl : root.thumbnail
    readonly property bool cached: root.mediaUrl !== ""
    readonly property bool busy: !root.cached && root.mediaProgress >= 0

    implicitWidth: Kirigami.Units.gridUnit * 12
    implicitHeight: content.implicitHeight

    Accessible.name: root.caption !== "" ? i18nc("@info:accessibility", "Photo: %1", root.caption) : i18nc("@info:accessibility", "Photo")

    ColumnLayout {
        id: content
        anchors.left: parent.left
        anchors.right: parent.right
        spacing: Kirigami.Units.smallSpacing

        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 9

            AnimatedImage {
                id: picture
                playing: root.animated ? root.gifPlaying : true
                anchors.fill: parent
                asynchronous: true
                cache: false
                fillMode: Image.PreserveAspectCrop
                retainWhileLoading: true
                source: root.effectiveSource
                sourceSize.width: width
                sourceSize.height: height
                visible: root.effectiveSource !== ""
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

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    enabled: root.cached
                    onClicked: {
                        if (root.animated)
                            root.toggleGif();
                        else
                            root.openRequested();
                    }
                }
            }

            // Remote file: icon plus a download affordance (Kaidan
            // transfer-button idiom, themed surface only).
            Rectangle {
                anchors.fill: parent
                radius: Kirigami.Units.smallSpacing
                color: Kirigami.Theme.alternateBackgroundColor
                visible: !root.cached && root.effectiveSource === ""

                Kirigami.Icon {
                    anchors.centerIn: parent
                    width: Kirigami.Units.iconSizes.large
                    height: Kirigami.Units.iconSizes.large
                    source: "image-x-generic"
                }
            }

            QQC2.ToolButton {
                objectName: root._failed ? "mediaRetryButton" : "mediaDownloadButton"
                anchors.centerIn: parent
                icon.name: root._failed ? "view-refresh" : "download"
                text: root._failed ? i18nc("@action:button", "Retry download") : i18nc("@action:button", "Download photo")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Download photo")
                visible: !root.cached && !root.busy
                background: Rectangle {
                    radius: width / 2
                    color: Kirigami.Theme.backgroundColor
                    border.color: Kirigami.Theme.disabledTextColor
                }
                onClicked: root.downloadRequested()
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
