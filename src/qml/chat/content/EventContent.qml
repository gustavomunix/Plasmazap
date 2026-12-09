// SPDX-License-Identifier: GPL-3.0-or-later
// Event card (WhatsApp event idiom on Kaidan bubble structure): name,
// date range, location and join link from the `richData` model role,
// plus Going/Maybe/Declined RSVP buttons. Respond sends are scoped
// out (M-I4 backlog: no session wrapper/command exists yet), so the
// buttons stay honestly disabled with a "Not available yet" tooltip
// instead of dead clicks; `respondRequested` remains for the send lot.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: root

    property string eventName: ""
    property string description: ""
    // Epoch milliseconds (`richData.startMs` / `richData.endMs`, -1 unset).
    property double startMs: -1
    property double endMs: -1
    property string locationName: ""
    property string joinLink: ""
    // Sealed RSVP counts (`richData.going` / `maybe` / `declined`).
    property int goingCount: 0
    property int maybeCount: 0
    property int declinedCount: 0
    // Our own latest response ("going", "maybe", "declined", "").
    property string myResponse: ""

    signal respondRequested(string response)

    function dateLabel(ms) {
        if (ms < 0)
            return "";
        return Qt.formatDateTime(new Date(ms), Qt.SystemLocaleLongDate);
    }

    spacing: Kirigami.Units.smallSpacing

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Icon {
            Layout.alignment: Qt.AlignTop
            implicitWidth: Kirigami.Units.iconSizes.smallMedium
            implicitHeight: Kirigami.Units.iconSizes.smallMedium
            source: "appointment-new"
        }

        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            font.weight: Font.Medium
            text: root.eventName !== "" ? root.eventName : i18nc("@info", "Event")
        }
    }

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        visible: root.description !== ""
        color: Kirigami.Theme.disabledTextColor
        text: root.description
    }

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        visible: root.startMs >= 0
        font: Kirigami.Theme.smallFont
        text: root.endMs >= 0 ? i18nc("@info", "%1 – %2", root.dateLabel(root.startMs), root.dateLabel(root.endMs)) : root.dateLabel(root.startMs)
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        visible: root.locationName !== ""

        Kirigami.Icon {
            implicitWidth: Kirigami.Units.iconSizes.small
            implicitHeight: Kirigami.Units.iconSizes.small
            source: "mark-location"
        }

        QQC2.Label {
            Layout.fillWidth: true
            elide: Text.ElideRight
            maximumLineCount: 2
            font: Kirigami.Theme.smallFont
            text: root.locationName
        }
    }

    QQC2.Label {
        Layout.fillWidth: true
        elide: Text.ElideRight
        maximumLineCount: 1
        visible: root.joinLink !== ""
        font: Kirigami.Theme.smallFont
        color: Kirigami.Theme.highlightColor
        text: root.joinLink
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Repeater {
            model: [
                { response: "going", label: i18nc("@action:button", "Going"), count: root.goingCount },
                { response: "maybe", label: i18nc("@action:button", "Maybe"), count: root.maybeCount },
                { response: "declined", label: i18nc("@action:button", "Declined"), count: root.declinedCount }
            ]

            delegate: QQC2.Button {
                required property var modelData

                Layout.fillWidth: true
                checkable: true
                checked: root.myResponse === modelData.response
                enabled: false
                text: modelData.count > 0 ? i18nc("@action:button", "%1 (%2)", modelData.label, modelData.count) : modelData.label
                Accessible.name: modelData.label
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Not available yet")
                QQC2.ToolTip.visible: hovered
                onClicked: root.respondRequested(modelData.response)
            }
        }
    }
}
