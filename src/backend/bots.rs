// SPDX-License-Identifier: GPL-3.0-or-later
//! Bots backend (Task 35, P5b-3 scoped): the transient bot directory
//! and the spam report.
//!
//! The crate facade is list-only (`Client::bots().list()`, pinned
//! v0.8.0 `features/bots.rs:37`): there is no bot-chat surface in scope
//! (Meta AI is out per the macOS inventory), so the directory is
//! display-only and no chat opening is faked. The directory is cached
//! in memory only (no store file): [`refresh_bots`] replaces the cache
//! on success and leaves it untouched on failure, and the bridge model
//! re-reads it when the `BotsChanged` delta lands.
//!
//! [`report_spam`] sends one spam report for a JID (the Task 28
//! contact-info button via `AppController.reportSpam`). The crate
//! entry point is `Client::send_spam_report` (`spam_report.rs:34`),
//! driven by `WaLink`; the outcome rides back as a `SendResult`-style
//! delta, independent of `BotsChanged`. Neither handler logs JIDs,
//! persona ids or error payloads.

use std::sync::{Arc, Mutex, OnceLock};

use super::actor::LinkDriver;
use super::messages::{ErrorCode, ModelDelta};

/// One directory row, plain data for the bridge model (roles `jid`,
/// `name`, `avatarUrl`, `description`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BotEntry {
    pub jid: String,
    pub name: String,
    pub avatar_url: String,
    pub description: String,
}

/// Map one crate directory entry to a display row.
///
/// The pinned `BotListEntry` carries only `jid`, `persona_id` and the
/// optional v3 `card_title` — names, descriptions and avatars come
/// from the bot-profile MEX operation, which has no facade in the
/// pinned crate, so they stay empty here. The display name is the
/// card title when the server sent one, else the persona id.
pub fn bot_entry_from_crate(entry: &whatsapp_rust::BotListEntry) -> BotEntry {
    let jid = entry.jid.to_non_ad().to_string();
    let name = entry
        .card_title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| entry.persona_id.clone());
    BotEntry {
        jid,
        name,
        avatar_url: String::new(),
        description: String::new(),
    }
}

/// In-memory directory cache (transient; refreshed on demand only).
static CACHE: OnceLock<Mutex<Vec<BotEntry>>> = OnceLock::new();

