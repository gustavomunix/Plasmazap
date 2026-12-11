// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Contact/group info page over the F2a JSON contract: ChatListModel
// contactInfo(jid) returns {jid, displayName, phone, about, avatarUrl,
// isGroup, blocked, isBusiness, participantCount}. A keyless payload
// (no database published) keeps the placeholder instead of binding
// undefined keys. Narrow shells only: wide shells open
// ContactInfoDialog (Kaidan openOverlay idiom) via ReadyPage.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: root

    // Jid this page shows details for (set by ReadyPage.openContactInfo).
    property string contactJid: ""
    // Backend payload (F2a keys) or null while contactInfo is unavailable.
    property var info: null
    // T54: forwarded content actions for the shell.
    signal mediaGridRequested()
    signal savedNameEdited(string name)

    ChatListModel {
        id: chatModel
        objectName: "infoChatModel"
    }

    function reload() {
        root.info = null;
        if (root.contactJid === "" || typeof chatModel.contactInfo !== "function")
            return;
        try {
            // A keyless payload ("{}" without a database) is no info: keep
            // the placeholder instead of binding undefined keys.
            const payload = JSON.parse(chatModel.contactInfo(root.contactJid));
            root.info = (payload && payload.jid) ? payload : null;
        } catch (e) {
            console.warn("Contact info: cannot parse backend payload");
        }
    }

    onContactJidChanged: root.reload()
    Component.onCompleted: root.reload()

    title: root.info !== null && root.info.displayName !== "" ? root.info.displayName : i18nc("@title", "Contact info")

    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 2
        visible: root.info === null
        icon.name: "user-identity"
        text: i18nc("@info", "No contact details yet")
        explanation: i18nc("@info", "Contact details are not available yet.")
    }

    ContactInfoContent {
        width: root.width
        info: root.info
        onMediaGridRequested: root.mediaGridRequested()
        onSavedNameEdited: (name) => root.savedNameEdited(name)
    }
}
