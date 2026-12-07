// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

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
            description: i18nc("@info", "A local cosmetic choice. The default name stays WhatsApp-Plasma.")
            model: [i18nc("@item:inlistbox", "WhatsApp-Plasma (default)"), i18nc("@item:inlistbox", "WhatsApp")]
            currentIndex: Desktop.launcherName === "WhatsApp" ? 1 : 0
            onActivated: index => Desktop.requestLauncherName(index === 1 ? "WhatsApp" : "WhatsApp-Plasma")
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
