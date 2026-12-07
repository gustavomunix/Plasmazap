// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "WhatsApp-Plasma")

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: AppController.banned
            text: AppController.errorText !== "" ? AppController.errorText : i18nc("@info", "This account is temporarily banned by WhatsApp.")
        }

        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 4
            icon.name: "dialog-ok"
            text: i18nc("@info", "Linked as +%1", AppController.phoneNumber)
            explanation: i18nc("@info", "Your account is linked. Chats will arrive in the next version.")
        }

        QQC2.Switch {
            Layout.alignment: Qt.AlignHCenter
            text: i18nc("@option:check", "Start at login, minimised to the tray")
            Accessible.name: i18nc("@info:accessibility", "Start at login, minimised to the tray")
            checked: Desktop.autostart
            onToggled: Desktop.requestAutostart(checked)
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: Desktop.errorText !== ""
            text: Desktop.errorText
        }

        QQC2.Button {
            Layout.alignment: Qt.AlignHCenter
            icon.name: "system-log-out"
            text: i18nc("@action:button", "Log out")
            Accessible.name: i18nc("@info:accessibility", "Log out and delete this account's local data")
            onClicked: logoutDialog.open()
        }
    }

    Kirigami.PromptDialog {
        id: logoutDialog
        title: i18nc("@title:dialog", "Log out")
        subtitle: i18nc("@info", "Log out and delete this account's local data?")
        standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
        onAccepted: AppController.logout()
    }
}
