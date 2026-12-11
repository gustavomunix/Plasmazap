// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Group invite link (WhatsApp macOS invite sheet): the current link for
// copy/share, plus reset and join-by-code entries. Presentational: the link
// arrives through `inviteLink`; every action is a signal; a later lot wires
// them to Command::FetchInviteLink/JoinGroup.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Invite link")

    // Served by Command::FetchInviteLink; empty loads the placeholder so the
    // page opens backend-less (smoke gate).
    property string inviteLink: ""
    // T54: true after a join request until the page is left.
    property bool joinPending: false

    signal copyRequested(string link)
    signal shareRequested(string link)
    signal resetRequested()
    signal joinRequested(string code)

    Kirigami.PlaceholderMessage {
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing * 4
        visible: page.inviteLink === ""
        icon.name: "link"
        text: i18nc("@info", "No invite link yet")
        explanation: i18nc("@info", "Fetch the link to share this group.")
    }

    FormCard.FormHeader {
        visible: page.inviteLink !== ""
        title: i18nc("@title:group", "Link")
    }

    FormCard.FormCard {
        visible: page.inviteLink !== ""
        FormCard.FormTextFieldDelegate {
            id: linkField
            label: i18nc("@label", "Invite link")
            text: page.inviteLink
            readOnly: true
            Accessible.name: i18nc("@info:accessibility", "Group invite link")
        }
    }

    FormCard.FormCard {
        visible: page.inviteLink !== ""
        FormCard.FormButtonDelegate {
            text: i18nc("@action:button", "Copy link")
            icon.name: "edit-copy"
            onClicked: page.copyRequested(page.inviteLink)
        }
        FormCard.FormButtonDelegate {
            text: i18nc("@action:button", "Share link")
            icon.name: "document-send"
            onClicked: page.shareRequested(page.inviteLink)
        }
        FormCard.FormButtonDelegate {
            objectName: "resetLinkButton"
            // T54: rotation rides FetchInviteLink(reset=true) behind
            // an explicit confirmation (the old link stops working).
            text: i18nc("@action:button", "Reset link")
            description: i18nc("@info", "The current link will stop working")
            icon.name: "view-refresh"
            Accessible.name: i18nc("@info:accessibility", "Reset invite link")
            onClicked: resetLinkDialog.open()
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Join with a link")
    }

    FormCard.FormCard {
        FormCard.FormTextFieldDelegate {
            id: codeField
            objectName: "codeField"
            label: i18nc("@label", "Invite link or code")
            placeholderText: i18nc("@info:placeholder", "https://chat.whatsapp.com/…")
            Accessible.name: i18nc("@info:accessibility", "Invite link or code")
            onAccepted: page.tryJoin()
        }
    }

    Kirigami.InlineMessage {
        objectName: "joinPendingLabel"
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        type: Kirigami.MessageType.Information
        visible: page.joinPending
        text: i18nc("@info", "Request sent. If this group requires approval, you'll join once an admin accepts.")
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            objectName: "joinGroupButton"
            text: i18nc("@action:button", "Join group")
            icon.name: "list-add"
            enabled: codeField.text.trim() !== ""
            onClicked: page.tryJoin()
        }
    }

    function tryJoin() {
        if (codeField.text.trim() === "")
            return;
        page.joinPending = true;
        page.joinRequested(codeField.text.trim());
    }

    // T54: reset confirmation (destructive for the old link).
    Kirigami.Dialog {
        id: resetLinkDialog
        objectName: "resetLinkDialog"
        title: i18nc("@title", "Reset invite link?")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 20
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: i18nc("@info", "The current invite link will stop working for everyone. A new link will be generated.")
            }
        }

        footer: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.Button {
                objectName: "resetLinkCancelButton"
                Layout.fillWidth: true
                text: i18nc("@action:button", "Cancel")
                onClicked: resetLinkDialog.close()
            }

            QQC2.Button {
                objectName: "resetLinkConfirmButton"
                Layout.fillWidth: true
                icon.name: "view-refresh"
                text: i18nc("@action:button", "Reset link")
                Accessible.name: i18nc("@info:accessibility", "Confirm reset invite link")
                onClicked: {
                    resetLinkDialog.close();
                    page.resetRequested();
                }
            }
        }
    }
}
