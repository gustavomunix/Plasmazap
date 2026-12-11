// SPDX-License-Identifier: GPL-3.0-or-later
//! Notification bridge (P1-1): QML `Notifier` signals → backend `Command`s,
//! plus the suppression rules (plan Task 14).
//!
//! Pure Qt-free logic so the rule is unit-tested here; `Notifier.qml`
//! mirrors the same suppressions before calling `sendEvent()`.

use std::pin::Pin;
use std::sync::Arc;

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;
use rusqlite::Connection;

use crate::backend::messages::{
    Command, DomainEvent, EventSink, ReceivedMessage, hub, next_req_id,
};
use crate::bridge::chat_list_model::send_or_report;
use crate::store::{CachedConn, chats, names};

/// Build the send for an inline notification reply, or `None` when the text
/// carries nothing: blank replies never reach the hub.
pub fn reply_command(chat: &str, text: &str, req_id: u64) -> Option<Command> {
    let body = text.trim();
    if body.is_empty() {
        return None;
    }
    Some(Command::SendText {
        req_id,
        chat: chat.to_owned(),
        body: body.to_owned(),
        quoted_id: None,

        mentioned_jids: Vec::new(),
    })
}

/// Build the mark-read for a notification action: receipts cover every
/// inbound row up to `up_to_ts` (store timestamps are unix seconds).
pub fn mark_read_command(chat: &str, up_to_ts: i64) -> Command {
    Command::MarkRead {
        chat: chat.to_owned(),
        up_to_ts,
    }
}

/// What the shell needs to fire one message notification. `muted`/`locked`
/// record the suppression inputs at mapping time (always false on emission);
/// QML's `notifyMessage` — which additionally knows the open chat and
/// window focus — re-validates before `sendEvent()`.
pub struct NotificationPayload {
    pub chat: String,
    pub title: String,
    pub body: String,
    pub muted: bool,
    pub locked: bool,
    /// T40: mention-of-me fired this (title carries "Mentioned in …").
    pub is_mention: bool,
    /// T40: per-conversation tag (the chat JID) for grouping popups.
    pub tag: String,
    pub msg_id: String,
    pub sender: String,
    /// T55: honor the sound preference at the shell (low urgency).
    pub sound: bool,
}

/// T55: global notification preferences persisted in `settings_kv`
/// (`notify.enabled|preview|sound|mentions_only|calls` = "1"/"0";
/// absent reads the defaults below).
#[derive(Debug, Clone, PartialEq)]
pub struct NotifyPrefs {
    pub enabled: bool,
    pub preview: bool,
    pub sound: bool,
    pub mentions_only: bool,
    pub calls: bool,
}

impl Default for NotifyPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            preview: true,
            sound: true,
            mentions_only: false,
            calls: true,
        }
    }
}

