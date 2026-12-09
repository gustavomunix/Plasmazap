// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 settings-sync backend (Task 36, P5b-4): owns the
//! link-previews `Command` and the `FavoritesUpdate` /
//! `UnarchiveChatsSettingUpdate` crate-event intake.
//!
//! - [`on_favorites_update`] applies the whole-list replacement the
//!   phone sent through the store chats writer ([`set_favorite`], the
//!   same writer the local Favorites filter reads): listed chats become
//!   favorites, previously favorite chats absent from the list stop
//!   being favorites, and an empty list clears every favorite. Like
//!   every chat-action writer it updates existing rows only — unknown
//!   chats stay untouched (history sync owns row creation).
//! - [`on_unarchive_chats_setting_update`] persists the account's
//!   "Keep chats archived" inverse flag in `settings_kv` under
//!   `unarchive_chats` (`"true"`/`"false"`), one row, upserted.
//! - [`set_link_previews_disabled`] drives the crate's only app-state
//!   settings setter (`Client::app_state_settings()` in pinned v0.8.0
//!   `features/app_state_settings.rs:127`) through the link; the actor
//!   surfaces a link failure explicitly, never silently.
//!
//! Sticker favorites/recents are out of scope: the pinned stickers
//! facade exposes no favorites API (only the crate-internal inbound
//! dispatch in `features/stickers.rs`), so nothing is faked here.

use std::collections::HashSet;
use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};
use crate::store::chats::{ChatFilter, list_chats, resolve_canonical, set_favorite};

/// `settings_kv` key holding the `UnarchiveChatsSettingUpdate` flag.
const UNARCHIVE_CHATS_KEY: &str = "unarchive_chats";

/// Handle one settings-sync command (`SetLinkPreviewsDisabled`).
pub async fn handle_command(
    cmd: Command,
    link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    match cmd {
        Command::SetLinkPreviewsDisabled { disabled } => {
            set_link_previews_disabled(link, disabled).await?;
            Ok(None)
        }
        _ => Err(ErrorCode::Unsupported),
    }
}

/// Set the account-wide link-previews preference over the link
/// (Task 36). A link failure surfaces as `ErrorCode::Link`; the
/// preference itself is a bool, never logged.
pub async fn set_link_previews_disabled(
    link: &Arc<dyn LinkDriver>,
    disabled: bool,
) -> Result<(), ErrorCode> {
    link.set_link_previews_disabled(disabled)
        .await
        .map_err(|_| ErrorCode::Link)
}

/// `FavoritesUpdate` intake: the mutation carries the whole favorites
/// list (an empty list means no favorites), so applying it is a
/// replacement, not a merge. Idempotent on re-delivery: replaying the
/// same event changes nothing and answers `None`; a real change
/// answers one `ChatUpserted` for the first changed chat so the chat
/// list re-reads its row.
pub fn on_favorites_update(
    ev: &whatsapp_rust::types::events::FavoritesUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    let wanted_ids: Vec<String> = ev
        .action
        .favorites
        .iter()
        .filter_map(|fav| fav.id.clone())
        .filter(|id| !id.trim().is_empty())
        .collect();
    let wanted: HashSet<String> = wanted_ids
        .iter()
        .map(|id| resolve_canonical(&conn, id))
        .collect();
    let current: Vec<String> = list_chats(&conn, ChatFilter::Favorites, -1, 0)
        .iter()
        .map(|row| row.jid.clone())
        .collect();
    let current_set: HashSet<&str> = current.iter().map(String::as_str).collect();

    let mut first_changed: Option<String> = None;
    for jid in &current {
        if !wanted.contains(jid) {
            set_favorite(&conn, jid, false);
            if first_changed.is_none() {
                first_changed = Some(jid.clone());
            }
        }
    }
    for id in &wanted_ids {
        let jid = resolve_canonical(&conn, id);
        let existed = set_favorite(&conn, &jid, true);
        if existed && !current_set.contains(jid.as_str()) && first_changed.is_none() {
            first_changed = Some(jid);
        }
    }
    first_changed.map(|jid| ModelDelta::ChatUpserted { jid })
}

