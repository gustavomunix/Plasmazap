// SPDX-License-Identifier: GPL-3.0-or-later
//! Durability hooks + idempotent history intake (Task 5, history import F4).
//!
//! [`IntakeHooks`] is the single shared hook instance behind every crate
//! hook: inbound batches commit through `app.db` here, so a crash between
//! receipt and persist cannot lose a message the receipt already covered.
//! `Err` withholds the receipt (at-least-once redelivery). The history-sync
//! capture hook decodes each chunk (`lazy.get()`) and imports conversations
//! and messages through the durable path. Group notifications admit-and-log
//! in v1: no durable outbox table exists in the L1a schema, so the typed
//! `GroupUpdate` events carry the materialization and that hook only gates
//! the crate's ACK path. The actor handlers stay read-only/notify and
//! idempotent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rusqlite::Connection;
use whatsapp_rust::bytes::Bytes;
use whatsapp_rust::client::Client;
use whatsapp_rust::types::events::{InboundMessage, LazyHistorySync};
use whatsapp_rust::wacore::history_sync::MAX_DECOMPRESSED;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{
    GroupNotificationDurabilityHook, HistorySyncAdmission, HistorySyncCaptureHook,
    HistorySyncDecision, HistorySyncDurabilityHook, HistorySyncKey, HistorySyncMetadata,
    InboundDurabilityHook, OwnedNodeRef,
};

use super::translate::{history_sync_to_rows, inbound_outcome};
use super::{DomainEvent, EventSink, ModelDelta, ReceiptMark, ReceivedMessage};
use crate::store::chats::upsert_chat;
use crate::store::messages::{MessageRow, set_receipt, upsert_message};

/// Shareable `app.db` handle for the hooks and the actor intake.
pub type SharedDb = Arc<Mutex<Connection>>;

/// Intake chunk size: one `app.db` transaction, one model delta and one
/// progress event per chunk.
pub const INTAKE_CHUNK: usize = 500;

/// Single hook instance shared by every durability/capture/admission hook.
pub struct IntakeHooks {
    db: tokio::sync::Mutex<Option<SharedDb>>,
    /// The account's own JID forms (PN + LID) for the mention flag
    /// (W2/T13); empty until the owner registers them.
    own_jids: Mutex<Vec<String>>,
}

impl IntakeHooks {
    pub fn new() -> Self {
        Self {
            db: tokio::sync::Mutex::new(None),
            own_jids: Mutex::new(Vec::new()),
        }
    }

    /// Register the account's own JID forms (W2/T13) so live intake can
    /// origin the `is_mention` flag and count `unread_mention`.
    pub fn set_own_jids(&self, jids: Vec<String>) {
        *self.own_jids.lock().unwrap_or_else(|e| e.into_inner()) = jids;
    }

    fn own_jids(&self) -> Vec<String> {
        self.own_jids
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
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
        Self::persist_batch_with_own(conn, batch, &[])
    }

