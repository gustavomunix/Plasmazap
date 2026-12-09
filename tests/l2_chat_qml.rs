// SPDX-License-Identifier: GPL-3.0-or-later
// PERF-2 chat-switch reuse: text pins for the ReadyPage reuse path and
// the ChatPage/Composer per-chat reset, plus the behavioural offscreen
// proof in tests/tst_ChatSwitch.qml (same stub recipe as
// tst_ChatMedia). The qmltestrunner run needs the dev shell (Qt +
// Kirigami import paths); without a qmltestrunner on PATH the
// behavioural test skips with a note and the text pins still stand.

fn block_after(qml: &str, marker: &str, len: usize) -> String {
    let start = qml
        .find(marker)
        .unwrap_or_else(|| panic!("marker not found: {marker}"));
    qml[start..std::cmp::min(start + len, qml.len())].to_string()
}

#[test]
fn ready_page_open_chat_reuses_chat_page_before_jid() {
    let qml = include_str!("../src/qml/ReadyPage.qml");
    let body = block_after(
        qml,
        "function openChat(jid, name, avatarUrl, isGroup, unread)",
        1600,
    );
    assert!(
        body.contains("isChatPage === true") || body.contains("isChatPage == true"),
        "PERF-2: openChat must detect the existing ChatPage via isChatPage"
    );
    // unreadCount/chatName/chatAvatarUrl/chatIsGroup land before
    // chatJid: onChatJidChanged -> openNewest reads unreadCount, so
    // the new chat's count must already be in place.
    let order = [
        ".unreadCount =",
        ".chatName =",
        ".chatAvatarUrl =",
        ".chatIsGroup =",
        ".chatJid = jid",
    ];
    let mut last = 0usize;
    for needle in order {
        let at = body
            .find(needle)
            .unwrap_or_else(|| panic!("PERF-2: openChat reuse path must set `{needle}`"));
        assert!(
            at >= last,
            "PERF-2: openChat must set {needle} before chatJid (unread first)"
        );
        last = at;
    }
    assert!(
        body.contains("pushContent(chatPageComp"),
        "PERF-2: the no-chat-page-yet path must keep pushContent(chatPageComp, ...)"
    );
}

#[test]
fn chat_page_resets_transient_state_on_switch() {
    let qml = include_str!("../src/qml/chat/ChatPage.qml");
    assert!(
        qml.contains("function resetChatState()"),
        "PERF-2: ChatPage must own a resetChatState() for chat switches"
    );
    let reset = block_after(qml, "function resetChatState()", 1200);
    for needle in [
        "_forwardMsgId = \"\"",
        "forwardDialog.close()",
        "headerMenu.close()",
        "mediaViewer.visible = false",
        "peerOnline = false",
        "presenceText = \"\"",
        "_newBelow = 0",
        "_readBaseline = 0",
        "composer.resetChatState()",
    ] {
        assert!(
            reset.contains(needle),
            "PERF-2: resetChatState must contain `{needle}`"
        );
    }
    // Reset runs before openNewest on a switch, so openNewest can
    // stamp _newBelow/_readBaseline from the new chat's unreadCount.
    let changed = block_after(qml, "onChatJidChanged:", 400);
    let reset_at = changed
        .find("resetChatState()")
        .expect("PERF-2: onChatJidChanged must reset before openNewest");
    let open_at = changed
        .find("openNewest()")
        .expect("PERF-2: onChatJidChanged must still call openNewest()");
    assert!(
        reset_at < open_at,
        "PERF-2: the switch reset must run before openNewest()"
    );
    assert!(
        qml.contains("Component.onCompleted") && qml.contains("if (page.chatJid !== \"\")"),
        "PERF-2: first-open Component.onCompleted behaviour must stay"
    );
}

/// PERF-3: the timeline window now loads on the reader thread, so
/// ChatPage must position on `chatLoaded` (not right after the
/// `openChat` call) using the unread count captured at open time.
#[test]
fn chat_page_positions_on_chat_loaded() {
    let qml = include_str!("../src/qml/chat/ChatPage.qml");
    assert!(
        qml.contains("function onChatLoaded()"),
        "PERF-3: ChatPage must handle timelineModel.chatLoaded"
    );
    assert!(
        qml.contains("target: timelineModel"),
        "PERF-3: the chatLoaded handler must target timelineModel"
    );
    // openNewest captures the unread count before openChat returns
    // control, and no longer positions inline.
    let open = block_after(qml, "function openNewest()", 800);
    let capture_at = open
        .find("_openUnread =")
        .expect("PERF-3: openNewest must capture the unread count");
    let call_at = open
        .find("timelineModel.openChat(")
        .expect("PERF-3: openNewest must still call openChat");
    assert!(
        capture_at < call_at,
        "PERF-3: unread must be captured before openChat (async load)"
    );
    assert!(
        !open.contains("positionViewAtIndex"),
        "PERF-3: positioning must move out of openNewest into onChatLoaded"
    );
    // The handler positions from the captured count.
    let handler = block_after(qml, "function onChatLoaded()", 900);
    assert!(
        handler.contains("_openUnread"),
        "PERF-3: onChatLoaded must use the captured unread count"
    );
    assert!(
        handler.contains("positionViewAtIndex"),
        "PERF-3: onChatLoaded must position the timeline"
    );
}

#[test]
fn composer_resets_per_chat_state() {
    let qml = include_str!("../src/qml/chat/Composer.qml");
    assert!(
        qml.contains("function resetChatState()"),
        "PERF-2: Composer must own a resetChatState() for chat switches"
    );
    let reset = block_after(qml, "function resetChatState()", 1200);
    for needle in [
        "field.text = \"\"",
        "replyToSender = \"\"",
        "replyToBody = \"\"",
        "editingBody = \"\"",
        "editingMsgId = \"\"",
        "_qrDismissed = false",
        "_lastSlashToken = \"\"",
        "attachPopup.close()",
        "scheduleDialog.close()",
    ] {
        assert!(
            reset.contains(needle),
            "PERF-2: Composer resetChatState must contain `{needle}`"
        );
    }
}

/// Behavioural proof: run tests/tst_ChatSwitch.qml under qmltestrunner
/// with the stub module (tests/stub). Skips only when no
/// qmltestrunner exists on PATH (plain `cargo test` outside the dev
/// shell); any run that starts must pass.
#[test]
fn chat_switch_reuses_page_qml() {
    use std::process::Command;

    let root = env!("CARGO_MANIFEST_DIR");
    let stub = format!("{root}/tests/stub");
    let input = format!("{root}/tests/tst_ChatSwitch.qml");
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
            eprintln!(
                "PERF-2: {runner} not on PATH, skipping behavioural chat-switch test (run inside `nix develop`)"
            );
            return;
        }
        Err(e) => panic!("PERF-2: cannot run {runner}: {e}"),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        output.status.success() && combined.contains("0 failed"),
        "PERF-2: tst_ChatSwitch.qml must pass under qmltestrunner\nstdout tail:\n{}\nstderr tail:\n{}",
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
