// SPDX-License-Identifier: GPL-3.0-or-later
// Notification settings (T55): master/preview/sound/mentions-only/
// calls persisted in the account DB (settings_kv) through the
// ChatListModel invokables and consumed by bridge/notifier.rs
// (master off silences all, preview off hides message content,
// mentions-only fires on mentions only, sound off lowers urgency).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Notifications")

    property var prefs: ({ enabled: true, preview: true, sound: true, mentionsOnly: false, calls: true })

    ChatListModel {
        id: notifyModel
        objectName: "notifySettingsModel"
    }

    function reloadPrefs() {
        if (typeof notifyModel.notifyPrefs !== "function")
            return;
        try {
            const parsed = JSON.parse(notifyModel.notifyPrefs() || "{}");
            if (parsed && Object.keys(parsed).length > 0)
                page.prefs = parsed;
        } catch (e) {}
    }

    function setPref(key, value) {
        if (page.prefs[key] === value)
            return;
        page.prefs = Object.assign({}, page.prefs, { [key]: value });
        if (typeof notifyModel.setNotifyPref === "function") {
            const kvKey = key === "mentionsOnly" ? "mentions_only" : key;
            notifyModel.setNotifyPref(kvKey, value);
        }
    }

    Component.onCompleted: page.reloadPrefs()

    FormCard.FormHeader {
        title: i18nc("@title:group", "Messages")
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            objectName: "notifyMasterSwitch"
            text: i18nc("@option:check", "Notifications")
            description: i18nc("@info", "Show notifications for new messages")
            checked: page.prefs.enabled ?? true
            onCheckedChanged: page.setPref("enabled", checked)
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormSwitchDelegate {
            objectName: "notifyPreviewSwitch"
            text: i18nc("@option:check", "Message preview")
            description: i18nc("@info", "Show message text in notifications")
            checked: page.prefs.preview ?? true
            onCheckedChanged: page.setPref("preview", checked)
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormSwitchDelegate {
            objectName: "notifySoundSwitch"
            text: i18nc("@option:check", "Sound")
            description: i18nc("@info", "Play a sound with notifications")
            checked: page.prefs.sound ?? true
            onCheckedChanged: page.setPref("sound", checked)
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormSwitchDelegate {
            objectName: "notifyMentionsSwitch"
            text: i18nc("@option:check", "Only mentions")
            description: i18nc("@info", "Notify only when you are mentioned")
            checked: page.prefs.mentionsOnly ?? false
            onCheckedChanged: page.setPref("mentionsOnly", checked)
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Calls")
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            objectName: "notifyCallsSwitch"
            text: i18nc("@option:check", "Call notifications")
            description: i18nc("@info", "Show incoming and missed call prompts")
            checked: page.prefs.calls ?? true
            onCheckedChanged: page.setPref("calls", checked)
        }
    }
}