fn cache() -> &'static Mutex<Vec<BotEntry>> {
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// The currently cached directory rows (empty until the first
/// successful refresh).
pub fn cached_bots() -> Vec<BotEntry> {
    cache().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Replace the cached directory (called by [`refresh_bots`] on
/// success; also the model reload seam).
pub fn replace_cached_bots(rows: Vec<BotEntry>) {
    *cache().lock().unwrap_or_else(|e| e.into_inner()) = rows;
}

/// `Command::RefreshBots`: fetch the directory over the link, cache it
/// in memory, and answer `BotsChanged`. A link failure keeps the
/// previous cache and surfaces `ErrorCode::Link` on the delta.
pub async fn refresh_bots(link: &Arc<dyn LinkDriver>, req_id: u64) -> ModelDelta {
    match link.bots_list().await {
        Ok(rows) => {
            replace_cached_bots(rows);
            ModelDelta::BotsChanged {
                req_id,
                error: None,
            }
        }
        Err(_) => ModelDelta::BotsChanged {
            req_id,
            error: Some(ErrorCode::Link),
        },
    }
}

/// `Command::ReportSpam`: report `jid` as spam over the link and
/// answer a `SendResult`-style delta correlated by `req_id`.
///
/// The command carries only `(req_id, jid)` — no message id, timestamp
/// or raw context (the Task 28 report button passes the contact JID
/// only) — so the link layer reports the sender JID with the crate's
/// default spam flow (see `WaLink::report_spam` in `session.rs`).
/// An unparseable JID is rejected with `Internal` before any IQ; a
/// link failure surfaces as `Link` on the delta. Never panics.
pub async fn report_spam(link: &Arc<dyn LinkDriver>, req_id: u64, jid: &str) -> ModelDelta {
    let bare: whatsapp_rust::Jid = match jid.trim().parse::<whatsapp_rust::Jid>() {
        Ok(parsed) => parsed.to_non_ad(),
        Err(_) => {
            return ModelDelta::SendResult {
                req_id,
                error: Some(ErrorCode::Internal),
            };
        }
    };
    let error = match link.report_spam(bare.to_string()).await {
        Ok(()) => None,
        Err(_) => Some(ErrorCode::Link),
    };
    ModelDelta::SendResult { req_id, error }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::messages::{DomainEvent, PairMode};
    use std::sync::Mutex;

    /// Programmable fake link: serves one bot directory and records
    /// every spam-report JID it was driven with.
    struct FakeBotsLink {
        bots: Mutex<Result<Vec<BotEntry>, String>>,
        list_calls: Mutex<usize>,
        spam_calls: Mutex<Vec<String>>,
        spam_result: Mutex<Result<(), String>>,
    }

    impl Default for FakeBotsLink {
        fn default() -> Self {
            Self {
                bots: Mutex::new(Ok(Vec::new())),
                list_calls: Mutex::new(0),
                spam_calls: Mutex::new(Vec::new()),
                spam_result: Mutex::new(Ok(())),
            }
        }
    }

    impl FakeBotsLink {
        fn with_bots(rows: Vec<BotEntry>) -> Self {
            Self {
                bots: Mutex::new(Ok(rows)),
                ..Self::default()
            }
        }
    }

    #[async_trait::async_trait]
    impl LinkDriver for FakeBotsLink {
        async fn start(
            &self,
            _paths: &crate::backend::accounts::AccountPaths,
            _key: &crate::backend::keystore::DbKey,
            _mode: Option<PairMode>,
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
            Err("unused".to_string())
        }
        async fn logout(&self) -> Result<(), String> {
            Ok(())
        }
        async fn stop(&self) {}
        async fn bots_list(&self) -> Result<Vec<BotEntry>, String> {
            *self.list_calls.lock().unwrap() += 1;
            self.bots.lock().unwrap().clone()
        }
        async fn report_spam(&self, jid: String) -> Result<(), String> {
            self.spam_calls.lock().unwrap().push(jid);
            self.spam_result.lock().unwrap().clone()
        }
    }

    fn sample_rows() -> Vec<BotEntry> {
        vec![
            BotEntry {
                jid: "10000000000000@bot".to_string(),
                name: "persona-default".to_string(),
                avatar_url: String::new(),
                description: String::new(),
            },
            BotEntry {
                jid: "20000000000000@bot".to_string(),
                name: "Try me".to_string(),
                avatar_url: String::new(),
                description: String::new(),
            },
        ]
    }

    #[tokio::test]
    async fn bots_list_mock() {
        let rows = sample_rows();
        let fake = Arc::new(FakeBotsLink::with_bots(rows.clone()));
        let link: Arc<dyn LinkDriver> = fake.clone();

        let delta = refresh_bots(&link, 7).await;
        assert_eq!(
            delta,
            ModelDelta::BotsChanged {
                req_id: 7,
                error: None
            }
        );
        assert_eq!(*fake.list_calls.lock().unwrap(), 1);
        assert_eq!(cached_bots(), rows);

        // A failing refresh surfaces the error on the delta and keeps
        // the previously cached directory (never blanks the page).
        *fake.bots.lock().unwrap() = Err("link down".to_string());
        let delta = refresh_bots(&link, 8).await;
        assert_eq!(
            delta,
            ModelDelta::BotsChanged {
                req_id: 8,
                error: Some(ErrorCode::Link)
            }
        );
        assert_eq!(cached_bots(), rows);
    }

    #[test]
    fn bot_entry_from_crate_maps_title_and_fallbacks() {
        let mut entry = whatsapp_rust::BotListEntry::new(
            "20000000000000@bot".parse().expect("bot jid"),
            "persona-second".to_string(),
        );
        entry.card_title = Some("Try me".to_string());
        let bot = bot_entry_from_crate(&entry);
        assert_eq!(bot.jid, "20000000000000@bot");
        assert_eq!(bot.name, "Try me");
        assert_eq!(bot.avatar_url, "");
        assert_eq!(bot.description, "");

        entry.card_title = None;
        let bot = bot_entry_from_crate(&entry);
        assert_eq!(bot.name, "persona-second");
    }

    #[tokio::test]
    async fn spam_report_mock() {
        let fake = Arc::new(FakeBotsLink::default());
        let link: Arc<dyn LinkDriver> = fake.clone();

        // One report, correct (device-stripped) JID, success delta.
        let delta = report_spam(&link, 42, "5511999887766:3@s.whatsapp.net").await;
        assert_eq!(
            delta,
            ModelDelta::SendResult {
                req_id: 42,
                error: None
            }
        );
        assert_eq!(
            *fake.spam_calls.lock().unwrap(),
            vec!["5511999887766@s.whatsapp.net".to_string()]
        );

        // Link failure maps to a SendResult-style error delta (never a
        // panic, never BotsChanged), and the call still happened once.
        *fake.spam_result.lock().unwrap() = Err("iq rejected".to_string());
        let delta = report_spam(&link, 43, "5511999887766@s.whatsapp.net").await;
        assert_eq!(
            delta,
            ModelDelta::SendResult {
                req_id: 43,
                error: Some(ErrorCode::Link)
            }
        );
        assert_eq!(fake.spam_calls.lock().unwrap().len(), 2);

        // An unparseable JID is rejected before any IQ is sent.
        let delta = report_spam(&link, 44, "not-a-jid").await;
        assert_eq!(
            delta,
            ModelDelta::SendResult {
                req_id: 44,
                error: Some(ErrorCode::Internal)
            }
        );
        assert_eq!(fake.spam_calls.lock().unwrap().len(), 2);
    }
}
