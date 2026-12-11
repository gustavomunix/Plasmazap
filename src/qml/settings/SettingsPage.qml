// SPDX-FileCopyrightText: 2017 Linus Jahn <lnj@kaidan.im>
// SPDX-FileCopyrightText: 2018 Jonah Brüchert <jbb@kaidan.im>
// SPDX-FileCopyrightText: 2020 Melvin Keskin <melvo@olomono.de>
// SPDX-FileCopyrightText: 2023 Bhavy Airi <airiraghav@gmail.com>
// SPDX-FileCopyrightText: 2026 Filipe Azevedo <pasnox@gmail.com>
// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Settings hub (the rail footer avatar entry): one row per settings page,
// pushing the existing FormCard pages. Row structure follows Kaidan's
// GlobalDrawer FormButtonDelegate entries.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Settings")

    signal settingsPageRequested(string name)

    component SettingsRow: FormCard.FormButtonDelegate {
        required property string pageName
        onClicked: page.settingsPageRequested(pageName)
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Application")
    }

    FormCard.FormCard {
        SettingsRow {
            pageName: "general"
            text: i18nc("@action:button", "General")
            icon.name: "settings-configure"
            Accessible.name: i18nc("@info:accessibility", "General settings")
        }
        SettingsRow {
            pageName: "account"
            text: i18nc("@action:button", "Account")
            icon.name: "user-identity"
            Accessible.name: i18nc("@info:accessibility", "Account settings")
        }
        SettingsRow {
            pageName: "appearance"
            text: i18nc("@action:button", "Appearance")
            icon.name: "preferences-desktop-theme"
            Accessible.name: i18nc("@info:accessibility", "Appearance settings")
        }
        SettingsRow {
            pageName: "notifications"
            text: i18nc("@action:button", "Notifications")
            icon.name: "preferences-desktop-notification"
            Accessible.name: i18nc("@info:accessibility", "Notification settings")
        }
        SettingsRow {
            pageName: "calldevices"
            text: i18nc("@action:button", "Calls and devices")
            icon.name: "call-start"
            Accessible.name: i18nc("@info:accessibility", "Call device settings")
        }
        SettingsRow {
            pageName: "privacy"
            text: i18nc("@action:button", "Privacy")
            icon.name: "security-high"
            Accessible.name: i18nc("@info:accessibility", "Privacy settings")
        }
        SettingsRow {
            pageName: "storage"
            text: i18nc("@action:button", "Storage")
            icon.name: "drive-harddisk"
            Accessible.name: i18nc("@info:accessibility", "Storage settings")
        }
        SettingsRow {
            pageName: "help"
            text: i18nc("@action:button", "Help")
            icon.name: "help-contents"
            Accessible.name: i18nc("@info:accessibility", "Help and troubleshooting")
        }
        SettingsRow {
            pageName: "about"
            text: i18nc("@action:button", "About")
            icon.name: "help-about"
            Accessible.name: i18nc("@info:accessibility", "About this app")
        }
    }
}
