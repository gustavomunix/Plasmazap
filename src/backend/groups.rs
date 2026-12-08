// SPDX-License-Identifier: GPL-3.0-or-later
//! Outgoing group operations, both directions (Task 21, P4-1).
//!
//! Outgoing: `Command` → [`execute`]/[`create`]/[`invite_link`]/[`join`] → the
//! `LinkDriver::group_*` calls (faked in tests, `WaLink` live over
//! `client.groups()`) → store writers → delta. The phone accepts the
//! mutation first, then the store moves, so an offline tap never pretends
//! the phone knows.
//!
//! Incoming: [`super::history::intake_group_update`] applies one typed
//! `GroupUpdate` to the store, idempotently on re-delivery.

use std::sync::Arc;

use super::history::SharedDb;
use super::{DomainEvent, EventSink, ModelDelta};
use crate::backend::actor::LinkDriver;

/// One outgoing group membership/metadata mutation.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupMutation {
    AddMembers(Vec<String>),
    RemoveMembers(Vec<String>),
    Promote(Vec<String>),
    Demote(Vec<String>),
    Subject(String),
    /// `None` deletes the description.
    Description(Option<String>),
    Announce(bool),
    Locked(bool),
    Leave,
}

/// Owned inputs for one group execution (mirrors `chat_actions::ActionDeps`).
#[derive(Clone)]
pub struct GroupDeps {
    pub db: SharedDb,
    pub link: Arc<dyn LinkDriver>,
    pub sink: Arc<dyn EventSink>,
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

/// Apply one outgoing mutation: link first, then the store, then the refresh
/// delta. `Err` leaves the store untouched (the phone never saw it, and the
/// group notification echo will converge later).
pub async fn execute(deps: &GroupDeps, chat: &str, mutation: GroupMutation) -> Result<(), String> {
    let canonical = canonical_chat(&deps.db, chat)?;
    deps.link
        .group_mutate(canonical.clone(), mutation.clone())
        .await?;
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        apply_mutation(&conn, &canonical, &mutation);
    }
    deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
        jid: canonical,
    }));
    Ok(())
}

/// Apply one already-executed mutation to the store (shared by the outgoing
/// path after the link ack).
fn apply_mutation(conn: &rusqlite::Connection, jid: &str, mutation: &GroupMutation) {
    use crate::store::groups;
    match mutation {
        GroupMutation::AddMembers(members) => {
            for m in members {
                groups::upsert_participant(conn, jid, m, "member");
            }
        }
        GroupMutation::RemoveMembers(members) => {
            for m in members {
                groups::remove_participant(conn, jid, m);
            }
        }
        GroupMutation::Promote(members) => {
            for m in members {
                groups::upsert_participant(conn, jid, m, "admin");
            }
        }
        GroupMutation::Demote(members) => {
            for m in members {
                groups::upsert_participant(conn, jid, m, "member");
            }
        }
        GroupMutation::Subject(subject) => {
            groups::ensure_group(conn, jid);
            groups::set_subject(conn, jid, subject);
        }
        GroupMutation::Description(description) => {
            groups::ensure_group(conn, jid);
            groups::set_description(conn, jid, description.as_deref().unwrap_or(""));
        }
        GroupMutation::Announce(announce) => {
            groups::ensure_group(conn, jid);
            groups::set_flags(conn, jid, Some(*announce), None);
        }
        GroupMutation::Locked(locked) => {
            groups::ensure_group(conn, jid);
            groups::set_flags(conn, jid, None, Some(*locked));
        }
        // Leaving keeps history: the row, its messages and its member list
        // stay until the phone's own notification removes us.
        GroupMutation::Leave => {}
    }
}

/// Create a group on the phone, then persist its metadata, member and chat
/// rows. Returns the new group JID.
pub async fn create(
    deps: &GroupDeps,
    subject: &str,
    participants: &[String],
) -> Result<String, String> {
    let subject = subject.trim();
    if subject.is_empty() {
        return Err("group subject is empty".to_string());
    }
    let jid = deps
        .link
        .create_group(subject.to_string(), participants.to_vec())
        .await?;
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::groups::upsert_group(
            &conn,
            &crate::store::groups::GroupMeta {
                jid: jid.clone(),
                subject: subject.to_string(),
                ..Default::default()
            },
        );
        for m in participants {
            crate::store::groups::upsert_participant(&conn, &jid, m, "member");
        }
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: jid.clone(),
                kind: "group".to_string(),
                name: subject.to_string(),
                ..Default::default()
            },
        );
    }
    deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
        jid: jid.clone(),
    }));
    Ok(jid)
}

/// Fetch the invite link for `chat` from the phone. Transient (shown for
/// copy/share, never stored).
pub async fn invite_link(deps: &GroupDeps, chat: &str) -> Result<String, String> {
    let canonical = canonical_chat(&deps.db, chat)?;
    deps.link.group_invite_link(canonical).await
}

