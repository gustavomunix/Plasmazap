// SPDX-License-Identifier: GPL-3.0-or-later
// Sticker bubble: the webp render at sticker size, or a download
// affordance while the pack art is still remote. Tap opens the viewer.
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

    signal downloadRequested()
    signal openRequested()

    readonly property string effectiveSource: root.mediaUrl !== "" ? root.mediaUrl : root.thumbnail
    readonly property bool cached: root.mediaUrl !== ""
    readonly property bool busy: !root.cached && root.mediaProgress >= 0

    implicitWidth: Kirigami.Units.gridUnit * 5
    implicitHeight: Kirigami.Units.gridUnit * 5

    Accessible.name: i18nc("@info:accessibility", "Sticker")

    Image {
        anchors.fill: parent
        asynchronous: true
        cache: false
        fillMode: Image.PreserveAspectFit
        retainWhileLoading: true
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
