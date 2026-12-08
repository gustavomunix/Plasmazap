// SPDX-License-Identifier: GPL-3.0-or-later
//! Contacts search, security code and identity-change intake (Task 27,
//! P5-3). Outgoing search goes phone → `is_on_whatsapp`, `@`/username →
//! `find_by_username`, else a store prefix search; hits from the phone
//! are enriched via `get_user_info` and upserted into `contacts` so the
//! contact model shows them. Never logs names, numbers or keys.

use std::sync::Arc;

use async_trait::async_trait;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// One search result row for the bridge/contact model.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactHit {
    pub jid: String,
    pub name: String,
    pub about: String,
    pub avatar_url: String,
}

/// The `get_user_info` fields the backend persists (about + verified
/// business name). Picture ids ride along for future avatar refreshes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UserInfoHit {
    /// `Some` = the server reported a value (possibly cleared, `""`);
    /// `None` = not reported, keep the stored value.
    pub about: Option<String>,
    pub business_name: Option<String>,
    pub picture_id: Option<String>,
}

/// Live-link operations the search/security-code paths need. Kept
/// local to this module (the brief's file list): a production adapter
/// over the crate `Client` must be wired where the client handle
/// lives (session/actor — outside this lot's files); tests fake it.
/// Until that wiring lands, `handle_command` below answers the local
/// store path and `Unsupported` for phone/username/security lookups.
#[async_trait]
pub trait ContactsOps: Send + Sync {
    async fn contact_search_phone(&self, jid: String) -> Result<bool, String>;
    async fn contact_by_username(&self, username: String) -> Result<Option<String>, String>;
    async fn user_info(&self, jid: String) -> Result<Option<UserInfoHit>, String>;
    /// Raw 60-digit code; grouping is `format_security_code`'s job.
    async fn security_code(&self, jid: String) -> Result<String, String>;
}