fn kv_flag(conn: &Connection, key: &str, default: bool) -> bool {
    conn.query_row("SELECT value FROM settings_kv WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .map(|v| v == "1")
    .unwrap_or(default)
}

pub fn notify_prefs(conn: &Connection) -> NotifyPrefs {
    NotifyPrefs {
        enabled: kv_flag(conn, "notify.enabled", true),
        preview: kv_flag(conn, "notify.preview", true),
        sound: kv_flag(conn, "notify.sound", true),
        mentions_only: kv_flag(conn, "notify.mentions_only", false),
        calls: kv_flag(conn, "notify.calls", true),
    }
}

/// Map one inbound message to a notification, or `None` when it must stay
/// silent: own messages never notify; locked chats never fire (the preview
/// would leak past the lock); muted chats fire only on mention, and
/// [`ReceivedMessage`] carries no mention flag, so muted chats stay silent
/// rather than risk noise.
pub fn notification_for_message(
    conn: &Connection,
    msg: &ReceivedMessage,
    now_secs: i64,
) -> Option<NotificationPayload> {
    if msg.from_me {
        return None;
    }
    // T55: global prefs gate before any per-chat work.
    let prefs = notify_prefs(conn);
    if !prefs.enabled {
        return None;
    }
    if prefs.mentions_only && !msg.is_mention {
        return None;
    }
    let (muted, locked) = chats::notify_flags(conn, &msg.chat, now_secs);
    if !should_notify(
        &ChatNotifyState {
            muted,
            open_focused: false,
            locked,
        },
        msg.is_mention,
    ) {
        return None;
    }
    let archived: bool = conn
        .query_row(
            "SELECT archived FROM chats WHERE jid = ?1",
            [&msg.chat],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false);
    let chat_name = names::resolve_display_name(conn, &msg.chat);
    let title = if msg.is_mention && (muted || archived) {
        format!("Mentioned in {chat_name}")
    } else {
        chat_name
    };
    let preview = names::one_line_preview(&msg.body);
    // T55: preview off replaces content with the chat name only.
    let mut body = if !prefs.preview {
        title.clone()
    } else if preview.trim().is_empty() {
        names::media_label(&msg.kind)
            .map(str::to_owned)
            .unwrap_or_else(|| names::UNSUPPORTED_LABEL.to_owned())
    } else {
        preview
    };
    if names::is_group_jid(&msg.chat) {
        body = format!("{}: {body}", names::resolve_sender_name(conn, &msg.sender));
    }
    Some(NotificationPayload {
        chat: msg.chat.clone(),
        title,
        body,
        muted,
        locked,
        is_mention: msg.is_mention,
        tag: msg.chat.clone(),
        msg_id: msg.msg_id.clone(),
        sender: msg.sender.clone(),
        sound: prefs.sound,
    })
}

// notes §E (QML singleton, auto_cxx_name on the block).
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type NotifierBridge = super::NotifierBridgeRust;

        #[qinvokable]
        fn reply(self: Pin<&mut NotifierBridge>, chat_jid: &QString, text: &QString);
        #[qinvokable]
        fn mark_read(self: Pin<&mut NotifierBridge>, chat_jid: &QString);

        /// Fired for every inbound message that survives Rust-side
        /// suppression; QML re-validates open-chat/focus before `sendEvent()`.
        /// Only three args travel: emission itself proves muted/locked/
        /// mention suppression passed, so QML re-checks with false flags.
        /// Verified signal-emit shape against cxx-qt 0.8 codegen
        /// (`cxx-qt-gen/src/generator/rust/signals.rs`: signals are
        /// callable C++ methods on `Pin<&mut Self>`).
        #[qsignal]
        fn message_arrived(
            self: Pin<&mut NotifierBridge>,
            chat_jid: QString,
            title: QString,
            body: QString,
            sound: bool,
        );
    }

    impl cxx_qt::Threading for NotifierBridge {}
}

struct QtSink(CxxQtThread<qobject::NotifierBridge>);

impl EventSink for QtSink {
    fn emit(&self, ev: DomainEvent) -> bool {
        if !matches!(ev, DomainEvent::MessageReceived { .. }) {
            return true;
        }
        self.0.queue(move |o| o.announce(&ev)).is_ok()
    }
}

impl cxx_qt::Initialize for qobject::NotifierBridge {
    fn initialize(self: Pin<&mut Self>) {
        hub().subscribe(Arc::new(QtSink(self.qt_thread())));
    }
}

/// The payload-decidable half of the suppression rules (M-I11): own
/// messages never notify, so `announce` filters on this before opening
/// the database at all — a batch of only own messages costs no DB work.
pub fn notify_candidates(messages: &[ReceivedMessage]) -> Vec<&ReceivedMessage> {
    messages.iter().filter(|m| !m.from_me).collect()
}

#[derive(Default)]
pub struct NotifierBridgeRust {
    /// T40 dedupe of already-announced `(chat, id, sender)` popups.
    seen_notifications: std::collections::HashSet<(String, String, String)>,
    /// Reused handle for the published database (M-I11): configured
    /// from `store::active_db` per announce; same-database announces
    /// ride the shared slot instead of paying `open_p1` per batch.
    db: CachedConn,
}

impl qobject::NotifierBridge {
    fn reply(self: Pin<&mut Self>, chat_jid: &QString, text: &QString) {
        let Some(cmd) = reply_command(&chat_jid.to_string(), &text.to_string(), next_req_id())
        else {
            return;
        };
        send_or_report(hub(), cmd);
    }

    fn mark_read(self: Pin<&mut Self>, chat_jid: &QString) {
        send_or_report(
            hub(),
            mark_read_command(
                &chat_jid.to_string(),
                crate::bridge::chat_list_model::now_secs(),
            ),
        );
    }

