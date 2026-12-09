// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    // Local mirror of the account link-previews preference (Task 36):
    // the switch is checked while previews are shown; flips go through
    // `AppController.setLinkPreviewsDisabled` (Task 22 invokable).
    property bool linkPreviewsDisabled: false

    title: i18nc("@title", "General")

    FormCard.FormHeader {
        title: i18nc("@title:group", "Startup")
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            id: autostartSwitch
            text: i18nc("@option:check", "Start at login, minimised to the tray")
            description: i18nc("@info", "Receive messages while the window is closed")
            checked: Desktop.autostart
            onCheckedChanged: {
                if (checked !== Desktop.autostart)
                    Desktop.requestAutostart(checked);
            }
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Launcher name")
    }

    FormCard.FormCard {
        FormCard.FormComboBoxDelegate {
            id: launcherCombo
            text: i18nc("@label", "Application name")
            description: i18nc("@info", "A local cosmetic choice. The default name stays Plasmazap.")
            model: [i18nc("@item:inlistbox", "Plasmazap (default)"), i18nc("@item:inlistbox", "WhatsApp")]
            currentIndex: Desktop.launcherName === "WhatsApp" ? 1 : 0
            onActivated: index => Desktop.requestLauncherName(index === 1 ? "WhatsApp" : "Plasmazap")
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Messages")
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            id: linkPreviewsSwitch
            text: i18nc("@option:check", "Show link previews")
            description: i18nc("@info", "Applies to links you send, on all your devices")
            checked: !page.linkPreviewsDisabled
            onCheckedChanged: {
                if (checked !== !page.linkPreviewsDisabled) {
                    page.linkPreviewsDisabled = !checked;
                    AppController.setLinkPreviewsDisabled(!checked);
                }
            }
        }
    }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        type: Kirigami.MessageType.Error
        visible: Desktop.errorText !== ""
        text: Desktop.errorText
    }
}
