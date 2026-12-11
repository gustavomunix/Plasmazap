// SPDX-License-Identifier: GPL-3.0-or-later
import QtCore as CoreQt
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    // T55: auto-download + keep-archived read back from the account
    // DB through the shell-owned ChatListModel (kv-backed policies).
    ChatListModel {
        id: generalModel
        objectName: "generalSettingsModel"
    }

    property var autoDownloadState: ({ mode: "auto", maxBytes: 0 })
    property bool keepArchivedValue: true

    CoreQt.Settings {
        id: shellStore
        category: "Shell"
        property bool enterSends: true
        // T58: language preference ("" = system). Applied on restart:
        // KLocalizedString picks the locale at startup, so the combo
        // says so plainly instead of pretending to switch live.
        property string language: ""
    }

    function reloadPolicies() {
        try {
            if (typeof generalModel.autoDownload === "function") {
                const parsed = JSON.parse(generalModel.autoDownload() || "{}");
                if (parsed && parsed.mode)
                    page.autoDownloadState = parsed;
            }
        } catch (e) {}
        try {
            if (typeof generalModel.keepArchived === "function")
                page.keepArchivedValue = generalModel.keepArchived() !== false;
        } catch (e) {}
        const modes = page.autoDownloadState.mode;
        const mi = autoDownloadCombo.find(modes);
        if (mi >= 0)
            autoDownloadCombo.currentIndex = mi;
        const sizes = [0, 5 * 1024 * 1024, 25 * 1024 * 1024, 100 * 1024 * 1024];
        const si = sizes.indexOf(Number(page.autoDownloadState.maxBytes ?? 0));
        if (si >= 0)
            autoDownloadSizeCombo.currentIndex = si;
    }

    function saveAutoDownload() {
        const modes = ["auto", "always", "never"];
        const sizes = [0, 5 * 1024 * 1024, 25 * 1024 * 1024, 100 * 1024 * 1024];
        const mode = modes[autoDownloadCombo.currentIndex] ?? "auto";
        const maxBytes = sizes[autoDownloadSizeCombo.currentIndex] ?? 0;
        page.autoDownloadState = ({ mode: mode, maxBytes: maxBytes });
        if (typeof generalModel.setAutoDownload === "function")
            generalModel.setAutoDownload(mode, maxBytes);
    }

    function enterSendsOn() {
        try {
            return page.shellStore.enterSends !== false;
        } catch (e) {
            return true;
        }
    }

    Component.onCompleted: page.reloadPolicies()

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
        title: i18nc("@title:group", "Language")
    }

    FormCard.FormCard {
        FormCard.FormComboBoxDelegate {
            id: languageCombo
            objectName: "languageCombo"
            text: i18nc("@label", "Language")
            description: i18nc("@info", "Restart Plasmazap to apply the language")
            model: [
                { display: i18nc("@item:inlistbox", "System language"), value: "" },
                { display: i18nc("@item:inlistbox", "English"), value: "en" },
                { display: i18nc("@item:inlistbox", "Português (Brasil)"), value: "pt_BR" }
            ]
            textRole: "display"
            valueRole: "value"
            Accessible.name: i18nc("@info:accessibility", "Language")
            currentIndex: {
                const v = page.shellStore.language ?? "";
                const i = page.languageCombo.find(v);
                return i >= 0 ? i : 0;
            }
            onActivated: index => {
                try {
                    page.shellStore.language = model[index].value;
                } catch (e) {}
                if (typeof Desktop !== "undefined" && Desktop.requestLanguage)
                    Desktop.requestLanguage(model[index].value);
            }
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

    FormCard.FormHeader {
        title: i18nc("@title:group", "Media downloads")
    }

    FormCard.FormCard {
        FormCard.FormComboBoxDelegate {
            id: autoDownloadCombo
            objectName: "autoDownloadCombo"
            text: i18nc("@label", "Automatic downloads")
            description: i18nc("@info", "Photos download automatically; other media by this rule")
            model: [
                { display: i18nc("@item:inlistbox", "Automatic (photos)"), value: "auto" },
                { display: i18nc("@item:inlistbox", "Always download"), value: "always" },
                { display: i18nc("@item:inlistbox", "Ask me (never automatic)"), value: "never" }
            ]
            textRole: "display"
            valueRole: "value"
            Accessible.name: i18nc("@info:accessibility", "Automatic media downloads")
            onActivated: page.saveAutoDownload()
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormComboBoxDelegate {
            id: autoDownloadSizeCombo
            objectName: "autoDownloadSizeCombo"
            text: i18nc("@label", "Download size limit")
            description: i18nc("@info", "Larger media always asks first")
            model: [
                { display: i18nc("@item:inlistbox", "No limit"), value: 0 },
                { display: i18nc("@item:inlistbox", "Up to 5 MiB"), value: 5242880 },
                { display: i18nc("@item:inlistbox", "Up to 25 MiB"), value: 26214400 },
                { display: i18nc("@item:inlistbox", "Up to 100 MiB"), value: 104857600 }
            ]
            textRole: "display"
            valueRole: "value"
            Accessible.name: i18nc("@info:accessibility", "Automatic download size limit")
            onActivated: page.saveAutoDownload()
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Chats")
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            objectName: "keepArchivedSwitch"
            text: i18nc("@option:check", "Keep chats archived")
            description: i18nc("@info", "Archived chats stay in Archived when new messages arrive")
            checked: page.keepArchivedValue
            onCheckedChanged: {
                if (checked !== page.keepArchivedValue) {
                    page.keepArchivedValue = checked;
                    if (typeof generalModel.setKeepArchived === "function")
                        generalModel.setKeepArchived(checked);
                }
            }
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormSwitchDelegate {
            objectName: "enterSendsSwitch"
            text: i18nc("@option:check", "Enter sends the message")
            description: i18nc("@info", "When off, Enter adds a new line (Ctrl+Enter also adds a line)")
            checked: page.enterSendsOn()
            onCheckedChanged: {
                try {
                    page.shellStore.enterSends = checked;
                } catch (e) {}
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
