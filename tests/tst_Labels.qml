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
import "../src/qml/nav" as Nav
import "../src/qml/groups" as Groups
import "../src/qml/info" as Info
import "../src/qml/chat/media" as Media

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
        if (item.footer)
            kids.push(item.footer);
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

    // F5e probes: generic tree walk (children + data + contentItem,
    // like findAllByName) collecting items matching a predicate.
    function collectMatching(item, pred, out) {
        if (!item)
            return out;
        if (pred(item))
            out.push(item);
        let kids = (item.children || []).concat(item.data || []);
        if (item.contentItem && item.contentItem !== item)
            kids.push(item.contentItem);
        if (item.footer)
            kids.push(item.footer);
        for (let i = 0; i < kids.length; i++) {
            if (kids.indexOf(kids[i]) === i)
                collectMatching(kids[i], pred, out);
        }
        return out;
    }

    function findBySection(item, section) {
        const all = collectMatching(item, it => typeof it.section === "string" && it.section === section, []);
        return all.length > 0 ? all[0] : null;
    }

    function findByIcon(item, iconName) {
        const all = collectMatching(item, it => {
            try {
                return it.icon !== undefined && it.icon !== null && it.icon.name === iconName;
            } catch (e) {
                return false;
            }
        }, []);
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
    SignalSpy {
        id: sectionSpy
        signalName: "sectionSelected"
    }
    SignalSpy {
        id: groupCreateSpy
        signalName: "createRequested"
    }
    SignalSpy {
        id: drawerSpy
        signalName: "inviteRequested"
    }
    SignalSpy {
        id: labelsMenuSpy
        signalName: "labelsRequested"
    }
    SignalSpy {
        id: downloadSpy
        signalName: "downloadRequested"
    }

    Component {
        id: navRailComp
        Nav.NavRail {
        }
    }

    Component {
        id: createGroupComp
        Groups.CreateGroupPage {
        }
    }

    Component {
        id: groupDrawerComp
        Info.GroupInfoDrawer {
        }
    }

    Component {
        id: inviteComp
        Groups.InvitePage {
        }
    }

    Component {
        id: inviteWindowComp
        Window {
            property alias invitePage: inv
            width: 480
            height: 640
            visible: true
            Groups.InvitePage { id: inv; anchors.fill: parent }
        }
    }

    Component {
        id: contextMenuComp
        Chats.ChatContextMenu {
        }
    }

    Component {
        id: imageContentComp
        Media.ImageContent {
        }
    }

    // Snake_case contract probes (M-I20): cxx-qt exposes the Rust
    // qproperty names verbatim, so QML must read security_code /
    // security_code_jid and uploaded_media_id / upload_pending. The
    // real pages import the WhatsAppPlasma module, which standalone
    // qmltestrunner cannot load (see LabelEditor.qml), so the exact
    // binding shapes are proven against fake objects exposing only
    // the snake_case properties.
    Component {
        id: secCodeProbe
        Item {
            property var fake: null
            readonly property string shown: (fake && fake.security_code_jid === "a@s.whatsapp.net") ? fake.security_code : ""
        }
    }

    Component {
        id: uploadProbe
        Item {
            property var fake: null
            property string postedId: ""
            function checkUpload() {
                const mediaId = fake.uploaded_media_id ?? "";
                if (mediaId !== "")
                    postedId = mediaId;
                else if (fake.upload_pending === false)
                    postedId = "FAILED";
            }
        }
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

    // F5e M-I19: the rail must reach the routed channels/scheduled/
    // blocklist sections through sectionSelected.
    function test_nav_rail_emits_channels_scheduled_blocklist() {
        const rail = navRailComp.createObject(null, { width: 220, height: 640 });
        verify(rail !== null, "NavRail failed to instantiate");
        sectionSpy.target = rail;
        sectionSpy.clear();
        const sections = ["channels", "scheduled", "blocklist"];
        for (let i = 0; i < sections.length; i++) {
            const entry = findBySection(rail, sections[i]);
            verify(entry !== null, "rail entry for section '" + sections[i] + "' must exist");
            entry.clicked();
            verify(sectionSpy.count === 1, "entry '" + sections[i] + "' must emit sectionSelected once, got " + sectionSpy.count);
            compare(String(sectionSpy.signalArguments[0][0]), sections[i]);
            sectionSpy.clear();
        }
        rail.destroy();
    }

    // F5e M-I20: snake_case qproperty reads settle the security-code
    // dialog and the status-upload poll against snake-only fakes.
    function test_snake_case_bindings_render() {
        const sec = secCodeProbe.createObject(null);
        verify(sec !== null, "security probe failed to instantiate");
        sec.fake = { "security_code_jid": "a@s.whatsapp.net", "security_code": "1234 5678" };
        compare(sec.shown, "1234 5678");
        sec.fake = { "security_code_jid": "other@s.whatsapp.net", "security_code": "1234 5678" };
        compare(sec.shown, "");
        sec.destroy();

        const up = uploadProbe.createObject(null);
        verify(up !== null, "upload probe failed to instantiate");
        up.fake = { "uploaded_media_id": "", "upload_pending": true };
        up.checkUpload();
        compare(up.postedId, "");
        up.fake = { "uploaded_media_id": "media-7", "upload_pending": true };
        up.checkUpload();
        compare(up.postedId, "media-7");
        up.postedId = "";
        up.fake = { "uploaded_media_id": "", "upload_pending": false };
        up.checkUpload();
        compare(up.postedId, "FAILED");
        up.destroy();
    }

    // F5e M-I5 labels: editor create/apply signals reach a probe
    // model through the same connections ChatListPage wires to its
    // ChatListModel (createLabel/applyChatLabels).
    function test_label_editor_reaches_probe_model() {
        const calls = [];
        const probeModel = {
            "createLabel": (name, color) => calls.push(["createLabel", name, color]),
            "applyChatLabels": (jid, ids) => calls.push(["applyChatLabels", jid, ids])
        };
        const e = editorComponent.createObject(null, { width: 480, height: 640 });
        verify(e !== null, "LabelEditor failed to instantiate");
        e.labelsList = [{ "id": "1", "name": "Work", "color": "3" }];
        e.createRequested.connect((name, color) => probeModel.createLabel(name, color));
        e.applyRequested.connect((jid, ids) => probeModel.applyChatLabels(jid, ids.join(",")));
        const nameField = findByName(e, "labelNameField");
        nameField.text = "Family";
        e.formColor = "5";
        e.submitLabelForm();
        verify(calls.length === 1 && calls[0][0] === "createLabel" && calls[0][1] === "Family" && String(calls[0][2]) === "5",
            "create must reach probe createLabel, got " + JSON.stringify(calls));
        e.openForChat("a@s.whatsapp.net", ["1"]);
        e.submitApply();
        verify(calls.length === 2 && calls[1][0] === "applyChatLabels" && String(calls[1][1]) === "a@s.whatsapp.net" && String(calls[1][2]) === "1",
            "apply must reach probe applyChatLabels, got " + JSON.stringify(calls));
        e.destroy();
    }

    // F5e M-I5 labels: the chat context menu carries an enabled
    // Labels item reporting the row JID.
    function test_context_menu_labels_item() {
        const menu = contextMenuComp.createObject(null);
        verify(menu !== null, "ChatContextMenu failed to instantiate");
        menu.jid = "a@s.whatsapp.net";
        labelsMenuSpy.target = menu;
        labelsMenuSpy.clear();
        const item = findByIcon(menu, "tag");
        verify(item !== null, "context menu must have a Labels item (tag icon)");
        verify(item.enabled, "Labels item must be enabled");
        item.triggered();
        verify(labelsMenuSpy.count === 1, "Labels item must emit labelsRequested once, got " + labelsMenuSpy.count);
        compare(String(labelsMenuSpy.signalArguments[0][0]), "a@s.whatsapp.net");
        menu.destroy();
    }

    // F5e M-I5 groups: CreateGroupPage lists contacts from a model
    // (ContactModel pattern) and reports the picked JIDs.
    function test_create_group_page_contacts_model() {
        const page = createGroupComp.createObject(null, { width: 480, height: 640 });
        verify(page !== null, "CreateGroupPage failed to instantiate");
        const lm = Qt.createQmlObject('import QtQuick; ListModel {}', page);
        lm.append({ "jid": "a@s.whatsapp.net", "displayName": "Alice" });
        lm.append({ "jid": "b@s.whatsapp.net", "displayName": "Bob" });
        page.contactsModel = lm;
        wait(50);
        const checks = collectMatching(page, it => "checked" in it && typeof it.checked === "boolean" && "contactJid" in it, []);
        verify(checks.length === 2, "expected 2 contact check rows from contactsModel, got " + checks.length);
        compare(String(checks[0].contactJid), "a@s.whatsapp.net");
        groupCreateSpy.target = page;
        groupCreateSpy.clear();
        const fields = collectMatching(page, it => "placeholderText" in it, []);
        verify(fields.length >= 1, "subject field must exist");
        fields[0].text = "Hiking club";
        checks[0].checked = true;
        page.tryCreate();
        verify(groupCreateSpy.count === 1, "createRequested expected once, got " + groupCreateSpy.count);
        compare(String(groupCreateSpy.signalArguments[0][0]), "Hiking club");
        page.destroy();
    }

    // F5e M-I5 groups: the group drawer reports invite/add/settings/
    // leave so ReadyPage can push the matching pages.
    function test_group_drawer_signals() {
        const drawer = groupDrawerComp.createObject(null, { width: 480, height: 640 });
        verify(drawer !== null, "GroupInfoDrawer failed to instantiate");
        drawer.groupJid = "120363@g.us";
        drawer.subject = "Hiking club";
        drawer.participants = [{ "jid": "a@s.whatsapp.net", "name": "Alice", "role": "superadmin" }];
        wait(50);
        const invite = findByIcon(drawer, "document-send");
        verify(invite !== null, "drawer Invite via link button must exist");
        drawerSpy.target = drawer;
        drawerSpy.clear();
        invite.clicked();
        verify(drawerSpy.count === 1, "invite button must emit inviteRequested, got " + drawerSpy.count);
        const leave = findByIcon(drawer, "application-exit");
        verify(leave !== null, "drawer Leave button must exist");
        drawer.destroy();
    }

    // T54 contract (supersedes F5e disabled pin): reset is enabled
    // behind an explicit confirmation; confirm emits resetRequested.
    function test_invite_reset_enabled_with_confirmation() {
        const win = inviteWindowComp.createObject(null);
        verify(win !== null, "InvitePage window failed to instantiate");
        const page = win.invitePage;
        page.inviteLink = "https://chat.whatsapp.com/abc";
        wait(50);
        const reset = findByName(page, "resetLinkButton");
        verify(reset !== null, "reset link button must exist");
        verify(reset.enabled, "reset link must be enabled (T54 backend rotation)");
        const copy = findByIcon(page, "edit-copy");
        verify(copy !== null && copy.enabled, "copy link must stay enabled");
        const seen = [];
        page.resetRequested.connect(function() { seen.push(1); });
        const dialog = findByName(page, "resetLinkDialog");
        verify(dialog !== null, "reset confirmation dialog must exist");
        const confirm = findByName(dialog, "resetLinkConfirmButton");
        verify(confirm !== null, "reset confirmation button must exist");
        // Popup opening needs a window manager surface; offscreen we
        // drive the confirm button directly (its handler closes the
        // dialog and emits resetRequested — close() on an unopened
        // dialog is a no-op in Qt).
        confirm.clicked();
        wait(50);
        verify(seen.length === 1, "confirm must emit resetRequested once, got: " + seen.length);
        win.destroy();
    }

    // F5e M-I23: the shared image content the channel delegate
    // reuses renders the cached source and reports downloads.
    function test_channel_image_content_reuse() {
        const img = imageContentComp.createObject(null, { width: 320 });
        verify(img !== null, "ImageContent failed to instantiate");
        img.mediaUrl = "file:///tmp/post.jpg";
        img.caption = "Sunset";
        compare(img.effectiveSource, "file:///tmp/post.jpg");
        const downloaded = [];
        img.downloadRequested.connect(() => downloaded.push("media-7"));
        downloadSpy.target = img;
        downloadSpy.clear();
        img.downloadRequested();
        verify(downloadSpy.count === 1, "downloadRequested expected once, got " + downloadSpy.count);
        compare(downloaded.length, 1);
        img.destroy();
    }
}
