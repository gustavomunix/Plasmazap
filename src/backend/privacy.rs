// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 privacy/blocking backend (Task 29): owns the blocklist and
//! privacy-settings `Command`s.
//!
//! The actor dispatch for this lot is synchronous (`dispatch_w4`), so
//! [`handle_command`] validates first (pure, no IQ), then drives the
//! async core with `block_in_place` + `block_on` on the multi-thread
//! runtime the actor always runs on. Outside such a runtime it answers
//! `Internal` explicitly instead of panicking or silently dropping.
//!
//! Wire calls go through the pinned crate facade only (no raw
//! `send_node` IQs): `client.blocking()` (`block`/`unblock`/
//! `get_blocklist`) and `client.fetch_privacy_settings()` /
//! `set_privacy_setting()` on `Client`, reached via the `LinkDriver`
//! privacy methods (`WaLink` live, fakes offline). The phone accepts
//! first, then the store moves — an offline tap never pretends the
//! phone knows. Block/unblock also clear any open-chat presence
//! locally: after the store write, [`clear_local_presence`] emits
//! typing/online-cleared events on the hub, which the message model
//! consumes for the open chat (`ChatPresenceChanged{typing:false}`)
//! and the chat list for the roster dot (`PresenceChanged`).
//! `store::privacy` additionally mirrors `contacts.blocked` for the
//! chat list and contact-info drawer.

use std::sync::Arc;

use whatsapp_rust::wacore::iq::privacy::{PrivacyCategory, PrivacyValue};

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, DomainEvent, ErrorCode, EventSink, ModelDelta, hub};

/// Clear any locally shown presence for `jid`: the open chat's typing
/// flag (`ChatPresenceChanged`) and the roster online dot
/// (`PresenceChanged`). Emitted on the hub after a successful
/// block/unblock store write; presence is ephemeral view state and is
/// never stored, so these events are the only clearing path. Never
/// logs the JID.
fn clear_local_presence(jid: &str) {
    hub().emit(DomainEvent::ChatPresenceChanged {
        chat: jid.to_string(),
        state: None,
    });
    hub().emit(DomainEvent::PresenceChanged {
        jid: jid.to_string(),
        online: false,
        last_seen: None,
    });
}

/// Handle one privacy command (`BlockUser`, `UnblockUser`,
/// `RefreshBlocklist`, `SetPrivacy`, `RefreshPrivacy`).
///
/// Validation runs before any IQ and before the runtime/store checks:
/// a non-user JID or an invalid `(category, value)` privacy combo is
/// rejected with `Internal` (the `ErrorCode` set has no invalid-input
/// variant) without touching the link. A missing store is `Storage`.
pub fn handle_command(
    cmd: Command,
    link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    let cmd = normalize(cmd)?;
    let Some(store) = store else {
        return Err(ErrorCode::Storage);
    };
    let handle = tokio::runtime::Handle::try_current().map_err(|_| ErrorCode::Internal)?;
    if handle.runtime_flavor() != tokio::runtime::RuntimeFlavor::MultiThread {
        return Err(ErrorCode::Internal);
    }
    tokio::task::block_in_place(|| handle.block_on(run(cmd, link, store)))
}

/// Normalise and validate the command's inputs (no IQ, no store):
/// JIDs must parse as PN or LID user JIDs (device suffix stripped);
/// privacy `(category, value)` wire strings must name a known
/// category whose `is_valid_value` accepts the value. A few snake_case
/// aliases (`last_seen`, `read_receipts`, `group_add`) map onto the
/// wire names the crate uses.
fn normalize(cmd: Command) -> Result<Command, ErrorCode> {
    match cmd {
        Command::BlockUser { req_id, jid } => Ok(Command::BlockUser {
            req_id,
            jid: user_jid(&jid)?,
        }),
        Command::UnblockUser { jid } => Ok(Command::UnblockUser {
            jid: user_jid(&jid)?,
        }),
        Command::SetPrivacy {
            req_id,
            category,
            value,
        } => {
            let (category, value) = privacy_setting(&category, &value)?;
            Ok(Command::SetPrivacy {
                req_id,
                category,
                value,
            })
        }
        other => Ok(other),
    }
}

