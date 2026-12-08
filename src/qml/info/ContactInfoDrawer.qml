// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Contact/group info page over the F2a JSON contract: ChatListModel
// contactInfo(jid) returns {jid, displayName, phone, about, avatarUrl,
// isGroup, blocked, isBusiness, participantCount}. Until that invokable
// lands, the typeof guard keeps this page loadable with a placeholder
// instead of failing.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

Kirigami.ScrollablePage {
    id: root

    // Jid this page shows details for (set by ReadyPage.openContactInfo).
    property string contactJid: ""
    // Backend payload (F2a keys) or null while contactInfo is unavailable.
    property var info: null

    ChatListModel {
        id: chatModel
        objectName: "infoChatModel"
    }

    function reload() {
        root.info = null;
        if (root.contactJid === "" || typeof chatModel.contactInfo !== "function")
            return;
        try {
            root.info = JSON.parse(chatModel.contactInfo(root.contactJid));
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

    ColumnLayout {
        width: root.width
        visible: root.info !== null
        spacing: Kirigami.Units.smallSpacing

        Elements.Avatar {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: Kirigami.Units.largeSpacing * 2
            Layout.preferredWidth: Kirigami.Units.gridUnit * 5
            Layout.preferredHeight: Kirigami.Units.gridUnit * 5
            avatarUrl: root.info !== null ? root.info.avatarUrl : ""
            displayName: root.info !== null ? root.info.displayName : ""
            isGroup: root.info !== null ? root.info.isGroup : false
        }

        Kirigami.Heading {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            level: 2
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideMiddle
            text: root.info !== null ? root.info.displayName : ""
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            color: Kirigami.Theme.disabledTextColor
            text: root.info !== null ? root.info.phone : ""
            visible: root.info !== null && root.info.phone !== ""
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: root.info !== null ? root.info.about : ""
            visible: root.info !== null && root.info.about !== ""
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            visible: root.info !== null && (root.info.isBusiness || root.info.blocked || root.info.isGroup)
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            horizontalAlignment: Text.AlignHCenter
            color: Kirigami.Theme.disabledTextColor
            font: Kirigami.Theme.smallFont
            text: root.info !== null && root.info.isGroup ? i18nc("@info", "%1 participants", root.info.participantCount) : ""
            visible: root.info !== null && root.info.isGroup
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            horizontalAlignment: Text.AlignHCenter
            color: Kirigami.Theme.disabledTextColor
            font: Kirigami.Theme.smallFont
            text: i18nc("@info", "Business account")
            visible: root.info !== null && root.info.isBusiness
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            horizontalAlignment: Text.AlignHCenter
            color: Kirigami.Theme.disabledTextColor
            font: Kirigami.Theme.smallFont
            text: i18nc("@info", "Blocked")
            visible: root.info !== null && root.info.blocked
        }
    }
}
