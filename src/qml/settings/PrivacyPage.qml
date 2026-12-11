// SPDX-License-Identifier: GPL-3.0-or-later
// Privacy settings (WhatsApp macOS Privacy section): one FormCard
// combo row per setting, bound to the Task-29 PrivacyModel. The
// combo idiom follows Kaidan AccountDetailsContent.qml (object model
// with display/value roles, currentIndex from the current value,
// write-back on activation only) and its FormComboBoxDelegate.qml
// indexOf workaround for array models. Rows never write
// optimistically: activation sends setSetting and the displayed
// value only moves when the model's settingsChanged lands.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Privacy")

    // Shell navigation: the blocked-contacts entry switches the shell
    // to the Blocklist section (ReadyPage owns section routing).
    signal blocklistRequested

    PrivacyModel {
        id: nativePrivacyModel
        objectName: "nativePrivacyModel"
    }

    // Probe seam (Task 28 resultsModel idiom): runtime probes
    // substitute a fake backend { setting(category),
    // setSetting(category, value) }; null in production.
    property var backendModel: null
    readonly property var backend: page.backendModel !== null ? page.backendModel : nativePrivacyModel

    function syncSettings() {
        lastSeenCombo.sync();
        onlineCombo.sync();
        profilePhotoCombo.sync();
        aboutCombo.sync();
        groupsCombo.sync();
        readReceiptsCombo.sync();
    }

    Connections {
        target: nativePrivacyModel
        function onSettingsChanged() {
            page.syncSettings();
        }
    }

    Component.onCompleted: {
        page.syncSettings();
        nativePrivacyModel.refreshSettings();
    }

    // One privacy row (T55): values come from the backend's
    // crate-proved valid list per category; a category the server
    // has not sent yet renders its unavailable state instead of an
    // empty combo (honest unknown, D4).
    component PrivacyCombo: ColumnLayout {
        id: combo

        required property string category
        // Effective backend (native PrivacyModel or probe fake),
        // passed in explicitly: inline components do not reliably
        // see the outer page's ids (probed, Task 30).
        required property var backendModel
        property string text: ""
        property string description: ""
        property string wireValue: ""

        readonly property bool available: combo.backendModel && typeof combo.backendModel.settingAvailable === "function"
            ? combo.backendModel.settingAvailable(combo.category) : true
        readonly property int count: innerCombo.count
        readonly property var valueList: {
            if (combo.backendModel && typeof combo.backendModel.validValues === "function") {
                // Real bridge returns a CSV string; fakes may return arrays.
                const raw = combo.backendModel.validValues(combo.category);
                const values = Array.isArray(raw) ? raw : String(raw || "").split(",").filter(v => v !== "");
                if (values.length > 0)
                    return values.map(v => ({ display: combo.labelFor(v), value: v }));
            }
            return [
                { display: combo.labelFor("all"), value: "all" },
                { display: combo.labelFor("contacts"), value: "contacts" },
                { display: combo.labelFor("none"), value: "none" }
            ];
        }

        function labelFor(v) {
            const labels = {
                "all": "Everyone",
                "contacts": "My contacts",
                "contact_blacklist": "My contacts except…",
                "none": "Nobody",
                "match_last_seen": "Same as last seen",
                "known": "Known",
                "off": "Off",
                "on_standard": "Standard"
            };
            const label = labels[v] ?? v;
            return typeof i18nc === "function" ? i18nc("@item:inlistbox", label) : label;
        }

        function sync() {
            combo.wireValue = combo.backendModel.setting(combo.category);
            innerCombo.currentIndex = combo.indexOf(combo.wireValue);
        }

        // Kaidan FormComboBoxDelegate.qml: its indexOfValue does
        // not work with an array-based model, so find the entry
        // here; non-array models keep the inherited lookup.
        function indexOf(value) {
            if (Array.isArray(innerCombo.model))
                return innerCombo.model.findIndex(entry => entry.value === value);
            return innerCombo.indexOfValue(value);
        }

        spacing: 0

        FormCard.FormComboBoxDelegate {
            id: innerCombo
            Layout.fillWidth: true
            visible: combo.available
            text: combo.text
            description: combo.description
            model: combo.valueList
            textRole: "display"
            valueRole: "value"
            Accessible.name: combo.text
            onActivated: {
                if (currentValue !== combo.wireValue)
                    combo.backendModel.setSetting(combo.category, currentValue);
                currentIndex = combo.indexOf(combo.wireValue);
            }
        }

        QQC2.Label {
            objectName: combo.category + "Unavailable"
            Layout.fillWidth: true
            visible: !combo.available
            wrapMode: Text.Wrap
            color: Kirigami.Theme.disabledTextColor
            font: Kirigami.Theme.smallFont
            text: i18nc("@info", "Not available yet — this setting syncs from your phone.")
            Accessible.name: i18nc("@info:accessibility", "Setting not available yet")
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Encryption")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@label", "End-to-end encryption")
            description: i18nc("@info", "Messages are encrypted on your devices. Verify a contact with their security code in their contact info.")
            icon.name: "lock-symbolic"
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Last seen and online")
    }

    FormCard.FormCard {
        PrivacyCombo {
            id: lastSeenCombo
            objectName: "lastSeenCombo"
            backendModel: page.backend
            category: "last"
            text: i18nc("@label", "Last seen")
            description: i18nc("@info", "Who can see when you were last active")
        }

        PrivacyCombo {
            id: onlineCombo
            objectName: "onlineCombo"
            backendModel: page.backend
            category: "online"
            text: i18nc("@label", "Online")
            description: i18nc("@info", "Who can see when you are online")
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Who can see my details")
    }

    FormCard.FormCard {
        PrivacyCombo {
            id: profilePhotoCombo
            objectName: "profilePhotoCombo"
            backendModel: page.backend
            category: "profile"
            text: i18nc("@label", "Profile photo")
            description: i18nc("@info", "Who can see your profile photo")
        }

        // The pinned crate documents this category as the
        // about/status-text visibility (wacore iq privacy), so one
        // row covers both macOS entries; there is no second wire
        // category for about text.
        PrivacyCombo {
            id: aboutCombo
            objectName: "aboutCombo"
            backendModel: page.backend
            category: "status"
            text: i18nc("@label", "About and status")
            description: i18nc("@info", "Who can see your about and status text")
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Groups and messages")
    }

    FormCard.FormCard {
        PrivacyCombo {
            id: groupsCombo
            objectName: "groupsCombo"
            backendModel: page.backend
            category: "groupadd"
            text: i18nc("@label", "Groups")
            description: i18nc("@info", "Who can add you to groups")
        }

        PrivacyCombo {
            id: readReceiptsCombo
            objectName: "readReceiptsCombo"
            backendModel: page.backend
            category: "readreceipts"
            text: i18nc("@label", "Read receipts")
            description: i18nc("@info", "Send read receipts in chats you participate in")
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Blocked contacts")
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            text: i18nc("@action:button", "Blocked contacts")
            description: i18nc("@info", "See and manage who you blocked")
            icon.name: "im-ban-user-symbolic"
            Accessible.name: i18nc("@info:accessibility", "Open blocklist")
            onClicked: page.blocklistRequested()
        }
    }
}
