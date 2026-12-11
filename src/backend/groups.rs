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
    /// T29: membership approval on/off (`set_membership_approval`).
    MembershipApproval(bool),
    /// T29: member add mode — `true` = admins only (`admin_add`).
    MemberAddMode(bool),
    /// T29: group profile photo (JPEG bytes, `set_profile_picture`).
    Photo(Vec<u8>),
}

/// Per-participant outcome of one mutation (T29): the phone answers
/// per member, so adds persist only `succeeded` and any `failed`
/// surfaces as a partial-failure error after persisting the accepted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GroupMutationReport {
    pub succeeded: Vec<String>,
    pub failed: Vec<String>,
}

/// Result of joining by invite code (T29, WN `JoinGroupView` shape).
#[derive(Debug, Clone, PartialEq)]
pub enum JoinOutcome {
    Joined(String),
    /// Awaiting admin approval: the group stub is stored but no chat
    /// is activated until the join actually lands.
    PendingApproval(String),
}

impl JoinOutcome {
    pub fn jid(&self) -> &str {
        match self {
            JoinOutcome::Joined(j) | JoinOutcome::PendingApproval(j) => j,
        }
    }
    pub fn is_pending_approval(&self) -> bool {
        matches!(self, JoinOutcome::PendingApproval(_))
    }
}

/// The account's own standing in a group (T29): role in the stored
/// roster plus the announce/locked/approval/add-mode flags the GUI
/// gates edits on.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupSelfView {
    pub role: Option<String>,
    pub announce: bool,
    pub locked: bool,
    pub approval: String,
    pub add_mode: String,
}

/// Own role (`member`/`admin`/`superadmin`) in the stored roster.
pub fn self_role(conn: &rusqlite::Connection, jid: &str, own_id: &str) -> Option<String> {
    let own = crate::store::chats::resolve_canonical(conn, own_id);
    crate::store::groups::list_participants(conn, jid)
        .into_iter()
        .find(|p| p.member == own || p.member == own_id)
        .map(|p| p.role)
}

/// Full self view for `jid` from the store, or `None` when the group
/// row was never stored.
pub fn group_self_view(
    conn: &rusqlite::Connection,
    jid: &str,
    own_id: &str,
) -> Option<GroupSelfView> {
    let meta = crate::store::groups::get_group(conn, jid)?;
    Some(GroupSelfView {
        role: self_role(conn, jid, own_id),
        announce: meta.announce,
        locked: meta.locked,
        approval: meta.approval,
        add_mode: meta.add_mode,
    })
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
    let report = deps
        .link
        .group_mutate(canonical.clone(), mutation.clone())
        .await?;
    // T29 partial accounting: for adds, persist only the members the
    // phone accepted; any refusal surfaces AFTER persisting those.
    let effective = match &mutation {
        GroupMutation::AddMembers(_) if !report.failed.is_empty() => {
            GroupMutation::AddMembers(report.succeeded.clone())
        }
        _ => mutation.clone(),
    };
    if !(matches!(mutation, GroupMutation::AddMembers(_))
        && report.succeeded.is_empty()
        && !report.failed.is_empty())
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        apply_mutation(&conn, &canonical, &effective);
    }
    deps.sink.emit(DomainEvent::Delta(ModelDelta::ChatUpserted {
        jid: canonical,
    }));
    if !report.failed.is_empty() {
        return Err(format!(
            "partial group mutation: {} succeeded, {} failed ({})",
            report.succeeded.len(),
            report.failed.len(),
            report.failed.join(",")
        ));
    }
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
        GroupMutation::MembershipApproval(on) => {
            groups::ensure_group(conn, jid);
            if let Some(mut meta) = groups::get_group(conn, jid) {
                meta.approval = if *on { "on".into() } else { "off".into() };
                groups::upsert_group(conn, &meta);
            }
        }
        GroupMutation::MemberAddMode(admin_only) => {
            groups::ensure_group(conn, jid);
            if let Some(mut meta) = groups::get_group(conn, jid) {
                meta.add_mode = if *admin_only {
                    "admin_add".into()
                } else {
                    "all_member_add".into()
                };
                groups::upsert_group(conn, &meta);
            }
        }
        // Photo bytes ride the wire; the avatar cache lot owns display.
        GroupMutation::Photo(_) => {}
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
/// copy/share, never stored). `reset = true` asks the server to rotate
/// the code (T29; was hardcoded `false`).
pub async fn invite_link(deps: &GroupDeps, chat: &str, reset: bool) -> Result<String, String> {
    let canonical = canonical_chat(&deps.db, chat)?;
    deps.link.group_invite_link(canonical, reset).await
}

