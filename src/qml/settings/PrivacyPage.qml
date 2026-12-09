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

    // One privacy row: `wireValue` is the cached wire value for
    // `category` ("" while unfetched, shown as no selection).
    // Display is driven imperatively by sync() only: activation
    // sends the picked value but immediately restores the cached
    // index, so a rejected/failed write (no settingsChanged ever
    // lands) cannot leave an unaccepted value on screen. The
    // selection only moves when the delta lands and sync() runs.
    component PrivacyCombo: FormCard.FormComboBoxDelegate {
        id: combo

        required property string category
        // Effective backend (native PrivacyModel or probe fake),
        // passed in explicitly: inline components do not reliably
        // see the outer page's ids (probed, Task 30).
        required property var backendModel
        property string wireValue: ""

        function sync() {
            combo.wireValue = combo.backendModel.setting(combo.category);
            combo.currentIndex = combo.indexOf(combo.wireValue);
        }

        // Kaidan FormComboBoxDelegate.qml: its indexOfValue does
        // not work with an array-based model, so find the entry
        // here; non-array models keep the inherited lookup.
        function indexOf(value) {
            if (Array.isArray(combo.model))
                return combo.model.findIndex(entry => entry.value === value);
            return combo.indexOfValue(value);
        }

        textRole: "display"
        valueRole: "value"
        Accessible.name: text
        onActivated: {
            if (currentValue !== wireValue)
                combo.backendModel.setSetting(category, currentValue);
            currentIndex = indexOf(wireValue);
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
            model: [
                { display: i18nc("@item:inlistbox", "Everyone"), value: "all" },
                { display: i18nc("@item:inlistbox", "My contacts"), value: "contacts" },
                { display: i18nc("@item:inlistbox", "My contacts except…"), value: "contact_blacklist" },
                { display: i18nc("@item:inlistbox", "Nobody"), value: "none" }
            ]
        }

        PrivacyCombo {
            id: onlineCombo
            objectName: "onlineCombo"
            backendModel: page.backend
            category: "online"
            text: i18nc("@label", "Online")
            description: i18nc("@info", "Who can see when you are online")
            model: [
                { display: i18nc("@item:inlistbox", "Everyone"), value: "all" },
                { display: i18nc("@item:inlistbox", "Same as last seen"), value: "match_last_seen" }
            ]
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
            model: [
                { display: i18nc("@item:inlistbox", "Everyone"), value: "all" },
                { display: i18nc("@item:inlistbox", "My contacts"), value: "contacts" },
                { display: i18nc("@item:inlistbox", "My contacts except…"), value: "contact_blacklist" },
                { display: i18nc("@item:inlistbox", "Nobody"), value: "none" }
            ]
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
            model: [
                { display: i18nc("@item:inlistbox", "Everyone"), value: "all" },
                { display: i18nc("@item:inlistbox", "My contacts"), value: "contacts" },
                { display: i18nc("@item:inlistbox", "My contacts except…"), value: "contact_blacklist" },
                { display: i18nc("@item:inlistbox", "Nobody"), value: "none" }
            ]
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
            model: [
                { display: i18nc("@item:inlistbox", "Everyone"), value: "all" },
                { display: i18nc("@item:inlistbox", "My contacts"), value: "contacts" },
                { display: i18nc("@item:inlistbox", "My contacts except…"), value: "contact_blacklist" },
                { display: i18nc("@item:inlistbox", "Nobody"), value: "none" }
            ]
        }

        PrivacyCombo {
            id: readReceiptsCombo
            objectName: "readReceiptsCombo"
            backendModel: page.backend
            category: "readreceipts"
            text: i18nc("@label", "Read receipts")
            description: i18nc("@info", "Send read receipts in chats you participate in")
            model: [
                { display: i18nc("@item:inlistbox", "Everyone"), value: "all" },
                { display: i18nc("@item:inlistbox", "Nobody"), value: "none" }
            ]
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
