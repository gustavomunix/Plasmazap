// SPDX-License-Identifier: GPL-3.0-or-later
//! Outgoing chat actions, both directions (Task 13).
//!
//! Outgoing: `Command` → [`execute`] → the one `LinkDriver::chat_action`
//! call (faked in tests, `WaLink` live over `client.chat_actions()`) →
//! store writer → delta. The phone accepts the mutation first, then the
//! store moves, so an offline tap never pretends the phone knows.
//!
//! Incoming: [`intake`] applies one app-state event to the store,
//! idempotently on re-delivery; the actor re-emits the refresh delta.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use super::history::SharedDb;
use super::{DomainEvent, EventSink, ModelDelta};
use crate::backend::actor::LinkDriver;

/// Mute durations offered by the row menu (seconds).
pub const MUTE_8H_SECS: i64 = 8 * 3600;
pub const MUTE_1W_SECS: i64 = 7 * 24 * 3600;

/// One outgoing app-state chat action. `Mute.until_secs` is an epoch-seconds
/// expiry; `None` mutes indefinitely (the crate's `-1`).
#[derive(Debug, Clone, PartialEq)]
pub enum ChatAction {
    Archive(bool),
    Pin(bool),
    Mute { until_secs: Option<i64> },
    Unmute,
    Lock(bool),
    MarkRead(bool),
    Delete,
    Clear,
}

/// Owned inputs for one action execution (mirrors `send.rs::SendDeps`).
#[derive(Clone)]
pub struct ActionDeps {
    pub db: SharedDb,
    pub link: Arc<dyn LinkDriver>,
    pub sink: Arc<dyn EventSink>,
}

/// What [`intake`] did with an incoming app-state event.
#[derive(Debug, Clone, PartialEq)]
pub enum IncomingResult {
    /// A row moved: refresh it in the list.
    Upserted(String),
    /// The row is gone: the list must drop it (full reload, not an upsert).
    Deleted(String),
    /// No row for the JID (history sync owns row creation): nothing to do.
    Ignored,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Parse `chat` as a JID and canonicalise it against the store (events may
/// carry the `@lid` side). `Err` touches nothing when it is not a JID.
fn canonical_chat(db: &SharedDb, chat: &str) -> Result<String, String> {
    if chat.is_empty() {
        return Err("empty chat JID".to_string());
    }
    chat.parse::<whatsapp_rust::Jid>()
        .map_err(|_| "invalid chat JID".to_string())?;
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    Ok(crate::store::chats::resolve_canonical(&conn, chat))
}

/// Apply one outgoing action: link first, then the store, then the refresh
/// delta. `Err` leaves the store untouched (the phone never saw it, and the
/// app-state echo will converge later).
pub async fn execute(deps: &ActionDeps, chat: &str, action: ChatAction) -> Result<(), String> {
    let canonical = canonical_chat(&deps.db, chat)?;
    deps.link
        .chat_action(canonical.clone(), action.clone())
        .await?;
    let applied = {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        apply_store(&conn, &canonical, &action, now_secs())
    };
    if applied {
        match &action {
            ChatAction::Delete => deps.sink.emit(DomainEvent::ChatDeleted { jid: canonical }),
            _ => deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
                jid: canonical,
            })),
        };
    }
    Ok(())
}

/// Apply one already-executed action to the store (shared by the outgoing
/// path after the link ack and by [`intake`]).
fn apply_store(conn: &Connection, jid: &str, action: &ChatAction, now: i64) -> bool {
    use crate::store::chats;
    match action {
        ChatAction::Archive(archived) => chats::set_archived(conn, jid, *archived),
        ChatAction::Pin(pinned) => chats::set_pinned(conn, jid, *pinned, now),
        ChatAction::Mute { until_secs } => {
            chats::set_muted_until(conn, jid, until_secs.unwrap_or(i64::MAX))
        }
        ChatAction::Unmute => chats::set_muted_until(conn, jid, 0),
        ChatAction::Lock(locked) => chats::set_locked(conn, jid, *locked),
        ChatAction::MarkRead(read) => chats::set_chat_read(conn, jid, *read),
        ChatAction::Delete => chats::delete_chat_row(conn, jid),
        ChatAction::Clear => chats::clear_chat_row(conn, jid, now),
    }
}

