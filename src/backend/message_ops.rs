// SPDX-License-Identifier: GPL-3.0-or-later
//! Outgoing message operations, both directions (Task 19).
//!
//! Outgoing: `Command` → [`execute`] → the one `LinkDriver::msg_op` call
//! (faked in tests, `WaLink` live over the crate messaging/reaction/
//! chat-actions facades) → store writer → delta. The phone accepts the
//! mutation first, then the store moves, so an offline tap never pretends
//! the phone knows.
//!
//! Incoming: [`intake`] applies one app-state domain event
//! (`MessageStarred`/`MessageDeleted`) or one [`translate::IntakeOutcome`]
//! to the store, idempotently on re-delivery; the actor re-emits the
//! refresh delta.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use super::history::SharedDb;
use super::translate::IntakeOutcome;
use super::{DomainEvent, EventSink, ModelDelta};
use crate::backend::actor::LinkDriver;
use crate::store::messages::MessageRow;

/// One outgoing message operation on `(chat, target_id)`.
#[derive(Debug, Clone, PartialEq)]
pub enum MsgOp {
    /// Replace our own message's body (edit own only; enforced by the crate).
    Edit { body: String },
    /// Revoke (delete for everyone) the target. Own messages use a sender
    /// revoke; others need group admin rights (server-checked).
    Revoke,
    /// Delete the target for me only (app-state echo converges devices).
    DeleteForMe,
    /// React with `emoji`; empty removes our reaction.
    React { emoji: String },
    /// Forward the target to `to_chat`. Text forwards resend the body;
    /// media forwards relay the CDN blob (T22) — a media row without
    /// CDN coordinates errors explicitly, never degrades to caption text.
    Forward { to_chat: String },
    /// Star (`true`) or unstar the target.
    Star { starred: bool },
    /// Pin (`true`) or unpin the target (T39).
    Pin { pinned: bool },
}

/// CDN coordinates for a media forward (T22): the live session relays
/// the existing blob via `Client::forward_message` instead of
/// re-uploading or degrading to caption text.
#[derive(Debug, Clone)]
pub struct ForwardMedia {
    /// Proto kind (`image`/`video`/`document`/`audio`/`sticker`).
    pub kind: String,
    pub mime: String,
    pub uploaded: crate::backend::media::UploadedMedia,
}

/// Resolved addressing for one op: canonical chat, the target row identity,
/// plus the target's current body (forward resends it as text; media
/// forwards also carry `kind`/`media_id` + CDN coordinates, T22).
#[derive(Debug, Clone)]
pub struct MsgOpCall {
    pub chat: String,
    pub msg_id: String,
    pub sender: String,
    pub from_me: bool,
    pub op: MsgOp,
    pub body: String,
    pub kind: String,
    pub media_id: Option<String>,
    pub forward_media: Option<ForwardMedia>,
}

/// Owned inputs for one op execution (mirrors `send.rs::SendDeps`).
#[derive(Clone)]
pub struct OpDeps {
    pub db: SharedDb,
    pub link: Arc<dyn LinkDriver>,
    pub sink: Arc<dyn EventSink>,
    /// Own JID string for locally-recorded reactions/forwards. Empty falls
    /// back to the target row's sender for own rows.
    pub own_id: String,
}

/// Edit window for own sent text (T20): 15 minutes from `ts`.
pub const EDIT_WINDOW_SECS: i64 = 15 * 60;
/// Delete-for-everyone window for own messages (T20): 48 hours.
pub const DELETE_EVERYONE_WINDOW_SECS: i64 = 48 * 3600;

/// Statuses in which an outbound row is on the phone and mutable (T20).
const SENT_STATUSES: &[&str] = &["sent", "server_ack", "delivered", "read"];

/// `can_edit` guard (T20): own, sent, text, inside the 15-minute
/// window. Revalidated backend-side in [`execute`] before the link.
pub fn can_edit(row: &MessageRow, now: i64) -> bool {
    row.from_me
        && !row.revoked
        && row.kind == "text"
        && SENT_STATUSES.contains(&row.status.as_str())
        && now >= row.ts
        && now - row.ts < EDIT_WINDOW_SECS
}

