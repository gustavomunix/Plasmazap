// SPDX-License-Identifier: GPL-3.0-or-later
// F1c QML-text proving tests: each fix in the F1c brief asserts on the QML
// source it touches (same style as `ready_page_wires_bridge_signal_to_notifier`
// in src/bridge/notifier.rs). Cross-lot names (`MessageModel.sendText`,
// `ChatListModel.unread_chats`) arrive with F1b; these tests pin the F1c side
// of the contract.

fn block_after(qml: &str, marker: &str, len: usize) -> String {
    let start = qml
        .find(marker)
        .unwrap_or_else(|| panic!("marker not found: {marker}"));
    qml[start..std::cmp::min(start + len, qml.len())].to_string()
}

#[test]
fn chat_page_send_requested_calls_send_text() {
    let qml = include_str!("../src/qml/chat/ChatPage.qml");
    assert!(
        qml.contains("timelineModel.sendText("),
        "ChatPage onSendRequested must route through MessageModel.sendText"
    );
    assert!(
        qml.contains("page.sendRequested(page.chatJid, body, composer.replyToBody)"),
        "ChatPage must keep emitting sendRequested for outside observers"
    );
}

#[test]
fn chat_page_header_has_opaque_background() {
    let qml = include_str!("../src/qml/chat/ChatPage.qml");
    let header = block_after(qml, "header: QQC2.Control", 2000);
    assert!(
        header.contains("background:"),
        "ChatPage header must define an opaque background"
    );
    assert!(
        header.contains("Kirigami.Theme.backgroundColor"),
        "ChatPage header background must use the theme background role"
    );
}

#[test]
fn nav_rail_more_has_single_label_source() {
    let qml = include_str!("../src/qml/nav/NavRail.qml");
    let more = block_after(qml, "id: moreButton", 2500);
    assert!(
        more.contains("text: \"\""),
        "moreButton must not set its own text (the inner label owns it)"
    );
    assert!(
        more.contains("background:"),
        "moreButton must override background so the style paints nothing behind the contentItem"
    );
    assert!(
        more.contains("i18nc(\"@action:button\",\"More\")")
            || more.contains("i18nc(\"@action:button\", \"More\")"),
        "moreButton must keep exactly one labelled source for \"More\""
    );
}

#[test]
fn ready_page_rail_threshold_and_no_wide_mode_loop() {
    let qml = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        qml.contains("compactRail"),
        "ReadyPage must name the rail threshold (compactRail)"
    );
    assert!(
        qml.contains("labelled: !ready.compactRail"),
        "rail labelled mode must follow compactRail"
    );
    let resize = block_after(qml, "columnResizeMode:", 300);
    assert!(
        !resize.contains("wideMode"),
        "columnResizeMode must not read contentRow.wideMode (binding loop)"
    );
}

#[test]
fn composer_pane_sizes_from_single_row_child() {
    let qml = include_str!("../src/qml/chat/Composer.qml");
    assert!(
        qml.contains("objectName: \"composerField\""),
        "Composer field must carry objectName composerField for tests"
    );
    // The Pane must derive its height from the input row: the RowLayout is
    // the only content child and the Pane pins its implicitHeight to the
    // row. F4 reversed the F2b no-anchor rule: the DropArea now lives in
    // the background and the explicit implicitHeight pin carries the
    // height, so the row anchors fill (Kaidan ChatPageSendingPane) —
    // without it the row stays at implicit width and the field never
    // fills (tst_Composer test_composer_field_fills_width_600).
    assert!(
        qml.contains("implicitHeight: row.implicitHeight"),
        "Composer Pane must pin implicitHeight to the input row"
    );
    let pane_at = qml
        .find("QQC2.Pane")
        .expect("Composer must keep its QQC2.Pane");
    let row_at = qml[pane_at..]
        .find("RowLayout")
        .expect("Pane must contain the input RowLayout");
    let row_block = &qml[pane_at + row_at..std::cmp::min(pane_at + row_at + 400, qml.len())];
    assert!(
        row_block.contains("anchors.fill: parent"),
        "input RowLayout must anchor fill the Pane (Kaidan sending pane)"
    );
    // The DropArea must live in the Pane background (or outside the Pane),
    // never as a second content child.
    let drop_at = qml.find("DropArea {").expect("Composer keeps its DropArea");
    let bg_at = qml
        .find("background: Rectangle")
        .expect("Pane keeps its background");
    assert!(
        bg_at < drop_at,
        "DropArea must sit inside the Pane background, not beside the RowLayout"
    );
    let page = include_str!("../src/qml/chat/ChatPage.qml");
    let footer = block_after(page, "footer: Composer", 600);
    assert!(
        footer.contains("height: implicitHeight"),
        "ChatPage footer must follow the Composer implicitHeight"
    );
}

