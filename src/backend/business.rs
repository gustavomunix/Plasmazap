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
use whatsapp_rust::BusinessError;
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

/// Format a thousandths-scaled amount (`Price.amount_1000`) for display,
/// rounded to hundredths (half up, with carry): `12990` + `USD` ->
/// `"USD 12.99"`, `12999` -> `"13.00"`, no currency -> `"12.99"`.
pub fn format_price_text(amount_1000: i64, currency: Option<&str>) -> String {
    let sign = if amount_1000 < 0 { "-" } else { "" };
    let abs = amount_1000.unsigned_abs();
    let cents = (abs + 5) / 10;
    let amount = format!("{}.{:02}", cents / 100, cents % 100);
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
        Some(_) => "UNKNOWN",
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
    /// Live business-profile description (`Client::get_business_profile`;
    /// the pinned profile type carries no name/cover fields), if any.
    async fn fetch_profile_description(&self, jid: &str) -> Result<Option<String>, String>;
}

/// Page cap for the live-fetch pagination loops (safety bound only).
const MAX_CATALOG_PAGES: usize = 50;

/// User-facing mapping for a crate business error (no secrets in either
/// form): the visitor-token case is a scope limit, not a transport fault.
fn map_business_error(e: BusinessError) -> String {
    if matches!(e, BusinessError::CatalogVisitorTokenRequired) {
        "Catalog viewing is unavailable for this business yet (visitor token required).".into()
    } else {
        e.to_string()
    }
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
        collection: String::new(),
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
        // Follow `after_cursor` to the last page so one fetch caches the
        // whole catalog (capped); peer reads still need a visitor token
        // in the crate, mapped honestly by `map_business_error`.
        let mut cursor = after.to_string();
        let mut rows = Vec::new();
        for _ in 0..MAX_CATALOG_PAGES {
            let mut opts = CatalogOptions::default();
            if !cursor.is_empty() {
                opts = opts.with_after(cursor.clone());
            }
            let catalog = self
                .client
                .business()
                .get_catalog(&parsed, &opts)
                .await
                .map_err(map_business_error)?;
            rows.extend(catalog.products.iter().map(|p| product_row(jid, p)));
            match catalog.after_cursor {
                Some(c) if !c.is_empty() => cursor = c,
                _ => break,
            }
        }
        Ok(rows)
    }

    async fn fetch_collections(&self, jid: &str) -> Result<Vec<CatalogProductRow>, String> {
        let parsed: Jid = jid
            .parse()
            .map_err(|e| format!("invalid business JID: {e}"))?;
        let mut cursor = String::new();
        let mut rows = Vec::new();
        for _ in 0..MAX_CATALOG_PAGES {
            let mut opts = CollectionOptions::default();
            if !cursor.is_empty() {
                opts = opts.with_after(cursor.clone());
            }
            let collections = self
                .client
                .business()
                .get_collections(&parsed, &opts)
                .await
                .map_err(map_business_error)?;
            rows.extend(
                collections
                    .collections
                    .iter()
                    .flat_map(|c| c.products.iter().map(|p| product_row(jid, p))),
            );
            match collections.after_cursor {
                Some(c) if !c.is_empty() => cursor = c,
                _ => break,
            }
        }
        Ok(rows)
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

    async fn fetch_profile_description(&self, jid: &str) -> Result<Option<String>, String> {
        let parsed: Jid = jid
            .parse()
            .map_err(|e| format!("invalid business JID: {e}"))?;
        match self.client.get_business_profile(&parsed).await {
            Ok(Some(p)) if !p.description.is_empty() => Ok(Some(p.description)),
            Ok(_) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Owned inputs for one async business execution.
pub struct BusinessDeps {
    pub db: SharedDb,
    pub link: Arc<dyn BusinessLink>,
    pub sink: Arc<dyn EventSink>,
}

/// True when a profile row carries no displayable field at all (a blank
/// cached row must never shadow the contacts/chat synthesis below).
fn profile_is_blank(row: &BusinessProfileRow) -> bool {
    row.name.is_empty() && row.description.is_empty() && row.cover_id.is_none()
}

/// Profile for `jid` from the local cache: the cached business row when
/// present and non-blank, else synthesized from `contacts`
/// (`business_name`/`about`) and the chat name.
fn profile_from_store(conn: &rusqlite::Connection, jid: &str) -> BusinessProfileRow {
    if let Some(cached) = crate::store::business::get_profile(conn, jid)
        && !profile_is_blank(&cached)
    {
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
            let mut row = {
                let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
                profile_from_store(&conn, &jid)
            };
            // Live description (`get_business_profile`) wins when present;
            // a failed live read keeps the cached synthesis.
            if let Ok(Some(desc)) = deps.link.fetch_profile_description(&jid).await
                && !desc.is_empty()
            {
                row.description = desc;
            }
            if !profile_is_blank(&row) {
                let conn = deps.db.lock().unwrap_or_else(|e| e.into_inner());
                crate::store::business::upsert_business_profile(&conn, &row);
            }
            let delta = ModelDelta::BusinessChanged { jid: row.jid };
            deps.sink.emit(DomainEvent::Delta(delta.clone()));
            Ok(Some(delta))
        }
        Command::FetchCatalog { jid, after } => {
            let catalog = match deps.link.fetch_catalog(&jid, &after).await {
                Ok(c) => c,
                Err(e) => {
                    let delta = ModelDelta::BusinessFailed {
                        jid: jid.clone(),
                        message: e,
                    };
                    deps.sink.emit(DomainEvent::Delta(delta.clone()));
                    return Ok(Some(delta));
                }
            };
            // Collections ride along best-effort (same token usually);
            // a catalog already fetched stays cached when they fail.
            let collections = match deps.link.fetch_collections(&jid).await {
                Ok(c) => c,
                Err(e) => {
                    log::warn!("business collections fetch failed: {e}");
                    Vec::new()
                }
            };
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
                row_chat.clone()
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
                conn.execute(
                    "UPDATE messages SET content_blob = ?1 WHERE chat = ?2 AND id = ?3",
                    rusqlite::params![order_blob(&card), &row_chat, &msg_id],
                )
                .map_err(|_| ErrorCode::Storage)?;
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
                return Err(ErrorCode::Unsupported);
            };
            let conn = db.lock().unwrap_or_else(|e| e.into_inner());
            let row = profile_from_store(&conn, &jid);
            if !profile_is_blank(&row) {
                crate::store::business::upsert_business_profile(&conn, &row);
            }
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
    let name = ev.verified_name.clone().filter(|n| !n.is_empty());
    if let Some(name) = &name {
        row.name = name.clone();
    }
    // Nothing changed and nothing cached: never upsert a blank row (it
    // would shadow the contacts/chat synthesis forever).
    if existing.is_none() && name.is_none() {
        return None;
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
                collection: String::new(),
            }])
        }
        async fn fetch_collections(&self, jid: &str) -> Result<Vec<CatalogProductRow>, String> {
            Ok(vec![CatalogProductRow {
                id: "p2".into(),
                jid: jid.into(),
                title: "Gadget".into(),
                price_text: "EUR 3.50".into(),
                image_url: None,
                collection: String::new(),
            }])
        }
        async fn fetch_order(
            &self,
            _jid: &str,
            _order_id: &str,
            _token: &str,
        ) -> Result<OrderDetail, String> {
            // Distinct from the blob fixture so the rewrite is observable.
            Ok(OrderDetail {
                total_text: "USD 20.00".into(),
                item_count: 3,
            })
        }
        async fn fetch_profile_description(&self, _jid: &str) -> Result<Option<String>, String> {
            Ok(None)
        }
    }

    struct FailingLink;
    #[async_trait::async_trait]
    impl BusinessLink for FailingLink {
        async fn fetch_catalog(
            &self,
            _jid: &str,
            _after: &str,
        ) -> Result<Vec<CatalogProductRow>, String> {
            Err(
                "Catalog viewing is unavailable for this business yet (visitor token required)."
                    .into(),
            )
        }
        async fn fetch_collections(&self, _jid: &str) -> Result<Vec<CatalogProductRow>, String> {
            Err("visitor token required".into())
        }
        async fn fetch_order(
            &self,
            _jid: &str,
            _order_id: &str,
            _token: &str,
        ) -> Result<OrderDetail, String> {
            Err("visitor token required".into())
        }
        async fn fetch_profile_description(&self, _jid: &str) -> Result<Option<String>, String> {
            Ok(None)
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
        // Rounding (half up with carry), not truncation (r0 Important 6).
        assert_eq!(format_price_text(12_999, Some("USD")), "USD 13.00");
        assert_eq!(format_price_text(1_005, None), "1.01");
        assert_eq!(format_price_text(999, None), "1.00");
    }

    #[tokio::test]
    async fn business_order_mock() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let card = translate_order(&order_msg()).unwrap();
        assert!(crate::store::messages::upsert_message(
            &conn,
            &crate::store::messages::MessageRow {
                chat: JID.into(),
                id: "o1".into(),
                sender: JID.into(),
                ts: 7,
                kind: "order".into(),
                body: card.title.clone(),
                content_blob: Some(order_blob(&card)),
                ..Default::default()
            }
        ));
        let (deps, events) = deps(conn);
        let delta = run_business_command(
            &deps,
            Command::FetchOrder {
                chat: JID.into(),
                msg_id: "o1".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            delta,
            Some(ModelDelta::OrderReady {
                chat: JID.into(),
                msg_id: "o1".into()
            })
        );
        let c = deps.db.lock().unwrap();
        let row = crate::store::messages::message_by_id(&c, JID, "o1").expect("order row");
        let updated = parse_order_blob(row.content_blob.as_deref()).expect("blob rewritten");
        assert_eq!(
            updated.total_text, "USD 20.00",
            "detail total replaces blob total"
        );
        assert_eq!(updated.item_count, 3);
        assert_eq!(updated.order_id, "ORDER-9", "identity fields preserved");
        assert_eq!(updated.token, "tok-9", "token preserved for later fetches");
        drop(c);
        assert!(
            events.lock().unwrap().iter().any(|e| matches!(
                e,
                DomainEvent::Delta(ModelDelta::OrderReady { msg_id, .. }) if msg_id == "o1"
            )),
            "OrderReady delta must reach the sink"
        );
    }

    #[tokio::test]
    async fn business_catalog_error_delta() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let deps = BusinessDeps {
            db: Arc::new(Mutex::new(conn)),
            link: Arc::new(FailingLink),
            sink: Arc::new(VecSink(events.clone())),
        };
        let delta = run_business_command(
            &deps,
            Command::FetchCatalog {
                jid: JID.into(),
                after: String::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            delta,
            Some(ModelDelta::BusinessFailed {
                jid: JID.into(),
                message:
                    "Catalog viewing is unavailable for this business yet (visitor token required)."
                        .into(),
            })
        );
        assert!(
            events.lock().unwrap().iter().any(|e| matches!(
                e,
                DomainEvent::Delta(ModelDelta::BusinessFailed { jid, .. }) if jid == JID
            )),
            "BusinessFailed delta must reach the sink"
        );
    }

    #[test]
    fn business_status_event_refresh_once() {
        use whatsapp_rust::types::events::{BusinessStatusUpdate, BusinessUpdateType};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let db: SharedDb = Arc::new(Mutex::new(conn));
        let jid: whatsapp_rust::Jid = JID.parse().unwrap();
        // Nameless first event (e.g. ProductsUpdated): no blank-row
        // poisoning — nothing cached, no delta (r0 Important 4).
        let nameless = BusinessStatusUpdate::builder()
            .jid(jid.clone())
            .update_type(BusinessUpdateType::ProductsUpdated)
            .timestamp(whatsapp_rust::wacore::time::from_secs(1_700_000_000).unwrap())
            .product_ids(vec!["p1".into()])
            .collection_ids(vec![])
            .subscriptions(vec![])
            .build();
        assert_eq!(on_business_status_update(&nameless, &db), None);
        {
            let c = db.lock().unwrap();
            assert!(
                get_profile(&c, JID).is_none(),
                "nameless event must not cache a blank profile"
            );
        }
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
