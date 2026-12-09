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

/// Text from `start` up to the next `end` marker: one combo call
/// site, so value sets are pinned per category, not file-wide
/// (r0 Minor).
fn block_between(qml: &str, start: &str, end: &str) -> String {
    let s = qml
        .find(start)
        .unwrap_or_else(|| panic!("start marker not found: {start}"));
    let e = qml[s + start.len()..]
        .find(end)
        .unwrap_or_else(|| panic!("end marker not found: {end}"));
    qml[s..s + start.len() + e].to_string()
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
    // Per-category value sets (pinned crate is_valid_value):
    // windowed to each call site so a wrong extra value in one
    // combo cannot hide behind another combo's entry (r0 Minor).
    let audience = [
        ("\"last\"", "category: \"online\""),
        ("\"profile\"", "category: \"status\""),
        ("\"status\"", "category: \"groupadd\""),
        ("\"groupadd\"", "category: \"readreceipts\""),
    ];
    for (start, end) in audience {
        let block = block_between(qml, start, end);
        for value in [
            "\"all\"",
            "\"contacts\"",
            "\"contact_blacklist\"",
            "\"none\"",
        ] {
            assert!(
                block.contains(value),
                "T30: {start} combo must offer {value}"
            );
        }
        assert!(
            !block.contains("match_last_seen"),
            "T30: {start} combo must not offer match_last_seen"
        );
    }
    let online = block_between(qml, "\"online\"", "category: \"profile\"");
    assert!(
        online.contains("\"all\"") && online.contains("\"match_last_seen\""),
        "T30: online combo offers all + match_last_seen"
    );
    assert!(
        !online.contains("\"contacts\"") && !online.contains("\"none\""),
        "T30: online combo offers no contacts/none values"
    );
    // Last call site on the page: window to its model entries.
    let receipts = block_after(qml, "\"readreceipts\"", 700);
    assert!(
        receipts.contains("\"all\"") && receipts.contains("\"none\""),
        "T30: read receipts offers all + none"
    );
    assert!(
        !receipts.contains("\"contacts\""),
        "T30: read receipts offers no contacts value"
    );
    // Non-optimistic display (r0 Important): no binding drives
    // currentIndex from the cached value (a user pick would stick
    // on the failure path, where no settingsChanged ever lands);
    // sync() sets the index imperatively and activation restores
    // the cached index right after sending the write.
    assert!(
        !qml.contains("currentIndex: indexOf"),
        "T30: currentIndex must not be bound to the cached value"
    );
    assert!(
        qml.contains("combo.currentIndex = combo.indexOf(combo.wireValue);"),
        "T30: sync() must drive currentIndex imperatively"
    );
    assert!(
        qml.contains("currentIndex = indexOf(wireValue);"),
        "T30: activation must restore the cached index"
    );
    // Kaidan's Array.isArray guard restored (r0 Minor).
    assert!(
        qml.contains("if (Array.isArray(combo.model))"),
        "T30: indexOf must keep Kaidan's array-model guard"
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
    // blockedTsMs) as required properties. index/model are not
    // declared: the delegate never reads them (r0 Minor).
    for role in [
        "required property string jid",
        "required property string name",
        "required property string avatarUrl",
        "required property double blockedTsMs",
    ] {
        assert!(
            qml.contains(role),
            "T30: blocklist delegate must declare `{role}`"
        );
    }
    assert!(
        !qml.contains("required property int index")
            && !qml.contains("required property var model"),
        "T30: delegate must not declare unused index/model roles"
    );
    // Pending unblock state is cleared however the dialog closes
    // (cancel, Escape, outside press, or confirm) (r0 Minor).
    let dialog = block_after(qml, "id: unblockDialog", 900);
    assert!(
        dialog.contains("onClosed:") && dialog.contains("pendingJid = \"\""),
        "T30: dialog close must clear the pending unblock state"
    );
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
