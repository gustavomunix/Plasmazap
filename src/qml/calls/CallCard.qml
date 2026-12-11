// SPDX-License-Identifier: GPL-3.0-or-later
// T57/W17: draggable in-call card (WN pattern, not OS PiP). Dragging
// clamps inside the parent; collapsing shrinks it to a pill. Video
// panes are honest placeholders until a capture/video-plane binding
// exists (Task 31/40 frames) — never fake frames.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Item {
    id: card
    objectName: "callCard"
    width: collapsed ? Kirigami.Units.gridUnit * 10 : Kirigami.Units.gridUnit * 20
    height: collapsed ? Kirigami.Units.gridUnit * 3 : Kirigami.Units.gridUnit * 16
    z: 60

    property string callId: ""
    property string peer: ""
    property string peerName: ""
    property string phase: ""
    property bool video: false
    property bool muted: false
    property bool collapsed: false
    readonly property bool isLive: card.callId !== ""

    signal muteToggled(bool muted)
    signal endRequested()
    signal acceptRequested()
    signal declineRequested()
    signal cameraToggled(bool on)

    function phaseLabel() {
        switch (card.phase) {
        case "outgoing": return i18nc("@info", "Calling…");
        case "incoming": return i18nc("@info", "Ringing…");
        case "ringing": return i18nc("@info", "Ringing…");
        case "active": return i18nc("@info", "On call");
        default: return card.phase;
        }
    }

    function clampToParent() {
        if (!parent)
            return;
        card.x = Math.max(0, Math.min(card.x, Math.max(0, parent.width - card.width)));
        card.y = Math.max(0, Math.min(card.y, Math.max(0, parent.height - card.height)));
    }

    onWidthChanged: card.clampToParent()
    onHeightChanged: card.clampToParent()

    Rectangle {
        anchors.fill: parent
        radius: Kirigami.Units.largeSpacing
        color: Kirigami.Theme.backgroundColor
        border.color: Kirigami.Theme.focusColor
        border.width: 1

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing

            MouseArea {
                id: dragArea
                objectName: "callCardDrag"
                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit * 2
                drag.target: card
                drag.axis: Drag.XAndYAxis
                onReleased: card.clampToParent()

                RowLayout {
                    anchors.fill: parent
                    spacing: Kirigami.Units.smallSpacing

                    Kirigami.Heading {
                        Layout.fillWidth: true
                        level: 3
                        elide: Text.ElideRight
                        text: card.peerName !== "" ? card.peerName : card.peer
                    }

                    QQC2.ToolButton {
                        icon.name: card.collapsed ? "go-up" : "go-down"
                        text: i18nc("@action:button", "Collapse call card")
                        display: QQC2.AbstractButton.IconOnly
                        Accessible.name: i18nc("@info:accessibility", "Collapse call card")
                        onClicked: card.collapsed = !card.collapsed
                    }
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                visible: !card.collapsed
                text: card.phaseLabel()
                color: Kirigami.Theme.disabledTextColor
            }

            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                visible: !card.collapsed && card.video
                color: Kirigami.Theme.alternateBackgroundColor
                radius: Kirigami.Units.smallSpacing

                QQC2.Label {
                    anchors.centerIn: parent
                    text: i18nc("@info", "Video is not available yet")
                    color: Kirigami.Theme.disabledTextColor
                }
            }

            RowLayout {
                Layout.fillWidth: true
                visible: !card.collapsed
                spacing: Kirigami.Units.smallSpacing

                QQC2.ToolButton {
                    id: muteButton
                    objectName: "callMuteButton"
                    icon.name: card.muted ? "audio-volume-muted" : "audio-volume-high"
                    text: i18nc("@action:button", "Mute")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Mute or unmute")
                    onClicked: {
                        card.muted = !card.muted;
                        card.muteToggled(card.muted);
                    }
                }

                QQC2.ToolButton {
                    id: cameraButton
                    objectName: "callCameraButton"
                    icon.name: "camera-web"
                    text: i18nc("@action:button", "Camera")
                    display: QQC2.AbstractButton.IconOnly
                    enabled: false
                    Accessible.name: i18nc("@info:accessibility", "Camera (not yet supported)")
                    QQC2.ToolTip.text: i18nc("@info:tooltip", "Camera is not available yet")
                    QQC2.ToolTip.visible: hovered
                    onClicked: card.cameraToggled(true)
                }

                QQC2.ToolButton {
                    objectName: "callAcceptButton"
                    icon.name: "call-start"
                    text: i18nc("@action:button", "Answer")
                    display: QQC2.AbstractButton.IconOnly
                    visible: card.phase === "incoming"
                    Accessible.name: i18nc("@info:accessibility", "Answer call")
                    onClicked: card.acceptRequested()
                }

                QQC2.ToolButton {
                    objectName: "callDeclineButton"
                    icon.name: "call-stop"
                    text: i18nc("@action:button", "Decline")
                    display: QQC2.AbstractButton.IconOnly
                    visible: card.phase === "incoming"
                    Accessible.name: i18nc("@info:accessibility", "Decline call")
                    onClicked: card.declineRequested()
                }

                QQC2.ToolButton {
                    id: endButton
                    objectName: "callEndButton"
                    icon.name: "call-stop"
                    text: i18nc("@action:button", "End call")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "End call")
                    onClicked: card.endRequested()
                }
            }
        }
    }
}
