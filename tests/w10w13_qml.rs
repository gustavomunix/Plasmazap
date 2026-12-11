// SPDX-License-Identifier: GPL-3.0-or-later
// WhatsNative W10-W13 QML behavioural proofs (Tasks 41-47): each test
// runs its tst_*.qml under qmltestrunner against tests/stub. Without
// a qmltestrunner on PATH (plain `cargo test` outside the dev shell)
// the test FAILS (T61 honest harness — never a silent skip).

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
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            panic!(
                "qml harness: {runner} not on PATH — QML tests must fail, not skip (run inside `nix develop`)"
            )
        }
        Err(e) => panic!("w10w13: cannot run {runner}: {e}"),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        output.status.success() && combined.contains("0 failed"),
        "w10w13: {label} must pass under qmltestrunner\nstdout tail:\n{}\nstderr tail:\n{}",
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

/// T41: live presence, disconnect banner + reconnect, notification
/// click opens the chat, E2EE link emits its request.
#[test]
fn ready_shell_presence_qml() {
    run_qml_test("tst_ReadyPresence.qml", "tst_ReadyPresence.qml");
}

/// T41 text pins: ReadyPage wires the Notifier click, opens the
/// security dialog on E2EE request, and Main.qml keeps the ready
/// shell mounted while disconnected so the banner can show.
#[test]
fn ready_shell_notification_and_e2ee_wiring() {
    let ready = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        ready.contains("onMessageClicked:") && ready.contains("openChatFromNotification"),
        "T41: ReadyPage must consume the Notifier click signal via openChatFromNotification"
    );
    assert!(
        ready.contains("onE2eeInfoRequested:") && ready.contains("securityCode"),
        "T41: ReadyPage must open the security dialog on e2eeInfoRequested"
    );
    assert!(
        ready.contains("disconnectBanner") && ready.contains("reconnectSession"),
        "T41: ReadyPage must carry the disconnect banner with a reconnect action"
    );
    let main = include_str!("../src/qml/Main.qml");
    assert!(
        main.contains("\"disconnected\""),
        "T41: Main.qml must keep the ready shell while disconnected (banner lives there)"
    );
    let notifier = include_str!("../src/qml/system/Notifier.qml");
    assert!(
        notifier.contains("signal messageClicked"),
        "T41: Notifier must expose messageClicked for the open-chat handler"
    );
}

/// T42: global shortcuts, per-destination badges, preservation,
/// breakpoints (Main.qml drops the fixed 1024 minimum).
#[test]
fn shell_shortcuts_qml() {
    run_qml_test("tst_ShellShortcuts.qml", "tst_ShellShortcuts.qml");
}

#[test]
fn shell_main_minimum_width_not_fixed_1024() {
    let main = include_str!("../src/qml/Main.qml");
    assert!(
        !main.contains("minimumWidth: 1024"),
        "T42: Main.qml must drop the fixed 1024 minimum width (breakpoints)"
    );
    let rail = include_str!("../src/qml/nav/NavRail.qml");
    for needle in [
        "Accessible.name: entry.entryLabel",
        "More sections",
        "Open settings",
    ] {
        assert!(
            rail.contains(needle),
            "T42: NavRail icon buttons must be named (`{needle}`)"
        );
    }
    let ready = include_str!("../src/qml/ReadyPage.qml");
    for needle in [
        "Ctrl+K",
        "shellBreakpoint",
        "sectionState",
        "shortcutsDialog",
    ] {
        assert!(
            ready.contains(needle),
            "T42: ReadyPage must contain `{needle}`"
        );
    }
}

/// T43: visible filter chips, debounced search, keyboard nav,
/// rich previews, empty-state actions.
#[test]
fn chat_list_chips_qml() {
    run_qml_test("tst_ChatListChips.qml", "tst_ChatListChips.qml");
}

/// T44: conversation typing, prefetch lookahead, unread divider,
/// jump-to-message, drag-drop preview.
#[test]
fn chat_typing_qml() {
    run_qml_test("tst_ChatTyping.qml", "tst_ChatTyping.qml");
}

/// T45: sender-name/meta/tick correctness in message bubbles.
#[test]
fn message_bubble_qml() {
    run_qml_test("tst_MessageBubble.qml", "tst_MessageBubble.qml");
}

/// T46: live poll/event/sticker/business/location primitives.
#[test]
fn rich_content_qml() {
    run_qml_test("tst_RichContent.qml", "tst_RichContent.qml");
}

/// T46 text pins: RSVP buttons enabled in source (their delegates
/// cannot render under a bare qmltestrunner — i18nc is absent), and
/// ChatPage routes vote/RSVP into the bridge invokables.
#[test]
fn rich_content_wiring() {
    let event = include_str!("../src/qml/chat/content/EventContent.qml");
    assert!(
        !event.contains("enabled: false"),
        "T46: EventContent RSVP buttons must be enabled (bridge respondEvent landed)"
    );
    let chatpage = include_str!("../src/qml/chat/ChatPage.qml");
    for needle in ["votePoll(", "respondEvent("] {
        assert!(
            chatpage.contains(needle),
            "T46: ChatPage must route `{needle}`"
        );
    }
    let structured = include_str!("../src/backend/structured.rs");
    assert!(
        structured.contains(r#"v["buttons"]"#) && structured.contains("header"),
        "T46: richData must expose business header/buttons from the display blob"
    );
}

/// T47: waveform audio, inline video, GIF/sticker animation.
#[test]
fn media_content_qml() {
    run_qml_test("tst_MediaContent.qml", "tst_MediaContent.qml");
}

/// T47 text pins: ChatPage routes play coordination/rate/played
/// into the bridge invokables from Task 39.
#[test]
fn media_content_wiring() {
    let chatpage = include_str!("../src/qml/chat/ChatPage.qml");
    for needle in ["playAudio(", "setAudioRate(", "markPlayed("] {
        assert!(
            chatpage.contains(needle),
            "T47: ChatPage must route `{needle}`"
        );
    }
}
