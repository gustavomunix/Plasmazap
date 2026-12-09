// SPDX-License-Identifier: GPL-3.0-or-later
// Full-screen media viewer (Kaidan MediaViewer structure, timeline
// scale): the cached picture or a video player over a dark backdrop,
// with close, download-state and "open externally" actions. The player
// only exists while a video URL is set, so an empty viewer stays quiet.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import QtMultimedia as Multimedia
import org.kde.kirigami as Kirigami

Item {
    id: viewer

    // Exactly one of these is set by the caller.
    property string imageUrl: ""
    property string videoUrl: ""
    property string caption: ""

    signal closed()

    visible: false

    Accessible.name: i18nc("@info:accessibility", "Media viewer")

    // Escape closes the viewer (M-I22, StoryViewer pattern): focus is
    // forced on open so keys land here instead of reaching the shell's
    // Esc-to-close-chat shortcut while the viewer is up.
    Component.onCompleted: {
        if (viewer.visible)
            viewer.forceActiveFocus();
    }

    onVisibleChanged: {
        if (viewer.visible)
            viewer.forceActiveFocus();
    }

    Keys.onEscapePressed: (event) => {
        viewer.closed();
        event.accepted = true;
    }

    // Scrim and caption use theme roles only: `backgroundColor` adapts to
    // Breeze light and dark instead of a hardcoded black/white pair.
    Rectangle {
        anchors.fill: parent
        color: Kirigami.Theme.backgroundColor
        opacity: 0.92
    }

    MouseArea {
        anchors.fill: parent
        onClicked: viewer.closed()
    }

    Loader {
        anchors.fill: parent
        active: viewer.videoUrl !== ""
        sourceComponent: Item {
            Multimedia.MediaPlayer {
                id: videoPlayer
                source: viewer.videoUrl
                videoOutput: output
                audioOutput: Multimedia.AudioOutput {}
                autoPlay: true
            }
            Multimedia.VideoOutput {
                id: output
                anchors.fill: parent
                fillMode: Multimedia.VideoOutput.PreserveAspectFit
            }
            Component.onDestruction: videoPlayer.stop()
        }
    }

    Image {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing * 2
        asynchronous: true
        cache: false
        fillMode: Image.PreserveAspectFit
        retainWhileLoading: true
        source: viewer.imageUrl
        visible: viewer.imageUrl !== "" && viewer.videoUrl === ""
    }

    QQC2.Label {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        color: Kirigami.Theme.textColor
        visible: viewer.caption !== ""
        text: viewer.caption
        background: Rectangle {
            radius: Kirigami.Units.smallSpacing
            color: Kirigami.Theme.backgroundColor
            opacity: 0.85
            border.color: Kirigami.Theme.disabledTextColor
        }
    }

    RowLayout {
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing

        QQC2.ToolButton {
            icon.name: "view-fullscreen"
            text: i18nc("@action:button", "Open externally")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Open in an external application")
            enabled: viewer.imageUrl !== "" || viewer.videoUrl !== ""
            onClicked: Qt.openUrlExternally(viewer.videoUrl !== "" ? viewer.videoUrl : viewer.imageUrl)
        }

        QQC2.ToolButton {
            icon.name: "dialog-close"
            text: i18nc("@action:button", "Close viewer")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@action:button", "Close media viewer")
            onClicked: viewer.closed()
        }
    }
}
