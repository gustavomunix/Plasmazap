// SPDX-License-Identifier: GPL-3.0-or-later
//! Labels and quick replies backend (Task 31, P5-5 backend).
//!
//! Outgoing: `Command` → the per-operation fns below → the one
//! `LinkDriver::label_op` call (`WaLink` live over
//! `client.labels()`/`client.quick_replies()`, faked in tests) → store
//! writer → `LabelsChanged`/`QuickRepliesChanged` delta. The phone
//! accepts the mutation first, then the store moves, so an offline tap
//! never pretends the phone knows (same order as `chat_actions`).
//!
//! Incoming: the `on_*_update` intake fns apply one crate app-state
//! event to the store idempotently; `session.rs` routes a `Some` delta
//! onto the ordinary delta path. Verified against the pinned crate
//! checkout (`f326af6`, tag v0.8.0): `Labels::create_label`
//! (`features/labels.rs:287`) is documented as an upsert — "both
//! creates a new label and renames/recolors an existing one" — so
//! create-with-an-existing-id DOES update; rename is in, not out.
//! (The labs checkout has a newer guarded API; the pin does not.)
//! `color`
//! on the wire is a palette index (`i32`, `0..=21`); the `Command` and
//! the store carry it as decimal text.
//!
//! Never logs label names, shortcuts or quick-reply bodies (user
//! content) — only the operation kind and link error strings, which
//! carry no user data.

use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};
use crate::store::labels::{self, LabelRow, QuickReplyRow};

/// One outgoing label/quick-reply mutation for the link. `color` is the
/// parsed palette index; `SetChatLabels` carries the diff against the
/// stored set (`add`/`remove` label ids, both possibly empty only when
/// the caller already filtered no-ops).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelOp {
    Create {
        id: String,
        name: String,
        color: i32,
    },
    Delete {
        id: String,
    },
    SetChatLabels {
        jid: String,
        add: Vec<String>,
        remove: Vec<String>,
    },
    SetQuickReply {
        id: String,
        shortcut: String,
        body: String,
    },
    DeleteQuickReply {
        id: String,
    },
}

impl LabelOp {
    fn kind(&self) -> &'static str {
        match self {
            LabelOp::Create { .. } => "create-label",
            LabelOp::Delete { .. } => "delete-label",
            LabelOp::SetChatLabels { .. } => "set-chat-labels",
            LabelOp::SetQuickReply { .. } => "set-quick-reply",
            LabelOp::DeleteQuickReply { .. } => "delete-quick-reply",
        }
    }
}

/// Parse the command/store palette text into the wire index. Anything
/// unparsable rides as `0` (the crate's first palette slot), never an
/// invented index.
fn color_index(color: &str) -> i32 {
    color.trim().parse::<i32>().unwrap_or(0)
}

/// Canonicalise a chat JID against the store (events/commands may carry
/// the `@lid` side). `Err` touches nothing and never echoes the JID.
fn canonical_chat(db: &SharedDb, chat: &str) -> Result<String, ErrorCode> {
    if chat.parse::<whatsapp_rust::Jid>().is_err() {
        return Err(ErrorCode::Internal);
    }
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    Ok(crate::store::chats::resolve_canonical(&conn, chat))
}

async fn link_op(link: &Arc<dyn LinkDriver>, op: LabelOp) -> Result<(), ErrorCode> {
    let kind = op.kind();
    link.label_op(op).await.map_err(|e| {
        log::warn!("label op {kind} failed: {e}");
        ErrorCode::Link
    })
}

/// Create a label, or rename/recolor the one with `id` (the crate's
/// create is an upsert by id). Link first, then the store.
pub async fn create_label(
    link: &Arc<dyn LinkDriver>,
    db: &SharedDb,
    id: &str,
    name: &str,
    color: &str,
) -> Result<Option<ModelDelta>, ErrorCode> {
    if id.is_empty() || name.trim().is_empty() {
        return Err(ErrorCode::Internal);
    }
    let color = color_index(color);
    link_op(
        link,
        LabelOp::Create {
            id: id.to_string(),
            name: name.to_string(),
            color,
        },
    )
    .await?;
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    labels::upsert_label(
        &conn,
        &LabelRow {
            id: id.to_string(),
            name: name.to_string(),
            color: color.to_string(),
            deleted: false,
        },
    );
    Ok(Some(ModelDelta::LabelsChanged))
}

