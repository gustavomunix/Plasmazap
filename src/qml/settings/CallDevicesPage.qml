// SPDX-License-Identifier: GPL-3.0-or-later
// T57 correction: call device selectors in Settings. Lists the real
// audio/video devices from QtMultimedia MediaDevices, but stays
// disabled with an honest tooltip until a capture binding exists —
// picking a device here does nothing yet, and the UI says so.
import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigamiaddons.formcard as FormCard
import QtMultimedia as Multimedia

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Calls and devices")

    property var microphoneNames: [i18nc("@item:inlistbox", "Default microphone")]
    property var speakerNames: [i18nc("@item:inlistbox", "Default speaker")]
    property var cameraNames: [i18nc("@item:inlistbox", "Default camera")]

    function deviceNames(devices, fallback) {
        const names = [];
        if (devices) {
            for (let i = 0; i < devices.length; i++) {
                const device = devices[i];
                const name = device && device.description ? String(device.description) : "";
                if (name !== "")
                    names.push(name);
            }
        }
        return names.length > 0 ? names : [fallback];
    }

    function reloadDevices() {
        page.microphoneNames = page.deviceNames(Multimedia.MediaDevices.audioInputs, i18nc("@item:inlistbox", "Default microphone"));
        page.speakerNames = page.deviceNames(Multimedia.MediaDevices.audioOutputs, i18nc("@item:inlistbox", "Default speaker"));
        page.cameraNames = page.deviceNames(Multimedia.MediaDevices.videoInputs, i18nc("@item:inlistbox", "Default camera"));
    }

    Component.onCompleted: page.reloadDevices()

    FormCard.FormHeader {
        title: i18nc("@title:group", "Devices")
    }

    FormCard.FormCard {
        FormCard.FormComboBoxDelegate {
            objectName: "callMicrophoneCombo"
            text: i18nc("@label", "Microphone")
            description: i18nc("@info", "Device selection arrives with the capture support. Calls use the system default for now.")
            enabled: false
            model: page.microphoneNames
            Accessible.name: i18nc("@info:accessibility", "Microphone (not yet supported)")
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Call devices are not available yet")
            QQC2.ToolTip.visible: hovered
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormComboBoxDelegate {
            objectName: "callSpeakerCombo"
            text: i18nc("@label", "Speaker")
            description: i18nc("@info", "Device selection arrives with the capture support. Calls use the system default for now.")
            enabled: false
            model: page.speakerNames
            Accessible.name: i18nc("@info:accessibility", "Speaker (not yet supported)")
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Call devices are not available yet")
            QQC2.ToolTip.visible: hovered
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormComboBoxDelegate {
            objectName: "callCameraSettingsCombo"
            text: i18nc("@label", "Camera")
            description: i18nc("@info", "Device selection arrives with the capture support. Calls use the system default for now.")
            enabled: false
            model: page.cameraNames
            Accessible.name: i18nc("@info:accessibility", "Camera (not yet supported)")
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Call devices are not available yet")
            QQC2.ToolTip.visible: hovered
        }
    }
}
