// SPDX-License-Identifier: GPL-3.0-or-later
//! Durability hooks + idempotent history intake (Task 5).
//!
//! [`IntakeHooks`] is the single shared hook instance behind every crate
//! hook: inbound batches commit through `app.db` here, so a crash between
//! receipt and persist cannot lose a message the receipt already covered.
//! `Err` withholds the receipt (at-least-once redelivery). Group and
//! history-sync hooks admit-and-log in v1: no durable outbox table exists in
//! the L1a schema, so the typed `GroupUpdate`/history events carry the
//! materialization and these hooks only gate the crate's ACK path. The actor
//! handlers stay read-only/notify and idempotent.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rusqlite::Connection;
use whatsapp_rust::client::Client;
use whatsapp_rust::types::events::InboundMessage;
use whatsapp_rust::{
    GroupNotificationDurabilityHook, HistorySyncAdmission, HistorySyncCaptureHook, HistorySyncDecision,
    HistorySyncDurabilityHook, HistorySyncKey, HistorySyncMetadata, InboundDurabilityHook,
    OwnedNodeRef,
};

use super::{DomainEvent, EventSink, ModelDelta, ReceiptMark, ReceivedMessage};
use super::translate::inbound_to_row;
use crate::store::messages::{MessageRow, set_receipt, upsert_message};

/// Shareable `app.db` handle for the hooks and the actor intake.
pub type SharedDb = Arc<Mutex<Connection>>;

/// Intake chunk size: one `app.db` transaction, one model delta and one
/// progress event per chunk.
pub const INTAKE_CHUNK: usize = 500;

/// Single hook instance shared by every durability/capture/admission hook.
pub struct IntakeHooks {
    db: tokio::sync::Mutex<Option<SharedDb>>,
}

impl IntakeHooks {
    pub fn new() -> Self {
        Self { db: tokio::sync::Mutex::new(None) }
    }

    /// Attach `app.db`; until then [`IntakeHooks::persist`] reports not
    /// durable so the crate withholds receipts.
    pub async fn set_db(&self, db: SharedDb) {
        *self.db.lock().await = Some(db);
    }

    /// Persist one durable batch, all-or-nothing in slice order.
    /// `Err` while no database is attached, or when a row is neither a
    /// duplicate of an already-committed row nor persisted.
    /// The `Result<(), ()>` shape is the Task 5 hook contract: the hook maps
    /// it to a boxed crate error, so no richer error crosses this boundary.
    #[allow(clippy::result_unit_err)]
    pub fn persist_batch(conn: &Connection, batch: &[InboundMessage]) -> Result<(), ()> {
        conn.execute_batch("BEGIN IMMEDIATE").map_err(|_| ())?;
        let mut failed = false;
        for m in batch {
            let row = inbound_to_row(m);
            if !upsert_message(conn, &row) && !message_exists(conn, &row) {
                failed = true;
                break;
            }
        }
        if failed {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(());
        }
        conn.execute_batch("COMMIT").map_err(|_| ())
    }

    /// Hook entry point: `Err` means "not durable, redeliver".
    /// Same contract shape as [`IntakeHooks::persist_batch`].
    #[allow(clippy::result_unit_err)]
    pub async fn persist(&self, batch: &[InboundMessage]) -> Result<(), ()> {
        let db = self.db.lock().await.clone();
        let Some(db) = db else { return Err(()) };
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        Self::persist_batch(&conn, batch)
    }
}

impl Default for IntakeHooks {
    fn default() -> Self {
        Self::new()
    }
}

fn message_exists(conn: &Connection, row: &MessageRow) -> bool {
    // Mirror `upsert_message`: rows persist under the canonical JID, so the
    // exists-check must canonicalise too, or a redelivered batch for an
    // aliased (LID/PN) chat misses and withholds receipts forever.
    let chat = crate::store::chats::resolve_canonical(conn, &row.chat);
    let sender = crate::store::chats::resolve_canonical(conn, &row.sender);
    conn.query_row(
        "SELECT 1 FROM messages WHERE chat = ?1 AND id = ?2 AND from_me = ?3 AND sender = ?4",
        rusqlite::params![chat, row.id, row.from_me, sender],
        |_| Ok(()),
    )
    .is_ok()
}

/// Convert an intake payload back to a store row.
pub fn received_to_row(m: &ReceivedMessage) -> MessageRow {
    MessageRow {
        chat: m.chat.clone(),
        id: m.msg_id.clone(),
        sender: m.sender.clone(),
        from_me: m.from_me,
        ts: m.ts,
        server_ts: m.ts,
        kind: m.kind.clone(),
        body: m.body.clone(),
        media_id: m.media_id.clone(),
        status: if m.from_me { "sent".to_string() } else { "delivered".to_string() },
        ..MessageRow::default()
    }
}

