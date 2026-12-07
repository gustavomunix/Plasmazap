// SPDX-License-Identifier: GPL-3.0-or-later
//! Real link driver on the whatsapp-rust `Bot`.

use std::sync::Arc;

use async_trait::async_trait;
use diesel::RunQueryDsl;
use tokio::sync::{Mutex, mpsc};
use whatsapp_rust::bot::{Bot, BotHandle};
use whatsapp_rust::pair_code::PairCodeOptions;
use whatsapp_rust::store::{SqliteDatabase, SqliteDatabaseConfig};
use whatsapp_rust::types::events::Event;

use super::accounts::AccountPaths;
use super::actor::LinkDriver;
use super::keystore::DbKey;
use super::messages::{DomainEvent, PairMode};

/// Notes §H, ruling 2: `whatsapp.db` is encrypted through `SqliteDatabaseConfig::with_connection_init`,
/// so the URL is the plain path and never carries the key.
pub fn whatsapp_db_url(paths: &AccountPaths, _key: &DbKey) -> String {
    paths.whatsapp_db.to_string_lossy().into_owned()
}

fn db_config(key: &DbKey) -> SqliteDatabaseConfig {
    let hex = key.to_hex();
    SqliteDatabaseConfig::default().with_connection_init(move |conn| {
        diesel::sql_query("PRAGMA cipher_log_level = NONE;").execute(conn).ok();
        diesel::sql_query(format!("PRAGMA key = \"x'{hex}'\";")).execute(conn)?;
        diesel::sql_query("SELECT count(*) FROM sqlite_master;").execute(conn)?;
        Ok(())
    })
}

/// Maps a crate event to a domain event; `None` for events P0 ignores.
fn map_event(event: &Event) -> Option<DomainEvent> {
    Some(match event {
        Event::PairingQrCode(qr) => DomainEvent::QrCode { code: qr.code.clone(), timeout_secs: qr.timeout.as_secs() },
        Event::PairingCode(pc) => DomainEvent::PairCode { code: pc.code.clone(), timeout_secs: pc.timeout.as_secs() },
        Event::PairingCodeError(e) => DomainEvent::PairCodeError { message: format!("{e:?}") },
        Event::PairingQrCodesExhausted(_) => DomainEvent::QrExhausted,
        Event::PairSuccess(p) => DomainEvent::Paired { account_id: String::new(), pn: Some(p.id.user.to_string()) },
        Event::Connected(_) => DomainEvent::Connected,
        Event::Disconnected(_) => DomainEvent::Disconnected,
        Event::LoggedOut(_) => DomainEvent::LoggedOut { account_id: String::new() },
        Event::TemporaryBan(b) => DomainEvent::TemporaryBan {
            message: b.message.clone().unwrap_or_else(|| format!("{:?}, {}s", b.code, b.expire.as_secs())),
        },
        _ => return None,
    })
}

#[derive(Default)]
pub struct WaLink {
    handle: Mutex<Option<BotHandle>>,
}

impl WaLink {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl LinkDriver for WaLink {
    async fn start(
        &self,
        paths: &AccountPaths,
        key: &DbKey,
        mode: Option<PairMode>,
        events: mpsc::UnboundedSender<DomainEvent>,
    ) -> Result<(), String> {
        self.stop().await;
        let db = SqliteDatabase::open(&whatsapp_db_url(paths, key), db_config(key))
            .await
            .map_err(|e| format!("opening whatsapp.db: {e}"))?;
        let mut builder = Bot::builder().with_backend(db.store(1)).with_push_name("WhatsApp-Plasma");
        if let Some(PairMode::Code { phone }) = mode {
            builder = builder.with_pair_code(PairCodeOptions { phone_number: phone, ..Default::default() });
        }
        let bot = builder
            .on_event(move |event: Arc<Event>, _client| {
                if let Some(ev) = map_event(&event) {
                    let _ = events.send(ev);
                }
                async {}
            })
            .build()
            .await
            .map_err(|e| format!("building the WhatsApp client: {e}"))?;
        *self.handle.lock().await = Some(bot.spawn());
        Ok(())
    }

    async fn logout(&self) -> Result<(), String> {
        let client = self.handle.lock().await.as_ref().map(|h| h.client()).ok_or("not connected")?;
        let report = client.logout().await;
        match report.deregistration {
            whatsapp_rust::client::DeregistrationOutcome::Failed { source } => Err(source.to_string()),
            _ => Ok(()),
        }
    }

    async fn stop(&self) {
        if let Some(h) = self.handle.lock().await.take() {
            let report = h.shutdown().await;
            if !report.is_clean() {
                log::warn!("WhatsApp client shut down uncleanly: {report:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::accounts::account_paths;
    use std::path::Path;

    #[test]
    fn whatsapp_db_url_points_into_account_dir() {
        let key = DbKey([0x5a; 32]);
        let url = whatsapp_db_url(&account_paths(Path::new("/r"), "abc"), &key);
        assert!(url.contains("accounts/abc/whatsapp.db"), "{url}");
        assert!(!url.contains(&key.to_hex()));
    }

    #[tokio::test]
    async fn whatsapp_db_is_encrypted() {
        let d = tempfile::tempdir().unwrap();
        let paths = crate::backend::accounts::create_account_dir(d.path(), "abc").unwrap();
        let key = DbKey([7; 32]);
        drop(SqliteDatabase::open(&whatsapp_db_url(&paths, &key), db_config(&key)).await.unwrap());
        let bytes = std::fs::read(&paths.whatsapp_db).unwrap();
        assert_ne!(&bytes[..16], b"SQLite format 3\0");
    }

    #[test]
    fn crate_events_map_to_domain_events() {
        use std::time::Duration;
        use whatsapp_rust::types::events::{
            ConnectFailureReason, Connected, LoggedOut, PairSuccess, PairingQrCode, PairingQrCodesExhausted,
        };
        use whatsapp_rust::Jid;
        assert_eq!(map_event(&Event::Connected(Connected::builder().build())), Some(DomainEvent::Connected));
        let qr = PairingQrCode::builder().code("2@x".into()).timeout(Duration::from_secs(60)).build();
        assert_eq!(
            map_event(&Event::PairingQrCode(qr)),
            Some(DomainEvent::QrCode { code: "2@x".into(), timeout_secs: 60 })
        );
        let ex = PairingQrCodesExhausted::builder().disconnected(true).build();
        assert_eq!(map_event(&Event::PairingQrCodesExhausted(ex)), Some(DomainEvent::QrExhausted));
        // `pn` must come from the phone-number JID (`id.user`), not the LID.
        let ps = PairSuccess::builder()
            .id(Jid::pn("5511987654321"))
            .lid(Jid::lid("987654321"))
            .business_name(String::new())
            .platform(String::new())
            .build();
        assert_eq!(
            map_event(&Event::PairSuccess(ps)),
            Some(DomainEvent::Paired { account_id: String::new(), pn: Some("5511987654321".into()) })
        );
        let lo = LoggedOut::builder().on_connect(false).reason(ConnectFailureReason::LoggedOut).build();
        assert_eq!(
            map_event(&Event::LoggedOut(Box::new(lo))),
            Some(DomainEvent::LoggedOut { account_id: String::new() })
        );
    }
}
