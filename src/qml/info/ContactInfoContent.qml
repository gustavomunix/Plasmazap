// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Shared contact/group info body (Kaidan DetailsContent idiom): a centred
// header (avatar at the Kaidan DetailsHeader gridUnit * 8 box, name with
// the verified-business badge, phone, about) over the F2a JSON keys, then
// FormCard sections for the security code and the block/report entries.
// Used by the contact info page (narrow shells) and the contact info
// dialog (wide shells). Block/report are buttons only here; their pages
// land with the privacy lot.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

ColumnLayout {
    id: root

    // Backend payload (F2a keys) or null while contactInfo is unavailable.
    property var info: null
    readonly property string contactJid: root.info !== null ? root.info.jid : ""
    // The code to show: only a code issued for this contact's JID counts,
    // a stale code for another contact must never render here. The Rust
    // qproperties are snake_case (security_code/security_code_jid) and
    // cxx-qt exposes them verbatim, so they are read first; the camelCase
    // fallback only serves probe fakes (and the t28 pin).
    readonly property string displayedSecurityCode: (root.contactJid !== "" && (contactModel.security_code_jid === root.contactJid || contactModel.securityCodeJid === root.contactJid)) ? (contactModel.security_code ?? contactModel.securityCode ?? "") : ""

    spacing: Kirigami.Units.smallSpacing
    visible: root.info !== null

    // Receives the security code for the dialog below (the backend
    // publishes it on ContactModel, tagged with its JID).
    ContactModel {
        id: contactModel
        objectName: "securityCodeModel"
    }

    function openSecurityCode() {
        if (root.contactJid === "")
            return;
        AppController.securityCode(root.contactJid);
        securityCodeDialog.open();
    }

    Elements.Avatar {
        Layout.alignment: Qt.AlignHCenter
        Layout.topMargin: Kirigami.Units.largeSpacing * 2
        Layout.preferredWidth: Kirigami.Units.gridUnit * 8
        Layout.preferredHeight: Kirigami.Units.gridUnit * 8
        avatarUrl: root.info !== null ? root.info.avatarUrl : ""
        displayName: root.info !== null ? root.info.displayName : ""
        isGroup: root.info !== null ? root.info.isGroup : false
    }

    RowLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing

        Item {
            Layout.fillWidth: true
        }

        Kirigami.Heading {
            objectName: "contactName"
            level: 2
            elide: Text.ElideMiddle
            maximumLineCount: 1
            text: root.info !== null ? root.info.displayName : ""
            Layout.maximumWidth: root.width - Kirigami.Units.gridUnit * 4
        }

        Kirigami.Icon {
            id: businessBadge
            objectName: "businessBadge"
            source: "mail-signed-verified-symbolic"
            visible: root.info !== null && root.info.isBusiness
            Layout.preferredWidth: Kirigami.Units.iconSizes.small
            Layout.preferredHeight: Kirigami.Units.iconSizes.small
            Accessible.name: i18nc("@info:accessibility", "Verified business")
        }

        Item {
            Layout.fillWidth: true
        }
    }

    QQC2.Label {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideMiddle
        color: Kirigami.Theme.disabledTextColor
        text: root.info !== null ? root.info.phone : ""
        visible: root.info !== null && root.info.phone !== ""
    }

    QQC2.Label {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        text: root.info !== null ? root.info.about : ""
        visible: root.info !== null && root.info.about !== ""
    }

    QQC2.Label {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        horizontalAlignment: Text.AlignHCenter
        color: Kirigami.Theme.disabledTextColor
        font: Kirigami.Theme.smallFont
        text: root.info !== null && root.info.isGroup ? i18nc("@info", "%1 participants", root.info.participantCount) : ""
        visible: root.info !== null && root.info.isGroup
    }

    FormCard.FormCard {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: root.info !== null && !root.info.isGroup

        FormCard.FormHeader {
            title: i18nc("@title:group", "Security")
        }

        FormCard.FormButtonDelegate {
            id: securityCodeButton
            objectName: "securityCodeButton"
            icon.name: "lock-symbolic"
            text: i18nc("@action:button", "Security code")
            description: i18nc("@info", "Verify end-to-end encryption with this contact")
            Accessible.name: i18nc("@info:accessibility", "Show security code for this contact")
            onClicked: root.openSecurityCode()
        }
    }

    FormCard.FormCard {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: root.info !== null && !root.info.isGroup

        FormCard.FormHeader {
            title: i18nc("@title:group", "Privacy")
        }

        FormCard.FormButtonDelegate {
            id: blockButton
            objectName: "blockButton"
            icon.name: root.info !== null && root.info.blocked ? "mail-mark-notjunk-symbolic" : "im-ban-user-symbolic"
            text: root.info !== null && root.info.blocked ? i18nc("@action:button", "Unblock") : i18nc("@action:button", "Block")
            description: root.info !== null && root.info.blocked ? i18nc("@info", "This contact is blocked") : i18nc("@info", "Block this contact")
            Accessible.name: i18nc("@info:accessibility", "Block or unblock this contact")
            onClicked: root.info.blocked ? AppController.unblockUser(root.contactJid) : AppController.blockUser(root.contactJid)
        }

        FormCard.FormButtonDelegate {
            id: reportButton
            objectName: "reportButton"
            icon.name: "mail-mark-junk-symbolic"
            text: i18nc("@action:button", "Report spam")
            description: i18nc("@info", "Report this contact as spam")
            Accessible.name: i18nc("@info:accessibility", "Report this contact as spam")
            onClicked: AppController.reportSpam(root.contactJid)
        }
    }

    Kirigami.Dialog {
        id: securityCodeDialog
        objectName: "securityCodeDialog"
        title: i18nc("@title", "Security code")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 20
        maximumWidth: preferredWidth
        standardButtons: Kirigami.Dialog.Close
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            width: Kirigami.Units.gridUnit * 16
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                text: i18nc("@info", "Compare this code with the code shown on this contact's device. If the codes differ, the conversation is not end-to-end encrypted.")
            }

            QQC2.Label {
                id: securityCodeLabel
                objectName: "securityCodeLabel"
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                font.pixelSize: Kirigami.Theme.defaultFont.pixelSize * 1.3
                text: root.displayedSecurityCode !== "" ? root.displayedSecurityCode : i18nc("@info", "Requesting code…")
            }
        }
    }
}
