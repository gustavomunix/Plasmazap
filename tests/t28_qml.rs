// SPDX-License-Identifier: GPL-3.0-or-later
// Task 28 (P5-3 QML) text proving tests: contact info drawer/dialog
// content (business badge, security-code dialog, block/report entries),
// own-profile edit (AccountPage) and live new-chat search. Same style
// as tests/f3_qml.rs. Runtime behaviour (badge visibility, security
// dialog opening, found/not-found rows) is proven with a temporary
// probe page against the real binary (see the task report).

fn block_after(qml: &str, marker: &str, len: usize) -> String {
    let start = qml
        .find(marker)
        .unwrap_or_else(|| panic!("marker not found: {marker}"));
    qml[start..std::cmp::min(start + len, qml.len())].to_string()
}

#[test]
fn t28_contact_content_business_badge_and_kaidan_avatar() {
    let qml = include_str!("../src/qml/info/ContactInfoContent.qml");
    // Kaidan DetailsHeader idiom: the header avatar is gridUnit * 8.
    assert!(
        qml.contains("Kirigami.Units.gridUnit * 8"),
        "T28: contact header avatar must use the Kaidan gridUnit * 8 box"
    );
    // Verified badge (BusinessStatusUpdate seen -> isBusiness) beside the name.
    assert!(
        qml.contains("mail-signed-verified-symbolic"),
        "T28: business accounts must show the verified badge icon"
    );
    let badge = block_after(qml, "id: businessBadge", 700);
    assert!(
        badge.contains("isBusiness"),
        "T28: business badge must be gated on the isBusiness payload key"
    );
}

#[test]
fn t28_contact_content_security_code_dialog() {
    let qml = include_str!("../src/qml/info/ContactInfoContent.qml");
    assert!(
        qml.contains("AppController.securityCode("),
        "T28: the security-code row must ask AppController for the code"
    );
    assert!(
        qml.contains("securityCodeJid === root.contactJid"),
        "T28: the dialog must only show a code issued for this contact's JID"
    );
    let dlg = block_after(qml, "id: securityCodeDialog", 900);
    assert!(
        qml.contains("Kirigami.Dialog"),
        "T28: security code must open in a Kirigami.Dialog"
    );
    assert!(
        dlg.contains("CloseOnEscape"),
        "T28: security-code dialog must close on Escape"
    );
    assert!(
        qml.contains("id: contactModel") && qml.contains("ContactModel"),
        "T28: content must own a ContactModel to receive the security code"
    );
}

#[test]
fn t28_contact_content_block_report_entries() {
    let qml = include_str!("../src/qml/info/ContactInfoContent.qml");
    let block = block_after(qml, "id: blockButton", 1200);
    // T54: block now confirms first (dialog with context); the
    // confirmed action still calls the Task-22 invokable.
    assert!(
        block.contains("openBlockReport"),
        "T54: block entry must open the confirmation dialog"
    );
    let confirm = block_after(qml, "function confirmBlockReport", 900);
    assert!(
        confirm.contains("AppController.blockUser("),
        "T28/T54: confirmed block must call the Task-22 AppController invokable"
    );
    assert!(
        block.contains("AppController.unblockUser("),
        "T28: blocked contacts must offer unblock through AppController"
    );
    assert!(
        block.contains("Unblock"),
        "T28: block button must switch to Unblock when blocked"
    );
    let report = block_after(qml, "id: reportButton", 900);
    assert!(
        report.contains("openBlockReport"),
        "T54: report entry must open the confirmation dialog"
    );
    assert!(
        confirm.contains("AppController.reportSpam("),
        "T28/T54: confirmed report must call AppController.reportSpam"
    );
    // Bridge: the Task-22 invokables exist and send their Commands.
    let bridge = include_str!("../src/bridge/app_controller.rs");
    // `auto_cxx_name` on the bridge block maps `block_user` to the QML
    // name `blockUser` (same idiom as `startQrPairing`/`reportSpam`).
    assert!(
        bridge.contains("fn block_user(") && bridge.contains("Command::BlockUser"),
        "T28: AppController must expose blockUser sending Command::BlockUser"
    );
    assert!(
        bridge.contains("fn unblock_user(") && bridge.contains("Command::UnblockUser"),
        "T28: AppController must expose unblockUser sending Command::UnblockUser"
    );
}

#[test]
fn t28_account_page_self_profile_edit() {
    let qml = include_str!("../src/qml/settings/AccountPage.qml");
    assert!(
        qml.contains("FormTextFieldDelegate"),
        "T28: own-profile edit must use Kirigami FormCard fields"
    );
    let name = block_after(qml, "id: nameField", 900);
    assert!(
        name.contains("AppController.selfName"),
        "T28: name field must initialise from AppController.selfName"
    );
    assert!(
        name.contains("onAccepted"),
        "T28: name field must save on accepted"
    );
    let about = block_after(qml, "id: aboutField", 900);
    assert!(
        about.contains("AppController.selfAbout"),
        "T28: about field must initialise from AppController.selfAbout"
    );
    assert!(
        about.contains("onAccepted"),
        "T28: about field must save on accepted"
    );
    assert!(
        qml.contains("AppController.setSelfName("),
        "T28: saving the name must call AppController.setSelfName"
    );
    assert!(
        qml.contains("AppController.setSelfAbout("),
        "T28: saving the about must call AppController.setSelfAbout"
    );
    let avatar = block_after(qml, "id: profileAvatar", 900);
    assert!(
        avatar.contains("selfAvatarUrl"),
        "T28: profile preview must fall back to AppController.selfAvatarUrl"
    );
    assert!(
        qml.contains("FileDialog") && qml.contains("AppController.setSelfPhoto("),
        "T28: photo pick must use a FileDialog feeding AppController.setSelfPhoto"
    );
    assert!(
        qml.contains("AppController.removeSelfPhoto("),
        "T28: photo removal must call AppController.removeSelfPhoto"
    );
}

#[test]
fn t28_new_chat_dialog_live_search() {
    let qml = include_str!("../src/qml/chats/NewChatDialog.qml");
    assert!(
        qml.contains("signal chatStarted(string jid, string name)"),
        "T28: chatStarted signal must stay unchanged"
    );
    assert!(
        qml.contains("ContactModel") && qml.contains("contactModel.search("),
        "T28: typing must drive ContactModel.search"
    );
    assert!(
        qml.contains("onSearchDone"),
        "T28: the dialog must consume ContactModel.searchDone"
    );
    let list = block_after(qml, "id: resultsList", 2500);
    assert!(
        list.contains("required property var model"),
        "T28: result delegates must declare required property var model"
    );
    assert!(
        list.contains("displayName"),
        "T28: result delegates must show the contact displayName"
    );
    assert!(
        list.contains("root.openResult(model.jid, model.displayName)"),
        "T28: picking a result must go through openResult with the row JID"
    );
    let open = block_after(qml, "function openResult(jid, name)", 400);
    assert!(
        open.contains("root.chatStarted(jid, name)"),
        "T28: openResult must emit the unchanged chatStarted signal"
    );
    let none = block_after(qml, "id: noResultsLabel", 700);
    assert!(
        none.contains("No results found"),
        "T28: an empty search outcome must show the not-found label"
    );
    assert!(
        qml.contains("CloseOnEscape"),
        "T28: dialog must keep closing on Escape"
    );
}
