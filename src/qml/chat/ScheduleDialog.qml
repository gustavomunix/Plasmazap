// SPDX-License-Identifier: GPL-3.0-or-later
// Schedule-send dialog (Task 33; Kirigami.Dialog + FormLayout idiom, see
// NewChatDialog): spinbox date/time pickers for a local scheduled send.
// Scheduling is local-only (no server-side scheduled facade in the
// pinned crate): the message sends from this device at the picked time,
// or on next launch when due while the app was closed. The host wires
// `scheduleAccepted` (Composer forwards it with the chat JID).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Kirigami.Dialog {
    id: root

    // Fired with the picked due time (epoch ms) when confirmed.
    signal scheduleAccepted(real dueTsMs)

    // Message about to be scheduled (set by the host before open) and
    // the quoted stanza id riding with it ("" = no quote).
    property string body: ""
    property string quotedId: ""

    title: i18nc("@title", "Schedule send")
    standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 22
    maximumWidth: preferredWidth
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

    function defaultDue() {
        const due = new Date();
        due.setDate(due.getDate() + 1);
        due.setHours(9, 0, 0, 0);
        return due;
    }

    function pickedDate() {
        return new Date(yearSpin.value, monthSpin.value - 1, daySpin.value, hourSpin.value, minuteSpin.value);
    }

    function dueTsMs() {
        return root.pickedDate().getTime();
    }

    // Valid only when the spinboxes form a real calendar date (no
    // month/day rollover) in this dialog's future.
    function isValidDue() {
        const picked = root.pickedDate();
        if (isNaN(picked.getTime()))
            return false;
        if (picked.getFullYear() !== yearSpin.value || picked.getMonth() !== monthSpin.value - 1 || picked.getDate() !== daySpin.value)
            return false;
        return picked.getTime() > Date.now();
    }

    function resetPickers() {
        const due = root.defaultDue();
        yearSpin.value = due.getFullYear();
        monthSpin.value = due.getMonth() + 1;
        daySpin.value = due.getDate();
        hourSpin.value = due.getHours();
        minuteSpin.value = due.getMinutes();
        errorLabel.visible = false;
    }

    Component.onCompleted: {
        const okButton = standardButton(Kirigami.Dialog.Ok);
        okButton.text = i18nc("@action:button", "Schedule send");
        okButton.enabled = Qt.binding(() => root.isValidDue());
    }

    onOpened: root.resetPickers()

    onAccepted: {
        if (!root.isValidDue()) {
            errorLabel.visible = true;
            return;
        }
        errorLabel.visible = false;
        root.scheduleAccepted(root.dueTsMs());
    }

    Kirigami.FormLayout {
        QQC2.Label {
            Kirigami.FormData.label: i18nc("@label", "Message:")
            Layout.maximumWidth: Kirigami.Units.gridUnit * 16
            elide: Text.ElideRight
            maximumLineCount: 2
            text: root.body
        }

        QQC2.SpinBox {
            id: yearSpin
            objectName: "scheduleYear"
            Kirigami.FormData.label: i18nc("@label", "Year:")
            from: new Date().getFullYear()
            to: new Date().getFullYear() + 10
        }

        QQC2.SpinBox {
            id: monthSpin
            objectName: "scheduleMonth"
            Kirigami.FormData.label: i18nc("@label", "Month:")
            from: 1
            to: 12
        }

        QQC2.SpinBox {
            id: daySpin
            objectName: "scheduleDay"
            Kirigami.FormData.label: i18nc("@label", "Day:")
            from: 1
            to: 31
        }

        QQC2.SpinBox {
            id: hourSpin
            objectName: "scheduleHour"
            Kirigami.FormData.label: i18nc("@label", "Hour:")
            from: 0
            to: 23
        }

        QQC2.SpinBox {
            id: minuteSpin
            objectName: "scheduleMinute"
            Kirigami.FormData.label: i18nc("@label", "Minute:")
            from: 0
            to: 59
        }

        QQC2.Label {
            id: errorLabel
            visible: false
            color: Kirigami.Theme.negativeTextColor
            text: i18nc("@info", "Pick a future date and time.")
        }
    }
}
