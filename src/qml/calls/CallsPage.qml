// SPDX-License-Identifier: GPL-3.0-or-later
// T57/W17: real calls page — All/Missed history (tap opens the
// conversation), join-by-link (honest refusal in the bridge until a
// backend command exists), create-link disabled with an explanation,
// and call-device selectors disabled until a capture binding exists.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Calls")

    signal chatOpenRequested(string chatJid)

    property bool missedOnly: false
    property var callItems: []

    function reloadHistory() {
        page.callItems = [];
        if (typeof CallsModel.callHistory !== "function")
            return;
        try {
            page.callItems = JSON.parse(CallsModel.callHistory(page.missedOnly, 100) || "[]");
        } catch (e) {
            page.callItems = [];
        }
    }

    function setMissedOnly(missed) {
        page.missedOnly = missed;
        page.reloadHistory();
    }

    function joinLink(link) {
        if (typeof CallsModel.joinCallLink === "function")
            CallsModel.joinCallLink(link);
    }

    Component.onCompleted: page.reloadHistory()

    ColumnLayout {
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.AbstractButton {
                objectName: "callsTabAll"
                text: i18nc("@action:button", "All")
                opacity: page.missedOnly ? 0.6 : 1
                onClicked: page.setMissedOnly(false)
            }
            QQC2.AbstractButton {
                objectName: "callsTabMissed"
                text: i18nc("@action:button", "Missed")
                opacity: page.missedOnly ? 1 : 0.6
                onClicked: page.setMissedOnly(true)
            }
        }

        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 2
            visible: page.callItems.length === 0
            icon.name: "call-start"
            text: i18nc("@info", "No calls yet")
            explanation: i18nc("@info", "Voice and video calls you make or receive appear here.")
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            Repeater {
                model: page.callItems
                delegate: QQC2.ItemDelegate {
                    id: callRow
                    objectName: "callHistoryRow"
                    required property var modelData
                    required property int index
                    Layout.fillWidth: true
                    text: (modelData.peerName || modelData.peer || "") + " · " + (modelData.durationLabel || "")
                    onClicked: page.chatOpenRequested(modelData.peer ?? "")
                }
            }
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            Layout.bottomMargin: Kirigami.Units.largeSpacing
        }

        Kirigami.Heading {
            level: 3
            text: i18nc("@title:group", "Join a call by link")
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.TextField {
                id: linkField
                objectName: "callLinkField"
                Layout.fillWidth: true
                placeholderText: i18nc("@info:placeholder", "Paste a call link")
                Accessible.name: i18nc("@info:accessibility", "Call link")
                onAccepted: page.joinLink(text)
            }

            QQC2.Button {
                objectName: "callLinkJoinButton"
                text: i18nc("@action:button", "Join")
                onClicked: page.joinLink(linkField.text)
            }
        }

        QQC2.Label {
            Layout.fillWidth: true
            visible: (CallsModel.errorText ?? CallsModel.error_text ?? "") !== ""
            text: CallsModel.errorText ?? CallsModel.error_text ?? ""
            color: Kirigami.Theme.negativeTextColor
            wrapMode: Text.Wrap
        }

        QQC2.Button {
            objectName: "callLinkCreateButton"
            text: i18nc("@action:button", "Create call link")
            enabled: false
            Accessible.name: i18nc("@info:accessibility", "Create call link (not yet supported)")
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Creating call links is not available yet")
            QQC2.ToolTip.visible: hovered
        }

        Kirigami.Heading {
            Layout.topMargin: Kirigami.Units.largeSpacing
            level: 3
            text: i18nc("@title:group", "Call devices")
        }

        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: i18nc("@info", "Microphone and camera selection arrives with the capture support. Calls use the voice backend without device picking for now.")
            color: Kirigami.Theme.disabledTextColor
        }

        QQC2.ComboBox {
            objectName: "callMicrophoneCombo"
            Layout.fillWidth: true
            enabled: false
            model: [i18nc("@item:inlistbox", "Default microphone")]
            Accessible.name: i18nc("@info:accessibility", "Microphone (not yet supported)")
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Call devices are not available yet")
            QQC2.ToolTip.visible: hovered
        }

        QQC2.ComboBox {
            objectName: "callCameraCombo"
            Layout.fillWidth: true
            enabled: false
            model: [i18nc("@item:inlistbox", "Default camera")]
            Accessible.name: i18nc("@info:accessibility", "Camera (not yet supported)")
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Call devices are not available yet")
            QQC2.ToolTip.visible: hovered
        }
    }
}
