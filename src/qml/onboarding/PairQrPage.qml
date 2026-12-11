// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    signal useOtherMethod()

    property int remaining: 0
    readonly property bool hasCode: AppController.qrSide > 0
    readonly property bool needsRefresh: AppController.qrExhausted || (hasCode && remaining === 0)

    title: i18nc("@title", "Link with QR Code")

    // T52: honest wall-clock countdown from the controller expiry
    // (issued_at + timeout), never a local decrement that drifts.
    readonly property int totalSecs: AppController.qrTimeoutSecs > 0 ? AppController.qrTimeoutSecs
        : Math.max(1, Math.round((AppController.qrExpiresAtMs - AppController.qrIssuedAtMs) / 1000))
    readonly property bool lowTime: page.hasCode && page.totalSecs > 0 && page.remaining > 0
        && page.remaining / page.totalSecs < 0.25

    function refreshRemaining() {
        const expires = AppController.qrExpiresAtMs;
        page.remaining = expires > 0 ? Math.max(0, Math.ceil((expires - Date.now()) / 1000))
                                     : AppController.qrTimeoutSecs;
    }

    Component.onCompleted: {
        AppController.startQrPairing();
        page.refreshRemaining();
    }

    Connections {
        target: AppController
        function onQrModulesChanged() {
            qr.requestPaint();
            page.refreshRemaining();
        }
        function onQrTimeoutSecsChanged() {
            page.refreshRemaining();
        }
        function onQrExpiresAtMsChanged() {
            page.refreshRemaining();
        }
    }

    Timer {
        interval: 250
        repeat: true
        running: page.hasCode
        onTriggered: page.refreshRemaining()
    }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            text: AppController.errorText
            visible: text !== ""
        }

        // T52: numbered linking steps.
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                text: i18nc("@info", "1. On your phone, open WhatsApp and go to Settings → Linked devices.")
            }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                text: i18nc("@info", "2. Tap Link a device.")
            }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                text: i18nc("@info", "3. Scan this code.")
            }
        }

        Canvas {
            id: qr
            Accessible.role: Accessible.Graphic
            Accessible.name: i18nc("@info:accessibility", "QR code to link this device to your WhatsApp account. Scan it with your phone.")

            readonly property int quietZone: 4
            readonly property bool textIsDark: Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.textColor) === Kirigami.ColorUtils.Dark
            readonly property color darkColor: textIsDark ? Kirigami.Theme.textColor : Kirigami.Theme.backgroundColor
            readonly property color lightColor: textIsDark ? Kirigami.Theme.backgroundColor : Kirigami.Theme.textColor

            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 14
            Layout.preferredHeight: Kirigami.Units.gridUnit * 14
            visible: page.hasCode
            opacity: page.needsRefresh ? 0.3 : 1

            onDarkColorChanged: requestPaint()
            onLightColorChanged: requestPaint()

            onPaint: {
                const ctx = getContext("2d");
                ctx.fillStyle = lightColor;
                ctx.fillRect(0, 0, width, height);
                const side = AppController.qrSide;
                const modules = AppController.qrModules;
                if (side <= 0 || modules.length !== side * side)
                    return;
                const cell = Math.min(width, height) / (side + 2 * quietZone);
                ctx.fillStyle = darkColor;
                for (let row = 0; row < side; ++row) {
                    for (let col = 0; col < side; ++col) {
                        if (modules[row * side + col] === "1")
                            ctx.fillRect((col + quietZone) * cell, (row + quietZone) * cell, Math.ceil(cell), Math.ceil(cell));
                    }
                }
            }
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            visible: !page.hasCode && !page.needsRefresh

            QQC2.BusyIndicator {
                running: parent.visible
            }

            QQC2.Label {
                text: i18nc("@info", "Waiting for a code…")
                Accessible.name: i18nc("@info:accessibility", "Waiting for a pairing code.")
            }
        }

        QQC2.Label {
            Layout.alignment: Qt.AlignHCenter
            visible: page.hasCode && !page.needsRefresh
            text: i18ncp("@info", "The code expires in %1 second.", "The code expires in %1 seconds.", page.remaining)
            Accessible.name: i18ncp("@info:accessibility", "The pairing code expires in %1 second.", "The pairing code expires in %1 seconds.", page.remaining)
        }

        QQC2.ProgressBar {
            objectName: "qrProgressBar"
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 14
            visible: page.hasCode && !page.needsRefresh
            from: 0
            to: 1
            value: page.totalSecs > 0 ? page.remaining / page.totalSecs : 0
            Accessible.name: i18nc("@info:accessibility", "Pairing code lifetime remaining")
        }

        Kirigami.InlineMessage {
            objectName: "qrLowTimeWarning"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: page.lowTime && !page.needsRefresh
            text: i18nc("@info", "This code expires very soon. If it expires, refresh it and scan the new code.")
        }

        QQC2.Button {
            Layout.alignment: Qt.AlignHCenter
            visible: page.needsRefresh
            icon.name: "view-refresh"
            text: i18nc("@action:button", "Refresh code")
            onClicked: AppController.startQrPairing()
        }

        QQC2.Button {
            Layout.alignment: Qt.AlignHCenter
            flat: true
            icon.name: "phone"
            text: i18nc("@action:button", "Link with phone number instead")
            onClicked: page.useOtherMethod()
        }
    }
}