/// `can_delete_everyone` guard (T20): own messages only inside the
/// window; other people's messages defer to the server (group-admin
/// revoke), so they pass here.
pub fn can_delete_everyone(row: &MessageRow, now: i64) -> bool {
    if !row.from_me {
        return true;
    }
    !row.revoked
        && SENT_STATUSES.contains(&row.status.as_str())
        && now >= row.ts
        && now - row.ts < DELETE_EVERYONE_WINDOW_SECS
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

/// Load the target row for `(chat, target_id)` (canonical chat).
fn target_row(db: &SharedDb, chat: &str, target_id: &str) -> Result<MessageRow, String> {
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    crate::store::messages::message_by_id(&conn, chat, target_id)
        .ok_or_else(|| format!("unknown message {chat}:{target_id}"))
}

/// Resolve the CDN coordinates for a media forward (T22) from the media
/// index row named by `row.media_id`. Voice notes / PTV normalize to the
/// proto kinds the builder accepts (`ptt`→`audio`, `ptv`→`video`); any
/// other kind, a missing media id/row, or missing coordinates is an
/// explicit error — the forward must never degrade to caption text.
fn resolve_forward_media(db: &SharedDb, row: &MessageRow) -> Result<ForwardMedia, String> {
    let media_id = row
        .media_id
        .clone()
        .ok_or_else(|| "cannot forward media: missing media id".to_string())?;
    let kind = match row.kind.as_str() {
        "ptt" => "audio",
        "ptv" => "video",
        other => other,
    };
    if !matches!(kind, "image" | "video" | "document" | "audio" | "sticker") {
        return Err(format!("cannot forward media kind: {}", row.kind));
    }
    let media_row = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::media::get_media(&conn, &media_id)
    }
    .ok_or_else(|| "cannot forward media: missing media row".to_string())?;
    let uploaded = crate::backend::media::uploaded_from_media_row(&media_row)
        .ok_or_else(|| "cannot forward media: missing CDN coordinates".to_string())?;
    Ok(ForwardMedia {
        kind: kind.to_string(),
        mime: media_row.mime,
        uploaded,
    })
}

/// Apply one outgoing op: link first, then the store, then the refresh
/// delta. `Err` leaves the store untouched (the phone never saw it, and the
/// app-state echo will converge later).
pub async fn execute(deps: &OpDeps, chat: &str, target_id: &str, op: MsgOp) -> Result<(), String> {
    let canonical = canonical_chat(&deps.db, chat)?;
    let row = target_row(&deps.db, &canonical, target_id)?;
    // T20 guards, revalidated backend-side before any link call.
    let now = now_secs();
    match &op {
        MsgOp::Edit { .. } if !can_edit(&row, now) => {
            return Err("edit refused: not an own sent text inside the edit window".to_string());
        }
        MsgOp::Revoke if !can_delete_everyone(&row, now) => {
            return Err("delete refused: outside the delete-for-everyone window".to_string());
        }
        MsgOp::Forward { .. } if row.view_once => {
            return Err("cannot forward a view-once message".to_string());
        }
        _ => {}
    }
    // T22: a media forward resolves its CDN coordinates here (the store
    // owns them); missing coordinates refuse before the link call so
    // nothing is sent and nothing is inserted — never caption-as-text.
    let forward_media =
        if matches!(op, MsgOp::Forward { .. }) && (row.media_id.is_some() || row.kind != "text") {
            Some(resolve_forward_media(&deps.db, &row)?)
        } else {
            None
        };
    let call = MsgOpCall {
        chat: canonical.clone(),
        msg_id: target_id.to_string(),
        sender: row.sender.clone(),
        from_me: row.from_me,
        op: op.clone(),
        body: row.body.clone(),
        kind: row.kind.clone(),
        media_id: row.media_id.clone(),
        forward_media,
    };
    // The phone accepts the mutation first; only then does the store move.
    let server_id = deps.link.msg_op(call.clone()).await?;
    let now = now_secs();
    let changed = {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        apply_store(&conn, &call, server_id.as_deref(), &deps.own_id, now)
    };
    if !changed {
        return Ok(());
    }
    match &op {
        MsgOp::Forward { to_chat } => {
            let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
            let canon_to = crate::store::chats::resolve_canonical(&conn, to_chat);
            deps.sink
                .emit(DomainEvent::Delta(ModelDelta::MessagesInserted {
                    chat: canon_to,
                    rows: 1,
                }));
        }
        _ => {
            deps.sink
                .emit(DomainEvent::Delta(ModelDelta::MessageChanged {
                    chat: canonical,
                    msg_id: target_id.to_string(),
                }));
        }
    }
    Ok(())
}