/// Join a group by invite code, then persist a stub row for it. Returns the
/// joined group JID.
pub async fn join(deps: &GroupDeps, code: &str) -> Result<String, String> {
    let code = code.trim();
    if code.is_empty() {
        return Err("invite code is empty".to_string());
    }
    let jid = deps.link.join_group(code.to_string()).await?;
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::groups::ensure_group(&conn, &jid);
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: jid.clone(),
                kind: "group".to_string(),
                ..Default::default()
            },
        );
    }
    deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
        jid: jid.clone(),
    }));
    Ok(jid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    use crate::backend::accounts::AccountPaths;
    use crate::backend::messages::PairMode;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn open_deps(link: Arc<dyn LinkDriver>) -> (tempfile::TempDir, GroupDeps) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let sink = Arc::new(VecSink::default());
        (
            dir,
            GroupDeps {
                db: Arc::new(Mutex::new(conn)),
                link,
                sink,
            },
        )
    }

    #[derive(Default)]
    struct VecSink {
        events: Mutex<Vec<DomainEvent>>,
    }

    impl EventSink for VecSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.events.lock().unwrap().push(ev);
            true
        }
    }

    /// Fake phone: creates one canned group, serves its invite, admits joins.
    #[derive(Default)]
    struct FakeGroups {
        mutations: Mutex<Vec<(String, GroupMutation)>>,
    }

    #[async_trait]
    impl LinkDriver for FakeGroups {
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
        async fn create_group(
            &self,
            subject: String,
            _participants: Vec<String>,
        ) -> Result<String, String> {
            assert!(!subject.is_empty());
            Ok("created@g.us".to_string())
        }
        async fn group_mutate(&self, chat: String, mutation: GroupMutation) -> Result<(), String> {
            self.mutations.lock().unwrap().push((chat, mutation));
            Ok(())
        }
        async fn group_invite_link(&self, chat: String) -> Result<String, String> {
            assert_eq!(chat, "created@g.us");
            Ok("https://chat.whatsapp.com/AbCdEf012345".to_string())
        }
        async fn join_group(&self, code: String) -> Result<String, String> {
            assert!(code.contains("AbCdEf012345"), "code: {code}");
            Ok("created@g.us".to_string())
        }
    }

    #[tokio::test]
    async fn create_invite_join_flow_against_fake_link() {
        let (_dir, deps) = open_deps(Arc::new(FakeGroups::default()));
        // Create persists the group, its member and its chat row.
        let jid = create(&deps, "Hiking club", &["222@s.whatsapp.net".to_string()])
            .await
            .expect("create");
        assert_eq!(jid, "created@g.us");
        // Invite serves the link for the created group.
        let link = invite_link(&deps, &jid).await.expect("invite");
        assert!(link.starts_with("https://chat.whatsapp.com/"));
        // Join by code converges on the same group row (no duplicate).
        let code = link.rsplit('/').next().unwrap().to_string();
        let joined = join(&deps, &code).await.expect("join");
        assert_eq!(joined, jid);
        let conn = deps.db.lock().unwrap();
        let meta = crate::store::groups::get_group(&conn, &jid).expect("group row");
        assert_eq!(meta.subject, "Hiking club");
        assert_eq!(
            crate::store::groups::list_participants(&conn, &jid).len(),
            1
        );
        let chats: i64 = conn
            .query_row("SELECT COUNT(*) FROM chats WHERE jid = ?1", [&jid], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(chats, 1);
    }

    #[tokio::test]
    async fn mutate_add_promote_remove_roundtrip() {
        let (_dir, deps) = open_deps(Arc::new(FakeGroups::default()));
        let jid = create(&deps, "Hiking club", &["222@s.whatsapp.net".to_string()])
            .await
            .unwrap();
        execute(
            &deps,
            &jid,
            GroupMutation::Promote(vec!["222@s.whatsapp.net".to_string()]),
        )
        .await
        .unwrap();
        let members = {
            let conn = deps.db.lock().unwrap();
            crate::store::groups::list_participants(&conn, &jid)
        };
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].role, "admin");
        execute(
            &deps,
            &jid,
            GroupMutation::RemoveMembers(vec!["222@s.whatsapp.net".to_string()]),
        )
        .await
        .unwrap();
        let empty = {
            let conn = deps.db.lock().unwrap();
            crate::store::groups::list_participants(&conn, &jid)
        };
        assert!(empty.is_empty());
    }

    #[tokio::test]
    async fn empty_subject_and_code_are_rejected_before_the_link() {
        let link = Arc::new(FakeGroups::default());
        let (_dir, deps) = open_deps(link);
        assert!(create(&deps, "  ", &[]).await.is_err());
        assert!(invite_link(&deps, "").await.is_err());
        assert!(join(&deps, "  ").await.is_err());
    }
}
