// SPDX-License-Identifier: GPL-3.0-or-later
// Composer (Kaidan ChatPageSendingPane structure): reply/edit preview strip
// plus an expanding field with attach grid, emoji, voice and send actions on
// one themed surface. Enter sends, Shift+Enter/Ctrl+Enter insert a newline;
// the mic becomes send while the field holds text. Attachments (picker,
// drop, paste) open one send-confirmation dialog first (T48). Emoji picker
// and voice recording are backlog (M-I18): their buttons stay honestly
// disabled with a tooltip instead of emitting into the void.
import QtCore as CoreQt
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtMultimedia as Multimedia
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
    // "file" or "photos", fileUrl is the picked `file://` URL). T48:
    // emitted only after the send-confirmation dialog; caption and
    // the view-once toggle ride along (defaults keep old handlers
    // working).
    signal fileChosen(string kind, string fileUrl, string caption, bool viewOnce)
    // T48 typing-out: true = composing, false = paused. The host
    // (ChatPage) routes it to MessageModel.setTypingOut for chatJid.
    signal typingOutRequested(bool typing)
    // T49 PTT panel: confirmed recorded note (PCM WAV file URL).
    signal voiceNoteRequested(string fileUrl)
    // Open chat JID (host-bound); typing-out stays silent while "".
    property string chatJid: ""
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
        // T49: the wire mention list ships with this send only.
        composer.pendingMentionJids = [];
    }

    // PERF-2: clear every per-chat transient when the reused composer
    // switches chats (ChatPage calls this from onChatJidChanged before
    // openNewest): field text, reply/edit preview, quick-reply popup
    // state and every open attach/schedule/file surface. The global
    // quick-reply store (quickReplies/_modelQuickReplies) is not
    // per-chat and survives.
    function resetChatState() {
        composer._typingActive = false;
        composer.cancelPtt();
        composer.pendingMentionJids = [];
        composer._mentionDismissed = false;
        mentionList.currentIndex = 0;
        emojiPopup.close();
        composer.cancelPendingAttachment();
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

    // T55: Enter-sends preference shared with General settings
    // (QSettings "Shell/enterSends", default on; guarded for bare
    // test runners where Settings can be inert).
    CoreQt.Settings {
        id: composerStore
        category: "Shell"
        property bool enterSends: true
    }

    function enterSendsEnabled() {
        try {
            return composerStore.enterSends !== false;
        } catch (e) {
            return true;
        }
    }

    function handleReturn(event) {
        // T48/T55: Ctrl+Enter (or Enter with enter-sends off) inserts
        // a newline instead of sending.
        if ((event.modifiers & Qt.ControlModifier) || !composer.enterSendsEnabled()) {
            event.accepted = true;
            const pos = field.cursorPosition;
            field.insert(pos, "\n");
            return;
        }
        if (event.modifiers & Qt.ShiftModifier)
            return;
        event.accepted = true;
        // T49: @mention popup available: Enter inserts the pick
        // (records its JID for the wire mentionedJid list).
        if (composer.mentionAvailable) {
            if (mentionList.currentIndex >= 0 && mentionList.currentIndex < composer.filteredMentions.length)
                composer.insertMention(composer.filteredMentions[mentionList.currentIndex]);
            return;
        }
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

    // --- T48 typing-out + drafts -----------------------------------
    // Composing fires on the empty->text transition, paused when the
    // field empties (send included); a 2 s renewal keeps the backend
    // auto-pause (2.5 s) from firing mid-sentence. Draft restores run
    // under _restoringDraft so they never emit a phantom composing.
    property bool _restoringDraft: false
    property bool _typingActive: false

    function noteTypingTextChanged() {
        if (composer._restoringDraft)
            return;
        if (field.text === "") {
            if (composer._typingActive) {
                composer._typingActive = false;
                if (composer.chatJid !== "")
                    composer.typingOutRequested(false);
            }
        } else if (!composer._typingActive) {
            composer._typingActive = true;
            if (composer.chatJid !== "")
                composer.typingOutRequested(true);
        }
    }

    function restoreDraft(text) {
        composer._restoringDraft = true;
        field.text = text ?? "";
        composer._restoringDraft = false;
        composer._typingActive = field.text !== "";
    }

    Timer {
        id: typingRenewTimer
        interval: 2000
        repeat: true
        running: composer._typingActive && composer.chatJid !== ""
        onTriggered: composer.typingOutRequested(true)
    }

    // --- T48 send confirmation (picker / drop / paste unified) -----
    property string _pendingKind: ""
    property string _pendingUrl: ""

    function pendingFileLabel() {
        const url = composer._pendingUrl;
        const at = url.lastIndexOf("/");
        return at >= 0 ? decodeURIComponent(url.slice(at + 1)) : url;
    }

    // Guarded i18n (bare qmltestrunner has no ki18n context): the
    // confirm path calls sendAsOptions imperatively and must never
    // throw before emitting.
    function loc(fmt) {
        return typeof i18nc === "function" ? i18nc("@item:inlistbox", fmt) : fmt;
    }

    function sendAsOptions() {
        switch (composer._pendingKind) {
        case "photos":
            return [
                { value: "photos", label: composer.loc("Send as photo or video") },
                { value: "document", label: composer.loc("Send as document") }
            ];
        case "audio":
            return [
                { value: "audio", label: composer.loc("Send as audio") },
                { value: "document", label: composer.loc("Send as document") }
            ];
        case "sticker":
            return [{ value: "sticker", label: composer.loc("Send as sticker") }];
        default:
            return [{ value: "file", label: composer.loc("Send as document") }];
        }
    }

    function confirmedKind() {
        if (confirmPttSwitch.checked && composer._pendingKind === "audio")
            return "ptt";
        const opt = composer.sendAsOptions()[confirmSendAs.currentIndex];
        return opt ? opt.value : composer._pendingKind;
    }

    function offerAttachment(kind, fileUrl) {
        composer._pendingKind = kind;
        composer._pendingUrl = fileUrl;
        confirmCaption.text = "";
        confirmViewOnceSwitch.checked = false;
        confirmPttSwitch.checked = false;
        confirmSendAs.currentIndex = 0;
        sendConfirmDialog.open();
    }

    function confirmPendingAttachment() {
        sendConfirmDialog.close();
        if (composer._pendingUrl === "")
            return;
        const kind = composer.confirmedKind();
        const url = composer._pendingUrl;
        composer._pendingKind = "";
        composer._pendingUrl = "";
        composer.fileChosen(kind, url, confirmCaption.text, confirmViewOnceSwitch.checked);
    }

    function cancelPendingAttachment() {
        composer._pendingKind = "";
        composer._pendingUrl = "";
        sendConfirmDialog.close();
    }

    // Host seam for clipboard images (T48): QML cannot read image
    // data off the system clipboard, so the shell hands pasted file
    // URLs here; text paste stays with the field's native handling.
    function handlePaste(fileUrl) {
        if (!fileUrl)
            return;
        composer.offerAttachment(composer.kindForUrl(fileUrl), fileUrl);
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

    // --- T49 mentions (@popup over real participants) -------------
    // Hosts inject `mentionCandidates` ({jid,name}); ChatPage fills
    // them from the stored group roster. The pick inserts "@Name "
    // and records the JID in pendingMentionJids, which rides the
    // send as the wire mentionedJid list (ChatPage -> sendText).
    property var mentionCandidates: []
    property var pendingMentionJids: []
    property bool _mentionDismissed: false

    readonly property var filteredMentions: composer.filterMentions()
    readonly property bool mentionAvailable: !composer._mentionDismissed && composer.mentionToken() !== "" && composer.filteredMentions.length > 0
    readonly property int mentionMatchCount: composer.filteredMentions.length

    function mentionToken() {
        const token = field.text.substring(composer.tokenStart(), field.cursorPosition);
        return token.startsWith("@") ? token : "";
    }

    function filterMentions() {
        const token = composer.mentionToken();
        if (token === "")
            return [];
        const prefix = token.slice(1).toLowerCase();
        return composer.mentionCandidates.filter(cand => String(cand.name ?? "").toLowerCase().startsWith(prefix)
            || String(cand.jid ?? "").toLowerCase().startsWith(prefix)).slice(0, 6);
    }

    function insertMention(cand) {
        const start = composer.tokenStart();
        const end = field.cursorPosition;
        const inserted = "@" + cand.name + " ";
        field.text = field.text.substring(0, start) + inserted + field.text.substring(end);
        field.cursorPosition = start + inserted.length;
        if (composer.pendingMentionJids.indexOf(cand.jid) === -1)
            composer.pendingMentionJids.push(cand.jid);
        composer._mentionDismissed = true;
        field.forceActiveFocus();
    }

    // --- T49 emoji picker ------------------------------------------
    property var emojiChoices: ["😀", "😂", "😍", "😮", "😢", "😡", "👍", "❤️", "🙏", "🔥", "🎉", "👏", "😎", "🤔", "😴", "😭", "🥳", "😇", "🤣", "😋", "🙄", "💯", "✨", "💪"]

    // Insert at the cursor, replacing any selection (picker keeps
    // the field focus/selection state intact across the popup).
    function insertEmoji(emoji) {
        const start = field.selectionStart;
        const end = field.selectionEnd;
        if (start !== end)
            field.remove(start, end);
        const at = start !== end ? start : field.cursorPosition;
        field.insert(at, emoji);
        field.cursorPosition = at + emoji.length;
        field.forceActiveFocus();
    }

    // --- T49 PTT panel ----------------------------------------------
    // Hold the mic (or toggle it from the keyboard): recording runs
    // with an elapsed timer; release lands in preview (<1s refuses
    // with a warning, 600s caps); Send emits the WAV capture URL.
    property string _pttState: "idle"
    property int _pttElapsedMs: 0
    property bool _pttTooShort: false
    property string _pttFileUrl: ""
    property bool _pttByHold: false
    readonly property int pttMinMs: 1000
    readonly property int pttMaxMs: 600000

    function pttElapsedText() {
        const secs = Math.floor(composer._pttElapsedMs / 1000);
        return Math.floor(secs / 60) + ":" + String(secs % 60).padStart(2, "0");
    }

    function pttOutputUrl() {
        try {
            const base = CoreQt.StandardPaths.writableLocation(CoreQt.StandardPaths.CacheLocation);
            return "file://" + base + "/plasmazap-ptt.wav";
        } catch (e) {
            return "file:///tmp/plasmazap-ptt.wav";
        }
    }

    function pttRecorderStart() {
        try {
            const r = pttRecorderLoader.item;
            if (r) {
                r.outputLocation = composer.pttOutputUrl();
                r.record();
            }
        } catch (e) {}
    }

    function pttRecorderStop() {
        try {
            const r = pttRecorderLoader.item;
            if (r)
                r.stop();
        } catch (e) {}
    }

    function startPtt() {
        if (composer._pttState !== "idle")
            return;
        composer._pttTooShort = false;
        composer._pttElapsedMs = 0;
        composer._pttFileUrl = composer.pttOutputUrl();
        composer._pttState = "recording";
        composer.pttRecorderStart();
    }

    function releasePtt() {
        if (composer._pttState !== "recording")
            return;
        composer.pttRecorderStop();
        if (composer._pttElapsedMs < composer.pttMinMs) {
            composer._pttState = "idle";
            composer._pttTooShort = true;
            composer._pttFileUrl = "";
        } else {
            composer._pttState = "preview";
        }
    }

    function cancelPtt() {
        composer.pttRecorderStop();
        composer._pttState = "idle";
        composer._pttElapsedMs = 0;
        composer._pttFileUrl = "";
        composer._pttTooShort = false;
    }

    function confirmPttSend() {
        if (composer._pttState !== "preview")
            return;
        const url = composer._pttFileUrl;
        composer._pttState = "idle";
        composer._pttElapsedMs = 0;
        composer._pttFileUrl = "";
        composer.voiceNoteRequested(url);
    }

    Timer {
        id: pttTimer
        interval: 50
        repeat: true
        running: composer._pttState === "recording"
        onTriggered: {
            composer._pttElapsedMs += interval;
            if (composer._pttElapsedMs >= composer.pttMaxMs)
                composer.releasePtt();
        }
    }

    // Loads an edit body with the cursor at the end (T49 edit swap).
    function loadEditText(body) {
        field.text = body ?? "";
        field.cursorPosition = field.text.length;
        composer._typingActive = field.text !== "";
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

    // T49 PTT panel: recording/preview chrome above the input pane.
    Rectangle {
        objectName: "pttPanel"
        Layout.fillWidth: true
        visible: composer._pttState !== "idle" || composer._pttTooShort
        radius: Kirigami.Units.largeSpacing
        color: Kirigami.Theme.alternateBackgroundColor
        implicitHeight: pttPanelRow.implicitHeight + Kirigami.Units.smallSpacing * 2

        RowLayout {
            id: pttPanelRow
            anchors.fill: parent
            anchors.margins: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                source: "audio-input-microphone"
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                color: composer._pttState === "recording" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
            }

            QQC2.Label {
                objectName: "pttElapsedLabel"
                text: composer._pttState === "recording"
                    ? i18nc("@info", "Recording… %1", composer.pttElapsedText())
                    : (composer._pttState === "preview"
                        ? i18nc("@info", "Voice message · %1", composer.pttElapsedText())
                        : "")
                Accessible.name: i18nc("@info:accessibility", "Voice recorder")
            }

            QQC2.Label {
                objectName: "pttTooShortLabel"
                Layout.fillWidth: true
                visible: composer._pttTooShort && composer._pttState === "idle"
                wrapMode: Text.Wrap
                color: Kirigami.Theme.negativeTextColor
                text: i18nc("@info", "Voice messages must be at least 1 second long")
            }

            Item {
                Layout.fillWidth: true
                visible: !composer._pttTooShort || composer._pttState !== "idle"
            }

            QQC2.Button {
                objectName: "pttCancelButton"
                visible: composer._pttState !== "idle"
                icon.name: "dialog-close"
                text: i18nc("@action:button", "Discard")
                Accessible.name: i18nc("@action:button", "Discard recording")
                onClicked: composer.cancelPtt()
            }

            QQC2.Button {
                objectName: "pttSendButton"
                visible: composer._pttState === "preview"
                icon.name: "mail-send"
                text: i18nc("@action:button", "Send voice message")
                Accessible.name: i18nc("@action:button", "Send voice message")
                onClicked: composer.confirmPttSend()
            }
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
                        composer.offerAttachment(composer.kindForUrl(url.toString()), url.toString());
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
                id: emojiButton
                objectName: "emojiButton"
                icon.name: "face-smile"
                text: i18nc("@action:button", "Emoji")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Insert emoji")
                onClicked: emojiPopup.visible ? emojiPopup.close() : emojiPopup.open()

                // T49 emoji picker: inserts at the cursor (selection
                // replaced), field keeps focus after each pick.
                QQC2.Popup {
                    id: emojiPopup
                    objectName: "emojiPopup"
                    parent: emojiButton
                    y: -height - Kirigami.Units.smallSpacing
                    padding: Kirigami.Units.smallSpacing
                    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
                    background: Rectangle {
                        color: Kirigami.Theme.backgroundColor
                        radius: Kirigami.Units.largeSpacing
                        border.color: Kirigami.Theme.disabledTextColor
                    }

                    Grid {
                        columns: 8
                        spacing: Kirigami.Units.smallSpacing

                        Repeater {
                            model: composer.emojiChoices

                            delegate: QQC2.ToolButton {
                                required property var modelData
                                text: String(modelData)
                                Accessible.name: i18nc("@info:accessibility", "Insert emoji %1", String(modelData))
                                onClicked: composer.insertEmoji(String(modelData))
                            }
                        }
                    }
                }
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
                    if (composer.mentionAvailable)
                        composer._mentionDismissed = true;
                    else if (composer.quickReplyAvailable)
                        composer._qrDismissed = true;
                    else
                        focus = false;
                }
                Keys.onUpPressed: (event) => {
                    if (composer.mentionAvailable) {
                        mentionList.moveCurrentIndexUp();
                        event.accepted = true;
                    } else if (composer.quickReplyAvailable) {
                        quickReplyList.moveCurrentIndexUp();
                        event.accepted = true;
                    }
                }
                Keys.onDownPressed: (event) => {
                    if (composer.mentionAvailable) {
                        mentionList.moveCurrentIndexDown();
                        event.accepted = true;
                    } else if (composer.quickReplyAvailable) {
                        quickReplyList.moveCurrentIndexDown();
                        event.accepted = true;
                    }
                }
                onTextChanged: {
                    composer.noteTypingTextChanged();
                    composer._mentionDismissed = false;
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

                // T49 @mention popup (mirrors the quick-reply popup):
                // participants filtered by the @token, max 6 rows.
                QQC2.Popup {
                    id: mentionPopup
                    objectName: "mentionPopup"
                    parent: field
                    x: 0
                    y: -height - Kirigami.Units.smallSpacing
                    width: Math.max(field.width, Kirigami.Units.gridUnit * 12)
                    height: mentionList.height + padding * 2
                    padding: Kirigami.Units.smallSpacing
                    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
                    visible: composer.mentionAvailable
                    onVisibleChanged: {
                        if (!visible && composer.mentionAvailable)
                            composer._mentionDismissed = true;
                    }
                    background: Rectangle {
                        color: Kirigami.Theme.backgroundColor
                        radius: Kirigami.Units.largeSpacing
                        border.color: Kirigami.Theme.disabledTextColor
                    }

                    ListView {
                        id: mentionList
                        objectName: "mentionList"
                        width: parent.width
                        height: Math.min(count, 6) * Kirigami.Units.gridUnit * 2.5
                        model: composer.filteredMentions
                        currentIndex: 0
                        clip: true
                        onCountChanged: {
                            if (count > 0 && currentIndex < 0)
                                currentIndex = 0;
                        }

                        delegate: QQC2.ItemDelegate {
                            required property var modelData
                            width: mentionList.width
                            highlighted: ListView.isCurrentItem
                            Accessible.name: i18nc("@info:accessibility", "Mention %1", modelData.name)

                            contentItem: QQC2.Label {
                                elide: Text.ElideRight
                                text: "@" + modelData.name
                            }

                            onClicked: composer.insertMention(modelData)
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


            // T49 PTT: press-and-hold records (release previews);
            // keyboard activation (clicked without hold) toggles.
            QQC2.ToolButton {
                id: micButton
                objectName: "micButton"
                visible: field.text === "" && composer._pttState === "idle"
                icon.name: "audio-input-microphone"
                text: i18nc("@action:button", "Voice message")
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: i18nc("@action:button", "Hold to record a voice message")
                QQC2.ToolTip.text: i18nc("@info:tooltip", "Hold to record a voice message")
                QQC2.ToolTip.visible: hovered
                onPressed: {
                    composer._pttByHold = true;
                    composer.startPtt();
                }
                onReleased: {
                    composer.releasePtt();
                    composer._pttByHold = false;
                }
                onClicked: {
                    if (!composer._pttByHold) {
                        if (composer._pttState === "idle")
                            composer.startPtt();
                        else if (composer._pttState === "recording")
                            composer.releasePtt();
                    }
                }
                onCanceled: {
                    composer.cancelPtt();
                    composer._pttByHold = false;
                }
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

    // No paste Shortcut (M-I18/T48): it intercepted Ctrl+V and
    // starved the text field of text paste. Clipboard-image paste
    // enters via handlePaste() (host seam above) instead.

    // Schedule-send dialog (Task 33): accepting schedules the field
    // text (with any quoted id) and clears the field like a send.
    // T49 capture: QtMultimedia recorder writes the PCM WAV the
    // backend decodes (record.rs). Created only while recording so
    // idle shells never touch an audio device.
    Loader {
        id: pttRecorderLoader
        active: composer._pttState === "recording"
        sourceComponent: Multimedia.MediaRecorder {
            id: pttRecorderItem
        }
    }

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
        onAccepted: composer.offerAttachment("file", selectedFile.toString())
    }

    FileDialog {
        id: photosDialog
        title: i18nc("@title", "Attach photos and videos")
        fileMode: FileDialog.OpenFiles
        nameFilters: [i18nc("@info", "Media files") + " (*.jpg *.jpeg *.png *.webp *.gif *.mp4 *.mov *.webm)"]
        onAccepted: {
            for (const file of selectedFiles)
                composer.offerAttachment("photos", file.toString());
        }
    }

    // T48 send confirmation: preview name + real caption + send-as +
    // view-once/PTT toggles for picker, drop and paste alike. Nothing
    // emits fileChosen until Confirm.
    Kirigami.Dialog {
        id: sendConfirmDialog
        objectName: "sendConfirmDialog"
        title: i18nc("@title", "Send attachment")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 24
        maximumWidth: preferredWidth
        closePolicy: QQC2.Dialog.CloseOnEscape

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideMiddle
                font.weight: Font.Medium
                text: composer.pendingFileLabel()
                Accessible.name: i18nc("@info:accessibility", "Attachment to send")
            }

            QQC2.ComboBox {
                id: confirmSendAs
                objectName: "sendConfirmAs"
                Layout.fillWidth: true
                model: composer.sendAsOptions()
                textRole: "label"
                Accessible.name: i18nc("@info:accessibility", "Send as")
            }

            QQC2.TextField {
                id: confirmCaption
                objectName: "sendConfirmCaption"
                Layout.fillWidth: true
                placeholderText: i18nc("@info:placeholder", "Caption (optional)")
                Accessible.name: i18nc("@info:accessibility", "Caption")
                onAccepted: composer.confirmPendingAttachment()
            }

            QQC2.Switch {
                id: confirmViewOnceSwitch
                objectName: "sendConfirmViewOnce"
                Layout.fillWidth: true
                visible: composer._pendingKind === "photos" || composer._pendingKind === "audio"
                text: i18nc("@option:check", "View once")
                Accessible.name: i18nc("@info:accessibility", "Send as view once")
            }

            QQC2.Switch {
                id: confirmPttSwitch
                objectName: "sendConfirmPtt"
                Layout.fillWidth: true
                visible: composer._pendingKind === "audio"
                text: i18nc("@option:check", "Send as voice message")
                Accessible.name: i18nc("@info:accessibility", "Send as voice message instead of audio file")
            }
        }

        footer: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.Button {
                objectName: "sendCancelButton"
                Layout.fillWidth: true
                text: i18nc("@action:button", "Cancel")
                onClicked: composer.cancelPendingAttachment()
            }

            QQC2.Button {
                objectName: "sendConfirmButton"
                Layout.fillWidth: true
                icon.name: "mail-send"
                text: i18nc("@action:button", "Send")
                onClicked: composer.confirmPendingAttachment()
            }
        }
    }

    function kindForUrl(url) {
        const lower = url.toLowerCase();
        // T48: audio files classify as audio (not document), webp
        // stickers as sticker (the T46 sticker renderer).
        if (lower.endsWith(".mp3") || lower.endsWith(".ogg") || lower.endsWith(".oga")
            || lower.endsWith(".opus") || lower.endsWith(".m4a") || lower.endsWith(".aac")
            || lower.endsWith(".wav") || lower.endsWith(".flac"))
            return "audio";
        if (lower.endsWith(".webp"))
            return "sticker";
        if (lower.endsWith(".jpg") || lower.endsWith(".jpeg") || lower.endsWith(".png")
            || lower.endsWith(".gif") || lower.endsWith(".mp4")
            || lower.endsWith(".mov") || lower.endsWith(".webm"))
            return "photos";
        return "file";
    }
}
