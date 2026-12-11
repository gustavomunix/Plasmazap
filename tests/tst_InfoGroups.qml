import QtTest
import QtQuick
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma as WA

// W16/T54: group admin UI on real flags, contact info media grid,
// guarded block/report. Covers: settings switches on stored values,
// promote/label on participants, invite reset confirmation + join
// pending, editable subject respecting locked, block/report
// confirmation with last-message context, avatar full view,
// @username + business section, media grid tap to viewer, and the
// actionable contact card.
// Run inside `nix develop`:
//   QML_IMPORT_PATH=$PWD/tests/stub QML2_IMPORT_PATH=$PWD/tests/stub \
//       QT_QPA_PLATFORM=offscreen qmltestrunner -input tests/tst_InfoGroups.qml
import "../src/qml/groups" as Groups
import "../src/qml/info" as Info
import "../src/qml/chat/content" as Content

TestCase {
    name: "InfoGroups"

    function childItems(item) {
        let out = [];
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) out.push(kids[i]);
        const data = item.data || [];
        for (let i = 0; i < data.length; i++) if (out.indexOf(data[i]) === -1) out.push(data[i]);
        if (item.contentItem && out.indexOf(item.contentItem) === -1) out.push(item.contentItem);
        if (item.header && out.indexOf(item.header) === -1) out.push(item.header);
        if (item.footer && out.indexOf(item.footer) === -1) out.push(item.footer);
        const acts = item.actions || [];
        for (let i = 0; i < acts.length; i++) if (out.indexOf(acts[i]) === -1) out.push(acts[i]);
        return out;
    }
    function findDeep(item, pred) {
        if (!item) return null;
        if (pred(item)) return item;
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) {
            const f = findDeep(kids[i], pred);
            if (f) return f;
        }
        return null;
    }
    function findAllDeep(item, pred, out) {
        out = out || [];
        if (!item) return out;
        if (pred(item)) out.push(item);
        const kids = childItems(item);
        for (let i = 0; i < kids.length; i++) findAllDeep(kids[i], pred, out);
        return out;
    }
    function findByName(item, name) {
        return findDeep(item, function(it) { return it.objectName === name; });
    }
    function appCalls(name) {
        return WA.AppController.calls.filter(function(c) { return c[0] === name; });
    }

    property var _retain: []

    Component {
        id: settingsComponent
        Window {
            property alias page: inner
            width: 600
            height: 700
            visible: true
            Groups.GroupSettingsPage {
                id: inner
                anchors.fill: parent
                groupJid: "123@g.us"
                isAdmin: true
                announceOnly: true
                editLocked: false
                property int announceCount: 0
                property bool lastAnnounce: false
                onAnnounceChanged: (announce) => {
                    announceCount++;
                    lastAnnounce = announce;
                }
            }
        }
    }

    // Stored announce=true renders checked; toggling emits the change.
    function test_settings_switches_from_stored_values() {
        const win = settingsComponent.createObject(null);
        verify(win !== null, "GroupSettingsPage window failed");
        _retain.push(win);
        wait(80);
        const sw = findByName(win.page, "announceSwitch");
        verify(sw !== null, "announce switch must exist");
        verify(sw.checked === true, "announce switch must start from stored true");
        sw.checked = false;
        wait(40);
        verify(win.page.announceCount === 1 && win.page.lastAnnounce === false,
               "toggle must emit announceChanged(false) once");
        win.destroy();
    }

    Component {
        id: participantsComponent
        Window {
            property alias page: inner
            width: 600
            height: 700
            visible: true
            Groups.ParticipantsPage {
                id: inner
                anchors.fill: parent
                groupJid: "123@g.us"
                isAdmin: true
                members: [
                    { jid: "111@s.whatsapp.net", name: "Ana", role: "member", label: "" },
                    { jid: "222@s.whatsapp.net", name: "Bob", role: "admin", label: "Boss" }
                ]
                property int promoteCount: 0
                property var labelEdits: []
                onPromoteRequested: (jid) => promoteCount++
                onMemberLabelRequested: (jid, label) => labelEdits.push([jid, label])
            }
        }
    }

    // Admin sees promote on members; label dialog saves per member.
    function test_participants_admin_actions_and_label() {
        const win = participantsComponent.createObject(null);
        verify(win !== null, "ParticipantsPage window failed");
        _retain.push(win);
        wait(80);
        const page = win.page;
        const promotes = findAllDeep(page, function(it) { return it.objectName === "promoteButton"; });
        verify(promotes.length >= 1 && promotes[0].visible === true,
               "promote must show for plain members when admin");
        promotes[0].clicked(null);
        wait(30);
        verify(page.promoteCount === 1, "promote must emit once");
        const labels = findAllDeep(page, function(it) { return it.objectName === "memberLabelButton"; });
        verify(labels.length >= 1, "member label button must exist");
        labels[0].clicked(null);
        wait(60);
        const dlg = findByName(page, "memberLabelDialog");
        verify(dlg !== null && dlg.visible === true, "member label dialog must open");
        findByName(page, "memberLabelField").text = "Driver";
        findByName(page, "memberLabelSaveButton").clicked(null);
        wait(30);
        verify(page.labelEdits.length === 1 && page.labelEdits[0][1] === "Driver",
               "label save must emit (jid, label), got: " + JSON.stringify(page.labelEdits));
        win.destroy();
    }

    Component {
        id: inviteComponent
        Window {
            property alias page: inner
            width: 600
            height: 700
            visible: true
            Groups.InvitePage {
                id: inner
                anchors.fill: parent
                inviteLink: "https://chat.whatsapp.com/abc"
                property int resetCount: 0
                property var joins: []
                onResetRequested: resetCount++
                onJoinRequested: (code) => joins.push(code)
            }
        }
    }

    // Reset asks first (cancel=0, confirm=1); join shows pending.
    function test_invite_reset_confirm_and_join_pending() {
        const win = inviteComponent.createObject(null);
        verify(win !== null, "InvitePage window failed");
        _retain.push(win);
        wait(80);
        const page = win.page;
        const reset = findByName(page, "resetLinkButton");
        verify(reset !== null && reset.enabled === true, "reset must be enabled (backend exists)");
        reset.clicked(null);
        wait(60);
        const dlg = findByName(page, "resetLinkDialog");
        verify(dlg !== null && dlg.visible === true, "reset confirmation must open");
        findByName(page, "resetLinkCancelButton").clicked(null);
        wait(30);
        verify(page.resetCount === 0, "cancel must not reset");
        reset.clicked(null);
        wait(60);
        findByName(page, "resetLinkConfirmButton").clicked(null);
        wait(30);
        verify(page.resetCount === 1, "confirm must reset exactly once");
        findByName(page, "codeField").text = "https://chat.whatsapp.com/xyz";
        findByName(page, "joinGroupButton").clicked(null);
        wait(30);
        verify(page.joins.length === 1, "join must emit once");
        const pending = findByName(page, "joinPendingLabel");
        verify(pending !== null && pending.visible === true,
               "join must land in a waiting-for-approval state");
        win.destroy();
    }

    Component {
        id: drawerComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Info.GroupInfoDrawer {
                id: inner
                anchors.fill: parent
                groupJid: "123@g.us"
                subject: "Hiking club"
                groupDescription: "weekend hikes"
                groupLocked: false
                isAdmin: false
                property var subjectEdits: []
                onSubjectEdited: (text) => subjectEdits.push(text)
            }
        }
    }

    // Unlocked group: subject editable even for non-admins; the
    // accepted edit emits subjectEdited.
    function test_drawer_subject_editable_when_unlocked() {
        const win = drawerComponent.createObject(null);
        verify(win !== null, "GroupInfoDrawer window failed");
        _retain.push(win);
        wait(80);
        const field = findByName(win.page, "subjectField");
        verify(field !== null, "subject field must exist");
        verify(field.enabled === true, "unlocked subject must be editable");
        field.text = "Hiking club v2";
        field.accepted(null);
        wait(30);
        verify(win.page.subjectEdits.length === 1 && win.page.subjectEdits[0] === "Hiking club v2",
               "accepted edit must emit subjectEdited, got: " + JSON.stringify(win.page.subjectEdits));
        win.destroy();
    }

    Component {
        id: contactInfoComponent
        Window {
            property alias content: inner
            width: 600
            height: 900
            visible: true
            Info.ContactInfoContent {
                id: inner
                anchors.fill: parent
                info: ({
                    jid: "111@s.whatsapp.net", displayName: "Ana", phone: "+1 111",
                    about: "hi", avatarUrl: "", isGroup: false, blocked: false,
                    isBusiness: true, businessName: "Ana Crafts",
                    username: "ana.x",
                    participantCount: 0,
                    lastIncoming: { msgId: "m9", tsMs: 1700000000000 }
                })
            }
        }
    }

    // Block asks with last-message context; cancel=0, confirm with
    // the report checkbox fires block+report exactly once each.
    function test_block_report_confirmation_with_context() {
        WA.AppController.calls = [];
        const win = contactInfoComponent.createObject(null);
        verify(win !== null, "ContactInfoContent window failed");
        _retain.push(win);
        wait(80);
        const c = win.content;
        const badge = findByName(c, "businessSection");
        verify(badge !== null && badge.visible === true, "business section must show for businesses");
        const user = findByName(c, "contactUsername");
        verify(user !== null && user.visible === true && user.text.indexOf("ana.x") !== -1,
               "@username must render, got: " + (user ? user.text : "null"));
        findByName(c, "blockButton").clicked(null);
        wait(60);
        const dlg = findByName(c, "blockReportDialog");
        verify(dlg !== null && dlg.visible === true, "block confirmation must open");
        const ctx = findByName(c, "blockReportContext");
        verify(ctx !== null && ctx.text.indexOf("m9") !== -1,
               "dialog must name the last incoming message, got: " + (ctx ? ctx.text : "null"));
        findByName(c, "blockReportCancelButton").clicked(null);
        wait(30);
        verify(appCalls("blockUser").length === 0 && appCalls("reportSpam").length === 0,
               "cancel must fire no backend calls");
        findByName(c, "blockButton").clicked(null);
        wait(60);
        findByName(c, "reportSpamCheckbox").checked = true;
        findByName(c, "blockReportConfirmButton").clicked(null);
        wait(30);
        verify(appCalls("blockUser").length === 1, "confirm must block once");
        verify(appCalls("reportSpam").length === 1, "checked report must fire once");
        win.destroy();
    }

    // Avatar tap opens the full-picture dialog.
    function test_avatar_full_dialog() {
        const win = contactInfoComponent.createObject(null);
        verify(win !== null, "ContactInfoContent window failed");
        _retain.push(win);
        wait(80);
        const avatar = findByName(win.content, "contactAvatar");
        verify(avatar !== null, "contact avatar must exist");
        const area = findDeep(avatar, function(it) { return it.clicked !== undefined; });
        verify(area !== null, "avatar tap area must exist");
        area.clicked(null);
        wait(60);
        const dlg = findByName(win.content, "avatarFullDialog");
        verify(dlg !== null && dlg.visible === true, "avatar full dialog must open");
        win.destroy();
    }

    Component {
        id: mediaGridComponent
        Window {
            property alias page: inner
            width: 600
            height: 800
            visible: true
            Info.MediaGrid {
                id: inner
                anchors.fill: parent
                chatJid: "a@s.whatsapp.net"
            }
        }
    }

    // Media grid lists the chat media; tapping opens the viewer.
    function test_media_grid_tap_opens_viewer() {
        const win = mediaGridComponent.createObject(null);
        verify(win !== null, "MediaGrid window failed");
        _retain.push(win);
        wait(120);
        const grid = findByName(win.page, "mediaGridView");
        verify(grid !== null && grid.count === 3,
               "grid must list stub media, count: " + (grid ? grid.count : -1));
        const item = findByName(win.page, "mediaGridItem");
        verify(item !== null, "grid item must exist");
        const tap = findDeep(item, function(it) { return it.clicked !== undefined; });
        verify(tap !== null, "grid item tap area must exist");
        tap.clicked(null);
        wait(60);
        const viewer = findByName(win.page, "mediaViewer");
        verify(viewer !== null && viewer.visible === true, "tap must open the media viewer");
        win.destroy();
    }

    Component {
        id: cardComponent
        Window {
            property alias card: inner
            width: 400
            height: 300
            visible: true
            Content.ContactCardContent {
                id: inner
                anchors.fill: parent
                displayName: "Ana"
                phones: ["+1 111-222-3344"]
                property var opened: []
                onOpenRequested: (jid) => opened.push(jid)
            }
        }
    }

    // Tapping a contact card opens that phone's chat (JID derived).
    function test_contact_card_opens_chat() {
        const win = cardComponent.createObject(null);
        verify(win !== null, "ContactCardContent window failed");
        _retain.push(win);
        wait(80);
        const tap = findByName(win.card, "contactCardTapArea");
        verify(tap !== null, "card tap area must exist");
        tap.clicked(null);
        wait(30);
        verify(win.card.opened.length === 1 && win.card.opened[0] === "11112223344@s.whatsapp.net",
               "card must open the derived JID, got: " + JSON.stringify(win.card.opened));
        win.destroy();
    }
}
