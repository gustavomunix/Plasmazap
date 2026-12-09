// SPDX-License-Identifier: GPL-3.0-or-later
// Order bubble card (Task 34): WhatsApp order-message idiom on the
// Kaidan bubble structure — cart icon, title/message, a status pill,
// item count and total from the `richData`/`orderId`/`orderStatus`
// model roles. The refresh button rides `refreshRequested`
// (M-I6: ChatPage drives `fetchOrder` through the delegate).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: root

    property string orderId: ""
    property string orderStatus: ""
    property string title: ""
    property string message: ""
    property int itemCount: 0
    property string totalText: ""

    signal refreshRequested()

    function statusText() {
        switch (root.orderStatus) {
        case "ACCEPTED":
            return i18nc("@info", "Accepted");
        case "DECLINED":
            return i18nc("@info", "Declined");
        case "INQUIRY":
            return i18nc("@info", "Inquiry");
        default:
            return root.orderStatus;
        }
    }

    spacing: Kirigami.Units.smallSpacing

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.largeSpacing

        Kirigami.Icon {
            Layout.alignment: Qt.AlignTop
            Layout.preferredWidth: Kirigami.Units.iconSizes.large
            Layout.preferredHeight: Kirigami.Units.iconSizes.large
            source: "amarok_cart_view"
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing / 2

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font.weight: Font.Medium
                elide: Text.ElideRight
                maximumLineCount: 2
                text: root.title !== "" ? root.title : i18nc("@info", "Order")
            }

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.disabledTextColor
                text: root.message
                visible: root.message !== ""
            }
        }

        // Status pill (Kaidan ChatInfo pill idiom: radius height / 2).
        Rectangle {
            Layout.alignment: Qt.AlignTop
            radius: height / 2
            color: Kirigami.Theme.alternateBackgroundColor
            implicitWidth: statusLabel.implicitWidth + Kirigami.Units.smallSpacing * 2
            implicitHeight: statusLabel.implicitHeight + Kirigami.Units.smallSpacing / 2
            visible: root.orderStatus !== ""

            QQC2.Label {
                id: statusLabel
                anchors.centerIn: parent
                font: Kirigami.Theme.smallFont
                text: root.statusText()
            }
        }
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.largeSpacing

        QQC2.Label {
            font: Kirigami.Theme.smallFont
            color: Kirigami.Theme.disabledTextColor
            text: root.itemCount === 1 ? i18nc("@info", "1 item") : i18nc("@info", "%1 items", root.itemCount)
            visible: root.itemCount > 0
        }

        Item {
            Layout.fillWidth: true
        }

        QQC2.Label {
            font.weight: Font.Medium
            text: root.totalText
            visible: root.totalText !== ""
        }

        QQC2.ToolButton {
            objectName: "orderRefreshButton"
            icon.name: "view-refresh"
            text: i18nc("@action:button", "Refresh order")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@info:accessibility", "Refresh order status")
            onClicked: root.refreshRequested()
        }
    }
}