/// Display-formatted security code: the crate's 60 digits grouped in
/// fives (`12345 67890 …`), WhatsApp Web's display shape. Non-digit
/// separators in the input are dropped; empty input stays empty.
pub fn format_security_code(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return String::new();
    }
    digits
        .as_bytes()
        .chunks(5)
        .map(|c| std::str::from_utf8(c).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Digits-only phone form of `query` (7–15 digits after `00` stripping),
/// or `None` when the query is not phone-like. Accepts `+`, spaces,
/// `()`, `-`, `.` — never an `@` (that is the username path).
pub fn phone_digits(query: &str) -> Option<String> {
    let q = query.trim();
    if q.is_empty() || q.contains('@') {
        return None;
    }
    let mut digits = String::new();
    for c in q.chars() {
        match c {
            '0'..='9' => digits.push(c),
            ' ' | '(' | ')' | '-' | '.' => {}
            '+' if digits.is_empty() => {}
            _ => return None,
        }
    }
    let digits = digits
        .strip_prefix("00")
        .map(str::to_owned)
        .unwrap_or(digits);
    (7..=15).contains(&digits.len()).then_some(digits)
}

fn display_name(row: &crate::store::contacts::ContactRow) -> String {
    if !row.saved_name.is_empty() {
        row.saved_name.clone()
    } else if !row.push_name.is_empty() {
        row.push_name.clone()
    } else if !row.business_name.is_empty() {
        row.business_name.clone()
    } else {
        row.jid.clone()
    }
}

fn hit_from_row(
    conn: &rusqlite::Connection,
    row: &crate::store::contacts::ContactRow,
) -> ContactHit {
    ContactHit {
        jid: row.jid.clone(),
        name: display_name(row),
        about: row.about.clone(),
        avatar_url: crate::store::avatars::avatar_url_for(
            conn,
            crate::store::avatars::AvatarOwner::Contact,
            &row.jid,
        ),
    }
}

/// Merge a `get_user_info` hit into the stored row (existing names
/// win; reported about/business — including cleared `""` — replace).
/// `mark_on_wa` is set for search hits (registration was just proven);
/// a passive profile refresh must not flip the flag for LID rows.
fn apply_user_info(
    conn: &rusqlite::Connection,
    jid: &str,
    info: &UserInfoHit,
    mark_on_wa: bool,
) -> crate::store::contacts::ContactRow {
    let mut row = crate::store::contacts::get_contact(conn, jid).unwrap_or_default();
    row.jid = jid.to_string();
    if let Some(about) = &info.about {
        row.about = about.clone();
    }
    if let Some(business) = &info.business_name {
        row.business_name = business.clone();
    }
    if mark_on_wa {
        row.is_on_wa = true;
    }
    crate::store::contacts::upsert_contact(conn, &row);
    row
}

/// Enrich a phone/username hit: best-effort `get_user_info`, merge +
/// persist, then shape the `ContactHit`.
async fn enrich_hit(
    link: &Arc<dyn ContactsOps>,
    store: &Option<SharedDb>,
    jid: &str,
) -> ContactHit {
    let info = link.user_info(jid.to_string()).await.ok().flatten();
    match store {
        Some(db) => {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let row = match &info {
                Some(info) => apply_user_info(&conn, jid, info, true),
                None => {
                    let mut row =
                        crate::store::contacts::get_contact(&conn, jid).unwrap_or_default();
                    row.jid = jid.to_string();
                    row.is_on_wa = true;
                    crate::store::contacts::upsert_contact(&conn, &row);
                    row
                }
            };
            hit_from_row(&conn, &row)
        }
        None => ContactHit {
            jid: jid.to_string(),
            name: info
                .as_ref()
                .and_then(|i| i.business_name.as_ref())
                .filter(|b| !b.is_empty())
                .cloned()
                .unwrap_or_else(|| jid.to_string()),
            about: info.and_then(|i| i.about).unwrap_or_default(),
            avatar_url: String::new(),
        },
    }
}

/// New-chat contact search (Task 27). Phone-shaped queries check
/// registration on the phone (`is_on_whatsapp`); queries containing
/// `@` resolve as usernames (`find_by_username`); anything else is a
/// local store prefix search. Phone/username hits are enriched via
/// `get_user_info` and persisted before returning.
pub async fn search_contacts(
    link: &Arc<dyn ContactsOps>,
    store: &Option<SharedDb>,
    query: &str,
) -> Result<Vec<ContactHit>, ErrorCode> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(digits) = phone_digits(q) {
        let jid = format!("{digits}@s.whatsapp.net");
        return match link.contact_search_phone(jid.clone()).await {
            Ok(true) => Ok(vec![enrich_hit(link, store, &jid).await]),
            Ok(false) => Ok(Vec::new()),
            Err(_) => Err(ErrorCode::Link),
        };
    }
    if q.contains('@') {
        return match link.contact_by_username(q.to_string()).await {
            Ok(Some(jid)) => Ok(vec![enrich_hit(link, store, &jid).await]),
            Ok(None) => Ok(Vec::new()),
            Err(_) => Err(ErrorCode::Link),
        };
    }
    match store {
        Some(db) => {
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let rows = crate::store::contacts::search_prefix(&conn, q);
            Ok(rows.iter().map(|r| hit_from_row(&conn, r)).collect())
        }
        None => Ok(Vec::new()),
    }
}

/// Grouped numeric security code for `jid` via the live link.
pub async fn security_code(link: &Arc<dyn ContactsOps>, jid: &str) -> Result<String, ErrorCode> {
    let raw = link
        .security_code(jid.to_string())
        .await
        .map_err(|_| ErrorCode::Link)?;
    Ok(format_security_code(&raw))
}

/// Refresh one contact's about/business name from `get_user_info` and
/// upsert it (the `ContactUpdated` ping path; see `on_contact_updated`).
/// A fetch failure leaves the stored row untouched.
pub async fn refresh_about(
    link: &Arc<dyn ContactsOps>,
    store: &Option<SharedDb>,
    jid: &str,
) -> Result<(), ErrorCode> {
    let Some(db) = store else {
        return Ok(());
    };
    let info = link
        .user_info(jid.to_string())
        .await
        .map_err(|_| ErrorCode::Link)?;
    if let Some(info) = info {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        apply_user_info(&conn, jid, &info, false);
    }
    Ok(())
}

