// SPDX-License-Identifier: GPL-3.0-or-later
//! Local scheduled messages backend (Task 33, P5b-1 slice).
//!
//! The pinned whatsapp-rust v0.8.0 has no scheduled facade and no
//! `Scheduled*` events, so WhatsApp-protocol scheduling is out: this
//! module schedules locally in `scheduled_local` and sends from this
//! device at due time through the ordinary send path
//! (`super::send::send_text`). Documented divergence from macOS
//! (server-side there): if the app is closed at due time the message
//! sends on next launch (the actor's first sweep tick), and
//! cancel/pending lists are local-only. Bodies are never logged.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, DomainEvent, ErrorCode, ModelDelta, next_req_id};
use crate::store::scheduled::{ScheduledRow, due_rows, get_scheduled};

/// Wall-clock now in epoch milliseconds.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Process-local sequence folded into scheduled row ids.
static SCHEDULE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Row id for a `ScheduleMessage` command. `next_req_id` restarts at 1
/// every process, so the id must not derive from it alone (review r0):
/// a pending row from a previous session would collide and the store
/// upsert would silently clobber it. Wall-clock nanos + a process
/// sequence + the req id keep ids unique across restarts.
pub fn schedule_id(req_id: u64) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCHEDULE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("scheduled-{nanos:x}-{req_id}-{seq}")
}

/// Persist one locally scheduled message. Validates the chat parses as
/// a JID and the body/due are usable; the row lands pending (`done = 0`)
/// under `schedule_id(req_id)` and the chat refreshes off
/// `ScheduledChanged`. The phone is never contacted here (local-only
/// scheduling; see the module docs). Bodies are never logged.
pub async fn schedule_message(
    db: &SharedDb,
    req_id: u64,
    chat: &str,
    body: &str,
    quoted_id: Option<String>,
    due_ts_ms: i64,
) -> Result<Option<ModelDelta>, ErrorCode> {
    if chat.parse::<whatsapp_rust::Jid>().is_err() || body.trim().is_empty() || due_ts_ms <= 0 {
        return Err(ErrorCode::Internal);
    }
    let row = ScheduledRow {
        id: schedule_id(req_id),
        chat: chat.to_string(),
        body: body.to_string(),
        quoted_id: quoted_id.filter(|q| !q.is_empty()),
        due_ts_ms,
        done: false,
    };
    let (canonical, inserted) = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        let canonical = crate::store::chats::resolve_canonical(&conn, &row.chat);
        let inserted = crate::store::scheduled::insert_scheduled(&conn, &row);
        (canonical, inserted)
    };
    if !inserted {
        return Err(ErrorCode::Storage);
    }
    Ok(Some(ModelDelta::ScheduledChanged { chat: canonical }))
}

/// Cancel one pending scheduled message (local delete; idempotent —
/// unknown or already-done ids report no delta, never an error).
pub async fn cancel_scheduled(db: &SharedDb, id: &str) -> Result<Option<ModelDelta>, ErrorCode> {
    if id.is_empty() {
        return Err(ErrorCode::Internal);
    }
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    let chat = get_scheduled(&conn, id).map(|r| r.chat);
    let deleted = crate::store::scheduled::delete_pending(&conn, id);
    Ok(match (deleted, chat) {
        (true, Some(chat)) => Some(ModelDelta::ScheduledChanged { chat }),
        _ => None,
    })
}

/// Handle one scheduled command (`ScheduleMessage`, `CancelScheduled`).
/// Async for symmetry with the other wave-4 handlers (no link call is
/// made: scheduling is local-only, so `_link` is accepted and ignored).
pub async fn handle_command(
    cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    let Some(db) = store else {
        return Err(ErrorCode::Storage);
    };
    match cmd {
        Command::ScheduleMessage {
            req_id,
            chat,
            body,
            quoted_id,
            due_ts_ms,
        } => schedule_message(db, req_id, &chat, &body, quoted_id, due_ts_ms).await,
        Command::CancelScheduled { id } => cancel_scheduled(db, &id).await,
        _ => Err(ErrorCode::Unsupported),
    }
}

