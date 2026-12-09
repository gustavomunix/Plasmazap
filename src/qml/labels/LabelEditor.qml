// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// Label editor (Task 32, P5-5 QML; WhatsApp macOS labels, Kaidan
// ContactAdditionDialog presentation idiom): one dialog with two modes.
// Manage mode lists every label (colour dot + name from the Task 31
// `labels()` JSON) with create/rename via the form below and a two-step
// delete; apply mode (`openForChat`) shows checkable rows for one chat
// and reports the selected label ids. Mutations leave as signals — no
// QML invokable for label writes exists yet (the backend commands
// CreateLabel/DeleteLabel/ApplyChatLabels land behind a later bridge
// contract), so the host wires them; reads go through an own
// ChatListModel, AppController-free, like NewChatDialog.
// Filter-by-label entry: `ChatListModel.setLabelFilter` exists (Task
// 31); the list filter-menu wiring is deferred (ChatListPage.qml is
// out of this task's scope).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Kirigami.Dialog {
    id: root

    signal createRequested(string name, string color)
    signal renameRequested(string id, string name, string color)
    signal deleteRequested(string id)
    signal applyRequested(string jid, var labelIds)

    // Every live label as `{id,name,color}` objects (Task 31 JSON).
    // Hosts/probes may inject via `labelsList`; `refreshLabels()` fills
    // the separate `_modelLabels` from the store model. Effective rows
    // are the injected list when non-empty, else the loaded one — the
    // loaded copy is replaced unconditionally (mirrors Composer's
    // quickReplies/_modelQuickReplies split), so a store that emptied
    // (all labels deleted elsewhere) clears stale rows on reopen.
    property var labelsList: []
    property var _modelLabels: []
    readonly property var effectiveLabels: root.labelsList.length > 0 ? root.labelsList : root._modelLabels
    // Apply-mode target ("" = manage mode) and its current label ids.
    property string targetJid: ""
    property var targetLabelIds: []
    // Form state: palette index text of the picked colour, and the id
    // being renamed ("" = creating).
    property string formColor: "0"
    property string editingId: ""
    // Label whose delete is armed (first press arms, second deletes).
    property string armedDeleteId: ""

    readonly property bool applying: root.targetJid !== ""

    title: root.applying ? i18nc("@title", "Labels for chat") : i18nc("@title", "Labels")
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 22
    maximumWidth: preferredWidth
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
    onOpened: root.refreshLabels()

    // Store-read model, created dynamically (see Composer.qml): the
    // WhatsAppPlasma module has no plugin library for standalone
    // qmltestrunner loads, and an injected `labelsList` drives probes.
    property var _labelModel: null
    Component.onCompleted: {
        try {
            root._labelModel = Qt.createQmlObject('import io.github.whatsapp_plasma.WhatsAppPlasma; ChatListModel {}', root);
            root._labelModel.objectName = "labelModel";
        } catch (e) {
            root._labelModel = null;
        }
    }

    // Dot colour from a palette index text: the wire carries no RGB,
    // so cycle Theme roles (same rule as ChatDelegate chips).
    function labelDotColor(colorText) {
        const roles = [Kirigami.Theme.highlightColor, Kirigami.Theme.positiveTextColor, Kirigami.Theme.textColor, Kirigami.Theme.disabledTextColor, Kirigami.Theme.negativeTextColor];
        let idx = parseInt(colorText ?? "", 10);
        if (isNaN(idx))
            idx = 0;
        return roles[Math.abs(idx) % roles.length];
    }

    function refreshLabels() {
        if (!root._labelModel || typeof root._labelModel.labels !== "function")
            return;
        let parsed = [];
        try {
            parsed = JSON.parse(root._labelModel.labels());
        } catch (e) {
            return;
        }
        // Injected list (probe/host) wins; otherwise the loaded copy
        // always tracks the store, including the empty result.
        if (root.labelsList.length === 0)
            root._modelLabels = parsed;
    }

    function resetForm() {
        root.editingId = "";
        root.armedDeleteId = "";
        root.formColor = "0";
        nameField.text = "";
    }

    function beginEdit(id, name, color) {
        root.editingId = String(id);
        root.formColor = String(color ?? "0");
        root.armedDeleteId = "";
        nameField.text = name ?? "";
        nameField.forceActiveFocus();
    }

    function submitLabelForm() {
        const name = nameField.text.trim();
        if (name === "")
            return;
        if (root.editingId !== "")
            root.renameRequested(root.editingId, name, root.formColor);
        else
            root.createRequested(name, root.formColor);
        root.resetForm();
    }

    function requestDelete(id) {
        const key = String(id);
        if (root.armedDeleteId === key) {
            root.armedDeleteId = "";
            root.deleteRequested(key);
        } else {
            root.armedDeleteId = key;
        }
    }

    function isSelected(id) {
        const key = String(id);
        for (let i = 0; i < root.targetLabelIds.length; i++) {
            if (String(root.targetLabelIds[i]) === key)
                return true;
        }
        return false;
    }

    function toggleLabel(id) {
        const key = String(id);
        let next = [];
        let found = false;
        for (let i = 0; i < root.targetLabelIds.length; i++) {
            if (String(root.targetLabelIds[i]) === key)
                found = true;
            else
                next.push(root.targetLabelIds[i]);
        }
        if (!found)
            next.push(key);
        root.targetLabelIds = next;
    }

    // Per-chat apply sheet entry point: checkable label rows for `jid`
    // with its current `labelIds` pre-selected.
    function openForChat(jid, labelIds) {
        root.targetJid = jid ?? "";
        root.targetLabelIds = (labelIds ?? []).slice();
        root.armedDeleteId = "";
        root.open();
    }

    function submitApply() {
        if (root.targetJid === "")
            return;
        root.applyRequested(root.targetJid, root.targetLabelIds.slice());
        root.targetJid = "";
        root.targetLabelIds = [];
        root.close();
    }

    ColumnLayout {
        width: Kirigami.Units.gridUnit * 18
        spacing: Kirigami.Units.smallSpacing

        // Label rows: colour dot + name, then mode actions (edit/delete
        // while managing, a checkbox while applying to a chat).
        Repeater {
            model: root.effectiveLabels
            delegate: RowLayout {
                required property var modelData
                objectName: "labelRow"
                property string labelId: String(modelData.id ?? "")
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Rectangle {
                    Layout.preferredWidth: Kirigami.Units.smallSpacing
                    Layout.preferredHeight: Kirigami.Units.smallSpacing
                    Layout.alignment: Qt.AlignVCenter
                    radius: width / 2
                    color: root.labelDotColor(modelData.color ?? "")
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    text: modelData.name ?? ""
                }

                QQC2.CheckBox {
                    visible: root.applying
                    checked: root.isSelected(parent.labelId)
                    Accessible.name: i18nc("@info:accessibility", "Apply label %1", modelData.name ?? "")
                    onClicked: root.toggleLabel(parent.labelId)
                }

                QQC2.ToolButton {
                    visible: !root.applying
                    icon.name: "tag-edit"
                    text: i18nc("@action:button", "Edit label")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Edit label %1", modelData.name ?? "")
                    onClicked: root.beginEdit(parent.labelId, modelData.name ?? "", modelData.color ?? "0")
                }

                QQC2.ToolButton {
                    visible: !root.applying
                    icon.name: "tag-delete"
                    text: root.armedDeleteId === parent.labelId ? i18nc("@action:button", "Confirm delete") : i18nc("@action:button", "Delete label")
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: root.armedDeleteId === parent.labelId ? i18nc("@info:accessibility", "Confirm deleting label %1", modelData.name ?? "") : i18nc("@info:accessibility", "Delete label %1", modelData.name ?? "")
                    onClicked: root.requestDelete(parent.labelId)
                }
            }
        }

        QQC2.Label {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            visible: root.effectiveLabels.length === 0
            color: Kirigami.Theme.disabledTextColor
            font.italic: true
            text: i18nc("@info", "No labels yet")
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            visible: !root.applying
        }

        // Create/rename form (manage mode only): name field plus the
        // 22-slot palette picker (wire indices 0..21).
        QQC2.Label {
            Layout.fillWidth: true
            visible: !root.applying
            text: i18nc("@label", "Name")
        }

        QQC2.TextField {
            id: nameField
            objectName: "labelNameField"
            Layout.fillWidth: true
            visible: !root.applying
            placeholderText: i18nc("@info:placeholder", "Label name")
            Accessible.name: i18nc("@info:accessibility", "Label name")
            onAccepted: root.submitLabelForm()
        }

        GridLayout {
            id: colorPicker
            Layout.fillWidth: true
            visible: !root.applying
            columns: 11
            rowSpacing: Kirigami.Units.smallSpacing
            columnSpacing: Kirigami.Units.smallSpacing

            Repeater {
                model: 22
                delegate: QQC2.ToolButton {
                    required property int index
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 1.5
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 1.5
                    text: i18nc("@info:accessibility", "Color %1", index + 1)
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: i18nc("@info:accessibility", "Color %1", index + 1)
                    background: Rectangle {
                        radius: width / 2
                        color: root.labelDotColor(String(index))
                        border.width: root.formColor === String(index) ? Kirigami.Units.smallSpacing / 2 : 0
                        border.color: Kirigami.Theme.textColor
                    }
                    onClicked: root.formColor = String(index)
                }
            }
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.ToolButton {
                visible: !root.applying
                icon.name: "tag-new"
                text: i18nc("@action:button", "New label")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@info:accessibility", "New label")
                onClicked: root.resetForm()
            }

            Item {
                Layout.fillWidth: true
            }

            QQC2.Button {
                icon.name: "dialog-cancel"
                text: i18nc("@action:button", "Cancel")
                Accessible.name: i18nc("@info:accessibility", "Cancel label editing")
                onClicked: {
                    root.targetJid = "";
                    root.targetLabelIds = [];
                    root.resetForm();
                    root.close();
                }
            }

            QQC2.Button {
                objectName: "labelSaveButton"
                visible: !root.applying
                icon.name: "tag"
                text: root.editingId !== "" ? i18nc("@action:button", "Rename label") : i18nc("@action:button", "Create label")
                Accessible.name: i18nc("@info:accessibility", "Save label")
                enabled: nameField.text.trim() !== ""
                onClicked: root.submitLabelForm()
            }

            QQC2.Button {
                objectName: "labelApplyButton"
                visible: root.applying
                icon.name: "tag"
                text: i18nc("@action:button", "Apply labels")
                Accessible.name: i18nc("@info:accessibility", "Apply labels to chat")
                onClicked: root.submitApply()
            }
        }
    }
}