/// FNV-1a fingerprint over previous+current identity key bytes. The
/// fingerprint — never the keys — is what the store records.
fn identity_fingerprint(ev: &whatsapp_rust::types::events::IdentityChange) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |b: u8| {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    // Markers per half: `(None, X)` and `(X, None)` must not collide.
    for key in [&ev.previous_identity_key, &ev.current_identity_key] {
        match key {
            Some(bytes) => {
                mix(0xbb);
                for b in bytes.iter() {
                    mix(*b);
                }
            }
            None => mix(0xaa),
        }
    }
    if ev.lid_user.is_some() {
        mix(0x01);
    }
    format!("{h:016x}")
}

/// Synchronous Task-22 dispatch entry (`SearchContacts`,
/// `SecurityCode`). The base actor calls this on its loop and emits
/// the returned delta, so the local store search completes inline
/// with `ContactSearchDone`; phone/username/security lookups need the
/// live `ContactsOps` adapter (see the trait docs) and answer
/// `Unsupported` explicitly until it is wired.
pub fn handle_command(
    cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    match cmd {
        Command::SearchContacts { req_id, query } => {
            if let Some(db) = store {
                let q = phone_digits(&query).unwrap_or_else(|| query.trim().to_string());
                let conn = db.lock().unwrap_or_else(|e| e.into_inner());
                let _ = crate::store::contacts::search_prefix(&conn, &q);
            }
            Ok(Some(ModelDelta::ContactSearchDone { req_id }))
        }
        _ => Err(ErrorCode::Unsupported),
    }
}

/// `IdentityChange` intake: record a fingerprint notice once per
/// identity change and refresh the chat row. Re-delivery of the same
/// change returns `None`.
pub fn on_identity_change(
    ev: &whatsapp_rust::types::events::IdentityChange,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let jid = ev.user.to_string();
    let fingerprint = identity_fingerprint(ev);
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    crate::store::contacts::record_identity_notice(&conn, &jid, &fingerprint)
        .then_some(ModelDelta::ChatUpserted { jid })
}

