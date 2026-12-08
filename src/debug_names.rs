// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless `--debug-names` diagnostic: aggregate name-resolution stats over
//! the real account databases. Prints COUNTS ONLY — never the key, names,
//! phone numbers, JIDs or message contents.

use std::process::ExitCode;

use rusqlite::{Connection, OpenFlags};

use crate::backend::accounts::{account_paths, data_root, load_registry};
use crate::backend::keystore::{Oo7Store, SecretStore as _};

/// Open a SQLCipher database read-only (no migrations, no writes).
fn open_ro(path: &std::path::Path, key_hex: &str) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    conn.pragma_update(None, "cipher_log_level", "NONE")
        .map_err(|e| e.to_string())?;
    conn.pragma_update(None, "key", format!("x'{key_hex}'"))
        .map_err(|e| format!("key rejected: {e}"))?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })
    .map_err(|e| format!("probe failed (wrong key?): {e}"))?;
    Ok(conn)
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap_or(-1)
}

fn domain_of(jid: &str) -> &str {
    jid.split('@').nth(1).unwrap_or("")
}

fn user_of(jid: &str) -> &str {
    jid.split('@').next().unwrap_or(jid)
}

fn looks_phone(name: &str) -> bool {
    let mut chars = name.chars();
    if chars.next() != Some('+') {
        return false;
    }
    let mut digits = 0;
    for c in chars {
        if c.is_ascii_digit() {
            digits += 1;
        } else if !matches!(c, ' ' | '-' | '(' | ')') {
            return false;
        }
    }
    digits > 0
}

#[derive(Default)]
struct Buckets {
    subject: i64,
    stored_real: i64,
    contact_saved: i64,
    contact_push: i64,
    contact_business: i64,
    stored_fallback: i64,
    formatted_phone: i64,
    raw_user: i64,
    lid_unmapped: i64,
    alias_split: i64,
    contacts: i64,
    contacts_saved: i64,
    contacts_push: i64,
    groups_no_subject: i64,
    lastts_no_msgs: i64,
    phone_ok: i64,
}

