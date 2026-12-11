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
    // T57 correction: parked call-waiting offer + group roster grid.
    property string waitingCallId: ""
    property string waitingPeer: ""
    property string rosterJson: "[]"
    property var roster: []
    readonly property bool isLive: card.callId !== ""
    readonly property bool hasWaiting: card.waitingCallId !== ""
    readonly property bool isGroup: card.roster.length > 1

    signal muteToggled(bool muted)
    signal endRequested()
    signal acceptRequested()
    signal declineRequested()
    signal cameraToggled(bool on)
    signal waitingAcceptRequested(string waitingCallId)
    signal waitingDeclineRequested(string waitingCallId)

    onRosterJsonChanged: {
        try {
            const parsed = JSON.parse(card.rosterJson || "[]");
            card.roster = Array.isArray(parsed) ? parsed : [];
        } catch (e) {
            card.roster = [];
        }
    }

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

            // T57 correction: call-waiting strip for the parked offer.
            Rectangle {
                objectName: "callWaitingStrip"
                Layout.fillWidth: true
                visible: !card.collapsed && card.hasWaiting
                implicitHeight: Kirigami.Units.gridUnit * 2
                color: Kirigami.Theme.alternateBackgroundColor
                radius: Kirigami.Units.smallSpacing

                RowLayout {
                    anchors.fill: parent
                    anchors.margins: Kirigami.Units.smallSpacing
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        text: i18nc("@info", "Another call is waiting")
                        Accessible.name: i18nc("@info:accessibility", "Call waiting: %1", card.waitingPeer)
                    }

                    QQC2.ToolButton {
                        objectName: "callWaitingAcceptButton"
                        icon.name: "call-start"
                        text: i18nc("@action:button", "Answer waiting call")
                        display: QQC2.AbstractButton.IconOnly
                        Accessible.name: i18nc("@info:accessibility", "Answer waiting call")
                        onClicked: card.waitingAcceptRequested(card.waitingCallId)
                    }

                    QQC2.ToolButton {
                        objectName: "callWaitingDeclineButton"
                        icon.name: "call-stop"
                        text: i18nc("@action:button", "Decline waiting call")
                        display: QQC2.AbstractButton.IconOnly
                        Accessible.name: i18nc("@info:accessibility", "Decline waiting call")
                        onClicked: card.waitingDeclineRequested(card.waitingCallId)
                    }
                }
            }

            // T57 correction: group roster grid from roster_json.
            GridView {
                id: rosterGrid
                objectName: "callRosterGrid"
                Layout.fillWidth: true
                Layout.preferredHeight: card.isGroup && !card.collapsed ? Kirigami.Units.gridUnit * 6 : 0
                visible: card.isGroup && !card.collapsed
                cellWidth: Kirigami.Units.gridUnit * 5
                cellHeight: Kirigami.Units.gridUnit * 2
                clip: true
                model: card.roster

                delegate: Rectangle {
                    id: rosterCell
                    required property var modelData
                    required property int index
                    width: rosterGrid.cellWidth - Kirigami.Units.smallSpacing
                    height: rosterGrid.cellHeight - Kirigami.Units.smallSpacing
                    color: Kirigami.Theme.alternateBackgroundColor
                    radius: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        anchors.centerIn: parent
                        width: parent.width
                        horizontalAlignment: Text.AlignHCenter
                        elide: Text.ElideRight
                        text: String(rosterCell.modelData ?? "")
                    }
                }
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
                    objectName: "callScreenShareButton"
                    icon.name: "monitor-symbolic"
                    text: i18nc("@action:button", "Share screen")
                    display: QQC2.AbstractButton.IconOnly
                    enabled: false
                    Accessible.name: i18nc("@info:accessibility", "Share screen (not yet supported)")
                    QQC2.ToolTip.text: i18nc("@info:tooltip", "Screen sharing is not available yet")
                    QQC2.ToolTip.visible: hovered
                }

                QQC2.ToolButton {
                    objectName: "callAddParticipantButton"
                    icon.name: "list-add-symbolic"
                    text: i18nc("@action:button", "Add participant")
                    display: QQC2.AbstractButton.IconOnly
                    enabled: false
                    Accessible.name: i18nc("@info:accessibility", "Add participant (not yet supported)")
                    QQC2.ToolTip.text: i18nc("@info:tooltip", "Adding participants is not available yet")
                    QQC2.ToolTip.visible: hovered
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
