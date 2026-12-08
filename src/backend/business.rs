// SPDX-License-Identifier: GPL-3.0-or-later
//! Business backend (Task 34, P5b-2, display-only): business profile,
//! catalog/collections browser cache and order-message translation.
//! Own-business edit (`update_profile`/`set_cover_photo`) is out of scope.
//!
//! Live reads go through [`BusinessLink`] (faked in tests,
//! [`ClientBusinessLink`] over `Client::business()` in production),
//! mirroring `status::StatusLink`: the actor's async dispatch
//! (`run_business` via `LinkDriver::business_link`) drives it when a link
//! is live. The sync [`handle_command`] shim remains the offline fallback:
//! profile reads answer from the local cache, catalog/order fetches answer
//! `Unsupported` explicitly. Order messages translate here
//! ([`translate_order`]), never in the shared `translate.rs` logic.

use std::sync::Arc;

use async_trait::async_trait;
use whatsapp_rust::CatalogOptions;
use whatsapp_rust::CollectionOptions;
use whatsapp_rust::Jid;
use whatsapp_rust::Product;
use whatsapp_rust::client::Client;
use whatsapp_rust::waproto::whatsapp as wa;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, DomainEvent, ErrorCode, EventSink, ModelDelta};
use crate::store::business::{BusinessProfileRow, CatalogProductRow};

/// One order-message card, translated from `OrderMessage` (proto fields
/// `orderId`/`status`/`orderTitle`/`message`/`sellerJid`/`token`/
/// `totalAmount1000`+`totalCurrencyCode`, whatsapp.proto:4036). The
/// `token` is a per-order capability for `get_order`; it lives only in
/// the encrypted local `content_blob` and is never logged.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OrderCard {
    pub order_id: String,
    /// Wire status name (`INQUIRY`/`ACCEPTED`/`DECLINED`), empty if unset.
    pub status: String,
    pub title: String,
    pub message: String,
    pub item_count: i64,
    pub seller_jid: String,
    pub token: String,
    pub total_text: String,
}

/// Order detail fetched live via `Business::get_order`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OrderDetail {
    pub total_text: String,
    pub item_count: i64,
}

/// Format a thousandths-scaled amount (`Price.amount_1000`) for display:
/// `12990` + `USD` -> `"USD 12.99"`, no currency -> `"12.99"`.
pub fn format_price_text(amount_1000: i64, currency: Option<&str>) -> String {
    let sign = if amount_1000 < 0 { "-" } else { "" };
    let abs = amount_1000.unsigned_abs();
    let amount = format!("{}.{:02}", abs / 1000, (abs % 1000) / 10);
    match currency.filter(|c| !c.is_empty()) {
        Some(cur) => format!("{sign}{cur} {amount}"),
        None => format!("{sign}{amount}"),
    }
}

/// Translate an `order_message` payload to a card; `None` for any other
/// message kind.
pub fn translate_order(m: &wa::Message) -> Option<OrderCard> {
    let o = m.order_message.as_option()?;
    let status = match o.status {
        Some(wa::message::order_message::OrderStatus::INQUIRY) => "INQUIRY",
        Some(wa::message::order_message::OrderStatus::ACCEPTED) => "ACCEPTED",
        Some(wa::message::order_message::OrderStatus::DECLINED) => "DECLINED",
        Some(_) => "",
        None => "",
    };
    let total_text = o
        .total_amount1000
        .map(|a| format_price_text(a, o.total_currency_code.as_deref()))
        .unwrap_or_default();
    Some(OrderCard {
        order_id: o.order_id.clone().unwrap_or_default(),
        status: status.to_string(),
        title: o.order_title.clone().unwrap_or_default(),
        message: o.message.clone().unwrap_or_default(),
        item_count: i64::from(o.item_count.unwrap_or(0)),
        seller_jid: o.seller_jid.clone().unwrap_or_default(),
        token: o.token.clone().unwrap_or_default(),
        total_text,
    })
}

