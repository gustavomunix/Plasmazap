// SPDX-License-Identifier: GPL-3.0-or-later
//! T58/W18: shipped pt_BR catalog — POT covers the sources, the PO
//! translates the @title strings (≠ EN), placeholders survive, and
//! msgfmt compiles the catalog when available (dev shell).

fn block_with<'a>(po: &'a str, msgid: &str) -> &'a str {
    let needle = format!("msgid \"{msgid}\"");
    let start = po
        .find(&needle)
        .unwrap_or_else(|| panic!("msgid {msgid} missing"));
    let rest = &po[start..];
    let end = rest[4..].find("\n\n").map(|i| i + 4).unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn t58_pt_br_catalog_translates_titles_and_preserves_placeholders() {
    let po = include_str!("../po/pt_BR.po");
    let pot = include_str!("../po/whatsappplasma.pot");
    // POT must carry the named-plural unread entry (i18ncp points).
    assert!(
        pot.contains("msgid_plural \"%1 unread chats\""),
        "T58: POT must include the named plural for unread chats"
    );
    for (msgid, expect) in [
        ("Chats", "Conversas"),
        ("Calls", "Chamadas"),
        ("Settings", "Configurações"),
    ] {
        let block = block_with(po, msgid);
        assert!(
            block.contains(&format!("msgstr \"{expect}\"")),
            "T58: {msgid} must translate to {expect}, block:\n{block}"
        );
    }
    // Placeholder preservation on a translated plural-carrying string.
    let block = block_with(po, "%1 unread chat");
    assert!(
        block.contains("%1"),
        "T58: %1 placeholder must survive in {block}"
    );
    assert!(
        block.contains("conversa"),
        "T58: unread-chat plural must be translated, block:\n{block}"
    );
}

#[test]
fn t58_catalog_compiles_with_msgfmt() {
    let root = env!("CARGO_MANIFEST_DIR");
    let out = std::env::temp_dir().join("whatsapp-plasma-pt_BR.mo");
    let status = std::process::Command::new("msgfmt")
        .args(["--check", "-o"])
        .arg(&out)
        .arg(format!("{root}/po/pt_BR.po"))
        .status();
    match status {
        Ok(s) => assert!(s.success(), "T58: msgfmt --check must pass on pt_BR.po"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("t58: msgfmt not on PATH, skipping compile check (run inside `nix develop`)");
        }
        Err(e) => panic!("t58: cannot run msgfmt: {e}"),
    }
}
