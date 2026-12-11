// SPDX-License-Identifier: GPL-3.0-or-later
// WhatsNative W14-W16 QML behavioural proofs (closures + Tasks
// 48-55): each test runs its tst_*.qml under qmltestrunner against
// tests/stub. Without a qmltestrunner on PATH (plain `cargo test`
// outside the dev shell) the test FAILS (T61 honest harness).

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
        Err(e) => panic!("w14w16: cannot run {runner}: {e}"),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        output.status.success() && combined.contains("0 failed"),
        "w14w16: {label} must pass under qmltestrunner\nstdout tail:\n{}\nstderr tail:\n{}",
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

/// T42 restante: Ctrl+F in-conversation search (bar, FTS run, jump
/// cycling) in ChatPage + the shell chord in ReadyPage.
#[test]
fn in_chat_search_qml() {
    run_qml_test("tst_InChatSearch.qml", "tst_InChatSearch.qml");
}

/// T41 restante: group header subtitle "N members" resolved at
/// openChat from contactInfo participantCount; typing outranks it.
#[test]
fn group_subtitle_qml() {
    run_qml_test("tst_GroupSubtitle.qml", "tst_GroupSubtitle.qml");
}

#[test]
fn group_subtitle_wiring() {
    let ready = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        ready.contains("participantCountFor") && ready.contains("chatParticipantCount"),
        "T41: ReadyPage must resolve and pass the group participant count"
    );
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    assert!(
        chat.contains("chatParticipantCount > 0"),
        "T41: ChatPage subtitle must render the member count for groups"
    );
}

/// T46 remainder: reaction-detail sheet + event guest list over
/// store rows (per-reactor reactions, event_responses).
#[test]
fn reaction_guests_qml() {
    run_qml_test("tst_ReactionGuests.qml", "tst_ReactionGuests.qml");
}

#[test]
fn reaction_guests_wiring() {
    let bridge = include_str!("../src/bridge/message_model.rs");
    for needle in [
        "reactionDetail",
        "eventGuests",
        "reactions_detail_json",
        "event_guests_json",
    ] {
        assert!(
            bridge.contains(needle),
            "T46: bridge must contain `{needle}`"
        );
    }
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    for needle in [
        "reactionDetailDialog",
        "guestListDialog",
        "openReactionDetail",
        "openGuestList",
    ] {
        assert!(
            chat.contains(needle),
            "T46: ChatPage must contain `{needle}`"
        );
    }
}

/// T48: send confirmation with caption, per-chat drafts,
/// typing-out, Ctrl+Enter newline, kindForUrl audio/sticker.
#[test]
fn composer_send_qml() {
    run_qml_test("tst_ComposerSend.qml", "tst_ComposerSend.qml");
}

#[test]
fn composer_send_wiring() {
    let composer = include_str!("../src/qml/chat/Composer.qml");
    for needle in [
        "sendConfirmDialog",
        "offerAttachment",
        "handlePaste",
        "typingOutRequested",
        "restoreDraft",
        "Qt.ControlModifier",
    ] {
        assert!(
            composer.contains(needle),
            "T48: Composer must contain `{needle}`"
        );
    }
    let bridge = include_str!("../src/bridge/message_model.rs");
    for needle in ["setTypingOut", "typing_out_command"] {
        assert!(
            bridge.contains(needle),
            "T48: bridge must contain `{needle}`"
        );
    }
    let list = include_str!("../src/bridge/chat_list_model.rs");
    for needle in ["getChatDraft", "setChatDraft"] {
        assert!(
            list.contains(needle),
            "T48: ChatListModel must contain `{needle}`"
        );
    }
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    for needle in ["setTypingOut(", "restoreDraft(", "setChatDraft("] {
        assert!(chat.contains(needle), "T48: ChatPage must route `{needle}`");
    }
}

/// T49: mentions, emoji picker, PTT panel, complete message menu.
#[test]
fn composer_rich_qml() {
    run_qml_test("tst_ComposerRich.qml", "tst_ComposerRich.qml");
}

#[test]
fn composer_rich_wiring() {
    let composer = include_str!("../src/qml/chat/Composer.qml");
    for needle in [
        "mentionCandidates",
        "pendingMentionJids",
        "insertEmoji",
        "emojiPopup",
        "startPtt",
        "confirmPttSend",
        "voiceNoteRequested",
        "MediaRecorder",
    ] {
        assert!(
            composer.contains(needle),
            "T49: Composer must contain `{needle}`"
        );
    }
    let menu = include_str!("../src/qml/chat/MessageContextMenu.qml");
    for needle in ["pinMenuItem", "openLinkMenuItem", "pinRequested"] {
        assert!(menu.contains(needle), "T49: menu must contain `{needle}`");
    }
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    for needle in [
        "pinMessage(",
        "sendVoiceNote(",
        "askDeleteConfirmation",
        "loadEditText",
    ] {
        assert!(chat.contains(needle), "T49: ChatPage must route `{needle}`");
    }
    let send = include_str!("../src/backend/send.rs");
    for needle in ["text_context_info", "send_text_message_mentions"] {
        assert!(send.contains(needle), "T49: send must contain `{needle}`");
    }
}

