// SPDX-License-Identifier: GPL-3.0-or-later
// Sticker bubble (T46): the animated webp render at sticker size via
// AnimatedImage (pauses while uncached, offscreen-hidden, or when
// reduce-motion is on), or a download affordance while the pack art
// is still remote. Tap opens the viewer.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Item {
    id: root

    // `file://` local copy ("" until `MediaReady`) and `data:` thumbnail.
    property string mediaUrl: ""
    property string thumbnail: ""
    property int mediaProgress: -1
    // Sticker pack name (`richData.pack`), "" when unclassified.
    property string packName: ""
    // Pause animation (reduce-motion / battery): bound from
    // Kirigami.Settings on completion, overridable.
    property bool reduceMotion: false

    signal downloadRequested()
    signal openRequested()

    readonly property string effectiveSource: root.mediaUrl !== "" ? root.mediaUrl : root.thumbnail
    readonly property bool cached: root.mediaUrl !== ""
    readonly property bool busy: !root.cached && root.mediaProgress >= 0

    implicitWidth: Kirigami.Units.gridUnit * 5
    implicitHeight: Kirigami.Units.gridUnit * 5 + (root.packName !== "" ? Kirigami.Units.gridUnit * 1.2 : 0)

    Accessible.name: i18nc("@info:accessibility", "Sticker")

    Component.onCompleted: {
        try {
            if (Kirigami.Settings && Kirigami.Settings.reduceMotion !== undefined)
                root.reduceMotion = Kirigami.Settings.reduceMotion === true;
        } catch (e) {}
    }

    AnimatedImage {
        anchors.fill: parent
        asynchronous: true
        cache: false
        fillMode: Image.PreserveAspectFit
        retainWhileLoading: true
        playing: root.cached && !root.reduceMotion && root.visible
        source: root.effectiveSource
        sourceSize.width: width
        sourceSize.height: height
        visible: root.effectiveSource !== ""

        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            enabled: root.cached
            onClicked: root.openRequested()
        }
    }

    QQC2.Label {
        objectName: "stickerPack"
        anchors.bottom: parent.bottom
        anchors.horizontalCenter: parent.horizontalCenter
        visible: root.packName !== ""
        font: Kirigami.Theme.smallFont
        color: Kirigami.Theme.disabledTextColor
        text: root.packName
    }

    QQC2.ToolButton {
        anchors.centerIn: parent
        icon.name: "download"
        text: i18nc("@action:button", "Download sticker")
        display: QQC2.AbstractButton.IconOnly
        Accessible.name: i18nc("@action:button", "Download sticker")
        visible: !root.cached && !root.busy
        background: Rectangle {
            radius: width / 2
            color: Kirigami.Theme.alternateBackgroundColor
        }
        onClicked: root.downloadRequested()
    }

    QQC2.ProgressBar {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        from: 0
        to: 100
        value: root.mediaProgress
        visible: root.busy
        Accessible.name: i18nc("@info:accessibility", "Download progress: %1 percent", root.mediaProgress)
    }
}
