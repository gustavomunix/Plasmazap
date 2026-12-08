// SPDX-License-Identifier: GPL-3.0-or-later
// Composer (Kaidan ChatPageSendingPane structure): reply/edit preview strip
// plus an expanding field with attach grid, emoji, voice and send actions on
// one themed surface. Enter sends, Shift+Enter inserts a newline; the mic
// becomes send while the field holds text. Attach kinds, emoji and voice
// land in later lots; their buttons report intents.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: composer

    signal sendRequested(string body)
    // TODO(backend): media upload, polls, events and contacts land in a
    // later lot; kinds are "file", "photos", "poll", "event", "contact".
    signal attachPicked(string kind)
    // TODO(ui): no emoji picker yet.
    signal emojiRequested()
    // TODO(backend): push-to-talk recording (P2).
    signal voiceRequested()
    signal previewDismissed()

    property string replyToSender: ""
    property string replyToBody: ""
    property string editingBody: ""
    // Field text (lets hosts prefill/restore per-chat drafts).
    property alias fieldText: field.text

    readonly property bool showingPreview: composer.replyToBody !== "" || composer.editingBody !== ""
    readonly property real maxFieldHeight: Kirigami.Units.gridUnit * 6

    spacing: Kirigami.Units.smallSpacing

    function trySend() {
        if (field.text !== "") {
            composer.sendRequested(field.text);
            field.text = "";
        }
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
        padding: Kirigami.Units.smallSpacing
        background: Rectangle {
            color: Kirigami.Theme.backgroundColor
            radius: Kirigami.Units.largeSpacing
            border.color: Kirigami.Theme.disabledTextColor
        }

        RowLayout {
            anchors.fill: parent
            spacing: Kirigami.Units.smallSpacing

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

                        Repeater {
                            model: [
                                { kind: "file", label: i18nc("@action:button", "File"), icon: "document-new" },
                                { kind: "photos", label: i18nc("@action:button", "Photos and videos"), icon: "image-x-generic" },
                                { kind: "poll", label: i18nc("@action:button", "Poll"), icon: "view-statistics" },
                                { kind: "event", label: i18nc("@action:button", "Event"), icon: "appointment-new" },
                                { kind: "contact", label: i18nc("@action:button", "Contact"), icon: "contact-new" }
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
                                    background: Rectangle {
                                        radius: width / 2
                                        color: Kirigami.Theme.alternateBackgroundColor
                                    }
                                    onClicked: {
                                        attachPopup.close();
                                        composer.attachPicked(modelData.kind);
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

            QQC2.TextArea {
                id: field
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(field.contentHeight + field.topPadding + field.bottomPadding, composer.maxFieldHeight)
                wrapMode: Text.Wrap
                placeholderText: i18nc("@info:placeholder", "Message")
                Accessible.name: i18nc("@info:accessibility", "Message text")
                Keys.onReturnPressed: (event) => composer.handleReturn(event)
                Keys.onEnterPressed: (event) => composer.handleReturn(event)
            }

            QQC2.ToolButton {
                icon.name: "face-smile"
                text: i18nc("@action:button", "Emoji")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Insert emoji")
                onClicked: composer.emojiRequested()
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
}
