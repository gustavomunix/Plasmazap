// SPDX-License-Identifier: GPL-3.0-or-later
// Business display-only card (T46): template/buttons/list/interactive
// projections from the `richData` role (`header`/`footer`/`buttons`
// decoded from the display blob, W2/T14). Buttons render disabled
// with an honest notice — no business action is ever dispatched from
// here; a received product shows a simple card, and payment rows are
// information-only.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: root

    property string header: ""
    property string body: ""
    property string footer: ""
    // Button labels (`richData.buttons`); display-only downstream.
    property var buttons: []
    // Received-product card fields (kind `product`), "" when absent.
    property string productName: ""
    property string productPrice: ""
    // Kind `payment`: purely informative, never actionable.
    property bool isPayment: false

    spacing: Kirigami.Units.smallSpacing

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        visible: root.header !== ""
        font.weight: Font.Medium
        text: root.header
    }

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        visible: root.body !== ""
        text: root.body
    }

    // Received product card (T46): icon + name + price, no actions.
    RowLayout {
        objectName: "businessProduct"
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        visible: root.productName !== ""

        Kirigami.Icon {
            Layout.alignment: Qt.AlignTop
            implicitWidth: Kirigami.Units.iconSizes.medium
            implicitHeight: Kirigami.Units.iconSizes.medium
            source: "document-send"
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font.weight: Font.Medium
                text: root.productName
            }

            QQC2.Label {
                Layout.fillWidth: true
                visible: root.productPrice !== ""
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.disabledTextColor
                text: root.productPrice
            }
        }
    }

    Repeater {
        model: root.buttons

        delegate: QQC2.Button {
            required property var modelData

            Layout.fillWidth: true
            enabled: false
            text: String(modelData)
            Accessible.name: String(modelData)
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Business buttons are not available here")
            QQC2.ToolTip.visible: hovered
        }
    }

    QQC2.Label {
        objectName: "businessNotice"
        Layout.fillWidth: true
        visible: root.buttons.length > 0 || root.isPayment
        font: Kirigami.Theme.smallFont
        color: Kirigami.Theme.disabledTextColor
        text: root.isPayment ? i18nc("@info", "Payment — information only") : i18nc("@info", "Buttons aren't available for business messages here")
    }

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        visible: root.footer !== ""
        font: Kirigami.Theme.smallFont
        color: Kirigami.Theme.disabledTextColor
        text: root.footer
    }
}
