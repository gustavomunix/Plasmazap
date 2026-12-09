import QtTest
import QtQuick
import org.kde.kirigami as Kirigami

// Task 32 (P5-5 QML): label chips on chat rows (ChatDelegate), the
// LabelEditor dialog (create/rename/delete signals + per-chat apply
// sheet) and the composer quick-reply popup (typing `/shortcut` opens
// it, Enter inserts the body instead of sending).
import "../src/qml/chats" as Chats
import "../src/qml/labels" as Labels
import "../src/qml/chat" as Chat

TestCase {
    name: "Labels"

    // Walk visual children plus `data` (Popup/Dialog content sits in
    // `data` until the popup opens) and `contentItem` (Kirigami.Dialog
    // wraps its content in a ScrollView whose contentItem holds it).
    function findAllByName(item, name, out) {
        if (item.objectName === name)
            out.push(item);
        let kids = (item.children || []).concat(item.data || []);
        if (item.contentItem && item.contentItem !== item)
            kids.push(item.contentItem);
        for (let i = 0; i < kids.length; i++) {
            if (kids.indexOf(kids[i]) === i)
                findAllByName(kids[i], name, out);
        }
        return out;
    }

    function findByName(item, name) {
        const all = findAllByName(item, name, []);
        return all.length > 0 ? all[0] : null;
    }

    Component {
        id: labelledDelegate
        Chats.ChatDelegate {
            jid: "a@s.whatsapp.net"
            name: ""
            kind: "dm"
            lastTs: 0
            unreadCount: 0
            isMuted: false
            isLocked: false
            pinned: false
            archived: false
            favorite: false
            searchVisible: true
            searchText: ""
            model: ({
                displayName: "Alice",
                lastMessage: "Hi",
                lastMessageIsOwn: false,
                lastMessageSenderName: "",
                isFallbackName: false,
                avatarUrl: "",
                labelNames: ["Trips", "Work"],
                labelColors: ["7", "3"]
            })
            index: 0
        }
    }

    Component {
        id: plainDelegate
        Chats.ChatDelegate {
            jid: "b@s.whatsapp.net"
            name: ""
            kind: "dm"
            lastTs: 0
            unreadCount: 0
            isMuted: false
            isLocked: false
            pinned: false
            archived: false
            favorite: false
            searchVisible: true
            searchText: ""
            model: ({
                displayName: "Bob",
                lastMessage: "Hi",
                lastMessageIsOwn: false,
                lastMessageSenderName: "",
                isFallbackName: false,
                avatarUrl: "",
                labelNames: [],
                labelColors: []
            })
            index: 0
        }
    }

    Component {
        id: editorComponent
        Labels.LabelEditor {
        }
    }

    Component {
        id: composerComponent
        Chat.Composer {
            width: 400
        }
    }

    SignalSpy {
        id: createSpy
        signalName: "createRequested"
    }
    SignalSpy {
        id: renameSpy
        signalName: "renameRequested"
    }
    SignalSpy {
        id: deleteSpy
        signalName: "deleteRequested"
    }
    SignalSpy {
        id: applySpy
        signalName: "applyRequested"
    }
    SignalSpy {
        id: sendSpy
        signalName: "sendRequested"
    }

    // Labelled rows render one chip per label (color dot + name); the
    // guarded model roles land from Task 31 (`labelNames`/`labelColors`).
    function test_labelled_row_shows_chips() {
        const d = labelledDelegate.createObject(null, { width: 360 });
        verify(d !== null, "ChatDelegate failed to instantiate");
        wait(30);
        const chips = findAllByName(d, "labelChip", []);
        verify(chips.length === 2, "expected 2 label chips, got " + chips.length);
        compare(chips[0].chipText, "Trips");
        compare(chips[1].chipText, "Work");
        const row = findByName(d, "labelChips");
        verify(row !== null && row.visible, "chip row must be visible for labelled chats");
        d.destroy();
    }

    // Unlabelled rows render no chip row at all (and no extra height).
    function test_unlabelled_row_hides_chips() {
        const d = plainDelegate.createObject(null, { width: 360 });
        verify(d !== null, "ChatDelegate failed to instantiate");
        wait(30);
        const chips = findAllByName(d, "labelChip", []);
        compare(chips.length, 0);
        const row = findByName(d, "labelChips");
        verify(row === null || !row.visible, "chip row must be hidden without labels");
        d.destroy();
    }

    // The editor lists the injected labels and reports create/rename,
    // two-step delete and per-chat apply through its signals.
    function test_label_editor_signals() {
        const e = editorComponent.createObject(null, { width: 480, height: 640 });
        verify(e !== null, "LabelEditor failed to instantiate");
        e.labelsList = [{ "id": "1", "name": "Work", "color": "3" }, { "id": "2", "name": "Trips", "color": "7" }];
        e.open();
        wait(80);
        const rows = findAllByName(e, "labelRow", []);
        verify(rows.length === 2, "expected 2 label rows, got " + rows.length);

        createSpy.target = e;
        renameSpy.target = e;
        deleteSpy.target = e;
        applySpy.target = e;

        // Create: fill the form and submit.
        const nameField = findByName(e, "labelNameField");
        verify(nameField !== null, "label name field must exist");
        nameField.text = "Family";
        e.formColor = "5";
        e.submitLabelForm();
        verify(createSpy.count === 1, "createRequested expected once, got " + createSpy.count);
        compare(createSpy.signalArguments[0][0], "Family");
        compare(String(createSpy.signalArguments[0][1]), "5");

        // Rename: editing an existing label emits renameRequested.
        e.beginEdit("1", "Work", "3");
        nameField.text = "Job";
        e.submitLabelForm();
        verify(renameSpy.count === 1, "renameRequested expected once, got " + renameSpy.count);
        compare(String(renameSpy.signalArguments[0][0]), "1");
        compare(String(renameSpy.signalArguments[0][1]), "Job");
        compare(String(renameSpy.signalArguments[0][2]), "3");
        compare(createSpy.count, 1);

        // Delete is armed first, confirmed second.
        e.requestDelete("2");
        verify(deleteSpy.count === 0, "first delete press must only arm the confirmation");
        e.requestDelete("2");
        verify(deleteSpy.count === 1, "second delete press must emit deleteRequested");

        e.destroy();
    }

    // Per-chat apply: checked labels are reported for the target chat.
    function test_label_editor_apply_sheet() {
        const e = editorComponent.createObject(null, { width: 480, height: 640 });
        verify(e !== null, "LabelEditor failed to instantiate");
        e.labelsList = [{ "id": "1", "name": "Work", "color": "3" }, { "id": "2", "name": "Trips", "color": "7" }];
        applySpy.target = e;
        e.openForChat("a@s.whatsapp.net", ["2"]);
        wait(30);
        e.submitApply();
        verify(applySpy.count === 1, "applyRequested expected once, got " + applySpy.count);
        compare(String(applySpy.signalArguments[0][0]), "a@s.whatsapp.net");
        compare(String(applySpy.signalArguments[0][1]), "2");
        e.destroy();
    }

    // Typing `/th` opens the quick-reply popup filtered to matching
    // shortcuts; Enter inserts the body and never sends. Key events
    // cannot be routed to a parent-less createObject under
    // qmltestrunner, so Enter goes through `handleReturn` — the exact
    // handler `Keys.onReturnPressed` calls in the app.
    function test_composer_quick_reply_popup() {
        const c = composerComponent.createObject(null, { width: 400 });
        verify(c !== null, "Composer failed to instantiate");
        c.quickReplies = [{ "id": "1", "shortcut": "thanks", "body": "Thank you!" }, { "id": "2", "shortcut": "hi", "body": "Hello" }];
        sendSpy.target = c;
        sendSpy.clear();
        const field = findByName(c, "composerField");
        verify(field !== null, "composerField must exist");
        field.text = "/th";
        field.cursorPosition = field.text.length;
        wait(80);
        // Popup.visible needs a window scene (parent-less probe has
        // none); availability is the state Enter and the binding use.
        verify(c.quickReplyAvailable, "popup must be available for a /shortcut token");
        compare(c.quickReplyMatchCount, 1);
        const event = { modifiers: 0, accepted: false };
        c.handleReturn(event);
        wait(30);
        verify(event.accepted, "Enter must be consumed by the popup");
        compare(field.text, "Thank you!");
        compare(sendSpy.count, 0);
        c.destroy();
    }

    // A plain word never opens the popup, and Enter still sends.
    function test_composer_plain_text_sends() {
        const c = composerComponent.createObject(null, { width: 400 });
        verify(c !== null, "Composer failed to instantiate");
        c.quickReplies = [{ "id": "1", "shortcut": "thanks", "body": "Thank you!" }];
        sendSpy.target = c;
        sendSpy.clear();
        const field = findByName(c, "composerField");
        verify(field !== null, "composerField must exist");
        field.text = "hello";
        field.cursorPosition = field.text.length;
        wait(80);
        verify(!c.quickReplyAvailable, "popup must stay closed for plain text");
        c.handleReturn({ modifiers: 0, accepted: false });
        wait(30);
        compare(sendSpy.count, 1);
        c.destroy();
    }

    // Fix round (Important): the loaded copy tracks the store in both
    // directions — once the store empties, reopening shows no ghost
    // rows. The injected list still wins over the loaded copy.
    function test_label_editor_loaded_labels_clear_when_store_empties() {
        const e = editorComponent.createObject(null, { width: 480, height: 640 });
        verify(e !== null, "LabelEditor failed to instantiate");
        e._modelLabels = [{ "id": "1", "name": "Work", "color": "3" }];
        wait(30);
        compare(e.effectiveLabels.length, 1);
        compare(findAllByName(e, "labelRow", []).length, 1);
        // Store emptied elsewhere: refresh would assign [] to the
        // loaded copy; effective rows must clear with it.
        e._modelLabels = [];
        wait(30);
        compare(e.effectiveLabels.length, 0);
        compare(findAllByName(e, "labelRow", []).length, 0);
        // Injected list wins over whatever the loaded copy holds.
        e.labelsList = [{ "id": "9", "name": "Injected", "color": "0" }];
        e._modelLabels = [{ "id": "1", "name": "Work", "color": "3" }];
        wait(30);
        compare(e.effectiveLabels.length, 1);
        compare(String(e.effectiveLabels[0].id), "9");
        e.destroy();
    }

    // Fix round (Minor): toggle semantics behind the apply-sheet
    // checkboxes, and the Save button enablement from the name field.
    function test_label_editor_toggle_and_save_button() {
        const e = editorComponent.createObject(null, { width: 480, height: 640 });
        verify(e !== null, "LabelEditor failed to instantiate");
        e.labelsList = [{ "id": "1", "name": "Work", "color": "3" }, { "id": "2", "name": "Trips", "color": "7" }];
        applySpy.target = e;
        applySpy.clear();
        e.openForChat("a@s.whatsapp.net", ["2"]);
        verify(e.isSelected("2"), "preselected label must report selected");
        verify(!e.isSelected("1"), "unselected label must report unselected");
        e.toggleLabel("2");
        verify(!e.isSelected("2"), "toggle must deselect");
        e.toggleLabel("1");
        verify(e.isSelected("1"), "toggle must select");
        e.submitApply();
        verify(applySpy.count === 1, "applyRequested expected once");
        compare(String(applySpy.signalArguments[0][1]), "1");

        const nameField = findByName(e, "labelNameField");
        const saveButton = findByName(e, "labelSaveButton");
        verify(nameField !== null && saveButton !== null, "form controls must exist");
        nameField.text = "";
        verify(!saveButton.enabled, "Save must be disabled with an empty name");
        nameField.text = "Family";
        wait(30);
        verify(saveButton.enabled, "Save must enable once a name is typed");
        e.destroy();
    }

    // Fix round (Minor): a transiently out-of-range popup index makes
    // Enter a no-op — it must never send the partial `/token`.
    function test_composer_invalid_index_is_noop() {
        const c = composerComponent.createObject(null, { width: 400 });
        verify(c !== null, "Composer failed to instantiate");
        c.quickReplies = [{ "id": "1", "shortcut": "thanks", "body": "Thank you!" }];
        sendSpy.target = c;
        sendSpy.clear();
        const field = findByName(c, "composerField");
        verify(field !== null, "composerField must exist");
        field.text = "/th";
        field.cursorPosition = field.text.length;
        wait(80);
        verify(c.quickReplyAvailable, "popup must be available");
        c.quickReplyCurrentIndex = 5;
        wait(30);
        c.handleReturn({ modifiers: 0, accepted: false });
        wait(30);
        compare(field.text, "/th");
        compare(sendSpy.count, 0);
        c.destroy();
    }
}