/// Idempotent receipt intake.
pub fn persist_receipts(conn: &Connection, marks: &[ReceiptMark]) {
    for m in marks {
        set_receipt(conn, &m.chat, &m.msg_id, &m.participant, &m.kind, m.ts);
    }
}

/// Idempotent history intake: chunks `rows` into [`INTAKE_CHUNK`]-row
/// transactions, emitting one `ModelDelta::MessagesInserted` plus one
/// `SyncProgress{done, total}` per chunk. Returns newly inserted rows, so a
/// replayed batch inserts 0.
pub fn ingest_batch(
    conn: &Connection,
    sink: &dyn EventSink,
    chat: &str,
    rows: &[MessageRow],
    total: u64,
) -> usize {
    let mut inserted = 0usize;
    let mut done = 0u64;
    for chunk in rows.chunks(INTAKE_CHUNK) {
        if conn.execute_batch("BEGIN IMMEDIATE").is_err() {
            break;
        }
        for row in chunk {
            if upsert_message(conn, row) {
                inserted += 1;
            }
        }
        if conn.execute_batch("COMMIT").is_err() {
            break;
        }
        done += chunk.len() as u64;
        sink.emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
            chat: chat.to_string(),
            rows: chunk.len(),
        }));
        sink.emit(DomainEvent::SyncProgress { done, total });
    }
    inserted
}

#[async_trait]
impl InboundDurabilityHook for IntakeHooks {
    async fn on_messages(
        &self,
        _client: Arc<Client>,
        batch: &[InboundMessage],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.persist(batch).await.map_err(|()| "app.db persist failed; receipt withheld".into())
    }
}

#[async_trait]
impl GroupNotificationDurabilityHook for IntakeHooks {
    async fn on_notification(
        &self,
        _node: Arc<OwnedNodeRef>,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // v1 admits: group notifications materialize from the typed
        // `GroupUpdate` events, not from raw nodes; the L1a schema has no
        // durable outbox table to commit a node into.
        Ok(())
    }
}

#[async_trait]
impl HistorySyncDurabilityHook for IntakeHooks {
    async fn on_notification(
        &self,
        _key: &HistorySyncKey,
        _metadata: &HistorySyncMetadata<'_>,
        _notification: &[u8],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // v1 admits: chunk bytes are captured by
        // `HistorySyncCaptureHook::on_history_sync`; full history decode
        // lands with the history import.
        Ok(())
    }

    async fn on_compressed_chunk(
        &self,
        _key: &HistorySyncKey,
        _metadata: &HistorySyncMetadata<'_>,
        _compressed: &[u8],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        Ok(())
    }
}

#[async_trait]
impl HistorySyncCaptureHook for IntakeHooks {
    async fn on_history_sync(
        &self,
        _client: Arc<Client>,
        _message_id: &str,
        _sync_type: Option<whatsapp_rust::waproto::whatsapp::message::HistorySyncType>,
        _compressed: &[u8],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // v1 admits: capture persistence lands with the history import; the
        // admission keeps the crate's `hist_sync` receipt path enabled.
        Ok(())
    }
}

