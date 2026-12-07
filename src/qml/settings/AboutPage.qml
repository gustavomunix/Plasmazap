// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "About")

    FormCard.FormHeader {
        title: i18nc("@title:group", "WhatsApp-Plasma")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@label", "An unofficial WhatsApp client for Plasma")
            description: i18nc("@info", "Not made or endorsed by WhatsApp or Meta. Using it may get the account banned.")
        }
    }
}