    /// Fan inbound messages out to QML: resolve each survivor against the
    /// active database and emit `message_arrived` for the shell's `Notifier`.
    /// Runs on the Qt thread via the hub subscription above.
    fn announce(mut self: Pin<&mut Self>, ev: &DomainEvent) {
        let DomainEvent::MessageReceived { messages } = ev else {
            return;
        };
        // M-I11: payload-decidable suppression first — a batch of only
        // own messages returns before any database work.
        let candidates = notify_candidates(messages);
        if candidates.is_empty() {
            return;
        }
        let Some((db_path, key_hex)) = crate::store::active_db::active_db() else {
            log::warn!("announce: no active database; notification dropped");
            return;
        };
        self.as_mut()
            .rust_mut()
            .db
            .set(&db_path.to_string_lossy(), &key_hex);
        let Some(ptr) = self.as_mut().rust_mut().db.ptr() else {
            log::warn!("announce: cannot open database; notification dropped");
            return;
        };
        // SAFETY: `ptr` is this bridge's cached handle; emitting signals
        // below never calls `db.set`/`db.clear`, and the handle is only
        // used inside this call.
        let conn: &Connection = unsafe { &*ptr };
        let now = crate::bridge::chat_list_model::now_secs();
        for msg in candidates {
            let Some(payload) = notification_for_message(conn, msg, now) else {
                continue;
            };
            if !claim_notification(
                &mut self.as_mut().rust_mut().seen_notifications,
                &payload.chat,
                &payload.msg_id,
                &payload.sender,
            ) {
                continue;
            }
            self.as_mut().message_arrived(
                QString::from(&payload.chat),
                QString::from(&payload.title),
                QString::from(&payload.body),
                payload.sound,
            );
        }
    }
}

/// Chat state relevant to notification suppression.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatNotifyState {
    /// The chat is muted (fires only on mention).
    pub muted: bool,
    /// The chat is open in the focused window.
    pub open_focused: bool,
    /// The chat is locked (content hidden until auth).
    pub locked: bool,
}

/// Whether a message notification may fire for a chat in `state`.
///
/// Suppressed when the chat is open+focused or locked; a locked chat never
/// fires (not even on mention — the preview would leak content past the
/// lock); a muted chat fires only on mention.
/// T40: claim one `(chat, id, sender)` notification; `false` on replay.
pub fn claim_notification(
    seen: &mut std::collections::HashSet<(String, String, String)>,
    chat: &str,
    msg_id: &str,
    sender: &str,
) -> bool {
    seen.insert((chat.to_string(), msg_id.to_string(), sender.to_string()))
}

