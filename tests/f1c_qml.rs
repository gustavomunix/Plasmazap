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