/// Delete a label on the phone, then locally (soft-delete + association
/// prune in the store writer).
pub async fn delete_label(
    link: &Arc<dyn LinkDriver>,
    db: &SharedDb,
    label_id: &str,
) -> Result<Option<ModelDelta>, ErrorCode> {
    if label_id.is_empty() {
        return Err(ErrorCode::Internal);
    }
    link_op(
        link,
        LabelOp::Delete {
            id: label_id.to_string(),
        },
    )
    .await?;
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    labels::delete_label(&conn, label_id);
    Ok(Some(ModelDelta::LabelsChanged))
}

/// Replace the label set of `jid` with `label_ids`: the link sees only
/// the diff against the stored set (skipped entirely when empty), then
/// the store moves to the full desired set.
pub async fn apply_chat_labels(
    link: &Arc<dyn LinkDriver>,
    db: &SharedDb,
    jid: &str,
    label_ids: &[String],
) -> Result<Option<ModelDelta>, ErrorCode> {
    let canonical = canonical_chat(db, jid)?;
    let (add, remove) = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        let current = labels::chat_label_ids(&conn, &canonical);
        let mut desired: Vec<String> = Vec::new();
        for id in label_ids {
            if !id.is_empty() && !desired.contains(id) {
                desired.push(id.clone());
            }
        }
        let add: Vec<String> = desired
            .iter()
            .filter(|id| !current.contains(id))
            .cloned()
            .collect();
        let remove: Vec<String> = current
            .iter()
            .filter(|id| !desired.contains(id))
            .cloned()
            .collect();
        (add, remove)
    };
    if !add.is_empty() || !remove.is_empty() {
        link_op(
            link,
            LabelOp::SetChatLabels {
                jid: canonical.clone(),
                add,
                remove,
            },
        )
        .await?;
    }
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    labels::set_chat_labels(&conn, &canonical, label_ids);
    Ok(Some(ModelDelta::LabelsChanged))
}

/// Create or edit one quick reply (the crate upserts by id). Link
/// first, then the store. Shortcut/body are user content: never logged.
pub async fn set_quick_reply(
    link: &Arc<dyn LinkDriver>,
    db: &SharedDb,
    id: &str,
    shortcut: &str,
    body: &str,
) -> Result<Option<ModelDelta>, ErrorCode> {
    if id.is_empty() || shortcut.is_empty() || body.is_empty() {
        return Err(ErrorCode::Internal);
    }
    link_op(
        link,
        LabelOp::SetQuickReply {
            id: id.to_string(),
            shortcut: shortcut.to_string(),
            body: body.to_string(),
        },
    )
    .await?;
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    labels::quick_reply_upsert(
        &conn,
        &QuickReplyRow {
            id: id.to_string(),
            shortcut: shortcut.to_string(),
            body: body.to_string(),
        },
    );
    Ok(Some(ModelDelta::QuickRepliesChanged))
}

/// Delete one quick reply on the phone, then locally.
pub async fn delete_quick_reply(
    link: &Arc<dyn LinkDriver>,
    db: &SharedDb,
    id: &str,
) -> Result<Option<ModelDelta>, ErrorCode> {
    if id.is_empty() {
        return Err(ErrorCode::Internal);
    }
    link_op(link, LabelOp::DeleteQuickReply { id: id.to_string() }).await?;
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    labels::quick_reply_delete(&conn, id);
    Ok(Some(ModelDelta::QuickRepliesChanged))
}

/// Handle one labels command (`CreateLabel`, `DeleteLabel`,
/// `ApplyChatLabels`, `SetQuickReply`, `DeleteQuickReply`). Async
/// because the link call is: the actor awaits it and rides the ordinary
/// `dispatch_w4` result path (`Ok(Some(delta))` → delta event, `Err` →
/// explicit `Error` event, never silent).
pub async fn handle_command(
    cmd: Command,
    link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    let Some(db) = store else {
        return Err(ErrorCode::Storage);
    };
    match cmd {
        Command::CreateLabel {
            id, name, color, ..
        } => create_label(link, db, &id, &name, &color).await,
        Command::DeleteLabel { label_id } => delete_label(link, db, &label_id).await,
        Command::ApplyChatLabels { jid, label_ids } => {
            apply_chat_labels(link, db, &jid, &label_ids).await
        }
        Command::SetQuickReply { id, shortcut, body } => {
            set_quick_reply(link, db, &id, &shortcut, &body).await
        }
        Command::DeleteQuickReply { id } => delete_quick_reply(link, db, &id).await,
        _ => Err(ErrorCode::Unsupported),
    }
}

