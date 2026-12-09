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
            "INSERT INTO catalog_products(id, jid, title, price_text, image_url)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
               jid = excluded.jid,
               title = excluded.title,
               price_text = excluded.price_text,
               image_url = excluded.image_url",
            rusqlite::params![p.id, canon, p.title, p.price_text, p.image_url],
        ) {
            log::warn!("upsert_products failed: {e}");
        }
    }
}

/// Cached products for `jid`, in insertion (rowid) order.
pub fn get_products(conn: &Connection, jid: &str) -> Vec<CatalogProductRow> {
    let canon = super::chats::resolve_canonical(conn, jid);
    let mut stmt = match conn.prepare(
        "SELECT id, jid, title, price_text, image_url FROM catalog_products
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
        })
    });
    match rows {
        Ok(list) => list.flatten().collect(),
        Err(_) => Vec::new(),
    }
}
