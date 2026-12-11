// SPDX-License-Identifier: GPL-3.0-or-later
//! Business cache (Task 34): cached profiles and catalog products in the
//! schema-v5 `business_profiles` / `catalog_products` tables. Display-only.

use rusqlite::Connection;

/// Table holding cached business profiles.
pub const PROFILE_TABLE: &str = "business_profiles";
/// Table holding cached catalog products.
pub const CATALOG_TABLE: &str = "catalog_products";

/// One `business_profiles` row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BusinessProfileRow {
    pub jid: String,
    pub name: String,
    pub description: String,
    pub cover_id: Option<String>,
}

/// One `catalog_products` row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CatalogProductRow {
    pub id: String,
    pub jid: String,
    pub title: String,
    pub price_text: String,
    pub image_url: Option<String>,
    /// Owning collection name (V9, Task 9vii); empty = ungrouped.
    pub collection: String,
}

/// Insert or refresh one cached profile (keyed by canonical JID, like
/// every lookup). Never logs the JID (it can carry a phone number).
pub fn upsert_business_profile(conn: &Connection, row: &BusinessProfileRow) {
    let canon = super::chats::resolve_canonical(conn, &row.jid);
    if let Err(e) = conn.execute(
        "INSERT INTO business_profiles(jid, name, description, cover_id)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(jid) DO UPDATE SET
           name = excluded.name,
           description = excluded.description,
           cover_id = excluded.cover_id",
        rusqlite::params![canon, row.name, row.description, row.cover_id],
    ) {
        log::warn!("upsert_business_profile failed: {e}");
    }
}

/// Cached profile for `jid`, if any.
pub fn get_profile(conn: &Connection, jid: &str) -> Option<BusinessProfileRow> {
    let canon = super::chats::resolve_canonical(conn, jid);
    conn.query_row(
        "SELECT jid, name, description, cover_id FROM business_profiles WHERE jid = ?1",
        [canon.as_str()],
        |r| {
            Ok(BusinessProfileRow {
                jid: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                cover_id: r.get(3)?,
            })
        },
    )
    .ok()
}

/// Insert or refresh a page of catalog products for `jid` (keyed by id).
pub fn upsert_products(conn: &Connection, jid: &str, products: &[CatalogProductRow]) {
    let canon = super::chats::resolve_canonical(conn, jid);
    for p in products {
        if p.id.is_empty() {
            continue;
        }
        if let Err(e) = conn.execute(
            "INSERT INTO catalog_products(id, jid, title, price_text, image_url, collection)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
               jid = excluded.jid,
               title = excluded.title,
               price_text = excluded.price_text,
               image_url = excluded.image_url,
               collection = excluded.collection",
            rusqlite::params![
                p.id,
                canon,
                p.title,
                p.price_text,
                p.image_url,
                p.collection
            ],
        ) {
            log::warn!("upsert_products failed: {e}");
        }
    }
}

/// Cached products for `jid`, in insertion (rowid) order.
pub fn get_products(conn: &Connection, jid: &str) -> Vec<CatalogProductRow> {
    let canon = super::chats::resolve_canonical(conn, jid);
    let mut stmt = match conn.prepare(
        "SELECT id, jid, title, price_text, image_url, collection FROM catalog_products
         WHERE jid = ?1 ORDER BY rowid",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([canon.as_str()], |r| {
        Ok(CatalogProductRow {
            id: r.get(0)?,
            jid: r.get(1)?,
            title: r.get(2)?,
            price_text: r.get(3)?,
            image_url: r.get(4)?,
            collection: r.get(5)?,
        })
    });
    match rows {
        Ok(list) => list.flatten().collect(),
        Err(_) => Vec::new(),
    }
}

