// SPDX-License-Identifier: GPL-3.0-or-later
// Video bubble (Kaidan image-with-play-button structure): poster
// thumbnail with a play affordance and the clip length; tap opens the
// media viewer player. Download and progress mirror ImageContent.
import QtQuick
import QtQuick.Effects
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

            Image {
                anchors.fill: parent
                asynchronous: true
                cache: false
                fillMode: Image.PreserveAspectCrop
                retainWhileLoading: true
                source: root.posterSource
                sourceSize.width: width
                sourceSize.height: height
                visible: root.posterSource !== ""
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
                anchors.centerIn: parent
                icon.name: root.cached || root.posterSource !== "" ? "media-playback-start" : "download"
                text: root.cached || root.posterSource !== "" ? i18nc("@action:button", "Play video") : i18nc("@action:button", "Download video")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: text
                visible: !root.busy
                background: Rectangle {
                    radius: width / 2
                    color: Kirigami.Theme.backgroundColor
                    border.color: Kirigami.Theme.disabledTextColor
                }
                onClicked: {
                    if (root.cached)
                        root.openRequested();
                    else
                        root.downloadRequested();
                }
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
