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
    // T56: kind filter + links tab data (chatLinks bridge).
    property string mediaFilter: "all"
    property var linkItems: []
    readonly property var filteredItems: mediaFilter === "all" ? mediaItems : mediaItems.filter(function(m) { return m.kind === mediaFilter; })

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
        page.linkItems = [];
        if (typeof mediaModel.chatLinks === "function") {
            try {
                page.linkItems = JSON.parse(mediaModel.chatLinks(page.chatJid, 100) || "[]");
            } catch (e) {
                page.linkItems = [];
            }
        }
    }

    function setMediaFilter(filter) {
        page.mediaFilter = filter;
    }

    onChatJidChanged: page.reload()
    Component.onCompleted: page.reload()

    ColumnLayout {
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: page.mediaItems.length > 0 || page.linkItems.length > 0

            QQC2.AbstractButton {
                text: i18nc("@action:button", "All media")
                opacity: page.mediaFilter === "all" ? 1 : 0.6
                onClicked: page.setMediaFilter("all")
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Images")
                opacity: page.mediaFilter === "image" ? 1 : 0.6
                onClicked: page.setMediaFilter("image")
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Videos")
                opacity: page.mediaFilter === "video" ? 1 : 0.6
                onClicked: page.setMediaFilter("video")
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Documents")
                opacity: page.mediaFilter === "document" ? 1 : 0.6
                onClicked: page.setMediaFilter("document")
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Links")
                opacity: page.mediaFilter === "links" ? 1 : 0.6
                onClicked: page.setMediaFilter("links")
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            visible: page.mediaFilter === "links"

            Kirigami.PlaceholderMessage {
                Layout.fillWidth: true
                visible: page.linkItems.length === 0
                icon.name: "insert-link"
                text: i18nc("@info", "No links in this chat yet")
            }

            Repeater {
                model: page.linkItems
                delegate: QQC2.ItemDelegate {
                    required property var modelData
                    Layout.fillWidth: true
                    text: modelData.link ?? ""
                    onClicked: Qt.openUrlExternally(modelData.link)
                }
            }
        }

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
            visible: page.filteredItems.length > 0 && page.mediaFilter !== "links"
            cellWidth: Kirigami.Units.gridUnit * 6
            cellHeight: Kirigami.Units.gridUnit * 6
            clip: true
            model: page.filteredItems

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
                    onClicked: mediaViewer.openGallery(page.filteredItems, gridItem.index)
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