/// Products grouped by collection (V9, Task 9vii): collections are
/// preserved as fetched, never flattened into one list. Order is
/// first-appearance (rowid) for both groups and members; the flat
/// `get_products` view remains for ungrouped callers.
pub fn get_products_grouped(conn: &Connection, jid: &str) -> Vec<(String, Vec<CatalogProductRow>)> {
    let mut out: Vec<(String, Vec<CatalogProductRow>)> = Vec::new();
    for product in get_products(conn, jid) {
        match out.iter_mut().find(|(name, _)| name == &product.collection) {
            Some((_, members)) => members.push(product),
            None => out.push((product.collection.clone(), vec![product])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    /// V9 (Task 9vii): collections round-trip grouped, not flattened.
    #[test]
    fn collections_round_trip_grouped() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let prod = |id: &str, collection: &str| CatalogProductRow {
            id: id.to_string(),
            jid: "biz@s.whatsapp.net".to_string(),
            title: id.to_string(),
            price_text: "1".to_string(),
            image_url: None,
            collection: collection.to_string(),
        };
        upsert_products(
            &conn,
            "biz@s.whatsapp.net",
            &[
                prod("p1", "Verão"),
                prod("p2", "Verão"),
                prod("p3", "Inverno"),
            ],
        );
        let grouped = get_products_grouped(&conn, "biz@s.whatsapp.net");
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].0, "Verão");
        assert_eq!(
            grouped[0]
                .1
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["p1", "p2"]
        );
        assert_eq!(grouped[1].0, "Inverno");
        assert_eq!(grouped[1].1[0].collection, "Inverno");
        assert_eq!(get_products(&conn, "biz@s.whatsapp.net").len(), 3);
    }

    /// T62/W18: profile round-trip with a fixed key (mirror of
    /// labels.rs style): upsert, read back, update overwrites, and a
    /// different business never sees another's products.
    #[test]
    fn t62_business_profile_and_products_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_business_profile(
            &conn,
            &BusinessProfileRow {
                jid: "biz@s.whatsapp.net".into(),
                name: "Loja A".into(),
                description: "primeira".into(),
                cover_id: Some("cover1".into()),
            },
        );
        let got = get_profile(&conn, "biz@s.whatsapp.net").expect("profile cached");
        assert_eq!(got.name, "Loja A");
        assert_eq!(got.description, "primeira");
        assert_eq!(got.cover_id.as_deref(), Some("cover1"));
        // Update overwrites by canonical JID (no duplicate row).
        upsert_business_profile(
            &conn,
            &BusinessProfileRow {
                jid: "biz@s.whatsapp.net".into(),
                name: "Loja A2".into(),
                description: "segunda".into(),
                cover_id: None,
            },
        );
        let got = get_profile(&conn, "biz@s.whatsapp.net").unwrap();
        assert_eq!(got.name, "Loja A2");
        assert_eq!(got.cover_id, None);
        assert!(get_profile(&conn, "other@s.whatsapp.net").is_none());

        // Products: empty id skipped; update by id; per-jid isolation.
        upsert_products(
            &conn,
            "biz@s.whatsapp.net",
            &[
                CatalogProductRow {
                    id: "p1".into(),
                    jid: "biz@s.whatsapp.net".into(),
                    title: "Velho".into(),
                    price_text: "9".into(),
                    image_url: None,
                    collection: String::new(),
                },
                CatalogProductRow {
                    id: String::new(),
                    jid: "biz@s.whatsapp.net".into(),
                    title: "Sem id".into(),
                    price_text: "0".into(),
                    image_url: None,
                    collection: String::new(),
                },
            ],
        );
        upsert_products(
            &conn,
            "biz@s.whatsapp.net",
            &[CatalogProductRow {
                id: "p1".into(),
                jid: "biz@s.whatsapp.net".into(),
                title: "Novo".into(),
                price_text: "10".into(),
                image_url: Some("file:///tmp/p.jpg".into()),
                collection: "Promo".into(),
            }],
        );
        let products = get_products(&conn, "biz@s.whatsapp.net");
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].title, "Novo");
        assert_eq!(products[0].price_text, "10");
        assert_eq!(products[0].collection, "Promo");
        assert!(get_products(&conn, "other@s.whatsapp.net").is_empty());
    }
}
