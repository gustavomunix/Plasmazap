// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// New-group flow (WhatsApp macOS new-group sheet, Kaidan
// GroupChatDetailsContent invite-section structure): a subject field plus a
// checkable contact list. Presentational: the selection is reported through
// `createRequested`; a later lot wires it to Command::CreateGroup.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "New group")

    // Contacts offered for the initial member list; empty loads the
    // placeholder so the page opens backend-less (smoke gate).
    property var contacts: []

    signal createRequested(string subject, var participants)
    signal cancelled()

    FormCard.FormHeader {
        title: i18nc("@title:group", "Subject")
    }

    FormCard.FormCard {
        FormCard.FormTextFieldDelegate {
            id: subjectField
            text: ""
            label: i18nc("@label", "Group subject")
            placeholderText: i18nc("@info:placeholder", "Hiking club")
            Accessible.name: i18nc("@info:accessibility", "Group subject")
            onAccepted: page.tryCreate()
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Members")
    }

    Kirigami.PlaceholderMessage {
        Layout.fillWidth: true
        visible: page.contacts.length === 0
        icon.name: "contact-new"
        text: i18nc("@info", "No contacts yet")
        explanation: i18nc("@info", "Pair first: contacts appear here for selection.")
    }

    FormCard.FormCard {
        visible: page.contacts.length > 0
        Repeater {
            id: memberList
            model: page.contacts
            delegate: FormCard.FormCheckDelegate {
                required property var modelData
                required property int index
                text: modelData.name !== undefined && modelData.name !== "" ? modelData.name : modelData.jid
                icon.name: "view-pim-contacts"
            }
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing
        FormCard.FormButtonDelegate {
            text: i18nc("@action:button", "Create group")
            icon.name: "user-group-new"
            enabled: subjectField.text.trim() !== ""
            onClicked: page.tryCreate()
        }
        FormCard.FormButtonDelegate {
            text: i18nc("@action:button", "Cancel")
            icon.name: "dialog-cancel"
            onClicked: page.cancelled()
        }
    }

    function tryCreate() {
        if (subjectField.text.trim() === "")
            return;
        const picked = [];
        for (let i = 0; i < memberList.count; ++i) {
            const row = memberList.itemAt(i);
            if (row !== null && row.checked)
                picked.push(page.contacts[i].jid);
        }
        page.createRequested(subjectField.text.trim(), picked);
    }
}
