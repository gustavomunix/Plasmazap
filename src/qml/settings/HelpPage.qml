// SPDX-License-Identifier: GPL-3.0-or-later
// Help (T55): purely local guidance — pairing steps, where logs
// live, and the unofficial-client ban risk. No backend, no network.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Help")

    FormCard.FormHeader {
        objectName: "helpPairingSection"
        title: i18nc("@title:group", "Linking this device")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@info", "On your phone open WhatsApp → Settings → Linked devices → Link a device, then scan the QR code shown here (or link with your phone number instead). Codes expire quickly; refresh them when they do.")
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Troubleshooting")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@info", "If something goes wrong, first try Reconnect from the banner at the top of the chat list. Logs are available in your system journal: journalctl --user -e | grep -i plasma")
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormTextDelegate {
            text: i18nc("@info", "Messages are stored locally in an encrypted database. Clearing the media storage cache removes downloaded files only; your history stays on this device.")
        }
    }

    FormCard.FormHeader {
        objectName: "helpBanSection"
        title: i18nc("@title:group", "Account risk")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@info", "Plasmazap is an unofficial client. WhatsApp may restrict or ban accounts that use unofficial clients — use it at your own risk, and keep a linked official device signed in.")
        }
    }
}
