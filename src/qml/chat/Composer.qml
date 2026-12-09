// SPDX-License-Identifier: GPL-3.0-or-later
// Composer (Kaidan ChatPageSendingPane structure): reply/edit preview strip
// plus an expanding field with attach grid, emoji, voice and send actions on
// one themed surface. Enter sends, Shift+Enter inserts a newline; the mic
// becomes send while the field holds text. Emoji picker and voice
// recording are backlog (M-I18): their buttons stay honestly disabled
// with a tooltip instead of emitting into the void.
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
    // Attach intents: "file"/"photos" open their dialogs inline.
    // Poll/event/contact/location creation dialogs are backlog
    // (M-I18): they left the attach menu instead of emitting into
    // the void; `attachPicked` remains for that lot.
    signal attachPicked(string kind)
    // Chosen local file for the Task 11 `UploadMedia` command (kind is
    // "file" or "photos", fileUrl is the picked `file://` URL).
    signal fileChosen(string kind, string fileUrl)
    // Backlog (M-I18): no emoji picker yet — the button is disabled;
    // the signal remains for the picker lot.
    signal emojiRequested()
    // Backlog (M-I18): push-to-talk recording (P2) — the button is
    // disabled; the signal remains for that lot.
    signal voiceRequested()
    // Local scheduled send (Task 33): the clock button opens the
    // schedule dialog; the host persists via ScheduledModel for the
    // open chat (Composer owns no chat JID).
    signal scheduleRequested(string body, string quotedId, real dueTsMs)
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
    // Quick replies (Task 32): `{id,shortcut,body}` rows. Hosts/probes
    // may inject; otherwise `refreshQuickReplies()` fills
    // `_modelQuickReplies` from the chat-list model's `quickReplies()`
    // store read (AppController-free, like NewChatDialog's own model).
    // An injected non-empty list wins over the model copy.
    property var quickReplies: []
    property var _modelQuickReplies: []
    // Escape dismissed the popup for the current token; typing resets.
    property bool _qrDismissed: false

    readonly property var filteredQuickReplies: composer.filterQuickReplies()
    // Popup state for hosts/probes (the Popup itself reparents to the
    // window overlay while open, so it is not walkable from here).
    readonly property bool quickReplyPopupOpen: quickReplyPopup.visible
    readonly property int quickReplyMatchCount: composer.filteredQuickReplies.length
    // Availability is computed from token/filter state, not the
    // Popup's own visible flag (a Popup needs a window scene to open;
    // Enter must insert whenever a pick would be shown).
    readonly property bool quickReplyAvailable: !composer._qrDismissed && composer.slashToken() !== "" && composer.filteredQuickReplies.length > 0
    // Selection exposed for hosts/probes (the list lives in the popup).
    property alias quickReplyCurrentIndex: quickReplyList.currentIndex
    // Previous slash token, so the store is re-read only when a token
    // starts (not on every keystroke while it is active).
    property string _lastSlashToken: ""

    readonly property bool showingPreview: composer.replyToBody !== "" || composer.editingBody !== ""
    readonly property real maxFieldHeight: Kirigami.Units.gridUnit * 6

    spacing: Kirigami.Units.smallSpacing

    function trySend() {
        if (field.text === "")
            return;
        // Clear before emitting (M-I14): the host decides success
        // (MessageModel.sendText -> bool) and restores the text on
        // false; clearing after the emit would undo that restore.
        const body = field.text;
        field.text = "";
        // Edit mode confirms against the target instead of sending: the
        // strip clears with the field, like a send.
        if (composer.editingMsgId !== "")
            composer.editConfirmRequested(composer.editingMsgId, body);
        else
            composer.sendRequested(body);
    }

    // PERF-2: clear every per-chat transient when the reused composer
    // switches chats (ChatPage calls this from onChatJidChanged before
    // openNewest): field text, reply/edit preview, quick-reply popup
    // state and every open attach/schedule/file surface. The global
    // quick-reply store (quickReplies/_modelQuickReplies) is not
    // per-chat and survives.
    function resetChatState() {
        field.text = "";
        composer.replyToSender = "";
        composer.replyToBody = "";
        composer.editingBody = "";
        composer.editingMsgId = "";
        composer._qrDismissed = false;
        composer._lastSlashToken = "";
        quickReplyList.currentIndex = 0;
        attachPopup.close();
        scheduleDialog.body = "";
        scheduleDialog.quotedId = "";
        scheduleDialog.close();
        fileDialog.close();
        photosDialog.close();
    }

    function handleReturn(event) {
        if (event.modifiers & Qt.ShiftModifier)
            return;
        event.accepted = true;
        // Quick-reply popup available: Enter inserts the picked body
        // into the field instead of sending (Task 32). A transiently
        // out-of-range index is a no-op, never a send of the token.
        if (composer.quickReplyAvailable) {
            if (quickReplyList.currentIndex >= 0 && quickReplyList.currentIndex < composer.filteredQuickReplies.length)
                composer.insertQuickReply(composer.filteredQuickReplies[quickReplyList.currentIndex].body);
            return;
        }
        composer.trySend();
    }

    // --- Quick replies (Task 32) -----------------------------------
    // Current word start (after the last space/newline before the
    // cursor) and the `/shortcut` token ending at the cursor.
    function tokenStart() {
        const before = field.text.substring(0, field.cursorPosition);
        return Math.max(before.lastIndexOf(" "), before.lastIndexOf("\n")) + 1;
    }

    function slashToken() {
        const token = field.text.substring(composer.tokenStart(), field.cursorPosition);
        return token.startsWith("/") ? token : "";
    }

    function normalizedShortcut(shortcut) {
        const text = String(shortcut ?? "");
        return text.startsWith("/") ? text.slice(1) : text;
    }

    function normalizeReply(entry) {
        let parsed = entry;
        if (typeof parsed === "string") {
            try {
                parsed = JSON.parse(parsed);
            } catch (e) {
                return null;
            }
        }
        if (!parsed || parsed.shortcut === undefined || parsed.body === undefined)
            return null;
        return { id: String(parsed.id ?? ""), shortcut: composer.normalizedShortcut(parsed.shortcut), body: String(parsed.body) };
    }

    function effectiveReplies() {
        const source = composer.quickReplies.length > 0 ? composer.quickReplies : composer._modelQuickReplies;
        let out = [];
        for (let i = 0; i < source.length; i++) {
            const normalized = composer.normalizeReply(source[i]);
            if (normalized)
                out.push(normalized);
        }
        return out;
    }

    function filterQuickReplies() {
        const token = composer.slashToken();
        if (token === "")
            return [];
        const prefix = token.slice(1).toLowerCase();
        let out = [];
        for (const reply of composer.effectiveReplies()) {
            if (reply.shortcut.toLowerCase().startsWith(prefix))
                out.push(reply);
        }
        return out;
    }

    function refreshQuickReplies() {
        if (!composer._quickReplyModel || typeof composer._quickReplyModel.quickReplies !== "function")
            return;
        let parsed = [];
        try {
            parsed = JSON.parse(composer._quickReplyModel.quickReplies());
        } catch (e) {
            return;
        }
        // Injected list wins; otherwise the loaded copy always tracks
        // the store, including the empty result (LabelEditor pattern).
        if (composer.quickReplies.length === 0)
            composer._modelQuickReplies = parsed;
    }

    // Replace the `/shortcut` token before the cursor with `body`
    // (text after the cursor is kept); the popup closes with the token.
    function insertQuickReply(body) {
        const start = composer.tokenStart();
        const end = field.cursorPosition;
        field.text = field.text.substring(0, start) + body + field.text.substring(end);
        field.cursorPosition = start + body.length;
        composer._qrDismissed = true;
        field.forceActiveFocus();
    }

    // AppController-free store read for the popup (Task 32). The model
    // type is created dynamically, not imported: the WhatsAppPlasma
    // module registers its types in-process (no plugin library), so a
    // static import breaks standalone qmltestrunner loads
    // (tst_Composer) while createQmlObject resolves in the app and
    // degrades to the injected `quickReplies` list elsewhere.
    property var _quickReplyModel: null
    Component.onCompleted: {
        try {
            composer._quickReplyModel = Qt.createQmlObject('import io.github.whatsapp_plasma.WhatsAppPlasma; ChatListModel {}', composer);
            composer._quickReplyModel.objectName = "quickReplyModel";
        } catch (e) {
            composer._quickReplyModel = null;
        }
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
                objectName: "emojiButton"
                icon.name: "face-smile"
                text: i18nc("@action:button", "Emoji")
                display: QQC2.AbstractButton.IconOnly
                // M-I18 honest MVP scope: no picker yet (backlog).
                enabled: false
                Accessible.name: i18nc("@action:button", "Insert emoji")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Not available yet")
                QQC2.ToolTip.visible: hovered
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
                // second Esc then closes the conversation. With the
                // quick-reply popup open, the first Esc only closes it.
                Keys.onEscapePressed: {
                    if (composer.quickReplyAvailable)
                        composer._qrDismissed = true;
                    else
                        focus = false;
                }
                Keys.onUpPressed: (event) => {
                    if (composer.quickReplyAvailable) {
                        quickReplyList.moveCurrentIndexUp();
                        event.accepted = true;
                    }
                }
                Keys.onDownPressed: (event) => {
                    if (composer.quickReplyAvailable) {
                        quickReplyList.moveCurrentIndexDown();
                        event.accepted = true;
                    }
                }
                onTextChanged: {
                    composer._qrDismissed = false;
                    const token = composer.slashToken();
                    if (token !== "" && composer._lastSlashToken === "")
                        composer.refreshQuickReplies();
                    composer._lastSlashToken = token;
                }

                // Quick-reply popup (Task 32): opens while the current
                // word is a `/shortcut` token with matches, above the
                // field like the attach grid. Enter/Up/Down/Esc are
                // handled on the field above; clicks insert directly.
                QQC2.Popup {
                    id: quickReplyPopup
                    objectName: "quickReplyPopup"
                    parent: field
                    x: 0
                    y: -height - Kirigami.Units.smallSpacing
                    width: Math.max(field.width, Kirigami.Units.gridUnit * 12)
                    height: quickReplyList.height + padding * 2
                    padding: Kirigami.Units.smallSpacing
                    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
                    visible: composer.quickReplyAvailable
                    // An outside press closes the popup without breaking
                    // the token; sync that into _qrDismissed so the
                    // binding does not resurrect it until the next
                    // keystroke (which resets the flag in onTextChanged).
                    onVisibleChanged: {
                        if (!visible && composer.quickReplyAvailable)
                            composer._qrDismissed = true;
                    }
                    background: Rectangle {
                        color: Kirigami.Theme.backgroundColor
                        radius: Kirigami.Units.largeSpacing
                        border.color: Kirigami.Theme.disabledTextColor
                    }

                    ListView {
                        id: quickReplyList
                        objectName: "quickReplyList"
                        width: parent.width
                        height: Math.min(count, 5) * Kirigami.Units.gridUnit * 2.5
                        model: composer.filteredQuickReplies
                        currentIndex: 0
                        clip: true
                        onCountChanged: {
                            if (count > 0 && currentIndex < 0)
                                currentIndex = 0;
                        }

                        delegate: QQC2.ItemDelegate {
                            required property var modelData
                            width: quickReplyList.width
                            highlighted: ListView.isCurrentItem
                            Accessible.name: i18nc("@info:accessibility", "Quick reply %1", "/" + modelData.shortcut)

                            contentItem: RowLayout {
                                spacing: Kirigami.Units.smallSpacing

                                QQC2.Label {
                                    font.weight: Font.Medium
                                    text: "/" + modelData.shortcut
                                }

                                QQC2.Label {
                                    Layout.fillWidth: true
                                    elide: Text.ElideRight
                                    color: Kirigami.Theme.disabledTextColor
                                    text: modelData.body
                                }
                            }

                            onClicked: composer.insertQuickReply(modelData.body)
                        }
                    }
                }
            }
            // Schedule send (Task 33): only with text to schedule, and
            // never while editing (an edit cannot be deferred).
            QQC2.ToolButton {
                id: scheduleButton
                objectName: "scheduleButton"
                visible: field.text !== "" && composer.editingMsgId === ""
                icon.name: "view-time-schedule"
                text: i18nc("@action:button", "Schedule send")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Schedule send")
                onClicked: {
                    scheduleDialog.body = field.text;
                    scheduleDialog.quotedId = composer.replyToBody;
                    scheduleDialog.open();
                }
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
                        columns: 2
                        rowSpacing: Kirigami.Units.smallSpacing
                        columnSpacing: Kirigami.Units.largeSpacing

                        // Media kinds open a file dialog straight away (P2-4).
                        // Poll/event/contact/location left the menu with
                        // M-I18: their creation dialogs are backlog, and
                        // dead entries must not pretend otherwise.
                        Repeater {
                            // Labels resolve in the delegate (not the
                            // model array) so a missing i18n context can
                            // never take the whole grid down with it.
                            model: [
                                { kind: "file", icon: "document-new" },
                                { kind: "photos", icon: "image-x-generic" }
                            ]
                            delegate: ColumnLayout {
                                required property var modelData
                                spacing: Kirigami.Units.smallSpacing

                                function labelFor(kind) {
                                    switch (kind) {
                                    case "file":
                                        return i18nc("@action:button", "File");
                                    case "photos":
                                        return i18nc("@action:button", "Photos and videos");
                                    default:
                                        return "";
                                    }
                                }

                                QQC2.ToolButton {
                                    Layout.alignment: Qt.AlignHCenter
                                    Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5
                                    Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                                    icon.name: modelData.icon
                                    icon.width: Kirigami.Units.iconSizes.medium
                                    icon.height: Kirigami.Units.iconSizes.medium
                                    text: parent.labelFor(modelData.kind)
                                    display: QQC2.AbstractButton.IconOnly
                                    Accessible.name: parent.labelFor(modelData.kind)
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
                                    text: parent.labelFor(modelData.kind)
                                }
                            }
                        }
                    }
                }
            }


            QQC2.ToolButton {
                id: micButton
                objectName: "micButton"
                visible: field.text === ""
                icon.name: "audio-input-microphone"
                text: i18nc("@action:button", "Voice message")
                display: QQC2.AbstractButton.IconOnly
                // M-I18 honest MVP scope: no recording yet (backlog).
                enabled: false
                Accessible.name: i18nc("@action:button", "Record a voice message")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Not available yet")
                QQC2.ToolTip.visible: hovered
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

    // No paste Shortcut (M-I18): it intercepted Ctrl+V for a backend
    // lot that never landed, starving the text field of text paste.
    // Clipboard-image paste lands with that backlog item, which will
    // hook the field itself instead of a global shortcut.

    // Schedule-send dialog (Task 33): accepting schedules the field
    // text (with any quoted id) and clears the field like a send.
    ScheduleDialog {
        id: scheduleDialog
        onScheduleAccepted: (dueTsMs) => {
            composer.scheduleRequested(scheduleDialog.body, scheduleDialog.quotedId, dueTsMs);
            field.text = "";
        }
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
