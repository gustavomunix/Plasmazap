// SPDX-License-Identifier: GPL-3.0-or-later
// Per-chat shared-media grid (T54): thumbnails from the bridge
// chatMedia gallery; tapping opens the full MediaViewer overlay.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../chat" as Chat

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Media")

    property string chatJid: ""
    property var mediaItems: []

    MessageModel {
        id: mediaModel
        objectName: "mediaGridModel"
    }

    function reload() {
        page.mediaItems = [];
        if (page.chatJid === "" || typeof mediaModel.chatMedia !== "function")
            return;
        try {
            page.mediaItems = JSON.parse(mediaModel.chatMedia(page.chatJid) || "[]");
        } catch (e) {
            page.mediaItems = [];
        }
    }

    onChatJidChanged: page.reload()
    Component.onCompleted: page.reload()

    ColumnLayout {
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            visible: page.mediaItems.length === 0
            icon.name: "folder-pictures"
            text: i18nc("@info", "No media in this chat yet")
            explanation: i18nc("@info", "Links and documents shared in this chat appear here too.")
        }

        GridView {
            id: gridView
            objectName: "mediaGridView"
            Layout.fillWidth: true
            Layout.preferredHeight: visible ? Kirigami.Units.gridUnit * 20 : 0
            visible: page.mediaItems.length > 0
            cellWidth: Kirigami.Units.gridUnit * 6
            cellHeight: Kirigami.Units.gridUnit * 6
            clip: true
            model: page.mediaItems

            delegate: Item {
                id: gridItem
                objectName: "mediaGridItem"
                required property var modelData
                required property int index
                width: gridView.cellWidth
                height: gridView.cellHeight

                Image {
                    anchors.fill: parent
                    anchors.margins: Kirigami.Units.smallSpacing
                    fillMode: Image.PreserveAspectCrop
                    asynchronous: true
                    source: (modelData.kind === "image" || modelData.kind === "sticker") ? (modelData.mediaUrl ?? "") : ""
                    visible: source !== ""
                }

                Kirigami.Icon {
                    anchors.centerIn: parent
                    width: Kirigami.Units.iconSizes.large
                    height: Kirigami.Units.iconSizes.large
                    source: modelData.kind === "video" ? "video-x-generic" : "folder-pictures"
                    visible: modelData.kind !== "image" && modelData.kind !== "sticker"
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    Accessible.name: i18nc("@info:accessibility", "Open media item")
                    onClicked: mediaViewer.openGallery(page.mediaItems, gridItem.index)
                }
            }
        }
    }

    Chat.MediaViewer {
        id: mediaViewer
        objectName: "mediaViewer"
        anchors.fill: parent
        z: 10
        onClosed: visible = false
    }
}