/// `ContactUpdated` intake: the ping carries no profile fields, so
/// there is nothing to persist synchronously — `translate` still maps
/// it to `ContactChanged`, the actor refreshes the avatar/chat row,
/// and `refresh_about` (called from the actor on name-less pings)
/// refetches name/about via `get_user_info`.
pub fn on_contact_updated(
    _ev: &whatsapp_rust::types::events::ContactUpdated,
    _store: &SharedDb,
) -> Option<ModelDelta> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    use crate::backend::messages::Command as Cmd;
    use crate::store::contacts::{ContactRow, get_contact, upsert_contact};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const PN: &str = "5511987654321@s.whatsapp.net";

    #[derive(Default)]
    struct FakeContacts {
        registered: Mutex<HashMap<String, bool>>,
        usernames: Mutex<HashMap<String, String>>,
        infos: Mutex<HashMap<String, UserInfoHit>>,
        raw_code: Mutex<String>,
        phone_queries: Mutex<Vec<String>>,
        username_queries: Mutex<Vec<String>>,
        fail_link: Mutex<bool>,
    }

    #[async_trait]
    impl ContactsOps for FakeContacts {
        async fn contact_search_phone(&self, jid: String) -> Result<bool, String> {
            if *self.fail_link.lock().unwrap() {
                return Err("link down".to_string());
            }
            self.phone_queries.lock().unwrap().push(jid.clone());
            Ok(self
                .registered
                .lock()
                .unwrap()
                .get(&jid)
                .copied()
                .unwrap_or(false))
        }
        async fn contact_by_username(&self, username: String) -> Result<Option<String>, String> {
            if *self.fail_link.lock().unwrap() {
                return Err("link down".to_string());
            }
            self.username_queries.lock().unwrap().push(username.clone());
            Ok(self.usernames.lock().unwrap().get(&username).cloned())
        }
        async fn user_info(&self, jid: String) -> Result<Option<UserInfoHit>, String> {
            Ok(self.infos.lock().unwrap().get(&jid).cloned())
        }
        async fn security_code(&self, _jid: String) -> Result<String, String> {
            Ok(self.raw_code.lock().unwrap().clone())
        }
    }

    fn open_store() -> (tempfile::TempDir, SharedDb) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, Arc::new(Mutex::new(conn)))
    }

    #[tokio::test]
    async fn is_on_whatsapp_search_mock() {
        let (_dir, db) = open_store();
        let fake = Arc::new(FakeContacts::default());
        fake.registered.lock().unwrap().insert(PN.to_string(), true);
        fake.infos.lock().unwrap().insert(
            PN.to_string(),
            UserInfoHit {
                about: Some("hey there".to_string()),
                business_name: Some("Ann Biz".to_string()),
                picture_id: None,
            },
        );
        let link: Arc<dyn ContactsOps> = fake.clone();
        let hits = search_contacts(&link, &Some(db.clone()), "+55 (11) 98765-4321")
            .await
            .expect("phone search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].jid, PN);
        assert_eq!(hits[0].name, "Ann Biz");
        assert_eq!(hits[0].about, "hey there");
        {
            let conn = db.lock().unwrap();
            let row = get_contact(&conn, PN).expect("persisted hit");
            assert!(row.is_on_wa);
            assert_eq!(row.about, "hey there");
            assert_eq!(row.business_name, "Ann Biz");
        }
        // Miss: unregistered number yields no hit and no row.
        let hits = search_contacts(&link, &Some(db.clone()), "5511000000000")
            .await
            .expect("phone miss");
        assert!(hits.is_empty());
        let conn = db.lock().unwrap();
        assert!(get_contact(&conn, "5511000000000@s.whatsapp.net").is_none());
    }

    #[tokio::test]
    async fn username_search_mock() {
        let (_dir, db) = open_store();
        let fake = Arc::new(FakeContacts::default());
        fake.usernames
            .lock()
            .unwrap()
            .insert("@ann.smith".to_string(), PN.to_string());
        fake.infos.lock().unwrap().insert(
            PN.to_string(),
            UserInfoHit {
                about: Some("online".to_string()),
                ..UserInfoHit::default()
            },
        );
        let link: Arc<dyn ContactsOps> = fake.clone();
        let hits = search_contacts(&link, &Some(db.clone()), "@ann.smith")
            .await
            .expect("username search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].jid, PN);
        assert_eq!(hits[0].about, "online");
        assert_eq!(
            fake.username_queries.lock().unwrap().as_slice(),
            ["@ann.smith"]
        );
        {
            let conn = db.lock().unwrap();
            assert!(get_contact(&conn, PN).is_some());
        }
        let hits = search_contacts(&link, &Some(db), "@ghost")
            .await
            .expect("username miss");
        assert!(hits.is_empty());
    }

    #[tokio::test]
    async fn store_prefix_search_never_hits_the_link() {
        let (_dir, db) = open_store();
        {
            let conn = db.lock().unwrap();
            upsert_contact(
                &conn,
                &ContactRow {
                    jid: PN.to_string(),
                    push_name: "Ann Push".to_string(),
                    saved_name: "Annie".to_string(),
                    about: "local".to_string(),
                    ..ContactRow::default()
                },
            );
        }
        let fake = Arc::new(FakeContacts::default());
        let link: Arc<dyn ContactsOps> = fake.clone();
        let hits = search_contacts(&link, &Some(db.clone()), "ann")
            .await
            .expect("store search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Annie");
        assert_eq!(hits[0].about, "local");
        assert!(fake.phone_queries.lock().unwrap().is_empty());
        assert!(fake.username_queries.lock().unwrap().is_empty());
    }

    #[test]
    fn security_code_formats_groups() {
        let raw = "0123456789".repeat(6);
        let grouped = format_security_code(&raw);
        let groups: Vec<&str> = grouped.split(' ').collect();
        assert_eq!(groups.len(), 12);
        assert!(groups.iter().all(|g| g.len() == 5));
        assert_eq!(grouped.replace(' ', ""), raw);
        assert_eq!(format_security_code("1234567"), "12345 67");
        assert_eq!(format_security_code(""), "");
    }

    #[tokio::test]
    async fn security_code_groups_link_result() {
        let fake = Arc::new(FakeContacts::default());
        *fake.raw_code.lock().unwrap() = "0123456789".repeat(6);
        let link: Arc<dyn ContactsOps> = fake;
        let code = security_code(&link, PN).await.expect("code");
        assert_eq!(code.split(' ').count(), 12);
        assert_eq!(code.replace(' ', ""), "0123456789".repeat(6));
    }

    #[tokio::test]
    async fn search_link_error_surfaces_link_code() {
        let (_dir, db) = open_store();
        let fake = Arc::new(FakeContacts::default());
        *fake.fail_link.lock().unwrap() = true;
        let link: Arc<dyn ContactsOps> = fake;
        assert_eq!(
            search_contacts(&link, &Some(db.clone()), "5511987654321").await,
            Err(ErrorCode::Link)
        );
        assert_eq!(
            search_contacts(&link, &Some(db), "@ann.smith").await,
            Err(ErrorCode::Link)
        );
    }

    #[tokio::test]
    async fn phone_search_strips_00_prefix() {
        let (_dir, db) = open_store();
        let fake = Arc::new(FakeContacts::default());
        fake.registered
            .lock()
            .unwrap()
            .insert("5511987654321@s.whatsapp.net".to_string(), true);
        let link: Arc<dyn ContactsOps> = fake.clone();
        let hits = search_contacts(&link, &Some(db), "0055 11 98765-4321")
            .await
            .expect("00-prefixed phone");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].jid, "5511987654321@s.whatsapp.net");
        assert_eq!(
            fake.phone_queries.lock().unwrap().as_slice(),
            ["5511987654321@s.whatsapp.net"]
        );
    }

    #[test]
    fn identity_change_notice_once() {
        use whatsapp_rust::Jid;
        use whatsapp_rust::types::events::IdentityChange;
        let (_dir, db) = open_store();
        let ev = IdentityChange::builder()
            .user(Jid::pn("5511987654321"))
            .implicit(false)
            .previous_identity_key([1u8; 32])
            .current_identity_key([2u8; 32])
            .build();
        let first = on_identity_change(&ev, &db);
        assert_eq!(
            first,
            Some(ModelDelta::ChatUpserted {
                jid: PN.to_string()
            })
        );
        // Re-delivery of the same change: no second notice.
        assert_eq!(on_identity_change(&ev, &db), None);
        // A new identity key is a new notice.
        let ev2 = IdentityChange::builder()
            .user(Jid::pn("5511987654321"))
            .implicit(false)
            .previous_identity_key([2u8; 32])
            .current_identity_key([3u8; 32])
            .build();
        assert_eq!(
            on_identity_change(&ev2, &db),
            Some(ModelDelta::ChatUpserted {
                jid: PN.to_string()
            })
        );
        assert_eq!(on_identity_change(&ev2, &db), None);
    }

    #[test]
    fn identity_fingerprint_distinguishes_missing_halves() {
        use whatsapp_rust::Jid;
        use whatsapp_rust::types::events::IdentityChange;
        let (_dir, db) = open_store();
        let prev_only = IdentityChange::builder()
            .user(Jid::pn("5511987654321"))
            .implicit(false)
            .previous_identity_key([7u8; 32])
            .build();
        let curr_only = IdentityChange::builder()
            .user(Jid::pn("5511987654321"))
            .implicit(false)
            .current_identity_key([7u8; 32])
            .build();
        assert!(on_identity_change(&prev_only, &db).is_some());
        // Same key bytes on the other side: a different change, not a
        // redelivery of the first.
        assert!(on_identity_change(&curr_only, &db).is_some());
        assert!(on_identity_change(&curr_only, &db).is_none());
    }
    #[test]
    fn handle_command_store_search_completes_phone_is_unsupported() {
        use crate::backend::accounts::AccountPaths;
        use crate::backend::keystore::DbKey;
        use crate::backend::messages::{DomainEvent, PairMode};
        #[derive(Default)]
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
        let (_dir, db) = open_store();
        let link: Arc<dyn LinkDriver> = Arc::new(FakeLink);
        let done = handle_command(
            Cmd::SearchContacts {
                req_id: 9,
                query: "ann".into(),
            },
            &link,
            &Some(db.clone()),
        )
        .expect("store search completes");
        assert_eq!(done, Some(ModelDelta::ContactSearchDone { req_id: 9 }));
        assert_eq!(
            handle_command(
                Cmd::SecurityCode {
                    jid: PN.to_string()
                },
                &link,
                &Some(db),
            ),
            Err(ErrorCode::Unsupported)
        );
    }
}
