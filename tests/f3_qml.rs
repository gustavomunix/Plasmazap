// SPDX-License-Identifier: GPL-3.0-or-later
// F3 text proving tests: each finding asserts on the QML/bridge source it
// touches (same style as tests/f1c_qml.rs).

fn block_after(qml: &str, marker: &str, len: usize) -> String {
    let start = qml
        .find(marker)
        .unwrap_or_else(|| panic!("marker not found: {marker}"));
    qml[start..std::cmp::min(start + len, qml.len())].to_string()
}

#[test]
fn f3_1_composer_field_has_no_pill_frame() {
    // Kaidan ChatPageSendingPane.messageArea sets `background: null`: the
    // text sits directly on the pane surface. A default TextArea background
    // renders as a small pill inside the rounded pane.
    let qml = include_str!("../src/qml/chat/Composer.qml");
    let field = block_after(qml, "id: field", 1200);
    assert!(
        field.contains("Layout.fillWidth: true"),
        "F3.1: composer field must keep Layout.fillWidth (take the whole row)"
    );
    assert!(
        field.contains("background: null"),
        "F3.1: composer field must set background: null (Kaidan sending-pane idiom)"
    );
}

#[test]
fn f3_2_contact_info_opens_dialog_on_wide() {
    // Clicking the header avatar/name must open a sane-size closable dialog
    // (Kaidan openOverlay(contactDetailsDialog) idiom), not a whole PageRow
    // column with no way back.
    let dialog = include_str!("../src/qml/info/ContactInfoDialog.qml");
    assert!(
        dialog.contains("Kirigami.Dialog"),
        "F3.2: ContactInfoDialog must be a Kirigami.Dialog"
    );
    assert!(
        dialog.contains("preferredWidth:"),
        "F3.2: dialog must bound its width (sane size, not a full column)"
    );
    assert!(
        dialog.contains("CloseOnEscape") && dialog.contains("CloseOnPressOutside"),
        "F3.2: dialog must close on Esc and outside click"
    );
    assert!(
        dialog.contains("standardButtons")
            || dialog.contains("\"Close\"")
            || dialog.contains("dialog-close"),
        "F3.2: dialog must offer a visible close button"
    );
    // A keyless backend payload ("{}" without a database) must stay the
    // placeholder: binding undefined keys warns offscreen.
    assert!(
        dialog.contains("payload.jid"),
        "F3.2: dialog must only take payloads carrying the jid key"
    );
    let ready = include_str!("../src/qml/ReadyPage.qml");
    let open = block_after(ready, "function openContactInfo(jid)", 600);
    assert!(
        open.contains("isPhysicallyWide"),
        "F3.2: openContactInfo must branch on shell width (dialog on wide)"
    );
    assert!(
        open.contains(".open()"),
        "F3.2: openContactInfo must open the dialog on wide shells"
    );
}

#[test]
fn f3_3_header_star_toggles_favorites_filter() {
    // The header star must do exactly what Filter menu > Favorites does:
    // toggle chat_filter 2, showing its checked state. Not starred messages.
    let qml = include_str!("../src/qml/chats/ChatListPage.qml");
    let star = block_after(qml, "id: starredButton", 900);
    assert!(
        star.contains("chatModel.chat_filter === 2"),
        "F3.3: star button must reflect the Favorites filter (chat_filter === 2)"
    );
    assert!(
        star.contains("requestChatFilter"),
        "F3.3: star button must drive requestChatFilter"
    );
    assert!(
        !star.contains("showStarredRequested"),
        "F3.3: star button must not navigate to the Starred messages page"
    );
    // The filter menu keeps offering Favorites (2); the star mirrors it.
    assert!(
        qml.contains("model: [0, 1, 2, 3]"),
        "F3.3: filter menu must keep All/Unread/Favorites/Groups"
    );
}

#[test]
fn f3_4_plus_opens_new_chat_dialog() {
    // "+" opens a Kaidan ContactAdditionDialog-style modal (phone/name,
    // start chat; new-group entry), backed by ChatListModel.startChat.
    let dialog = include_str!("../src/qml/chats/NewChatDialog.qml");
    assert!(
        dialog.contains("Kirigami.Dialog"),
        "F3.4: NewChatDialog must be a Kirigami.Dialog"
    );
    assert!(
        dialog.contains("startChat"),
        "F3.4: dialog must drive ChatListModel.startChat"
    );
    let list = include_str!("../src/qml/chats/ChatListPage.qml");
    assert!(
        list.contains("NewChatDialog"),
        "F3.4: ChatListPage must own the NewChatDialog"
    );
    let plus = block_after(
        list,
        "Accessible.name: i18nc(\"@info:accessibility\", \"New chat\")",
        400,
    );
    assert!(
        plus.contains(".open()"),
        "F3.4: the + button must open the dialog (no dead TODO)"
    );
    assert!(
        !plus.contains("TODO"),
        "F3.4: the + button must not carry a contact-picker TODO anymore"
    );
    let bridge = include_str!("../src/bridge/chat_list_model.rs");
    assert!(
        bridge.contains("cxx_name = \"startChat\""),
        "F3.4: ChatListModel must expose a startChat invokable"
    );
}
