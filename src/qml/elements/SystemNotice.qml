// SPDX-License-Identifier: GPL-3.0-or-later
// Centred system notice card (C-spec §9): the yellow E2EE card and the
// plain group/system notices share this one component. The warm tint comes
// from the theme (`neutralTextColor`) so Breeze light/dark keep working;
// no WhatsApp colours are copied. `maximumCardWidth` caps the card while
// the container stays full-width so ListView headers centre it.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Item {
    id: notice

    // Styled text; may carry one <a href> link (E2EE "learn more").
    property string text: ""
    property string iconName: "object-locked"
    // True for the warm E2EE-style card, false for the plain system card
    // (e.g. disappearing-messages notices).
    property bool highlighted: true
    property real maximumCardWidth: Kirigami.Units.gridUnit * 24

    signal linkActivated(string link)

    implicitHeight: contentRow.implicitHeight + Kirigami.Units.largeSpacing * 2

    Accessible.name: notice.text

    Kirigami.ShadowedRectangle {
        id: card

        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        width: Math.min(parent.width - Kirigami.Units.largeSpacing * 2, notice.maximumCardWidth)
        height: notice.implicitHeight

        // Warm card for E2EE, plain theme card for the rest. Both derive
        // from Theme roles only.
        color: notice.highlighted ? Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(Kirigami.Theme.neutralTextColor.r, Kirigami.Theme.neutralTextColor.g, Kirigami.Theme.neutralTextColor.b, 0.28)) : Kirigami.Theme.backgroundColor
        radius: Kirigami.Units.smallSpacing
        shadow.color: Qt.darker(color, 1.2)
        shadow.size: 4

        RowLayout {
            id: contentRow
            anchors.fill: parent
            anchors.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                Layout.alignment: Qt.AlignTop
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                source: notice.iconName
            }

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.textColor
                textFormat: Text.StyledText
                linkColor: Kirigami.Theme.linkColor
                text: notice.text
                onLinkActivated: (link) => notice.linkActivated(link)
            }
        }
    }
}
