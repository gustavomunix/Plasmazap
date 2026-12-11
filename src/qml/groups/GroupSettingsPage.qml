// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Group settings (WhatsApp macOS group settings rows, Kaidan FormCard
// structure): announce-only mode, admin-only info editing, and leaving.
// Presentational: the switches report through signals; a later lot wires
// them to Command::GroupMutate.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Group settings")

    property string groupJid: ""
    property bool announceOnly: false
    property bool editLocked: false
    // Set by the chat page for admin groups; without it the switches hide.
    property bool isAdmin: false

    signal announceChanged(bool announce)
    signal lockedChanged(bool locked)
    signal leaveRequested()

    Kirigami.PlaceholderMessage {
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing * 4
        visible: page.groupJid === ""
        icon.name: "settings-configure"
        text: i18nc("@info", "No group selected")
        explanation: i18nc("@info", "Open a group chat to change its settings.")
    }

    FormCard.FormHeader {
        visible: page.groupJid !== ""
        title: i18nc("@title:group", "Permissions")
    }

    FormCard.FormCard {
        visible: page.groupJid !== "" && page.isAdmin
        FormCard.FormSwitchDelegate {
            objectName: "announceSwitch"
            text: i18nc("@option:check", "Only admins can send messages")
            description: i18nc("@info", "Members can still read everything")
            checked: page.announceOnly
            onCheckedChanged: {
                if (checked !== page.announceOnly)
                    page.announceChanged(checked);
            }
        }
        FormCard.FormSwitchDelegate {
            objectName: "editLockedSwitch"
            text: i18nc("@option:check", "Only admins can edit group info")
            description: i18nc("@info", "Subject, description and picture")
            checked: page.editLocked
            onCheckedChanged: {
                if (checked !== page.editLocked)
                    page.lockedChanged(checked);
            }
        }
    }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        visible: page.groupJid !== "" && !page.isAdmin
        text: i18nc("@info", "Only admins can change these settings.")
    }

    FormCard.FormHeader {
        visible: page.groupJid !== ""
        title: i18nc("@title:group", "Leaving")
    }

    FormCard.FormCard {
        visible: page.groupJid !== ""
        FormCard.FormButtonDelegate {
            text: i18nc("@action:button", "Leave group")
            description: i18nc("@info", "Your history stays on this device")
            icon.name: "application-exit"
            onClicked: page.leaveRequested()
        }
    }
}
