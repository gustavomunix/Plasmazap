// SPDX-License-Identifier: GPL-3.0-or-later
// TEMPORARY Task 12 probe (deleted before the final gate): one
// MessageDelegate row per media kind plus the standalone components, so
// `--smoke-page=chat/MediaProbe` renders every new branch offscreen.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

import "media" as Media

Kirigami.ScrollablePage {
    id: probe

    title: "Media probe"

    function fakeModel(overrides) {
        const base = {
            senderName: "Ann",
            avatarUrl: "",
            mediaUrl: "",
            thumbnail: "",
            mediaProgress: -1,
            mediaSize: 1048576,
            mediaDuration: 65
        };
        for (const k in overrides)
            base[k] = overrides[k];
        return base;
    }

    ColumnLayout {
        width: probe.width
        spacing: Kirigami.Units.largeSpacing

        // One timeline row per media kind (download state).
        MessageDelegate {
            Layout.fillWidth: true
            msgId: "m-image"; sender: "a@s.whatsapp.net"; fromMe: false
            ts: 1700000000; kind: "image"; body: "beach day"; status: "read"
            ticks: 4; mediaId: "mid-image"; quotedId: ""
            model: probe.fakeModel({})
            index: 0
        }
        MessageDelegate {
            Layout.fillWidth: true
            msgId: "m-video"; sender: "a@s.whatsapp.net"; fromMe: false
            ts: 1700000000; kind: "video"; body: "match highlights"; status: "read"
            ticks: 4; mediaId: "mid-video"; quotedId: ""
            model: probe.fakeModel({ mediaSize: 8388608 })
            index: 1
        }
        MessageDelegate {
            Layout.fillWidth: true
            msgId: "m-audio"; sender: "me@s.whatsapp.net"; fromMe: true
            ts: 1700000000; kind: "audio"; body: ""; status: "sent"
            ticks: 1; mediaId: "mid-audio"; quotedId: ""
            model: probe.fakeModel({ mediaProgress: 42 })
            index: 2
        }
        MessageDelegate {
            Layout.fillWidth: true
            msgId: "m-doc"; sender: "a@s.whatsapp.net"; fromMe: false
            ts: 1700000000; kind: "document"; body: "report.pdf"; status: "read"
            ticks: 4; mediaId: "mid-doc"; quotedId: ""
            model: probe.fakeModel({ mediaProgress: 42, mediaSize: 245760 })
            index: 3
        }
        MessageDelegate {
            Layout.fillWidth: true
            msgId: "m-sticker"; sender: "a@s.whatsapp.net"; fromMe: false
            ts: 1700000000; kind: "sticker"; body: ""; status: "read"
            ticks: 4; mediaId: "mid-sticker"; quotedId: ""
            model: probe.fakeModel({})
            index: 4
        }

        // Standalone components in cached state (real pixels where the
        // source must load without warnings).
        Media.ImageContent {
            Layout.fillWidth: true
            mediaUrl: "file:///home/gusmunix/Developer/WhatsApp-Plasma/labs/breeze-icons/icons/places/22/folder-pictures.svg"
            thumbnail: ""
            mediaProgress: -1
            caption: "cached photo"
        }
        Media.VideoContent {
            Layout.fillWidth: true
            mediaUrl: ""
            thumbnail: ""
            mediaProgress: -1
            mediaDuration: 65
            caption: "uncached clip"
        }
        Media.AudioContent {
            Layout.fillWidth: true
            mediaUrl: "file:///tmp/task12-probe-tone.wav"
            mediaProgress: -1
            mediaDuration: 1
        }
        Media.FileContent {
            Layout.fillWidth: true
            fileName: "report.pdf"
            mediaSize: 245760
            mediaProgress: 42
            cached: false
        }
        Media.StickerContent {
            mediaUrl: "file:///home/gusmunix/Developer/WhatsApp-Plasma/labs/breeze-icons/icons/emotes/22/face-smile.svg"
        }
        MediaViewer {
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 10
            imageUrl: "file:///home/gusmunix/Developer/WhatsApp-Plasma/labs/breeze-icons/icons/places/22/folder-pictures.svg"
        }
        Composer {
            id: probeComposer
            Layout.fillWidth: true
        }
    }
}