/// Local `content_blob` for one order row (JSON; stays in the encrypted
/// store, the token included for the later `get_order` fetch).
pub fn order_blob(card: &OrderCard) -> Vec<u8> {
    serde_json::json!({
        "orderId": card.order_id,
        "status": card.status,
        "title": card.title,
        "message": card.message,
        "itemCount": card.item_count,
        "sellerJid": card.seller_jid,
        "token": card.token,
        "totalText": card.total_text,
    })
    .to_string()
    .into_bytes()
}

/// Parse an [`order_blob`] back to a card.
pub fn parse_order_blob(blob: Option<&[u8]>) -> Option<OrderCard> {
    let v: serde_json::Value = serde_json::from_slice(blob?).ok()?;
    let s = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string()
    };
    Some(OrderCard {
        order_id: s("orderId"),
        status: s("status"),
        title: s("title"),
        message: s("message"),
        item_count: v.get("itemCount").and_then(|x| x.as_i64()).unwrap_or(0),
        seller_jid: s("sellerJid"),
        token: s("token"),
        total_text: s("totalText"),
    })
}

/// Transport behind catalog/collection/order reads: faked in tests,
/// [`ClientBusinessLink`] live. Verified against pinned whatsapp-rust
/// v0.8.0 `src/features/business.rs` (`get_catalog:492`,
/// `get_collections:521`, `get_order:701`). Returns plain rows so the
/// crate's `#[non_exhaustive]` types never leak into tests or the store.
#[async_trait]
pub trait BusinessLink: Send + Sync {
    async fn fetch_catalog(&self, jid: &str, after: &str)
    -> Result<Vec<CatalogProductRow>, String>;
    async fn fetch_collections(&self, jid: &str) -> Result<Vec<CatalogProductRow>, String>;
    async fn fetch_order(
        &self,
        jid: &str,
        order_id: &str,
        token: &str,
    ) -> Result<OrderDetail, String>;
}

/// Live [`BusinessLink`] over `whatsapp_rust::client::Client`.
pub struct ClientBusinessLink {
    client: Arc<Client>,
}

impl ClientBusinessLink {
    pub fn new(client: Arc<Client>) -> Self {
        Self { client }
    }
}

fn product_row(jid: &str, p: &Product) -> CatalogProductRow {
    let price = p
        .price
        .as_ref()
        .or_else(|| p.sale_price.as_ref().map(|s| &s.price));
    CatalogProductRow {
        id: p.id.clone(),
        jid: jid.to_string(),
        title: p.name.clone().unwrap_or_default(),
        price_text: price
            .map(|pr| format_price_text(pr.amount_1000, pr.currency.as_deref()))
            .unwrap_or_default(),
        image_url: p.images.first().and_then(|i| {
            i.request_image_url
                .clone()
                .or_else(|| i.original_image_url.clone())
        }),
    }
}

#[async_trait]
impl BusinessLink for ClientBusinessLink {
    async fn fetch_catalog(
        &self,
        jid: &str,
        after: &str,
    ) -> Result<Vec<CatalogProductRow>, String> {
        let parsed: Jid = jid
            .parse()
            .map_err(|e| format!("invalid business JID: {e}"))?;
        let mut opts = CatalogOptions::default();
        if !after.is_empty() {
            opts = opts.with_after(after.to_string());
        }
        let catalog = self
            .client
            .business()
            .get_catalog(&parsed, &opts)
            .await
            .map_err(|e| e.to_string())?;
        Ok(catalog
            .products
            .iter()
            .map(|p| product_row(jid, p))
            .collect())
    }

    async fn fetch_collections(&self, jid: &str) -> Result<Vec<CatalogProductRow>, String> {
        let parsed: Jid = jid
            .parse()
            .map_err(|e| format!("invalid business JID: {e}"))?;
        let opts = CollectionOptions::default();
        let collections = self
            .client
            .business()
            .get_collections(&parsed, &opts)
            .await
            .map_err(|e| e.to_string())?;
        Ok(collections
            .collections
            .iter()
            .flat_map(|c| c.products.iter().map(|p| product_row(jid, p)))
            .collect())
    }

