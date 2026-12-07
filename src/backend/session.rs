// SPDX-License-Identifier: GPL-3.0-or-later
//! Real link driver on the whatsapp-rust `Bot`.

use std::sync::Arc;

use async_trait::async_trait;
use diesel::RunQueryDsl;
use tokio::sync::{Mutex, mpsc};
use whatsapp_rust::PresencePolicy;
use whatsapp_rust::bot::{Bot, BotHandle};
use whatsapp_rust::pair_code::PairCodeOptions;
use whatsapp_rust::store::{SqliteDatabase, SqliteDatabaseConfig};
use whatsapp_rust::types::events::Event;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::waproto::whatsapp::device_props::{AppVersion, PlatformType};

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

/// OS label shown in the phone's "Linked devices" list.
fn device_os_name(hostname: &str) -> String {
    let hostname = hostname.trim();
    if hostname.is_empty() {
        "WhatsApp-Plasma".to_string()
    } else {
        format!("WhatsApp-Plasma ({hostname})")
    }
}

/// Parses `CARGO_PKG_VERSION`-style `major.minor.patch` into device-props `AppVersion`.
fn app_version_from_str(version: &str) -> AppVersion {
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let mut app_version = AppVersion::default();
    app_version.primary = Some(parts.next().unwrap_or(0));
    app_version.secondary = Some(parts.next().unwrap_or(0));
    app_version.tertiary = Some(parts.next().unwrap_or(0));
    app_version
}

fn current_app_version() -> AppVersion {
    app_version_from_str(env!("CARGO_PKG_VERSION"))
}

fn read_hostname() -> String {
    let mut buf = [0 as libc::c_char; 256];
    // SAFETY: `buf` is a valid writable 256-byte buffer.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr(), buf.len()) };
    if rc != 0 {
        return String::new();
    }
    // SAFETY: `gethostname` NUL-terminates `buf` on success when its length is non-zero.
    let hostname = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    hostname.to_string_lossy().trim().to_string()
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
        let mut builder = Bot::builder()
            .with_backend(db.store(1))
            .with_push_name("WhatsApp-Plasma")
            .with_device_props(
                DevicePropsOverride::new()
                    .with_os(device_os_name(&read_hostname()))
                    .with_version(current_app_version())
                    .with_platform_type(PlatformType::DESKTOP),
            )
            .with_presence_policy(PresencePolicy::Manual);
        if let Some(PairMode::Code { phone }) = mode {
            builder = builder.with_pair_code(PairCodeOptions { phone_number: phone, ..Default::default() });
        }
        let bot = builder
            .on_event(move |event: Arc<Event>, client| {
                if let Some(ev) = map_event(&event) {
                    let _ = events.send(ev);
                }
                let connected = matches!(*event, Event::Connected(_));
                async move {
                    if connected {
                        // Manual policy: stay offline so the tray app does not steal notifications.
                        if let Err(e) = client.presence().set_unavailable().await {
                            log::warn!("Failed to send unavailable presence after connect: {e}");
                        }
                        // TODO(P1): send available presence when the window gains focus.
                    }
                }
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
    fn device_os_name_includes_hostname() {
        assert_eq!(device_os_name("plasma-laptop"), "WhatsApp-Plasma (plasma-laptop)");
    }

    #[test]
    fn device_os_name_falls_back_without_hostname() {
        assert_eq!(device_os_name(""), "WhatsApp-Plasma");
        assert_eq!(device_os_name("   "), "WhatsApp-Plasma");
    }

    #[test]
    fn app_version_parses_cargo_pkg_version() {
        let version = app_version_from_str("0.1.0");
        assert_eq!(version.primary, Some(0));
        assert_eq!(version.secondary, Some(1));
        assert_eq!(version.tertiary, Some(0));
    }

    #[test]
    fn app_version_parses_multi_digit_parts() {
        let version = app_version_from_str("2.3000.101234432");
        assert_eq!(version.primary, Some(2));
        assert_eq!(version.secondary, Some(3000));
        assert_eq!(version.tertiary, Some(101234432));
    }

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