    /// As [`IntakeHooks::persist_batch`], with the account's own JID forms
    /// (W2/T13): a newly inserted inbound message mentioning the account
    /// increments `chats.unread_mention` — unconditionally, muted or
    /// archived chats included; redeliveries never double-count.
    #[allow(clippy::result_unit_err)]
    pub fn persist_batch_with_own(
        conn: &Connection,
        batch: &[InboundMessage],
        own_jids: &[String],
    ) -> Result<(), ()> {
        conn.execute_batch("BEGIN IMMEDIATE").map_err(|_| ())?;
        let mut failed = false;
        for m in batch {
            // Task 19: edits/revokes/reactions apply in place off the same
            // outcome the actor notifies from; only fresh traffic inserts.
            match inbound_outcome(m) {
                super::translate::IntakeOutcome::Insert(row)
                    if row.chat == crate::backend::status::STATUS_BROADCAST_JID =>
                {
                    // Task 23 (r1 N1): statuses fold into the status store,
                    // never the chat timeline/chat list (the actor backstop
                    // folds again, idempotently; MAX-protected upserts make
                    // the double fold converge). Expired traffic is durable
                    // enough to ACK: nothing to store, nothing to fail.
                    if let Some(status_row) = crate::backend::status::translate_status_row(&row)
                        && !crate::store::status::upsert_status(conn, &status_row)
                    {
                        failed = true;
                        break;
                    }
                    if !row.from_me {
                        crate::store::names::note_push_name(
                            conn,
                            &row.sender,
                            m.info.push_name.as_ref(),
                        );
                    }
                }
                super::translate::IntakeOutcome::Revoke { chat, target_id }
                    if chat == crate::backend::status::STATUS_BROADCAST_JID =>
                {
                    crate::store::status::revoke_status(conn, &target_id);
                }
                super::translate::IntakeOutcome::Insert(row) => {
                    // W2/T11: a timer advertised on the wire lands on the
                    // chat row before the insert, so this very row is
                    // stamped with its `expires_at`.
                    if let Some(secs) = super::translate::ephemeral_secs_of(&m.message) {
                        crate::store::messages::set_ephemeral_secs(conn, &row.chat, Some(secs));
                    }
                    // W2/T14: a live-location update replaces its pin.
                    if update_live_location(conn, &row) {
                        continue;
                    }
                    let inserted = upsert_message(conn, &row);
                    if !inserted && !message_exists(conn, &row) {
                        failed = true;
                        break;
                    }
                    apply_media_meta(conn, &row);
                    if inserted
                        && !row.from_me
                        && super::translate::is_mention_of(&m.message, own_jids)
                    {
                        let canon = crate::store::chats::resolve_canonical(conn, &row.chat);
                        let _ = conn.execute(
                            "UPDATE chats SET unread_mention = unread_mention + 1 \
                             WHERE jid = ?1",
                            [&canon],
                        );
                    }
                    // Inbound senders only: own messages carry our own push name,
                    // which must never fill the peer's chat name or contact row.
                    // The DM chat fill is idempotent (only empty names change);
                    // every sender's push name also lands on their contact row
                    // (group members included: `ensure_chat_name` never names a
                    // group chat).
                    if !row.from_me {
                        crate::store::messages::ensure_chat_name(
                            conn,
                            &row.chat,
                            m.info.push_name.as_ref(),
                        );
                        crate::store::names::note_push_name(
                            conn,
                            &row.sender,
                            m.info.push_name.as_ref(),
                        );
                    }
                }
                outcome => {
                    super::message_ops::intake_outcome(conn, &outcome);
                }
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
        Self::persist_batch_with_own(&conn, batch, &self.own_jids())
    }

    /// Durable history-chunk intake for the capture hook (F4): `Err` while
    /// no database is attached (withholds the receipt, like [`IntakeHooks::persist`]);
    /// undecodable bytes admit with 0 rows (redelivery could not fix them).
    /// Deltas cross to Qt through the hub.
    /// Same contract shape as [`IntakeHooks::persist_batch`].
    #[allow(clippy::result_unit_err)]
    pub async fn import_history_chunk(&self, compressed: &[u8]) -> Result<usize, ()> {
        let db = self.db.lock().await.clone();
        let Some(db) = db else { return Err(()) };
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sync) = decode_history_sync(compressed) else {
            log::warn!("history chunk did not decode; admitting without rows");
            return Ok(0);
        };
        import_history_sync(&conn, super::hub(), &sync)
    }
}

/// Decode one history-sync chunk (F4): inflate (capped at
/// `MAX_DECOMPRESSED`, the crate's bound for unknown-size payloads) then
/// proto-decode through the crate's lazy wrapper. `None` on tampered or
/// undecodable payloads. The wrapper's sync-type slot is metadata only — the
/// real type travels inside the decoded proto — so it stays unset here.
pub fn decode_history_sync(compressed: &[u8]) -> Option<wa::HistorySync> {
    LazyHistorySync::new(
        Bytes::copy_from_slice(compressed),
        MAX_DECOMPRESSED as usize,
        0,
        None,
        None,
    )
    .get()
    .cloned()
}

/// Idempotent history import (F4): upserts one chat row per conversation,
/// then ingests each chat's messages through [`ingest_batch`] (~500
/// rows/txn with per-chunk deltas + `SyncProgress`). Returns newly inserted
/// message rows, so a replayed chunk imports 0. Every conversation chat and
/// every backfill-refilled chat emits one `ChatUpserted` delta (deduped), so
/// name-only arrivals refresh the list without a restart.
#[allow(clippy::result_unit_err)]
pub fn import_history_sync(
    conn: &Connection,
    sink: &dyn EventSink,
    sync: &wa::HistorySync,
) -> Result<usize, ()> {
    let (chats, outcomes) = history_sync_to_rows(sync);
    for chat in &chats {
        upsert_chat(conn, chat);
    }
    // Ranked names land after the raw conversation rows so the chain (never
    // worse-over-better) refines what history sync provided.
    import_history_names(conn, sync);
    let mut refreshed: Vec<String> = chats
        .iter()
        .map(|c| crate::store::chats::resolve_canonical(conn, &c.jid))
        .collect();
    refreshed.extend(crate::store::names::backfill_chat_names(conn));
    let mut seen = std::collections::HashSet::new();
    for jid in refreshed {
        if seen.insert(jid.clone()) {
            sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid }));
        }
    }
    // Task 19: inserts upsert in chat batches (deltas per batch, as
    // before); edits/revokes/reactions apply in place after the rows they
    // target landed, then refresh off one delta per changed message.
    let mut inserts: Vec<MessageRow> = Vec::new();
    let mut ops: Vec<super::translate::IntakeOutcome> = Vec::new();
    for outcome in outcomes {
        match outcome {
            super::translate::IntakeOutcome::Insert(row) => inserts.push(row),
            op => ops.push(op),
        }
    }
    let total = inserts.len() as u64;
    let mut by_chat: HashMap<String, Vec<MessageRow>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for row in inserts {
        let chat = row.chat.clone();
        if !by_chat.contains_key(&chat) {
            order.push(chat.clone());
            by_chat.insert(chat.clone(), Vec::new());
        }
        by_chat.get_mut(&chat).expect("inserted above").push(row);
    }
    let mut inserted = 0usize;
    for chat in &order {
        let rows = by_chat.get(chat).expect("inserted above");
        // M-C2 (F5a): a failed chunk aborts the import (and the ACK);
        // in-place ops below never run against a half-landed sync.
        inserted += ingest_batch(conn, sink, chat, rows, total)?;
    }
    for op in &ops {
        if let Some((chat, msg_id)) = super::message_ops::intake_outcome(conn, op) {
            sink.emit(DomainEvent::Delta(ModelDelta::MessageChanged {
                chat,
                msg_id,
            }));
        }
    }
    Ok(inserted)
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
        quoted_id: m.quoted_id.clone(),
        status: if m.from_me {
            "sent".to_string()
        } else {
            "delivered".to_string()
        },
        ..MessageRow::default()
    }
}

/// Outcome of one group-notification intake.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupIntakeOutcome {
    /// A metadata or membership write succeeded for the group. This means
    /// "the store write landed", not "a row changed": upserts report
    /// success even when the values are identical, so this stays true on
    /// redelivery. Gate refresh decisions on `system_inserted`, not here.
    pub applied: bool,
    /// The system timeline row is newly inserted (`false` = duplicate).
    pub system_inserted: bool,
}

/// Idempotent group-notification intake (Task 21, P4-1): apply the translated
/// `parts` to `store::groups` (creating a default row for a group the
/// history sync never listed), upsert the system timeline row when the
/// notification renders one, and report what moved. Re-delivery converges:
/// metadata writes land on the same values, membership upserts refresh the
/// same rows, and the system row upserts on its idempotent id.
pub fn intake_group_update(
    conn: &Connection,
    chat: &str,
    parts: &super::GroupUpdateParts,
) -> GroupIntakeOutcome {
    use crate::store::groups;
    let mut out = GroupIntakeOutcome {
        applied: false,
        system_inserted: false,
    };
    groups::ensure_group(conn, chat);
    if let Some(subject) = &parts.subject {
        out.applied |= groups::set_subject(conn, chat, subject);
    }
    if let Some(description) = &parts.description {
        out.applied |= groups::set_description(conn, chat, description.as_deref().unwrap_or(""));
    }
    if parts.announce.is_some() || parts.locked.is_some() {
        out.applied |= groups::set_flags(conn, chat, parts.announce, parts.locked);
    }
    if let Some(approval) = &parts.approval {
        out.applied |= groups::set_approval(conn, chat, approval);
    }
    if let Some(add_mode) = &parts.add_mode {
        out.applied |= groups::set_add_mode(conn, chat, add_mode);
    }
    // W2/T11: the Ephemeral group action is the timer's source of truth;
    // recording it here (including 0 = off) is what lets the store stamp
    // `expires_at` on later inserts and the sweep purge on time.
    if let Some(secs) = parts.ephemeral_secs {
        crate::store::messages::set_ephemeral_secs(conn, chat, Some(secs));
        out.applied = true;
    }
    for (member, role) in &parts.upsert_members {
        out.applied |= groups::upsert_participant(conn, chat, member, role);
    }
    for member in &parts.remove_members {
        out.applied |= groups::remove_participant(conn, chat, member);
    }
    if let Some(sys) = &parts.system {
        out.system_inserted = upsert_message(
            conn,
            &MessageRow {
                chat: chat.to_string(),
                id: sys.id.clone(),
                sender: sys.sender.clone(),
                from_me: false,
                ts: sys.ts,
                server_ts: sys.ts,
                kind: "system".to_string(),
                body: sys.body.clone(),
                status: "delivered".to_string(),
                ..MessageRow::default()
            },
        );
        out.applied |= out.system_inserted;
    }
    out
}