/// `UnarchiveChatsSettingUpdate` intake: upsert the flag into
/// `settings_kv` (`unarchive_chats` = `"true"`/`"false"`). Store-only:
/// no model delta, and re-delivery converges on the same single row.
pub fn on_unarchive_chats_setting_update(
    ev: &whatsapp_rust::types::events::UnarchiveChatsSettingUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    let value = if ev.unarchive_chats { "true" } else { "false" };
    if let Err(e) = conn.execute(
        "INSERT INTO settings_kv(key, value) VALUES(?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![UNARCHIVE_CHATS_KEY, value],
    ) {
        log::warn!("settings_kv write failed: {e}");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::messages::history::SharedDb;
    use crate::store::chats::{ChatFilter, ChatRow, list_chats, upsert_chat};
    use whatsapp_rust::Timestamp;
    use whatsapp_rust::types::events::{FavoritesUpdate, UnarchiveChatsSettingUpdate};
    use whatsapp_rust::waproto::whatsapp as wa;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const A: &str = "5511111111111@s.whatsapp.net";
    const B: &str = "5522222222222@s.whatsapp.net";

    fn ts() -> Timestamp {
        Timestamp::from_millis(1_700_000_000_000).expect("fixture timestamp in range")
    }

    fn favorites_ev(ids: &[&str]) -> FavoritesUpdate {
        let mut action = wa::sync_action_value::FavoritesAction::default();
        action.favorites = ids
            .iter()
            .map(|id| {
                let mut fav = wa::sync_action_value::favorites_action::Favorite::default();
                fav.id = Some((*id).to_string());
                fav
            })
            .collect();
        FavoritesUpdate::builder()
            .timestamp(ts())
            .action(Box::new(action))
            .from_full_sync(false)
            .build()
    }

    fn unarchive_ev(unarchive_chats: bool) -> UnarchiveChatsSettingUpdate {
        let mut action = wa::sync_action_value::UnarchiveChatsSetting::default();
        action.unarchive_chats = Some(unarchive_chats);
        UnarchiveChatsSettingUpdate::builder()
            .unarchive_chats(unarchive_chats)
            .timestamp(ts())
            .action(Box::new(action))
            .from_full_sync(false)
            .build()
    }

    fn shared_db() -> (tempfile::TempDir, SharedDb) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for jid in [A, B] {
            upsert_chat(
                &conn,
                &ChatRow {
                    jid: jid.to_string(),
                    ..ChatRow::default()
                },
            );
        }
        (dir, Arc::new(std::sync::Mutex::new(conn)))
    }

    fn fav_jids(store: &SharedDb) -> Vec<String> {
        let conn = store.lock().unwrap_or_else(|e| e.into_inner());
        let mut jids: Vec<String> = list_chats(&conn, ChatFilter::Favorites, -1, 0)
            .iter()
            .map(|r| r.jid.clone())
            .collect();
        jids.sort();
        jids
    }

    fn kv_rows(store: &SharedDb, key: &str) -> Vec<String> {
        let conn = store.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn
            .prepare("SELECT value FROM settings_kv WHERE key = ?1 ORDER BY value")
            .unwrap();
        stmt.query_map([key], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    /// Task 36: replaying the same settings events converges on one
    /// favorite set / one `unarchive_chats` KV row, and a later favorites
    /// list replaces (never merges into) the previous one — including the
    /// empty list clearing every favorite.
    #[test]
    fn settings_events_idempotent() {
        let (_dir, store) = shared_db();

        on_favorites_update(&favorites_ev(&[A]), &store);
        assert_eq!(fav_jids(&store), vec![A.to_string()]);
        // Replay: same state, and no change to surface.
        assert_eq!(on_favorites_update(&favorites_ev(&[A]), &store), None);
        assert_eq!(fav_jids(&store), vec![A.to_string()]);

        // Replacement semantics: the new list is the whole list.
        on_favorites_update(&favorites_ev(&[B]), &store);
        assert_eq!(fav_jids(&store), vec![B.to_string()]);
        on_favorites_update(&favorites_ev(&[]), &store);
        assert!(fav_jids(&store).is_empty());

        on_unarchive_chats_setting_update(&unarchive_ev(true), &store);
        on_unarchive_chats_setting_update(&unarchive_ev(true), &store);
        assert_eq!(kv_rows(&store, "unarchive_chats"), vec!["true".to_string()]);
        on_unarchive_chats_setting_update(&unarchive_ev(false), &store);
        assert_eq!(
            kv_rows(&store, "unarchive_chats"),
            vec!["false".to_string()]
        );
    }

    /// Programmable fake link: records every link-previews value it was
    /// driven with and answers one programmable result.
    struct FakeLink {
        calls: std::sync::Mutex<Vec<bool>>,
        result: std::sync::Mutex<Result<(), String>>,
    }

    impl Default for FakeLink {
        fn default() -> Self {
            Self {
                calls: std::sync::Mutex::new(Vec::new()),
                result: std::sync::Mutex::new(Ok(())),
            }
        }
    }

    #[async_trait::async_trait]
    impl LinkDriver for FakeLink {
        async fn start(
            &self,
            _paths: &crate::backend::accounts::AccountPaths,
            _key: &crate::backend::keystore::DbKey,
            _mode: Option<crate::backend::messages::PairMode>,
            _events: tokio::sync::mpsc::UnboundedSender<crate::backend::messages::DomainEvent>,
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
        async fn set_link_previews_disabled(&self, disabled: bool) -> Result<(), String> {
            self.calls.lock().unwrap().push(disabled);
            self.result.lock().unwrap().clone()
        }
    }

    /// Task 36: the toggle drives the link setter with the exact bool,
    /// through both [`set_link_previews_disabled`] and the Task-22
    /// `Command` path; a link failure surfaces as `ErrorCode::Link`.
    #[tokio::test]
    async fn link_previews_toggle_mock() {
        let fake = Arc::new(FakeLink::default());
        let link: Arc<dyn LinkDriver> = fake.clone();

        assert_eq!(set_link_previews_disabled(&link, true).await, Ok(()));
        assert_eq!(set_link_previews_disabled(&link, false).await, Ok(()));
        assert_eq!(*fake.calls.lock().unwrap(), vec![true, false]);

        assert_eq!(
            handle_command(
                Command::SetLinkPreviewsDisabled { disabled: true },
                &link,
                &None,
            )
            .await,
            Ok(None)
        );
        assert_eq!(*fake.calls.lock().unwrap(), vec![true, false, true]);

        *fake.result.lock().unwrap() = Err("link down".to_string());
        assert_eq!(
            set_link_previews_disabled(&link, true).await,
            Err(ErrorCode::Link)
        );
        assert_eq!(
            handle_command(
                Command::SetLinkPreviewsDisabled { disabled: true },
                &link,
                &None,
            )
            .await,
            Err(ErrorCode::Link)
        );
    }
}