/// Join a group by invite code (T29). A plain join persists the stub
/// group + chat rows and emits the upsert delta; a
/// `PendingApproval` join only stores the group stub — no chat row,
/// no delta — until an admin actually admits us.
pub async fn join(deps: &GroupDeps, code: &str) -> Result<JoinOutcome, String> {
    let code = code.trim();
    if code.is_empty() {
        return Err("invite code is empty".to_string());
    }
    let outcome = deps.link.join_group(code.to_string()).await?;
    let jid = outcome.jid().to_string();
    {
        let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::groups::ensure_group(&conn, &jid);
        if !outcome.is_pending_approval() {
            crate::store::chats::upsert_chat(
                &conn,
                &crate::store::chats::ChatRow {
                    jid: jid.clone(),
                    kind: "group".to_string(),
                    ..Default::default()
                },
            );
        }
    }
    if !outcome.is_pending_approval() {
        deps.sink
            .emit(DomainEvent::Delta(ModelDelta::ChatUpserted { jid }));
    }
    Ok(outcome)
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
        async fn group_mutate(
            &self,
            chat: String,
            mutation: GroupMutation,
        ) -> Result<GroupMutationReport, String> {
            let report = match &mutation {
                GroupMutation::AddMembers(m) => GroupMutationReport {
                    succeeded: m.clone(),
                    failed: Vec::new(),
                },
                _ => GroupMutationReport::default(),
            };
            self.mutations.lock().unwrap().push((chat, mutation));
            Ok(report)
        }
        async fn group_invite_link(&self, chat: String, _reset: bool) -> Result<String, String> {
            assert_eq!(chat, "created@g.us");
            Ok("https://chat.whatsapp.com/AbCdEf012345".to_string())
        }
        async fn join_group(&self, code: String) -> Result<JoinOutcome, String> {
            assert!(code.contains("AbCdEf012345"), "code: {code}");
            Ok(JoinOutcome::Joined("created@g.us".to_string()))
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
        let link = invite_link(&deps, &jid, false).await.expect("invite");
        assert!(link.starts_with("https://chat.whatsapp.com/"));
        // Join by code converges on the same group row (no duplicate).
        let code = link.rsplit('/').next().unwrap().to_string();
        let joined = join(&deps, &code).await.expect("join");
        assert_eq!(joined, JoinOutcome::Joined(jid.clone()));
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

    // -- T29 ---------------------------------------------------------------

    #[derive(Default)]
    struct FakeGroupsT29 {
        invite_resets: Mutex<Vec<bool>>,
        join_pending: Mutex<bool>,
        add_fail: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl LinkDriver for FakeGroupsT29 {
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
        async fn group_mutate(
            &self,
            _chat: String,
            mutation: GroupMutation,
        ) -> Result<GroupMutationReport, String> {
            match &mutation {
                GroupMutation::AddMembers(members) => {
                    let fail = self.add_fail.lock().unwrap().clone();
                    let succeeded: Vec<String> = members
                        .iter()
                        .filter(|m| !fail.contains(m))
                        .cloned()
                        .collect();
                    let failed: Vec<String> = members
                        .iter()
                        .filter(|m| fail.contains(m))
                        .cloned()
                        .collect();
                    Ok(GroupMutationReport { succeeded, failed })
                }
                _ => Ok(GroupMutationReport::default()),
            }
        }
        async fn group_invite_link(&self, _chat: String, reset: bool) -> Result<String, String> {
            self.invite_resets.lock().unwrap().push(reset);
            Ok(if reset {
                "https://chat.whatsapp.com/RESETCODE".to_string()
            } else {
                "https://chat.whatsapp.com/AbCdEf012345".to_string()
            })
        }
        async fn join_group(&self, _code: String) -> Result<JoinOutcome, String> {
            if *self.join_pending.lock().unwrap() {
                Ok(JoinOutcome::PendingApproval("pending@g.us".to_string()))
            } else {
                Ok(JoinOutcome::Joined("created@g.us".to_string()))
            }
        }
    }

    #[tokio::test]
    async fn invite_link_reset_changes_the_link() {
        let link = Arc::new(FakeGroupsT29::default());
        let (_dir, deps) = open_deps(link.clone());
        let plain = invite_link(&deps, "created@g.us", false)
            .await
            .expect("plain invite");
        let reset = invite_link(&deps, "created@g.us", true)
            .await
            .expect("reset invite");
        assert_ne!(plain, reset);
        assert!(reset.contains("RESETCODE"));
        assert_eq!(*link.invite_resets.lock().unwrap(), vec![false, true]);
    }

    #[tokio::test]
    async fn join_pending_approval_does_not_activate_chat() {
        let link = Arc::new(FakeGroupsT29::default());
        *link.join_pending.lock().unwrap() = true;
        let (_dir, deps) = open_deps(link);
        let outcome = join(&deps, "AbCdEf012345").await.expect("join");
        assert_eq!(
            outcome,
            JoinOutcome::PendingApproval("pending@g.us".to_string())
        );
        let conn = deps.db.lock().unwrap();
        let chats: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM chats WHERE jid = 'pending@g.us'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(chats, 0, "pending join must not activate a chat");
        assert!(
            crate::store::groups::get_group(&conn, "pending@g.us").is_some(),
            "group stub row is kept"
        );
    }

    #[tokio::test]
    async fn add_members_partial_failure_persists_only_accepted_and_errors() {
        let link = Arc::new(FakeGroupsT29::default());
        link.add_fail
            .lock()
            .unwrap()
            .push("bad@s.whatsapp.net".to_string());
        let (_dir, deps) = open_deps(link);
        {
            let conn = deps.db.lock().unwrap();
            crate::store::groups::ensure_group(&conn, "g1@g.us");
        }
        let err = execute(
            &deps,
            "g1@g.us",
            GroupMutation::AddMembers(vec![
                "ok@s.whatsapp.net".to_string(),
                "bad@s.whatsapp.net".to_string(),
            ]),
        )
        .await
        .unwrap_err();
        assert!(err.contains("partial") || err.contains("failed"), "{err}");
        let members = {
            let conn = deps.db.lock().unwrap();
            crate::store::groups::list_participants(&conn, "g1@g.us")
        };
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].member, "ok@s.whatsapp.net");
    }

    #[test]
    fn self_role_and_flags_read_from_store() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::groups::upsert_group(
            &conn,
            &crate::store::groups::GroupMeta {
                jid: "g1@g.us".to_string(),
                subject: "Club".to_string(),
                announce: true,
                locked: false,
                ..Default::default()
            },
        );
        crate::store::groups::upsert_participant(&conn, "g1@g.us", "me@s.whatsapp.net", "admin");
        let view = group_self_view(&conn, "g1@g.us", "me@s.whatsapp.net").expect("view");
        assert_eq!(view.role.as_deref(), Some("admin"));
        assert!(view.announce);
        assert!(!view.locked);
        assert_eq!(
            self_role(&conn, "g1@g.us", "me@s.whatsapp.net").as_deref(),
            Some("admin")
        );
        assert_eq!(self_role(&conn, "g1@g.us", "other@s.whatsapp.net"), None);
    }

    #[tokio::test]
    async fn empty_subject_and_code_are_rejected_before_the_link() {
        let link = Arc::new(FakeGroups::default());
        let (_dir, deps) = open_deps(link);
        assert!(create(&deps, "  ", &[]).await.is_err());
        assert!(invite_link(&deps, "", false).await.is_err());
        assert!(join(&deps, "  ").await.is_err());
    }
}
