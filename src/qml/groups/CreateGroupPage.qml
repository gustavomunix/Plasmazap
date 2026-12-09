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
    // Live contact source (NewChatDialog ContactModel pattern): when
    // set, its rows (jid/displayName roles) feed the member list and
    // `contacts` is ignored. Null keeps the array path above.
    property var contactsModel: null
    readonly property int effectiveContactCount: page.contactsModel !== null && page.contactsModel !== undefined ? (page.contactsModel.count ?? 0) : page.contacts.length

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
        visible: page.effectiveContactCount === 0
        icon.name: "contact-new"
        text: i18nc("@info", "No contacts yet")
        explanation: i18nc("@info", "Pair first: contacts appear here for selection.")
    }

    FormCard.FormCard {
        visible: page.effectiveContactCount > 0
        Repeater {
            id: memberList
            model: page.contactsModel !== null && page.contactsModel !== undefined ? page.contactsModel : page.contacts
            delegate: FormCard.FormCheckDelegate {
                required property var modelData
                required property var model
                required property int index
                // Array rows carry {jid,name}; model rows carry
                // jid/displayName roles on `model` (modelData absent).
                readonly property string contactJid: typeof modelData !== "undefined" && modelData && modelData.jid !== undefined ? String(modelData.jid) : String(model.jid ?? "")
                readonly property string contactName: {
                    const fromData = typeof modelData !== "undefined" && modelData ? (modelData.name ?? modelData.displayName) : undefined;
                    const n = fromData ?? model.displayName ?? model.name ?? "";
                    return n !== "" ? String(n) : contactJid;
                }
                text: contactName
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
            if (row !== null && row.checked) {
                const jid = row.contactJid !== "" ? row.contactJid : (page.contacts[i] ? page.contacts[i].jid : "");
                if (jid)
                    picked.push(jid);
            }
        }
        page.createRequested(subjectField.text.trim(), picked);
    }
}