fn compute_buckets(conn: &Connection) -> Buckets {
    let mut b = Buckets::default();
    let mut q = conn
        .prepare("SELECT jid, name FROM chats")
        .expect("chats scan");
    let jids: Vec<(String, String)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("chats rows")
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    for (jid, stored) in &jids {
        let canon = crate::store::chats::resolve_canonical(conn, jid);
        if !matches!(
            crate::store::names::domain_part(&canon),
            "s.whatsapp.net" | "lid" | ""
        ) {
            b.raw_user += 1;
            continue;
        }
        let t = stored.trim();
        let real = !t.is_empty()
            && t != jid.as_str()
            && t != crate::store::names::user_part(&canon)
            && !looks_phone(t);
        if real {
            b.stored_real += 1;
            continue;
        }
        let (saved, push, business): (String, String, String) = conn
            .query_row(
                "SELECT saved_name, push_name, business_name FROM contacts WHERE jid = ?1",
                [&canon],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap_or_default();
        if !saved.trim().is_empty() {
            b.contact_saved += 1;
            continue;
        }
        if !push.trim().is_empty() {
            b.contact_push += 1;
            continue;
        }
        if !business.trim().is_empty() {
            b.contact_business += 1;
            continue;
        }
        if !t.is_empty() {
            b.stored_fallback += 1;
            continue;
        }
        match crate::store::names::domain_part(&canon) {
            "lid" => {
                if crate::store::chats::pn_for_lid(conn, &canon).is_some() {
                    b.formatted_phone += 1;
                } else {
                    b.lid_unmapped += 1;
                    b.raw_user += 1;
                }
            }
            "s.whatsapp.net" => b.formatted_phone += 1,
            _ => b.raw_user += 1,
        }
    }
    // Groups resolve through subjects, not the DM chain above.
    let groups: i64 = conn
        .query_row(
            "SELECT count(*) FROM chats WHERE kind IN ('group','community')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if groups > 0 {
        // Reclassify: group rows were counted above as raw_user.
        b.subject = conn
            .query_row(
                "SELECT count(*) FROM groups WHERE trim(subject) <> ''",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        b.raw_user -= groups;
    }
    b.alias_split = conn
        .query_row(
            "SELECT count(*) FROM jid_alias WHERE alias <> canonical",
            [],
            |r| r.get(0),
        )
        .unwrap_or(-1);
    b.contacts = conn
        .query_row("SELECT count(*) FROM contacts", [], |r| r.get(0))
        .unwrap_or(-1);
    b.contacts_saved = conn
        .query_row(
            "SELECT count(*) FROM contacts WHERE trim(saved_name) <> ''",
            [],
            |r| r.get(0),
        )
        .unwrap_or(-1);
    b.contacts_push = conn
        .query_row(
            "SELECT count(*) FROM contacts WHERE trim(push_name) <> ''",
            [],
            |r| r.get(0),
        )
        .unwrap_or(-1);
    b.groups_no_subject = conn
        .query_row(
            "SELECT count(*) FROM groups WHERE trim(subject) = ''",
            [],
            |r| r.get(0),
        )
        .unwrap_or(-1);
    b.lastts_no_msgs = conn
        .query_row(
            "SELECT count(*) FROM chats c WHERE c.last_ts > 0
             AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.chat = c.jid)",
            [],
            |r| r.get(0),
        )
        .unwrap_or(-1);
    // Stored name already equals the canonical phone formatting: the display
    // chain bottoms out at the right phone number (mapped or native).
    for (jid, stored) in &jids {
        let canon = crate::store::chats::resolve_canonical(conn, jid);
        if crate::store::names::domain_part(&canon) == "s.whatsapp.net"
            && stored.trim()
                == crate::store::names::format_phone(crate::store::names::user_part(&canon))
        {
            b.phone_ok += 1;
        }
    }
    b
}

fn print_buckets(tag: &str, b: &Buckets) {
    println!("{tag}_subject={}", b.subject);
    println!("{tag}_stored_real={}", b.stored_real);
    println!("{tag}_contact_saved={}", b.contact_saved);
    println!("{tag}_contact_push={}", b.contact_push);
    println!("{tag}_contact_business={}", b.contact_business);
    println!("{tag}_stored_fallback={}", b.stored_fallback);
    println!("{tag}_formatted_phone={}", b.formatted_phone);
    println!("{tag}_raw_user={}", b.raw_user);
    println!("{tag}_lid_unmapped={}", b.lid_unmapped);
    println!("{tag}_alias_split={}", b.alias_split);
    println!("{tag}_contacts={}", b.contacts);
    println!("{tag}_groups_no_subject={}", b.groups_no_subject);
    println!("{tag}_lastts_no_msgs={}", b.lastts_no_msgs);
    println!("{tag}_phone_ok={}", b.phone_ok);
}

/// Headless `--debug-repair`: copy the real `app.db` to a temp dir and run
/// the actual repair path on the copy (crate `lid_pn_mapping` pairs as the
/// oracle for the link cache, real `link_alias` migration, real backfill).
/// Prints aggregate counts only. The live databases are never written.
pub fn run_repair() -> ExitCode {
    let root = data_root();
    let reg = match load_registry(&root) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("debug-repair: registry: {e}");
            return ExitCode::FAILURE;
        }
    };
    let Some(id) = reg.active.clone() else {
        eprintln!("debug-repair: no active account");
        return ExitCode::FAILURE;
    };
    let paths = account_paths(&root, &id);
    let rt = crate::runtime();
    let key_hex = match rt.block_on(Oo7Store::new().get(&id)) {
        Ok(Some(k)) => k.to_hex(),
        _ => {
            eprintln!("debug-repair: no key in keystore");
            return ExitCode::FAILURE;
        }
    };
    // Copy the (possibly WAL-backed) database; the live files stay read-only.
    let tmp = std::env::temp_dir().join(format!("wap-repair-{}", std::process::id()));
    if let Err(e) = std::fs::create_dir_all(&tmp) {
        eprintln!("debug-repair: tempdir: {e}");
        return ExitCode::FAILURE;
    }
    for name in ["app.db", "app.db-wal", "app.db-shm"] {
        let src = paths.dir.join(name);
        if src.exists()
            && let Err(e) = std::fs::copy(&src, tmp.join(name))
        {
            eprintln!("debug-repair: copy {name}: {e}");
            return ExitCode::FAILURE;
        }
    }
    let open_rw = |path: &std::path::Path| -> Result<Connection, String> {
        let conn = Connection::open(path).map_err(|e| format!("open: {e}"))?;
        conn.pragma_update(None, "cipher_log_level", "NONE")
            .map_err(|e| e.to_string())?;
        conn.pragma_update(None, "key", format!("x'{key_hex}'"))
            .map_err(|e| format!("key rejected: {e}"))?;
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|e| format!("probe failed: {e}"))?;
        Ok(conn)
    };
    let copy = match open_rw(&tmp.join("app.db")) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("debug-repair: copy: {e}");
            return ExitCode::FAILURE;
        }
    };
    print_buckets("repair_before", &compute_buckets(&copy));
    // Oracle: the crate's persisted LID∼PN pairs (what `lid_to_pn` serves on
    // a cache miss). Learning-source histogram first (protocol constants).
    let wconn = match open_ro(&paths.whatsapp_db, &key_hex) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("debug-repair: whatsapp.db: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut sources = wconn
        .prepare("SELECT learning_source, count(*) FROM lid_pn_mapping GROUP BY 1")
        .expect("sources");
    let sources: Vec<(String, i64)> = sources
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("source rows")
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    for (s, n) in &sources {
        println!("repair_mapping_source_{s}={n}");
    }
    let mut pairs = wconn
        .prepare("SELECT lid, phone_number FROM lid_pn_mapping")
        .expect("pairs");
    let pairs: Vec<(String, String)> = pairs
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("pair rows")
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    let bare_user = |v: &str, domain: &str| {
        if v.contains('@') {
            v.to_string()
        } else {
            format!("{v}@{domain}")
        }
    };
    // Our unmapped LID users (bare users, for the join).
    let mut ours: Vec<String> = copy
        .prepare(
            "SELECT DISTINCT substr(jid, 1, instr(jid,'@')-1) FROM chats WHERE jid LIKE '%@lid'
             UNION SELECT DISTINCT substr(sender, 1, instr(sender,'@')-1) FROM messages WHERE sender LIKE '%@lid'",
        )
        .expect("ours")
        .query_map([], |r| r.get(0))
        .expect("our rows")
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    ours.sort();
    ours.dedup();
    let mut linked = 0;
    for (lid, pn) in &pairs {
        if !ours.contains(lid) {
            continue;
        }
        let lid_jid = bare_user(lid, "lid");
        if crate::store::chats::pn_for_lid(&copy, &lid_jid).is_some() {
            continue;
        }
        crate::store::chats::link_alias(&copy, &lid_jid, &bare_user(pn, "s.whatsapp.net"));
        linked += 1;
    }
    println!("repair_linked={linked}");
    let backfilled = crate::store::names::backfill_chat_names(&copy);
    println!("repair_backfilled={}", backfilled.len());
    print_buckets("repair_after", &compute_buckets(&copy));
    let _ = std::fs::remove_dir_all(&tmp);
    ExitCode::SUCCESS
}