fn user_jid(jid: &str) -> Result<String, ErrorCode> {
    let parsed: whatsapp_rust::Jid = jid.parse().map_err(|_| ErrorCode::Internal)?;
    let bare = parsed.to_non_ad();
    if !(bare.is_pn() || bare.is_lid()) {
        return Err(ErrorCode::Internal);
    }
    Ok(bare.to_string())
}

fn privacy_setting(category: &str, value: &str) -> Result<(String, String), ErrorCode> {
    let lowered = category.trim().to_lowercase();
    let category_wire = match lowered.as_str() {
        "last_seen" | "lastseen" => "last",
        "read_receipts" => "readreceipts",
        "group_add" => "groupadd",
        other => other,
    };
    let category = PrivacyCategory::from(category_wire);
    if matches!(category, PrivacyCategory::Other(_)) {
        return Err(ErrorCode::Internal);
    }
    let value = PrivacyValue::from(value.trim().to_lowercase().as_str());
    if !category.is_valid_value(&value) {
        return Err(ErrorCode::Internal);
    }
    Ok((format!("{category}"), format!("{value}")))
}

/// Async core: phone first, then the store, then the delta. Inputs
/// arrive already normalised by [`normalize`].
async fn run(
    cmd: Command,
    link: &Arc<dyn LinkDriver>,
    store: &SharedDb,
) -> Result<Option<ModelDelta>, ErrorCode> {
    match cmd {
        Command::BlockUser { jid, .. } => {
            link.block_user(jid.clone())
                .await
                .map_err(|_| ErrorCode::Link)?;
            {
                let conn = store.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::privacy::set_blocked(&conn, &jid, true)
                    .map_err(|_| ErrorCode::Storage)?;
            }
            clear_local_presence(&jid);
            Ok(Some(ModelDelta::BlocklistChanged))
        }
        Command::UnblockUser { jid } => {
            link.unblock_user(jid.clone())
                .await
                .map_err(|_| ErrorCode::Link)?;
            {
                let conn = store.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::privacy::set_blocked(&conn, &jid, false)
                    .map_err(|_| ErrorCode::Storage)?;
            }
            clear_local_presence(&jid);
            Ok(Some(ModelDelta::BlocklistChanged))
        }
        Command::RefreshBlocklist { .. } => {
            let entries = link.get_blocklist().await.map_err(|_| ErrorCode::Link)?;
            {
                let conn = store.lock().unwrap_or_else(|e| e.into_inner());
                // Server timestamps (already ms from the link layer)
                // are authoritative for the refreshed rows.
                crate::store::privacy::replace_blocklist_with_ts(&conn, entries)
                    .map_err(|_| ErrorCode::Storage)?;
            }
            Ok(Some(ModelDelta::BlocklistChanged))
        }
        Command::RefreshPrivacy { .. } => {
            let settings = link
                .fetch_privacy_settings()
                .await
                .map_err(|_| ErrorCode::Link)?;
            {
                let conn = store.lock().unwrap_or_else(|e| e.into_inner());
                // The fetch returns the full server map: swap it in
                // one transaction so a mid-loop failure cannot leave
                // a half-applied cache.
                crate::store::privacy::replace_privacy(&conn, settings)
                    .map_err(|_| ErrorCode::Storage)?;
            }
            Ok(Some(ModelDelta::PrivacyChanged))
        }
        Command::SetPrivacy {
            category, value, ..
        } => {
            link.set_privacy_setting(category.clone(), value.clone())
                .await
                .map_err(|_| ErrorCode::Link)?;
            // T28 (WN `set_privacy_category`): the SET response is only
            // a dhash — re-fetch and only cache/emit when the server
            // reports the requested value. A failed or divergent
            // read-back errors with the cache untouched (the change
            // may have been sent; we never pretend otherwise).
            let fresh = link
                .fetch_privacy_settings()
                .await
                .map_err(|_| ErrorCode::Link)?;
            let observed = fresh
                .iter()
                .find(|(c, _)| c == &category)
                .map(|(_, v)| v.as_str());
            if observed != Some(value.as_str()) {
                return Err(ErrorCode::Link);
            }
            {
                let conn = store.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::privacy::set_privacy(&conn, &category, &value)
                    .map_err(|_| ErrorCode::Storage)?;
            }
            Ok(Some(ModelDelta::PrivacyChanged))
        }
        _ => Err(ErrorCode::Unsupported),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::messages::history::SharedDb;
    use async_trait::async_trait;
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const JID: &str = "5511999999999@s.whatsapp.net";
    const OTHER: &str = "5521888888888@s.whatsapp.net";

    struct MockLink {
        calls: Mutex<Vec<String>>,
        blocked: Mutex<Vec<(String, Option<i64>)>>,
        privacy: Mutex<Vec<(String, String)>>,
        /// T28: when set, the read-back after a SET reports `last=all`
        /// no matter what was asked (server ignored the change).
        diverge_readback: Mutex<bool>,
        /// T28: when set, every privacy fetch fails.
        fail_fetch: Mutex<bool>,
    }

    impl MockLink {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                blocked: Mutex::new(Vec::new()),
                privacy: Mutex::new(Vec::new()),
                diverge_readback: Mutex::new(false),
                fail_fetch: Mutex::new(false),
            }
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl LinkDriver for MockLink {
        async fn start(
            &self,
            _paths: &crate::backend::accounts::AccountPaths,
            _key: &crate::backend::keystore::DbKey,
            _mode: Option<crate::backend::messages::PairMode>,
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
        async fn block_user(&self, jid: String) -> Result<(), String> {
            self.calls.lock().unwrap().push("block".to_string());
            self.blocked
                .lock()
                .unwrap()
                .push((jid, Some(1_700_000_000_000)));
            Ok(())
        }
        async fn unblock_user(&self, jid: String) -> Result<(), String> {
            self.calls.lock().unwrap().push("unblock".to_string());
            self.blocked.lock().unwrap().retain(|(j, _)| j != &jid);
            Ok(())
        }
        async fn get_blocklist(&self) -> Result<Vec<(String, Option<i64>)>, String> {
            self.calls.lock().unwrap().push("get_blocklist".to_string());
            Ok(self.blocked.lock().unwrap().clone())
        }
        async fn fetch_privacy_settings(&self) -> Result<Vec<(String, String)>, String> {
            self.calls.lock().unwrap().push("fetch_privacy".to_string());
            if *self.fail_fetch.lock().unwrap() {
                return Err("fetch down".to_string());
            }
            if *self.diverge_readback.lock().unwrap() {
                return Ok(vec![("last".to_string(), "all".to_string())]);
            }
            Ok(self.privacy.lock().unwrap().clone())
        }
        async fn set_privacy_setting(&self, category: String, value: String) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("set_privacy:{category}={value}"));
            // The mock server applies the change so the T28 read-back
            // observes it (unless `diverge_readback` overrides fetch).
            let mut privacy = self.privacy.lock().unwrap();
            if let Some(row) = privacy.iter_mut().find(|(c, _)| c == &category) {
                row.1 = value;
            } else {
                privacy.push((category, value));
            }
            Ok(())
        }
    }

    fn temp_store() -> (tempfile::TempDir, Option<SharedDb>) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        (dir, Some(Arc::new(std::sync::Mutex::new(conn))))
    }

    /// Hub sink recording every event (presence-clear assertions).
    /// The hub is process-global: this sink stays subscribed for the
    /// rest of the test binary, so assertions match on this test's
    /// unique JID.
    struct RecordingSink {
        seen: Arc<Mutex<Vec<crate::backend::messages::DomainEvent>>>,
    }

    impl crate::backend::messages::EventSink for RecordingSink {
        fn emit(&self, ev: crate::backend::messages::DomainEvent) -> bool {
            self.seen.lock().unwrap().push(ev);
            true
        }
    }

    fn presence_clears(
        seen: &Arc<Mutex<Vec<crate::backend::messages::DomainEvent>>>,
        jid: &str,
    ) -> usize {
        use crate::backend::messages::DomainEvent;
        seen.lock()
            .unwrap()
            .iter()
            .filter(|ev| {
                matches!(
                    ev,
                    DomainEvent::ChatPresenceChanged { chat, state: None }
                        if chat == jid
                )
            })
            .count()
    }

    fn blocked_jids(store: &Option<SharedDb>) -> Vec<String> {
        let conn = store.as_ref().unwrap().lock().unwrap();
        crate::store::privacy::blocked_all(&conn)
            .into_iter()
            .map(|r| r.jid)
            .collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn blocklist_block_list_unblock_mock() {
        let (_dir, store) = temp_store();
        let link = Arc::new(MockLink::new());
        let driver: Arc<dyn LinkDriver> = link.clone();
        let seen = Arc::new(Mutex::new(Vec::new()));
        crate::backend::messages::hub().subscribe(Arc::new(RecordingSink { seen: seen.clone() }));

        let delta = handle_command(
            Command::BlockUser {
                req_id: 1,
                jid: JID.to_string(),
            },
            &driver,
            &store,
        )
        .unwrap();
        assert_eq!(delta, Some(ModelDelta::BlocklistChanged));
        assert_eq!(link.calls(), ["block"]);
        assert_eq!(blocked_jids(&store), [JID]);
        // Blocking clears any open-chat presence locally (hub event
        // the message model consumes as typing = false).
        assert_eq!(presence_clears(&seen, JID), 1);

        // A group JID is rejected before any IQ.
        assert!(
            handle_command(
                Command::BlockUser {
                    req_id: 2,
                    jid: "123@g.us".to_string(),
                },
                &driver,
                &store,
            )
            .is_err()
        );
        assert_eq!(link.calls(), ["block"]);

        // Refresh pulls the server list (mock now holds JID, mutated below).
        link.blocked.lock().unwrap().push((OTHER.to_string(), None));
        let delta =
            handle_command(Command::RefreshBlocklist { req_id: 3 }, &driver, &store).unwrap();
        assert_eq!(delta, Some(ModelDelta::BlocklistChanged));
        let mut jids = blocked_jids(&store);
        jids.sort();
        assert_eq!(jids, [JID, OTHER]);
        // The server's block timestamp survives the refresh.
        {
            let conn = store.as_ref().unwrap().lock().unwrap();
            let row = crate::store::privacy::blocked_all(&conn)
                .into_iter()
                .find(|r| r.jid == JID)
                .unwrap();
            assert_eq!(row.ts_ms, 1_700_000_000_000);
        }

        let delta = handle_command(
            Command::UnblockUser {
                jid: JID.to_string(),
            },
            &driver,
            &store,
        )
        .unwrap();
        assert_eq!(delta, Some(ModelDelta::BlocklistChanged));
        assert_eq!(blocked_jids(&store), [OTHER]);
        assert_eq!(link.calls(), ["block", "get_blocklist", "unblock"]);
        // Unblocking clears stale presence the same way.
        assert_eq!(presence_clears(&seen, JID), 2);

        // Device-suffixed PN and bare LID JIDs block fine and are
        // stored in bare form.
        let device_jid = OTHER.replace('@', ":3@");
        assert!(
            handle_command(
                Command::BlockUser {
                    req_id: 4,
                    jid: device_jid,
                },
                &driver,
                &store,
            )
            .is_ok()
        );
        assert!(
            handle_command(
                Command::BlockUser {
                    req_id: 5,
                    jid: "998877665544@lid".to_string(),
                },
                &driver,
                &store,
            )
            .is_ok()
        );
        let mut jids = blocked_jids(&store);
        jids.sort();
        assert_eq!(jids, [OTHER, "998877665544@lid"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn privacy_fetch_and_set_mock() {
        let (_dir, store) = temp_store();
        let link = Arc::new(MockLink::new());
        *link.privacy.lock().unwrap() = vec![("online".to_string(), "all".to_string())];
        let driver: Arc<dyn LinkDriver> = link.clone();

        // Valid combo reaches the link and lands in the cache.
        let delta = handle_command(
            Command::SetPrivacy {
                req_id: 1,
                category: "last".to_string(),
                value: "contacts".to_string(),
            },
            &driver,
            &store,
        )
        .unwrap();
        assert_eq!(delta, Some(ModelDelta::PrivacyChanged));
        // T28: SET + read-back fetch.
        assert_eq!(link.calls(), ["set_privacy:last=contacts", "fetch_privacy"]);
        {
            let conn = store.as_ref().unwrap().lock().unwrap();
            assert_eq!(
                crate::store::privacy::privacy_all(&conn),
                [("last".to_string(), "contacts".to_string())]
            );
        }

        // Invalid value for the category: rejected before the IQ (no call).
        assert!(
            handle_command(
                Command::SetPrivacy {
                    req_id: 2,
                    category: "readreceipts".to_string(),
                    value: "contacts".to_string(),
                },
                &driver,
                &store,
            )
            .is_err()
        );
        // Unknown category: also rejected before the IQ.
        assert!(
            handle_command(
                Command::SetPrivacy {
                    req_id: 3,
                    category: "bogus".to_string(),
                    value: "all".to_string(),
                },
                &driver,
                &store,
            )
            .is_err()
        );
        assert_eq!(link.calls(), ["set_privacy:last=contacts", "fetch_privacy"]);

        // Fetch replaces the cache with the server's full map (the
        // mock's map now also holds the applied `last=contacts`).
        let delta = handle_command(Command::RefreshPrivacy { req_id: 4 }, &driver, &store).unwrap();
        assert_eq!(delta, Some(ModelDelta::PrivacyChanged));
        let conn = store.as_ref().unwrap().lock().unwrap();
        assert_eq!(
            crate::store::privacy::privacy_all(&conn),
            [
                ("last".to_string(), "contacts".to_string()),
                ("online".to_string(), "all".to_string())
            ]
        );
    }

    /// T28 (WN `set_privacy_category`): after SET, re-fetch and only
    /// cache/emit when the server reports the requested value.
    /// Divergent read-back and failed re-fetch both error with no
    /// cache write; `contact_blacklist` on `messages`/`calladd`
    /// (S1: invalid there) is rejected before any IQ.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn privacy_set_requires_matching_readback() {
        let (_dir, store) = temp_store();
        let link = Arc::new(MockLink::new());
        let driver: Arc<dyn LinkDriver> = link.clone();

        // Divergent read-back: Err, nothing cached.
        *link.diverge_readback.lock().unwrap() = true;
        assert!(
            handle_command(
                Command::SetPrivacy {
                    req_id: 1,
                    category: "last".to_string(),
                    value: "contacts".to_string(),
                },
                &driver,
                &store,
            )
            .is_err()
        );
        {
            let conn = store.as_ref().unwrap().lock().unwrap();
            assert!(
                crate::store::privacy::privacy_all(&conn).is_empty(),
                "divergent read-back must not cache"
            );
        }

        // Failed re-fetch after SET: Err, nothing cached.
        *link.diverge_readback.lock().unwrap() = false;
        *link.fail_fetch.lock().unwrap() = true;
        assert!(
            handle_command(
                Command::SetPrivacy {
                    req_id: 2,
                    category: "last".to_string(),
                    value: "contacts".to_string(),
                },
                &driver,
                &store,
            )
            .is_err()
        );
        {
            let conn = store.as_ref().unwrap().lock().unwrap();
            assert!(crate::store::privacy::privacy_all(&conn).is_empty());
        }
        *link.fail_fetch.lock().unwrap() = false;

        // S1 values: blacklist is invalid for messages/calladd and
        // must never reach the IQ; the valid values do go through.
        let calls_before = link.calls().len();
        for (category, value) in [
            ("messages", "contact_blacklist"),
            ("calladd", "contact_blacklist"),
        ] {
            assert!(
                handle_command(
                    Command::SetPrivacy {
                        req_id: 3,
                        category: category.to_string(),
                        value: value.to_string(),
                    },
                    &driver,
                    &store,
                )
                .is_err(),
                "{category}={value}"
            );
        }
        assert_eq!(
            link.calls().len(),
            calls_before,
            "zero IQ for invalid combos"
        );
        for (category, value) in [("messages", "contacts"), ("calladd", "known")] {
            let delta = handle_command(
                Command::SetPrivacy {
                    req_id: 4,
                    category: category.to_string(),
                    value: value.to_string(),
                },
                &driver,
                &store,
            )
            .expect("valid S1 combo with matching read-back");
            assert_eq!(delta, Some(ModelDelta::PrivacyChanged));
        }

        // Failed fetch on refresh: explicit error, cache untouched
        // (callers read "no fresh row" as unavailable, never a
        // fabricated value).
        let before = {
            let conn = store.as_ref().unwrap().lock().unwrap();
            crate::store::privacy::privacy_all(&conn)
        };
        *link.fail_fetch.lock().unwrap() = true;
        assert!(handle_command(Command::RefreshPrivacy { req_id: 5 }, &driver, &store).is_err());
        let after = {
            let conn = store.as_ref().unwrap().lock().unwrap();
            crate::store::privacy::privacy_all(&conn)
        };
        assert_eq!(before, after);
    }
}