/// Replace a live-location pin in place (W2/T14): when the row already
/// exists, a newer update rewrites body/blob/ts instead of inserting a
/// second pin. `true` when an existing row was updated.
fn update_live_location(conn: &Connection, row: &MessageRow) -> bool {
    if row.kind != "live_location" {
        return false;
    }
    let chat = crate::store::chats::resolve_canonical(conn, &row.chat);
    let sender = crate::store::chats::resolve_canonical(conn, &row.sender);
    conn.execute(
        "UPDATE messages SET body = ?1, content_blob = ?2, ts = ?3, server_ts = ?3 \
         WHERE chat = ?4 AND id = ?5 AND from_me = ?6 AND sender = ?7",
        rusqlite::params![
            row.body,
            row.content_blob,
            row.ts,
            chat,
            row.id,
            row.from_me as i64,
            sender,
        ],
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

/// Land a row's wire media metadata (W2/T12) on its `media` index row:
/// duration/waveform columns already exist; only non-null values write,
/// so a redelivery never erases indexed CDN fields (the stub row created
/// by `upsert_message` is the update target).
fn apply_media_meta(conn: &Connection, row: &MessageRow) {
    let Some(media_id) = row.media_id.as_deref() else {
        return;
    };
    let meta = super::translate::parse_media_meta(row.content_blob.as_deref());
    if meta.seconds.is_none() && meta.waveform.is_none() {
        return;
    }
    let _ = conn.execute(
        "UPDATE media SET duration = COALESCE(?2, duration), \
         waveform = COALESCE(?3, waveform) WHERE id = ?1",
        rusqlite::params![media_id, meta.seconds.map(i64::from), meta.waveform,],
    );
}

/// D9 guard, prepared for the played emitter (W2/T13, Task 19 consumes
/// it): view-once messages never emit `played`.
pub fn should_emit_played(view_once: bool) -> bool {
    !view_once
}

/// Idempotent receipt intake (W2/T13, store V7a/V7b): chat receipts land
/// via `set_receipt` (retained offline when the row is missing, applied
/// by its insert; `played` included — it was a no-op before V7b).
/// Status-broadcast receipts mark the status itself seen instead of
/// retaining against a timeline row that never exists. A `played` mark
/// on a view-once row is dropped (D9 mirror of the emitter guard).
pub fn persist_receipts(conn: &Connection, marks: &[ReceiptMark]) {
    for m in marks {
        if m.chat == crate::backend::status::STATUS_BROADCAST_JID
            && matches!(
                m.kind.as_str(),
                "read" | "read-self" | "played" | "played-self"
            )
        {
            crate::store::status::mark_seen(conn, std::slice::from_ref(&m.msg_id));
            continue;
        }
        if m.kind == "played" && is_view_once_row(conn, &m.chat, &m.msg_id) {
            continue;
        }
        set_receipt(conn, &m.chat, &m.msg_id, &m.participant, &m.kind, m.ts);
    }
}

/// Whether the stored row is a view-once placeholder (absent rows: false —
/// an offline played mark retains and the insert-time apply re-checks).
fn is_view_once_row(conn: &Connection, chat: &str, msg_id: &str) -> bool {
    let canon = crate::store::chats::resolve_canonical(conn, chat);
    conn.query_row(
        "SELECT view_once FROM messages WHERE chat = ?1 AND id = ?2",
        rusqlite::params![canon, msg_id],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .unwrap_or(false)
}

/// Name intake for one history-sync chunk: LID∼PN pairs, push names, inline
/// contacts and group subjects flow through the ranked name chain
/// (`store::names`), so already-imported chats gain names without re-pairing.
/// Mappings land first so the later writes canonicalise against them.
fn import_history_names(conn: &Connection, sync: &wa::HistorySync) {
    use crate::store::names;
    for m in &sync.phone_number_to_lid_mappings {
        if let (Some(pn), Some(lid)) = (m.pn_jid.as_ref(), m.lid_jid.as_ref()) {
            crate::store::chats::link_alias(conn, lid, pn);
        }
    }
    for conv in &sync.conversations {
        if let (Some(lid), Some(pn)) = (conv.lid_jid.as_ref(), conv.pn_jid.as_ref()) {
            crate::store::chats::link_alias(conn, lid, pn);
        }
        // Number-change remap: a conversation re-homed to a new number
        // carries both JIDs (`newJid`/`oldJid`); link them so history-era
        // rows stored under the old number converge onto the new one.
        if let (Some(old), Some(new)) = (conv.old_jid.as_ref(), conv.new_jid.as_ref()) {
            let (old, new) = (old.trim(), new.trim());
            if !old.is_empty() && !new.is_empty() && old != new {
                crate::store::chats::link_alias(conn, old, new);
            }
        }
        // Per-message push names (`WebMessageInfo.pushName`): same rule as
        // the live path — our own push name never fills a contact row.
        for m in &conv.messages {
            let Some(info) = m.message.as_option() else {
                continue;
            };
            let Some(push) = info
                .push_name
                .as_ref()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some((sender, from_me)) = super::translate::history_message_sender(&conv.id, m)
            else {
                continue;
            };
            if from_me {
                continue;
            }
            names::note_push_name(conn, &sender, push);
        }
    }
    for p in &sync.pushnames {
        if let (Some(id), Some(name)) = (p.id.as_ref(), p.pushname.as_ref()) {
            names::note_push_name(conn, id, name);
        }
    }
    for c in &sync.inline_contacts {
        if let Some(jid) = c.pn_jid.as_ref().or(c.lid_jid.as_ref()) {
            names::note_contact_name(
                conn,
                jid,
                c.full_name.as_deref(),
                c.first_name.as_deref(),
                c.lid_jid.as_deref(),
                c.pn_jid.as_deref(),
            );
        }
    }
    for conv in &sync.conversations {
        if !names::is_group_jid(&conv.id) {
            continue;
        }
        let Some(subject) = conv.name.as_ref() else {
            continue;
        };
        names::note_group_subject(conn, &conv.id, subject);
    }
}

/// Idempotent history intake: chunks `rows` into [`INTAKE_CHUNK`]-row
/// transactions, emitting one `ModelDelta::MessagesInserted` plus one
/// `SyncProgress{done, total}` per chunk. Returns newly inserted rows, so a
/// replayed batch inserts 0.
///
/// M-C2 (F5a): any chunk failure (BEGIN, a row write via the checked
/// `try_upsert_message`, or COMMIT) rolls that chunk back and returns
/// `Err` — never a silent partial insert the capture hook would ACK.
/// Duplicates and tombstone-skipped rows are durable outcomes, not
/// failures. Chunks committed before the failure stay committed (their
/// deltas already fired); the caller withholds the ACK so the phone
/// redelivers the remainder. The `Result<_, ()>` shape matches the Task 5
/// hook contract (see [`IntakeHooks::persist_batch`]).
#[allow(clippy::result_unit_err)]
pub fn ingest_batch(
    conn: &Connection,
    sink: &dyn EventSink,
    chat: &str,
    rows: &[MessageRow],
    total: u64,
) -> Result<usize, ()> {
    let mut inserted = 0usize;
    let mut done = 0u64;
    for chunk in rows.chunks(INTAKE_CHUNK) {
        if conn.execute_batch("BEGIN IMMEDIATE").is_err() {
            return Err(());
        }
        let mut failed = false;
        for row in chunk {
            // W2/T14: live-location history updates replace pins in place.
            if update_live_location(conn, row) {
                continue;
            }
            match crate::store::messages::try_upsert_message(conn, row) {
                Ok(true) => {
                    inserted += 1;
                    apply_media_meta(conn, row);
                }
                Ok(false) => {}
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(());
        }
        if conn.execute_batch("COMMIT").is_err() {
            // Wedged-transaction case: a failed COMMIT can leave the
            // transaction open; roll back so the connection stays usable
            // and the chunk is not half-applied.
            let _ = conn.execute_batch("ROLLBACK");
            return Err(());
        }
        done += chunk.len() as u64;
        sink.emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
            chat: chat.to_string(),
            rows: chunk.len(),
        }));
        sink.emit(DomainEvent::SyncProgress { done, total });
    }
    Ok(inserted)
}

#[async_trait]
impl InboundDurabilityHook for IntakeHooks {
    async fn on_messages(
        &self,
        _client: Arc<Client>,
        batch: &[InboundMessage],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.persist(batch)
            .await
            .map_err(|()| "app.db persist failed; receipt withheld".into())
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
        // Gate the receipt on durability like `on_messages`: no database, no ACK.
        if self.db.lock().await.is_none() {
            return Err("app.db persist failed; receipt withheld".into());
        }
        Ok(())
    }

    async fn on_compressed_chunk(
        &self,
        _key: &HistorySyncKey,
        _metadata: &HistorySyncMetadata<'_>,
        _compressed: &[u8],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // Same durability gate: the chunk bytes are captured by
        // `HistorySyncCaptureHook::on_history_sync`.
        if self.db.lock().await.is_none() {
            return Err("app.db persist failed; receipt withheld".into());
        }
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
        compressed: &[u8],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // Full history import (F4): decode the chunk and persist
        // conversations + messages through the durable path. `Err` withholds
        // the receipt (at-least-once redelivery), like `on_messages`.
        self.import_history_chunk(compressed)
            .await
            .map(|_| ())
            .map_err(|()| "app.db persist failed; receipt withheld".into())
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
    use whatsapp_rust::Timestamp;
    use whatsapp_rust::types::message::{MessageInfo, MessageSource};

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
        InboundMessage::builder()
            .message(StdArc::new(msg))
            .info(StdArc::new(info))
            .build()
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

    #[test]
    fn group_ephemeral_timer_populates_chat_and_expires_rows() {
        let (_dir, conn) = test_db();
        let parts = super::super::GroupUpdateParts {
            ephemeral_secs: Some(604_800),
            ..Default::default()
        };
        let outcome = intake_group_update(&conn, "123@g.us", &parts);
        assert!(outcome.applied);
        let secs: Option<i64> = conn
            .query_row(
                "SELECT ephemeral_secs FROM chats WHERE jid = '123@g.us'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(secs, Some(604_800));
        // The real path stamps expires_at = ts + ephemeral_secs.
        let mut msg = row("123@g.us", "M1", 1_000);
        msg.kind = "text".to_string();
        assert!(crate::store::messages::upsert_message(&conn, &msg));
        let expires: Option<i64> = conn
            .query_row(
                "SELECT expires_at FROM messages WHERE chat = '123@g.us' AND id = 'M1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(expires, Some(1_000 + 604_800));
        // Timer off (0) records the chat value but stamps no expiry.
        let off = super::super::GroupUpdateParts {
            ephemeral_secs: Some(0),
            ..Default::default()
        };
        intake_group_update(&conn, "123@g.us", &off);
        let mut msg2 = row("123@g.us", "M2", 1_000);
        msg2.kind = "text".to_string();
        assert!(crate::store::messages::upsert_message(&conn, &msg2));
        let expires2: Option<i64> = conn
            .query_row(
                "SELECT expires_at FROM messages WHERE chat = '123@g.us' AND id = 'M2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(expires2, None);
    }

    #[test]
    fn ptt_intake_persists_duration_and_waveform_to_media() {
        use whatsapp_rust::waproto::protobuf::MessageField;
        let (_dir, conn) = test_db();
        let mut aud = whatsapp_rust::waproto::whatsapp::message::AudioMessage::default();
        aud.file_sha256 = Some(vec![0x42u8; 4]);
        aud.ptt = Some(true);
        aud.seconds = Some(9);
        aud.waveform = Some(vec![3u8; 64]);
        let mut msg = whatsapp_rust::waproto::whatsapp::Message::default();
        msg.audio_message = MessageField::some(aud);
        let info = MessageInfo {
            source: MessageSource {
                chat: "c@s.whatsapp.net".parse().unwrap(),
                sender: "c@s.whatsapp.net".parse().unwrap(),
                is_from_me: false,
                is_group: false,
                ..Default::default()
            },
            id: "V9".into(),
            timestamp: Timestamp::from_secs(TS).unwrap(),
            ..Default::default()
        };
        let batch = [InboundMessage::builder()
            .message(StdArc::new(msg))
            .info(StdArc::new(info))
            .build()];
        assert_eq!(IntakeHooks::persist_batch(&conn, &batch), Ok(()));
        let media_id = "42424242";
        let (duration, waveform_len): (Option<i64>, Option<usize>) = conn
            .query_row(
                "SELECT duration, waveform FROM media WHERE id = ?1",
                [media_id],
                |r| Ok((r.get(0)?, r.get::<_, Option<Vec<u8>>>(1)?.map(|w| w.len()))),
            )
            .unwrap();
        assert_eq!(duration, Some(9));
        assert_eq!(waveform_len, Some(64));
    }

    // W2/T13 helpers: a group text message mentioning `own`.
    fn mention_inbound(chat: &str, id: &str, own: &str) -> InboundMessage {
        use whatsapp_rust::waproto::protobuf::MessageField;
        let mut ctx = whatsapp_rust::waproto::whatsapp::ContextInfo::default();
        ctx.mentioned_jid = vec![own.to_string()];
        let mut ext = whatsapp_rust::waproto::whatsapp::message::ExtendedTextMessage::default();
        ext.text = Some("oi".to_string());
        ext.context_info = MessageField::some(ctx);
        let mut msg = whatsapp_rust::waproto::whatsapp::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        let info = MessageInfo {
            source: MessageSource {
                chat: chat.parse().unwrap(),
                sender: "a@s.whatsapp.net".parse().unwrap(),
                is_from_me: false,
                is_group: true,
                ..Default::default()
            },
            id: id.into(),
            timestamp: Timestamp::from_secs(TS).unwrap(),
            ..Default::default()
        };
        InboundMessage::builder()
            .message(StdArc::new(msg))
            .info(StdArc::new(info))
            .build()
    }

    #[test]
    fn mention_increments_unread_mention_even_muted_archived() {
        let (_dir, conn) = test_db();
        conn.execute(
            "INSERT INTO chats(jid, archived, muted_until) VALUES ('g@g.us', 1, ?1)",
            [i64::MAX],
        )
        .unwrap();
        let batch = [mention_inbound(
            "g@g.us",
            "M1",
            "5511987654321@s.whatsapp.net",
        )];
        assert_eq!(
            IntakeHooks::persist_batch_with_own(
                &conn,
                &batch,
                &["5511987654321@s.whatsapp.net".to_string()]
            ),
            Ok(())
        );
        let mention: i64 = conn
            .query_row(
                "SELECT unread_mention FROM chats WHERE jid = 'g@g.us'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mention, 1);
        // Redelivery does not double-count.
        assert_eq!(
            IntakeHooks::persist_batch_with_own(
                &conn,
                &batch,
                &["5511987654321@s.whatsapp.net".to_string()]
            ),
            Ok(())
        );
        let mention: i64 = conn
            .query_row(
                "SELECT unread_mention FROM chats WHERE jid = 'g@g.us'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mention, 1);
    }

    #[test]
    fn receipt_before_row_applies_and_played_skips_view_once() {
        let (_dir, conn) = test_db();
        let chat = "c@s.whatsapp.net";
        // Read receipt arrives before its message row (V7b retention).
        persist_receipts(
            &conn,
            &[ReceiptMark {
                chat: chat.to_string(),
                msg_id: "M1".to_string(),
                participant: "peer@s.whatsapp.net".to_string(),
                kind: "read".to_string(),
                ts: 50,
            }],
        );
        let batch = [inbound(chat, "M1", "hi")];
        assert_eq!(IntakeHooks::persist_batch(&conn, &batch), Ok(()));
        let receipts = crate::store::messages::receipts_for(&conn, chat, "M1");
        assert!(
            receipts.iter().any(|(_, kind, _)| kind == "read"),
            "receipts: {receipts:?}"
        );
        // View-once rows never record a played receipt (D9 guard).
        let mut vo = row(chat, "VO1", 60);
        vo.view_once = true;
        vo.kind = "image".to_string();
        assert!(crate::store::messages::upsert_message(&conn, &vo));
        persist_receipts(
            &conn,
            &[ReceiptMark {
                chat: chat.to_string(),
                msg_id: "VO1".to_string(),
                participant: "peer@s.whatsapp.net".to_string(),
                kind: "played".to_string(),
                ts: 70,
            }],
        );
        assert!(crate::store::messages::receipts_for(&conn, chat, "VO1").is_empty());
        assert!(!should_emit_played(true));
        assert!(should_emit_played(false));
    }

    #[test]
    fn status_receipt_marks_status_seen() {
        let (_dir, conn) = test_db();
        let status_row = crate::store::status::StatusRow {
            status_id: "S1".to_string(),
            sender_jid: "a@s.whatsapp.net".to_string(),
            ts_ms: TS * 1000,
            kind: "text".to_string(),
            body: "hi".to_string(),
            ..Default::default()
        };
        assert!(crate::store::status::upsert_status(&conn, &status_row));
        persist_receipts(
            &conn,
            &[ReceiptMark {
                chat: crate::backend::status::STATUS_BROADCAST_JID.to_string(),
                msg_id: "S1".to_string(),
                participant: "a@s.whatsapp.net".to_string(),
                kind: "read".to_string(),
                ts: TS,
            }],
        );
        let seen: i64 = conn
            .query_row(
                "SELECT seen FROM statuses WHERE status_id = 'S1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(seen, 1);
    }

    #[test]
    fn old_history_does_not_resurrect_read_chat() {
        use whatsapp_rust::waproto::protobuf::MessageField;
        let (_dir, conn) = test_db();
        let chat = "c@s.whatsapp.net";
        // The phone says this chat was already read here: seed it through
        // the real read-state path (watermark + seen flag), as a prior
        // read would have left it.
        conn.execute("INSERT INTO chats(jid) VALUES (?1)", [chat])
            .unwrap();
        assert!(
            crate::store::chats::advance_read_state(&conn, chat, 1_700_000_000, &[])
                || crate::store::chats::set_chat_read(&conn, chat, true)
        );
        let mut key = wa::MessageKey::default();
        key.id = Some("OLD1".to_string());
        key.from_me = Some(false);
        key.participant = Some("a@s.whatsapp.net".to_string());
        let mut info = wa::WebMessageInfo::default();
        info.key = MessageField::some(key);
        info.message_timestamp = Some(1_600_000_000);
        let mut payload = whatsapp_rust::waproto::whatsapp::Message::default();
        payload.conversation = Some("old".to_string());
        info.message = MessageField::some(payload);
        let mut hmsg = wa::HistorySyncMsg::default();
        hmsg.message = MessageField::some(info);
        let mut conv = whatsapp_rust::waproto::whatsapp::Conversation::default();
        conv.id = chat.to_string();
        conv.unread_count = Some(5);
        conv.messages = vec![hmsg];
        let mut sync = whatsapp_rust::waproto::whatsapp::HistorySync::default();
        sync.conversations = vec![conv];
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        let imported = import_history_sync(&conn, &sink, &sync).expect("import lands");
        assert_eq!(imported, 1);
        let unread: i64 = conn
            .query_row("SELECT unread FROM chats WHERE jid = ?1", [chat], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(unread, 0);
    }

    #[test]
    fn live_location_update_replaces_pin_in_place() {
        use whatsapp_rust::waproto::protobuf::MessageField;
        let (_dir, conn) = test_db();
        let live_inbound = |lat: f64, lng: f64| {
            let mut live =
                whatsapp_rust::waproto::whatsapp::message::LiveLocationMessage::default();
            live.degrees_latitude = Some(lat);
            live.degrees_longitude = Some(lng);
            let mut msg = whatsapp_rust::waproto::whatsapp::Message::default();
            msg.live_location_message = MessageField::some(live);
            let info = MessageInfo {
                source: MessageSource {
                    chat: "c@s.whatsapp.net".parse().unwrap(),
                    sender: "a@s.whatsapp.net".parse().unwrap(),
                    is_from_me: false,
                    is_group: false,
                    ..Default::default()
                },
                id: "LL1".into(),
                timestamp: Timestamp::from_secs(TS).unwrap(),
                ..Default::default()
            };
            InboundMessage::builder()
                .message(StdArc::new(msg))
                .info(StdArc::new(info))
                .build()
        };
        assert_eq!(
            IntakeHooks::persist_batch(&conn, &[live_inbound(-23.5, -46.6)]),
            Ok(())
        );
        assert_eq!(
            IntakeHooks::persist_batch(&conn, &[live_inbound(-23.6, -46.7)]),
            Ok(())
        );
        let rows = crate::store::messages::page_messages(&conn, "c@s.whatsapp.net", i64::MAX, 10);
        let pins: Vec<_> = rows.iter().filter(|r| r.kind == "live_location").collect();
        assert_eq!(pins.len(), 1, "rows: {rows:?}");
        let loc = crate::backend::structured::parse_location_blob(pins[0].content_blob.as_deref())
            .expect("live pin blob");
        assert!((loc.lat - -23.6).abs() < 1e-9, "lat: {}", loc.lat);
        assert!((loc.lng - -46.7).abs() < 1e-9, "lng: {}", loc.lng);
    }

    fn row_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap()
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

    #[tokio::test]
    async fn persist_stores_sender_push_names_including_group_members() {
        let (_dir, conn) = test_db();
        let hooks = IntakeHooks::new();
        hooks.set_db(Arc::new(Mutex::new(conn))).await;
        let mk = |chat: &str, sender: &str, id: &str, push: &str, from_me: bool| {
            let mut msg = whatsapp_rust::waproto::whatsapp::Message::default();
            msg.conversation = Some("hi".to_string());
            let info = MessageInfo {
                source: MessageSource {
                    chat: chat.parse().unwrap(),
                    sender: sender.parse().unwrap(),
                    is_from_me: from_me,
                    is_group: chat.ends_with("@g.us"),
                    ..Default::default()
                },
                id: id.into(),
                push_name: push.into(),
                timestamp: Timestamp::from_secs(TS).unwrap(),
                ..Default::default()
            };
            InboundMessage::builder()
                .message(StdArc::new(msg))
                .info(StdArc::new(info))
                .build()
        };
        // Group member push names land on the sender's contact row even
        // though the group chat itself never takes a member's name.
        let group = mk("g@g.us", "m@s.whatsapp.net", "M1", "Bob", false);
        // DM peer push name fills the empty DM chat name as before.
        let dm = mk("c@s.whatsapp.net", "c@s.whatsapp.net", "M2", "Ann", false);
        // Our own push name never creates a contact row for ourselves.
        let own = mk("c@s.whatsapp.net", "me@s.whatsapp.net", "M3", "Me", true);
        assert_eq!(hooks.persist(&[group, dm, own]).await, Ok(()));
        let db = crate::store::open_p1(&_dir.path().join("app.db"), KEY).unwrap();
        let push = |jid: &str| -> String {
            db.query_row(
                "SELECT push_name FROM contacts WHERE jid = ?1",
                [jid],
                |r| r.get(0),
            )
            .unwrap_or_default()
        };
        assert_eq!(push("m@s.whatsapp.net"), "Bob");
        assert_eq!(push("c@s.whatsapp.net"), "Ann");
        let n: i64 = db
            .query_row(
                "SELECT count(*) FROM contacts WHERE jid = 'me@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn persist_fills_empty_dm_chat_name_from_push_name() {
        let (dir, conn) = test_db();
        let hooks = IntakeHooks::new();
        hooks.set_db(Arc::new(Mutex::new(conn))).await;
        let mut m = inbound("c@s.whatsapp.net", "M1", "hi");
        let info = (*m.info).clone();
        m.info = StdArc::new(MessageInfo {
            push_name: "Ann".into(),
            ..info
        });
        assert_eq!(hooks.persist(&[m]).await, Ok(()));
        let check = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let (name, unread, last_ts): (String, i64, i64) = check
            .query_row(
                "SELECT name, unread, last_ts FROM chats WHERE jid = 'c@s.whatsapp.net'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((name.as_str(), unread, last_ts), ("Ann", 1, TS));
    }

    #[test]
    fn import_history_names_fill_contacts_and_link_lid() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        // History-era LID conversation plus its mapping and pushname: the
        // import must link the pair and record the push name so the chat
        // resolves to a phone number immediately, with a refresh delta.
        let mut conv = wa::Conversation::default();
        conv.id = "12345@lid".to_string();
        let mut mapping = wa::PhoneNumberToLIDMapping::default();
        mapping.pn_jid = Some("5511917765309@s.whatsapp.net".to_string());
        mapping.lid_jid = Some("12345@lid".to_string());
        let mut push = wa::Pushname::default();
        push.id = Some("5511917765309@s.whatsapp.net".to_string());
        push.pushname = Some("Ann".to_string());
        let mut sync = wa::HistorySync::default();
        sync.conversations = vec![conv];
        sync.phone_number_to_lid_mappings = vec![mapping];
        sync.pushnames = vec![push];
        assert_eq!(import_history_sync(&conn, &sink, &sync), Ok(0));
        assert_eq!(
            crate::store::chats::pn_for_lid(&conn, "12345@lid"),
            Some("5511917765309@s.whatsapp.net".to_string())
        );
        let saved: String = conn
            .query_row(
                "SELECT push_name FROM contacts WHERE jid = '5511917765309@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(saved, "Ann");
        let deltas: Vec<String> = sink
            .0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                DomainEvent::Delta(ModelDelta::ChatUpserted { jid }) => Some(jid.clone()),
                _ => None,
            })
            .collect();
        assert!(
            deltas.contains(&"5511917765309@s.whatsapp.net".to_string()),
            "{deltas:?}"
        );
    }

    #[test]
    fn import_history_names_records_per_message_pushnames() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        // History-sync messages carry per-message push names
        // (`WebMessageInfo.pushName`, the "pushname in history
        // conversations" source): the import must record them on the
        // sender's contact row like the live path does — but never our own
        // push name from a from_me message.
        let chat = "g@g.us";
        let named = |id: &str, from_me: bool, sender: &str, push: &str| {
            use whatsapp_rust::waproto::protobuf::MessageField;
            let mut key = wa::MessageKey::default();
            key.remote_jid = Some(chat.to_string());
            key.from_me = Some(from_me);
            key.id = Some(id.to_string());
            key.participant = Some(sender.to_string());
            let mut payload = wa::Message::default();
            payload.conversation = Some("hi".to_string());
            let mut info = wa::WebMessageInfo::default();
            info.key = MessageField::some(key);
            info.message = MessageField::some(payload);
            info.message_timestamp = Some(1_700_000_001);
            info.participant = Some(sender.to_string());
            info.push_name = Some(push.to_string());
            let mut out = wa::HistorySyncMsg::default();
            out.message = MessageField::some(info);
            out
        };
        let peer = named("H1", false, "bob@s.whatsapp.net", "Bob");
        let own = named("H2", true, "me@s.whatsapp.net", "Me");
        let mut conv = wa::Conversation::default();
        conv.id = chat.to_string();
        conv.messages = vec![peer, own];
        let mut sync = wa::HistorySync::default();
        sync.conversations = vec![conv];
        import_history_sync(&conn, &sink, &sync).expect("import succeeds");
        let push: String = conn
            .query_row(
                "SELECT push_name FROM contacts WHERE jid = 'bob@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(push, "Bob");
        let own_rows: i64 = conn
            .query_row(
                "SELECT count(*) FROM contacts WHERE jid = 'me@s.whatsapp.net'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(own_rows, 0);
    }

    #[test]
    fn import_history_names_links_conversation_number_remap() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        // A conversation re-homed to a new number carries both JIDs
        // (`newJid`/`oldJid`): link the pair so history-era rows stored under
        // the old number converge onto the new JID.
        let mut conv = wa::Conversation::default();
        conv.id = "5511988887777@s.whatsapp.net".to_string();
        conv.old_jid = Some("5511911112222@s.whatsapp.net".to_string());
        conv.new_jid = Some("5511988887777@s.whatsapp.net".to_string());
        let mut sync = wa::HistorySync::default();
        sync.conversations = vec![conv];
        import_history_sync(&conn, &sink, &sync).expect("import succeeds");
        assert_eq!(
            crate::store::chats::resolve_canonical(&conn, "5511911112222@s.whatsapp.net"),
            "5511988887777@s.whatsapp.net".to_string()
        );
    }

    /// M-C2 (F5a): a row failure mid-chunk rolls the whole chunk back and
    /// surfaces `Err` (never a silent partial insert the caller would ACK);
    /// the connection stays usable afterwards (no wedged transaction).
    #[test]
    fn ingest_batch_row_failure_rolls_back_and_errors() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        conn.execute_batch(
            "CREATE TRIGGER fail_bad BEFORE INSERT ON messages
             WHEN NEW.id = 'bad'
             BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .unwrap();
        let rows = vec![
            row("c@s.whatsapp.net", "good1", TS),
            row("c@s.whatsapp.net", "bad", TS + 1),
            row("c@s.whatsapp.net", "good2", TS + 2),
        ];
        assert_eq!(
            ingest_batch(&conn, &sink, "c@s.whatsapp.net", &rows, 3),
            Err(())
        );
        assert_eq!(row_count(&conn), 0, "chunk must roll back entirely");
        assert!(
            conn.is_autocommit(),
            "failed ingest must not wedge the connection in a transaction"
        );
        conn.execute_batch("DROP TRIGGER fail_bad").unwrap();
        assert_eq!(
            ingest_batch(&conn, &sink, "c@s.whatsapp.net", &rows, 3),
            Ok(3)
        );
        assert_eq!(row_count(&conn), 3);
    }

    /// M-C2 (F5a): `import_history_sync` propagates an ingest failure as
    /// `Err` so the capture hook withholds the ACK instead of confirming a
    /// chunk that never landed.
    #[test]
    fn import_history_sync_failure_errors() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        conn.execute_batch(
            "CREATE TRIGGER fail_h1 BEFORE INSERT ON messages
             WHEN NEW.id = 'H1'
             BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .unwrap();
        let decoded = decode_history_sync(&compressed_fixture()).expect("chunk decodes");
        assert_eq!(import_history_sync(&conn, &sink, &decoded), Err(()));
        assert_eq!(row_count(&conn), 0);
    }

    #[test]
    fn history_replay_twice_same_row_count() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        let rows: Vec<MessageRow> = (0..10)
            .map(|i| row("c@s.whatsapp.net", &format!("M{i}"), TS + i))
            .collect();
        let first = ingest_batch(&conn, &sink, "c@s.whatsapp.net", &rows, 10);
        assert_eq!(first, Ok(10));
        assert_eq!(row_count(&conn), 10);
        let second = ingest_batch(&conn, &sink, "c@s.whatsapp.net", &rows, 10);
        assert_eq!(second, Ok(0));
        assert_eq!(row_count(&conn), 10);
    }

    #[test]
    fn batch_chunks_emit_progress() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        let rows: Vec<MessageRow> = (0..1200)
            .map(|i| row("c@s.whatsapp.net", &format!("M{i:04}"), TS + i))
            .collect();
        let inserted = ingest_batch(&conn, &sink, "c@s.whatsapp.net", &rows, 1200);
        assert_eq!(inserted, Ok(1200));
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

    /// Task 23 (r1 N1): the production durability hook routes
    /// `status@broadcast` inserts to the status store — zero timeline
    /// rows, no phantom broadcast chat — while ordinary traffic still
    /// commits to the timeline.
    #[test]
    fn persist_batch_routes_broadcast_to_status_store() {
        let (_dir, conn) = test_db();
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(TS);
        let mut msg = whatsapp_rust::waproto::whatsapp::Message::default();
        msg.conversation = Some("story".to_string());
        let info = MessageInfo {
            source: MessageSource {
                chat: "status@broadcast".parse().unwrap(),
                sender: "peer@s.whatsapp.net".parse().unwrap(),
                is_from_me: false,
                is_group: false,
                ..Default::default()
            },
            id: "ST1".into(),
            timestamp: Timestamp::from_secs(now_secs).unwrap(),
            ..Default::default()
        };
        let batch = [InboundMessage::builder()
            .message(StdArc::new(msg))
            .info(StdArc::new(info))
            .build()];
        assert_eq!(IntakeHooks::persist_batch(&conn, &batch), Ok(()));
        assert_eq!(row_count(&conn), 0, "no timeline rows for statuses");
        let chats: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM chats WHERE jid = 'status@broadcast'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(chats, 0, "no phantom broadcast chat");
        let status_row =
            crate::store::status::get_status(&conn, "ST1").expect("status stored by hook");
        assert_eq!(status_row.sender_jid, "peer@s.whatsapp.net");
        assert_eq!(status_row.body, "story");
        // Replay converges: still no timeline row, still one status.
        assert_eq!(IntakeHooks::persist_batch(&conn, &batch), Ok(()));
        assert_eq!(row_count(&conn), 0);
        assert_eq!(
            crate::store::status::list_statuses(&conn, now_secs * 1000).len(),
            1
        );
    }

    #[test]
    fn admission_accepts_by_default() {
        let hooks = IntakeHooks::new();
        assert_eq!(
            hooks.decide(&HistorySyncMetadata::default()),
            HistorySyncDecision::Accept
        );
    }

    fn history_msg(
        chat: &str,
        id: &str,
        from_me: bool,
        body: &str,
        ts: u64,
    ) -> whatsapp_rust::waproto::whatsapp::HistorySyncMsg {
        use whatsapp_rust::waproto::protobuf::MessageField;
        use whatsapp_rust::waproto::whatsapp as wa;
        let mut key = wa::MessageKey::default();
        key.remote_jid = Some(chat.to_string());
        key.from_me = Some(from_me);
        key.id = Some(id.to_string());
        let mut payload = wa::Message::default();
        payload.conversation = Some(body.to_string());
        let mut info = wa::WebMessageInfo::default();
        info.key = MessageField::some(key);
        info.message = MessageField::some(payload);
        info.message_timestamp = Some(ts);
        let mut out = wa::HistorySyncMsg::default();
        out.message = MessageField::some(info);
        out.msg_order_id = Some(1);
        out
    }

    fn fixture_sync() -> whatsapp_rust::waproto::whatsapp::HistorySync {
        use whatsapp_rust::waproto::whatsapp as wa;
        let chat = "5511999999999@s.whatsapp.net";
        let mut sync = wa::HistorySync::default();
        sync.sync_type = wa::history_sync::HistorySyncType::INITIAL_BOOTSTRAP;
        let mut conv = wa::Conversation::default();
        conv.id = chat.to_string();
        conv.messages = vec![
            history_msg(chat, "H1", false, "hello one", 1_700_000_001),
            history_msg(chat, "H2", false, "hello two", 1_700_000_002),
        ];
        sync.conversations = vec![conv];
        sync
    }

    /// Minimal zlib encoder (stored blocks + Adler-32): the plan forbids new
    /// crates, so tests fabricate the compressed chunk without flate2. Stored
    /// blocks are valid zlib and exercise the genuine inflate+decode path.
    fn zlib_store(raw: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78u8, 0x01];
        let (mut a, mut b) = (1u32, 0u32);
        let blocks: Vec<&[u8]> = if raw.is_empty() {
            vec![&raw[..0]]
        } else {
            raw.chunks(65535).collect()
        };
        for (i, block) in blocks.iter().enumerate() {
            out.push(u8::from(i + 1 == blocks.len()));
            let len = block.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(block);
            for byte in block.iter() {
                a = (a + u32::from(*byte)) % 65521;
                b = (b + a) % 65521;
            }
        }
        out.extend_from_slice(&((b << 16) | a).to_be_bytes());
        out
    }

    fn chat_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0))
            .unwrap()
    }

    fn compressed_fixture() -> Vec<u8> {
        let raw = whatsapp_rust::waproto::codec::history_sync_to_vec(&fixture_sync());
        zlib_store(&raw)
    }

    #[test]
    fn history_chunk_imports_chat_and_messages() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        let decoded = decode_history_sync(&compressed_fixture()).expect("chunk decodes");
        assert_eq!(decoded.conversations.len(), 1);
        assert_eq!(import_history_sync(&conn, &sink, &decoded), Ok(2));
        assert_eq!(chat_count(&conn), 1);
        assert_eq!(row_count(&conn), 2);
        let body: String = conn
            .query_row("SELECT body FROM messages WHERE id = 'H1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(body, "hello one");
        let events = sink.0.lock().unwrap().clone();
        assert!(
            events.iter().any(|e| matches!(
                e,
                DomainEvent::Delta(ModelDelta::MessagesInserted { rows: 2, .. })
            )),
            "{events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, DomainEvent::SyncProgress { .. })),
            "{events:?}"
        );
    }

    #[test]
    fn history_chunk_redelivery_inserts_zero_new() {
        let (_dir, conn) = test_db();
        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        let decoded = decode_history_sync(&compressed_fixture()).expect("chunk decodes");
        assert_eq!(import_history_sync(&conn, &sink, &decoded), Ok(2));
        assert_eq!(import_history_sync(&conn, &sink, &decoded), Ok(0));
        assert_eq!(chat_count(&conn), 1);
        assert_eq!(row_count(&conn), 2);
    }

    #[test]
    fn history_chunk_garbage_does_not_decode() {
        assert!(decode_history_sync(b"definitely not a zlib stream").is_none());
        assert!(decode_history_sync(&[]).is_none());
    }

    #[tokio::test]
    async fn history_hooks_withhold_while_not_durable() {
        let hooks = IntakeHooks::new();
        assert_eq!(hooks.import_history_chunk(b"bytes").await, Err(()));
        let key = HistorySyncKey::new("c@s.whatsapp.net", "s@s.whatsapp.net", "N1");
        let meta = HistorySyncMetadata::default();
        assert!(
            HistorySyncDurabilityHook::on_notification(&hooks, &key, &meta, b"bytes")
                .await
                .is_err()
        );
        assert!(
            HistorySyncDurabilityHook::on_compressed_chunk(&hooks, &key, &meta, b"bytes")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn history_hooks_admit_once_durable() {
        let (_dir, conn) = test_db();
        let hooks = IntakeHooks::new();
        hooks.set_db(Arc::new(Mutex::new(conn))).await;
        let key = HistorySyncKey::new("c@s.whatsapp.net", "s@s.whatsapp.net", "N1");
        let meta = HistorySyncMetadata::default();
        assert!(
            HistorySyncDurabilityHook::on_notification(&hooks, &key, &meta, b"bytes")
                .await
                .is_ok()
        );
        assert!(
            HistorySyncDurabilityHook::on_compressed_chunk(&hooks, &key, &meta, b"bytes")
                .await
                .is_ok()
        );
        assert_eq!(
            hooks.import_history_chunk(&compressed_fixture()).await,
            Ok(2)
        );
        // Undecodable bytes admit without rows: redelivery could never fix them.
        assert_eq!(hooks.import_history_chunk(b"garbage").await, Ok(0));
    }

    #[test]
    fn group_update_intake_is_idempotent() {
        use crate::backend::messages::translate::group_update_parts;
        use whatsapp_rust::wacore::stanza::groups::{
            GroupNotificationAction, GroupParticipantInfo,
        };
        let (_dir, conn) = test_db();
        let chat = "123@g.us";
        let update = whatsapp_rust::types::events::GroupUpdate::builder()
            .group_jid(chat.parse().unwrap())
            .timestamp(Timestamp::from_secs(TS).unwrap())
            .is_lid_addressing_mode(false)
            .notification_id("notif-9".to_string())
            .participant("111@s.whatsapp.net".parse().unwrap())
            .action(Box::new(
                GroupNotificationAction::add()
                    .participants(vec![
                        GroupParticipantInfo::builder()
                            .jid("222@s.whatsapp.net".parse().unwrap())
                            .build(),
                    ])
                    .maybe_reason(None)
                    .build(),
            ))
            .build();
        let parts = group_update_parts(&update);
        let first = intake_group_update(&conn, chat, &parts);
        assert!(first.applied);
        assert!(first.system_inserted);
        // Redelivery converges: same state, no second timeline row.
        let second = intake_group_update(&conn, chat, &parts);
        assert!(second.applied);
        assert!(!second.system_inserted);
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE chat = ?1 AND kind = 'system'",
                [chat],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let members = crate::store::groups::list_participants(&conn, chat);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].member, "222@s.whatsapp.net");
    }
}
