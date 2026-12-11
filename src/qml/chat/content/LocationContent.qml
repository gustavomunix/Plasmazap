// SPDX-License-Identifier: GPL-3.0-or-later
// Location card (Kaidan GeoLocationPreview structure: icon plus label):
// place name, coordinates and an "Open in maps" button launching the
// OSM link (built by `backend::structured::maps_url`) externally.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: root

    property string placeName: ""
    property string address: ""
    property double latitude: 0
    property double longitude: 0
    property string mapsUrl: ""
    property bool liveLocation: false

    spacing: Kirigami.Units.smallSpacing

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Icon {
            Layout.alignment: Qt.AlignTop
            implicitWidth: Kirigami.Units.iconSizes.medium
            implicitHeight: Kirigami.Units.iconSizes.medium
            source: "mark-location"
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font.weight: Font.Medium
                text: root.placeName !== "" ? root.placeName : i18nc("@info", "Location")
            }

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                visible: root.address !== ""
                color: Kirigami.Theme.disabledTextColor
                text: root.address
            }

            QQC2.Label {
                Layout.fillWidth: true
                font: Kirigami.Theme.smallFont
                color: root.mapsUrl !== "" ? Kirigami.Theme.linkColor : Kirigami.Theme.disabledTextColor
                text: i18nc("@info", "%1, %2", root.latitude.toFixed(5), root.longitude.toFixed(5))
                Accessible.name: i18nc("@info:accessibility", "Open location in maps")

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    enabled: root.mapsUrl !== ""
                    onClicked: Qt.openUrlExternally(root.mapsUrl)
                }
            }

            QQC2.Label {
                objectName: "liveLocationLabel"
                Layout.fillWidth: true
                visible: root.liveLocation
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.highlightColor
                text: i18nc("@info", "Live location")
            }
        }
    }

    QQC2.Button {
        Layout.fillWidth: true
        visible: root.mapsUrl !== ""
        icon.name: "mark-location"
        text: i18nc("@action:button", "Open in maps")
        Accessible.name: i18nc("@action:button", "Open location in maps")
        onClicked: Qt.openUrlExternally(root.mapsUrl)
    }
}
