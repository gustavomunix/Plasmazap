// SPDX-FileCopyrightText: 2026 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Tiled chat timeline backdrop (Kaidan elements/ImageBackground.qml,
// adapted): Kaidan resolves the SVG via `Utils.getResourcePath` and paints
// it over `secondaryBackgroundColor`; here the SVG is a bundled qrc asset
// (src/chat_bg.qrc) painted over `Kirigami.Theme.alternateBackgroundColor`.

import QtQuick
import org.kde.kirigami as Kirigami

Rectangle {
    color: Kirigami.Theme.alternateBackgroundColor

    Image {
        source: "qrc:/io/github/whatsapp_plasma/WhatsAppPlasma/images/chat-page-background.svg"
        anchors.fill: parent
        fillMode: Image.Tile
        horizontalAlignment: Image.AlignLeft
        verticalAlignment: Image.AlignTop
        // Decode off the GUI thread and cache the tile: without this every
        // resize re-rasterises the SVG on the GUI thread.
        asynchronous: true
        cache: true
        sourceSize.width: 412
        sourceSize.height: 412
    }
}