/// Stub a chat row for an app-state read/unread mark that arrived before
/// history sync created the row (F1a): without it the later history import
/// would resurrect the unread count the phone already cleared. `last_ts`
/// carries the event time so the re-import guard in
/// [`crate::store::chats::upsert_chat`] recognises the stub as newer than
/// the stale snapshot; `read = false` plants `unread = 1` (at least one
/// unread, never inflated). Garbage JIDs plant nothing. Idempotent: a row
/// that appeared meanwhile (or re-delivery) reports no move.
fn plant_read_stub(conn: &Connection, jid: &str, read: bool, now: i64) -> bool {
    if jid.parse::<whatsapp_rust::Jid>().is_err() {
        return false;
    }
    let jid = crate::store::chats::resolve_canonical(conn, jid);
    let unread = if read { 0 } else { 1 };
    match conn.execute(
        "INSERT INTO chats(jid, unread, last_ts) VALUES (?1, ?2, ?3)
         ON CONFLICT(jid) DO NOTHING",
        rusqlite::params![jid, unread, now],
    ) {
        Ok(n) => n == 1,
        Err(e) => {
            log::warn!("read stub failed: {e}");
            false
        }
    }
}

/// Apply one incoming app-state event to the store. Idempotent: re-delivery
/// converges on the same row state (pin carries the event time so two
/// deliveries agree on one `pinned_ts`).
pub fn intake(conn: &Connection, ev: &DomainEvent, now: i64) -> IncomingResult {
    use crate::store::chats;
    let (jid, moved, deleted) = match ev {
        DomainEvent::PinChanged { jid, pinned, ts } => (
            jid.clone(),
            chats::set_pinned(conn, jid, *pinned, *ts),
            false,
        ),
        DomainEvent::MuteChanged {
            jid, until_secs, ..
        } => (
            jid.clone(),
            chats::set_muted_until(conn, jid, *until_secs),
            false,
        ),
        DomainEvent::ArchiveChanged { jid, archived } => (
            jid.clone(),
            chats::set_archived(conn, jid, *archived),
            false,
        ),
        DomainEvent::LockChanged { jid, locked } => {
            (jid.clone(), chats::set_locked(conn, jid, *locked), false)
        }
        DomainEvent::ChatReadChanged { jid, read } => {
            let moved =
                chats::set_chat_read(conn, jid, *read) || plant_read_stub(conn, jid, *read, now);
            (jid.clone(), moved, false)
        }
        DomainEvent::ChatDeleted { jid } => (jid.clone(), chats::delete_chat_row(conn, jid), true),
        DomainEvent::ChatCleared { jid } => {
            (jid.clone(), chats::clear_chat_row(conn, jid, now), false)
        }
        _ => return IncomingResult::Ignored,
    };
    if !moved {
        return IncomingResult::Ignored;
    }
    if deleted {
        IncomingResult::Deleted(jid)
    } else {
        IncomingResult::Upserted(jid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    use crate::backend::accounts::AccountPaths;
    use crate::backend::messages::PairMode;
    use crate::store::chats::ChatRow;
    use crate::store::messages::{MessageRow, upsert_message};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn open_db() -> (tempfile::TempDir, SharedDb) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, Arc::new(Mutex::new(conn)))
    }

    fn seed_chat(conn: &Connection, jid: &str) {
        crate::store::chats::upsert_chat(
            conn,
            &ChatRow {
                jid: jid.into(),
                kind: "dm".into(),
                unread: 3,
                ..ChatRow::default()
            },
        );
    }

    fn seed_msg(conn: &Connection, chat: &str, id: &str) {
        upsert_message(
            conn,
            &MessageRow {
                chat: chat.to_string(),
                id: id.to_string(),
                sender: chat.to_string(),
                ts: 1,
                ..Default::default()
            },
        );
    }

    fn flag(conn: &Connection, jid: &str, col: &str) -> i64 {
        let sql = format!("SELECT {col} FROM chats WHERE jid = ?1");
        conn.query_row(&sql, [jid], |r| r.get(0)).unwrap()
    }

    #[derive(Default)]
    struct VecSink(Mutex<Vec<DomainEvent>>);

    impl EventSink for VecSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.0.lock().unwrap().push(ev);
            true
        }
    }

    #[derive(Default)]
    struct FakeActions {
        calls: Mutex<Vec<(String, ChatAction)>>,
        fail: Mutex<bool>,
    }

    #[async_trait]
    impl LinkDriver for FakeActions {
        async fn start(
            &self,
            _paths: &AccountPaths,
            _key: &crate::backend::keystore::DbKey,
            _mode: Option<PairMode>,
            _events: mpsc::UnboundedSender<DomainEvent>,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn fetch_history(
            &self,
            _chat: String,
            _oldest_msg_id: String,
            _from_me: bool,
            _ts_ms: i64,
            _count: i32,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn logout(&self) -> Result<(), String> {
            Ok(())
        }
        async fn stop(&self) {}
        async fn chat_action(&self, chat: String, action: ChatAction) -> Result<(), String> {
            self.calls.lock().unwrap().push((chat.clone(), action));
            if *self.fail.lock().unwrap() {
                return Err("link down".to_string());
            }
            Ok(())
        }
    }

    fn deps(db: SharedDb, link: Arc<FakeActions>) -> (ActionDeps, Arc<VecSink>) {
        let sink = Arc::new(VecSink::default());
        (
            ActionDeps {
                db,
                link: link as Arc<dyn LinkDriver>,
                sink: sink.clone() as Arc<dyn EventSink>,
            },
            sink,
        )
    }

    #[tokio::test]
    async fn archive_calls_link_and_store() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        let link = Arc::new(FakeActions::default());
        let (deps, sink) = deps(db.clone(), link.clone());
        execute(&deps, "a@s.whatsapp.net", ChatAction::Archive(true))
            .await
            .unwrap();
        assert_eq!(
            *link.calls.lock().unwrap(),
            [("a@s.whatsapp.net".to_string(), ChatAction::Archive(true))]
        );
        assert_eq!(flag(&db.lock().unwrap(), "a@s.whatsapp.net", "archived"), 1);
        assert!(sink.0.lock().unwrap().iter().any(|ev| matches!(
            ev,
            DomainEvent::Delta(ModelDelta::ChatUpserted { jid }) if jid == "a@s.whatsapp.net"
        )));
    }

    #[tokio::test]
    async fn pin_calls_link_and_store() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        let link = Arc::new(FakeActions::default());
        let (deps, _) = deps(db.clone(), link.clone());
        execute(&deps, "a@s.whatsapp.net", ChatAction::Pin(true))
            .await
            .unwrap();
        assert_eq!(
            *link.calls.lock().unwrap(),
            [("a@s.whatsapp.net".to_string(), ChatAction::Pin(true))]
        );
        assert!(flag(&db.lock().unwrap(), "a@s.whatsapp.net", "pinned_ts") > 0);
        execute(&deps, "a@s.whatsapp.net", ChatAction::Pin(false))
            .await
            .unwrap();
        assert_eq!(
            flag(&db.lock().unwrap(), "a@s.whatsapp.net", "pinned_ts"),
            0
        );
    }

    #[tokio::test]
    async fn mute_until_and_indefinite_and_unmute() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        let link = Arc::new(FakeActions::default());
        let (deps, _) = deps(db.clone(), link.clone());
        execute(
            &deps,
            "a@s.whatsapp.net",
            ChatAction::Mute {
                until_secs: Some(1_800_000_000),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            *link.calls.lock().unwrap(),
            [(
                "a@s.whatsapp.net".to_string(),
                ChatAction::Mute {
                    until_secs: Some(1_800_000_000)
                }
            )]
        );
        assert_eq!(
            flag(&db.lock().unwrap(), "a@s.whatsapp.net", "muted_until"),
            1_800_000_000
        );
        execute(
            &deps,
            "a@s.whatsapp.net",
            ChatAction::Mute { until_secs: None },
        )
        .await
        .unwrap();
        assert_eq!(
            flag(&db.lock().unwrap(), "a@s.whatsapp.net", "muted_until"),
            i64::MAX
        );
        execute(&deps, "a@s.whatsapp.net", ChatAction::Unmute)
            .await
            .unwrap();
        assert_eq!(
            flag(&db.lock().unwrap(), "a@s.whatsapp.net", "muted_until"),
            0
        );
    }

    #[tokio::test]
    async fn lock_and_unlock_call_link_and_store() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        let link = Arc::new(FakeActions::default());
        let (deps, _) = deps(db.clone(), link.clone());
        execute(&deps, "a@s.whatsapp.net", ChatAction::Lock(true))
            .await
            .unwrap();
        assert_eq!(
            *link.calls.lock().unwrap(),
            [("a@s.whatsapp.net".to_string(), ChatAction::Lock(true))]
        );
        assert_eq!(flag(&db.lock().unwrap(), "a@s.whatsapp.net", "locked"), 1);
        execute(&deps, "a@s.whatsapp.net", ChatAction::Lock(false))
            .await
            .unwrap();
        assert_eq!(flag(&db.lock().unwrap(), "a@s.whatsapp.net", "locked"), 0);
    }

    #[tokio::test]
    async fn mark_read_and_unread_call_link_and_store() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        let link = Arc::new(FakeActions::default());
        let (deps, _) = deps(db.clone(), link.clone());
        execute(&deps, "a@s.whatsapp.net", ChatAction::MarkRead(true))
            .await
            .unwrap();
        assert_eq!(
            *link.calls.lock().unwrap(),
            [("a@s.whatsapp.net".to_string(), ChatAction::MarkRead(true))]
        );
        assert_eq!(flag(&db.lock().unwrap(), "a@s.whatsapp.net", "unread"), 0);
        execute(&deps, "a@s.whatsapp.net", ChatAction::MarkRead(false))
            .await
            .unwrap();
        // V9: mark-unread sets the flag, not the counter.
        assert_eq!(flag(&db.lock().unwrap(), "a@s.whatsapp.net", "unread"), 0);
        assert_eq!(
            flag(&db.lock().unwrap(), "a@s.whatsapp.net", "unread_marked"),
            1
        );
    }

    #[tokio::test]
    async fn delete_calls_link_removes_row_and_emits_deleted() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        seed_msg(&db.lock().unwrap(), "a@s.whatsapp.net", "m1");
        let link = Arc::new(FakeActions::default());
        let (deps, sink) = deps(db.clone(), link.clone());
        execute(&deps, "a@s.whatsapp.net", ChatAction::Delete)
            .await
            .unwrap();
        assert_eq!(
            *link.calls.lock().unwrap(),
            [("a@s.whatsapp.net".to_string(), ChatAction::Delete)]
        );
        let chats: i64 = db
            .lock()
            .unwrap()
            .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chats, 0);
        assert!(sink.0.lock().unwrap().iter().any(|ev| matches!(
            ev,
            DomainEvent::ChatDeleted { jid } if jid == "a@s.whatsapp.net"
        )));
    }

    #[tokio::test]
    async fn clear_calls_link_keeps_row_and_drops_messages() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        seed_msg(&db.lock().unwrap(), "a@s.whatsapp.net", "m1");
        let link = Arc::new(FakeActions::default());
        let (deps, sink) = deps(db.clone(), link.clone());
        execute(&deps, "a@s.whatsapp.net", ChatAction::Clear)
            .await
            .unwrap();
        assert_eq!(
            *link.calls.lock().unwrap(),
            [("a@s.whatsapp.net".to_string(), ChatAction::Clear)]
        );
        let (chats, msgs): (i64, i64) = {
            let conn = db.lock().unwrap();
            (
                conn.query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
                    .unwrap(),
                conn.query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
                    .unwrap(),
            )
        };
        assert_eq!((chats, msgs), (1, 0));
        assert!(sink.0.lock().unwrap().iter().any(|ev| matches!(
            ev,
            DomainEvent::Delta(ModelDelta::ChatUpserted { jid }) if jid == "a@s.whatsapp.net"
        )));
    }

    #[tokio::test]
    async fn link_failure_leaves_store_untouched() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        let link = Arc::new(FakeActions {
            fail: Mutex::new(true),
            ..Default::default()
        });
        let (deps, sink) = deps(db.clone(), link);
        assert!(
            execute(&deps, "a@s.whatsapp.net", ChatAction::Archive(true))
                .await
                .is_err()
        );
        assert_eq!(flag(&db.lock().unwrap(), "a@s.whatsapp.net", "archived"), 0);
        assert!(sink.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn invalid_jid_touches_nothing() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        let link = Arc::new(FakeActions::default());
        let (deps, sink) = deps(db.clone(), link.clone());
        assert!(
            execute(&deps, "not a jid", ChatAction::Archive(true))
                .await
                .is_err()
        );
        assert!(link.calls.lock().unwrap().is_empty());
        assert!(sink.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn incoming_events_apply_idempotently() {
        let (_dir, db) = open_db();
        seed_chat(&db.lock().unwrap(), "a@s.whatsapp.net");
        seed_msg(&db.lock().unwrap(), "a@s.whatsapp.net", "m1");
        let conn = db.lock().unwrap();
        let cases: Vec<(DomainEvent, &str, i64)> = vec![
            (
                DomainEvent::PinChanged {
                    jid: "a@s.whatsapp.net".into(),
                    pinned: true,
                    ts: 100,
                },
                "pinned_ts",
                100,
            ),
            (
                DomainEvent::MuteChanged {
                    jid: "a@s.whatsapp.net".into(),
                    muted: true,
                    until_secs: 200,
                },
                "muted_until",
                200,
            ),
            (
                DomainEvent::ArchiveChanged {
                    jid: "a@s.whatsapp.net".into(),
                    archived: true,
                },
                "archived",
                1,
            ),
            (
                DomainEvent::LockChanged {
                    jid: "a@s.whatsapp.net".into(),
                    locked: true,
                },
                "locked",
                1,
            ),
        ];
        for (ev, col, want) in &cases {
            assert!(matches!(intake(&conn, ev, 0), IncomingResult::Upserted(_)));
            assert_eq!(flag(&conn, "a@s.whatsapp.net", col), *want);
            // Re-delivery converges on the same row state.
            assert!(matches!(intake(&conn, ev, 0), IncomingResult::Upserted(_)));
            assert_eq!(flag(&conn, "a@s.whatsapp.net", col), *want);
        }
        assert!(matches!(
            intake(
                &conn,
                &DomainEvent::ChatReadChanged {
                    jid: "a@s.whatsapp.net".into(),
                    read: true
                },
                0
            ),
            IncomingResult::Upserted(_)
        ));
        assert_eq!(flag(&conn, "a@s.whatsapp.net", "unread"), 0);
        // Clear drops the message but keeps converging on the same row.
        assert!(matches!(
            intake(
                &conn,
                &DomainEvent::ChatCleared {
                    jid: "a@s.whatsapp.net".into()
                },
                300
            ),
            IncomingResult::Upserted(_)
        ));
        let msgs: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(msgs, 0);
        assert!(matches!(
            intake(
                &conn,
                &DomainEvent::ChatCleared {
                    jid: "a@s.whatsapp.net".into()
                },
                300
            ),
            IncomingResult::Upserted(_)
        ));
        // Delete removes the row; re-delivery is a no-op.
        assert!(matches!(
            intake(
                &conn,
                &DomainEvent::ChatDeleted {
                    jid: "a@s.whatsapp.net".into()
                },
                0
            ),
            IncomingResult::Deleted(_)
        ));
        assert!(matches!(
            intake(
                &conn,
                &DomainEvent::ChatDeleted {
                    jid: "a@s.whatsapp.net".into()
                },
                0
            ),
            IncomingResult::Ignored
        ));
        // Unknown JIDs never plant rows.
        assert!(matches!(
            intake(
                &conn,
                &DomainEvent::ArchiveChanged {
                    jid: "ghost@s.whatsapp.net".into(),
                    archived: true
                },
                0
            ),
            IncomingResult::Ignored
        ));
    }

    #[test]
    fn read_event_before_row_creates_stub_zero_unread() {
        let (_dir, db) = open_db();
        let conn = db.lock().unwrap();
        // An app-state "mark read" that arrives before history sync created
        // the row must plant a zero-unread stub (not stay lost): the later
        // history import then cannot resurrect the count.
        let ev = DomainEvent::ChatReadChanged {
            jid: "c@s.whatsapp.net".into(),
            read: true,
        };
        assert!(matches!(
            intake(&conn, &ev, 500),
            IncomingResult::Upserted(_)
        ));
        let (unread, last_ts): (i64, i64) = conn
            .query_row(
                "SELECT unread, last_ts FROM chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((unread, last_ts), (0, 500));
        // Re-delivery converges on the same zeroed state.
        assert!(matches!(
            intake(&conn, &ev, 500),
            IncomingResult::Upserted(_)
        ));
        // The later history import keeps the cleared counter: the stub
        // watermark (500) is newer than the stale snapshot (100).
        crate::store::chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "c@s.whatsapp.net".into(),
                last_ts: 100,
                unread: 4,
                ..ChatRow::default()
            },
        );
        let unread: i64 = conn
            .query_row(
                "SELECT unread FROM chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 0);
        // `read = false` before the row plants "at least one unread".
        let ev = DomainEvent::ChatReadChanged {
            jid: "d@s.whatsapp.net".into(),
            read: false,
        };
        assert!(matches!(
            intake(&conn, &ev, 500),
            IncomingResult::Upserted(_)
        ));
        let unread: i64 = conn
            .query_row(
                "SELECT unread FROM chats WHERE jid = 'd@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 1);
        // Garbage JIDs still plant nothing.
        assert!(matches!(
            intake(
                &conn,
                &DomainEvent::ChatReadChanged {
                    jid: "not a jid".into(),
                    read: true,
                },
                500
            ),
            IncomingResult::Ignored
        ));
    }

    #[test]
    fn mute_menu_durations_cover_8h_week_and_indefinite() {
        assert_eq!(MUTE_8H_SECS, 8 * 3600);
        assert_eq!(MUTE_1W_SECS, 7 * 24 * 3600);
    }

    #[test]
    fn unrelated_events_intake_to_ignored() {
        let (_dir, db) = open_db();
        let conn = db.lock().unwrap();
        assert_eq!(
            intake(&conn, &DomainEvent::Connected, 0),
            IncomingResult::Ignored
        );
    }
}