#[test]
fn ready_page_show_starred_keeps_list_alive() {
    let qml = include_str!("../src/qml/ReadyPage.qml");
    // Starred must pop the right pane back to the list (depth 1), never
    // pop the list itself, then push the starred page beside it.
    let body = block_after(qml, "function showStarred()", 800);
    assert!(
        body.contains("depth > 1"),
        "showStarred must pop to depth 1, keeping the list page alive"
    );
    assert!(
        body.contains("pushContent(starredComp)"),
        "showStarred must push the starred page"
    );
    assert!(
        qml.contains("onShowStarredRequested: ready.showStarred()"),
        "list header star button must route through showStarred"
    );
    // The rail "starred" section must keep the list, not pop everything.
    let select = block_after(qml, "function selectSection(section)", 1500);
    assert!(
        select.contains("showStarred()"),
        "selectSection starred must keep the list via showStarred"
    );
    let starred = include_str!("../src/qml/starred/StarredPage.qml");
    assert!(
        starred.contains("ColumnView.fillWidth: true"),
        "StarredPage must fill the right pane column"
    );
}

#[test]
fn chat_list_contact_options_reach_ready_page() {
    let list = include_str!("../src/qml/chats/ChatListPage.qml");
    assert!(
        list.contains("signal contactInfoRequested(string jid)"),
        "ChatListPage must expose contactInfoRequested(jid)"
    );
    // Favorite wiring follows the F2a contract (ChatListModel.favoriteChat);
    // the typeof guard keeps clicks warning-free until that invokable lands.
    assert!(
        list.contains("chatModel.favoriteChat(jid, true)"),
        "favorite requests must reach chatModel.favoriteChat(jid, true)"
    );
    assert!(
        list.contains("chatModel.favoriteChat(jid, false)"),
        "unfavorite requests must reach chatModel.favoriteChat(jid, false)"
    );
    assert!(
        list.contains("page.contactInfoRequested(jid)"),
        "view-contact requests must emit page.contactInfoRequested"
    );
    let ready = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        ready.contains("function openContactInfo(jid)"),
        "ReadyPage must push the contact info page via openContactInfo"
    );
    assert!(
        ready.contains("contactInfoComp"),
        "ReadyPage must own a contact info component"
    );
    let chat_list_comp = block_after(ready, "id: chatListComp", 500);
    assert!(
        chat_list_comp.contains("onContactInfoRequested:"),
        "list page must forward contactInfoRequested to ReadyPage"
    );
    let chat_comp = block_after(ready, "id: chatPageComp", 500);
    assert!(
        chat_comp.contains("onInfoRequested:"),
        "chat page header info button must open the contact info page"
    );
}

#[test]
fn contact_info_page_reads_backend_json_when_present() {
    let qml = include_str!("../src/qml/info/ContactInfoDrawer.qml");
    // Until F2a lands ChatListModel.contactInfo, the page must still load.
    assert!(
        qml.contains("typeof chatModel.contactInfo") && qml.contains("\"function\""),
        "contact info page must typeof-guard the F2a contactInfo invokable"
    );
    for key in [
        "displayName",
        "phone",
        "about",
        "avatarUrl",
        "isGroup",
        "blocked",
        "isBusiness",
        "participantCount",
    ] {
        assert!(
            qml.contains(key),
            "contact info page must render the F2a JSON key '{key}'"
        );
    }
}

