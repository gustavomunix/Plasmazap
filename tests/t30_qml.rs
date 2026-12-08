// SPDX-License-Identifier: GPL-3.0-or-later
// Task 30 (P5-4 QML) text proving tests: privacy settings combos bound
// to PrivacyModel and the blocklist page over the same model. Same
// style as tests/f3_qml.rs. Runtime behaviour (probe rows, combo
// activation calling setSetting, tap-to-unblock dialog) is proven
// with temporary probe pages against the real binary (task report).

fn block_after(qml: &str, marker: &str, len: usize) -> String {
    let start = qml
        .find(marker)
        .unwrap_or_else(|| panic!("marker not found: {marker}"));
    qml[start..std::cmp::min(start + len, qml.len())].to_string()
}

#[test]
fn t30_privacy_page_combo_rows_bound_to_model() {
    let qml = include_str!("../src/qml/settings/PrivacyPage.qml");
    assert!(
        qml.contains("PrivacyModel"),
        "T30: privacy page must instantiate the Task-29 PrivacyModel"
    );
    assert!(
        qml.contains("FormComboBoxDelegate"),
        "T30: each privacy setting must be a FormCard combo row"
    );
    // Every macOS privacy row maps onto its wire category (pinned
    // crate PrivacyCategory names): last seen, online, profile
    // photo, about/status text, groups who-can-add, read receipts.
    // The disappearing-message default is excluded by the brief.
    for category in [
        "\"last\"",
        "\"online\"",
        "\"profile\"",
        "\"status\"",
        "\"groupadd\"",
        "\"readreceipts\"",
    ] {
        assert!(
            qml.contains(category),
            "T30: privacy page must bind wire category {category}"
        );
    }
    assert!(
        !qml.contains("disappearing"),
        "T30: disappearing default is owned by the timers lot, not this page"
    );
    // Wire values per PrivacyCategory::is_valid_value.
    for value in [
        "\"all\"",
        "\"contacts\"",
        "\"contact_blacklist\"",
        "\"none\"",
    ] {
        assert!(
            qml.contains(value),
            "T30: audience combos must offer wire value {value}"
        );
    }
    assert!(
        qml.contains("\"match_last_seen\""),
        "T30: online combo must offer the match_last_seen value"
    );
    let receipts = block_after(qml, "\"readreceipts\"", 1200);
    assert!(
        receipts.contains("\"none\""),
        "T30: read receipts is an all/none combo"
    );
    // Kaidan FormComboBoxDelegate idiom (AccountDetailsContent):
    // object model with textRole/valueRole, index from the current
    // wire value, write-back on activation only.
    assert!(
        qml.contains("textRole:") && qml.contains("valueRole:"),
        "T30: combos must use display/value roles like Kaidan"
    );
    assert!(
        qml.contains("setSetting("),
        "T30: combo activation must call PrivacyModel.setSetting"
    );
    assert!(
        qml.contains("refreshSettings("),
        "T30: page must refresh the cached settings on open"
    );
    assert!(
        qml.contains("settingsChanged"),
        "T30: page must re-read values when the model settings change"
    );
    assert!(
        !qml.contains("No privacy settings yet"),
        "T30: the P5 placeholder must be gone"
    );
}

#[test]
fn t30_blocklist_page_list_unblock_and_empty_state() {
    let qml = include_str!("../src/qml/settings/BlocklistPage.qml");
    assert!(
        qml.contains("PrivacyModel"),
        "T30: blocklist page must instantiate the Task-29 PrivacyModel"
    );
    assert!(
        qml.contains("refreshBlocklist("),
        "T30: page must refresh the blocklist on open"
    );
    // Delegate rows carry the model roles (jid/name/avatarUrl/
    // blockedTsMs) as required properties.
    for role in [
        "required property string jid",
        "required property string name",
        "required property string avatarUrl",
        "required property double blockedTsMs",
        "required property int index",
    ] {
        assert!(
            qml.contains(role),
            "T30: blocklist delegate must declare `{role}`"
        );
    }
    assert!(
        qml.contains("unblock("),
        "T30: the tap action must call PrivacyModel.unblock"
    );
    assert!(
        qml.contains("Kirigami.Dialog"),
        "T30: unblock must confirm in a dialog before calling the model"
    );
    // Empty state stays the stub's PlaceholderMessage idiom.
    let empty = block_after(qml, "Kirigami.PlaceholderMessage", 700);
    assert!(
        empty.contains("im-ban-user"),
        "T30: empty state must use the im-ban-user icon"
    );
    assert!(
        empty.contains("count === 0"),
        "T30: empty state must show only when the list is empty"
    );
    assert!(
        !qml.contains("arrive in a later version"),
        "T30: the Task-22 stub text must be gone"
    );
}

#[test]
fn t30_privacy_model_bridge_contract() {
    // The QML above compiles against exactly these invokables/signals
    // (Task 29); pin them so a bridge rename breaks here, not at
    // runtime in QML.
    let bridge = include_str!("../src/bridge/privacy_model.rs");
    for name in [
        "setSetting",
        "setting",
        "refreshSettings",
        "settingsChanged",
        "unblock",
        "refreshBlocklist",
    ] {
        assert!(
            bridge.contains(&format!("cxx_name = \"{name}\"")),
            "T30: PrivacyModel bridge must expose {name}"
        );
    }
    // Role names the blocklist delegate binds.
    for role in ["\"jid\"", "\"name\"", "\"avatarUrl\"", "\"blockedTsMs\""] {
        assert!(
            bridge.contains(role),
            "T30: PrivacyModel must expose role {role}"
        );
    }
}
