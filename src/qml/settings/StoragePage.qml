// SPDX-License-Identifier: GPL-3.0-or-later
// Storage settings (T55): measured database + media-cache usage
// for the active account; clearing removes cache files only —
// history rows always stay. The clear is epoch-guarded by db path
// (refuses after an account switch since the page loaded).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Storage")

    property var usage: ({ dbBytes: 0, mediaBytes: 0, mediaFiles: 0, dbPath: "" })

    ChatListModel {
        id: storageModel
        objectName: "storageModel"
    }

    function formatBytes(bytes) {
        const n = Number(bytes ?? 0);
        if (n < 1024)
            return n + " B";
        if (n < 1024 * 1024)
            return (n / 1024).toFixed(1) + " KiB";
        if (n < 1024 * 1024 * 1024)
            return (n / (1024 * 1024)).toFixed(1) + " MiB";
        return (n / (1024 * 1024 * 1024)).toFixed(2) + " GiB";
    }

    function mediaUsageText() {
        const files = page.usage.mediaFiles ?? 0;
        const count = typeof i18ncp === "function" ? i18ncp("%1 file", "%1 files", files, files) : (files + (files === 1 ? " file" : " files"));
        return page.formatBytes(page.usage.mediaBytes) + " · " + count;
    }

    function reloadUsage() {
        if (typeof storageModel.storageUsage !== "function")
            return;
        try {
            const parsed = JSON.parse(storageModel.storageUsage() || "{}");
            if (parsed && parsed.dbPath !== undefined)
                page.usage = parsed;
        } catch (e) {}
    }

    Component.onCompleted: page.reloadUsage()

    FormCard.FormHeader {
        title: i18nc("@title:group", "Usage")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            id: dbValue
            objectName: "storageDbValue"
            text: i18nc("@label", "Database and history")
            description: page.formatBytes(page.usage.dbBytes)
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormTextDelegate {
            id: mediaValue
            objectName: "storageMediaValue"
            text: i18nc("@label", "Media cache")
            description: page.mediaUsageText()
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Cache")
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            objectName: "clearCacheButton"
            icon.name: "edit-delete"
            text: i18nc("@action:button", "Clear media cache")
            description: i18nc("@info", "Removes downloaded media files. Your history stays — media downloads again when opened.")
            Accessible.name: i18nc("@info:accessibility", "Clear media cache")
            onClicked: clearCacheDialog.open()
        }
    }

    Kirigami.Dialog {
        id: clearCacheDialog
        objectName: "clearCacheDialog"
        title: i18nc("@title", "Clear media cache?")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 22
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: i18nc("@info", "Downloaded media files will be removed from this device. Your message history stays; media downloads again when you open it.")
            }
        }

        footer: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.Button {
                objectName: "clearCacheCancelButton"
                Layout.fillWidth: true
                text: i18nc("@action:button", "Cancel")
                onClicked: clearCacheDialog.close()
            }

            QQC2.Button {
                objectName: "clearCacheConfirmButton"
                Layout.fillWidth: true
                icon.name: "edit-delete"
                text: i18nc("@action:button", "Clear cache")
                Accessible.name: i18nc("@info:accessibility", "Confirm clear media cache")
                onClicked: {
                    clearCacheDialog.close();
                    if (typeof storageModel.clearMediaCache === "function")
                        storageModel.clearMediaCache(page.usage.dbPath ?? "");
                    page.reloadUsage();
                }
            }
        }
    }
}