/// T50: hover actions on message bubbles (react/reply/copy),
/// pointer-hover and keyboard-focus reachable.
#[test]
fn hover_actions_qml() {
    run_qml_test("tst_HoverActions.qml", "tst_HoverActions.qml");
}

#[test]
fn hover_actions_wiring() {
    let delegate = include_str!("../src/qml/chat/MessageDelegate.qml");
    for needle in [
        "hoverActions",
        "hoverReactButton",
        "hoverReplyButton",
        "hoverCopyButton",
        "HoverHandler",
        "hoverActionsVisible",
    ] {
        assert!(
            delegate.contains(needle),
            "T50: MessageDelegate must contain `{needle}`"
        );
    }
}

/// T51: full media viewer (gallery, save, video controls, zoom,
/// view-once single-shot consumption).
#[test]
fn media_viewer_qml() {
    run_qml_test("tst_MediaViewer.qml", "tst_MediaViewer.qml");
}

#[test]
fn media_viewer_wiring() {
    let viewer = include_str!("../src/qml/chat/MediaViewer.qml");
    for needle in [
        "openGallery",
        "openSingle",
        "closeViewer",
        "saveRequested",
        "viewOnceClosed",
        "saveMediaButton",
        "videoControls",
        "seekSlider",
        "mediaCounter",
        "setZoom",
    ] {
        assert!(
            viewer.contains(needle),
            "T51: MediaViewer must contain `{needle}`"
        );
    }
    let bridge = include_str!("../src/bridge/message_model.rs");
    for needle in ["chatMedia", "saveMediaToDownloads", "safe_download_name"] {
        assert!(
            bridge.contains(needle),
            "T51: bridge must contain `{needle}`"
        );
    }
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    for needle in [
        "openGallery(",
        "openSingle(",
        "consumeViewOnce(",
        "saveMediaToDownloads(",
    ] {
        assert!(chat.contains(needle), "T51: ChatPage must route `{needle}`");
    }
}

/// T52: honest pairing countdowns + offline logged-out screen +
/// voluntary logout confirmation.
#[test]
fn onboarding_logged_out_qml() {
    run_qml_test("tst_OnboardingLoggedOut.qml", "tst_OnboardingLoggedOut.qml");
}

#[test]
fn onboarding_logged_out_wiring() {
    let main = include_str!("../src/qml/Main.qml");
    for needle in [
        "logged_out",
        "LoggedOutPage",
        "syncProgressBar",
        "showLoggedOut",
    ] {
        assert!(main.contains(needle), "T52: Main must contain `{needle}`");
    }
    let qr = include_str!("../src/qml/onboarding/PairQrPage.qml");
    for needle in [
        "qrExpiresAtMs",
        "refreshRemaining",
        "qrProgressBar",
        "qrLowTimeWarning",
    ] {
        assert!(
            qr.contains(needle),
            "T52: PairQrPage must contain `{needle}`"
        );
    }
    let code = include_str!("../src/qml/onboarding/PairCodePage.qml");
    for needle in ["pairExpiresAtMs", "codeExpired", "getNewCodeButton"] {
        assert!(
            code.contains(needle),
            "T52: PairCodePage must contain `{needle}`"
        );
    }
    let account = include_str!("../src/qml/settings/AccountPage.qml");
    for needle in ["logoutButton", "logoutConfirmDialog", "logoutConfirmButton"] {
        assert!(
            account.contains(needle),
            "T52: AccountPage must contain `{needle}`"
        );
    }
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    assert!(
        chat.contains("AppController.canSend !== false"),
        "T52: composer must stay disabled while logged out (D3)"
    );
}

/// T53: story viewer reply/segment-seen and audience picker.
#[test]
fn story_viewer_qml() {
    run_qml_test("tst_StoryViewer.qml", "tst_StoryViewer.qml");
}

#[test]
fn story_viewer_wiring() {
    let viewer = include_str!("../src/qml/updates/StoryViewer.qml");
    for needle in [
        "effectiveDurationMs",
        "advanceIfElapsed",
        "markSeenSegment",
        "sendStatusReply",
        "revokeSegmentButton",
        "statusReplyField",
        "textStatusBackground",
    ] {
        assert!(
            viewer.contains(needle),
            "T53: StoryViewer must contain `{needle}`"
        );
    }
    let bridge = include_str!("../src/bridge/status_model.rs");
    assert!(
        bridge.contains("audienceInfo"),
        "T53: bridge must expose audienceInfo"
    );
    let composer = include_str!("../src/qml/updates/StatusComposer.qml");
    for needle in [
        "refreshAudience",
        "privacyOptions",
        "audienceNoticeText",
        "privacyCombo",
    ] {
        assert!(
            composer.contains(needle),
            "T53: StatusComposer must contain `{needle}`"
        );
    }
    let updates = include_str!("../src/qml/updates/UpdatesPage.qml");
    for needle in ["backgroundArgb", "\"isOwn\""] {
        assert!(
            updates.contains(needle),
            "T53: UpdatesPage must pass `{needle}` to the viewer"
        );
    }
}

