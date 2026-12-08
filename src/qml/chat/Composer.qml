// SPDX-License-Identifier: GPL-3.0-or-later
// Composer (Kaidan ChatPageSendingPane structure): reply/edit preview strip
// plus an expanding field with attach grid, emoji, voice and send actions on
// one themed surface. Enter sends, Shift+Enter inserts a newline; the mic
// becomes send while the field holds text. Attach kinds, emoji and voice
// land in later lots; their buttons report intents.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: composer

    signal sendRequested(string body)
    // Editing an own message confirms here (with the target id) instead of
    // sending: ChatPage drives it through `editMessage`.
    signal editConfirmRequested(string msgId, string body)
    // Attach intents: "file"/"photos" open their dialogs inline, "poll",
    // "event", "contact" and "location" emit for the creation dialogs the
    // send lot provides (Task 20).
    signal attachPicked(string kind)
    // Chosen local file for the Task 11 `UploadMedia` command (kind is
    // "file" or "photos", fileUrl is the picked `file://` URL).
    signal fileChosen(string kind, string fileUrl)
    // Clipboard paste: the backend lot reads the image off the clipboard.
    signal pasteRequested()
    // TODO(ui): no emoji picker yet.
    signal emojiRequested()
    // TODO(backend): push-to-talk recording (P2).
    signal voiceRequested()
    signal previewDismissed()

    property string replyToSender: ""
    // Quoted stanza id (ChatPage sets the delegate's msgId here; the strip
    // shows it until the snippet lookup lands with its own lot).
    property string replyToBody: ""
    property string editingBody: ""
    // Target of the edit preview above ("" when not editing).
    property string editingMsgId: ""
    // Field text (lets hosts prefill/restore per-chat drafts).
    property alias fieldText: field.text

    readonly property bool showingPreview: composer.replyToBody !== "" || composer.editingBody !== ""
    readonly property real maxFieldHeight: Kirigami.Units.gridUnit * 6

    spacing: Kirigami.Units.smallSpacing

    function trySend() {
        if (field.text === "")
            return;
        // Edit mode confirms against the target instead of sending: the
        // strip clears with the field, like a send.
        if (composer.editingMsgId !== "")
            composer.editConfirmRequested(composer.editingMsgId, field.text);
        else
            composer.sendRequested(field.text);
        field.text = "";
    }

    function handleReturn(event) {
        if (event.modifiers & Qt.ShiftModifier)
            return;
        event.accepted = true;
        composer.trySend();
    }

    // Reply/edit strip (ReferencedMessage idiom): accent bar plus what is
    // being answered, closed with dialog-close. Shows the quoted id until
    // the snippet lookup lands with its own lot.
    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        visible: composer.showingPreview

        Accessible.name: i18nc("@info:accessibility", "Reply preview")

        Rectangle {
            Layout.preferredWidth: Kirigami.Units.smallSpacing
            Layout.fillHeight: true
            Layout.minimumHeight: Kirigami.Units.gridUnit
            color: Kirigami.Theme.highlightColor
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                font.weight: Font.Medium
                color: Kirigami.Theme.highlightColor
                text: composer.editingBody !== "" ? i18nc("@info", "Editing message") : (composer.replyToSender !== "" ? i18nc("@info", "Replying to %1", composer.replyToSender) : i18nc("@info", "Replying to a message"))
            }

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                maximumLineCount: 2
                color: Kirigami.Theme.disabledTextColor
                text: composer.editingBody !== "" ? composer.editingBody : composer.replyToBody
            }
        }

        QQC2.ToolButton {
            icon.name: "dialog-close"
            text: i18nc("@action:button", "Dismiss")
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: i18nc("@info:accessibility", "Dismiss reply preview")
            onClicked: composer.previewDismissed()
        }
    }

    // Rounded input pane (Kaidan ChatPageSendingPane idiom): the action
    // buttons and field sit on one themed surface.
    QQC2.Pane {
        Layout.fillWidth: true
        Layout.minimumHeight: Kirigami.Units.gridUnit * 2.5
        // Single content child (Kaidan ChatPageSendingPane idiom): a Pane
        // only derives its implicit size from its content with exactly one
        // child, so the input row owns the height and the DropArea lives in
        // the background below.
        implicitHeight: row.implicitHeight + topPadding + bottomPadding
        padding: Kirigami.Units.smallSpacing
        background: Rectangle {
            color: Kirigami.Theme.backgroundColor
            radius: Kirigami.Units.largeSpacing
            border.color: Kirigami.Theme.disabledTextColor

            // Dragged files land here (Kaidan drop idiom): images and clips
            // send as "photos", everything else as "file". Locked chats take
            // no attachments: the drop is refused outright.
            DropArea {
                anchors.fill: parent
                onDropped: (drop) => {
                    if (!composer.enabled) {
                        drop.accepted = false;
                        return;
                    }
                    for (const url of drop.urls)
                        composer.fileChosen(composer.kindForUrl(url.toString()), url.toString());
                }
            }
        }

        // Kaidan ChatPageSendingPane anchors its content column to fill
        // the Pane (ColumnLayout { anchors.fill: parent }); here the
        // single input row is that content, so it anchors directly. A
        // Pane is not a layout: without the anchor the row keeps its
        // implicit width (emoji + placeholder-sized field + buttons)
        // and the field's Layout.fillWidth has nothing to distribute.
        // Kaidan ChatPageSendingPane order: emoji left of the field,
        // attach + mic/send right of it.
        RowLayout {
            id: row
            anchors.fill: parent
            spacing: Kirigami.Units.smallSpacing

            QQC2.ToolButton {
                icon.name: "face-smile"
                text: i18nc("@action:button", "Emoji")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Insert emoji")
                onClicked: composer.emojiRequested()
            }
            // Kaidan ChatPageSendingPane.messageArea idiom: no frame of its
            // own (background: null), the text sits directly on the pane
            // surface instead of a small pill inside it.
            QQC2.TextArea {
                id: field
                objectName: "composerField"
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(field.contentHeight + field.topPadding + field.bottomPadding, composer.maxFieldHeight)
                background: null
                wrapMode: Text.Wrap
                selectByMouse: true
                verticalAlignment: TextEdit.AlignVCenter
                placeholderText: i18nc("@info:placeholder", "Message")
                Accessible.name: i18nc("@info:accessibility", "Message text")
                Keys.onReturnPressed: (event) => composer.handleReturn(event)
                Keys.onEnterPressed: (event) => composer.handleReturn(event)
                // Esc drops the field's focus (and is consumed here), so the
                // shell's Esc-to-close-chat never fires while typing; a
                // second Esc then closes the conversation.
                Keys.onEscapePressed: focus = false
            }
            QQC2.ToolButton {
                id: attachButton
                icon.name: "list-add"
                text: i18nc("@action:button", "Attach")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Attach a file")
                onClicked: attachPopup.open()

                // Attach grid (WA ActionSheetController idiom): round
                // icon over a label, Breeze icons only.
                QQC2.Popup {
                    id: attachPopup
                    parent: attachButton
                    x: 0
                    y: -height - Kirigami.Units.smallSpacing
                    padding: Kirigami.Units.largeSpacing
                    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
                    background: Rectangle {
                        color: Kirigami.Theme.backgroundColor
                        radius: Kirigami.Units.largeSpacing
                        border.color: Kirigami.Theme.disabledTextColor
                    }

                    GridLayout {
                        columns: 4
                        rowSpacing: Kirigami.Units.smallSpacing
                        columnSpacing: Kirigami.Units.largeSpacing

                        // Media kinds open a file dialog straight away (P2-4).
                        // Poll/event/contact/location emit `attachPicked`;
                        // their creation dialogs land with the send lot.
                        Repeater {
                            model: [
                                { kind: "file", label: i18nc("@action:button", "File"), icon: "document-new", ready: true },
                                { kind: "photos", label: i18nc("@action:button", "Photos and videos"), icon: "image-x-generic", ready: true },
                                { kind: "poll", label: i18nc("@action:button", "Poll"), icon: "view-statistics", ready: true },
                                { kind: "event", label: i18nc("@action:button", "Event"), icon: "appointment-new", ready: true },
                                { kind: "contact", label: i18nc("@action:button", "Contact"), icon: "contact-new", ready: true },
                                { kind: "location", label: i18nc("@action:button", "Location"), icon: "mark-location", ready: true }
                            ]
                            delegate: ColumnLayout {
                                required property var modelData
                                spacing: Kirigami.Units.smallSpacing

                                QQC2.ToolButton {
                                    Layout.alignment: Qt.AlignHCenter
                                    Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
                                    Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                                    icon.name: modelData.icon
                                    icon.width: Kirigami.Units.iconSizes.medium
                                    icon.height: Kirigami.Units.iconSizes.medium
                                    text: modelData.label
                                    display: QQC2.AbstractButton.IconOnly
                                    Accessible.name: modelData.label
                                    enabled: modelData.ready
                                    background: Rectangle {
                                        radius: width / 2
                                        color: Kirigami.Theme.alternateBackgroundColor
                                    }
                                    onClicked: {
                                        attachPopup.close();
                                        composer.attachPicked(modelData.kind);
                                        if (modelData.kind === "file")
                                            fileDialog.open();
                                        else if (modelData.kind === "photos")
                                            photosDialog.open();
                                    }
                                }

                                QQC2.Label {
                                    Layout.alignment: Qt.AlignHCenter
                                    Layout.maximumWidth: Kirigami.Units.gridUnit * 3.5
                                    horizontalAlignment: Text.AlignHCenter
                                    wrapMode: Text.Wrap
                                    font: Kirigami.Theme.smallFont
                                    text: modelData.label
                                }
                            }
                        }
                    }
                }
            }


            QQC2.ToolButton {
                id: micButton
                visible: field.text === ""
                icon.name: "audio-input-microphone"
                text: i18nc("@action:button", "Voice message")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Record a voice message")
                onClicked: composer.voiceRequested()
            }

            QQC2.RoundButton {
                id: sendButton
                visible: field.text !== ""
                icon.name: "mail-send"
                icon.color: Kirigami.Theme.backgroundColor
                text: i18nc("@action:button", "Send")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Send message")
                background: Rectangle {
                    radius: width / 2
                    color: Kirigami.Theme.positiveTextColor
                }
                onClicked: composer.trySend()
            }
        }

    }

    // Pasted images cannot ride the text field: hand them to the backend
    // lot, which reads the clipboard itself and ignores non-image
    // content (the field still pastes text as usual). Gated on the
    // composer's enabled state so locked chats cannot paste-send:
    // shortcuts do not inherit the parent's disabled state.
    Shortcut {
        sequences: [StandardKey.Paste]
        enabled: composer.enabled
        onActivated: composer.pasteRequested()
    }

    FileDialog {
        id: fileDialog
        title: i18nc("@title", "Attach a file")
        fileMode: FileDialog.OpenFile
        onAccepted: composer.fileChosen("file", selectedFile.toString())
    }

    FileDialog {
        id: photosDialog
        title: i18nc("@title", "Attach photos and videos")
        fileMode: FileDialog.OpenFiles
        nameFilters: [i18nc("@info", "Media files") + " (*.jpg *.jpeg *.png *.webp *.gif *.mp4 *.mov *.webm)"]
        onAccepted: {
            for (const file of selectedFiles)
                composer.fileChosen("photos", file.toString());
        }
    }

    function kindForUrl(url) {
        const lower = url.toLowerCase();
        if (lower.endsWith(".jpg") || lower.endsWith(".jpeg") || lower.endsWith(".png")
            || lower.endsWith(".webp") || lower.endsWith(".gif") || lower.endsWith(".mp4")
            || lower.endsWith(".mov") || lower.endsWith(".webm"))
            return "photos";
        return "file";
    }
}
