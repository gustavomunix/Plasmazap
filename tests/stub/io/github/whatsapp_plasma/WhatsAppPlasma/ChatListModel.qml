// SPDX-License-Identifier: GPL-3.0-or-later
// Stub ChatListModel for offscreen qmltestrunner loads: empty roster,
// recording invokables, JSON payloads for the contact/group readers.
import QtQuick

ListModel {
    id: stubModel
    property int chat_filter: 0
    property int total_unread: 0
    property int unread_chats: 0
    property int missed_calls: 0
    property int unread_mentions: 0
    property string search_text: ""
    property var calls: []
    // Snapshot taken on the first setSearchText (labs-patterns T1):
    // rows appended before searching are the full unfiltered set.
    property var savedAll: null

    function muteChat(jid, secs) { calls.push(["muteChat", jid, secs]); }
    function unmuteChat(jid) { calls.push(["unmuteChat", jid]); }
    function clearChat(jid) { calls.push(["clearChat", jid]); }
    function deleteChat(jid) { calls.push(["deleteChat", jid]); }
    function pinChat(jid, pinned) { calls.push(["pinChat", jid, pinned]); }
    function unpinChat(jid) { calls.push(["unpinChat", jid]); }
    function archiveChat(jid, archived) { calls.push(["archiveChat", jid, archived]); }
    function unarchiveChat(jid, archived) { calls.push(["unarchiveChat", jid, archived]); }
    function favoriteChat(jid, fav) { calls.push(["favoriteChat", jid, fav]); }
    function lockChat(jid, locked) { calls.push(["lockChat", jid, locked]); }
    function unlockChat(jid) { calls.push(["unlockChat", jid]); return true; }
    function relockAllChats() { calls.push(["relockAllChats"]); }
    function markChatRead(jid, read) { calls.push(["markChatRead", jid, read]); }
    function requestChatFilter(filter) { calls.push(["requestChatFilter", filter]); chat_filter = filter; }
    function setLabelFilter(labelId) { calls.push(["setLabelFilter", labelId]); }
    // Plain-JS copy of a ListModel element: get() wrappers point into
    // model storage and die on clear(), so snapshots must copy roles.
    function plainRow(el) {
        const o = {};
        const ks = Object.keys(el);
        for (let k = 0; k < ks.length; k++)
            o[ks[k]] = el[ks[k]];
        return o;
    }
    // Labs-patterns T1/T2 stub: filter the ListModel rows by
    // displayName/name/jid, restoring the snapshot when cleared.
    function setSearchText(q) {
        calls.push(["setSearchText", q]);
        search_text = q;
        if (savedAll === null) {
            savedAll = [];
            for (let i = 0; i < stubModel.count; i++)
                savedAll.push(plainRow(stubModel.get(i)));
        }
        const needle = String(q).toLowerCase();
        const keep = needle === "" ? savedAll : savedAll.filter(function(r) {
            const title = r.displayName || r.name || r.jid || "";
            return title.toLowerCase().indexOf(needle) !== -1
                || String(r.jid || "").toLowerCase().indexOf(needle) !== -1;
        });
        stubModel.clear();
        for (let i = 0; i < keep.length; i++)
            stubModel.append(keep[i]);
    }
    function createLabel(name, color) { calls.push(["createLabel", name, color]); }
    function renameLabel(id, name, color) { calls.push(["renameLabel", id, name, color]); }
    function deleteLabel(id) { calls.push(["deleteLabel", id]); }
    function applyChatLabels(jid, labelIds) { calls.push(["applyChatLabels", jid, labelIds]); }
    function labels() { return "[]"; }
    function quickReplies() { return "[]"; }
    function contactInfo(jid) {
        calls.push(["contactInfo", jid]);
        return JSON.stringify({ "jid": jid, "displayName": jid, "isGroup": jid.indexOf("@g.us") !== -1, "participantCount": 12, "username": "", "savedName": "", "businessName": "", "lastIncoming": null });
    }
    // T54: group settings / invite reset / member label / saved name.
    function groupSettings(jid) {
        calls.push(["groupSettings", jid]);
        return JSON.stringify({ subject: "Hiking club", description: "weekend hikes", announce: true, locked: false, approvalOn: false, ephemeralSecs: 0 });
    }
    function resetInviteLink(jid) { calls.push(["resetInviteLink", jid]); return true; }
    function setMemberLabel(groupJid, memberJid, label) { calls.push(["setMemberLabel", groupJid, memberJid, label]); return true; }
    function setContactSavedName(jid, name) { calls.push(["setContactSavedName", jid, name]); return true; }
    function groupParticipants(jid) {
        calls.push(["groupParticipants", jid]);
        return JSON.stringify([
            { member: "111@s.whatsapp.net", role: "member", label: "" },
            { member: "222@s.whatsapp.net", role: "admin", label: "Boss" }
        ]);
    }
    // T48: per-chat draft map (store-shaped round-trip).
    property var drafts: ({})
    function getChatDraft(jid) { calls.push(["getChatDraft", jid]); return drafts[jid] || ""; }
    function setChatDraft(jid, text) { calls.push(["setChatDraft", jid, text]); drafts[jid] = text; return true; }
    function groupMutate(jid, action, value) { calls.push(["groupMutate", jid, action, value]); return true; }
    function fetchInviteLink(jid) { calls.push(["fetchInviteLink", jid]); }
    function joinGroup(code) { calls.push(["joinGroup", code]); }
    function createGroup(subject, participants) { calls.push(["createGroup", subject, participants]); }
    // T55: settings-real canned reads + recording writes.
    property var notifyJson: ({ enabled: true, preview: true, sound: true, mentionsOnly: false, calls: true })
    function notifyPrefs() { calls.push(["notifyPrefs"]); return JSON.stringify(notifyJson); }
    function setNotifyPref(key, value) { calls.push(["setNotifyPref", key, value]); notifyJson[key] = value; return true; }
    function storageUsage() {
        calls.push(["storageUsage"]);
        return JSON.stringify({ dbBytes: 2048, mediaBytes: 6144, mediaFiles: 3, dbPath: "/tmp/app.db" });
    }
    function clearMediaCache(dbPath) { calls.push(["clearMediaCache", dbPath]); return 6144; }
    function autoDownload() { calls.push(["autoDownload"]); return JSON.stringify({ mode: "auto", maxBytes: 0 }); }
    function setAutoDownload(mode, maxBytes) { calls.push(["setAutoDownload", mode, maxBytes]); return true; }
    function keepArchived() { calls.push(["keepArchived"]); return true; }
    function setKeepArchived(keep) { calls.push(["setKeepArchived", keep]); return true; }
}