/// Apply one already-executed op to the store (shared by the outgoing path
/// after the link ack and by [`intake`]).
fn apply_store(
    conn: &Connection,
    call: &MsgOpCall,
    server_id: Option<&str>,
    own_id: &str,
    now: i64,
) -> bool {
    use crate::store::messages;
    match &call.op {
        MsgOp::Edit { body } => {
            let kind =
                message_kind(conn, &call.chat, &call.msg_id).unwrap_or_else(|| "text".into());
            messages::apply_edit(conn, &call.chat, &call.msg_id, body, &kind, now)
        }
        MsgOp::Revoke => messages::apply_revoke(conn, &call.chat, &call.msg_id),
        MsgOp::DeleteForMe => messages::delete_message_local(conn, &call.chat, &call.msg_id),
        MsgOp::React { emoji } => {
            // A reaction always authors as us: the explicit own id, else the
            // row's sender (correct for own rows).
            let reactor = if own_id.trim().is_empty() {
                call.sender.clone()
            } else {
                own_id.to_string()
            };
            messages::set_reaction(conn, &call.chat, &call.msg_id, &reactor, emoji, now);
            messages::message_by_id(conn, &call.chat, &call.msg_id).is_some()
        }
        MsgOp::Forward { to_chat } => {
            let Some(server_id) = server_id else {
                return false;
            };
            let canon_to = crate::store::chats::resolve_canonical(conn, to_chat);
            let sender = if own_id.trim().is_empty() {
                call.sender.clone()
            } else {
                own_id.to_string()
            };
            messages::upsert_message(
                conn,
                &MessageRow {
                    chat: canon_to,
                    id: server_id.to_string(),
                    sender,
                    from_me: true,
                    ts: now,
                    server_ts: now,
                    kind: call.kind.clone(),
                    body: call.body.clone(),
                    media_id: call.media_id.clone(),
                    status: "sent".to_string(),
                    ..MessageRow::default()
                },
            )
        }
        MsgOp::Star { starred } => messages::set_starred(conn, &call.chat, &call.msg_id, *starred),
        MsgOp::Pin { pinned } => {
            messages::set_message_pinned(conn, &call.chat, &call.msg_id, *pinned, now)
        }
    }
}

/// Current kind of `(chat, msg_id)`, so edits keep the row's kind (a text
/// edit on a caption keeps rendering that media branch).
fn message_kind(conn: &Connection, chat: &str, msg_id: &str) -> Option<String> {
    crate::store::messages::message_by_id(conn, chat, msg_id).map(|r| r.kind)
}

/// Rebuild the intake outcome for one translated payload (the actor
/// backstop path, where only the `ReceivedMessage` survives).
fn received_outcome(m: &super::ReceivedMessage) -> IntakeOutcome {
    use crate::store::messages::MessageRow;
    match &m.op {
        super::ReceivedOp::Insert => IntakeOutcome::Insert(MessageRow {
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
            view_once: m.view_once,
            content_blob: m.content_blob.clone(),
            status: if m.from_me {
                "sent".to_string()
            } else {
                "delivered".to_string()
            },
            ..MessageRow::default()
        }),
        super::ReceivedOp::Edit { target_id } => IntakeOutcome::Edit {
            chat: m.chat.clone(),
            target_id: target_id.clone(),
            body: m.body.clone(),
            kind: m.kind.clone(),
            ts: m.ts,
        },
        super::ReceivedOp::Revoke { target_id } => IntakeOutcome::Revoke {
            chat: m.chat.clone(),
            target_id: target_id.clone(),
        },
        super::ReceivedOp::React { target_id, emoji } => IntakeOutcome::React {
            chat: m.chat.clone(),
            target_id: target_id.clone(),
            sender: m.sender.clone(),
            emoji: emoji.clone(),
            ts: m.ts,
        },
        super::ReceivedOp::Drop => IntakeOutcome::Drop,
    }
}

/// Apply one translated payload to the store (the actor backstop for paths
/// where the durability hook did not run, e.g. direct event injection).
/// Inserts upsert idempotently; other ops converge in place. Returns the
/// changed `(chat, msg_id)` for non-insert ops, or `None`.
pub fn intake_received(conn: &Connection, m: &super::ReceivedMessage) -> Option<(String, String)> {
    match received_outcome(m) {
        IntakeOutcome::Insert(row) => {
            crate::store::messages::upsert_message(conn, &row);
            None
        }
        outcome => intake_outcome(conn, &outcome),
    }
}