/// T54: group admin UI, contact info media, guarded block/report.
#[test]
fn info_groups_qml() {
    run_qml_test("tst_InfoGroups.qml", "tst_InfoGroups.qml");
}

#[test]
fn info_groups_wiring() {
    let ready = include_str!("../src/qml/ReadyPage.qml");
    for needle in [
        "selfIsAdminFor",
        "groupSettingsFor",
        "openParticipantPicker",
        "participantPickerDialog",
        "resetInviteLink",
        "setMemberLabel",
        "setContactSavedName",
        "openMediaGrid",
        "onContactCardOpenRequested",
    ] {
        assert!(
            ready.contains(needle),
            "T54: ReadyPage must contain `{needle}`"
        );
    }
    assert!(
        !ready.contains("\"isAdmin\": false"),
        "T54: ReadyPage must not hardcode isAdmin:false anymore"
    );
    let bridge = include_str!("../src/bridge/chat_list_model.rs");
    for needle in [
        "groupSettings",
        "resetInviteLink",
        "setMemberLabel",
        "setContactSavedName",
        "\"username\"",
        "\"lastIncoming\"",
    ] {
        assert!(
            bridge.contains(needle),
            "T54: bridge must contain `{needle}`"
        );
    }
    let content = include_str!("../src/qml/info/ContactInfoContent.qml");
    for needle in [
        "blockReportDialog",
        "blockReportContext",
        "avatarFullDialog",
        "contactUsername",
        "businessSection",
        "mediaGridRequested",
    ] {
        assert!(
            content.contains(needle),
            "T54: ContactInfoContent must contain `{needle}`"
        );
    }
    let invite = include_str!("../src/qml/groups/InvitePage.qml");
    for needle in ["resetLinkDialog", "joinPendingLabel"] {
        assert!(
            invite.contains(needle),
            "T54: InvitePage must contain `{needle}`"
        );
    }
}

/// T55: real notifications/storage settings, privacy rows, about/help.
#[test]
fn settings_real_qml() {
    run_qml_test("tst_SettingsReal.qml", "tst_SettingsReal.qml");
}

#[test]
fn settings_real_wiring() {
    let notifications = include_str!("../src/qml/settings/NotificationsPage.qml");
    for needle in [
        "notifyMasterSwitch",
        "notifyPreviewSwitch",
        "notifySoundSwitch",
        "notifyMentionsSwitch",
        "notifyCallsSwitch",
        "notifyPrefs",
        "setNotifyPref",
    ] {
        assert!(
            notifications.contains(needle),
            "T55: NotificationsPage must contain `{needle}`"
        );
    }
    let storage = include_str!("../src/qml/settings/StoragePage.qml");
    for needle in [
        "storageUsage",
        "clearMediaCache",
        "clearCacheDialog",
        "storageMediaValue",
    ] {
        assert!(
            storage.contains(needle),
            "T55: StoragePage must contain `{needle}`"
        );
    }
    let privacy = include_str!("../src/qml/settings/PrivacyPage.qml");
    for needle in [
        "settingAvailable",
        "validValues",
        "Unavailable",
        "End-to-end encryption",
    ] {
        assert!(
            privacy.contains(needle),
            "T55: PrivacyPage must contain `{needle}`"
        );
    }
    let general = include_str!("../src/qml/settings/GeneralPage.qml");
    for needle in [
        "autoDownloadCombo",
        "setAutoDownload",
        "keepArchivedSwitch",
        "enterSendsSwitch",
    ] {
        assert!(
            general.contains(needle),
            "T55: GeneralPage must contain `{needle}`"
        );
    }
    let bridge = include_str!("../src/bridge/chat_list_model.rs");
    for needle in [
        "notifyPrefs",
        "setNotifyPref",
        "storageUsage",
        "clearMediaCache",
        "setAutoDownload",
        "setKeepArchived",
    ] {
        assert!(
            bridge.contains(needle),
            "T55: bridge must contain `{needle}`"
        );
    }
    let notifier = include_str!("../src/bridge/notifier.rs");
    assert!(
        notifier.contains("notify_prefs"),
        "T55: notifier must consume notify prefs"
    );
    let ready = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        ready.contains("helpSettingsComp"),
        "T55: ReadyPage must route the Help page"
    );
}

#[test]
fn in_chat_search_wiring() {
    let ready = include_str!("../src/qml/ReadyPage.qml");
    assert!(
        ready.contains("Ctrl+F") && ready.contains("toggleInChatSearch"),
        "T42: ReadyPage must bind Ctrl+F to the open ChatPage search toggle"
    );
    let chat = include_str!("../src/qml/chat/ChatPage.qml");
    for needle in ["searchInChat(", "inChatSearchNext", "inChatSearchPrev"] {
        assert!(
            chat.contains(needle),
            "T42: ChatPage must contain `{needle}`"
        );
    }
}