impl HistorySyncAdmission for IntakeHooks {
    fn decide(&self, _metadata: &HistorySyncMetadata<'_>) -> HistorySyncDecision {
        HistorySyncDecision::Accept
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc as StdArc;
    use whatsapp_rust::types::message::{MessageInfo, MessageSource};
    use whatsapp_rust::Timestamp;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const TS: i64 = 1_700_000_000;

    fn test_db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, conn)
    }

    fn inbound(chat: &str, id: &str, body: &str) -> InboundMessage {
        let mut msg = whatsapp_rust::waproto::whatsapp::Message::default();
        msg.conversation = Some(body.to_string());
        let info = MessageInfo {
            source: MessageSource {
                chat: chat.parse().unwrap(),
                sender: chat.parse().unwrap(),
                is_from_me: false,
                is_group: false,
                ..Default::default()
            },
            id: id.into(),
            timestamp: Timestamp::from_secs(TS).unwrap(),
            ..Default::default()
        };
        InboundMessage::builder().message(StdArc::new(msg)).info(StdArc::new(info)).build()
    }

    fn row(chat: &str, id: &str, ts: i64) -> MessageRow {
        MessageRow {
            chat: chat.to_string(),
            id: id.to_string(),
            sender: "s@s.whatsapp.net".to_string(),
            ts,
            server_ts: ts,
            kind: "text".to_string(),
            body: format!("body-{id}"),
            status: "delivered".to_string(),
            ..MessageRow::default()
        }
    }

    fn row_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap()
    }

    struct VecSink(std::sync::Mutex<Vec<DomainEvent>>);

    impl EventSink for VecSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.0.lock().unwrap().push(ev);
            true
        }
    }

    #[tokio::test]
    async fn hook_err_withholds_receipt_contract() {
        let (dir, conn) = test_db();
        let hooks = IntakeHooks::new();
        let batch = [inbound("c@s.whatsapp.net", "M1", "hi")];
        // No database attached: not durable, the hook withholds the receipt.
        assert_eq!(hooks.persist(&batch).await, Err(()));
        hooks.set_db(Arc::new(Mutex::new(conn))).await;
        assert_eq!(hooks.persist(&batch).await, Ok(()));
        // Same batch redelivered: already committed, still Ok with one row.
        assert_eq!(hooks.persist(&batch).await, Ok(()));
        let check = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert_eq!(row_count(&check), 1);
    }

    #[test]
    fn history_replay_twice_same_row_count() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        let rows: Vec<MessageRow> =
            (0..10).map(|i| row("c@s.whatsapp.net", &format!("M{i}"), TS + i)).collect();
        let first = ingest_batch(&conn, &sink, "c@s.whatsapp.net", &rows, 10);
        assert_eq!(first, 10);
        assert_eq!(row_count(&conn), 10);
        let second = ingest_batch(&conn, &sink, "c@s.whatsapp.net", &rows, 10);
        assert_eq!(second, 0);
        assert_eq!(row_count(&conn), 10);
    }

    #[test]
    fn batch_chunks_emit_progress() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        let rows: Vec<MessageRow> =
            (0..1200).map(|i| row("c@s.whatsapp.net", &format!("M{i:04}"), TS + i)).collect();
        let inserted = ingest_batch(&conn, &sink, "c@s.whatsapp.net", &rows, 1200);
        assert_eq!(inserted, 1200);
        let events = sink.0.lock().unwrap().clone();
        let deltas: Vec<(String, usize)> = events
            .iter()
            .filter_map(|e| match e {
                DomainEvent::Delta(ModelDelta::MessagesInserted { chat, rows }) => {
                    Some((chat.clone(), *rows))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            deltas,
            vec![
                ("c@s.whatsapp.net".to_string(), 500),
                ("c@s.whatsapp.net".to_string(), 500),
                ("c@s.whatsapp.net".to_string(), 200),
            ]
        );
        let mut progress: Vec<(u64, u64)> = events
            .iter()
            .filter_map(|e| match e {
                DomainEvent::SyncProgress { done, total } => Some((*done, *total)),
                _ => None,
            })
            .collect();
        assert_eq!(progress, vec![(500, 1200), (1000, 1200), (1200, 1200)]);
        let mut last = 0;
        for (done, total) in progress.drain(..) {
            assert!(done > last);
            assert_eq!(total, 1200);
            last = done;
        }
    }

    #[test]
    fn redelivered_aliased_batch_returns_ok_with_zero_new() {
        let (_dir, conn) = test_db();
        // Seed canonical rows via the LID sighting.
        let first = [inbound("5511999999999@lid", "M1", "hi")];
        assert_eq!(IntakeHooks::persist_batch(&conn, &first), Ok(()));
        assert_eq!(row_count(&conn), 1);
        // Redelivered batch for the same person under the PN alias:
        // canonical-conflict on upsert, but the row is already durable.
        let replay = [inbound("5511999999999@s.whatsapp.net", "M1", "hi")];
        assert_eq!(IntakeHooks::persist_batch(&conn, &replay), Ok(()));
        assert_eq!(row_count(&conn), 1);
    }

    #[test]
    fn admission_accepts_by_default() {
        let hooks = IntakeHooks::new();
        assert_eq!(
            hooks.decide(&HistorySyncMetadata::default()),
            HistorySyncDecision::Accept
        );
    }

    #[tokio::test]
    async fn history_hooks_admit_without_client() {
        let hooks = IntakeHooks::new();
        let key = HistorySyncKey::new("c@s.whatsapp.net", "s@s.whatsapp.net", "N1");
        let meta = HistorySyncMetadata::default();
        assert!(HistorySyncDurabilityHook::on_notification(&hooks, &key, &meta, b"bytes").await.is_ok());
        assert!(hooks.on_compressed_chunk(&key, &meta, b"bytes").await.is_ok());
    }
}
