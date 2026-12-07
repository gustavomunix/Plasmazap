// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Account")

    FormCard.FormHeader {
        title: i18nc("@title:group", "Linked account")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@label", "Phone number")
            description: AppController.phoneNumber !== "" ? AppController.phoneNumber : i18nc("@info", "Not linked yet")
        }
    }

    FormCard.FormSectionText {
        text: i18nc("@info", "Profile name, photo and about editing arrive in phase P5.")
    }
}
