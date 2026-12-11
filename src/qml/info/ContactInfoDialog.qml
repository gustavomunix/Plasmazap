// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Contact/group details dialog (Kaidan ContactDetailsDialog/openOverlay
// idiom): a sane-size sheet with the same F2a payload as ContactInfoDrawer,
// closed by its Close button, Esc or a click outside. Destroyed on close
// (Kaidan elements/Dialog.qml idiom). Wide shells only: narrow shells push
// ContactInfoDrawer via ReadyPage.
import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.Dialog {
    id: root

    // Jid this dialog shows details for (set by ReadyPage.openContactInfo).
    property string contactJid: ""
    // Backend payload (F2a keys) or null while contactInfo is unavailable.
    property var info: null
    // T54: forwarded content actions for the shell.
    signal mediaGridRequested()
    signal savedNameEdited(string name)

    title: root.info !== null && root.info.displayName !== "" ? root.info.displayName : i18nc("@title", "Contact info")
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 24
    maximumWidth: preferredWidth
    standardButtons: Kirigami.Dialog.Close
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
    onClosed: root.destroy()

    ChatListModel {
        id: chatModel
        objectName: "infoDialogChatModel"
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

    Kirigami.PlaceholderMessage {
        implicitWidth: Kirigami.Units.gridUnit * 20
        visible: root.info === null
        icon.name: "user-identity"
        text: i18nc("@info", "No contact details yet")
        explanation: i18nc("@info", "Contact details are not available yet.")
    }

    ContactInfoContent {
        width: Kirigami.Units.gridUnit * 20
        info: root.info
        onMediaGridRequested: root.mediaGridRequested()
        onSavedNameEdited: (name) => root.savedNameEdited(name)
    }
}
