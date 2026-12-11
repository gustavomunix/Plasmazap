// SPDX-License-Identifier: GPL-3.0-or-later
// Offline logged-out screen (T52, decision D3): a server logout is
// non-destructive — history stays on this device and can be read
// offline (sending stays off via AppController.canSend); pairing
// again restores the account. The persisted reason comes from the
// controller error text.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    signal pairAgainRequested()
    signal readOfflineRequested()

    readonly property string reasonText: AppController.errorText ?? ""

    title: i18nc("@title", "Signed out")

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        anchors.centerIn: parent
        width: Math.min(parent.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 24)

        Kirigami.Icon {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 3
            Layout.preferredHeight: Kirigami.Units.gridUnit * 3
            source: "network-offline"
            Accessible.name: i18nc("@info:accessibility", "Offline")
        }

        Kirigami.Heading {
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            level: 1
            text: i18nc("@title", "You're signed out")
        }

        QQC2.Label {
            objectName: "loggedOutReason"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
            visible: page.reasonText !== ""
            text: page.reasonText
            color: Kirigami.Theme.disabledTextColor
        }

        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
            text: i18nc("@info", "Your chats are still on this device. You can read your history offline, but sending is unavailable until you link this device again.")
        }

        QQC2.Button {
            objectName: "readOfflineButton"
            Layout.alignment: Qt.AlignHCenter
            icon.name: "document-open"
            text: i18nc("@action:button", "Read local history offline")
            Accessible.name: i18nc("@info:accessibility", "Read local history offline")
            onClicked: page.readOfflineRequested()
        }

        QQC2.Button {
            objectName: "pairAgainButton"
            Layout.alignment: Qt.AlignHCenter
            icon.name: "view-barcode-qr"
            text: i18nc("@action:button", "Pair again")
            Accessible.name: i18nc("@info:accessibility", "Pair this device again")
            onClicked: page.pairAgainRequested()
        }
    }
}