/// `LabelEditUpdate` intake: upsert the definition (missing name/color
/// preserve the stored values), or soft-delete on `deleted`. Replay
/// converges: an unchanged row reports no delta.
pub fn on_label_edit_update(
    ev: &whatsapp_rust::types::events::LabelEditUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    let moved = if ev.action.deleted == Some(true) {
        labels::delete_label(&conn, &ev.label_id)
    } else {
        let existing = labels::get_label(&conn, &ev.label_id);
        let row = LabelRow {
            id: ev.label_id.clone(),
            name: ev
                .action
                .name
                .clone()
                .or_else(|| existing.as_ref().map(|r| r.name.clone()))
                .unwrap_or_default(),
            color: ev
                .action
                .color
                .map(|c| c.to_string())
                .or_else(|| existing.as_ref().map(|r| r.color.clone()))
                .unwrap_or_default(),
            deleted: false,
        };
        labels::upsert_label(&conn, &row)
    };
    moved.then_some(ModelDelta::LabelsChanged)
}

/// `LabelAssociationUpdate` intake: add/remove one chat association
/// against the stored set. Replay converges with no delta.
pub fn on_label_association_update(
    ev: &whatsapp_rust::types::events::LabelAssociationUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let labeled = ev.action.labeled?;
    let chat = ev.chat_jid.to_string();
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    let mut ids = labels::chat_label_ids(&conn, &chat);
    if labeled {
        if !ids.contains(&ev.label_id) {
            ids.push(ev.label_id.clone());
        }
    } else {
        ids.retain(|id| id != &ev.label_id);
    }
    labels::set_chat_labels(&conn, &chat, &ids).then_some(ModelDelta::LabelsChanged)
}

/// `MessageLabelAssociationUpdate` intake: add/remove one
/// message association. Replay converges with no delta.
pub fn on_message_label_association_update(
    ev: &whatsapp_rust::types::events::MessageLabelAssociationUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let labeled = ev.action.labeled?;
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    labels::set_message_label(
        &conn,
        &ev.chat_jid.to_string(),
        &ev.message_id,
        &ev.label_id,
        labeled,
    )
    .then_some(ModelDelta::LabelsChanged)
}

