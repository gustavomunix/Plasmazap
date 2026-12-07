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

    function requestCode() {
        AppController.startCodePairing(phoneField.text);
    }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        type: Kirigami.MessageType.Error
        text: AppController.errorText
        visible: text !== ""
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        FormCard.AbstractFormDelegate {
            background: null
            contentItem: QQC2.TextField {
                id: phoneField
                inputMethodHints: Qt.ImhDialableCharactersOnly
                placeholderText: i18nc("@info:placeholder", "Phone number with country code")
                Accessible.name: i18nc("@info:accessibility", "Phone number with country code")
                onAccepted: page.requestCode()
            }
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormButtonDelegate {
            icon.name: "dialog-ok"
            text: i18nc("@action:button", "Get code")
            enabled: phoneField.text.trim() !== ""
            onClicked: page.requestCode()
        }
    }

    FormCard.FormCard {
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
