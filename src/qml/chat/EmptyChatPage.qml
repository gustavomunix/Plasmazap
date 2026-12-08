// SPDX-FileCopyrightText: 2018 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2019 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: 2021 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Empty conversation pane (Kaidan EmptyChatPage structure): the tiled chat
// backdrop with one centred ChatInfo pill. No icon column and no
// end-to-end-encryption note here — Kaidan shows none on this pane.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

import "../elements" as Elements

Kirigami.Page {
    id: pane

    // Marker for the ready shell's narrow/wide adaptation (Kaidan
    // showProperPageForNarrorWindow idiom): true while this page is on top.
    property bool isEmptyChat: true

    title: i18nc("@title", "Plasmazap")

    background: Elements.ImageBackground {}

    RowLayout {
        spacing: 0
        anchors.fill: parent

        Item {
            Layout.fillWidth: true
        }

        Elements.ChatInfo {
            text: i18nc("@info", "Select a chat to start")
            Layout.maximumWidth: parent.width
        }

        Item {
            Layout.fillWidth: true
        }
    }
}
