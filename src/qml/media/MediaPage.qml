// SPDX-License-Identifier: GPL-3.0-or-later
// T56/W17: global media gallery over MessageModel.globalMedia with a
// kind filter (image/video/audio/document/sticker). Locked chats are
// excluded by the store query; tapping an item opens its chat.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Media")

    signal chatOpenRequested(string chatJid, string msgId)

    property string currentFilter: "all"
    property var mediaItems: []

    MessageModel {
        id: galleryModel
        objectName: "globalMediaModel"
    }

    function reload() {
        page.mediaItems = [];
        if (typeof galleryModel.globalMedia !== "function")
            return;
        try {
            page.mediaItems = JSON.parse(galleryModel.globalMedia(page.currentFilter, 200) || "[]");
        } catch (e) {
            page.mediaItems = [];
        }
    }

    function setMediaFilter(filter) {
        page.currentFilter = filter;
        page.reload();
    }

    Component.onCompleted: page.reload()

    ColumnLayout {
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.ButtonGroup {
                id: filterGroup
                exclusive: true
            }

            QQC2.AbstractButton {
                id: allBtn
                text: i18nc("@action:button", "All")
                onClicked: page.setMediaFilter("all")
                opacity: page.currentFilter === "all" ? 1 : 0.6
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Images")
                onClicked: page.setMediaFilter("image")
                opacity: page.currentFilter === "image" ? 1 : 0.6
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Videos")
                onClicked: page.setMediaFilter("video")
                opacity: page.currentFilter === "video" ? 1 : 0.6
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Audio")
                onClicked: page.setMediaFilter("audio")
                opacity: page.currentFilter === "audio" ? 1 : 0.6
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Documents")
                onClicked: page.setMediaFilter("document")
                opacity: page.currentFilter === "document" ? 1 : 0.6
            }
            QQC2.AbstractButton {
                text: i18nc("@action:button", "Stickers")
                onClicked: page.setMediaFilter("sticker")
                opacity: page.currentFilter === "sticker" ? 1 : 0.6
            }
        }

        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            visible: page.mediaItems.length === 0
            icon.name: "folder-pictures"
            text: i18nc("@info", "No media yet")
            explanation: i18nc("@info", "Photos, videos and files shared in any chat appear here.")
        }

        GridView {
            id: gridView
            objectName: "globalMediaGrid"
            Layout.fillWidth: true
            Layout.preferredHeight: visible ? Kirigami.Units.gridUnit * 20 : 0
            visible: page.mediaItems.length > 0
            cellWidth: Kirigami.Units.gridUnit * 6
            cellHeight: Kirigami.Units.gridUnit * 6
            clip: true
            model: page.mediaItems

            delegate: Item {
                id: gridItem
                objectName: "globalMediaItem"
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
                    onClicked: page.chatOpenRequested(modelData.chat ?? "", modelData.msgId ?? "")
                }
            }
        }
    }
}
