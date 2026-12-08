// SPDX-FileCopyrightText: 2019 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2021 Melvin Keskin <melvo@kaidan.im>
// SPDX-FileCopyrightText: 2021 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Round profile picture (Kaidan elements/Avatar.qml idiom over
// kirigamiaddons Components.Avatar): the cached picture via `source` when
// `avatarUrl` is set, initials from `displayName` while it loads or when
// there is no picture, and a person/group Breeze icon when there is no
// name either.
import QtQuick
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.components as Components

Components.Avatar {
    id: root

    // Bounded box (Kaidan Avatar idiom): call sites without explicit sizes
    // get a fixed grid, and nothing paints past it.
    implicitWidth: Kirigami.Units.gridUnit * 2.5
    implicitHeight: Kirigami.Units.gridUnit * 2.5
    clip: true

    // `file://` URL of the cached picture ("" when none is cached).
    property string avatarUrl: ""
    // Display title for initials; "" shows the fallback icon instead, so
    // callers pass "" when the title is phone-derived, never initials
    // taken from a phone number.
    property string displayName: ""
    // Group chats fall back to the group icon, direct chats to the person.
    property bool isGroup: false

    source: root.avatarUrl
    name: root.displayName
    iconSource: root.isGroup ? "system-users" : "avatar-default-symbolic"
}