pub fn run() -> ExitCode {
    let root = data_root();
    let reg = match load_registry(&root) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("debug-names: registry: {e}");
            return ExitCode::FAILURE;
        }
    };
    let Some(id) = reg.active.clone() else {
        eprintln!("debug-names: no active account");
        return ExitCode::FAILURE;
    };
    let paired = reg
        .accounts
        .iter()
        .find(|a| a.id == id)
        .is_some_and(|a| a.paired);
    println!("active_paired={paired}");
    let paths = account_paths(&root, &id);

    // The key itself is never printed or logged.
    let rt = crate::runtime();
    let key_hex = match rt.block_on(Oo7Store::new().get(&id)) {
        Ok(Some(k)) => k.to_hex(),
        Ok(None) => {
            eprintln!("debug-names: no key in keystore");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("debug-names: keystore: {e}");
            return ExitCode::FAILURE;
        }
    };

    let conn = match open_ro(&paths.app_db, &key_hex) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("debug-names: app.db: {e}");
            return ExitCode::FAILURE;
        }
    };

    println!("--- chats ---");
    println!("chats_total={}", count(&conn, "SELECT count(*) FROM chats"));
    println!(
        "chats_dm={}",
        count(&conn, "SELECT count(*) FROM chats WHERE kind = 'dm'")
    );
    println!(
        "chats_group={}",
        count(
            &conn,
            "SELECT count(*) FROM chats WHERE kind IN ('group','community')"
        )
    );
    println!(
        "chats_other_kind={}",
        count(
            &conn,
            "SELECT count(*) FROM chats WHERE kind NOT IN ('dm','group','community')"
        )
    );
    println!(
        "chats_empty_name={}",
        count(&conn, "SELECT count(*) FROM chats WHERE trim(name) = ''")
    );

    // Name-source buckets, mirroring store::names::resolve_display_name.
    let mut subject = 0i64;
    let mut stored_real = 0i64;
    let mut contact_saved = 0i64;
    let mut contact_push = 0i64;
    let mut contact_business = 0i64;
    let mut stored_fallback = 0i64;
    let mut formatted_phone = 0i64;
    let mut raw_user = 0i64;
    let mut lid_unmapped = 0i64;
    let mut lastts_no_msgs = 0i64;
    let mut lastts_no_msgs_but_counterpart_has = 0i64;
    let mut q = conn
        .prepare("SELECT jid, kind, name, last_ts FROM chats")
        .expect("chats scan");
    let jids: Vec<(String, String, String, i64)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .expect("chats rows")
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    for (jid, kind, stored, last_ts) in &jids {
        let canon = crate::store::chats::resolve_canonical(&conn, jid);
        let is_group = !matches!(domain_of(&canon), "s.whatsapp.net" | "lid" | "");
        if is_group {
            let subj: String = conn
                .query_row("SELECT subject FROM groups WHERE jid = ?1", [&canon], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            if !subj.trim().is_empty() {
                subject += 1;
                continue;
            }
            if kind == "dm" {
                // fall through to DM chain (row kind disagrees with JID)
            } else {
                raw_user += 1;
                continue;
            }
        }
        let stored_trim = stored.trim();
        let stored_is_real = !stored_trim.is_empty()
            && stored_trim != jid
            && stored_trim != user_of(&canon)
            && !looks_phone(stored_trim);
        if stored_is_real {
            stored_real += 1;
            continue;
        }
        let (saved, push, business): (String, String, String) = conn
            .query_row(
                "SELECT saved_name, push_name, business_name FROM contacts WHERE jid = ?1",
                [&canon],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap_or_default();
        // Counterpart alias side, like the real chain.
        let (mut saved, mut push, mut business) = (saved, push, business);
        if saved.trim().is_empty() && push.trim().is_empty() && business.trim().is_empty() {
            let counterpart = match domain_of(&canon) {
                "lid" => crate::store::chats::pn_for_lid(&conn, &canon),
                "s.whatsapp.net" => crate::store::chats::lid_for_pn(&conn, &canon),
                _ => None,
            };
            if let Some(other) = counterpart {
                (saved, push, business) = conn
                    .query_row(
                        "SELECT saved_name, push_name, business_name FROM contacts WHERE jid = ?1",
                        [&other],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .unwrap_or_default();
            }
        }
        if !saved.trim().is_empty() {
            contact_saved += 1;
            continue;
        }
        if !push.trim().is_empty() {
            contact_push += 1;
            continue;
        }
        if !business.trim().is_empty() {
            contact_business += 1;
            continue;
        }
        if !stored_trim.is_empty() {
            stored_fallback += 1;
            continue;
        }
        match domain_of(&canon) {
            "lid" => {
                if crate::store::chats::pn_for_lid(&conn, &canon).is_some() {
                    formatted_phone += 1;
                } else {
                    lid_unmapped += 1;
                    raw_user += 1;
                }
            }
            "s.whatsapp.net" => formatted_phone += 1,
            _ => raw_user += 1,
        }
        // "No messages yet" with a timestamp: no message row under the
        // canonical JID. Counts only; no contents are read.
        if *last_ts > 0 {
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM messages WHERE chat = ?1",
                    [&canon],
                    |r| r.get(0),
                )
                .unwrap_or(-1);
            if n == 0 {
                lastts_no_msgs += 1;
                let counterpart = match domain_of(&canon) {
                    "lid" => crate::store::chats::pn_for_lid(&conn, &canon),
                    "s.whatsapp.net" => crate::store::chats::lid_for_pn(&conn, &canon),
                    _ => None,
                };
                if let Some(other) = counterpart {
                    let m: i64 = conn
                        .query_row(
                            "SELECT count(*) FROM messages WHERE chat = ?1",
                            [&other],
                            |r| r.get(0),
                        )
                        .unwrap_or(0);
                    if m > 0 {
                        lastts_no_msgs_but_counterpart_has += 1;
                    }
                }
            }
        }
    }
    println!("bucket_group_subject={subject}");
    println!("bucket_stored_real={stored_real}");
    println!("bucket_contact_saved={contact_saved}");
    println!("bucket_contact_push={contact_push}");
    println!("bucket_contact_business={contact_business}");
    println!("bucket_stored_fallback={stored_fallback}");
    println!("bucket_formatted_phone={formatted_phone}");
    println!("bucket_raw_user={raw_user}");
    println!("lid_unmapped_total={lid_unmapped}");
    println!("lastts_without_messages={lastts_no_msgs}");
    println!("lastts_without_messages_but_counterpart_has={lastts_no_msgs_but_counterpart_has}");

    println!("--- chat domains ---");
    let mut domains = conn
        .prepare(
            "SELECT substr(jid, instr(jid,'@')+1), kind, count(*) FROM chats GROUP BY 1, 2 ORDER BY 3 DESC",
        )
        .expect("domains");
    let domains: Vec<(String, String, i64)> = domains
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("domain rows")
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    for (d, k, n) in &domains {
        println!("domain_{d}_kind_{k}={n}");
    }
    // Latest-message kinds for chats whose preview would render empty
    // (the "No messages yet" false positives): kind distribution only.
    let mut empty_prev = conn
        .prepare(
            "SELECT m.kind, count(*) FROM chats c JOIN messages m ON m.chat = c.jid
             WHERE m.ts = (SELECT max(ts) FROM messages WHERE chat = c.jid)
             AND trim(coalesce(m.body,'')) = '' AND m.kind NOT IN ('image','video','audio','document','sticker')
             GROUP BY 1",
        )
        .expect("empty preview");
    let empty_prev: Vec<(String, i64)> = empty_prev
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("empty rows")
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    for (k, n) in &empty_prev {
        println!("empty_preview_kind_{k}={n}");
    }

    println!("--- contacts ---");
    println!(
        "contacts_total={}",
        count(&conn, "SELECT count(*) FROM contacts")
    );
    println!(
        "contacts_saved={}",
        count(
            &conn,
            "SELECT count(*) FROM contacts WHERE trim(saved_name) <> ''"
        )
    );
    println!(
        "contacts_push={}",
        count(
            &conn,
            "SELECT count(*) FROM contacts WHERE trim(push_name) <> ''"
        )
    );
    println!(
        "contacts_business={}",
        count(
            &conn,
            "SELECT count(*) FROM contacts WHERE trim(business_name) <> ''"
        )
    );
    println!(
        "contacts_lid_domain={}",
        count(
            &conn,
            "SELECT count(*) FROM contacts WHERE jid LIKE '%@lid'"
        )
    );
    println!(
        "contacts_pn_domain={}",
        count(
            &conn,
            "SELECT count(*) FROM contacts WHERE jid LIKE '%@s.whatsapp.net'"
        )
    );

    println!("--- aliases/groups/messages ---");
    println!(
        "jid_alias_total={}",
        count(&conn, "SELECT count(*) FROM jid_alias")
    );
    println!(
        "jid_alias_split={}",
        count(
            &conn,
            "SELECT count(*) FROM jid_alias WHERE alias <> canonical"
        )
    );
    println!(
        "groups_total={}",
        count(&conn, "SELECT count(*) FROM groups")
    );
    println!(
        "groups_no_subject={}",
        count(
            &conn,
            "SELECT count(*) FROM groups WHERE trim(subject) = ''"
        )
    );
    println!(
        "messages_total={}",
        count(&conn, "SELECT count(*) FROM messages")
    );
    println!(
        "chats_with_messages={}",
        count(&conn, "SELECT count(DISTINCT chat) FROM messages")
    );
    let mut kinds = conn
        .prepare("SELECT kind, count(*) FROM messages GROUP BY kind")
        .expect("kinds");
    let kinds: Vec<(String, i64)> = kinds
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("kind rows")
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    for (k, n) in kinds {
        println!("messages_kind_{k}={n}");
    }

    // Crate's own store: table inventory + counts only.
    match open_ro(&paths.whatsapp_db, &key_hex) {
        Ok(wconn) => {
            println!("--- whatsapp.db ---");
            let tables: Vec<String> = wconn
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
                .expect("tables")
                .query_map([], |r| r.get(0))
                .expect("table rows")
                .collect::<Result<_, _>>()
                .unwrap_or_default();
            println!("tables={}", tables.join(","));
            for t in &tables {
                let n: i64 = wconn
                    .query_row(&format!("SELECT count(*) FROM \"{t}\""), [], |r| r.get(0))
                    .unwrap_or(-1);
                println!("table_{t}={n}");
            }
            for t in ["lid_pn_mapping", "group_metadata"] {
                let mut cols = wconn
                    .prepare(&format!("PRAGMA table_info(\"{t}\")"))
                    .expect("table_info");
                let cols: Vec<String> = cols
                    .query_map([], |r| {
                        let name: String = r.get(1)?;
                        let ty: String = r.get(2)?;
                        Ok(format!("{name}:{ty}"))
                    })
                    .expect("col rows")
                    .collect::<Result<_, _>>()
                    .unwrap_or_default();
                println!("schema_{t}={}", cols.join(","));
            }
        }
        Err(e) => println!("whatsapp.db: {e}"),
    }
    ExitCode::SUCCESS
}
