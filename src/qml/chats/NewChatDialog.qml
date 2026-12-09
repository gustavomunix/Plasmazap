// SPDX-FileCopyrightText: WhatsApp-Plasma contributors
//
// SPDX-License-Identifier: GPL-3.0-or-later
// New-chat modal (Kaidan ContactAdditionDialog idiom): typing in the
// phone/name field live-searches contacts through ContactModel.search
// (debounced; `searchDone` ends the searching state) and picking a
// result opens that chat. The manual path stays: Start chat ensures
// the dm row through ChatListModel.startChat for a typed number, or
// reports an inline error when the input is undialable. The new-group
// entry opens the existing group-create UI (backend create lands with
// its own lot).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

Kirigami.Dialog {
    id: root

    // Canonical JID of the ensured dm row plus the display name for it.
    signal chatStarted(string jid, string name)
    signal groupCreateRequested

    // Model shown in the results list; the live ContactModel by
    // default (a probe/test seam: a plain ListModel with jid,
    // displayName and about rows can be substituted).
    property var resultsModel: contactModel
    // True between the debounced search dispatch and its searchDone.
    property bool searching: false

    title: i18nc("@title", "New chat")
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 22
    maximumWidth: preferredWidth
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
    onOpened: {
        phoneField.forceActiveFocus();
        root.runSearch();
    }

    ChatListModel {
        id: chatModel
        objectName: "newChatModel"
    }

    ContactModel {
        id: contactModel
        objectName: "contactSearchModel"
    }

    Connections {
        target: contactModel
        function onSearchDone() {
            root.searching = false;
        }
    }

    Timer {
        id: searchTimer
        interval: 300
        onTriggered: root.runSearch()
    }

    function runSearch() {
        const query = phoneField.text.trim();
        contactModel.search(query);
        // An empty query is answered locally by the model (no backend
        // roundtrip, so no searchDone will arrive for it).
        root.searching = query !== "";
    }

    function openResult(jid, name) {
        root.chatStarted(jid, name);
        root.close();
    }

    function tryStart() {
        if (typeof chatModel.startChat !== "function")
            return;
        const jid = chatModel.startChat(phoneField.text, nameField.text);
        if (jid === "") {
            errorMessage.visible = true;
            return;
        }
        errorMessage.visible = false;
        const typed = phoneField.text.trim();
        const named = nameField.text.trim();
        root.chatStarted(jid, named !== "" ? named : typed);
        root.close();
    }

    ColumnLayout {
        width: Kirigami.Units.gridUnit * 18
        spacing: Kirigami.Units.smallSpacing

        QQC2.Label {
            Layout.fillWidth: true
            text: i18nc("@label", "Phone number or name")
        }

        QQC2.TextField {
            id: phoneField
            objectName: "phoneField"
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "+55 11 99999-0000")
            inputMethodHints: Qt.ImhDialableCharactersOnly
            Accessible.name: i18nc("@info:accessibility", "Phone number or contact name")
            onAccepted: root.tryStart()
            onTextChanged: {
                errorMessage.visible = false;
                root.searching = phoneField.text.trim() !== "";
                searchTimer.restart();
            }
        }

        QQC2.BusyIndicator {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredHeight: Kirigami.Units.gridUnit * 2
            running: root.searching
            visible: root.searching
            Accessible.name: i18nc("@info:accessibility", "Searching contacts")
        }

        ListView {
            id: resultsList
            objectName: "resultsList"
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(count * Kirigami.Units.gridUnit * 3, Kirigami.Units.gridUnit * 12)
            clip: true
            model: root.resultsModel

            delegate: QQC2.ItemDelegate {
                required property var model
                required property int index
                objectName: "contactResultDelegate"
                width: ListView.view.width
                onClicked: root.openResult(model.jid, model.displayName)

                RowLayout {
                    anchors.fill: parent
                    spacing: Kirigami.Units.smallSpacing

                    Elements.Avatar {
                        Layout.topMargin: Kirigami.Units.smallSpacing
                        Layout.bottomMargin: Kirigami.Units.smallSpacing
                        Layout.leftMargin: Kirigami.Units.smallSpacing
                        avatarUrl: ""
                        displayName: model.displayName === model.jid ? "" : model.displayName
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0

                        Kirigami.Heading {
                            Layout.fillWidth: true
                            level: 4
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            text: model.displayName
                        }

                        QQC2.Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            font: Kirigami.Theme.smallFont
                            color: Kirigami.Theme.disabledTextColor
                            text: model.about
                            visible: model.about !== undefined && model.about !== ""
                        }
                    }
                }
            }
        }

        QQC2.Label {
            id: noResultsLabel
            objectName: "noResultsLabel"
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            color: Kirigami.Theme.disabledTextColor
            visible: !root.searching && phoneField.text.trim() !== "" && resultsList.count === 0
            text: i18nc("@info", "No results found")
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            text: i18nc("@label", "Name (optional)")
        }

        QQC2.TextField {
            id: nameField
            objectName: "nameField"
            Layout.fillWidth: true
            placeholderText: i18nc("@info:placeholder", "Ann")
            Accessible.name: i18nc("@info:accessibility", "Contact name (optional)")
            onAccepted: root.tryStart()
        }

        Kirigami.InlineMessage {
            id: errorMessage
            Layout.fillWidth: true
            visible: false
            type: Kirigami.MessageType.Error
            text: i18nc("@info", "Enter a valid phone number.")
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
        }

        QQC2.ToolButton {
            Layout.fillWidth: true
            icon.name: "user-group-new"
            text: i18nc("@action:button", "New group")
            Accessible.name: i18nc("@info:accessibility", "Create a new group")
            onClicked: {
                root.groupCreateRequested();
                root.close();
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing

            Item {
                Layout.fillWidth: true
            }

            QQC2.Button {
                icon.name: "dialog-cancel"
                text: i18nc("@action:button", "Cancel")
                Accessible.name: i18nc("@info:accessibility", "Cancel new chat")
                onClicked: root.close()
            }

            QQC2.Button {
                icon.name: "dialog-ok"
                text: i18nc("@action:button", "Start chat")
                highlighted: true
                enabled: phoneField.text.trim() !== ""
                Accessible.name: i18nc("@info:accessibility", "Start chat")
                onClicked: root.tryStart()
            }
        }
    }
}

