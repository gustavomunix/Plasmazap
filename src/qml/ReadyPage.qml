// SPDX-License-Identifier: GPL-3.0-or-later
// Ready shell (Kaidan openChatView/resetChatView structure): the NeoChat-style
// NavRail stays as the left global element while a Kirigami PageRow holds the
// list/chat columns. Wide shells show list + chat side by side; narrow shells
// show one column and a pushed chat page with the standard Kirigami back
// button. Esc/Alt+Left pop the chat in narrow shells; switching section
// returns to that section's list.
import QtCore as CoreQt
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "nav" as Nav
import "chats" as Chats
import "chat" as Chat
import "groups" as Groups
import "info" as Info
import "starred" as Starred
import "calls" as Calls
import "updates" as Updates
import "communities" as Communities
import "media" as Media
import "settings" as Settings
import "system" as System
import "bots" as Bots
import "business" as Business
import "search" as Search

Kirigami.Page {
    id: ready

    property string currentSection: "chats"
    // The pushed list page, so the rail badge can follow its unread total.
    property var listPage: null

    // T42 responsive breakpoints (D11 desktop-first, task §42):
    // 0 mobile <600 (single column, bottom-bar rail), 1 tablet
    // <1024 (icon rail), 2 desktop (labelled rail).
    readonly property int shellBreakpoint: ready.width < 600 ? 0 : (ready.width < 1024 ? 1 : 2)

    // T42 section preservation: section -> {chatJid, chatName,
    // chatAvatarUrl, chatIsGroup, scrollY} restored on return, so
    // switching sections never pops the conversation to depth 0.
    property var sectionState: ({})

    // T42 persistence: last section survives restarts (chat restore
    // across restarts stays in-session via sectionState above).
    CoreQt.Settings {
        id: shellStore
        category: "Shell"
        property string lastSection: "chats"
        property string lastChatJid: ""
    }

    // QSettings can be inert (bare test runner: no org/app name);
    // every access goes through these guards so the shell never throws.
    function storedSection() {
        try { return ready.shellStore.lastSection || "chats"; } catch (e) { return "chats"; }
    }
    function persistSection(section) {
        try { ready.shellStore.lastSection = section; } catch (e) {}
    }
    function persistChat(jid) {
        try { ready.shellStore.lastChatJid = jid; } catch (e) {}
    }

    function saveSectionState() {
        const top = contentRow.currentItem;
        if (top && top.isChatPage === true && top.chatJid !== undefined && top.chatJid !== "") {
            const tl = ready.findByObjectName(top, "timeline");
            ready.sectionState[ready.currentSection] = {
                "chatJid": top.chatJid,
                "chatName": top.chatName ?? "",
                "chatAvatarUrl": top.chatAvatarUrl ?? "",
                "chatIsGroup": top.chatIsGroup ?? false,
                "scrollY": tl ? tl.contentY : 0
            };
        }
    }

    function restoreSectionState(section) {
        const saved = ready.sectionState[section];
        if (!saved || !saved.chatJid)
            return;
        ready.openChat(saved.chatJid, saved.chatName, saved.chatAvatarUrl, saved.chatIsGroup, 0);
        Qt.callLater(() => {
            const tl = ready.findByObjectName(contentRow.currentItem, "timeline");
            if (tl && saved.scrollY)
                tl.contentY = saved.scrollY;
        });
    }

    function findByObjectName(item, name) {
        if (!item)
            return null;
        if (item.objectName === name)
            return item;
        let kids = (item.children || []).concat(item.data || []);
        if (item.contentItem)
            kids.push(item.contentItem);
        if (item.header)
            kids.push(item.header);
        if (item.footer)
            kids.push(item.footer);
        for (let i = 0; i < kids.length; i++) {
            const f = ready.findByObjectName(kids[i], name);
            if (f)
                return f;
        }
        return null;
    }

    // This page draws its own chrome (rail + columns): no global toolbar.
    // (Kirigami reserves `globalToolBarStyle: None` for exactly this case.)
    globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None
    // Edge-to-edge columns like the macOS app.
    padding: 0

    // True while a real conversation is on top (not the list, the empty
    // pane, or a settings page). Drives the Esc/back shortcut in all widths.
    readonly property bool chatOpen: {
        const top = contentRow.currentItem;
        return top !== null && top !== undefined && top.chatJid !== undefined && top.isEmptyChat !== true;
    }

    // Sections that show the chat list (possibly filtered) instead of a
    // dedicated page. Locked/Archived come from the sidebar More group.
    readonly property var listSections: ["chats", "locked", "archived"]

    function sectionTitle(section) {
        switch (section) {
        case "updates":
            return i18nc("@title", "Updates");
        case "communities":
            return i18nc("@title", "Communities");
        case "calls":
            return i18nc("@title", "Calls");
        case "media":
            return i18nc("@title", "Media");
        case "locked":
            return i18nc("@action:button", "Locked");
        case "archived":
            return i18nc("@action:button", "Archived");
        case "starred":
            return i18nc("@action:button", "Starred");
        case "settings":
            return i18nc("@title", "Settings");
        case "bots":
            return i18nc("@title", "Bots");
        case "business":
            return i18nc("@title", "Business");
        case "channels":
            return i18nc("@title", "Channels");
        case "scheduled":
            return i18nc("@title", "Scheduled messages");
        case "blocklist":
            return i18nc("@title", "Blocklist");
        default:
            return i18nc("@title", "Chats");
        }
    }

    // Pages are instantiated synchronously with createObject (parented to
    // the row) and then handed to push as objects. Passing a bare Component
    // lets the PageRow incubate it asynchronously, which Qt reports as
    // "Created graphical object was not placed in the graphics scene".
    function pushContent(comp, props) {
        const obj = comp.createObject(contentRow, props || {});
        if (!obj) {
            console.warn("pushContent: cannot instantiate " + comp);
            return null;
        }
        return contentRow.push(obj);
    }

    // Kaidan MainController.openChatView idiom: reset to the list, then push.
    // The empty pane is pushed eagerly whenever the row is physically wide
    // (Kaidan resetChatView idiom): PageRow.wideMode also needs depth >= 2,
    // so it can never turn true while only the list is pushed.
    function isPhysicallyWide() {
        return contentRow.width >= contentRow.defaultColumnWidth * 2;
    }

    // Narrow shells drop the rail labels (NeoChat SpaceDrawer idiom):
    // below ~1080 px (at the default grid unit) the rail is icon-only,
    // 3 grid units wide, with tooltips and the More expander.
    readonly property bool compactRail: ready.shellBreakpoint < 2

    // Starred keeps the list column alive (Kaidan openChatView idiom):
    // pop the right pane back to the list, then push Starred beside it.
    // Wide shells show list + starred side by side; narrow shells show
    // Starred with back going to the list. The list model is never touched.
    function showStarred() {
        if (ready.listSections.indexOf(ready.currentSection) === -1) {
            ready.currentSection = "chats";
            while (contentRow.depth > 0)
                contentRow.pop();
            ready.listPage = pushContent(chatListComp, {});
        }
        while (contentRow.depth > 1)
            contentRow.pop();
        pushContent(starredComp);
    }

    function selectSection(section) {
        // T42: remember the open conversation before leaving, persist
        // the destination, and restore on return to a list section.
        if (section !== ready.currentSection) {
            ready.saveSectionState();
            // T60: switching sections auto-relocks per-session unlocks.
            const lm = ready.findByObjectName(ready.listPage, "chatModel");
            if (lm && typeof lm.relockAllChats === "function")
                lm.relockAllChats();
        }
        ready.persistSection(section);
        // Starred is a right-pane view over the live list, not a section
        // that replaces it (the star button must never empty the chats).
        // Set the section after: showStarred falls back to "chats" when it
        // has to rebuild the list, and the rail must highlight Starred.
        if (section === "starred") {
            ready.showStarred();
            ready.currentSection = "starred";
            return;
        }
        ready.currentSection = section;
        ready.listPage = null;
        while (contentRow.depth > 0)
            contentRow.pop();
        if (ready.listSections.indexOf(section) !== -1) {
            const props = section === "chats" ? {} : {
                "listMode": section
            };
            ready.listPage = pushContent(chatListComp, props);
            if (ready.isPhysicallyWide())
                pushContent(emptyChatComp);
            ready.restoreSectionState(section);
        } else if (section === "updates") {
            pushContent(updatesComp);
        } else if (section === "communities") {
            pushContent(communitiesComp);
        } else if (section === "calls") {
            pushContent(callsComp);
        } else if (section === "media") {
            pushContent(mediaComp);
        } else if (section === "settings") {
            pushContent(settingsComp);
        } else if (section === "bots") {
            pushContent(botsComp);
        } else if (section === "business") {
            pushContent(businessComp);
        } else if (section === "channels") {
            pushContent(channelsComp);
        } else if (section === "scheduled") {
            pushContent(scheduledComp);
        } else if (section === "blocklist") {
            pushContent(blocklistComp);
        } else {
            // Starred messages and profile editing have no backend support
            // yet; placeholders until their lots land.
            pushContent(sectionPageComp, {
                "title": ready.sectionTitle(section)
            });
        }
    }

    // `unread` is the row's pending count at open time (Task 17): the chat
    // page badges it and positions at the first unread. Passed as an
    // initial property; `Component.onCompleted` in ChatPage re-runs the
    // open, so the value is read correctly regardless of creation order.
    function openChat(jid, name, avatarUrl, isGroup, unread) {
        ready.persistChat(jid ?? "");
        if (ready.listSections.indexOf(ready.currentSection) === -1)
            ready.currentSection = "chats";
        // PERF-2: reuse the open ChatPage on a chat switch instead of
        // destroying and recreating it. Pop anything above it (contact
        // info), then retarget it in place: unreadCount/chatName/
        // chatAvatarUrl/chatIsGroup land before chatJid, because
        // onChatJidChanged -> openNewest reads unreadCount.
        // Re-selecting the same jid is a no-op (drafts survive).
        if (contentRow.depth >= 2) {
            while (contentRow.depth > 2)
                contentRow.pop();
            const existing = contentRow.currentItem;
            if (existing && existing.isChatPage === true) {
                if (existing.chatJid !== jid) {
                    existing.unreadCount = unread ?? 0;
                    existing.chatName = name;
                    existing.chatAvatarUrl = avatarUrl ?? "";
                    existing.chatIsGroup = isGroup ?? false;
                    existing.chatParticipantCount = ready.participantCountFor(jid, isGroup ?? false);
                    existing.chatJid = jid;
                }
                return;
            }
            contentRow.pop();
        }
        while (contentRow.depth > 1)
            contentRow.pop();
        pushContent(chatPageComp, {
            "unreadCount": unread ?? 0,
            "chatJid": jid,
            "chatName": name,
            "chatAvatarUrl": avatarUrl ?? "",
            "chatIsGroup": isGroup ?? false,
            "chatParticipantCount": ready.participantCountFor(jid, isGroup ?? false)
        });
    }

    // Shell-owned model for group/label writes (NewChatDialog
    // precedent: own ChatListModel instance routing through the hub).
    ChatListModel {
        id: readyChatModel
        objectName: "readyChatModel"
    }

    ContactModel {
        id: groupContactModel
        objectName: "groupContactModel"
    }

    // System clipboard path for the invite-link copy action:
    // TextEdit.copy() talks to QClipboard directly (MessageContextMenu).
    TextEdit {
        id: clipboardHelper
        visible: false
    }

    function copyText(text) {
        clipboardHelper.text = text;
        clipboardHelper.selectAll();
        clipboardHelper.copy();
        clipboardHelper.deselect();
    }

    // T41: notification activation opens the chat (name/avatar/group
    // resolved through the shell model, JID fallback like the rows).
    function openChatFromNotification(jid) {
        if (jid === "")
            return;
        const info = ready.contactInfoFor(jid);
        ready.openChat(jid, (info && info.displayName) ? info.displayName : jid,
                       info ? (info.avatarUrl ?? "") : "", info ? info.isGroup === true : false, 0);
    }

    // T41: E2EE footer link opens the security dialog for the chat;
    // the code itself comes from ContactModel (securityCode request).
    property string _securityJid: ""

    function openSecurityInfo(jid) {
        ready._securityJid = jid;
        if (typeof AppController.securityCode === "function")
            AppController.securityCode(jid);
        securityDialog.open();
    }

    // T41 restante: group roster size for the ChatPage header
    // subtitle, from contactInfo's participantCount (0 on 1:1 or
    // when the payload is unavailable).
    function participantCountFor(jid, isGroup) {
        if (!isGroup)
            return 0;
        const info = ready.contactInfoFor(jid);
        return info && typeof info.participantCount === "number" ? info.participantCount : 0;
    }

    function contactInfoFor(jid) {
        if (typeof readyChatModel.contactInfo !== "function")
            return null;
        try {
            return JSON.parse(readyChatModel.contactInfo(jid) || "null");
        } catch (e) {
            return null;
        }
    }

    // Stored roster as drawer/participants rows ({member,role} JSON
    // mapped onto the pages' {jid,role} shape; names resolve to the
    // JID fallback the delegates already render).
    function groupParticipantsFor(jid) {
        if (typeof readyChatModel.groupParticipants !== "function")
            return [];
        try {
            const raw = JSON.parse(readyChatModel.groupParticipants(jid) || "[]");
            // T54: resolve display names (contactInfo, JID user-part
            // fallback) and carry the GUI-only member label.
            return raw.map(p => {
                const member = p.member ?? "";
                const info = ready.contactInfoFor(member);
                const named = info && info.displayName && info.displayName !== member ? info.displayName : "";
                const at = member.indexOf("@");
                return {
                    "jid": member,
                    "name": named !== "" ? named : (at > 0 ? member.slice(0, at) : member),
                    "role": p.role ?? "member",
                    "label": p.label ?? ""
                };
            });
        } catch (e) {
            return [];
        }
    }

    // T54: stored group settings snapshot ({} when unavailable).
    function groupSettingsFor(jid) {
        if (typeof readyChatModel.groupSettings !== "function")
            return {};
        try {
            return JSON.parse(readyChatModel.groupSettings(jid) || "{}");
        } catch (e) {
            return {};
        }
    }

    // T54: admin determination from the stored roster + own number
    // (replaces the hardcoded isAdmin:false placeholders).
    function selfIsAdminFor(jid) {
        const phone = String(AppController.phoneNumber ?? "").replace(/[^0-9]/g, "");
        if (phone === "")
            return false;
        const members = ready.groupParticipantsFor(jid);
        for (let i = 0; i < members.length; i++) {
            const m = members[i];
            const digits = String(m.jid).replace(/[^0-9]/g, "");
            if (digits === phone && (m.role === "admin" || m.role === "superadmin"))
                return true;
        }
        return false;
    }

    // T54: open the shared-media grid page for a chat.
    function openMediaGrid(jid) {
        pushContent(mediaGridComp, { "chatJid": jid });
    }

    function groupMutate(jid, action, value) {
        if (typeof readyChatModel.groupMutate === "function")
            return readyChatModel.groupMutate(jid, action, value);
        return false;
    }

    function leaveGroup(jid) {
        ready.groupMutate(jid, "leave", "");
    }

    function openInvitePage(jid) {
        if (typeof readyChatModel.fetchInviteLink === "function")
            readyChatModel.fetchInviteLink(jid);
        const obj = pushContent(invitePageComp);
        if (!obj)
            return;
        obj.copyRequested.connect((link) => ready.copyText(link));
        obj.shareRequested.connect((link) => { if (link !== "") Qt.openUrlExternally(link); });
        obj.joinRequested.connect((code) => {
            if (typeof readyChatModel.joinGroup === "function")
                readyChatModel.joinGroup(code);
        });
        // T54: confirmed reset rotates the link (FetchInviteLink).
        obj.resetRequested.connect(() => {
            if (typeof readyChatModel.resetInviteLink === "function")
                readyChatModel.resetInviteLink(jid);
        });
    }

    // T54: add-members contact picker over the shell ContactModel
    // (replaces the invite-link fallback for the Add action).
    property string _pickerGroupJid: ""

    function openParticipantPicker(jid) {
        ready._pickerGroupJid = jid;
        participantPickerDialog.open();
    }

    function openParticipantsPage(jid, members) {
        const resolved = members ?? ready.groupParticipantsFor(jid);
        const obj = pushContent(participantsComp, {
            "groupJid": jid,
            "members": resolved,
            // T54: real admin determination from the stored roster.
            "isAdmin": ready.selfIsAdminFor(jid)
        });
        if (!obj)
            return;
        obj.addRequested.connect(() => ready.openParticipantPicker(jid));
        obj.promoteRequested.connect((memberJid) => ready.groupMutate(jid, "promote", memberJid));
        obj.demoteRequested.connect((memberJid) => ready.groupMutate(jid, "demote", memberJid));
        obj.removeRequested.connect((memberJid) => ready.groupMutate(jid, "remove", memberJid));
        obj.participantSelected.connect((memberJid) => ready.openContactInfo(memberJid));
        obj.memberLabelRequested.connect((memberJid, label) => {
            if (typeof readyChatModel.setMemberLabel === "function")
                readyChatModel.setMemberLabel(jid, memberJid, label);
            obj.members = ready.groupParticipantsFor(jid);
        });
    }

    function openGroupSettingsPage(jid) {
        const settings = ready.groupSettingsFor(jid);
        const obj = pushContent(groupSettingsPageComp, {
            "groupJid": jid,
            "isAdmin": ready.selfIsAdminFor(jid),
            "announceOnly": settings.announce ?? false,
            "editLocked": settings.locked ?? false
        });
        if (!obj)
            return;
        obj.announceChanged.connect((announce) => ready.groupMutate(jid, "announce", announce ? "true" : "false"));
        obj.lockedChanged.connect((locked) => ready.groupMutate(jid, "locked", locked ? "true" : "false"));
        obj.leaveRequested.connect(() => ready.leaveGroup(jid));
    }

    function openGroupInfo(jid, info) {
        const settings = ready.groupSettingsFor(jid);
        const obj = pushContent(groupInfoComp, {
            "groupJid": jid,
            "subject": settings.subject ?? info.displayName ?? "",
            "groupDescription": settings.description ?? info.about ?? "",
            "avatarUrl": info.avatarUrl ?? "",
            "participants": ready.groupParticipantsFor(jid),
            "groupLocked": settings.locked ?? false,
            "isAdmin": ready.selfIsAdminFor(jid),
            "ephemeralSecs": settings.ephemeralSecs ?? 0
        });
        if (!obj)
            return;
        obj.inviteRequested.connect(() => ready.openInvitePage(jid));
        obj.addMembersRequested.connect(() => ready.openParticipantsPage(jid, obj.participants));
        obj.settingsRequested.connect(() => ready.openGroupSettingsPage(jid));
        obj.leaveRequested.connect(() => ready.leaveGroup(jid));
        obj.participantSelected.connect((memberJid) => ready.openContactInfo(memberJid));
        obj.subjectEdited.connect((text) => ready.groupMutate(jid, "subject", text));
        obj.descriptionEdited.connect((text) => ready.groupMutate(jid, "description", text));
    }

    // Row "View contact" and chat header info button land here: the info
    // page/dialog reads its payload from ChatListModel.contactInfo (F2a
    // contract), degrading to a placeholder until that invokable lands.
    // Groups route to the group drawer (isGroup in the same payload);
    // contacts keep the Kaidan openOverlay idiom: a sane-size closable
    // dialog on wide shells; the pushed page stays for narrow shells.
    function openContactInfo(jid) {
        const info = ready.contactInfoFor(jid);
        if (info && info.isGroup) {
            ready.openGroupInfo(jid, info);
            return;
        }
        if (ready.isPhysicallyWide()) {
            const dlg = contactInfoDialogComp.createObject(ready, {
                "contactJid": jid
            });
            if (!dlg) {
                console.warn("openContactInfo: cannot instantiate dialog");
                return;
            }
            dlg.open();
            dlg.mediaGridRequested.connect(() => ready.openMediaGrid(jid));
            dlg.savedNameEdited.connect((name) => {
                if (typeof readyChatModel.setContactSavedName === "function")
                    readyChatModel.setContactSavedName(jid, name);
            });
            return;
        }
        const pageObj = pushContent(contactInfoComp, {
            "contactJid": jid
        });
        if (pageObj) {
            pageObj.mediaGridRequested.connect(() => ready.openMediaGrid(jid));
            pageObj.savedNameEdited.connect((name) => {
                if (typeof readyChatModel.setContactSavedName === "function")
                    readyChatModel.setContactSavedName(jid, name);
            });
        }
    }

    // Closes the open conversation in ALL widths (wide: back to the
    // empty-chat pane; narrow: back to the list). No-op unless a real
    // conversation is on top.
    function closeChat() {
        if (!ready.chatOpen)
            return;
        contentRow.pop();
        ready.adaptToWidth();
        ready.applyRailAnchors();
    }

    // Kaidan showProperPageForNarrorWindow idiom: in narrow shells the empty
    // pane steps aside for the list; widening restores it behind the list.
    // Width-based, not wideMode-based: PageRow.wideMode needs depth >= 2,
    // so it stays false while only the list is pushed even in a wide window.
    function adaptToWidth() {
        if (ready.listSections.indexOf(ready.currentSection) === -1 || contentRow.depth === 0)
            return;
        const top = contentRow.currentItem;
        if (!ready.isPhysicallyWide()) {
            if (top && top.isEmptyChat === true)
                contentRow.pop();
        } else if (contentRow.depth === 1) {
            pushContent(emptyChatComp);
        }
    }

    Component {
        id: chatListComp
        Chats.ChatListPage {
            onChatSelected: (jid, name, avatarUrl, isGroup, unread) => ready.openChat(jid, name, avatarUrl, isGroup, unread)
            onShowStarredRequested: ready.showStarred()
            onContactInfoRequested: (jid) => ready.openContactInfo(jid)
            onNewGroupRequested: ready.openGroupCreate()
            onSettingsRequested: ready.selectSection("settings")
        }
    }

    // New-group entry of the NewChatDialog: pushes the existing
    // group-create UI fed by the shell ContactModel; createRequested
    // lands on ChatListModel.createGroup (comma-joined participants).
    function openGroupCreate() {
        if (ready.listSections.indexOf(ready.currentSection) === -1)
            ready.selectSection("chats");
        while (contentRow.depth > 1)
            contentRow.pop();
        if (typeof groupContactModel.search === "function")
            groupContactModel.search("");
        const obj = pushContent(groupCreateComp, {
            "contactsModel": groupContactModel
        });
        if (obj) {
            obj.cancelled.connect(() => { if (contentRow.currentItem === obj) contentRow.pop(); });
            obj.createRequested.connect((subject, participants) => {
                if (typeof readyChatModel.createGroup === "function")
                    readyChatModel.createGroup(subject, participants.join(","));
                if (contentRow.currentItem === obj)
                    contentRow.pop();
            });
        }
    }

    Component {
        id: groupInfoComp
        Info.GroupInfoDrawer {
        }
    }

    Component {
        id: invitePageComp
        Groups.InvitePage {
        }
    }

    Component {
        id: participantsComp
        Groups.ParticipantsPage {
        }
    }

    Component {
        id: groupSettingsPageComp
        Groups.GroupSettingsPage {
        }
    }

    Component {
        id: groupCreateComp
        Groups.CreateGroupPage {
        }
    }

    Component {
        id: emptyChatComp
        Chat.EmptyChatPage {
        }
    }

    Component {
        id: chatPageComp
        Chat.ChatPage {
            onInfoRequested: (jid) => ready.openContactInfo(jid)
            onE2eeInfoRequested: (jid) => ready.openSecurityInfo(jid)
            onContactCardOpenRequested: (jid) => ready.openChatFromNotification(jid)
        }
    }

    Component {
        id: contactInfoComp
        Info.ContactInfoDrawer {
        }
    }

    Component {
        id: mediaGridComp
        Info.MediaGrid {
        }
    }

    // T54: add-members picker over the shell ContactModel roster.
    Kirigami.Dialog {
        id: participantPickerDialog
        objectName: "participantPickerDialog"
        title: i18nc("@title", "Add members")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 22
        maximumWidth: preferredWidth
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            ListView {
                id: pickerList
                objectName: "participantPickerList"
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(count * Kirigami.Units.gridUnit * 3, Kirigami.Units.gridUnit * 15)
                clip: true
                model: groupContactModel

                delegate: QQC2.ItemDelegate {
                    required property var model
                    width: pickerList.width
                    text: (model.name ?? "") !== "" ? model.name : model.jid
                    Accessible.name: i18nc("@info:accessibility", "Add %1 to the group", text)
                    onClicked: {
                        ready.groupMutate(ready._pickerGroupJid, "add", model.jid);
                        participantPickerDialog.close();
                    }
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                color: Kirigami.Theme.disabledTextColor
                visible: pickerList.count === 0
                text: i18nc("@info", "No contacts yet")
            }
        }
    }

    Component {
        id: contactInfoDialogComp
        Info.ContactInfoDialog {
        }
    }

    Component {
        id: callsComp
        Calls.CallsPage {
        }
    }

    Component {
        id: updatesComp
        Updates.UpdatesPage {
            onChannelsRequested: ready.selectSection("channels")
        }
    }

    // Task 22 stub pages: routed sections whose content lands with
    // their own lots (PlaceholderMessage until then).
    Component {
        id: botsComp
        Bots.BotsPage {
        }
    }

    Component {
        id: businessComp
        Business.BusinessPage {
        }
    }

    Component {
        id: channelsComp
        Updates.ChannelsPage {
        }
    }

    Component {
        id: scheduledComp
        Chat.ScheduledListPage {
        }
    }

    Component {
        id: blocklistComp
        Settings.BlocklistPage {
        }
    }

    Component {
        id: communitiesComp
        Communities.CommunitiesPage {
        }
    }

    Component {
        id: mediaComp
        Media.MediaPage {
        }
    }

    Component {
        id: settingsComp
        Settings.SettingsPage {
            onSettingsPageRequested: (name) => ready.openSettingsPage(name)
        }
    }

    function openSettingsPage(name) {
        const comps = {
            "general": generalSettingsComp,
            "account": accountSettingsComp,
            "notifications": notificationsSettingsComp,
            "appearance": appearanceSettingsComp,
            "privacy": privacySettingsComp,
            "calldevices": callDevicesSettingsComp,
            "storage": storageSettingsComp,
            "about": aboutSettingsComp,
            "help": helpSettingsComp
        };
        if (comps[name] !== undefined)
            pushContent(comps[name]);
        else
            console.warn("openSettingsPage: unknown page '" + name + "'");
    }

    Component {
        id: generalSettingsComp
        Settings.GeneralPage {
        }
    }

    Component {
        id: accountSettingsComp
        Settings.AccountPage {
        }
    }

    Component {
        id: appearanceSettingsComp
        Settings.AppearancePage {
        }
    }

    Component {
        id: notificationsSettingsComp
        Settings.NotificationsPage {
        }
    }

    Component {
        id: privacySettingsComp
        Settings.PrivacyPage {
            onBlocklistRequested: ready.selectSection("blocklist")
        }
    }

    Component {
        id: storageSettingsComp
        Settings.StoragePage {
        }
    }

    Component {
        id: callDevicesSettingsComp
        Settings.CallDevicesPage {
        }
    }

    Component {
        id: aboutSettingsComp
        Settings.AboutPage {
        }
    }

    Component {
        id: helpSettingsComp
        Settings.HelpPage {
        }
    }

    Component {
        id: starredComp
        Starred.StarredPage {
        }
    }

    Component {
        id: sectionPageComp
        Kirigami.ScrollablePage {
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                icon.name: "package"
                text: i18nc("@info", "Coming in a later version")
                explanation: i18nc("@info", "This section arrives with its own update.")
            }
        }
    }

    Component.onCompleted: {
        const known = ["chats", "updates", "channels", "communities", "calls", "media", "settings", "bots", "business", "scheduled", "blocklist", "locked", "archived", "starred"];
        const savedSection = ready.storedSection();
        ready.selectSection(known.indexOf(savedSection) !== -1 ? savedSection : "chats");
        ready.applyRailAnchors();
    }

    Connections {
        target: contentRow
        function onWideModeChanged() {
            ready.adaptToWidth();
        }
        function onWidthChanged() {
            ready.adaptToWidth();
        }
        function onCurrentItemChanged() {
            ready.applyRailAnchors();
        }
    }

    onShellBreakpointChanged: ready.applyRailAnchors()

    // T42 mobile: bottom-bar rail (horizontal, hidden while a chat
    // is open); tablet/desktop: left rail + separator as before.
    function applyRailAnchors() {
        const shell = rail.parent;
        const mobile = ready.shellBreakpoint === 0;
        rail.horizontal = mobile;
        rail.visible = !(mobile && ready.chatOpen);
        if (mobile) {
            rail.anchors.left = shell.left; rail.anchors.right = shell.right;
            rail.anchors.bottom = shell.bottom; rail.anchors.top = undefined;
            railSeparator.anchors.left = shell.left; railSeparator.anchors.right = shell.right;
            railSeparator.anchors.bottom = rail.top; railSeparator.anchors.top = undefined;
            contentRow.anchors.left = shell.left; contentRow.anchors.bottom = railSeparator.top;
        } else {
            rail.anchors.left = shell.left; rail.anchors.top = shell.top; rail.anchors.bottom = shell.bottom;
            rail.anchors.right = undefined;
            railSeparator.anchors.left = rail.right; railSeparator.anchors.top = shell.top; railSeparator.anchors.bottom = shell.bottom;
            railSeparator.anchors.right = undefined;
            contentRow.anchors.left = railSeparator.right; contentRow.anchors.right = shell.right;
            contentRow.anchors.top = shell.top; contentRow.anchors.bottom = shell.bottom;
        }
    }

    // True while any Popup/dialog is open (menus, dialogs, the media
    // viewer overlay): Esc/Alt+Left must close that surface, never pop
    // the chat underneath it. Popups carry `opened`; the ChatPage media
    // viewer is a plain Item shown over the timeline, recognised by its
    // imageUrl/videoUrl surface while visible.
    function popupOpen() {
        const win = ready.Window.window;
        if (win && win.contentItem && ready._scanPopup(win.contentItem, 0))
            return true;
        return ready._scanPopup(ready, 0);
    }

    function _scanPopup(item, depth) {
        if (!item || depth > 30)
            return false;
        if (item.opened === true)
            return true;
        if (item.visible === true && item.imageUrl !== undefined && item.videoUrl !== undefined)
            return true;
        let kids = (item.children || []).concat(item.data || []);
        for (let i = 0; i < kids.length; i++) {
            if (kids.indexOf(kids[i]) === i && ready._scanPopup(kids[i], depth + 1))
                return true;
        }
        return false;
    }

    // Esc or Alt+Left closes the open conversation in ALL widths (wide: back
    // to the empty-chat pane; narrow: back to the list). Focused fields and
    // popups/menus consume their keys first: the list search and the composer
    // take Esc via their own Keys handlers (bubble-up stops there), and
    // popups/menus live in separate windows whose keys never reach this page.
    // While a popup/dialog is open neither handler below pops the chat.
    // So this bubble-up handler only fires when nothing consumed the key. The
    // Shortcut below covers the no-focus case only, when no item could have
    // consumed the key.
    Keys.onPressed: (event) => {
        if ((event.key === Qt.Key_Escape || (event.key === Qt.Key_Left && (event.modifiers & Qt.AltModifier))) && ready.chatOpen && !ready.popupOpen()) {
            ready.closeChat();
            event.accepted = true;
        }
    }
    // T42 global shortcut layer (single WindowShortcut context;
    // Esc stays the ordered first chain link above/below via popupOpen).
    function focusListSearch() {
        if (ready.listSections.indexOf(ready.currentSection) === -1)
            ready.selectSection("chats");
        const field = ready.findByObjectName(ready.listPage, "searchField");
        if (field)
            field.forceActiveFocus();
    }

    function scrollCurrent(delta) {
        const tl = ready.findByObjectName(contentRow.currentItem, "timeline");
        const target = tl || ready.listPage;
        if (target && target.contentY !== undefined)
            target.contentY = Math.max(0, target.contentY + delta * (target.height || 400));
    }

    Shortcut {
        sequences: ["Ctrl+K"]
        context: Qt.WindowShortcut
        onActivated: ready.focusListSearch()
    }
    // T56: Ctrl+Shift+F opens the global search overlay (FTS).
    Shortcut {
        sequences: ["Ctrl+Shift+F"]
        context: Qt.WindowShortcut
        onActivated: globalSearchOverlay.open()
    }

    // T57 correction: single ringtone owner, bound to the same call
    // signals as the card (rings incoming/outgoing, stops on accept/end).
    Calls.RingtonePlayer {
        id: ringtonePlayer
        objectName: "ringtonePlayer"
        callId: typeof CallsModel !== "undefined" ? (CallsModel.callId ?? CallsModel.call_id ?? "") : ""
        phase: typeof CallsModel !== "undefined" ? CallsModel.phase : ""
    }

    // T57: live call card overlay (draggable, clamped) over any section.
    Calls.CallCard {
        id: liveCallCard
        objectName: "liveCallCard"
        anchors.right: parent.right
        anchors.rightMargin: Kirigami.Units.largeSpacing
        y: Kirigami.Units.gridUnit * 4
        visible: typeof CallsModel !== "undefined" && (CallsModel.callId ?? CallsModel.call_id ?? "") !== ""
        callId: typeof CallsModel !== "undefined" ? (CallsModel.callId ?? CallsModel.call_id ?? "") : ""
        peer: typeof CallsModel !== "undefined" ? CallsModel.peer : ""
        phase: typeof CallsModel !== "undefined" ? CallsModel.phase : ""
        video: typeof CallsModel !== "undefined" ? CallsModel.video : false
        muted: typeof CallsModel !== "undefined" ? CallsModel.muted : false
        rosterJson: typeof CallsModel !== "undefined" ? (CallsModel.rosterJson ?? CallsModel.roster_json ?? "[]") : "[]"
        waitingCallId: typeof CallsModel !== "undefined" ? (CallsModel.waitingCallId ?? CallsModel.waiting_call_id ?? "") : ""
        waitingPeer: typeof CallsModel !== "undefined" ? (CallsModel.waitingPeer ?? CallsModel.waiting_peer ?? "") : ""
        onWaitingAcceptRequested: (waitingId) => CallsModel.acceptCall(waitingId)
        onWaitingDeclineRequested: (waitingId) => CallsModel.declineCall(waitingId)
        onMuteToggled: (m) => CallsModel.setMuted(callId, m)
        onEndRequested: CallsModel.endCall(callId)
        onAcceptRequested: CallsModel.acceptCall(callId)
        onDeclineRequested: CallsModel.declineCall(callId)
        onCameraToggled: (on) => CallsModel.setCamera(callId, on)
    }

    Search.GlobalSearchOverlay {
        id: globalSearchOverlay
        objectName: "globalSearchOverlay"
        anchors.fill: parent
        onHitActivated: (chatJid, msgId) => {
            ready.openChatFromNotification(chatJid);
            const top = contentRow.currentItem;
            if (top && top.isChatPage === true && typeof top.jumpToMessage === "function")
                top.jumpToMessage(msgId);
        }
    }
    // T42 restante: Ctrl+F toggles the open conversation's search
    // bar (ChatPage owns the bar; no-op without an open chat).
    Shortcut {
        sequences: ["Ctrl+F"]
        context: Qt.WindowShortcut
        onActivated: {
            const top = contentRow.currentItem;
            if (top && top.isChatPage === true && typeof top.toggleInChatSearch === "function")
                top.toggleInChatSearch();
        }
    }
    Shortcut {
        sequences: ["Ctrl+,"]
        context: Qt.WindowShortcut
        onActivated: ready.selectSection("settings")
    }
    Shortcut {
        sequences: ["Ctrl+/"]
        context: Qt.WindowShortcut
        onActivated: shortcutsDialog.open()
    }
    Shortcut {
        sequences: ["Ctrl+Shift+S"]
        context: Qt.WindowShortcut
        onActivated: ready.showStarred()
    }
    Shortcut {
        sequences: ["Ctrl+Shift+P"]
        context: Qt.WindowShortcut
        onActivated: {
            if (ready.listSections.indexOf(ready.currentSection) === -1)
                ready.selectSection("chats");
            const m = ready.findByObjectName(ready.listPage, "chatModel");
            if (m && typeof m.requestChatFilter === "function")
                m.requestChatFilter(5);
        }
    }
    Shortcut {
        sequences: ["Ctrl+1"]
        context: Qt.WindowShortcut
        onActivated: ready.selectSection("chats")
    }
    Shortcut {
        sequences: ["Ctrl+2"]
        context: Qt.WindowShortcut
        onActivated: ready.selectSection("updates")
    }
    Shortcut {
        sequences: ["Ctrl+3"]
        context: Qt.WindowShortcut
        onActivated: ready.selectSection("communities")
    }
    Shortcut {
        sequences: ["Ctrl+4"]
        context: Qt.WindowShortcut
        onActivated: ready.selectSection("calls")
    }
    Shortcut {
        sequences: ["Ctrl+5"]
        context: Qt.WindowShortcut
        onActivated: ready.selectSection("media")
    }
    Shortcut {
        sequences: ["Ctrl+Q"]
        context: Qt.WindowShortcut
        onActivated: { if (ready.Window.window) ready.Window.window.close(); }
    }
    Shortcut {
        sequences: ["PgUp"]
        context: Qt.WindowShortcut
        onActivated: ready.scrollCurrent(-0.8)
    }
    Shortcut {
        sequences: ["PgDown"]
        context: Qt.WindowShortcut
        onActivated: ready.scrollCurrent(0.8)
    }

    Kirigami.Dialog {
        id: shortcutsDialog
        objectName: "shortcutsDialog"
        title: i18nc("@title", "Keyboard shortcuts")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 24
        maximumWidth: preferredWidth
        standardButtons: Kirigami.Dialog.Ok

        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: [
                i18nc("@info", "Ctrl+K — Search chats"),
                i18nc("@info", "Ctrl+F — Search in conversation"),
                i18nc("@info", "Ctrl+1…5 — Go to section"),
                i18nc("@info", "Ctrl+, — Settings"),
                i18nc("@info", "Ctrl+Shift+S — Starred messages"),
                i18nc("@info", "Ctrl+Shift+P — Pinned chats"),
                i18nc("@info", "PgUp / PgDn — Scroll"),
                i18nc("@info", "Esc — Close conversation"),
                i18nc("@info", "Ctrl+Q — Quit")
            ].join("\n")
        }
    }

    Shortcut {
        sequences: ["Escape", "Alt+Left"]
        context: Qt.WindowShortcut
        enabled: ready.chatOpen && ready.Window.window !== null && ready.Window.window.activeFocusItem === null && !ready.popupOpen()
        onActivated: {
            if (!ready.popupOpen())
                ready.closeChat();
        }
    }

    // App-wide notifications (P1-1): instantiated once with the shell so
    // reply/mark-read reach the backend even while a settings page is open.
    // `openChatJid` follows the pushed chat page ("" on list/settings pages);
    // the tray badge itself is driven from Rust (`ChatListModel` → `tray`).
    System.Notifier {
        id: notifier
        openChatJid: (contentRow.currentItem && contentRow.currentItem.chatJid !== undefined) ? contentRow.currentItem.chatJid : ""
        windowFocused: Qt.application.state === Qt.ApplicationActive
        unreadCount: ready.listPage ? ready.listPage.unreadChats : 0
        onReplySent: (chatJid, text) => NotifierBridge.reply(chatJid, text)
        onMarkReadRequested: (chatJid) => NotifierBridge.markRead(chatJid)
        onMessageClicked: (chatJid) => ready.openChatFromNotification(chatJid)
    }

    // Inbound firing path (P1-1): the bridge emits one signal per survived
    // message; `notifyMessage` applies the open-chat/focus suppression it
    // owns and only then calls `sendEvent()`. The false flags are exact:
    // emission itself proves muted/locked/mention suppression passed
    // Rust-side. Reply/mark-read come back through the handlers above,
    // so the loop is closed in this file.
    Connections {
        target: NotifierBridge
        function onMessageArrived(chatJid, title, body, sound) {
            notifier.notifyMessage(chatJid, title, body, false, false, false, sound);
        }
    }

    // T41 security dialog (E2EE footer link): shows the safety code
    // for the chat from the shell ContactModel once it lands.
    Kirigami.Dialog {
        id: securityDialog
        title: i18nc("@title", "Security code")
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 22
        maximumWidth: preferredWidth
        standardButtons: Kirigami.Dialog.Ok

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: i18nc("@info", "Messages are end-to-end encrypted. Compare this code with the other person's device to verify the conversation.")
            }

            QQC2.Label {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                font: Kirigami.Theme.monospaceFont
                text: {
                    const m = ready._securityJid !== "" ? groupContactModel : null;
                    const code = m ? (m.security_code ?? m.securityCode ?? "") : "";
                    const forJid = m ? (m.security_code_jid ?? m.securityCodeJid ?? "") : "";
                    return (forJid === ready._securityJid && code !== "") ? code : i18nc("@info", "Requesting code…");
                }
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // T41: disconnected banner (state from AppController, reason
        // in errorText); Reconnect drives the manual session retry.
        Kirigami.InlineMessage {
            objectName: "disconnectBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: AppController.state === "disconnected"
            text: AppController.errorText !== "" ? AppController.errorText : i18nc("@info", "Disconnected. You will not receive new messages until you reconnect.")
            actions: [
                Kirigami.Action {
                    text: i18nc("@action:button", "Reconnect")
                    icon.name: "view-refresh"
                    onTriggered: {
                        if (typeof AppController.reconnectSession === "function")
                            AppController.reconnectSession();
                        else if (typeof AppController.retry === "function")
                            AppController.retry();
                    }
                }
            ]
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: AppController.banned
            text: AppController.errorText !== "" ? AppController.errorText : i18nc("@info", "This account is temporarily banned by WhatsApp.")
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: AppController.errorText !== "" && !AppController.banned
            text: AppController.errorText
            actions: [
                Kirigami.Action {
                    text: i18nc("@action:button", "Try again")
                    icon.name: "view-refresh"
                    visible: typeof AppController.retry === "function"
                    onTriggered: AppController.retry()
                }
            ]
        }

        // Anchored shell, never a RowLayout: layout size negotiation fed
        // back into PageRow.wideMode ("Binding loop detected for property
        // wideMode"). Anchors have no implicit-size feedback, so the loop
        // is gone; the free width dimension follows each implicitWidth.
        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            Nav.NavRail {
                id: rail
                anchors {
                    left: parent.left
                    top: parent.top
                    bottom: parent.bottom
                }
                labelled: !ready.compactRail
                unreadCount: ready.listPage ? ready.listPage.unreadChats : 0
                callsBadge: ready.listPage ? ready.listPage.missedCalls : 0
                updatesBadge: ready.listPage ? ready.listPage.unreadMentions : 0
                currentSection: ready.currentSection
                profileName: AppController.phoneNumber
                profileAvatarUrl: AppController.selfAvatarUrl
                onSectionSelected: (section) => ready.selectSection(section)
            }

            Kirigami.Separator {
                id: railSeparator
                anchors {
                    left: rail.right
                    top: parent.top
                    bottom: parent.bottom
                }
            }

            Kirigami.PageRow {
                id: contentRow
                anchors {
                    left: railSeparator.right
                    right: parent.right
                    top: parent.top
                    bottom: parent.bottom
                }
                defaultColumnWidth: Kirigami.Units.gridUnit * 18
                // NeoChat Main.qml idiom: DynamicColumns in wide shells so a
                // column's interactive ColumnView hints (preferredWidth with
                // its persisted value, min/max) take effect. PageRow's own
                // FixedColumns sizes every non-last column to
                // defaultColumnWidth and ignores preferredWidth entirely
                // (ColumnView childWidth). Narrow shells stay SingleColumn.
                // Width-based, not wideMode-based: wideMode feeds back into
                // the layout and looped ("Binding loop detected for property
                // wideMode"). Same predicate as isPhysicallyWide() above.
                columnView.columnResizeMode: contentRow.width >= contentRow.defaultColumnWidth * 2 ? Kirigami.ColumnView.DynamicColumns : Kirigami.ColumnView.SingleColumn
            }
        }
    }
}
