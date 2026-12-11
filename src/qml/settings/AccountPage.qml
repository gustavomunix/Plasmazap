// SPDX-License-Identifier: GPL-3.0-or-later
// Own-profile edit (Kaidan AccountDetailsContent vCard idiom): a FormCard
// photo row with an avatar preview (the picked file shows at once, then
// the stored picture takes over), plus name/about fields that save on
// accepted through the AppController invokables.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Account")

    // Locally picked photo (`file://` URL) previewed until the store
    // copy lands through `AppController.selfAvatarUrl`.
    property string pendingPhotoUrl: ""

    function saveName() {
        if (nameField.text !== AppController.selfName)
            AppController.setSelfName(nameField.text);
    }

    function saveAbout() {
        if (aboutField.text !== AppController.selfAbout)
            AppController.setSelfAbout(aboutField.text);
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Profile")
    }

    FormCard.FormCard {
        FormCard.AbstractFormDelegate {
            contentItem: RowLayout {
                spacing: Kirigami.Units.largeSpacing

                Elements.Avatar {
                    id: profileAvatar
                    objectName: "profileAvatar"
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 4
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 4
                    avatarUrl: page.pendingPhotoUrl !== "" ? page.pendingPhotoUrl : AppController.selfAvatarUrl
                    displayName: nameField.text
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Button {
                        Layout.fillWidth: true
                        icon.name: "camera-photo-symbolic"
                        text: i18nc("@action:button", "Choose photo")
                        Accessible.name: i18nc("@info:accessibility", "Choose a profile photo")
                        onClicked: photoDialog.open()
                    }

                    QQC2.Button {
                        Layout.fillWidth: true
                        icon.name: "edit-delete-symbolic"
                        text: i18nc("@action:button", "Remove photo")
                        visible: page.pendingPhotoUrl !== "" || AppController.selfAvatarUrl !== ""
                        Accessible.name: i18nc("@info:accessibility", "Remove profile photo")
                        onClicked: {
                            page.pendingPhotoUrl = "";
                            AppController.removeSelfPhoto();
                        }
                    }
                }
            }
        }

        FormCard.FormTextFieldDelegate {
            id: nameField
            objectName: "nameField"
            label: i18nc("@label", "Name")
            text: AppController.selfName
            placeholderText: i18nc("@info:placeholder", "Your name")
            Accessible.name: i18nc("@info:accessibility", "Profile name")
            onAccepted: page.saveName()
        }

        FormCard.FormTextFieldDelegate {
            id: aboutField
            objectName: "aboutField"
            label: i18nc("@label", "About")
            text: AppController.selfAbout
            placeholderText: i18nc("@info:placeholder", "About you")
            Accessible.name: i18nc("@info:accessibility", "Profile about text")
            onAccepted: page.saveAbout()
        }
    }

    // T52: voluntary logout (wipe) — enabled now that the
    // non-destructive server-logout contract (D3) exists; always
    // behind the destructive confirmation below.
    FormCard.FormHeader {
        title: i18nc("@title:group", "Session")
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            objectName: "logoutButton"
            icon.name: "system-log-out"
            text: i18nc("@action:button", "Log out")
            description: i18nc("@info", "Remove this account from this device")
            Accessible.name: i18nc("@info:accessibility", "Log out of this account")
            onClicked: logoutConfirmDialog.open()
        }
    }

    Kirigami.Dialog {
        id: logoutConfirmDialog
        objectName: "logoutConfirmDialog"
        title: i18nc("@title", "Log out?")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 22
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: i18nc("@info", "Log out and delete the local account data on this device? Your chats on this device will be removed. This cannot be undone.")
            }

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: Kirigami.Theme.disabledTextColor
                text: i18nc("@info", "This is not switching accounts: to use a different account, link it instead of logging out.")
            }
        }

        footer: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.Button {
                objectName: "logoutCancelButton"
                Layout.fillWidth: true
                text: i18nc("@action:button", "Cancel")
                onClicked: logoutConfirmDialog.close()
            }

            QQC2.Button {
                objectName: "logoutConfirmButton"
                Layout.fillWidth: true
                icon.name: "system-log-out"
                text: i18nc("@action:button", "Log out")
                Accessible.name: i18nc("@info:accessibility", "Confirm log out")
                onClicked: {
                    logoutConfirmDialog.close();
                    if (typeof AppController.logout === "function")
                        AppController.logout();
                }
            }
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Linked account")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@label", "Phone number")
            description: AppController.phoneNumber !== "" ? AppController.phoneNumber : i18nc("@info", "Not linked yet")
        }
    }

    FileDialog {
        id: photoDialog
        title: i18nc("@title", "Choose profile photo")
        fileMode: FileDialog.OpenFile
        nameFilters: [i18nc("@info", "Image files") + " (*.jpg *.jpeg *.png *.webp)"]
        onAccepted: {
            page.pendingPhotoUrl = selectedFile.toString();
            AppController.setSelfPhoto(selectedFile.toString());
        }
    }
}