/// `QuickReplyUpdate` intake: upsert (missing fields preserve the
/// stored values), or delete on `deleted`. Replay converges.
pub fn on_quick_reply_update(
    ev: &whatsapp_rust::types::events::QuickReplyUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    let moved = if ev.action.deleted == Some(true) {
        labels::quick_reply_delete(&conn, &ev.id)
    } else {
        let existing = labels::quick_reply_get(&conn, &ev.id);
        let row = QuickReplyRow {
            id: ev.id.clone(),
            shortcut: ev
                .action
                .shortcut
                .clone()
                .or_else(|| existing.as_ref().map(|r| r.shortcut.clone()))
                .unwrap_or_default(),
            body: ev
                .action
                .message
                .clone()
                .or_else(|| existing.as_ref().map(|r| r.body.clone()))
                .unwrap_or_default(),
        };
        labels::quick_reply_upsert(&conn, &row)
    };
    moved.then_some(ModelDelta::QuickRepliesChanged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::accounts::AccountPaths;
    use crate::backend::messages::PairMode;
    use crate::store::labels::{LabelRow, QuickReplyRow};
    use async_trait::async_trait;
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn open_db() -> (tempfile::TempDir, SharedDb) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, Arc::new(Mutex::new(conn)))
    }

    #[derive(Default)]
    struct FakeLink {
        calls: Mutex<Vec<LabelOp>>,
        fail: Mutex<bool>,
    }

    #[async_trait]
    impl LinkDriver for FakeLink {
        async fn start(
            &self,
            _paths: &AccountPaths,
            _key: &crate::backend::keystore::DbKey,
            _mode: Option<PairMode>,
            _events: mpsc::UnboundedSender<crate::backend::messages::DomainEvent>,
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
        async fn label_op(&self, op: LabelOp) -> Result<(), String> {
            self.calls.lock().unwrap().push(op);
            if *self.fail.lock().unwrap() {
                return Err("link down".to_string());
            }
            Ok(())
        }
    }

    fn handle(
        cmd: Command,
        link: &Arc<FakeLink>,
        db: &SharedDb,
    ) -> impl Future<Output = Result<Option<ModelDelta>, ErrorCode>> {
        let link: Arc<dyn LinkDriver> = link.clone();
        let store = Some(db.clone());
        async move { handle_command(cmd, &link, &store).await }
    }

    #[tokio::test]
    async fn label_crud_mock() {
        let (_dir, db) = open_db();
        let link = Arc::new(FakeLink::default());
        // Create → view.
        let out = handle(
            Command::CreateLabel {
                req_id: 1,
                id: "1".into(),
                name: "Work".into(),
                color: "3".into(),
            },
            &link,
            &db,
        )
        .await;
        assert_eq!(out, Ok(Some(ModelDelta::LabelsChanged)));
        assert_eq!(
            *link.calls.lock().unwrap(),
            [LabelOp::Create {
                id: "1".into(),
                name: "Work".into(),
                color: 3
            }]
        );
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::labels::list_labels(&conn),
                [LabelRow {
                    id: "1".into(),
                    name: "Work".into(),
                    color: "3".into(),
                    deleted: false,
                }]
            );
        }
        // Rename/recolor: create with the existing id updates (crate write_label).
        handle(
            Command::CreateLabel {
                req_id: 2,
                id: "1".into(),
                name: "Job".into(),
                color: "4".into(),
            },
            &link,
            &db,
        )
        .await
        .unwrap();
        {
            let conn = db.lock().unwrap();
            let labels = crate::store::labels::list_labels(&conn);
            assert_eq!(labels.len(), 1);
            assert_eq!(labels[0].name, "Job");
            assert_eq!(labels[0].color, "4");
        }
        // Apply to a chat.
        db.lock()
            .unwrap()
            .execute("INSERT INTO chats(jid) VALUES ('a@s.whatsapp.net')", [])
            .unwrap();
        let out = handle(
            Command::ApplyChatLabels {
                jid: "a@s.whatsapp.net".into(),
                label_ids: vec!["1".into()],
            },
            &link,
            &db,
        )
        .await;
        assert_eq!(out, Ok(Some(ModelDelta::LabelsChanged)));
        assert!(link.calls.lock().unwrap().iter().any(|op| matches!(
            op,
            LabelOp::SetChatLabels { jid, add, remove }
                if jid == "a@s.whatsapp.net" && add == &vec!["1".to_string()] && remove.is_empty()
        )));
        {
            let conn = db.lock().unwrap();
            let got = crate::store::labels::labels_for_chat(&conn, "a@s.whatsapp.net");
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].name, "Job");
        }
        // Delete → gone everywhere locally.
        let out = handle(
            Command::DeleteLabel {
                label_id: "1".into(),
            },
            &link,
            &db,
        )
        .await;
        assert_eq!(out, Ok(Some(ModelDelta::LabelsChanged)));
        let conn = db.lock().unwrap();
        assert!(crate::store::labels::list_labels(&conn).is_empty());
        assert!(crate::store::labels::labels_for_chat(&conn, "a@s.whatsapp.net").is_empty());
    }

    #[tokio::test]
    async fn label_link_failure_leaves_store_untouched() {
        let (_dir, db) = open_db();
        let link = Arc::new(FakeLink {
            fail: Mutex::new(true),
            ..Default::default()
        });
        let out = handle(
            Command::CreateLabel {
                req_id: 1,
                id: "1".into(),
                name: "Work".into(),
                color: "3".into(),
            },
            &link,
            &db,
        )
        .await;
        assert_eq!(out, Err(ErrorCode::Link));
        assert!(crate::store::labels::list_labels(&db.lock().unwrap()).is_empty());
    }

    #[test]
    fn label_events_idempotent() {
        use whatsapp_rust::types::events::{
            LabelAssociationUpdate, LabelEditUpdate, MessageLabelAssociationUpdate,
        };
        use whatsapp_rust::waproto::whatsapp::sync_action_value::{
            LabelAssociationAction, LabelEditAction,
        };
        let (_dir, db) = open_db();
        let ts = whatsapp_rust::wacore::time::now_utc();
        let mut edit_action = LabelEditAction::default();
        edit_action.name = Some("Trips".into());
        edit_action.color = Some(7);
        edit_action.deleted = Some(false);
        let edit = LabelEditUpdate::builder()
            .label_id("5".to_string())
            .timestamp(ts)
            .action(Box::new(edit_action))
            .from_full_sync(false)
            .build();
        assert_eq!(
            on_label_edit_update(&edit, &db),
            Some(ModelDelta::LabelsChanged)
        );
        // Replayed delivery: no duplicate, no delta.
        assert_eq!(on_label_edit_update(&edit, &db), None);
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::labels::list_labels(&conn),
                [LabelRow {
                    id: "5".into(),
                    name: "Trips".into(),
                    color: "7".into(),
                    deleted: false,
                }]
            );
        }

        fn labeled_action() -> LabelAssociationAction {
            let mut action = LabelAssociationAction::default();
            action.labeled = Some(true);
            action
        }

        let chat: whatsapp_rust::Jid = "a@s.whatsapp.net".parse().unwrap();
        let assoc = LabelAssociationUpdate::builder()
            .label_id("5".to_string())
            .chat_jid(chat)
            .timestamp(ts)
            .action(Box::new(labeled_action()))
            .from_full_sync(false)
            .build();
        assert_eq!(
            on_label_association_update(&assoc, &db),
            Some(ModelDelta::LabelsChanged)
        );
        assert_eq!(on_label_association_update(&assoc, &db), None);
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::labels::chat_label_ids(&conn, "a@s.whatsapp.net"),
                ["5".to_string()]
            );
        }
        let massoc = MessageLabelAssociationUpdate::builder()
            .label_id("5".to_string())
            .chat_jid("a@s.whatsapp.net".parse().unwrap())
            .message_id("m1".to_string())
            .timestamp(ts)
            .action(Box::new(labeled_action()))
            .from_full_sync(false)
            .build();
        assert_eq!(
            on_message_label_association_update(&massoc, &db),
            Some(ModelDelta::LabelsChanged)
        );
        assert_eq!(on_message_label_association_update(&massoc, &db), None);
        let conn = db.lock().unwrap();
        assert_eq!(
            crate::store::labels::message_label_ids(&conn, "a@s.whatsapp.net", "m1"),
            ["5".to_string()]
        );
    }

    #[tokio::test]
    async fn quick_reply_set_delete_mock() {
        let (_dir, db) = open_db();
        let link = Arc::new(FakeLink::default());
        let out = handle(
            Command::SetQuickReply {
                id: "7".into(),
                shortcut: "/hi".into(),
                body: "Hello there".into(),
            },
            &link,
            &db,
        )
        .await;
        assert_eq!(out, Ok(Some(ModelDelta::QuickRepliesChanged)));
        assert_eq!(
            *link.calls.lock().unwrap(),
            [LabelOp::SetQuickReply {
                id: "7".into(),
                shortcut: "/hi".into(),
                body: "Hello there".into(),
            }]
        );
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::labels::quick_reply_list(&conn),
                [QuickReplyRow {
                    id: "7".into(),
                    shortcut: "/hi".into(),
                    body: "Hello there".into(),
                }]
            );
        }
        // Edit through the same upsert.
        handle(
            Command::SetQuickReply {
                id: "7".into(),
                shortcut: "/hi".into(),
                body: "Hello!".into(),
            },
            &link,
            &db,
        )
        .await
        .unwrap();
        {
            let conn = db.lock().unwrap();
            let list = crate::store::labels::quick_reply_list(&conn);
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].body, "Hello!");
        }
        let out = handle(Command::DeleteQuickReply { id: "7".into() }, &link, &db).await;
        assert_eq!(out, Ok(Some(ModelDelta::QuickRepliesChanged)));
        assert!(crate::store::labels::quick_reply_list(&db.lock().unwrap()).is_empty());
    }
}
