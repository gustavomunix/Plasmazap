// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    signal accepted(string method)

    title: i18nc("@title", "Welcome")

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        type: Kirigami.MessageType.Error
        visible: AppController.errorText !== ""
        text: AppController.errorText
    }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        type: Kirigami.MessageType.Warning
        visible: true
        text: i18nc("@info", "WhatsApp-Plasma is an unofficial client. It is not made or endorsed by WhatsApp or Meta. Using it may get your WhatsApp account temporarily or permanently banned.")
    }

    FormCard.FormCard {
        FormCard.FormCheckDelegate {
            id: understood
            text: i18nc("@option:check", "I understand the risk")
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Link this computer")
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            icon.name: "view-barcode-qr"
            text: i18nc("@action:button", "Link with QR code")
            enabled: understood.checked
            onClicked: page.accepted("qr")
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormButtonDelegate {
            icon.name: "phone"
            text: i18nc("@action:button", "Link with phone number")
            enabled: understood.checked
            onClicked: page.accepted("code")
        }
    }
}
