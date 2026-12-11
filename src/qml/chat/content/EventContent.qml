// SPDX-License-Identifier: GPL-3.0-or-later
// Event card (WhatsApp event idiom on Kaidan bubble structure): name,
// date range, location and join link from the `richData` model role,
// plus Going/Maybe/Declined RSVP buttons. T46: RSVP is live
// (`respondRequested` -> bridge RespondEvent with our counts/response
// from the store), and coordinates open the map externally.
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
    // Event coordinates (`richData.lat`/`lng`, 0 when unset) and the
    // backend-built maps link.
    property double latitude: 0
    property double longitude: 0
    property string mapsUrl: ""

    readonly property bool hasCoords: root.latitude !== 0 || root.longitude !== 0
    readonly property string effectiveMapsUrl: root.mapsUrl !== "" ? root.mapsUrl
        : (root.hasCoords ? "https://www.openstreetmap.org/?mlat=" + root.latitude + "&mlon=" + root.longitude + "#map=16/" + root.latitude + "/" + root.longitude : "")

    signal respondRequested(string response)
    // T46 remainder: open the per-guest RSVP list (store rows).
    signal guestsRequested()

    readonly property int totalResponses: root.goingCount + root.maybeCount + root.declinedCount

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
        objectName: "eventCoords"
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        visible: root.hasCoords

        Kirigami.Icon {
            implicitWidth: Kirigami.Units.iconSizes.small
            implicitHeight: Kirigami.Units.iconSizes.small
            source: "mark-location"
        }

        QQC2.Label {
            Layout.fillWidth: true
            elide: Text.ElideRight
            font: Kirigami.Theme.smallFont
            color: Kirigami.Theme.linkColor
            text: i18nc("@info", "%1, %2", root.latitude.toFixed(5), root.longitude.toFixed(5))
            Accessible.name: i18nc("@info:accessibility", "Open event location in maps")

            MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: Qt.openUrlExternally(root.effectiveMapsUrl)
            }
        }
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
                text: modelData.count > 0 ? i18nc("@action:button", "%1 (%2)", modelData.label, modelData.count) : modelData.label
                Accessible.name: modelData.label
                onClicked: root.respondRequested(modelData.response)
            }
        }
    }

    // T46 remainder: per-guest list over the event_responses rows.
    QQC2.Button {
        objectName: "eventGuestsButton"
        Layout.fillWidth: true
        visible: root.totalResponses > 0
        icon.name: "users"
        text: i18nc("@action:button", "View guests")
        Accessible.name: i18nc("@info:accessibility", "View event guests and their responses")
        onClicked: root.guestsRequested()
    }
}
