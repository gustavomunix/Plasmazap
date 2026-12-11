// SPDX-License-Identifier: GPL-3.0-or-later
// WhatsNative W17-W18 QML proofs (Tasks 56-62): each test runs its
// tst_*.qml under qmltestrunner against tests/stub (same recipe as
// w14w16). T61 makes a missing runner a failure, not a skip.

fn run_qml_test(label: &str, input: &str) {
    use std::process::Command;

    let root = env!("CARGO_MANIFEST_DIR");
    let stub = format!("{root}/tests/stub");
    let input = format!("{root}/tests/{input}");
    let runner = std::env::var("WP_QMLTESTRUNNER").unwrap_or_else(|_| "qmltestrunner".to_string());
    let mut cmd = Command::new(&runner);
    cmd.arg("-input")
        .arg(&input)
        .env("QML_IMPORT_PATH", &stub)
        .env("QML2_IMPORT_PATH", &stub)
        .env("QT_QPA_PLATFORM", "offscreen");
    let output = match cmd.output() {
        Ok(out) => out,
        Err(e) => panic!("w17w18: cannot run {runner} for {label}: {e} (run inside `nix develop`)"),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        output.status.success() && combined.contains("0 failed"),
        "w17w18: {label} must pass under qmltestrunner\nstdout tail:\n{}\nstderr tail:\n{}",
        tail(&stdout, 4000),
        tail(&stderr, 4000)
    );
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        text.to_string()
    } else {
        text[text.len() - max..].to_string()
    }
}

#[test]
fn global_search_qml() {
    run_qml_test("tst_GlobalSearch.qml", "tst_GlobalSearch.qml");
}

#[test]
fn global_search_wiring() {
    let ready = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        ready.contains("Ctrl+Shift+F") && ready.contains("globalSearchOverlay.open()"),
        "T56: Ctrl+Shift+F must open the global search overlay"
    );
    let overlay = include_str!("../src/qml/search/GlobalSearchOverlay.qml");
    assert!(
        overlay.contains("220") && overlay.contains("globalSearch"),
        "T56: overlay must debounce 220ms and call globalSearch"
    );
    let media = include_str!("../src/qml/media/MediaPage.qml");
    assert!(
        media.contains("globalMedia") && media.contains("setMediaFilter"),
        "T56: MediaPage must be a real filtered gallery"
    );
}

#[test]
fn calls_qml() {
    run_qml_test("tst_Calls.qml", "tst_Calls.qml");
}

#[test]
fn calls_wiring() {
    let page = include_str!("../src/qml/calls/CallsPage.qml");
    assert!(
        page.contains("callHistory") && page.contains("setMissedOnly"),
        "T57: CallsPage must filter All/Missed via callHistory"
    );
    let card = include_str!("../src/qml/calls/CallCard.qml");
    assert!(
        card.contains("clampToParent") && card.contains("drag.target"),
        "T57: CallCard must drag+clamp"
    );
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    assert!(
        chat.contains("placeCall") && chat.contains("onCallBackRequested"),
        "T57: ChatPage call buttons + call-back wiring"
    );
}

#[test]
fn call_devices_settings_wiring() {
    let page = include_str!("../src/qml/settings/CallDevicesPage.qml");
    assert!(
        page.contains("MediaDevices") && page.contains("callMicrophoneCombo"),
        "T57 correction: settings must list real devices via MediaDevices"
    );
    assert!(
        page.contains("enabled: false") && page.contains("ToolTip"),
        "T57 correction: until a capture binding exists, selectors stay disabled with an honest tooltip"
    );
    let settings = include_str!("../src/qml/settings/SettingsPage.qml");
    assert!(
        settings.contains("calldevices"),
        "T57 correction: Settings hub must row to the call devices page"
    );
    let ready = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        ready.contains("calldevices") && ready.contains("CallDevicesPage"),
        "T57 correction: ReadyPage must route the call devices settings page"
    );
}

#[test]
fn i18n_wiring() {
    let general = include_str!("../src/qml/settings/GeneralPage.qml");
    assert!(
        general.contains("languageCombo") && general.contains("requestLanguage"),
        "T58: GeneralPage must offer the language selector"
    );
    let cmake = include_str!("../CMakeLists.txt");
    assert!(
        cmake.contains("pt_BR.po") && cmake.contains("whatsapp-plasma.mo"),
        "T58: CMake must compile+install the pt_BR catalog"
    );
    let nav = include_str!("../src/qml/nav/NavRail.qml");
    assert!(
        nav.contains("i18ncp"),
        "T58: unread badges must use named plurals (i18ncp)"
    );
}

#[test]
fn appearance_qml() {
    run_qml_test("tst_Appearance.qml", "tst_Appearance.qml");
}

#[test]
fn appearance_wiring() {
    let page = include_str!("../src/qml/settings/AppearancePage.qml");
    assert!(
        page.contains("fontZoomSlider") && page.contains("applyFontZoomPercent"),
        "T59: AppearancePage must expose the zoom slider"
    );
    let tray = include_str!("../src/cpp/tray.cpp");
    assert!(
        tray.contains("wap_tray_set_connection_c") && tray.contains("NeedsAttention"),
        "T59: tray must support connection states"
    );
}

#[test]
fn locked_auth_wiring() {
    let list = include_str!("../src/bridge/chat_list_model.rs");
    assert!(
        list.contains("os_authenticate_unlock") && list.contains("unlock_with_proof"),
        "T60: unlock must require OS proof"
    );
    assert!(list.contains("relock_all"), "T60: auto-relock must exist");
    let page = include_str!("../src/qml/chats/ChatListPage.qml");
    assert!(
        page.contains("if (chatModel.unlockChat(jid))"),
        "T60: persistent unlock must gate on auth success"
    );
    let ready = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        ready.contains("relockAllChats"),
        "T60: section switch must auto-relock"
    );
}

#[test]
fn orphan_avatar_qml() {
    run_qml_test("tst_Avatar.qml", "tst_Avatar.qml");
}

#[test]
fn orphan_chat_time_qml() {
    run_qml_test("tst_ChatTime.qml", "tst_ChatTime.qml");
}

#[test]
fn orphan_chat_delegate_date_qml() {
    run_qml_test("tst_ChatDelegateDate.qml", "tst_ChatDelegateDate.qml");
}

#[test]
fn orphan_chat_media_qml() {
    run_qml_test("tst_ChatMedia.qml", "tst_ChatMedia.qml");
}

#[test]
fn orphan_message_background_qml() {
    run_qml_test("tst_MessageBackground.qml", "tst_MessageBackground.qml");
}

#[test]
fn orphan_labels_qml() {
    run_qml_test("tst_Labels.qml", "tst_Labels.qml");
}

#[test]
fn honest_harness_pins() {
    for f in [
        "labs_wave1_qml.rs",
        "l2_chat_qml.rs",
        "w10w13_qml.rs",
        "w14w16_qml.rs",
    ] {
        let src =
            std::fs::read_to_string(format!("{}/tests/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(
            src.contains("must fail, not skip")
                && !src.contains("skipping behavioural")
                && !src.contains("not on PATH, skipping"),
            "T61: {f} must fail (not skip) without qmltestrunner"
        );
    }
    let fake = include_str!("../src/backend/fake_link.rs");
    assert!(
        fake.contains("pub struct FakeLink"),
        "T61: shared FakeLink must exist"
    );
    let privacy = include_str!("../src/backend/privacy.rs");
    assert!(
        privacy.contains("fake_link::FakeLink"),
        "T61: privacy pilot must use the shared FakeLink"
    );
}