/// One sweep pass (the actor loop tick calls this, first tick immediate
/// so overdue rows send on launch): every pending row due at `now_ms`
/// goes through the ordinary send path (`send_text` with a fresh req
/// id). M-I6 (F5a): a row is marked done only when the send succeeds;
/// an offline/refused send leaves the scheduled row pending so the next
/// tick retries it (the failed timeline row stays retryable there too).
/// Each sent chat reports `ScheduledChanged`. Returns the affected
/// chats, due-ordered, deduped.
pub async fn run_due_sweep(
    db: &SharedDb,
    deps: &super::send::SendDeps,
    now_ms: i64,
) -> Vec<String> {
    let due: Vec<ScheduledRow> = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        due_rows(&conn, now_ms)
    };
    let mut changed: Vec<String> = Vec::new();
    for row in due {
        let sent = super::send::send_text(
            deps,
            next_req_id(),
            &row.chat,
            &row.body,
            row.quoted_id.as_deref(),
            &[],
        )
        .await;
        if sent.is_err() {
            continue;
        }
        {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            crate::store::scheduled::mark_done(&conn, &row.id);
        }
        if !changed.contains(&row.chat) {
            changed.push(row.chat.clone());
        }
    }
    for chat in &changed {
        deps.sink
            .emit(DomainEvent::Delta(ModelDelta::ScheduledChanged {
                chat: chat.clone(),
            }));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::accounts::AccountPaths;
    use crate::backend::keystore::DbKey;
    use crate::backend::messages::{DomainEvent, EventSink, PairMode};
    use crate::backend::send::{SendDeps, SendError, SendLink};
    use crate::store::scheduled::{ScheduledRow, insert_scheduled, list_pending};
    use async_trait::async_trait;
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::sync::mpsc;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const CHAT: &str = "5511000000000@s.whatsapp.net";

    fn open_db() -> (tempfile::TempDir, SharedDb) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        conn.execute("INSERT INTO chats(jid) VALUES (?1)", [CHAT])
            .unwrap();
        (dir, Arc::new(Mutex::new(conn)))
    }

    #[derive(Default)]
    struct FakeSendLink {
        calls: Mutex<Vec<(String, String, Option<String>)>>,
        fail: std::sync::atomic::AtomicBool,
    }

    #[async_trait]
    impl SendLink for FakeSendLink {
        async fn send_text_message(
            &self,
            chat: &str,
            body: String,
            quote: Option<crate::backend::send::QuoteInfo>,
        ) -> Result<String, SendError> {
            if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(SendError::Link("offline".to_string()));
            }
            let mut calls = self.calls.lock().unwrap();
            calls.push((chat.to_string(), body, quote.map(|q| q.stanza_id)));
            Ok(format!("srv-{}", calls.len()))
        }

        async fn send_media_message(
            &self,
            _chat: &str,
            _kind: &str,
            _mime: &str,
            _caption: String,
            _quote: Option<crate::backend::send::QuoteInfo>,
            _view_once: bool,
            _uploaded: &crate::backend::media::UploadedMedia,
        ) -> Result<String, SendError> {
            Err(SendError::Link("media sends not faked here".to_string()))
        }

        async fn send_read_receipt(
            &self,
            _chat: &str,
            _message_ids: Vec<(String, String)>,
        ) -> Result<(), SendError> {
            Ok(())
        }

        async fn subscribe_presence(&self, _chat: &str) -> Result<(), SendError> {
            Ok(())
        }

        async fn set_typing(&self, _chat: &str, _typing: bool) -> Result<(), SendError> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeSink {
        events: Mutex<Vec<DomainEvent>>,
    }

    impl EventSink for FakeSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.events.lock().unwrap().push(ev);
            true
        }
    }

    struct FakeLink;

    #[async_trait]
    impl LinkDriver for FakeLink {
        async fn start(
            &self,
            _paths: &AccountPaths,
            _key: &DbKey,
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
    }

    fn deps(db: &SharedDb, link: &Arc<FakeSendLink>, sink: &Arc<FakeSink>) -> SendDeps {
        let link: Arc<dyn SendLink> = link.clone();
        let sink: Arc<dyn EventSink> = sink.clone();
        SendDeps {
            db: db.clone(),
            link,
            sink,
            own_id: "5511999999999@s.whatsapp.net".to_string(),
        }
    }

    async fn handle(cmd: Command, db: &SharedDb) -> Result<Option<ModelDelta>, ErrorCode> {
        let link: Arc<dyn LinkDriver> = Arc::new(FakeLink);
        let store = Some(db.clone());
        handle_command(cmd, &link, &store).await
    }

    fn schedule_cmd(req_id: u64, due_ts_ms: i64) -> Command {
        Command::ScheduleMessage {
            req_id,
            chat: CHAT.to_string(),
            body: "later".to_string(),
            quoted_id: Some("q1".to_string()),
            due_ts_ms,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn scheduled_fires_when_due() {
        let (_dir, db) = open_db();
        let link = Arc::new(FakeSendLink::default());
        let sink = Arc::new(FakeSink::default());
        let wall = now_ms();
        let due = wall + 60_000;
        let out = handle(schedule_cmd(7, due), &db).await;
        assert_eq!(
            out,
            Ok(Some(ModelDelta::ScheduledChanged {
                chat: CHAT.to_string()
            }))
        );
        let scheduled_id = {
            let conn = db.lock().unwrap();
            let pending = list_pending(&conn, None);
            assert_eq!(pending.len(), 1);
            assert!(pending[0].id.starts_with("scheduled-"));
            assert_eq!(pending[0].due_ts_ms, due);
            pending[0].id.clone()
        };
        // Mirror the actor loop tick: a 1 s interval whose `now` tracks
        // tokio time (paused here, so wall time alone would never pass).
        let driver_db = db.clone();
        let driver_deps = deps(&db, &link, &sink);
        let driver = tokio::spawn(async move {
            let start = tokio::time::Instant::now();
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                let now = wall + start.elapsed().as_millis() as i64;
                run_due_sweep(&driver_db, &driver_deps, now).await;
                tick.tick().await;
            }
        });
        for _ in 0..70 {
            if link.calls.lock().unwrap().len() == 1 {
                break;
            }
            tokio::time::advance(Duration::from_secs(1)).await;
        }
        assert_eq!(
            *link.calls.lock().unwrap(),
            [(
                CHAT.to_string(),
                "later".to_string(),
                Some("q1".to_string())
            )],
            "send path invoked once at due time"
        );
        // Further time passes: the done row never sends twice.
        tokio::time::advance(Duration::from_secs(120)).await;
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert_eq!(link.calls.lock().unwrap().len(), 1);
        driver.abort();
        let conn = db.lock().unwrap();
        assert!(list_pending(&conn, None).is_empty());
        assert!(
            crate::store::scheduled::get_scheduled(&conn, &scheduled_id)
                .unwrap()
                .done
        );
        assert!(
            sink.events.lock().unwrap().iter().any(|ev| matches!(
                ev,
                DomainEvent::Delta(ModelDelta::ScheduledChanged { chat }) if chat == CHAT
            )),
            "sweep reports ScheduledChanged"
        );
    }

    #[tokio::test]
    async fn scheduled_cancel_prevents_send() {
        let (_dir, db) = open_db();
        let link = Arc::new(FakeSendLink::default());
        let sink = Arc::new(FakeSink::default());
        let deps = deps(&db, &link, &sink);
        let wall = now_ms();
        handle(schedule_cmd(9, wall + 1000), &db).await.unwrap();
        let scheduled_id = list_pending(&db.lock().unwrap(), None)[0].id.clone();
        let out = handle(
            Command::CancelScheduled {
                id: scheduled_id.clone(),
            },
            &db,
        )
        .await;
        assert_eq!(
            out,
            Ok(Some(ModelDelta::ScheduledChanged {
                chat: CHAT.to_string()
            }))
        );
        // Cancelling again (or an unknown id) is an idempotent no-op.
        let out = handle(
            Command::CancelScheduled {
                id: scheduled_id.clone(),
            },
            &db,
        )
        .await;
        assert_eq!(out, Ok(None));
        // Past due now, but the row is gone: nothing sends.
        let changed = run_due_sweep(&db, &deps, wall + 10_000).await;
        assert!(changed.is_empty());
        assert!(link.calls.lock().unwrap().is_empty());
        let conn = db.lock().unwrap();
        assert!(list_pending(&conn, None).is_empty());
        assert!(crate::store::scheduled::get_scheduled(&conn, &scheduled_id).is_none());
    }

    #[tokio::test]
    async fn scheduled_overdue_sends_on_launch() {
        let (_dir, db) = open_db();
        let link = Arc::new(FakeSendLink::default());
        let sink = Arc::new(FakeSink::default());
        let deps = deps(&db, &link, &sink);
        // Row written before a previous exit, due while the app was closed.
        {
            let conn = db.lock().unwrap();
            insert_scheduled(
                &conn,
                &ScheduledRow {
                    id: "scheduled-old".to_string(),
                    chat: CHAT.to_string(),
                    body: "while away".to_string(),
                    quoted_id: None,
                    due_ts_ms: now_ms() - 5000,
                    done: false,
                },
            );
        }
        // First sweep pass after launch sends it, exactly once.
        let changed = run_due_sweep(&db, &deps, now_ms()).await;
        assert_eq!(changed, [CHAT.to_string()]);
        assert_eq!(
            *link.calls.lock().unwrap(),
            [(CHAT.to_string(), "while away".to_string(), None)]
        );
        let changed = run_due_sweep(&db, &deps, now_ms()).await;
        assert!(changed.is_empty());
        assert_eq!(link.calls.lock().unwrap().len(), 1);
        let conn = db.lock().unwrap();
        assert!(list_pending(&conn, None).is_empty());
    }

    /// M-I6 (F5a): an offline sweep must not consume the scheduled row —
    /// it stays pending and the next tick (link back) sends it exactly
    /// once.
    #[tokio::test]
    async fn scheduled_offline_sweep_leaves_row_pending_until_link_back() {
        let (_dir, db) = open_db();
        let link = Arc::new(FakeSendLink::default());
        let sink = Arc::new(FakeSink::default());
        let deps = deps(&db, &link, &sink);
        {
            let conn = db.lock().unwrap();
            insert_scheduled(
                &conn,
                &ScheduledRow {
                    id: "scheduled-offline".to_string(),
                    chat: CHAT.to_string(),
                    body: "retry me".to_string(),
                    quoted_id: None,
                    due_ts_ms: now_ms() - 1000,
                    done: false,
                },
            );
        }
        link.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        let changed = run_due_sweep(&db, &deps, now_ms()).await;
        assert!(changed.is_empty(), "offline sweep reports no sent chat");
        assert!(
            link.calls.lock().unwrap().is_empty(),
            "offline link accepts nothing"
        );
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                list_pending(&conn, None).len(),
                1,
                "row stays pending while offline"
            );
        }
        link.fail.store(false, std::sync::atomic::Ordering::SeqCst);
        let changed = run_due_sweep(&db, &deps, now_ms()).await;
        assert_eq!(changed, [CHAT.to_string()]);
        assert_eq!(
            *link.calls.lock().unwrap(),
            [(CHAT.to_string(), "retry me".to_string(), None)]
        );
        let conn = db.lock().unwrap();
        assert!(list_pending(&conn, None).is_empty(), "sent exactly once");
    }

    /// Review r0 (Important): `next_req_id` restarts at 1 every process,
    /// so an id derived from it alone collides across restarts and the
    /// store upsert silently clobbers a still-pending row from the
    /// previous session. Reusing req_id 1 must produce two distinct
    /// pending rows (and cancelling one leaves the other intact).
    #[tokio::test]
    async fn scheduled_ids_do_not_collide_across_restarts() {
        let (_dir, db) = open_db();
        let wall = now_ms();
        for body in ["first", "second"] {
            handle(
                Command::ScheduleMessage {
                    req_id: 1,
                    chat: CHAT.to_string(),
                    body: body.to_string(),
                    quoted_id: None,
                    due_ts_ms: wall + 60_000,
                },
                &db,
            )
            .await
            .unwrap();
        }
        let (first_id, bodies) = {
            let conn = db.lock().unwrap();
            let pending = list_pending(&conn, None);
            assert_eq!(pending.len(), 2, "reused req_id must not clobber");
            assert_ne!(pending[0].id, pending[1].id);
            let mut bodies: Vec<String> = pending.iter().map(|r| r.body.clone()).collect();
            bodies.sort_unstable();
            (pending[0].id.clone(), bodies)
        };
        assert_eq!(bodies, ["first".to_string(), "second".to_string()]);
        handle(
            Command::CancelScheduled {
                id: first_id.clone(),
            },
            &db,
        )
        .await
        .unwrap();
        let conn = db.lock().unwrap();
        let pending = list_pending(&conn, None);
        assert_eq!(pending.len(), 1);
        assert_ne!(pending[0].id, first_id);
    }

    /// Review r0 (Minor): a failed persist must surface as an explicit
    /// `Storage` error instead of a false `ScheduledChanged` ack.
    #[tokio::test]
    async fn scheduled_persist_failure_surfaces_storage_error() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            conn.execute("DROP TABLE scheduled_local", []).unwrap();
        }
        let out = handle(schedule_cmd(3, now_ms() + 1000), &db).await;
        assert_eq!(out, Err(ErrorCode::Storage));
    }
}
