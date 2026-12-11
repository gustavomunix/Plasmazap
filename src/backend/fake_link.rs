// SPDX-License-Identifier: GPL-3.0-or-later
//! T61/W18: shared `FakeLink` for backend tests (pilot: privacy).
//! Replaces per-domain local mocks as domains migrate into their
//! tasks; the actor's large recording fake stays actor-local. This
//! fake records blocklist/privacy verbs and models the server-side
//! privacy store so read-back-after-SET tests observe real effects.

use std::sync::Mutex;

use async_trait::async_trait;
use tokio::sync::mpsc;

use super::actor::LinkDriver;

#[derive(Default)]
pub struct FakeLink {
    pub blocked: Mutex<Vec<(String, Option<i64>)>>,
    pub privacy: Mutex<Vec<(String, String)>>,
    /// When set, the read-back after a SET reports `last=all`
    /// no matter what was asked (server ignored the change).
    pub diverge_readback: Mutex<bool>,
    /// When set, every privacy fetch fails.
    pub fail_fetch: Mutex<bool>,
    recorded: Mutex<Vec<String>>,
}

impl FakeLink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn calls(&self) -> Vec<String> {
        self.recorded.lock().unwrap().clone()
    }

    fn record(&self, verb: &str) {
        self.recorded.lock().unwrap().push(verb.to_string());
    }
}

#[async_trait]
impl LinkDriver for FakeLink {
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
        self.record("block");
        self.blocked
            .lock()
            .unwrap()
            .push((jid, Some(1_700_000_000_000)));
        Ok(())
    }

    async fn unblock_user(&self, jid: String) -> Result<(), String> {
        self.record("unblock");
        self.blocked.lock().unwrap().retain(|(j, _)| j != &jid);
        Ok(())
    }

    async fn get_blocklist(&self) -> Result<Vec<(String, Option<i64>)>, String> {
        self.record("get_blocklist");
        Ok(self.blocked.lock().unwrap().clone())
    }

    async fn fetch_privacy_settings(&self) -> Result<Vec<(String, String)>, String> {
        self.record("fetch_privacy");
        if *self.fail_fetch.lock().unwrap() {
            return Err("fetch down".to_string());
        }
        if *self.diverge_readback.lock().unwrap() {
            return Ok(vec![("last".to_string(), "all".to_string())]);
        }
        Ok(self.privacy.lock().unwrap().clone())
    }

    async fn set_privacy_setting(&self, category: String, value: String) -> Result<(), String> {
        self.record(&format!("set_privacy:{category}={value}"));
        // The fake server applies the change so read-back-after-SET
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