#[test]
fn avatar_stays_within_its_box() {
    // Elements.Avatar must carry a bounded implicit size and clip, so
    // call sites without explicit sizes cannot overflow (Kaidan Avatar
    // has a fixed implicit size).
    let avatar = include_str!("../src/qml/elements/Avatar.qml");
    assert!(
        avatar.contains("implicitWidth: Kirigami.Units.gridUnit * 2.5"),
        "Elements.Avatar must bound its implicitWidth"
    );
    assert!(
        avatar.contains("implicitHeight: Kirigami.Units.gridUnit * 2.5"),
        "Elements.Avatar must bound its implicitHeight"
    );
    assert!(
        avatar.contains("clip: true"),
        "Elements.Avatar must clip to its box"
    );
    // Icon-only rail footer: avatar pinned to iconSizes.medium inside an
    // Item wrapper, never filling the whole ToolButton.
    let rail = include_str!("../src/qml/nav/NavRail.qml");
    assert!(
        rail.contains("contentItem: Item {"),
        "icon-only footer avatar must sit in a sized Item wrapper"
    );
    let footer = block_after(rail, "contentItem: Item {", 800);
    assert!(
        footer.contains("width: Kirigami.Units.iconSizes.medium"),
        "icon-only footer avatar must be pinned to iconSizes.medium"
    );
    assert!(
        footer.contains("anchors.centerIn: parent"),
        "icon-only footer avatar must center in its wrapper"
    );
    // Chat header avatar: max size cap plus vertical centering, and no
    // negative top margin pushing it past the header content box.
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    let header = block_after(chat, "id: avatarActionButton", 2500);
    assert!(
        header.contains("Layout.maximumWidth: Kirigami.Units.gridUnit * 2.5"),
        "header avatar must cap its maximumWidth"
    );
    assert!(
        header.contains("Layout.alignment: Qt.AlignVCenter"),
        "header avatar must center vertically"
    );
    assert!(
        !header.contains("Layout.topMargin: -Kirigami.Units.mediumSpacing"),
        "header button must not overshoot with a negative top margin"
    );
}

#[test]
fn ready_page_shell_avoids_wide_mode_feedback() {
    let qml = include_str!("../src/qml/ReadyPage.qml");
    // The rail/separator/contentRow strip must be anchored, never a
    // RowLayout: layout size negotiation fed back into PageRow.wideMode
    // ("Binding loop detected for property wideMode").
    assert!(
        !qml.contains("Layout.preferredWidth: rail.implicitWidth"),
        "rail must not size through the layout (anchors fix the width)"
    );
    let row = block_after(qml, "id: contentRow", 800);
    assert!(
        row.contains("railSeparator.right"),
        "contentRow must anchor to the separator, not negotiate via layout"
    );
    let rail = block_after(qml, "id: rail", 600);
    assert!(
        rail.contains("anchors {") || rail.contains("anchors.left: parent.left"),
        "rail must anchor to the shell"
    );
}

#[test]
fn chat_page_guards_double_open_newest() {
    let qml = include_str!("../src/qml/chat/ChatPage.qml");
    assert!(
        qml.contains("_openedJid"),
        "ChatPage must guard the onChatJidChanged/onCompleted double openNewest with _openedJid"
    );
}

#[test]
fn ready_page_unread_badge_uses_unread_chats() {
    let list = include_str!("../src/qml/chats/ChatListPage.qml");
    assert!(
        list.contains("chatModel.unread_chats"),
        "ChatListPage must expose unreadChats from ChatListModel.unread_chats"
    );
    let qml = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        qml.contains("listPage.unreadChats"),
        "ReadyPage rail/notifier badges must follow listPage.unreadChats"
    );
    let rail = include_str!("../src/qml/nav/NavRail.qml");
    assert!(
        rail.contains("MessageCounter"),
        "NavRail Chats badge must reuse the MessageCounter pill"
    );
}
