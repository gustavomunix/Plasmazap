// SPDX-License-Identifier: GPL-3.0-or-later
// About (T55): version from the controller, project identity and
// license pointers. No invented upstream URLs.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "About")

    function versionText() {
        const v = AppController.version ?? "";
        return typeof i18nc === "function" ? i18nc("@label", "Version %1", v) : "Version " + v;
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Plasmazap")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@label", "An unofficial WhatsApp client for Plasma")
            description: i18nc("@info", "Not made or endorsed by WhatsApp or Meta. Using it may get the account banned.")
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormTextDelegate {
            objectName: "aboutVersion"
            text: page.versionText()
            description: i18nc("@info", "Plasmazap")
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormTextDelegate {
            text: i18nc("@label", "License")
            description: i18nc("@info", "GPL-3.0-or-later. Third-party components keep their own licenses (see the bundled notices).")
        }
    }
}
