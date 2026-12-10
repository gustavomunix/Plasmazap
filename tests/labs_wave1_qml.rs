// SPDX-License-Identifier: GPL-3.0-or-later
// Labs-patterns wave 1 behavioural QML proofs (same stub recipe as
// tests/l2_chat_qml.rs): each test runs its tst_*.qml under
// qmltestrunner against tests/stub. Without a qmltestrunner on PATH
// (plain `cargo test` outside the dev shell) the test skips with a
// note; any run that starts must pass.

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
            eprintln!(
                "labs-wave1: {runner} not on PATH, skipping {label} (run inside `nix develop`)"
            );
            return;
        }
        Err(e) => panic!("labs-wave1: cannot run {runner}: {e}"),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        output.status.success() && combined.contains("0 failed"),
        "labs-wave1: {label} must pass under qmltestrunner\nstdout tail:\n{}\nstderr tail:\n{}",
        tail(&stdout, 4000),
        tail(&stderr, 4000)
    );
}

#[test]
fn chat_list_search_filters_via_model_qml() {
    run_qml_test("tst_ChatListSearch.qml", "tst_ChatListSearch.qml");
}

/// Behavioural proof: tst_NavRail.qml pins the unread badge (> 0
/// visible, 99+ cap, hidden at zero) in labelled and icon-only modes.
#[test]
fn nav_rail_badge_qml() {
    run_qml_test("tst_NavRail.qml", "tst_NavRail.qml");
}

/// Text pin (labs-patterns T3): under a bare qmltestrunner there is
/// no i18nc, so the i18n routing of every section label is pinned on
/// the source instead; the badge behaviour itself is proven above.
#[test]
fn nav_rail_labels_go_through_i18n() {
    let qml = include_str!("../src/qml/nav/NavRail.qml");
    assert!(
        qml.contains("Accessible.name: entry.entryLabel"),
        "T3: every RailEntry must expose its label as the accessible name"
    );
    assert!(
        qml.contains("Elements.MessageCounter"),
        "T3: the unread badge must reuse the MessageCounter pill"
    );
    for label in [
        "Chats",
        "Updates",
        "Channels",
        "Communities",
        "Calls",
        "Media",
        "Scheduled",
        "Locked",
        "Archived",
        "Starred",
        "Blocklist",
    ] {
        assert!(
            qml.contains(&format!("i18nc(\"@action:button\", \"{label}\")")),
            "T3: section label '{label}' must go through i18nc"
        );
    }
}

/// Behavioural proof: tst_PairCodePage.qml pins the empty / sending /
/// code / expired / error states of the pairing page.
#[test]
fn pair_code_page_states_qml() {
    run_qml_test("tst_PairCodePage.qml", "tst_PairCodePage.qml");
}

/// Text pin (labs-patterns T4): the expiry/sending strings are i18n()
/// and cannot evaluate under a bare qmltestrunner, so pin them (and
/// the qrExhausted binding) on the source.
#[test]
fn pair_code_page_strings_go_through_i18n() {
    let qml = include_str!("../src/qml/onboarding/PairCodePage.qml");
    for needle in [
        "AppController.qrExhausted && AppController.pairCode === \"\"",
        "i18nc(\"@info\", \"This code has expired. Get a new code to link your phone.\")",
        "i18nc(\"@info\", \"Sending code…\")",
        "i18nc(\"@action:button\", \"Copy code\")",
    ] {
        assert!(
            qml.contains(needle),
            "T4: PairCodePage must keep `{needle}`"
        );
    }
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        text.to_string()
    } else {
        text[text.len() - max..].to_string()
    }
}