/// Apply one incoming message-ops domain event to the store. Idempotent:
/// re-delivery converges on the same row state. Returns the changed
/// `(chat, msg_id)` for the refresh delta, or `None`.
pub fn intake(conn: &Connection, ev: &DomainEvent) -> Option<(String, String)> {
    use crate::store::messages;
    match ev {
        DomainEvent::MessageStarred {
            chat,
            msg_id,
            starred,
        } => {
            let canon = crate::store::chats::resolve_canonical(conn, chat);
            messages::set_starred(conn, &canon, msg_id, *starred).then(|| (canon, msg_id.clone()))
        }
        DomainEvent::MessageDeleted { chat, msg_id } => {
            let canon = crate::store::chats::resolve_canonical(conn, chat);
            messages::delete_message_local(conn, &canon, msg_id).then(|| (canon, msg_id.clone()))
        }
        _ => None,
    }
}

/// Apply one live intake outcome (edit/revoke/react) to the store.
/// Idempotent on re-delivery; missing targets admit without rows (the
/// receipt already covered the original stanza). Returns the changed
/// `(chat, msg_id)` for the refresh delta, or `None`.
pub fn intake_outcome(conn: &Connection, outcome: &IntakeOutcome) -> Option<(String, String)> {
    use crate::store::messages;
    match outcome {
        IntakeOutcome::Insert(_) => None,
        IntakeOutcome::Edit {
            chat,
            target_id,
            body,
            kind,
            ts,
        } => {
            let canon = crate::store::chats::resolve_canonical(conn, chat);
            messages::apply_edit(conn, &canon, target_id, body, kind, *ts)
                .then(|| (canon, target_id.clone()))
        }
        IntakeOutcome::Revoke { chat, target_id } => {
            let canon = crate::store::chats::resolve_canonical(conn, chat);
            messages::apply_revoke(conn, &canon, target_id).then(|| (canon, target_id.clone()))
        }
        IntakeOutcome::React {
            chat,
            target_id,
            sender,
            emoji,
            ts,
        } => {
            let canon = crate::store::chats::resolve_canonical(conn, chat);
            messages::set_reaction(conn, &canon, target_id, sender, emoji, *ts);
            messages::message_by_id(conn, &canon, target_id).map(|_| (canon, target_id.clone()))
        }
        IntakeOutcome::Drop => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::Mutex;

    use crate::store::chats::ChatRow;
    use crate::store::messages::upsert_message;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn open_db() -> (tempfile::TempDir, SharedDb) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, Arc::new(Mutex::new(conn)))
    }

    fn seed_msg(conn: &Connection, chat: &str, id: &str, body: &str, from_me: bool) {
        crate::store::chats::upsert_chat(
            conn,
            &ChatRow {
                jid: chat.into(),
                kind: "dm".into(),
                ..ChatRow::default()
            },
        );
        upsert_message(
            conn,
            &MessageRow {
                chat: chat.to_string(),
                id: id.to_string(),
                sender: if from_me {
                    "me@s.whatsapp.net".to_string()
                } else {
                    chat.to_string()
                },
                from_me,
                ts: 100,
                server_ts: 100,
                kind: "text".to_string(),
                body: body.to_string(),
                ..Default::default()
            },
        );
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
    struct FakeOps {
        calls: Mutex<Vec<MsgOpCall>>,
        fail: Mutex<bool>,
    }

    #[async_trait]
    impl LinkDriver for FakeOps {
        async fn start(
            &self,
            _paths: &crate::backend::accounts::AccountPaths,
            _key: &crate::backend::keystore::DbKey,
            _mode: Option<crate::backend::messages::PairMode>,
            _events: tokio::sync::mpsc::UnboundedSender<DomainEvent>,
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
        async fn msg_op(&self, call: MsgOpCall) -> Result<Option<String>, String> {
            self.calls.lock().unwrap().push(call.clone());
            if *self.fail.lock().unwrap() {
                return Err("link down".to_string());
            }
            Ok(match &call.op {
                MsgOp::Forward { .. } => Some("SRV1".to_string()),
                _ => None,
            })
        }
    }

    fn deps(db: &SharedDb, link: Arc<FakeOps>) -> (OpDeps, Arc<VecSink>) {
        let sink = Arc::new(VecSink::default());
        (
            OpDeps {
                db: db.clone(),
                link: link as Arc<dyn LinkDriver>,
                sink: sink.clone() as Arc<dyn EventSink>,
                own_id: "me@s.whatsapp.net".to_string(),
            },
            sink,
        )
    }

    #[tokio::test]
    async fn edit_sends_new_body_and_rewrites_row() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            seed_msg(&conn, "c@s.whatsapp.net", "m1", "v1", true);
            conn.execute(
                "UPDATE messages SET ts = ?, server_ts = ?, status = 'sent' WHERE id = 'm1'",
                rusqlite::params![
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64
                        - 60,
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64
                        - 60
                ],
            )
            .unwrap();
        }
        let link = Arc::new(FakeOps::default());
        let (deps, sink) = deps(&db, link.clone());
        execute(
            &deps,
            "c@s.whatsapp.net",
            "m1",
            MsgOp::Edit {
                body: "v2".to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(link.calls.lock().unwrap().len(), 1);
        assert_eq!(
            link.calls.lock().unwrap()[0].op,
            MsgOp::Edit {
                body: "v2".to_string()
            }
        );
        let conn = db.lock().unwrap();
        let row = crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "m1").unwrap();
        assert_eq!(row.body, "v2");
        assert!(row.edited_ts.is_some());
        assert!(sink.0.lock().unwrap().iter().any(|ev| matches!(
            ev,
            DomainEvent::Delta(ModelDelta::MessageChanged { msg_id, .. }) if msg_id == "m1"
        )));
    }

    #[tokio::test]
    async fn revoke_marks_row_revoked() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            seed_msg(&conn, "c@s.whatsapp.net", "m1", "bye", true);
            conn.execute(
                "UPDATE messages SET ts = ?, server_ts = ?, status = 'sent' WHERE id = 'm1'",
                rusqlite::params![
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64
                        - 60,
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64
                        - 60
                ],
            )
            .unwrap();
        }
        let link = Arc::new(FakeOps::default());
        let (deps, _) = deps(&db, link);
        execute(&deps, "c@s.whatsapp.net", "m1", MsgOp::Revoke)
            .await
            .unwrap();
        let conn = db.lock().unwrap();
        let row = crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "m1").unwrap();
        assert!(row.revoked);
    }

    #[tokio::test]
    async fn react_records_emoji_and_empty_removes() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            seed_msg(&conn, "c@s.whatsapp.net", "m1", "hi", false);
        }
        let link = Arc::new(FakeOps::default());
        let (deps, _) = deps(&db, link);
        execute(
            &deps,
            "c@s.whatsapp.net",
            "m1",
            MsgOp::React {
                emoji: "👍".to_string(),
            },
        )
        .await
        .unwrap();
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::messages::reactions_for(&conn, "c@s.whatsapp.net", "m1"),
                vec![("👍".to_string(), 1)]
            );
        }
        execute(
            &deps,
            "c@s.whatsapp.net",
            "m1",
            MsgOp::React {
                emoji: String::new(),
            },
        )
        .await
        .unwrap();
        {
            let conn = db.lock().unwrap();
            assert!(
                crate::store::messages::reactions_for(&conn, "c@s.whatsapp.net", "m1").is_empty()
            );
        }
    }

    #[tokio::test]
    async fn star_and_unstar_flip_flag() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            seed_msg(&conn, "c@s.whatsapp.net", "m1", "keep", false);
        }
        let link = Arc::new(FakeOps::default());
        let (deps, _) = deps(&db, link);
        execute(
            &deps,
            "c@s.whatsapp.net",
            "m1",
            MsgOp::Star { starred: true },
        )
        .await
        .unwrap();
        {
            let conn = db.lock().unwrap();
            assert_eq!(crate::store::messages::starred_messages(&conn, 10).len(), 1);
        }
        execute(
            &deps,
            "c@s.whatsapp.net",
            "m1",
            MsgOp::Star { starred: false },
        )
        .await
        .unwrap();
        {
            let conn = db.lock().unwrap();
            assert!(crate::store::messages::starred_messages(&conn, 10).is_empty());
        }
    }

    #[tokio::test]
    async fn t39_pin_then_unpin_moves_store_column() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            seed_msg(&conn, "c@s.whatsapp.net", "m1", "pin me", false);
        }
        let link = Arc::new(FakeOps::default());
        let (deps, _) = deps(&db, link);
        execute(&deps, "c@s.whatsapp.net", "m1", MsgOp::Pin { pinned: true })
            .await
            .unwrap();
        {
            let conn = db.lock().unwrap();
            let pinned = crate::store::messages::pinned_messages(&conn, 10, 1_700_000_000);
            assert_eq!(
                pinned.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
                ["m1"]
            );
        }
        execute(
            &deps,
            "c@s.whatsapp.net",
            "m1",
            MsgOp::Pin { pinned: false },
        )
        .await
        .unwrap();
        {
            let conn = db.lock().unwrap();
            assert!(crate::store::messages::pinned_messages(&conn, 10, 1_700_000_000).is_empty());
        }
    }

    #[tokio::test]
    async fn delete_for_me_drops_row() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            seed_msg(&conn, "c@s.whatsapp.net", "m1", "gone", false);
        }
        let link = Arc::new(FakeOps::default());
        let (deps, sink) = deps(&db, link);
        execute(&deps, "c@s.whatsapp.net", "m1", MsgOp::DeleteForMe)
            .await
            .unwrap();
        {
            let conn = db.lock().unwrap();
            assert!(
                crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "m1").is_none()
            );
        }
        assert!(sink.0.lock().unwrap().iter().any(|ev| matches!(
            ev,
            DomainEvent::Delta(ModelDelta::MessageChanged { msg_id, .. }) if msg_id == "m1"
        )));
    }

    #[tokio::test]
    async fn forward_inserts_sent_row_in_dest_chat() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            seed_msg(&conn, "a@s.whatsapp.net", "m1", "fwd me", false);
        }
        let link = Arc::new(FakeOps::default());
        let (deps, sink) = deps(&db, link);
        execute(
            &deps,
            "a@s.whatsapp.net",
            "m1",
            MsgOp::Forward {
                to_chat: "b@s.whatsapp.net".to_string(),
            },
        )
        .await
        .unwrap();
        {
            let conn = db.lock().unwrap();
            let row =
                crate::store::messages::message_by_id(&conn, "b@s.whatsapp.net", "SRV1").unwrap();
            assert_eq!(row.body, "fwd me");
            assert_eq!(row.status, "sent");
            assert!(row.from_me);
        }
        assert!(sink.0.lock().unwrap().iter().any(|ev| matches!(
            ev,
            DomainEvent::Delta(ModelDelta::MessagesInserted { chat, rows: 1 }) if chat == "b@s.whatsapp.net"
        )));
    }

    /// T22: forwarding a media row goes by CDN coordinates — the dest
    /// row preserves kind/media_id (never degraded to caption text) and
    /// the link receives the media coordinates for the relay.
    #[tokio::test]
    async fn forward_media_preserves_kind_and_media_id() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            crate::store::chats::upsert_chat(
                &conn,
                &ChatRow {
                    jid: "a@s.whatsapp.net".into(),
                    kind: "dm".into(),
                    ..ChatRow::default()
                },
            );
            crate::store::media::insert_media(
                &conn,
                &crate::store::media::MediaRow {
                    id: "mid-fwd".into(),
                    mime: "image/jpeg".into(),
                    size: 3,
                    sha256: Some(vec![7u8; 32]),
                    enc_sha256: Some(vec![8u8; 32]),
                    direct_path: Some("/enc/orig".into()),
                    media_key: Some(vec![3u8; 32]),
                    state: "remote".into(),
                    ..Default::default()
                },
            );
            upsert_message(
                &conn,
                &MessageRow {
                    chat: "a@s.whatsapp.net".to_string(),
                    id: "img1".to_string(),
                    sender: "a@s.whatsapp.net".to_string(),
                    from_me: false,
                    ts: 100,
                    server_ts: 100,
                    kind: "image".to_string(),
                    body: "caption only".to_string(),
                    media_id: Some("mid-fwd".to_string()),
                    ..Default::default()
                },
            );
        }
        let link = Arc::new(FakeOps::default());
        let (deps, _sink) = deps(&db, link.clone());
        execute(
            &deps,
            "a@s.whatsapp.net",
            "img1",
            MsgOp::Forward {
                to_chat: "b@s.whatsapp.net".to_string(),
            },
        )
        .await
        .unwrap();
        let calls = link.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let fm = calls[0]
            .forward_media
            .as_ref()
            .expect("media forward coords");
        assert_eq!(fm.kind, "image");
        assert_eq!(fm.uploaded.direct_path, "/enc/orig");
        assert_eq!(calls[0].kind, "image");
        assert_eq!(calls[0].media_id.as_deref(), Some("mid-fwd"));
        drop(calls);
        let conn = db.lock().unwrap();
        let row = crate::store::messages::message_by_id(&conn, "b@s.whatsapp.net", "SRV1").unwrap();
        assert_eq!(row.kind, "image", "kind preserved, not degraded to text");
        assert_eq!(row.media_id.as_deref(), Some("mid-fwd"));
        assert_eq!(row.body, "caption only");
    }

    /// T22: a media row without CDN coordinates is refused before the
    /// link — never silently degraded to its caption.
    #[tokio::test]
    async fn forward_media_without_cdn_coords_errors() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            crate::store::chats::upsert_chat(
                &conn,
                &ChatRow {
                    jid: "a@s.whatsapp.net".into(),
                    kind: "dm".into(),
                    ..ChatRow::default()
                },
            );
            crate::store::media::insert_media(
                &conn,
                &crate::store::media::MediaRow {
                    id: "mid-bare".into(),
                    mime: "image/jpeg".into(),
                    size: 3,
                    state: "remote".into(),
                    ..Default::default()
                },
            );
            upsert_message(
                &conn,
                &MessageRow {
                    chat: "a@s.whatsapp.net".to_string(),
                    id: "img2".to_string(),
                    sender: "a@s.whatsapp.net".to_string(),
                    from_me: false,
                    ts: 100,
                    server_ts: 100,
                    kind: "image".to_string(),
                    body: "caption only".to_string(),
                    media_id: Some("mid-bare".to_string()),
                    ..Default::default()
                },
            );
        }
        let link = Arc::new(FakeOps::default());
        let (deps, _sink) = deps(&db, link.clone());
        let err = execute(
            &deps,
            "a@s.whatsapp.net",
            "img2",
            MsgOp::Forward {
                to_chat: "b@s.whatsapp.net".to_string(),
            },
        )
        .await
        .unwrap_err();
        assert!(err.contains("media"), "{err}");
        assert!(link.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn op_on_unknown_message_touches_nothing() {
        let (_dir, db) = open_db();
        let link = Arc::new(FakeOps::default());
        let (deps, _) = deps(&db, link.clone());
        assert!(
            execute(&deps, "c@s.whatsapp.net", "nope", MsgOp::Revoke)
                .await
                .is_err()
        );
        assert!(link.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn link_failure_leaves_store_untouched() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            seed_msg(&conn, "c@s.whatsapp.net", "m1", "v1", true);
            conn.execute(
                "UPDATE messages SET ts = ?, server_ts = ?, status = 'sent' WHERE id = 'm1'",
                rusqlite::params![
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64
                        - 60,
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64
                        - 60
                ],
            )
            .unwrap();
        }
        let link = Arc::new(FakeOps {
            calls: Mutex::new(Vec::new()),
            fail: Mutex::new(true),
        });
        let (deps, _) = deps(&db, link);
        assert!(
            execute(
                &deps,
                "c@s.whatsapp.net",
                "m1",
                MsgOp::Edit {
                    body: "v2".to_string()
                },
            )
            .await
            .is_err()
        );
        let conn = db.lock().unwrap();
        let row = crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "m1").unwrap();
        assert_eq!(row.body, "v1");
        assert_eq!(row.edited_ts, None);
    }

    #[test]
    fn intake_star_and_delete_converge_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_msg(&conn, "c@s.whatsapp.net", "m1", "keep", false);
        let star = DomainEvent::MessageStarred {
            chat: "c@s.whatsapp.net".to_string(),
            msg_id: "m1".to_string(),
            starred: true,
        };
        assert_eq!(
            intake(&conn, &star),
            Some(("c@s.whatsapp.net".to_string(), "m1".to_string()))
        );
        // Redelivery converges.
        assert_eq!(
            intake(&conn, &star),
            Some(("c@s.whatsapp.net".to_string(), "m1".to_string()))
        );
        assert_eq!(crate::store::messages::starred_messages(&conn, 10).len(), 1);
        let del = DomainEvent::MessageDeleted {
            chat: "c@s.whatsapp.net".to_string(),
            msg_id: "m1".to_string(),
        };
        assert_eq!(
            intake(&conn, &del),
            Some(("c@s.whatsapp.net".to_string(), "m1".to_string()))
        );
        // Second delivery finds nothing to do (row already gone): no delta.
        assert_eq!(intake(&conn, &del), None);
        assert!(crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "m1").is_none());
    }

    #[test]
    fn backstop_insert_preserves_rich_row_parts() {
        // Task 20 rich rows (poll/event/location/contact/view-once) carry
        // `view_once` + `content_blob`; the actor backstop (direct event
        // injection, hook did not run) must persist them, not defaults.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "c@s.whatsapp.net".into(),
                kind: "dm".into(),
                ..ChatRow::default()
            },
        );
        let blob = crate::backend::structured::poll_blob(&["A".to_string(), "B".to_string()]);
        let m = crate::backend::messages::ReceivedMessage {
            chat: "c@s.whatsapp.net".to_string(),
            msg_id: "poll1".to_string(),
            sender: "a@s.whatsapp.net".to_string(),
            from_me: false,
            ts: 200,
            kind: "poll".to_string(),
            body: "Q?".to_string(),
            media_id: None,
            quoted_id: None,
            push_name: String::new(),
            view_once: true,
            is_mention: false,
            content_blob: Some(blob.clone()),
            op: crate::backend::messages::ReceivedOp::Insert,
        };
        assert_eq!(intake_received(&conn, &m), None);
        let row =
            crate::store::messages::message_by_id(&conn, "c@s.whatsapp.net", "poll1").unwrap();
        assert!(row.view_once);
        assert_eq!(row.content_blob, Some(blob));
    }

    /// W4 edge (T20): `can_edit` boundary — 14:59 (899s) inside the
    /// 15-minute window is editable; exactly 15:00 (900s) is refused.
    #[test]
    fn can_edit_boundary_1459_ok_1500_refused() {
        let row = MessageRow {
            from_me: true,
            kind: "text".to_string(),
            status: "sent".to_string(),
            ts: 10_000,
            ..MessageRow::default()
        };
        assert!(can_edit(&row, 10_000));
        assert!(can_edit(&row, 10_000 + 899), "14:59 must be editable");
        assert!(!can_edit(&row, 10_000 + 900), "15:00 must be refused");
        assert!(!can_edit(&row, 10_000 + 901));
        // Before the message existed is never editable either.
        assert!(!can_edit(&row, 9_999));
    }

    /// W4 edge (T20): forwarding a view-once row is refused at the
    /// origin — no link call (nothing sent), no destination row.
    #[tokio::test]
    async fn forward_view_once_row_refused_without_send() {
        let (_dir, db) = open_db();
        {
            let conn = db.lock().unwrap();
            crate::store::chats::upsert_chat(
                &conn,
                &ChatRow {
                    jid: "a@s.whatsapp.net".into(),
                    kind: "dm".into(),
                    ..ChatRow::default()
                },
            );
            upsert_message(
                &conn,
                &MessageRow {
                    chat: "a@s.whatsapp.net".to_string(),
                    id: "vo1".to_string(),
                    sender: "a@s.whatsapp.net".to_string(),
                    from_me: false,
                    ts: 100,
                    server_ts: 100,
                    kind: "image".to_string(),
                    body: String::new(),
                    view_once: true,
                    ..Default::default()
                },
            );
        }
        let link = Arc::new(FakeOps::default());
        let (deps, _sink) = deps(&db, link.clone());
        let err = execute(
            &deps,
            "a@s.whatsapp.net",
            "vo1",
            MsgOp::Forward {
                to_chat: "b@s.whatsapp.net".to_string(),
            },
        )
        .await
        .unwrap_err();
        assert!(err.contains("view-once"), "{err}");
        assert!(
            link.calls.lock().unwrap().is_empty(),
            "view-once forward must never reach the link"
        );
        let conn = db.lock().unwrap();
        assert!(
            crate::store::messages::message_by_id(&conn, "b@s.whatsapp.net", "SRV1").is_none(),
            "no destination row may be inserted"
        );
    }
}