pub fn should_notify(state: &ChatNotifyState, is_mention: bool) -> bool {
    if state.open_focused || state.locked {
        return false;
    }
    if state.muted && !is_mention {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(muted: bool, open_focused: bool, locked: bool) -> ChatNotifyState {
        ChatNotifyState {
            muted,
            open_focused,
            locked,
        }
    }

    #[test]
    fn notifier_suppression_rules() {
        // Muted chat stays silent …
        assert!(!should_notify(&state(true, false, false), false));
        // … unless the message mentions the user.
        assert!(should_notify(&state(true, false, false), true));
        // Open+focused chat stays silent (already looking at it).
        assert!(!should_notify(&state(false, true, false), false));
        assert!(!should_notify(&state(false, true, false), true));
        // Locked chat never fires: the preview would leak past the lock.
        assert!(!should_notify(&state(false, false, true), false));
        assert!(!should_notify(&state(false, false, true), true));
        // Plain chat fires.
        assert!(should_notify(&state(false, false, false), false));
    }

    /// Pins the inline-reply feature: `Notifier.qml` must wire the
    /// `org.kde.notification` reply action (plan Task 14).
    #[test]
    fn reply_action_present_in_qml() {
        let qml = include_str!("../qml/system/Notifier.qml");
        assert!(
            qml.contains("replyAction"),
            "Notifier.qml must wire the inline-reply action"
        );
    }

    #[test]
    fn reply_builds_send_text_command() {
        let cmd = super::reply_command("peer@s.whatsapp.net", "hello", 7).unwrap();
        assert_eq!(
            cmd,
            crate::backend::messages::Command::SendText {
                req_id: 7,
                chat: "peer@s.whatsapp.net".into(),
                body: "hello".into(),
                quoted_id: None,

                mentioned_jids: Vec::new(),
            }
        );
    }

    #[test]
    fn reply_drops_blank_text() {
        assert!(super::reply_command("peer@s.whatsapp.net", "   ", 7).is_none());
        assert!(super::reply_command("peer@s.whatsapp.net", "", 7).is_none());
    }

    #[test]
    fn mark_read_builds_mark_read_command() {
        let cmd = super::mark_read_command("peer@s.whatsapp.net", 1_700_000_000);
        assert_eq!(
            cmd,
            crate::backend::messages::Command::MarkRead {
                chat: "peer@s.whatsapp.net".into(),
                up_to_ts: 1_700_000_000,
            }
        );
    }

    const NOTIFY_KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn notify_db() -> (tempfile::TempDir, rusqlite::Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), NOTIFY_KEY).unwrap();
        (dir, conn)
    }

    fn dm_chat(conn: &rusqlite::Connection, jid: &str, peer_name: &str) {
        use crate::store::{chats::ChatRow, contacts::ContactRow};
        crate::store::chats::upsert_chat(
            conn,
            &ChatRow {
                jid: jid.into(),
                kind: "dm".into(),
                ..ChatRow::default()
            },
        );
        crate::store::contacts::upsert_contact(
            conn,
            &ContactRow {
                jid: jid.into(),
                saved_name: peer_name.into(),
                ..ContactRow::default()
            },
        );
    }

    fn inbound(chat: &str, body: &str) -> crate::backend::messages::ReceivedMessage {
        crate::backend::messages::ReceivedMessage {
            chat: chat.into(),
            msg_id: "m1".into(),
            sender: chat.into(),
            from_me: false,
            ts: 1_700_000_000,
            kind: "text".into(),
            body: body.into(),
            media_id: None,
            quoted_id: None,
            push_name: String::new(),
            view_once: false,
            is_mention: false,
            content_blob: None,
            op: crate::backend::messages::ReceivedOp::Insert,
        }
    }

    #[test]
    fn notification_fires_with_display_name_and_preview() {
        let (_dir, conn) = notify_db();
        dm_chat(&conn, "peer@s.whatsapp.net", "Alice");
        let payload = super::notification_for_message(
            &conn,
            &inbound("peer@s.whatsapp.net", "hi\nho"),
            1_700_000_001,
        )
        .expect("plain inbound message must notify");
        assert_eq!(payload.chat, "peer@s.whatsapp.net");
        assert_eq!(payload.title, "Alice");
        assert_eq!(payload.body, "hi ho");
        assert!(!payload.muted && !payload.locked);
    }

    #[test]
    fn t55_notify_prefs_gate_preview_and_sound() {
        let (_dir, conn) = notify_db();
        dm_chat(&conn, "peer@s.whatsapp.net", "Alice");
        // Defaults: everything on, mentions not required.
        let prefs = super::notify_prefs(&conn);
        assert!(
            prefs.enabled && prefs.preview && prefs.sound && !prefs.mentions_only && prefs.calls
        );
        let set_kv = |key: &str, value: &str| {
            conn.execute(
                "INSERT INTO settings_kv(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![key, value],
            )
            .unwrap();
        };
        // Master off: nothing fires.
        set_kv("notify.enabled", "0");
        assert!(
            super::notification_for_message(
                &conn,
                &inbound("peer@s.whatsapp.net", "hi"),
                1_700_000_001
            )
            .is_none()
        );
        set_kv("notify.enabled", "1");
        // Mentions-only: plain message silent, mention fires.
        set_kv("notify.mentions_only", "1");
        assert!(
            super::notification_for_message(
                &conn,
                &inbound("peer@s.whatsapp.net", "hi"),
                1_700_000_001
            )
            .is_none()
        );
        let mut mention = inbound("peer@s.whatsapp.net", "hi @me");
        mention.is_mention = true;
        assert!(super::notification_for_message(&conn, &mention, 1_700_000_001).is_some());
        set_kv("notify.mentions_only", "0");
        // Preview off: body carries no message content.
        set_kv("notify.preview", "0");
        let payload = super::notification_for_message(
            &conn,
            &inbound("peer@s.whatsapp.net", "secret body text"),
            1_700_000_001,
        )
        .expect("preview-off still notifies");
        assert_eq!(payload.body, "Alice");
        assert!(payload.sound);
        // Sound off rides the payload for the shell.
        set_kv("notify.preview", "1");
        set_kv("notify.sound", "0");
        let payload = super::notification_for_message(
            &conn,
            &inbound("peer@s.whatsapp.net", "hi"),
            1_700_000_001,
        )
        .expect("sound-off still notifies");
        assert!(!payload.sound);
        assert_eq!(payload.body, "hi");
    }

    #[test]
    fn notification_skips_own_messages() {
        let (_dir, conn) = notify_db();
        dm_chat(&conn, "peer@s.whatsapp.net", "Alice");
        let mut msg = inbound("peer@s.whatsapp.net", "hi");
        msg.from_me = true;
        assert!(super::notification_for_message(&conn, &msg, 1_700_000_001).is_none());
    }

    #[test]
    fn notification_suppressed_when_muted_or_locked() {
        use crate::store::chats::ChatRow;
        let (_dir, conn) = notify_db();
        dm_chat(&conn, "muted@s.whatsapp.net", "Muted");
        conn.execute(
            "UPDATE chats SET muted_until = ?1 WHERE jid = ?2",
            rusqlite::params![9_999_999_999i64, "muted@s.whatsapp.net"],
        )
        .unwrap();
        assert!(
            super::notification_for_message(
                &conn,
                &inbound("muted@s.whatsapp.net", "hi"),
                1_700_000_001,
            )
            .is_none()
        );
        crate::store::chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "locked@s.whatsapp.net".into(),
                locked: true,
                ..ChatRow::default()
            },
        );
        assert!(
            super::notification_for_message(
                &conn,
                &inbound("locked@s.whatsapp.net", "hi"),
                1_700_000_001,
            )
            .is_none()
        );
    }

    #[test]
    fn notification_uses_media_label_without_body() {
        let (_dir, conn) = notify_db();
        dm_chat(&conn, "peer@s.whatsapp.net", "Alice");
        let mut msg = inbound("peer@s.whatsapp.net", "");
        msg.kind = "image".into();
        let payload = super::notification_for_message(&conn, &msg, 1_700_000_001)
            .expect("media message must notify");
        assert_eq!(payload.body, "Photo");
    }

    #[test]
    fn notification_prefixes_group_sender() {
        use crate::store::{chats::ChatRow, contacts::ContactRow};
        let (_dir, conn) = notify_db();
        crate::store::chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "123@g.us".into(),
                kind: "group".into(),
                name: "Family".into(),
                ..ChatRow::default()
            },
        );
        crate::store::contacts::upsert_contact(
            &conn,
            &ContactRow {
                jid: "bob@s.whatsapp.net".into(),
                saved_name: "Bob".into(),
                ..ContactRow::default()
            },
        );
        let mut msg = inbound("123@g.us", "dinner?");
        msg.sender = "bob@s.whatsapp.net".into();
        let payload = super::notification_for_message(&conn, &msg, 1_700_000_001)
            .expect("group message must notify");
        assert_eq!(payload.title, "Family");
        assert_eq!(payload.body, "Bob: dinner?");
    }

    #[test]
    fn announce_candidates_drop_own_messages_before_any_db_work() {
        // M-I11: the payload-decidable suppression (own messages) runs
        // before the database opens; a batch of only own messages needs
        // no connection at all.
        let mut own = inbound("peer@s.whatsapp.net", "mine");
        own.from_me = true;
        let batch = vec![own.clone(), inbound("peer@s.whatsapp.net", "theirs")];
        let got: Vec<&str> = notify_candidates(&batch)
            .iter()
            .map(|m| m.body.as_str())
            .collect();
        assert_eq!(got, ["theirs"]);
        assert!(notify_candidates(&[own]).is_empty());
        assert!(notify_candidates(&[]).is_empty());
    }

    #[test]
    fn ready_page_wires_bridge_signal_to_notifier() {
        let qml = include_str!("../qml/ReadyPage.qml");
        assert!(
            qml.contains("onMessageArrived"),
            "ReadyPage must handle NotifierBridge.messageArrived"
        );
        assert!(
            qml.contains("notifyMessage"),
            "handler must fire Notifier.notifyMessage"
        );
    }
    #[test]
    fn t40_muted_mention_fires_with_mention_title_others_silent() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(
            &dir.path().join("app.db"),
            "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        )
        .unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: "g@g.us".into(),
                kind: "group".into(),
                name: "Group".into(),
                muted_until: i64::MAX,
                ..Default::default()
            },
        );
        let mut mention = inbound("g@g.us", "@me hello");
        mention.is_mention = true;
        let payload =
            notification_for_message(&conn, &mention, 1_700_000_000).expect("muted mention fires");
        assert!(payload.is_mention);
        assert_eq!(payload.title, "Mentioned in Group");
        assert_eq!(payload.tag, "g@g.us");
        let plain = inbound("g@g.us", "hello");
        assert!(
            notification_for_message(&conn, &plain, 1_700_000_000).is_none(),
            "muted without mention stays silent"
        );
    }

    #[test]
    fn t40_replayed_notification_claimed_once() {
        let mut seen: std::collections::HashSet<(String, String, String)> =
            std::collections::HashSet::new();
        assert!(claim_notification(&mut seen, "c@x", "M1", "a@x"));
        assert!(!claim_notification(&mut seen, "c@x", "M1", "a@x"));
        assert!(claim_notification(&mut seen, "c@x", "M1", "b@x"));
    }
}
