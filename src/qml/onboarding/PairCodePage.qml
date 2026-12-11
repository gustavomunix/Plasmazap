// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    signal useOtherMethod()

    title: i18nc("@title", "Link with Phone Number")

    // True between requesting a code and its arrival/error (the
    // controller exposes no sending flag; the page owns this leg of
    // the state machine, labs-patterns T4).
    property bool sending: false

    // T52: honest wall-clock countdown from the controller expiry;
    // a live code past its expiry reads expired even when the
    // qrExhausted flag never fires.
    property int remaining: 0
    readonly property bool codeExpired: AppController.pairCode !== "" && AppController.pairExpiresAtMs > 0 && page.remaining === 0

    function refreshRemaining() {
        const expires = AppController.pairExpiresAtMs;
        page.remaining = expires > 0 ? Math.max(0, Math.ceil((expires - Date.now()) / 1000)) : 0;
    }

    Component.onCompleted: page.refreshRemaining()

    Timer {
        interval: 250
        repeat: true
        running: AppController.pairCode !== ""
        onTriggered: page.refreshRemaining()
    }

    function requestCode() {
        page.sending = true;
        AppController.startCodePairing(phoneField.text);
    }

    Connections {
        target: AppController
        function onPairCodeChanged() {
            if (AppController.pairCode !== "")
                page.sending = false;
        }
        function onErrorTextChanged() {
            if (AppController.errorText !== "")
                page.sending = false;
        }
        function onQrExhaustedChanged() {
            if (AppController.qrExhausted)
                page.sending = false;
        }
    }

    Kirigami.InlineMessage {
        objectName: "errorMessage"
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        type: Kirigami.MessageType.Error
        text: AppController.errorText
        visible: text !== ""
    }

    Kirigami.InlineMessage {
        objectName: "expiredMessage"
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        type: Kirigami.MessageType.Warning
        text: i18nc("@info", "This code has expired. Get a new code to link your phone.")
        visible: page.codeExpired || (AppController.qrExhausted && AppController.pairCode === "")
    }

    QQC2.Button {
        objectName: "getNewCodeButton"
        Layout.alignment: Qt.AlignHCenter
        visible: page.codeExpired
        icon.name: "view-refresh"
        text: i18nc("@action:button", "Get a new code")
        Accessible.name: i18nc("@info:accessibility", "Request a new pairing code")
        onClicked: page.requestCode()
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        FormCard.AbstractFormDelegate {
            background: null
            contentItem: QQC2.TextField {
                id: phoneField
                objectName: "phoneField"
                inputMethodHints: Qt.ImhDialableCharactersOnly
                placeholderText: i18nc("@info:placeholder", "Phone number with country code")
                Accessible.name: i18nc("@info:accessibility", "Phone number with country code")
                onAccepted: page.requestCode()
            }
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormButtonDelegate {
            objectName: "getCodeButton"
            icon.name: "dialog-ok"
            text: i18nc("@action:button", "Get code")
            enabled: phoneField.text.trim() !== "" && !page.sending
            onClicked: page.requestCode()
        }
    }

    FormCard.FormCard {
        objectName: "sendingState"
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: page.sending

        FormCard.AbstractFormDelegate {
            background: null
            contentItem: RowLayout {
                spacing: Kirigami.Units.largeSpacing

                QQC2.BusyIndicator {
                    Layout.alignment: Qt.AlignHCenter
                    running: page.sending
                }
                QQC2.Label {
                    Layout.alignment: Qt.AlignHCenter
                    text: i18nc("@info", "Sending code…")
                }
            }
        }
    }

    FormCard.FormCard {
        objectName: "codeCard"
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: AppController.pairCode !== ""

        FormCard.AbstractFormDelegate {
            background: null
            contentItem: ColumnLayout {
                spacing: Kirigami.Units.largeSpacing

                RowLayout {
                    Layout.alignment: Qt.AlignHCenter

                    Kirigami.Heading {
                        level: 1
                        textFormat: Text.PlainText
                        text: AppController.pairCode
                    }

                    QQC2.ToolButton {
                        objectName: "copyCodeButton"
                        icon.name: "edit-copy"
                        text: i18nc("@action:button", "Copy code")
                        display: QQC2.AbstractButton.IconOnly
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                        onClicked: {
                            clipboardHelper.text = AppController.pairCode;
                            clipboardHelper.selectAll();
                            clipboardHelper.copy();
                        }
                    }
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    horizontalAlignment: Text.AlignHCenter
                    text: i18nc("@info", "On your phone open WhatsApp → Linked devices → Link with phone number, and enter this code.")
                }

                QQC2.Label {
                    objectName: "pairCodeCountdown"
                    Layout.alignment: Qt.AlignHCenter
                    visible: !page.codeExpired && page.remaining > 0
                    text: i18ncp("@info", "The code expires in %1 second.", "The code expires in %1 seconds.", page.remaining)
                }
            }
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        FormCard.FormButtonDelegate {
            icon.name: "view-barcode-qr"
            text: i18nc("@action:button", "Link with QR code instead")
            onClicked: page.useOtherMethod()
        }
    }

    // Hidden helper: copies `pairCode` via selectAll()/copy() since there is no
    // QML-only clipboard write API in this stack; exercised manually, not by smoke tests.
    TextEdit {
        id: clipboardHelper
        visible: false
    }
}