    async fn fetch_order(
        &self,
        jid: &str,
        order_id: &str,
        token: &str,
    ) -> Result<OrderDetail, String> {
        let parsed: Jid = jid
            .parse()
            .map_err(|e| format!("invalid business JID: {e}"))?;
        let order = self
            .client
            .business()
            .get_order(&parsed, order_id, token)
            .await
            .map_err(|e| e.to_string())?;
        let total_text = order
            .price_details
            .as_ref()
            .and_then(|d| d.total.as_ref())
            .map(|pr| format_price_text(pr.amount_1000, pr.currency.as_deref()))
            .unwrap_or_default();
        Ok(OrderDetail {
            total_text,
            item_count: order.products.len() as i64,
        })
    }
}

/// Owned inputs for one async business execution.
pub struct BusinessDeps {
    pub db: SharedDb,
    pub link: Arc<dyn BusinessLink>,
    pub sink: Arc<dyn EventSink>,
}

/// Profile for `jid` from the local cache: the cached business row when
/// present, else synthesized from `contacts` (`business_name`/`about`)
/// and the chat name. Always returns a row (fields may be empty).
fn profile_from_store(conn: &rusqlite::Connection, jid: &str) -> BusinessProfileRow {
    if let Some(cached) = crate::store::business::get_profile(conn, jid) {
        return cached;
    }
    let canon = crate::store::chats::resolve_canonical(conn, jid);
    let contact: Option<(String, String)> = conn
        .query_row(
            "SELECT business_name, about FROM contacts WHERE jid = ?1",
            [canon.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let (business_name, about) = contact.unwrap_or_default();
    let chat_name: String = conn
        .query_row(
            "SELECT name FROM chats WHERE jid = ?1",
            [canon.as_str()],
            |r| r.get(0),
        )
        .unwrap_or_default();
    BusinessProfileRow {
        jid: canon,
        name: if !business_name.is_empty() {
            business_name
        } else {
            chat_name
        },
        description: about,
        cover_id: None,
    }
}

/// Run one business command against the live link + store, emitting the
/// resulting delta to the sink. Errors leave the store untouched.
pub async fn run_business_command(
    deps: &BusinessDeps,
    cmd: Command,
) -> Result<Option<ModelDelta>, ErrorCode> {
    match cmd {
        Command::FetchBusinessProfile { jid } => {
            let row = {
                let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
                let row = profile_from_store(&conn, &jid);
                crate::store::business::upsert_business_profile(&conn, &row);
                row
            };
            let delta = ModelDelta::BusinessChanged { jid: row.jid };
            deps.sink.emit(DomainEvent::Delta(delta.clone()));
            Ok(Some(delta))
        }
        Command::FetchCatalog { jid, after } => {
            let catalog = deps
                .link
                .fetch_catalog(&jid, &after)
                .await
                .map_err(|_| ErrorCode::Link)?;
            // Collections ride along best-effort (same token usually);
            // a catalog already fetched stays cached when they fail.
            let collections = deps.link.fetch_collections(&jid).await.unwrap_or_default();
            {
                let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::business::upsert_products(&conn, &jid, &catalog);
                crate::store::business::upsert_products(&conn, &jid, &collections);
            }
            let delta = ModelDelta::BusinessChanged { jid };
            deps.sink.emit(DomainEvent::Delta(delta.clone()));
            Ok(Some(delta))
        }
        Command::FetchOrder { chat, msg_id } => {
            let (row_chat, mut card) = {
                let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
                let canon = crate::store::chats::resolve_canonical(&conn, &chat);
                let row = crate::store::messages::message_by_id_canon(&conn, &canon, &msg_id)
                    .ok_or(ErrorCode::Unsupported)?;
                let card =
                    parse_order_blob(row.content_blob.as_deref()).ok_or(ErrorCode::Unsupported)?;
                (row.chat, card)
            };
            let seller = if card.seller_jid.is_empty() {
                chat.clone()
            } else {
                card.seller_jid.clone()
            };
            let detail = deps
                .link
                .fetch_order(&seller, &card.order_id, &card.token)
                .await
                .map_err(|_| ErrorCode::Link)?;
            if !detail.total_text.is_empty() {
                card.total_text = detail.total_text;
            }
            if detail.item_count > 0 {
                card.item_count = detail.item_count;
            }
            {
                let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
                let _ = conn.execute(
                    "UPDATE messages SET content_blob = ?1 WHERE chat = ?2 AND id = ?3",
                    rusqlite::params![order_blob(&card), row_chat, msg_id],
                );
            }
            let delta = ModelDelta::OrderReady {
                chat: row_chat,
                msg_id,
            };
            deps.sink.emit(DomainEvent::Delta(delta.clone()));
            Ok(Some(delta))
        }
        _ => Ok(None),
    }
}

/// Handle one business command synchronously (offline fallback): profile
/// reads answer from the local cache; catalog/order fetches need the
/// live link and answer `Unsupported` (- the actor surfaces it).
pub fn handle_command(
    cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    match cmd {
        Command::FetchBusinessProfile { jid } => {
            let Some(db) = store else {
                return Ok(None);
            };
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let row = profile_from_store(&conn, &jid);
            crate::store::business::upsert_business_profile(&conn, &row);
            Ok(Some(ModelDelta::BusinessChanged { jid: row.jid }))
        }
        _ => Err(ErrorCode::Unsupported),
    }
}

/// `BusinessStatusUpdate` intake: refresh the cached profile row once
/// per distinct state (a redelivered event with the same verified name
/// returns `None`; the ranked-name translation still runs separately).
pub fn on_business_status_update(
    ev: &whatsapp_rust::types::events::BusinessStatusUpdate,
    store: &SharedDb,
) -> Option<ModelDelta> {
    let jid = ev.jid.to_string();
    let conn = store.lock().unwrap_or_else(|e| e.into_inner());
    let existing = crate::store::business::get_profile(&conn, &jid);
    let mut row = existing.clone().unwrap_or(BusinessProfileRow {
        jid: jid.clone(),
        ..Default::default()
    });
    if let Some(name) = ev.verified_name.clone().filter(|n| !n.is_empty()) {
        row.name = name;
    }
    if existing.as_ref() == Some(&row) {
        return None;
    }
    crate::store::business::upsert_business_profile(&conn, &row);
    Some(ModelDelta::BusinessChanged { jid })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::messages::{DomainEvent, EventSink};
    use crate::store::business::{CatalogProductRow, get_products, get_profile};
    use std::sync::{Arc, Mutex};
    use whatsapp_rust::waproto::protobuf::MessageField;
    use whatsapp_rust::waproto::whatsapp as wa;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const JID: &str = "12345@s.whatsapp.net";

    #[derive(Default)]
    struct VecSink(Arc<Mutex<Vec<DomainEvent>>>);
    impl EventSink for VecSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.0.lock().unwrap().push(ev);
            true
        }
    }

    struct MockLink;
    #[async_trait::async_trait]
    impl BusinessLink for MockLink {
        async fn fetch_catalog(
            &self,
            jid: &str,
            _after: &str,
        ) -> Result<Vec<CatalogProductRow>, String> {
            Ok(vec![CatalogProductRow {
                id: "p1".into(),
                jid: jid.into(),
                title: "Widget".into(),
                price_text: "USD 12.99".into(),
                image_url: Some("https://example.invalid/p1.jpg".into()),
            }])
        }
        async fn fetch_collections(&self, jid: &str) -> Result<Vec<CatalogProductRow>, String> {
            Ok(vec![CatalogProductRow {
                id: "p2".into(),
                jid: jid.into(),
                title: "Gadget".into(),
                price_text: "EUR 3.50".into(),
                image_url: None,
            }])
        }
        async fn fetch_order(
            &self,
            _jid: &str,
            _order_id: &str,
            _token: &str,
        ) -> Result<OrderDetail, String> {
            Ok(OrderDetail {
                total_text: "USD 12.99".into(),
                item_count: 2,
            })
        }
    }

    fn deps(conn: rusqlite::Connection) -> (BusinessDeps, Arc<Mutex<Vec<DomainEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        (
            BusinessDeps {
                db: Arc::new(Mutex::new(conn)),
                link: Arc::new(MockLink),
                sink: Arc::new(VecSink(events.clone())),
            },
            events,
        )
    }

    #[tokio::test]
    async fn business_catalog_mock() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::contacts::upsert_contact(
            &conn,
            &crate::store::contacts::ContactRow {
                jid: JID.into(),
                business_name: "Acme".into(),
                about: "We sell widgets".into(),
                ..Default::default()
            },
        );
        let (deps, events) = deps(conn);
        let delta = run_business_command(&deps, Command::FetchBusinessProfile { jid: JID.into() })
            .await
            .unwrap();
        assert_eq!(delta, Some(ModelDelta::BusinessChanged { jid: JID.into() }));
        {
            let c = deps.db.lock().unwrap();
            let p = get_profile(&c, JID).expect("profile cached");
            assert_eq!(p.name, "Acme");
            assert_eq!(p.description, "We sell widgets");
        }
        let delta = run_business_command(
            &deps,
            Command::FetchCatalog {
                jid: JID.into(),
                after: String::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(delta, Some(ModelDelta::BusinessChanged { jid: JID.into() }));
        let c = deps.db.lock().unwrap();
        let products = get_products(&c, JID);
        assert_eq!(products.len(), 2, "catalog + collections products cached");
        assert_eq!(products[0].title, "Widget");
        assert_eq!(products[0].price_text, "USD 12.99");
        assert_eq!(products[1].title, "Gadget");
        drop(c);
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, DomainEvent::Delta(ModelDelta::BusinessChanged { jid }) if jid == JID)),
            "BusinessChanged delta must reach the sink"
        );
    }

    fn order_msg() -> wa::Message {
        let mut proto = wa::message::OrderMessage::default();
        proto.order_id = Some("ORDER-9".into());
        proto.order_title = Some("Spring order".into());
        proto.message = Some("Two widgets".into());
        proto.item_count = Some(2);
        proto.seller_jid = Some(JID.into());
        proto.token = Some("tok-9".into());
        proto.total_amount1000 = Some(12_990);
        proto.total_currency_code = Some("USD".into());
        proto.status = Some(wa::message::order_message::OrderStatus::ACCEPTED);
        let mut msg = wa::Message::default();
        msg.order_message = MessageField::some(proto);
        msg
    }

    #[test]
    fn order_translate_fixture() {
        let card = translate_order(&order_msg()).expect("order card");
        assert_eq!(card.order_id, "ORDER-9");
        assert_eq!(card.status, "ACCEPTED");
        assert_eq!(card.title, "Spring order");
        assert_eq!(card.message, "Two widgets");
        assert_eq!(card.item_count, 2);
        assert_eq!(card.total_text, "USD 12.99");
        assert_eq!(card.seller_jid, JID);
        let parsed = parse_order_blob(Some(&order_blob(&card))).expect("blob round-trip");
        assert_eq!(parsed, card);
        assert!(translate_order(&wa::Message::default()).is_none());
        assert_eq!(format_price_text(12_990, Some("USD")), "USD 12.99");
        assert_eq!(format_price_text(3_500, None), "3.50");
    }

    #[test]
    fn business_status_event_refresh_once() {
        use whatsapp_rust::types::events::{BusinessStatusUpdate, BusinessUpdateType};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let db: SharedDb = Arc::new(Mutex::new(conn));
        let jid: whatsapp_rust::Jid = JID.parse().unwrap();
        let ev = BusinessStatusUpdate::builder()
            .jid(jid)
            .update_type(BusinessUpdateType::VerifiedNameChanged)
            .timestamp(whatsapp_rust::wacore::time::from_secs(1_700_000_000).unwrap())
            .maybe_verified_name(Some("Acme Inc".into()))
            .product_ids(vec![])
            .collection_ids(vec![])
            .subscriptions(vec![])
            .build();
        let first = on_business_status_update(&ev, &db);
        assert_eq!(first, Some(ModelDelta::BusinessChanged { jid: JID.into() }));
        let second = on_business_status_update(&ev, &db);
        assert_eq!(
            second, None,
            "redelivered status event must not refresh twice"
        );
        let c = db.lock().unwrap();
        assert_eq!(get_profile(&c, JID).unwrap().name, "Acme Inc");
    }
}
