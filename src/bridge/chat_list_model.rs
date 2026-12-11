// SPDX-License-Identifier: GPL-3.0-or-later
//! `ChatListModel`: QML chat list over `store::chats`, fed by `ModelDelta`s.
//!
//! Qt face follows notes §A (Threading: `queue` closures carry plain Rust data
//! only; a `queue` `Err` drops the sink) and §B (`QAbstractListModel` overrides)
//! with §E (QML element + properties). Steady-state delta application uses only
//! `begin_insert_rows` (new chats) and `data_changed` (row updates); full
//! reloads (initial load, filter switch) use begin/end reset.
//!
//! Coalescing (plan Task 7, at most one `queue` per 16 ms per model): the hub
//! sink admits the first event per window and parks later ones in a shared
//! backlog; the admitted `queue` closure flushes the whole backlog at once.
//! A trailing backlog is also flushed by every QML invokable, so at most one
//! window of staleness can survive without further traffic.

use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use rusqlite::Connection;

use crate::backend::messages::groups::GroupMutation;
use crate::backend::messages::{
    Command, DomainEvent, ErrorCode, EventSink, Hub, ModelDelta, hub, next_req_id,
};
use crate::desktop::tray;
use crate::store::CachedConn;
use crate::store::chats::{self, CHAT_COLS, ChatFilter, ChatRow};

/// Coalescing window: at most one `queue` per model per window (Task 7).
pub const COALESCE_WINDOW: Duration = Duration::from_millis(16);

/// Minimal Qt mutation primitives a delta flush may emit (Task 7
/// inserts/updates; M-I12 adds targeted removes on filtered views).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelOp {
    BeginInsertRows { first: i32, last: i32 },
    BeginRemoveRows { first: i32, last: i32 },
    DataChanged { first: i32, last: i32 },
}

/// Window gate for the hub sink: first event per window is admitted (exactly
/// one `queue`), later events park until the next admission, an invokable,
/// or the trailing flush (F1b item 7.5).
#[derive(Debug)]
pub struct SinkGate {
    window: Duration,
    last_admit: Option<Instant>,
    /// A trailing flush is already scheduled: at most one per burst, so the
    /// last parked event is never stranded without further traffic.
    trailing: AtomicBool,
}

impl SinkGate {
    pub fn new() -> Self {
        Self {
            window: COALESCE_WINDOW,
            last_admit: None,
            trailing: AtomicBool::new(false),
        }
    }

    /// True when `now` may `queue`; records the admission instant.
    pub fn admit(&mut self, now: Instant) -> bool {
        let due = self
            .last_admit
            .is_none_or(|t| now.duration_since(t) >= self.window);
        if due {
            self.last_admit = Some(now);
        }
        due
    }

    /// True when the caller must schedule the burst's trailing flush: the
    /// first parked event per burst wins; the flush re-arms via
    /// [`clear_trailing`].
    pub fn claim_trailing(&self) -> bool {
        !self.trailing.swap(true, Ordering::SeqCst)
    }

    /// Re-arm after the trailing flush ran.
    pub fn clear_trailing(&self) {
        self.trailing.store(false, Ordering::SeqCst);
    }
}

impl Default for SinkGate {
    fn default() -> Self {
        Self::new()
    }
}

// Roles mirror `ChatRowView` fields; QML names in `role_names()`.
pub const ROLE_JID: i32 = 256;
pub const ROLE_NAME: i32 = 257;
pub const ROLE_KIND: i32 = 258;
pub const ROLE_LAST_TS: i32 = 259;
pub const ROLE_UNREAD: i32 = 260;
pub const ROLE_MUTED: i32 = 261;
pub const ROLE_LOCKED: i32 = 262;
pub const ROLE_PINNED: i32 = 263;
pub const ROLE_ARCHIVED: i32 = 264;
pub const ROLE_FAVORITE: i32 = 265;
pub const ROLE_DISPLAY_NAME: i32 = 266;
pub const ROLE_LAST_MESSAGE: i32 = 267;
pub const ROLE_LAST_MESSAGE_IS_OWN: i32 = 268;
pub const ROLE_LAST_MESSAGE_SENDER_NAME: i32 = 269;
/// True when the display name is a phone/raw-JID fallback rather than a
/// real name: the delegate shows a person/group icon, never initials.
pub const ROLE_IS_FALLBACK_NAME: i32 = 270;
/// Cached profile picture (`file://` URL, empty when unknown) for the row's
/// avatar (Task 5).
pub const ROLE_AVATAR_URL: i32 = 271;
/// Display names of the labels associated with the chat (Task 31),
/// parallel to [`ROLE_LABEL_COLORS`].
pub const ROLE_LABEL_NAMES: i32 = 272;
/// Palette-index texts of the same labels (Task 31), parallel to
/// [`ROLE_LABEL_NAMES`].
pub const ROLE_LABEL_COLORS: i32 = 273;
/// T37: manual mark-unread sentinel (unread counter stays 0).
pub const ROLE_UNREAD_MARKED: i32 = 274;
/// T37: mention count awaiting in this chat.
pub const ROLE_UNREAD_MENTION: i32 = 275;
/// T37: receipt status of the latest message (ticks).
pub const ROLE_LAST_MESSAGE_STATUS: i32 = 276;
/// T37: `typing`/`recording`/`draft`/`message`/`none`.
pub const ROLE_PREVIEW_KIND: i32 = 277;
/// T37: unsent composer draft for this chat.
pub const ROLE_DRAFT: i32 = 278;
/// T37: channel/newsletter seal.
pub const ROLE_IS_CHANNEL: i32 = 279;
/// T37: computed preview label (glyph/Voice/caption/(You)).
pub const ROLE_PREVIEW_TEXT: i32 = 280;
/// T37: own group role (`member`/`admin`/`superadmin`, empty off groups).
pub const ROLE_SELF_ROLE: i32 = 281;
/// T37: own role is admin or superadmin.
pub const ROLE_IS_ADMIN: i32 = 282;
/// T37: group announce-only mode (Task 29).
pub const ROLE_GROUP_ANNOUNCE: i32 = 283;
/// T37: group metadata locked flag (Task 29; distinct from chat lock).
pub const ROLE_GROUP_LOCKED: i32 = 284;
/// T43: parent community JID ("" for non-community chats) for the
/// indented community rows in the roster.
pub const ROLE_PARENT_COMMUNITY: i32 = 285;

/// Plain-data chat row for the model (store order: pinned first, then recency).
#[derive(Debug, Clone, PartialEq)]
pub struct ChatRowView {
    pub jid: String,
    pub name: String,
    pub kind: String,
    pub last_ts: i64,
    pub unread: i64,
    pub unread_marked: bool,
    pub unread_mention: i64,
    pub draft: String,
    /// Live typing kind for this chat (`""`/`typing`/`recording`).
    pub typing_kind: String,
    pub last_message_status: String,
    pub last_message_kind: String,
    pub last_message_seconds: Option<u32>,
    pub last_message_ptt: bool,
    pub last_message_caption: bool,
    pub self_role: String,
    pub group_announce: bool,
    pub group_locked: bool,
    pub pinned_ts: i64,
    pub muted_until: i64,
    pub archived: bool,
    pub locked: bool,
    pub favorite: bool,
    /// Resolved display name, never empty for unlocked rows (group subject →
    /// contact → push → formatted phone → raw user).
    pub display_name: String,
    /// Whether `display_name` is a phone/raw-JID fallback rather than a real
    /// name (see `store::names::is_fallback_name`).
    pub is_fallback_name: bool,
    /// Latest message preview (body, or `📷 Photo`-style media label).
    pub last_message: String,
    pub last_message_is_own: bool,
    /// Group sender of the latest message (resolved name; empty for DMs).
    pub last_message_sender_name: String,
    /// Cached profile picture (`file://` URL or empty) for this row (Task 5).
    pub avatar_url: String,
    /// Names of the labels on this chat, by label name (Task 31).
    pub label_names: Vec<String>,
    /// Palette-index texts parallel to `label_names` (Task 31).
    pub label_colors: Vec<String>,
    /// Parent community JID from the store row ("" when none).
    pub parent_community: String,
    /// Canonical JID resolved at enrich time (M-I12): `plan_upsert`
    /// matches held rows by string compare on this instead of
    /// re-resolving every held row per delta.
    pub canon_jid: String,
}

impl From<&ChatRow> for ChatRowView {
    fn from(r: &ChatRow) -> Self {
        Self {
            jid: r.jid.clone(),
            name: r.name.clone(),
            kind: r.kind.clone(),
            last_ts: r.last_ts,
            unread: r.unread,
            unread_marked: r.unread_marked,
            unread_mention: r.unread_mention,
            draft: r.draft.clone(),
            typing_kind: String::new(),
            last_message_status: String::new(),
            last_message_kind: String::new(),
            last_message_seconds: None,
            last_message_ptt: false,
            last_message_caption: false,
            self_role: String::new(),
            group_announce: false,
            group_locked: false,
            pinned_ts: r.pinned_ts,
            muted_until: r.muted_until,
            archived: r.archived,
            locked: r.locked,
            favorite: r.favorite,
            display_name: r.name.clone(),
            is_fallback_name: false,
            last_message: String::new(),
            last_message_is_own: false,
            last_message_sender_name: String::new(),
            avatar_url: String::new(),
            label_names: Vec::new(),
            label_colors: Vec::new(),
            parent_community: r.parent_community.clone().unwrap_or_default(),
            canon_jid: r.jid.clone(),
        }
    }
}

impl ChatRowView {
    /// Fill the resolved roles from the store: display name via the ranked
    /// name chain, latest-message preview plus (for groups) its sender
    /// name, sharing lookups across one reload through `cache`.
    fn enrich_cached(conn: &Connection, row: &ChatRow, cache: &mut EnrichCache) -> Self {
        let mut v = ChatRowView::from(row);
        let canon = cache
            .canon
            .entry(row.jid.clone())
            .or_insert_with(|| chats::resolve_canonical(conn, &row.jid))
            .clone();
        v.canon_jid = canon.clone();
        let (display, fallback) = cache
            .display
            .entry(canon.clone())
            .or_insert_with(|| {
                let display = crate::store::names::resolve_display_name(conn, &canon);
                let fallback = crate::store::names::is_fallback_name(&canon, &display);
                (display, fallback)
            })
            .clone();
        v.display_name = display;
        v.is_fallback_name = fallback;
        if let Some(p) = crate::store::names::latest_preview(conn, &row.jid) {
            v.last_message = p.text;
            v.last_message_is_own = p.from_me;
            v.last_message_status = p.status;
            v.last_message_kind = p.kind;
            v.last_message_seconds = p.seconds;
            v.last_message_ptt = p.ptt;
            v.last_message_caption = p.caption;
            if row.kind == "group" || row.kind == "community" {
                v.last_message_sender_name = cache
                    .sender
                    .entry(p.sender.clone())
                    .or_insert_with(|| crate::store::names::resolve_sender_name(conn, &p.sender))
                    .clone();
            }
        }
        if matches!(row.kind.as_str(), "group" | "community") {
            let own = cache_own_id(conn);
            if let Some(gv) = crate::backend::messages::groups::group_self_view(conn, &canon, &own)
            {
                v.self_role = gv.role.unwrap_or_default();
                v.group_announce = gv.announce;
                v.group_locked = gv.locked;
            }
        }
        v.avatar_url = cache
            .avatar
            .entry(canon.clone())
            .or_insert_with(|| {
                crate::store::avatars::avatar_url_for(
                    conn,
                    crate::store::avatars::AvatarOwner::Chat,
                    &canon,
                )
            })
            .clone();
        // Label chips (Task 31): names + palette texts, by label name.
        // Window batches prefill `cache.labels` via `labels_for_chats`
        // (M-I12); single-row paths fall back to the per-chat read.
        let chat_labels = match &cache.labels {
            Some(by_chat) => by_chat.get(&canon).cloned().unwrap_or_default(),
            None => crate::store::labels::labels_for_chat(conn, &canon),
        };
        v.label_names = chat_labels.iter().map(|l| l.name.clone()).collect();
        v.label_colors = chat_labels.iter().map(|l| l.color.clone()).collect();
        v
    }
}

/// Mirrors `list_chats` ordering: pinned first (by `pinned_ts`), then recency.
fn sort_key(v: &ChatRowView) -> (bool, i64, i64, String) {
    (v.pinned_ts > 0, v.pinned_ts, v.last_ts, v.jid.clone())
}

fn cache_own_id(conn: &Connection) -> String {
    conn.query_row(
        "SELECT COALESCE(pn, ''), COALESCE(lid, '') FROM account ORDER BY id LIMIT 1",
        [],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    )
    .map(|(pn, lid)| if pn.is_empty() { lid } else { pn })
    .unwrap_or_default()
}

/// T37 preview precedence: typing > draft > message.
pub fn preview_kind_for(typing_kind: &str, draft: &str, has_message: bool) -> &'static str {
    match typing_kind {
        "typing" => "typing",
        "recording" => "recording",
        _ if !draft.is_empty() => "draft",
        _ if has_message => "message",
        _ => "none",
    }
}

pub fn voice_label(secs: u32) -> String {
    format!("Voice {}:{:02}", secs / 60, secs % 60)
}

/// T37 computed preview label: caption wins; voice notes read
/// `Voice m:ss`; own messages in groups/channels get `(You)`.
pub fn preview_label(
    kind: &str,
    text: &str,
    ptt: bool,
    seconds: u32,
    from_me: bool,
    grouped: bool,
) -> String {
    let body = if kind == "audio" && ptt {
        // `text` here is the store media label unless a caption set it.
        if text.is_empty() || text.contains("Audio") || text.contains("Voice") {
            voice_label(seconds)
        } else {
            text.to_string()
        }
    } else {
        text.to_string()
    };
    if from_me && grouped && !body.is_empty() {
        format!("(You) {body}")
    } else {
        body
    }
}

/// Qt-neutral cell value; the bridge maps it to `QVariant`.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Text(String),
    Int(i64),
    Bool(bool),
    /// String list (Task 19 reaction pills): a `QStringList` variant.
    List(Vec<String>),
}

/// First-window size for the roster (F1b item 7.2): the GUI thread used to
/// enrich up to 1000 chats per reload; older windows load on `fetchMore`.
pub const CHAT_WINDOW: i64 = 200;

/// Per-reload memo for row enrichment (F1b item 7.2): rows converging on
/// one canonical JID (learned LID∼PN aliases) share every lookup but the
/// per-row latest-message preview.
#[derive(Default)]
pub struct EnrichCache {
    canon: HashMap<String, String>,
    display: HashMap<String, (String, bool)>,
    sender: HashMap<String, String>,
    avatar: HashMap<String, String>,
    /// Batched labels per canonical JID (M-I12): `Some` only on the
    /// window paths (`enrich_many`), which prefill it from one
    /// `labels_for_chats` call instead of one query per row.
    labels: Option<HashMap<String, Vec<crate::store::labels::LabelRow>>>,
}

/// Enrich a whole window sharing one cache, labels included in a
/// single batched read (M-I12).
fn enrich_many(conn: &Connection, rows: &[ChatRow]) -> Vec<ChatRowView> {
    let mut cache = EnrichCache::default();
    let jids: Vec<String> = rows.iter().map(|r| r.jid.clone()).collect();
    cache.labels = Some(crate::store::labels::labels_for_chats(conn, &jids));
    rows.iter()
        .map(|r| ChatRowView::enrich_cached(conn, r, &mut cache))
        .collect()
}

/// Filter chips (§7): 0 All, 1 Unread, 2 Favorites, 3 Groups, 4 Archived,
/// 5 Pinned (T37).
pub fn filter_from_int(v: i32) -> ChatFilter {
    match v {
        1 => ChatFilter::Unread,
        2 => ChatFilter::Favorites,
        3 => ChatFilter::Groups,
        4 => ChatFilter::Archived,
        5 => ChatFilter::Pinned,
        _ => ChatFilter::All,
    }
}

pub fn filter_to_int(f: ChatFilter) -> i32 {
    match f {
        ChatFilter::All => 0,
        ChatFilter::Unread => 1,
        ChatFilter::Favorites => 2,
        ChatFilter::Groups => 3,
        ChatFilter::Archived => 4,
        ChatFilter::Pinned => 5,
    }
}

/// Task 13 command builders shared by the QML invokables and their unit
/// tests (mirrors the `notifier.rs` `*_command` pattern): one `Command` per
/// row-menu action. `mute_command` takes a menu duration in seconds
/// (`<= 0` = always); the expiry is resolved against `now_secs`.
pub fn archive_command(jid: &str, archived: bool) -> Command {
    Command::ArchiveChat {
        chat: jid.to_string(),
        archived,
    }
}

pub fn pin_command(jid: &str, pinned: bool) -> Command {
    Command::PinChat {
        chat: jid.to_string(),
        pinned,
    }
}

pub fn mute_command(jid: &str, duration_secs: i64, now_secs: i64) -> Command {
    let until_secs = (duration_secs > 0).then(|| now_secs + duration_secs);
    Command::MuteChat {
        chat: jid.to_string(),
        until_secs,
    }
}

pub fn unmute_command(jid: &str) -> Command {
    Command::UnmuteChat {
        chat: jid.to_string(),
    }
}

/// T60: verify a password against PAM via the setuid `unix_chkpwd`
/// helper (the same check screensavers use). Fail-closed: any spawn
/// or protocol error is `false`. The password travels only through
/// the child's stdin, never argv.
pub fn verify_os_password(password: &str, user: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if password.is_empty() || user.is_empty() {
        return false;
    }
    for helper in ["/sbin/unix_chkpwd", "/usr/sbin/unix_chkpwd", "unix_chkpwd"] {
        let mut child = match Command::new(helper)
            .arg(user)
            .arg("null")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => continue,
        };
        let write_failed = match child.stdin.as_mut() {
            Some(stdin) => stdin.write_all(password.as_bytes()).is_err(),
            None => true,
        };
        if write_failed {
            let _ = child.kill();
            return false;
        }
        return matches!(child.wait(), Ok(s) if s.success());
    }
    false
}

/// T60: OS authentication for unlocking a locked chat — a KDE
/// password prompt (`kdialog --password`) whose answer is verified
/// through PAM (`unix_chkpwd`). Cancel, missing helpers, or a wrong
/// password all fail closed (`false`, chat stays locked).
pub fn os_authenticate_unlock() -> bool {
    let user = std::env::var("USER").unwrap_or_default();
    if user.is_empty() {
        return false;
    }
    let out = std::process::Command::new("kdialog")
        .args([
            "--title",
            "Plasmazap",
            "--password",
            "Enter your password to unlock this chat",
        ])
        .output();
    let Ok(out) = out else { return false };
    if !out.status.success() {
        return false;
    }
    let password = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string();
    verify_os_password(&password, &user)
}

pub fn lock_command(jid: &str, locked: bool) -> Command {
    Command::LockChat {
        chat: jid.to_string(),
        locked,
    }
}

pub fn mark_chat_read_command(jid: &str, read: bool) -> Command {
    Command::MarkChatRead {
        chat: jid.to_string(),
        read,
    }
}

pub fn delete_command(jid: &str) -> Command {
    Command::DeleteChat {
        chat: jid.to_string(),
    }
}

pub fn clear_command(jid: &str) -> Command {
    Command::ClearChat {
        chat: jid.to_string(),
    }
}

/// Split a comma-separated JID/id list from QML (M-I5 invokable shapes
/// carry one string where the command carries a `Vec`): entries trim,
/// empties drop.
pub fn split_jid_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

/// M-I5: create a group with `subject` and comma-separated
/// `participants`, or `None` for a blank subject.
pub fn create_group_command(subject: &str, participants: &str) -> Option<Command> {
    (!subject.trim().is_empty()).then(|| Command::CreateGroup {
        subject: subject.trim().to_string(),
        participants: split_jid_list(participants),
    })
}

/// Interpret an `announce`/`locked` mutation value: only an explicit
/// boolean spelling builds; anything else refuses (`None`).
fn mutation_bool(value: &str) -> Option<bool> {
    match value.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

/// M-I5: one group mutation. `action` ∈ add/remove/promote/demote
/// (comma-separated member JIDs in `value`), subject/description
/// (free text; an empty description deletes it), announce/locked
/// (boolean spellings only), leave (value ignored). Unknown actions
/// and blank chats build nothing.
pub fn group_mutate_command(chat: &str, action: &str, value: &str) -> Option<Command> {
    if chat.trim().is_empty() {
        return None;
    }
    let members = |v: &str| {
        let list = split_jid_list(v);
        (!list.is_empty()).then_some(list)
    };
    let mutation = match action.trim().to_lowercase().as_str() {
        "add" => GroupMutation::AddMembers(members(value)?),
        "remove" => GroupMutation::RemoveMembers(members(value)?),
        "promote" => GroupMutation::Promote(members(value)?),
        "demote" => GroupMutation::Demote(members(value)?),
        "subject" => {
            if value.trim().is_empty() {
                return None;
            }
            GroupMutation::Subject(value.to_string())
        }
        "description" => {
            GroupMutation::Description((!value.trim().is_empty()).then(|| value.to_string()))
        }
        "announce" => GroupMutation::Announce(mutation_bool(value)?),
        "locked" => GroupMutation::Locked(mutation_bool(value)?),
        "leave" => GroupMutation::Leave,
        _ => return None,
    };
    Some(Command::GroupMutate {
        chat: chat.to_string(),
        mutation,
    })
}

/// M-I5: fetch a group's invite link (the answer arrives as an
/// `InviteLink` delta), or `None` for a blank chat.
pub fn fetch_invite_link_command(chat: &str) -> Option<Command> {
    (!chat.trim().is_empty()).then(|| Command::FetchInviteLink {
        chat: chat.to_string(),
        reset: false,
    })
}

/// M-I5: join a group by invite code or full link (the backend
/// extracts the code), or `None` for a blank code.
pub fn join_group_command(code: &str) -> Option<Command> {
    (!code.trim().is_empty()).then(|| Command::JoinGroup {
        code: code.trim().to_string(),
    })
}

/// M-I5: the stored roster of `jid` as JSON
/// (`[{"member":…,"role":…}]`, the store row's own keys, member order).
/// The chat canonicalises first, like `contact_info_json`.
pub fn group_participants_json(conn: &Connection, jid: &str) -> String {
    let canon = chats::resolve_canonical(conn, jid);
    let items: Vec<serde_json::Value> = crate::store::groups::list_participants(conn, &canon)
        .iter()
        .map(|p| {
            serde_json::json!({
                "member": p.member,
                "role": p.role,
                "label": member_label(conn, &canon, &p.member),
            })
        })
        .collect();
    serde_json::Value::Array(items).to_string()
}

/// T54: rename the locally saved contact name (read-modify-write of
/// the contact row so peer metadata survives).
pub fn set_contact_saved_name(conn: &Connection, jid: &str, name: &str) -> bool {
    let canon = chats::resolve_canonical(conn, jid);
    let mut row = read_contact_row(conn, &canon).unwrap_or_default();
    row.jid = canon;
    row.saved_name = name.trim().to_string();
    crate::store::contacts::upsert_contact(conn, &row);
    true
}

/// T55: generic settings_kv access for local bridge prefs
/// (notify/auto-download/keep-archived ride the same table the
/// backend policies already read).
pub fn kv_get(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM settings_kv WHERE key = ?1", [key], |r| {
        r.get(0)
    })
    .ok()
}

pub fn kv_set(conn: &Connection, key: &str, value: &str) -> bool {
    conn.execute(
        "INSERT INTO settings_kv(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )
    .is_ok()
}

/// T55: notification prefs JSON (defaults on; see notifier.rs).
pub fn notify_prefs_json(conn: &Connection) -> String {
    let flag = |key: &str, default: bool| {
        kv_get(conn, &format!("notify.{key}"))
            .map(|v| v == "1")
            .unwrap_or(default)
    };
    serde_json::json!({
        "enabled": flag("enabled", true),
        "preview": flag("preview", true),
        "sound": flag("sound", true),
        "mentionsOnly": flag("mentions_only", false),
        "calls": flag("calls", true),
    })
    .to_string()
}

/// T55: persist one notification pref (`enabled|preview|sound|
/// mentions_only|calls`); unknown keys refuse.
pub fn set_notify_pref(conn: &Connection, key: &str, enabled: bool) -> bool {
    if !matches!(
        key,
        "enabled" | "preview" | "sound" | "mentions_only" | "calls"
    ) {
        return false;
    }
    kv_set(
        conn,
        &format!("notify.{key}"),
        if enabled { "1" } else { "0" },
    )
}

/// T55: measured storage for one account layout: db (+wal/shm)
/// bytes, media cache bytes + file count.
pub fn storage_usage_in(db_path: &std::path::Path) -> (u64, u64, u64) {
    let len = |suffix: &str| {
        let mut owned = db_path.as_os_str().to_os_string();
        owned.push(suffix);
        std::fs::metadata(std::path::PathBuf::from(owned))
            .map(|m| m.len())
            .unwrap_or(0)
    };
    let db_bytes = len("") + len("-wal") + len("-shm");
    let media_dir = db_path
        .parent()
        .map(|parent| parent.join("media"))
        .unwrap_or_default();
    let (mut media_bytes, mut media_files) = (0u64, 0u64);
    if let Ok(entries) = std::fs::read_dir(&media_dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                media_bytes += meta.len();
                media_files += 1;
            }
        }
    }
    (db_bytes, media_bytes, media_files)
}

/// T55: usage JSON for StoragePage (epoch = the db path itself:
/// the page echoes it back on clear, refusing cross-account races).
pub fn storage_usage_json(db_path: &std::path::Path) -> String {
    let (db_bytes, media_bytes, media_files) = storage_usage_in(db_path);
    serde_json::json!({
        "dbBytes": db_bytes,
        "mediaBytes": media_bytes,
        "mediaFiles": media_files,
        "dbPath": db_path.to_string_lossy(),
    })
    .to_string()
}

/// T55: clear the media cache files (history rows stay). Refuses
/// when the expected db path no longer matches the active one
/// (account switched since the page loaded).
pub fn clear_media_cache_in(
    media_dir: &std::path::Path,
    expected_db: &str,
    active_db: Option<&std::path::Path>,
) -> Option<u64> {
    if active_db.map(|p| p.to_string_lossy().into_owned()) != Some(expected_db.to_string()) {
        return None;
    }
    let mut cleared = 0u64;
    if let Ok(entries) = std::fs::read_dir(media_dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                let len = meta.len();
                if std::fs::remove_file(entry.path()).is_ok() {
                    cleared += len;
                }
            }
        }
    }
    Some(cleared)
}

/// T55: auto-download policy JSON (backend policy keys).
pub fn auto_download_json(conn: &Connection) -> String {
    let policy = crate::backend::media::auto_download_policy(conn);
    let mode = match policy.mode {
        crate::backend::media::AutoDownloadMode::Never => "never",
        crate::backend::media::AutoDownloadMode::Always => "always",
        crate::backend::media::AutoDownloadMode::Auto => "auto",
    };
    serde_json::json!({ "mode": mode, "maxBytes": policy.max_bytes }).to_string()
}

/// T55: persist the auto-download mode + cap (policy keys).
pub fn set_auto_download(conn: &Connection, mode: &str, max_bytes: i64) -> bool {
    if !matches!(mode, "auto" | "always" | "never") {
        return false;
    }
    kv_set(conn, "media.auto_download_mode", mode)
        && kv_set(
            conn,
            "media.auto_download_max_bytes",
            &max_bytes.to_string(),
        )
}

/// T55: keep-archived inverse of the persisted unarchive flag.
pub fn keep_archived(conn: &Connection) -> bool {
    kv_get(conn, "unarchive_chats").as_deref() != Some("true")
}

pub fn set_keep_archived(conn: &Connection, keep: bool) -> bool {
    kv_set(conn, "unarchive_chats", if keep { "false" } else { "true" })
}

/// T54: GUI-only member label (WN `member_label_dialog`): persisted
/// in the existing `settings_kv` table under
/// `member_label:<group>:<member>` (no schema change; empty clears).
pub fn member_label_key(group_jid: &str, member_jid: &str) -> String {
    format!("member_label:{group_jid}:{member_jid}")
}

pub fn set_member_label(conn: &Connection, group_jid: &str, member_jid: &str, label: &str) -> bool {
    let key = member_label_key(group_jid, member_jid);
    let trimmed = label.trim();
    let result = if trimmed.is_empty() {
        conn.execute("DELETE FROM settings_kv WHERE key = ?1", [&key])
    } else {
        conn.execute(
            "INSERT INTO settings_kv(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![key, trimmed],
        )
    };
    match result {
        Ok(_) => true,
        Err(e) => {
            log::warn!("set_member_label failed: {e}");
            false
        }
    }
}

pub fn member_label(conn: &Connection, group_jid: &str, member_jid: &str) -> String {
    let key = member_label_key(group_jid, member_jid);
    conn.query_row(
        "SELECT value FROM settings_kv WHERE key = ?1",
        [&key],
        |r| r.get::<_, String>(0),
    )
    .unwrap_or_default()
}

/// T54: stored group settings as JSON for the settings/info pages
/// (`{subject, description, announce, locked, approvalOn,
/// ephemeralSecs}`; unknown group reads defaults).
pub fn group_settings_json(conn: &Connection, jid: &str) -> String {
    let canon = chats::resolve_canonical(conn, jid);
    let meta = crate::store::groups::get_group(conn, &canon);
    let ephemeral_secs: i64 = conn
        .query_row(
            "SELECT COALESCE(ephemeral_secs, 0) FROM chats WHERE jid = ?1",
            [&canon],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let (subject, description, announce, locked, approval) = match &meta {
        Some(m) => (
            m.subject.clone(),
            m.description.clone(),
            m.announce,
            m.locked,
            m.approval.clone(),
        ),
        None => (String::new(), String::new(), false, false, String::new()),
    };
    serde_json::json!({
        "subject": subject,
        "description": description,
        "announce": announce,
        "locked": locked,
        "approvalOn": approval == "on",
        "ephemeralSecs": ephemeral_secs,
    })
    .to_string()
}

/// T54: reset invite link command (rotation rides FetchInviteLink).
pub fn reset_invite_link_command(chat: &str) -> Option<Command> {
    (!chat.trim().is_empty()).then(|| Command::FetchInviteLink {
        chat: chat.to_string(),
        reset: true,
    })
}

/// M-I5: create a label (the bridge mints the id from the command's
/// `req_id`, so parallel creates never collide), or `None` for a
/// blank name.
pub fn create_label_command(name: &str, color: &str) -> Option<Command> {
    if name.trim().is_empty() {
        return None;
    }
    let req_id = next_req_id();
    Some(Command::CreateLabel {
        req_id,
        id: format!("label-{req_id}"),
        name: name.to_string(),
        color: color.to_string(),
    })
}

/// M-I5: rename/recolor one label. There is no dedicated rename
/// command: the existing `CreateLabel` is an upsert by id on the wire
/// ("creates a new label and renames/recolors an existing one",
/// backend/labels.rs), so this sends that one command with the
/// existing id — never a create+delete pair.
pub fn rename_label_command(id: &str, name: &str, color: &str) -> Option<Command> {
    if id.trim().is_empty() || name.trim().is_empty() {
        return None;
    }
    Some(Command::CreateLabel {
        req_id: next_req_id(),
        id: id.to_string(),
        name: name.to_string(),
        color: color.to_string(),
    })
}

/// M-I5: delete one label, or `None` for a blank id.
pub fn delete_label_command(id: &str) -> Option<Command> {
    (!id.trim().is_empty()).then(|| Command::DeleteLabel {
        label_id: id.to_string(),
    })
}

/// M-I5: replace the label set of one chat (comma-separated ids; an
/// empty list clears), or `None` for a blank chat.
pub fn apply_chat_labels_command(jid: &str, label_ids: &str) -> Option<Command> {
    (!jid.trim().is_empty()).then(|| Command::ApplyChatLabels {
        jid: jid.to_string(),
        label_ids: split_jid_list(label_ids),
    })
}

/// M-I5: upsert one quick reply, or `None` for a blank id/shortcut.
pub fn set_quick_reply_command(id: &str, shortcut: &str, body: &str) -> Option<Command> {
    if id.trim().is_empty() || shortcut.trim().is_empty() {
        return None;
    }
    Some(Command::SetQuickReply {
        id: id.to_string(),
        shortcut: shortcut.to_string(),
        body: body.to_string(),
    })
}

/// M-I5: delete one quick reply, or `None` for a blank id.
pub fn delete_quick_reply_command(id: &str) -> Option<Command> {
    (!id.trim().is_empty()).then(|| Command::DeleteQuickReply { id: id.to_string() })
}

fn read_contact_row(conn: &Connection, key: &str) -> Option<crate::store::contacts::ContactRow> {
    conn.query_row(
        "SELECT jid, push_name, saved_name, business_name, about, avatar_id, blocked, is_on_wa, username
         FROM contacts WHERE jid = ?1",
        [key],
        |r| {
            Ok(crate::store::contacts::ContactRow {
                jid: r.get(0)?,
                push_name: r.get(1)?,
                saved_name: r.get(2)?,
                business_name: r.get(3)?,
                about: r.get(4)?,
                avatar_id: r.get(5)?,
                blocked: r.get(6)?,
                is_on_wa: r.get(7)?,
                username: r.get(8)?,
            })
        },
    )
    .ok()
}

/// Contact/group details for the info drawer (F2a item 3, exact invokable
/// names are the contract with F2b): JSON with `jid`, `displayName`,
/// `phone` (formatted, empty for groups and unknown numbers), `about`,
/// `avatarUrl`, `isGroup`, `blocked`, `isBusiness` and
/// `participantCount`. Built from `store::contacts` + `store::names` +
/// `avatars::avatar_url_for`; groups add the participant count from
/// `store::groups`. Never logs the values.
pub fn contact_info_json(conn: &Connection, jid: &str) -> String {
    use crate::store::{avatars::AvatarOwner, names};
    let canon = chats::resolve_canonical(conn, jid);
    let is_group = names::is_group_jid(&canon);
    let contact = read_contact_row(conn, &canon)
        .or_else(|| {
            let counterpart = match names::domain_part(&canon) {
                "lid" => chats::pn_for_lid(conn, &canon),
                "s.whatsapp.net" => chats::lid_for_pn(conn, &canon),
                _ => None,
            };
            counterpart.and_then(|other| read_contact_row(conn, &other))
        })
        .unwrap_or_default();
    let phone = if is_group {
        String::new()
    } else {
        match names::domain_part(&canon) {
            "lid" => chats::pn_for_lid(conn, &canon)
                .map(|pn| names::format_phone(names::user_part(&pn)))
                .unwrap_or_default(),
            "s.whatsapp.net" => names::format_phone(names::user_part(&canon)),
            _ => String::new(),
        }
    };
    let avatar = if is_group {
        crate::store::avatars::avatar_url_for(conn, AvatarOwner::Chat, &canon)
    } else {
        let url = crate::store::avatars::avatar_url_for(conn, AvatarOwner::Contact, &canon);
        if url.is_empty() {
            crate::store::avatars::avatar_url_for(conn, AvatarOwner::Chat, &canon)
        } else {
            url
        }
    };
    let participants = if is_group {
        crate::store::groups::list_participants(conn, &canon).len() as i64
    } else {
        0
    };
    // T54: latest inbound message context for block/report dialogs.
    let last_incoming = conn
        .query_row(
            "SELECT id, ts FROM messages WHERE chat = ?1 AND from_me = 0
             ORDER BY ts DESC, rowid DESC LIMIT 1",
            [&canon],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .ok()
        .map(
            |(msg_id, ts)| serde_json::json!({ "msgId": msg_id, "tsMs": ts.saturating_mul(1000) }),
        );
    serde_json::json!({
        "jid": canon,
        "displayName": names::resolve_display_name(conn, &canon),
        "phone": phone,
        "about": contact.about,
        "avatarUrl": avatar,
        "isGroup": is_group,
        "blocked": contact.blocked,
        "isBusiness": !contact.business_name.trim().is_empty(),
        "participantCount": participants,
        // T54: @username + business name + last-inbound context.
        "username": contact.username,
        "savedName": contact.saved_name,
        "businessName": contact.business_name,
        "lastIncoming": last_incoming,
    })
    .to_string()
}

/// Chats carrying `label_id` (Task 31), in `list_chats` order (pinned
/// first, then recency). Mirrors the `All` chip over the association
/// table: archived rows stay listed, exactly like the unfiltered roster.
fn list_chats_with_label(
    conn: &Connection,
    label_id: &str,
    limit: i64,
    offset: i64,
) -> Vec<ChatRow> {
    let sql = format!(
        "SELECT {CHAT_COLS} FROM chats
         WHERE archived = 0 AND jid IN (SELECT chat FROM chat_labels WHERE label = ?1)
         ORDER BY (pinned_ts > 0) DESC, pinned_ts DESC, last_ts DESC, jid DESC
         LIMIT ?2 OFFSET ?3"
    );
    match conn.prepare_cached(&sql).and_then(|mut q| {
        q.query_map(rusqlite::params![label_id, limit, offset], |r| {
            Ok(ChatRow {
                jid: r.get(0)?,
                kind: r.get(1)?,
                name: r.get(2)?,
                avatar_id: r.get(3)?,
                last_msg_key: r.get(4)?,
                last_ts: r.get(5)?,
                unread: r.get(6)?,
                unread_mention: r.get(7)?,
                pinned_ts: r.get(8)?,
                muted_until: r.get(9)?,
                archived: r.get(10)?,
                locked: r.get(11)?,
                favorite: r.get(12)?,
                ephemeral_secs: r.get(13)?,
                draft: r.get(14)?,
                parent_community: r.get(15)?,
                read_only: r.get(16)?,
                cleared_ts: r.get(17)?,
                read_boundary_ts: r.get(18)?,
                read_boundary_ids: r.get(19)?,
                mute_seen: r.get(20)?,
                archive_seen: r.get(21)?,
                unread_seen: r.get(22)?,
                unread_marked: r.get(23)?,
            })
        })
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
    }) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("label-filtered chat list failed: {e}");
            Vec::new()
        }
    }
}

/// Every live label as JSON (Task 31, the `labels()` invokable):
/// `[{"id":…,"name":…,"color":…}]` from `store::labels::list_labels`.
/// QML re-reads it after a `LabelsChanged` delta (the model also
/// reloads its window on that delta; see `flush_backlog`).
pub fn labels_json(conn: &Connection) -> String {
    let items: Vec<serde_json::Value> = crate::store::labels::list_labels(conn)
        .iter()
        .map(|l| {
            serde_json::json!({
                "id": l.id,
                "name": l.name,
                "color": l.color,
            })
        })
        .collect();
    serde_json::Value::Array(items).to_string()
}

/// Every quick reply as JSON (Task 32, the `quickReplies()` invokable):
/// `[{"id":…,"shortcut":…,"body":…}]` in the store's shortcut order.
/// The brief asked for a QVariantList return; pinned cxx-qt 0.8.1
/// rejects `QList<QVariant>` invokable returns ("Type not supported by
/// CXX-Qt!") and exposes no `QVariantValue` for `QVariantMap`, so the
/// shape matches `labels_json` (verified against the cxx-qt-lib 0.8.1
/// sources in the cargo registry).
pub fn quick_replies_json(conn: &Connection) -> String {
    let items: Vec<serde_json::Value> = crate::store::labels::quick_reply_list(conn)
        .iter()
        .map(|r| {
            serde_json::json!({
                "id": r.id,
                "shortcut": r.shortcut,
                "body": r.body,
            })
        })
        .collect();
    serde_json::Value::Array(items).to_string()
}

/// Planned single-row upsert: computed before any Qt signal so the wrapper can
/// `begin_insert_rows` first, then commit, then `end_insert_rows`.
#[derive(Debug, Clone)]
pub enum UpsertPlan {
    Insert {
        row: ChatRowView,
        pos: usize,
    },
    Update {
        row: ChatRowView,
        idx: usize,
    },
    /// Held row left the view (deleted, or no longer matching the
    /// active filter): drop it in place (M-I12 targeted ops).
    Remove {
        idx: usize,
    },
    Missing,
}

/// Headless state: sorted rows, filter, per-session locked-chat auth, op log.
/// The op log records what the Qt wrapper must emit; tests assert on it
/// without a Qt event loop.
pub struct ChatListState {
    rows: Vec<ChatRowView>,
    filter: ChatFilter,
    /// Active label filter (Task 31): a label id, empty for none. While
    /// set it wins over the chip `filter` in [`Self::replace`] /
    /// [`Self::plan_fetch`] (the UI drives one filter at a time).
    label_filter: String,
    /// Search text filter (labs-patterns T2), empty for none. Unlike
    /// the label filter it combines with the chip/label filters: a row
    /// must satisfy both (see [`Self::matches_search`]).
    search_text: String,
    authed: HashSet<String>,
    /// A full first window means older rows may exist (loaded on `fetchMore`).
    has_more: bool,
    ops: Vec<ModelOp>,
}

impl Default for ChatListState {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatListState {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            filter: ChatFilter::All,
            label_filter: String::new(),
            search_text: String::new(),
            authed: HashSet::new(),
            has_more: false,
            ops: Vec::new(),
        }
    }

    pub fn rows(&self) -> &[ChatRowView] {
        &self.rows
    }

    pub fn has_more(&self) -> bool {
        self.has_more
    }

    pub fn filter(&self) -> ChatFilter {
        self.filter
    }

    pub fn set_filter(&mut self, filter: ChatFilter) {
        self.filter = filter;
    }

    /// Active label-filter id (Task 31); empty means no label filter.
    pub fn label_filter(&self) -> &str {
        &self.label_filter
    }

    /// Set (or clear, with `""`) the label filter (Task 31). Takes
    /// effect on the next [`Self::replace`]; while set it wins over the
    /// chip filter.
    pub fn set_label_filter(&mut self, label_id: &str) {
        self.label_filter = label_id.to_string();
    }

    /// Active search text (labs-patterns T2); empty means no search.
    pub fn search_text(&self) -> &str {
        &self.search_text
    }

    /// Set (or clear, with `""`) the search text (labs-patterns T2).
    /// Takes effect on the next [`Self::replace`]; combines with the
    /// chip/label filters instead of replacing them.
    pub fn set_search_text(&mut self, text: &str) {
        self.search_text = text.trim().to_string();
    }

    /// Whether `row` satisfies the search text: a case-insensitive
    /// substring match over the resolved display name, the stored
    /// name or the JID. Locked rows always match (the cover owns
    /// their state, mirroring the former delegate-local search).
    fn matches_search(&self, row: &ChatRowView) -> bool {
        if self.search_text.is_empty() || row.locked {
            return true;
        }
        let q = self.search_text.to_lowercase();
        row.display_name.to_lowercase().contains(&q)
            || row.name.to_lowercase().contains(&q)
            || row.jid.to_lowercase().contains(&q)
    }

    pub fn total_unread(&self) -> i64 {
        self.rows.iter().map(|r| r.unread).sum()
    }

    /// Drop all rows (logout/account wipe); the next auto-open reloads.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.label_filter.clear();
        self.search_text.clear();
        self.authed.clear();
        self.has_more = false;
        self.ops.clear();
    }

    /// T37: live typing kind for a held row (`""` clears); queues a
    /// data-changed op so the preview role refreshes.
    pub fn set_typing_kind(&mut self, jid: &str, kind: &str) {
        if let Some(idx) = self
            .rows
            .iter()
            .position(|r| r.jid == jid || r.canon_jid == jid)
            && self.rows[idx].typing_kind != kind
        {
            self.rows[idx].typing_kind = kind.to_string();
            self.ops.push(ModelOp::DataChanged {
                first: idx as i32,
                last: idx as i32,
            });
        }
    }

    pub fn is_authed(&self, jid: &str) -> bool {
        self.authed.contains(jid)
    }

    /// T62: a community child is hidden only when its parent is
    /// collapsed AND no search is active (search expands parents so
    /// matches are never buried under a collapsed community).
    pub fn community_child_visible(
        parent_community: &str,
        collapsed: &std::collections::HashSet<String>,
        search_active: bool,
    ) -> bool {
        parent_community.is_empty() || search_active || !collapsed.contains(parent_community)
    }

    /// T60/W18: per-session auth for a locked chat requires OS proof.
    /// `unlock` runs the OS authenticator (kdialog password prompt
    /// verified through PAM `unix_chkpwd`, fail-closed when any helper
    /// is missing or the user cancels); `unlock_with_proof` is the
    /// testable core. Until authed, the row renders blurred
    /// (`isLocked`) and the name stays hidden.
    pub fn unlock(&mut self, jid: &str) -> bool {
        self.unlock_with_proof(jid, os_authenticate_unlock())
    }

    pub fn unlock_with_proof(&mut self, jid: &str, proof_valid: bool) -> bool {
        if proof_valid {
            self.authed.insert(jid.to_string());
            true
        } else {
            false
        }
    }

    /// T60: auto-relock — forget every per-session unlock (section
    /// switch / focus loss handled by the shell calling this).
    pub fn relock_all(&mut self) {
        self.authed.clear();
    }

    /// `muted_until` is seconds-epoch (store timestamps are `as_secs`); a
    /// zero/past value means unmuted.
    pub fn is_muted_at(muted_until: i64, now_secs: i64) -> bool {
        muted_until > now_secs
    }

    /// Cell value for `data()`; locked rows hide the name until authed.
    pub fn cell(&self, idx: usize, role: i32, now_secs: i64) -> Cell {
        let Some(r) = self.rows.get(idx) else {
            return Cell::Text(String::new());
        };
        let hidden = r.locked && !self.authed.contains(&r.jid);
        match role {
            ROLE_JID => Cell::Text(r.jid.clone()),
            ROLE_NAME => Cell::Text(if hidden {
                String::new()
            } else {
                r.name.clone()
            }),
            ROLE_KIND => Cell::Text(r.kind.clone()),
            ROLE_LAST_TS => Cell::Int(if hidden { 0 } else { r.last_ts }),
            ROLE_UNREAD => Cell::Int(if hidden { 0 } else { r.unread }),
            ROLE_MUTED => Cell::Bool(Self::is_muted_at(r.muted_until, now_secs)),
            ROLE_LOCKED => Cell::Bool(r.locked && !self.authed.contains(&r.jid)),
            ROLE_PINNED => Cell::Bool(r.pinned_ts > 0),
            ROLE_ARCHIVED => Cell::Bool(r.archived),
            ROLE_FAVORITE => Cell::Bool(r.favorite),
            ROLE_DISPLAY_NAME => Cell::Text(if hidden {
                String::new()
            } else {
                r.display_name.clone()
            }),
            ROLE_LAST_MESSAGE => Cell::Text(if hidden {
                String::new()
            } else {
                r.last_message.clone()
            }),
            ROLE_LAST_MESSAGE_IS_OWN => Cell::Bool(!hidden && r.last_message_is_own),
            ROLE_LAST_MESSAGE_SENDER_NAME => Cell::Text(if hidden {
                String::new()
            } else {
                r.last_message_sender_name.clone()
            }),
            ROLE_IS_FALLBACK_NAME => Cell::Bool(!hidden && r.is_fallback_name),
            ROLE_AVATAR_URL => Cell::Text(if hidden {
                String::new()
            } else {
                r.avatar_url.clone()
            }),
            ROLE_LABEL_NAMES => Cell::List(if hidden {
                Vec::new()
            } else {
                r.label_names.clone()
            }),
            ROLE_LABEL_COLORS => Cell::List(if hidden {
                Vec::new()
            } else {
                r.label_colors.clone()
            }),
            ROLE_UNREAD_MARKED => Cell::Bool(!hidden && r.unread_marked),
            ROLE_UNREAD_MENTION => Cell::Int(if hidden { 0 } else { r.unread_mention }),
            ROLE_LAST_MESSAGE_STATUS => Cell::Text(if hidden {
                String::new()
            } else {
                r.last_message_status.clone()
            }),
            ROLE_PREVIEW_KIND => Cell::Text(
                preview_kind_for(&r.typing_kind, &r.draft, !r.last_message.is_empty()).to_string(),
            ),
            ROLE_DRAFT => Cell::Text(if hidden {
                String::new()
            } else {
                r.draft.clone()
            }),
            ROLE_IS_CHANNEL => Cell::Bool(matches!(r.kind.as_str(), "newsletter" | "channel")),
            ROLE_PREVIEW_TEXT => {
                let grouped = matches!(
                    r.kind.as_str(),
                    "group" | "community" | "newsletter" | "channel"
                );
                Cell::Text(if hidden {
                    String::new()
                } else {
                    preview_label(
                        &r.last_message_kind,
                        &r.last_message,
                        r.last_message_ptt,
                        r.last_message_seconds.unwrap_or(0),
                        r.last_message_is_own,
                        grouped,
                    )
                })
            }
            ROLE_SELF_ROLE => Cell::Text(if hidden {
                String::new()
            } else {
                r.self_role.clone()
            }),
            ROLE_IS_ADMIN => Cell::Bool(matches!(r.self_role.as_str(), "admin" | "superadmin")),
            ROLE_GROUP_ANNOUNCE => Cell::Bool(r.group_announce),
            ROLE_GROUP_LOCKED => Cell::Bool(r.group_locked),
            ROLE_PARENT_COMMUNITY => Cell::Text(if hidden {
                String::new()
            } else {
                r.parent_community.clone()
            }),
            _ => Cell::Text(String::new()),
        }
    }

    /// Full reload honoring the filter (Qt wraps it in begin/end reset):
    /// the first `CHAT_WINDOW` rows only — older windows load on
    /// `fetchMore`, so one reload never enriches the whole account.
    /// One window of store rows for the active filters: the label
    /// filter (Task 31) wins over the chip filter while set.
    fn window(&self, conn: &Connection, offset: i64) -> Vec<ChatRow> {
        if self.label_filter.is_empty() {
            chats::list_chats(conn, self.filter, CHAT_WINDOW, offset)
        } else {
            list_chats_with_label(conn, &self.label_filter, CHAT_WINDOW, offset)
        }
    }

    /// Every store row for the active chip/label filters, page by
    /// page. Only the search path needs the full set (the resolved
    /// display name is not a stored column, so search filters after
    /// enrichment); small accounts stay well inside one page.
    fn window_all(&self, conn: &Connection) -> Vec<ChatRow> {
        let mut out = Vec::new();
        let mut offset: i64 = 0;
        loop {
            let page = self.window(conn, offset);
            let short = (page.len() as i64) < CHAT_WINDOW;
            offset += page.len() as i64;
            out.extend(page);
            if short {
                break;
            }
        }
        out
    }

    /// All rows matching the active search, in list order (pinned
    /// first, then recency — `sort_key` descending).
    fn matched_rows(&self, conn: &Connection) -> Vec<ChatRowView> {
        let mut rows = enrich_many(conn, &self.window_all(conn));
        rows.retain(|r| self.matches_search(r));
        rows.sort_by_key(|a| std::cmp::Reverse(sort_key(a)));
        rows
    }

    pub fn replace(&mut self, conn: &Connection) {
        if self.search_text.is_empty() {
            self.rows = enrich_many(conn, &self.window(conn, 0));
            self.has_more = self.rows.len() as i64 == CHAT_WINDOW;
            return;
        }
        let matched = self.matched_rows(conn);
        self.has_more = matched.len() as i64 > CHAT_WINDOW;
        self.rows = matched.into_iter().take(CHAT_WINDOW as usize).collect();
    }

    /// Plan the next older window after the held rows (Qt brackets commit).
    pub fn plan_fetch(&self, conn: &Connection) -> Vec<ChatRowView> {
        if !self.has_more {
            return Vec::new();
        }
        if self.search_text.is_empty() {
            return enrich_many(conn, &self.window(conn, self.rows.len() as i64));
        }
        let matched = self.matched_rows(conn);
        let start = self.rows.len();
        if start >= matched.len() {
            return Vec::new();
        }
        let end = (start + CHAT_WINDOW as usize).min(matched.len());
        matched[start..end].to_vec()
    }

    /// Commit a fetched window; exactly one Qt primitive (or none). A short
    /// window clears `has_more`: the account is fully loaded.
    pub fn commit_fetch(&mut self, rows: Vec<ChatRowView>) -> Option<ModelOp> {
        if rows.is_empty() {
            self.has_more = false;
            return None;
        }
        let first = self.rows.len() as i32;
        self.rows.extend(rows);
        let last = self.rows.len() as i32 - 1;
        self.has_more = (last - first + 1) as i64 == CHAT_WINDOW;
        let op = ModelOp::BeginInsertRows { first, last };
        self.ops.push(op);
        Some(op)
    }

    fn read_one(conn: &Connection, jid: &str) -> Option<ChatRowView> {
        let sql = format!("SELECT {CHAT_COLS} FROM chats WHERE jid = ?1");
        conn.prepare(&sql)
            .and_then(|mut q| {
                q.query_row([jid], |r| {
                    Ok(ChatRow {
                        jid: r.get(0)?,
                        kind: r.get(1)?,
                        name: r.get(2)?,
                        avatar_id: r.get(3)?,
                        last_msg_key: r.get(4)?,
                        last_ts: r.get(5)?,
                        unread: r.get(6)?,
                        unread_mention: r.get(7)?,
                        pinned_ts: r.get(8)?,
                        muted_until: r.get(9)?,
                        archived: r.get(10)?,
                        locked: r.get(11)?,
                        favorite: r.get(12)?,
                        ephemeral_secs: r.get(13)?,
                        draft: r.get(14)?,
                        parent_community: r.get(15)?,
                        read_only: r.get(16)?,
                        cleared_ts: r.get(17)?,
                        read_boundary_ts: r.get(18)?,
                        read_boundary_ids: r.get(19)?,
                        mute_seen: r.get(20)?,
                        archive_seen: r.get(21)?,
                        unread_seen: r.get(22)?,
                        unread_marked: r.get(23)?,
                    })
                })
            })
            .ok()
            .map(|r| ChatRowView::enrich_cached(conn, &r, &mut EnrichCache::default()))
    }

    /// Whether `row` belongs in the current view (M-I12): the label
    /// filter wins over the chip filter, mirroring `window()`; the
    /// chip predicates mirror `store::chats::list_chats` exactly.
    fn matches_filters(&self, conn: &Connection, row: &ChatRowView) -> bool {
        // V9: label and chip filters exclude archived (canonical side
        // is checked via canon_jid by the caller path; `archived` here
        // is the view row's stored flag).
        let base = if !self.label_filter.is_empty() {
            !row.archived
                && crate::store::labels::chat_label_ids(conn, &row.canon_jid)
                    .contains(&self.label_filter)
        } else {
            match self.filter {
                ChatFilter::All => !row.archived,
                ChatFilter::Unread => !row.archived && (row.unread > 0 || row.unread_marked),
                ChatFilter::Favorites => !row.archived && row.favorite,
                ChatFilter::Groups => {
                    !row.archived && matches!(row.kind.as_str(), "group" | "community")
                }
                ChatFilter::Archived => row.archived,
                ChatFilter::Pinned => !row.archived && row.pinned_ts > 0,
            }
        };
        base && self.matches_search(row)
    }

    /// Index of the held row for `canon`, if any (M-I12): string
    /// compare on the cached canonical JID first; only when that
    /// misses (a mapping learned after enrich cached the stale side)
    /// probe the input's counterpart side — two O(1) alias lookups,
    /// never a resolve per held row.
    fn held_index(&self, conn: &Connection, canon: &str) -> Option<usize> {
        if let Some(idx) = self
            .rows
            .iter()
            .position(|r| r.canon_jid == canon || r.jid == canon)
        {
            return Some(idx);
        }
        let counterpart =
            chats::lid_for_pn(conn, canon).or_else(|| chats::pn_for_lid(conn, canon))?;
        self.rows
            .iter()
            .position(|r| r.jid == counterpart || r.canon_jid == counterpart)
    }

    /// Plan a single-row upsert without mutating, so the Qt wrapper can emit
    /// `begin_insert_rows`/`begin_remove_rows` before committing. Rows match
    /// by canonical JID, so a chat that converged onto its canonical side
    /// (learned LID∼PN mapping) updates in place instead of duplicating.
    /// Filter-aware (M-I12): rows that left the active filter — and
    /// deleted rows — plan a targeted `Remove`; only matching new rows
    /// insert. The wrapper applies the same plan on filtered views, so
    /// a flush no longer resets the window whenever a filter is set.
    pub fn plan_upsert(&self, conn: &Connection, jid: &str) -> UpsertPlan {
        let canon = chats::resolve_canonical(conn, jid);
        let held = self.held_index(conn, &canon);
        let Some(row) = Self::read_one(conn, &canon) else {
            return held.map_or(UpsertPlan::Missing, |idx| UpsertPlan::Remove { idx });
        };
        if !self.matches_filters(conn, &row) {
            return held.map_or(UpsertPlan::Missing, |idx| UpsertPlan::Remove { idx });
        }
        match held {
            Some(idx) => UpsertPlan::Update { row, idx },
            None => {
                let pos = self
                    .rows
                    .iter()
                    .position(|e| sort_key(&row) > sort_key(e))
                    .unwrap_or(self.rows.len());
                UpsertPlan::Insert { row, pos }
            }
        }
    }

    /// Commit a plan, recording the single Qt primitive the wrapper must emit.
    pub fn commit_upsert(&mut self, plan: UpsertPlan) {
        match plan {
            UpsertPlan::Missing => {}
            UpsertPlan::Update { row, idx } => {
                self.rows[idx] = row;
                self.ops.push(ModelOp::DataChanged {
                    first: idx as i32,
                    last: idx as i32,
                });
            }
            UpsertPlan::Insert { row, pos } => {
                self.rows.insert(pos, row);
                self.ops.push(ModelOp::BeginInsertRows {
                    first: pos as i32,
                    last: pos as i32,
                });
            }
            UpsertPlan::Remove { idx } => {
                self.rows.remove(idx);
                self.ops.push(ModelOp::BeginRemoveRows {
                    first: idx as i32,
                    last: idx as i32,
                });
            }
        }
    }

    /// Re-read every held row's label chips in one batched query
    /// (M-I12: the `LabelsChanged` delta carries no JID, so without a
    /// label filter the targeted answer is refreshing the chips of
    /// the rows already held). One `DataChanged` op per changed row.
    pub fn refresh_label_chips(&mut self, conn: &Connection) -> Vec<ModelOp> {
        let jids: Vec<String> = self.rows.iter().map(|r| r.canon_jid.clone()).collect();
        let by_chat = crate::store::labels::labels_for_chats(conn, &jids);
        let mut changed = Vec::new();
        for (idx, row) in self.rows.iter_mut().enumerate() {
            let labels = by_chat.get(&row.canon_jid).cloned().unwrap_or_default();
            let names: Vec<String> = labels.iter().map(|l| l.name.clone()).collect();
            let colors: Vec<String> = labels.iter().map(|l| l.color.clone()).collect();
            if names != row.label_names || colors != row.label_colors {
                row.label_names = names;
                row.label_colors = colors;
                let op = ModelOp::DataChanged {
                    first: idx as i32,
                    last: idx as i32,
                };
                self.ops.push(op);
                changed.push(op);
            }
        }
        changed
    }

    /// Drain the recorded Qt primitives (one entry per applied delta at most).
    pub fn take_ops(&mut self) -> Vec<ModelOp> {
        std::mem::take(&mut self.ops)
    }

    /// Collect the chat JIDs an event may have changed; the Qt wrapper plans
    /// one upsert per JID. Empty for events this model ignores. Task 13
    /// app-state events refresh like any `ChatUpserted`; `ChatDeleted`
    /// plans a targeted remove of the held row (M-I12).
    pub fn jids_for_event(ev: &DomainEvent) -> Vec<String> {
        match ev {
            DomainEvent::Delta(ModelDelta::ChatUpserted { jid })
            | DomainEvent::Delta(ModelDelta::IdentityChanged { jid }) => vec![jid.clone()],
            DomainEvent::PinChanged { jid, .. }
            | DomainEvent::MuteChanged { jid, .. }
            | DomainEvent::ArchiveChanged { jid, .. }
            | DomainEvent::LockChanged { jid, .. }
            | DomainEvent::ChatReadChanged { jid, .. }
            | DomainEvent::ChatDeleted { jid }
            | DomainEvent::ChatCleared { jid } => vec![jid.clone()],
            // A finished picture fetch re-reads the row for the new `avatarUrl`.
            DomainEvent::Delta(ModelDelta::AvatarChanged { jid }) => vec![jid.clone()],
            DomainEvent::ContactChanged { jid, .. } => vec![jid.clone()],
            DomainEvent::GroupChanged { jid, .. } => vec![jid.clone()],
            DomainEvent::Delta(ModelDelta::MessagesInserted { chat, .. }) => vec![chat.clone()],
            DomainEvent::Delta(ModelDelta::ReceiptChanged { chat }) => vec![chat.clone()],
            DomainEvent::MessageReceived { messages } => {
                let mut seen = HashSet::new();
                messages
                    .iter()
                    .map(|m| m.chat.clone())
                    .filter(|c| seen.insert(c.clone()))
                    .collect()
            }
            DomainEvent::ReceiptChanged { receipts } => {
                let mut seen = HashSet::new();
                receipts
                    .iter()
                    .map(|r| r.chat.clone())
                    .filter(|c| seen.insert(c.clone()))
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

// Verified list-model shape: notes §B (inherit + overrides), §A (Threading),
// §E (QML element; `auto_cxx_name` lives on the block, never on the type).
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        type QAbstractListModel;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(i32, chat_filter)]
        #[qproperty(i32, total_unread)]
        /// Number of chats with unread messages (archived/locked excluded):
        /// the roster badge (F1b; `total_unread` stays the message sum for
        /// the tray).
        #[qproperty(i32, unread_chats)]
        #[qproperty(i32, missed_calls)]
        /// T42: unread mentions (DestinationBadges.mentions) for the
        /// per-destination rail badges.
        #[qproperty(i32, unread_mentions)]
        /// Active search text (labs-patterns T2, `setSearchText`):
        /// `""` when no search runs. Mirrors `chat_filter`.
        #[qproperty(QString, search_text)]
        type ChatListModel = super::ChatListModelRust;

        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut ChatListModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut ChatListModel>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut ChatListModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut ChatListModel>);
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut ChatListModel>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut ChatListModel>);
        #[inherit]
        #[cxx_name = "index"]
        unsafe fn index(
            self: &ChatListModel,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;
        #[inherit]
        #[cxx_name = "dataChanged"]
        unsafe fn data_changed(
            self: Pin<&mut ChatListModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
        );

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &ChatListModel, parent: &QModelIndex) -> i32;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &ChatListModel, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &ChatListModel) -> QHash_i32_QByteArray;
        /// QML `ListView` pulls older windows through these (F1b item 7.2).
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "canFetchMore"]
        fn can_fetch_more(self: &ChatListModel, parent: &QModelIndex) -> bool;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "fetchMore"]
        fn fetch_more(self: Pin<&mut ChatListModel>, parent: &QModelIndex);

        #[qinvokable]
        #[cxx_name = "openDatabase"]
        fn open_database(self: Pin<&mut ChatListModel>, path: &QString, key_hex: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "requestChatFilter"]
        fn request_chat_filter(self: Pin<&mut ChatListModel>, filter: i32);
        /// Task 31: filter the roster to chats carrying `label_id`
        /// (`""` clears). While set it wins over the chip filter.
        #[qinvokable]
        #[cxx_name = "setLabelFilter"]
        fn set_label_filter(self: Pin<&mut ChatListModel>, label_id: &QString);
        /// Labs-patterns T2: set/clear the search text filter (`""`
        /// clears). Combines with the chip/label filters; QML drives
        /// it from the search field (`ChatListPage.qml`).
        #[qinvokable]
        #[cxx_name = "setSearchText"]
        fn set_search_query(self: Pin<&mut ChatListModel>, text: &QString);
        /// Task 31: every live label as JSON (`[{id,name,color}]`, see
        /// [`super::labels_json`]); QML re-reads it on `LabelsChanged`.
        #[qinvokable]
        #[cxx_name = "labels"]
        fn labels(self: Pin<&mut ChatListModel>) -> QString;
        /// Task 32: every quick reply as JSON (`[{id,shortcut,body}]`,
        /// see [`super::quick_replies_json`]); the composer popup
        /// re-reads it when a `/shortcut` token opens.
        #[qinvokable]
        #[cxx_name = "quickReplies"]
        fn quick_replies(self: Pin<&mut ChatListModel>) -> QString;
        #[qinvokable]
        #[cxx_name = "unlockChat"]
        fn unlock_chat(self: Pin<&mut ChatListModel>, jid: &QString) -> bool;
        /// T60: auto-relock every per-session unlock (section switch).
        #[qinvokable]
        #[cxx_name = "relockAllChats"]
        fn relock_all_chats(self: Pin<&mut ChatListModel>);
        #[qinvokable]
        #[cxx_name = "archiveChat"]
        fn archive_chat(self: Pin<&mut ChatListModel>, jid: &QString, archived: bool);
        #[qinvokable]
        #[cxx_name = "pinChat"]
        fn pin_chat(self: Pin<&mut ChatListModel>, jid: &QString, pinned: bool);
        #[qinvokable]
        #[cxx_name = "muteChat"]
        fn mute_chat(self: Pin<&mut ChatListModel>, jid: &QString, duration_secs: i64);
        #[qinvokable]
        #[cxx_name = "unmuteChat"]
        fn unmute_chat(self: Pin<&mut ChatListModel>, jid: &QString);
        #[qinvokable]
        #[cxx_name = "lockChat"]
        fn lock_chat(self: Pin<&mut ChatListModel>, jid: &QString, locked: bool);
        #[qinvokable]
        #[cxx_name = "markChatRead"]
        fn mark_chat_read(self: Pin<&mut ChatListModel>, jid: &QString, read: bool);
        #[qinvokable]
        #[cxx_name = "deleteChat"]
        fn delete_chat(self: Pin<&mut ChatListModel>, jid: &QString);
        #[qinvokable]
        #[cxx_name = "clearChat"]
        fn clear_chat(self: Pin<&mut ChatListModel>, jid: &QString);
        /// F2a item 3 (contract with F2b): local-only favorite toggle.
        /// Returns false when the write did not land (M-I2: no
        /// database, locked DB, unknown chat).
        #[qinvokable]
        #[cxx_name = "favoriteChat"]
        fn favorite_chat(self: Pin<&mut ChatListModel>, jid: &QString, favorite: bool) -> bool;
        /// F2a item 3 (contract with F2b): contact/group details as JSON
        /// (see [`super::contact_info_json`]).
        #[qinvokable]
        #[cxx_name = "contactInfo"]
        fn contact_info(self: Pin<&mut ChatListModel>, jid: &QString) -> QString;
        /// F3.4 (contract with the NewChatDialog): ensure the dm row for a
        /// typed phone number or bare JID exists (local-only, like
        /// `favoriteChat`) and return its canonical JID, or "" when the
        /// input is undialable or no database is open.
        #[qinvokable]
        #[cxx_name = "startChat"]
        fn start_chat(self: Pin<&mut ChatListModel>, input: &QString, name: &QString) -> QString;
        /// M-I5 (F5c→F5d contract): group actions. Lists ride one
        /// comma-separated string; each returns the hub result.
        #[qinvokable]
        #[cxx_name = "createGroup"]
        fn create_group(
            self: Pin<&mut ChatListModel>,
            subject: &QString,
            participants: &QString,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "groupMutate"]
        fn group_mutate(
            self: Pin<&mut ChatListModel>,
            chat_jid: &QString,
            action: &QString,
            value: &QString,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "fetchInviteLink"]
        fn fetch_invite_link(self: Pin<&mut ChatListModel>, chat_jid: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "joinGroup"]
        fn join_group(self: Pin<&mut ChatListModel>, code: &QString) -> bool;
        /// M-I5: stored roster as JSON (`[{member,role}]`, see
        /// [`super::group_participants_json`]).
        #[qinvokable]
        #[cxx_name = "groupParticipants"]
        fn group_participants(self: Pin<&mut ChatListModel>, chat_jid: &QString) -> QString;
        /// T54: stored group settings as JSON (see
        /// [`super::group_settings_json`]).
        #[qinvokable]
        #[cxx_name = "groupSettings"]
        fn group_settings(self: Pin<&mut ChatListModel>, chat_jid: &QString) -> QString;
        /// T54: rotate the invite link (FetchInviteLink reset).
        #[qinvokable]
        #[cxx_name = "resetInviteLink"]
        fn reset_invite_link(self: Pin<&mut ChatListModel>, chat_jid: &QString) -> bool;
        /// T54: set/clear a GUI-only member label (local kv write).
        #[qinvokable]
        #[cxx_name = "setMemberLabel"]
        fn set_member_label(
            self: Pin<&mut ChatListModel>,
            group_jid: &QString,
            member_jid: &QString,
            label: &QString,
        ) -> bool;
        /// T54: rename the locally saved contact name.
        #[qinvokable]
        #[cxx_name = "setContactSavedName"]
        fn set_contact_saved_name(
            self: Pin<&mut ChatListModel>,
            jid: &QString,
            name: &QString,
        ) -> bool;
        /// T55: notification prefs JSON (see [`super::notify_prefs_json`]).
        #[qinvokable]
        #[cxx_name = "notifyPrefs"]
        fn notify_prefs(self: Pin<&mut ChatListModel>) -> QString;
        /// T55: persist one notification pref (local kv write).
        #[qinvokable]
        #[cxx_name = "setNotifyPref"]
        fn set_notify_pref(self: Pin<&mut ChatListModel>, key: &QString, enabled: bool) -> bool;
        /// T55: measured storage usage JSON for the active account.
        #[qinvokable]
        #[cxx_name = "storageUsage"]
        fn storage_usage(self: Pin<&mut ChatListModel>) -> QString;
        /// T55: clear the media cache (epoch-guarded by db path);
        /// bytes cleared, or -1 when the epoch moved.
        #[qinvokable]
        #[cxx_name = "clearMediaCache"]
        fn clear_media_cache(self: Pin<&mut ChatListModel>, db_path: &QString) -> i64;
        /// T55: auto-download policy JSON.
        #[qinvokable]
        #[cxx_name = "autoDownload"]
        fn auto_download(self: Pin<&mut ChatListModel>) -> QString;
        /// T55: persist auto-download mode + cap (local kv writes).
        #[qinvokable]
        #[cxx_name = "setAutoDownload"]
        fn set_auto_download(self: Pin<&mut ChatListModel>, mode: &QString, max_bytes: i64)
        -> bool;
        /// T55: keep-archived read (kv inverse flag).
        #[qinvokable]
        #[cxx_name = "keepArchived"]
        fn keep_archived(self: Pin<&mut ChatListModel>) -> bool;
        /// T55: persist keep-archived (kv inverse flag).
        #[qinvokable]
        #[cxx_name = "setKeepArchived"]
        fn set_keep_archived(self: Pin<&mut ChatListModel>, keep: bool) -> bool;
        /// T48: per-chat composer draft read (`""` without a database).
        #[qinvokable]
        #[cxx_name = "getChatDraft"]
        fn get_chat_draft(self: Pin<&mut ChatListModel>, chat_jid: &QString) -> QString;
        /// T48: per-chat composer draft write (local-only store write).
        #[qinvokable]
        #[cxx_name = "setChatDraft"]
        fn set_chat_draft(
            self: Pin<&mut ChatListModel>,
            chat_jid: &QString,
            text: &QString,
        ) -> bool;
        /// M-I5: label/quick-reply writes, each returning the hub result.
        #[qinvokable]
        #[cxx_name = "createLabel"]
        fn create_label(self: Pin<&mut ChatListModel>, name: &QString, color: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "renameLabel"]
        fn rename_label(
            self: Pin<&mut ChatListModel>,
            id: &QString,
            name: &QString,
            color: &QString,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "deleteLabel"]
        fn delete_label(self: Pin<&mut ChatListModel>, id: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "applyChatLabels"]
        fn apply_chat_labels(
            self: Pin<&mut ChatListModel>,
            jid: &QString,
            label_ids: &QString,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "setQuickReply"]
        fn set_quick_reply(
            self: Pin<&mut ChatListModel>,
            id: &QString,
            shortcut: &QString,
            body: &QString,
        ) -> bool;
        #[qinvokable]
        #[cxx_name = "deleteQuickReply"]
        fn delete_quick_reply(self: Pin<&mut ChatListModel>, id: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "refreshNow"]
        fn refresh_now(self: Pin<&mut ChatListModel>);
    }

    impl cxx_qt::Threading for ChatListModel {}
    impl cxx_qt::Initialize for ChatListModel {}
}

pub struct ChatListModelRust {
    chat_filter: i32,
    total_unread: i32,
    unread_chats: i32,
    missed_calls: i32,
    unread_mentions: i32,
    search_text: QString,
    state: ChatListState,
    /// Lazily-opened, reused handle: `open_p1` (key KDF + migrations) runs
    /// once, not on every flush/open/reload/filter switch (F1b item 7.1).
    db: CachedConn,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for ChatListModelRust {
    fn default() -> Self {
        Self {
            chat_filter: 0,
            total_unread: 0,
            unread_chats: 0,
            missed_calls: 0,
            unread_mentions: 0,
            search_text: QString::default(),
            state: ChatListState::new(),
            db: CachedConn::new(),
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Report a dropped bridge→backend send where the user can see it (M-I14):
/// an `Error` domain event reaches the AppController's `errorText` banner
/// through the ordinary hub subscription — the same route pairing errors
/// take (`app_controller.rs` `set_error`). The message is a fixed, i18n'd
/// string: no chat, phone or message content ever rides it. Always
/// returns `false` so callers can hand it straight back to QML.
pub(crate) fn report_send_failed(h: &Hub) -> bool {
    let message =
        crate::kde_shim::ffi::kde_i18nc("@info", "The backend is not available; nothing was sent.");
    h.emit(DomainEvent::Error {
        code: ErrorCode::Internal,
        message: message.to_string(),
    });
    false
}

/// Send one command through `h`, reporting a dropped send via
/// [`report_send_failed`] (M-I14). Returns the hub result so invokables
/// named in the F5c→F5d contract (`sendText`, `forwardMessage`, …) can
/// hand the outcome to QML.
pub(crate) fn send_or_report(h: &Hub, cmd: Command) -> bool {
    if h.send(cmd) {
        true
    } else {
        report_send_failed(h)
    }
}

pub(crate) fn cell_to_variant(cell: Cell) -> QVariant {
    match cell {
        Cell::Text(s) => QVariant::from(&QString::from(&s)),
        Cell::Int(v) => QVariant::from(&v),
        Cell::Bool(v) => QVariant::from(&v),
        // Task 19: `QList<QString>` (`append_clone`, opaque element) →
        // `QStringList::from(&QList)` → `QVariant` (verified against
        // cxx-qt-lib 0.8 `qstringlist.rs`/`qlist` sources); QML reads it
        // as a JS array of strings.
        Cell::List(items) => {
            let mut qlist = cxx_qt_lib::QList::<QString>::default();
            for item in &items {
                qlist.append_clone(&QString::from(item));
            }
            let qsl = cxx_qt_lib::QStringList::from(&qlist);
            QVariant::from(&qsl)
        }
    }
}

/// Number of chats with unread messages, ignoring list filters and
/// excluding archived/locked rows: the roster badge (F1b). `total_unread`
/// stays the unread-message sum over the filtered window (tray input).
/// The local-only favorite write behind `favoriteChat` (M-I2):
/// `true` only when the store row actually moved.
pub fn apply_favorite(conn: &Connection, jid: &str, favorite: bool) -> bool {
    chats::set_favorite(conn, jid, favorite)
}

pub fn unread_chats(conn: &Connection) -> i32 {
    match conn.query_row(
        "SELECT COUNT(*) FROM chats WHERE unread > 0 AND archived = 0 AND locked = 0",
        [],
        |r| r.get::<_, i64>(0),
    ) {
        Ok(n) => i32::try_from(n).unwrap_or(i32::MAX),
        Err(e) => {
            log::warn!("unread_chats failed: {e}");
            0
        }
    }
}

/// T37: per-destination unread badges for the rail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DestinationBadges {
    pub chats: i64,
    pub mentions: i64,
    pub calls_missed: i64,
}

pub fn unread_by_destination(conn: &Connection) -> DestinationBadges {
    let mentions = conn
        .query_row(
            "SELECT COALESCE(SUM(unread_mention), 0) FROM chats WHERE archived = 0",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0);
    DestinationBadges {
        chats: chats::total_unread(conn),
        mentions,
        calls_missed: crate::store::calls::missed_call_count(conn),
    }
}

impl qobject::ChatListModel {
    /// Raw cached handle for one call sequence. SAFETY (all uses below):
    /// the handle is only replaced by `db.set` (`open_database`,
    /// `try_auto_open`) or dropped by `db.clear` (`forget_db`); no method
    /// holding the derived `&Connection` calls those before it is done.
    fn db_ptr(mut self: Pin<&mut Self>) -> Option<*const Connection> {
        self.as_mut().rust_mut().db.ptr()
    }

    fn sync_totals(mut self: Pin<&mut Self>, conn: &Connection) {
        let total = self.as_mut().rust_mut().state.total_unread();
        self.as_mut()
            .set_total_unread(i32::try_from(total).unwrap_or(i32::MAX));
        let filter = self.as_mut().rust_mut().state.filter();
        self.as_mut().set_chat_filter(filter_to_int(filter));
        self.as_mut().set_unread_chats(unread_chats(conn));
        let badges = unread_by_destination(conn);
        self.as_mut()
            .set_missed_calls(i32::try_from(badges.calls_missed).unwrap_or(i32::MAX));
        self.as_mut()
            .set_unread_mentions(i32::try_from(badges.mentions).unwrap_or(i32::MAX));
        let search = self.as_mut().rust_mut().state.search_text().to_string();
        self.as_mut().set_search_text(QString::from(&search));
    }

    fn reload_reset(mut self: Pin<&mut Self>, conn: &Connection) {
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.replace(conn);
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_reset_model();
        }
        self.as_mut().sync_totals(conn);
        // Unfiltered sum: the badge must survive list filters (P1-2).
        tray::set_unread(chats::total_unread(conn));
    }

    /// Re-read one row with correct Qt bracketing (plan → begin → commit
    /// → end for inserts; commit → dataChanged for updates). Shared by
    /// the backlog path and the local-only `favoriteChat` toggle.
    fn refresh_jid(mut self: Pin<&mut Self>, conn: &Connection, jid: &str) {
        let plan = self.as_mut().rust_mut().state.plan_upsert(conn, jid);
        match plan {
            UpsertPlan::Missing => {}
            UpsertPlan::Update { row, idx } => {
                self.as_mut()
                    .rust_mut()
                    .state
                    .commit_upsert(UpsertPlan::Update { row, idx });
                let _ = self.as_mut().rust_mut().state.take_ops();
                let invalid = QModelIndex::default();
                unsafe {
                    let top = self.as_mut().index(idx as i32, 0, &invalid);
                    let bottom = self.as_mut().index(idx as i32, 0, &invalid);
                    self.as_mut().data_changed(&top, &bottom);
                }
            }
            UpsertPlan::Insert { row, pos } => {
                let at = pos as i32;
                let invalid = QModelIndex::default();
                unsafe {
                    self.as_mut().begin_insert_rows(&invalid, at, at);
                }
                self.as_mut()
                    .rust_mut()
                    .state
                    .commit_upsert(UpsertPlan::Insert { row, pos });
                let _ = self.as_mut().rust_mut().state.take_ops();
                unsafe {
                    self.as_mut().end_insert_rows();
                }
            }
            UpsertPlan::Remove { idx } => {
                let at = idx as i32;
                let invalid = QModelIndex::default();
                unsafe {
                    self.as_mut().begin_remove_rows(&invalid, at, at);
                }
                self.as_mut()
                    .rust_mut()
                    .state
                    .commit_upsert(UpsertPlan::Remove { idx });
                let _ = self.as_mut().rust_mut().state.take_ops();
                unsafe {
                    self.as_mut().end_remove_rows();
                }
            }
        }
    }

    /// Apply one backlog event with correct Qt bracketing (plan → begin →
    /// commit → end for inserts; commit → dataChanged for updates).
    fn apply_one(mut self: Pin<&mut Self>, conn: &Connection, ev: &DomainEvent) {
        if let DomainEvent::ChatPresenceChanged { chat, state } = ev {
            let kind = match state {
                Some(ts) => match ts.kind {
                    crate::backend::messages::TypingKind::Audio => "recording",
                    crate::backend::messages::TypingKind::Text => "typing",
                },
                None => "",
            };
            self.as_mut().rust_mut().state.set_typing_kind(chat, kind);
            let ops = self.as_mut().rust_mut().state.take_ops();
            let invalid = QModelIndex::default();
            for op in ops {
                if let ModelOp::DataChanged { first, last } = op {
                    unsafe {
                        let top = self.as_mut().index(first, 0, &invalid);
                        let bottom = self.as_mut().index(last, 0, &invalid);
                        self.as_mut().data_changed(&top, &bottom);
                    }
                }
            }
            return;
        }
        for jid in ChatListState::jids_for_event(ev) {
            self.as_mut().refresh_jid(conn, &jid);
        }
    }

    /// Claim the actor-published database when this model has none yet
    /// (models are usually created before the actor finishes startup).
    /// Explicit `openDatabase` calls always win: a model that already has a
    /// database never auto-opens.
    fn try_auto_open(mut self: Pin<&mut Self>) -> bool {
        if self.as_mut().rust_mut().db.is_configured() {
            return false;
        }
        let Some((path, key)) = crate::store::active_db::active_db() else {
            return false;
        };
        self.as_mut()
            .rust_mut()
            .db
            .set(&path.to_string_lossy(), &key);
        let Some(ptr) = self.as_mut().db_ptr() else {
            self.as_mut().rust_mut().db.clear();
            return false;
        };
        // SAFETY: `ptr` is this model's cached handle; `reload_reset`
        // never calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
        true
    }

    /// Forget the database (logout/account wipe) and empty the list.
    fn forget_db(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().db.clear();
        if self.as_mut().rust_mut().state.rows().is_empty() {
            return;
        }
        unsafe {
            self.as_mut().begin_reset_model();
        }
        self.as_mut().rust_mut().state.clear();
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_reset_model();
        }
        // No database: every count drops to zero (same shape as `sync_totals`).
        self.as_mut().set_total_unread(0);
        self.as_mut().set_unread_chats(0);
        self.as_mut().set_search_text(QString::default());
        let filter = self.as_mut().rust_mut().state.filter();
        self.as_mut().set_chat_filter(filter_to_int(filter));
        // Logout/wipe: no chats, no badge.
        tray::set_unread(0);
    }

    fn flush_backlog(mut self: Pin<&mut Self>) {
        self.as_mut().try_auto_open();
        let events = self
            .as_mut()
            .rust_mut()
            .backlog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect::<Vec<_>>();
        if events.is_empty() {
            return;
        }
        if events.iter().any(|ev| {
            matches!(
                ev,
                DomainEvent::LoggedOut { .. } | DomainEvent::NeedsOnboarding
            )
        }) {
            self.as_mut().forget_db();
            return;
        }
        // One handle for the flush and the reload below (F1b item 7.1).
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; the flush path
        // never calls `db.set`/`db.clear` (only `forget_db` does, and it
        // already returned above).
        let conn: &Connection = unsafe { &*ptr };
        // M-I12 targeted flush: every event applies through the
        // filter-aware planner (deletes and rows leaving the active
        // filter plan a remove; only matching rows insert), so a
        // filtered view updates in place instead of resetting. The one
        // reset left: a label change while the label filter is active
        // — membership can turn on chats the view does not hold, and
        // the delta carries no JID to target.
        let labels_changed = events
            .iter()
            .any(|ev| matches!(ev, DomainEvent::Delta(ModelDelta::LabelsChanged)));
        if labels_changed && !self.as_mut().rust_mut().state.label_filter().is_empty() {
            self.as_mut().reload_reset(conn);
            return;
        }
        for ev in &events {
            self.as_mut().apply_one(conn, ev);
        }
        if labels_changed {
            // No label filter: refresh the held rows' chips in one
            // batched read (one dataChanged per changed row).
            let ops = self.as_mut().rust_mut().state.refresh_label_chips(conn);
            let _ = self.as_mut().rust_mut().state.take_ops();
            let invalid = QModelIndex::default();
            for op in ops {
                if let ModelOp::DataChanged { first, last } = op {
                    unsafe {
                        let top = self.as_mut().index(first, 0, &invalid);
                        let bottom = self.as_mut().index(last, 0, &invalid);
                        self.as_mut().data_changed(&top, &bottom);
                    }
                }
            }
        }
        self.as_mut().sync_totals(conn);
        tray::set_unread(chats::total_unread(conn));
    }

    fn open_database(mut self: Pin<&mut Self>, path: &QString, key_hex: &QString) -> bool {
        self.as_mut()
            .rust_mut()
            .db
            .set(&path.to_string(), &key_hex.to_string());
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: `ptr` is this model's cached handle; `reload_reset`
        // never calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
        true
    }

    fn request_chat_filter(mut self: Pin<&mut Self>, filter: i32) {
        // One filter at a time: a chip pick clears the label filter.
        self.as_mut().rust_mut().state.set_label_filter("");
        self.as_mut()
            .rust_mut()
            .state
            .set_filter(filter_from_int(filter));
        self.as_mut().flush_backlog();
        // Same handle the flush just used: no second `open_p1`.
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; `reload_reset`
        // never calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
    }

    /// Task 31: set/clear the label filter and reload the window
    /// (mirrors `request_chat_filter`).
    fn set_label_filter(mut self: Pin<&mut Self>, label_id: &QString) {
        self.as_mut()
            .rust_mut()
            .state
            .set_label_filter(&label_id.to_string());
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; `reload_reset`
        // never calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
    }

    /// Labs-patterns T2: set/clear the search text filter and reload
    /// the window (mirrors `set_label_filter`).
    fn set_search_query(mut self: Pin<&mut Self>, text: &QString) {
        self.as_mut()
            .rust_mut()
            .state
            .set_search_text(&text.to_string());
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; `reload_reset`
        // never calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
    }

    /// Task 31: every live label as JSON (see [`super::labels_json`]).
    /// Without a database the caller gets an empty array.
    fn labels(mut self: Pin<&mut Self>) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        // SAFETY: `ptr` is this model's cached handle; nothing below
        // calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&labels_json(conn))
    }

    /// Task 32: every quick reply as JSON (see the Qt face). Without a
    /// database the caller gets an empty array.
    fn quick_replies(mut self: Pin<&mut Self>) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        // SAFETY: `ptr` is this model's cached handle; nothing below
        // calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&quick_replies_json(conn))
    }

    fn unlock_chat(mut self: Pin<&mut Self>, jid: &QString) -> bool {
        let ok = self.as_mut().rust_mut().state.unlock(&jid.to_string());
        if !ok {
            return false;
        }
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return true;
        };
        // SAFETY: `ptr` is this model's cached handle; `reload_reset`
        // never calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
        true
    }

    fn relock_all_chats(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().state.relock_all();
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        let conn: &Connection = unsafe { &*ptr };
        self.as_mut().reload_reset(conn);
    }

    /// Task 13 row-menu actions: fire-and-forget `Command`s on the hub (the
    /// actor executes them against the link, then the store, then the list).
    fn archive_chat(mut self: Pin<&mut Self>, jid: &QString, archived: bool) {
        send_or_report(hub(), archive_command(&jid.to_string(), archived));
        self.as_mut().flush_backlog();
    }

    fn pin_chat(mut self: Pin<&mut Self>, jid: &QString, pinned: bool) {
        send_or_report(hub(), pin_command(&jid.to_string(), pinned));
        self.as_mut().flush_backlog();
    }

    fn mute_chat(mut self: Pin<&mut Self>, jid: &QString, duration_secs: i64) {
        send_or_report(
            hub(),
            mute_command(&jid.to_string(), duration_secs, now_secs()),
        );
        self.as_mut().flush_backlog();
    }

    fn unmute_chat(mut self: Pin<&mut Self>, jid: &QString) {
        send_or_report(hub(), unmute_command(&jid.to_string()));
        self.as_mut().flush_backlog();
    }

    fn lock_chat(mut self: Pin<&mut Self>, jid: &QString, locked: bool) {
        send_or_report(hub(), lock_command(&jid.to_string(), locked));
        self.as_mut().flush_backlog();
    }

    fn mark_chat_read(mut self: Pin<&mut Self>, jid: &QString, read: bool) {
        send_or_report(hub(), mark_chat_read_command(&jid.to_string(), read));
        self.as_mut().flush_backlog();
    }

    fn delete_chat(mut self: Pin<&mut Self>, jid: &QString) {
        send_or_report(hub(), delete_command(&jid.to_string()));
        self.as_mut().flush_backlog();
    }

    fn clear_chat(mut self: Pin<&mut Self>, jid: &QString) {
        send_or_report(hub(), clear_command(&jid.to_string()));
        self.as_mut().flush_backlog();
    }

    /// F2a item 3: local-only favorite toggle (no server favorite exists
    /// in this client, so unlike `pinChat` there is no `Command` to send):
    /// write the flag, then refresh the row like the backlog path does. A
    /// non-All filter reloads the window instead (the row may drop out).
    fn favorite_chat(mut self: Pin<&mut Self>, jid: &QString, favorite: bool) -> bool {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: `ptr` is this model's cached handle; neither
        // `reload_reset` nor `refresh_jid` calls `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        let jid = jid.to_string();
        if !apply_favorite(conn, &jid, favorite) {
            // M-I2: the toggle did not land — say so, and leave the
            // row exactly as it was instead of refreshing over it.
            log::warn!("favoriteChat failed");
            return false;
        }
        // The filter-aware planner (M-I12) handles every view now:
        // unfavoriting under the Favorites filter removes the row.
        self.as_mut().refresh_jid(conn, &jid);
        self.as_mut().sync_totals(conn);
        tray::set_unread(chats::total_unread(conn));
        true
    }

    /// F3.4: local-only new-chat start (see [`super::chats::ensure_dm_chat`]):
    /// the stub row appears through the same refresh path as the backlog.
    fn start_chat(mut self: Pin<&mut Self>, input: &QString, name: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("");
        };
        // SAFETY: `ptr` is this model's cached handle; neither
        // `ensure_dm_chat` nor `refresh_jid`/`reload_reset` calls `db.set`.
        let conn: &Connection = unsafe { &*ptr };
        let Some(jid) = chats::ensure_dm_chat(conn, &input.to_string(), &name.to_string()) else {
            return QString::from("");
        };
        if self.as_mut().rust_mut().state.filter() != ChatFilter::All {
            self.as_mut().reload_reset(conn);
        } else {
            self.as_mut().refresh_jid(conn, &jid);
        }
        self.as_mut().sync_totals(conn);
        tray::set_unread(chats::total_unread(conn));
        QString::from(&jid)
    }

    /// F2a item 3: contact/group details as JSON (see
    /// [`super::contact_info_json`]). Without a database the drawer gets
    /// an empty object.
    fn contact_info(mut self: Pin<&mut Self>, jid: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("{}");
        };
        // SAFETY: `ptr` is this model's cached handle; nothing below calls
        // `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&contact_info_json(conn, &jid.to_string()))
    }

    /// M-I5: send one built command (or report the refused build) and
    /// flush the backlog like the row actions above.
    fn send_built(mut self: Pin<&mut Self>, cmd: Option<Command>) -> bool {
        let sent = match cmd {
            Some(cmd) => send_or_report(hub(), cmd),
            None => report_send_failed(hub()),
        };
        self.as_mut().flush_backlog();
        sent
    }

    fn create_group(mut self: Pin<&mut Self>, subject: &QString, participants: &QString) -> bool {
        let cmd = create_group_command(&subject.to_string(), &participants.to_string());
        self.as_mut().send_built(cmd)
    }

    fn group_mutate(
        mut self: Pin<&mut Self>,
        chat_jid: &QString,
        action: &QString,
        value: &QString,
    ) -> bool {
        let cmd = group_mutate_command(
            &chat_jid.to_string(),
            &action.to_string(),
            &value.to_string(),
        );
        self.as_mut().send_built(cmd)
    }

    fn fetch_invite_link(mut self: Pin<&mut Self>, chat_jid: &QString) -> bool {
        let cmd = fetch_invite_link_command(&chat_jid.to_string());
        self.as_mut().send_built(cmd)
    }

    fn join_group(mut self: Pin<&mut Self>, code: &QString) -> bool {
        let cmd = join_group_command(&code.to_string());
        self.as_mut().send_built(cmd)
    }

    /// M-I5: stored roster as JSON (see [`super::group_participants_json`]).
    /// Without a database the drawer gets an empty array.
    fn group_participants(mut self: Pin<&mut Self>, chat_jid: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("[]");
        };
        // SAFETY: `ptr` is this model's cached handle; nothing below calls
        // `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&group_participants_json(conn, &chat_jid.to_string()))
    }

    fn get_chat_draft(mut self: Pin<&mut Self>, chat_jid: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::default();
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&chats::get_draft(conn, &chat_jid.to_string()))
    }

    fn set_chat_draft(mut self: Pin<&mut Self>, chat_jid: &QString, text: &QString) -> bool {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        chats::set_draft(conn, &chat_jid.to_string(), &text.to_string())
    }

    fn group_settings(mut self: Pin<&mut Self>, chat_jid: &QString) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("{}");
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&group_settings_json(conn, &chat_jid.to_string()))
    }

    fn reset_invite_link(mut self: Pin<&mut Self>, chat_jid: &QString) -> bool {
        let cmd = reset_invite_link_command(&chat_jid.to_string());
        self.as_mut().send_built(cmd)
    }

    fn set_member_label(
        mut self: Pin<&mut Self>,
        group_jid: &QString,
        member_jid: &QString,
        label: &QString,
    ) -> bool {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        set_member_label(
            conn,
            &group_jid.to_string(),
            &member_jid.to_string(),
            &label.to_string(),
        )
    }

    fn set_contact_saved_name(mut self: Pin<&mut Self>, jid: &QString, name: &QString) -> bool {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        set_contact_saved_name(conn, &jid.to_string(), &name.to_string())
    }

    fn notify_prefs(mut self: Pin<&mut Self>) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("{}");
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&notify_prefs_json(conn))
    }

    fn set_notify_pref(mut self: Pin<&mut Self>, key: &QString, enabled: bool) -> bool {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        set_notify_pref(conn, &key.to_string(), enabled)
    }

    fn storage_usage(mut self: Pin<&mut Self>) -> QString {
        self.as_mut().flush_backlog();
        let Some((db_path, _key)) = crate::store::active_db::active_db() else {
            return QString::from("{}");
        };
        QString::from(&storage_usage_json(&db_path))
    }

    fn clear_media_cache(mut self: Pin<&mut Self>, db_path: &QString) -> i64 {
        self.as_mut().flush_backlog();
        let active = crate::store::active_db::active_db();
        let expected = db_path.to_string();
        let media_dir = std::path::Path::new(&expected)
            .parent()
            .map(|parent| parent.join("media"))
            .unwrap_or_default();
        match clear_media_cache_in(
            &media_dir,
            &expected,
            active.as_ref().map(|pair| pair.0.as_path()),
        ) {
            Some(cleared) => i64::try_from(cleared).unwrap_or(i64::MAX),
            None => -1,
        }
    }

    fn auto_download(mut self: Pin<&mut Self>) -> QString {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return QString::from("{}");
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        QString::from(&auto_download_json(conn))
    }

    fn set_auto_download(mut self: Pin<&mut Self>, mode: &QString, max_bytes: i64) -> bool {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        set_auto_download(conn, &mode.to_string(), max_bytes)
    }

    fn keep_archived(mut self: Pin<&mut Self>) -> bool {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return true;
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        keep_archived(conn)
    }

    fn set_keep_archived(mut self: Pin<&mut Self>, keep: bool) -> bool {
        self.as_mut().flush_backlog();
        let Some(ptr) = self.as_mut().db_ptr() else {
            return false;
        };
        // SAFETY: same cached-handle contract as `contact_info`.
        let conn: &Connection = unsafe { &*ptr };
        set_keep_archived(conn, keep)
    }

    fn create_label(mut self: Pin<&mut Self>, name: &QString, color: &QString) -> bool {
        let cmd = create_label_command(&name.to_string(), &color.to_string());
        self.as_mut().send_built(cmd)
    }

    fn rename_label(
        mut self: Pin<&mut Self>,
        id: &QString,
        name: &QString,
        color: &QString,
    ) -> bool {
        let cmd = rename_label_command(&id.to_string(), &name.to_string(), &color.to_string());
        self.as_mut().send_built(cmd)
    }

    fn delete_label(mut self: Pin<&mut Self>, id: &QString) -> bool {
        let cmd = delete_label_command(&id.to_string());
        self.as_mut().send_built(cmd)
    }

    fn apply_chat_labels(mut self: Pin<&mut Self>, jid: &QString, label_ids: &QString) -> bool {
        let cmd = apply_chat_labels_command(&jid.to_string(), &label_ids.to_string());
        self.as_mut().send_built(cmd)
    }

    fn set_quick_reply(
        mut self: Pin<&mut Self>,
        id: &QString,
        shortcut: &QString,
        body: &QString,
    ) -> bool {
        let cmd =
            set_quick_reply_command(&id.to_string(), &shortcut.to_string(), &body.to_string());
        self.as_mut().send_built(cmd)
    }

    fn delete_quick_reply(mut self: Pin<&mut Self>, id: &QString) -> bool {
        let cmd = delete_quick_reply_command(&id.to_string());
        self.as_mut().send_built(cmd)
    }

    fn refresh_now(mut self: Pin<&mut Self>) {
        self.as_mut().flush_backlog();
    }

    fn can_fetch_more(&self, parent: &qobject::QModelIndex) -> bool {
        // List models fetch at the list level only (never under a parent).
        !parent.is_valid() && self.rust().state.has_more()
    }

    fn fetch_more(mut self: Pin<&mut Self>, parent: &qobject::QModelIndex) {
        if parent.is_valid() || !self.as_mut().rust_mut().state.has_more() {
            return;
        }
        let Some(ptr) = self.as_mut().db_ptr() else {
            return;
        };
        // SAFETY: `ptr` is this model's cached handle; fetching never calls
        // `db.set`/`db.clear`.
        let conn: &Connection = unsafe { &*ptr };
        let plan = self.as_mut().rust_mut().state.plan_fetch(conn);
        if plan.is_empty() {
            self.as_mut().rust_mut().state.commit_fetch(Vec::new());
            return;
        }
        let first = self.as_mut().rust().state.rows().len() as i32;
        let last = first + plan.len() as i32 - 1;
        let invalid = QModelIndex::default();
        unsafe {
            self.as_mut().begin_insert_rows(&invalid, first, last);
        }
        let _ = self.as_mut().rust_mut().state.commit_fetch(plan);
        let _ = self.as_mut().rust_mut().state.take_ops();
        unsafe {
            self.as_mut().end_insert_rows();
        }
    }

    fn row_count(&self, _parent: &qobject::QModelIndex) -> i32 {
        i32::try_from(self.rust().state.rows().len()).unwrap_or(i32::MAX)
    }

    fn data(&self, index: &qobject::QModelIndex, role: i32) -> qobject::QVariant {
        cell_to_variant(
            self.rust()
                .state
                .cell(index.row() as usize, role, now_secs()),
        )
    }

    fn role_names(&self) -> qobject::QHash_i32_QByteArray {
        let mut h = QHash::<QHashPair_i32_QByteArray>::default();
        h.insert(ROLE_JID, QByteArray::from("jid"));
        h.insert(ROLE_NAME, QByteArray::from("name"));
        h.insert(ROLE_KIND, QByteArray::from("kind"));
        h.insert(ROLE_LAST_TS, QByteArray::from("lastTs"));
        h.insert(ROLE_UNREAD, QByteArray::from("unreadCount"));
        h.insert(ROLE_MUTED, QByteArray::from("isMuted"));
        h.insert(ROLE_LOCKED, QByteArray::from("isLocked"));
        h.insert(ROLE_PINNED, QByteArray::from("pinned"));
        h.insert(ROLE_ARCHIVED, QByteArray::from("archived"));
        h.insert(ROLE_FAVORITE, QByteArray::from("favorite"));
        h.insert(ROLE_DISPLAY_NAME, QByteArray::from("displayName"));
        h.insert(ROLE_LAST_MESSAGE, QByteArray::from("lastMessage"));
        h.insert(
            ROLE_LAST_MESSAGE_IS_OWN,
            QByteArray::from("lastMessageIsOwn"),
        );
        h.insert(
            ROLE_LAST_MESSAGE_SENDER_NAME,
            QByteArray::from("lastMessageSenderName"),
        );
        h.insert(ROLE_IS_FALLBACK_NAME, QByteArray::from("isFallbackName"));
        h.insert(ROLE_AVATAR_URL, QByteArray::from("avatarUrl"));
        h.insert(ROLE_LABEL_NAMES, QByteArray::from("labelNames"));
        h.insert(ROLE_LABEL_COLORS, QByteArray::from("labelColors"));
        h.insert(ROLE_UNREAD_MARKED, QByteArray::from("unreadMarked"));
        h.insert(ROLE_UNREAD_MENTION, QByteArray::from("unreadMention"));
        h.insert(
            ROLE_LAST_MESSAGE_STATUS,
            QByteArray::from("lastMessageStatus"),
        );
        h.insert(ROLE_PREVIEW_KIND, QByteArray::from("previewKind"));
        h.insert(ROLE_DRAFT, QByteArray::from("draft"));
        h.insert(ROLE_IS_CHANNEL, QByteArray::from("isChannel"));
        h.insert(ROLE_PREVIEW_TEXT, QByteArray::from("previewText"));
        h.insert(ROLE_SELF_ROLE, QByteArray::from("selfRole"));
        h.insert(ROLE_IS_ADMIN, QByteArray::from("isAdmin"));
        h.insert(ROLE_GROUP_ANNOUNCE, QByteArray::from("groupAnnounce"));
        h.insert(ROLE_GROUP_LOCKED, QByteArray::from("groupLocked"));
        h.insert(ROLE_PARENT_COMMUNITY, QByteArray::from("parentCommunity"));
        h
    }
}

struct QtSink {
    thread: cxx_qt::CxxQtThread<qobject::ChatListModel>,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl EventSink for QtSink {
    fn emit(&self, ev: DomainEvent) -> bool {
        // Admit at most one `queue` per window; park the rest (Task 7).
        let admitted = self
            .gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .admit(Instant::now());
        self.backlog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ev);
        if !admitted {
            // Parked: schedule one trailing flush per burst (F1b item 7.5)
            // so the last event is never stranded without further traffic.
            if self
                .gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .claim_trailing()
            {
                let thread = self.thread.clone();
                let gate = self.gate.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(COALESCE_WINDOW);
                    gate.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear_trailing();
                    let _ = thread.queue(|mut o| o.as_mut().flush_backlog());
                });
            }
            return true;
        }
        // The closure carries no data: it flushes the shared backlog, which
        // holds every parked event including this one (notes §A).
        self.thread
            .queue(|mut o| o.as_mut().flush_backlog())
            .is_ok()
    }
}

impl cxx_qt::Initialize for qobject::ChatListModel {
    fn initialize(mut self: Pin<&mut Self>) {
        let sink = Arc::new(QtSink {
            thread: self.as_mut().qt_thread(),
            gate: self.as_mut().rust_mut().gate.clone(),
            backlog: self.as_mut().rust_mut().backlog.clone(),
        });
        hub().subscribe(sink);
        // The actor may already have published the database (e.g. a second
        // window created after startup); otherwise `DatabaseReady` and the
        // per-flush re-check pick it up later.
        self.as_mut().try_auto_open();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn chat(jid: &str, unread: i64, last_ts: i64) -> ChatRow {
        ChatRow {
            jid: jid.into(),
            kind: "dm".into(),
            name: jid.into(),
            last_ts,
            unread,
            ..ChatRow::default()
        }
    }

    fn seed(conn: &Connection) {
        chats::upsert_chat(conn, &chat("a@x", 5, 30));
        chats::upsert_chat(conn, &chat("b@x", 0, 20));
        chats::upsert_chat(conn, &chat("c@x", 0, 10));
    }

    #[test]
    fn sink_gate_trailing_flush_scheduled_once() {
        let g = SinkGate::new();
        // First parked event of a burst schedules the trailing flush…
        assert!(g.claim_trailing());
        // …later events in the same burst do not schedule another…
        assert!(!g.claim_trailing());
        // …until the scheduled flush runs and re-arms the guard.
        g.clear_trailing();
        assert!(g.claim_trailing());
    }

    #[test]
    fn sink_gate_admits_once_per_window() {
        let mut g = SinkGate::new();
        let t0 = Instant::now();
        assert!(g.admit(t0));
        assert!(!g.admit(t0));
        assert!(!g.admit(t0 + COALESCE_WINDOW - Duration::from_nanos(1)));
        assert!(g.admit(t0 + COALESCE_WINDOW));
    }

    #[test]
    fn replace_loads_first_window_and_reports_more() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for ts in 1..=(CHAT_WINDOW + 5) {
            chats::upsert_chat(&conn, &chat(&format!("c{ts}@x"), 0, ts));
        }
        let mut s = ChatListState::new();
        s.replace(&conn);
        // First window only, newest first — not all 205 rows.
        assert_eq!(s.rows().len(), CHAT_WINDOW as usize);
        assert_eq!(s.rows()[0].last_ts, CHAT_WINDOW + 5);
        assert!(s.has_more());
        // The next window is the 5 oldest rows.
        let plan = s.plan_fetch(&conn);
        assert_eq!(plan.len(), 5);
        assert_eq!(plan[0].last_ts, 5);
        let op = s.commit_fetch(plan);
        assert_eq!(
            op,
            Some(ModelOp::BeginInsertRows {
                first: CHAT_WINDOW as i32,
                last: CHAT_WINDOW as i32 + 4
            })
        );
        assert_eq!(s.rows().len(), (CHAT_WINDOW + 5) as usize);
        // A short window clears the flag: nothing left to fetch.
        assert!(!s.has_more());
        assert!(s.plan_fetch(&conn).is_empty());
        assert_eq!(s.commit_fetch(Vec::new()), None);
    }

    #[test]
    fn chat_filter_unread_hides_read() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn);
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert_eq!(s.rows().len(), 3);
        s.set_filter(ChatFilter::Unread);
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.clone()).collect::<Vec<_>>(),
            ["a@x"]
        );
        assert_eq!(s.total_unread(), 5);
    }

    #[test]
    fn chat_list_pins_first() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Newest activity is unpinned; pinned rows keep the top slots,
        // newest pin first among themselves.
        let mut newest = chat("new@x", 0, 999);
        newest.name = "Newest".into();
        chats::upsert_chat(&conn, &newest);
        let mut pinned_old = chat("pin-old@x", 0, 500);
        pinned_old.name = "Pinned Old".into();
        pinned_old.pinned_ts = 100;
        chats::upsert_chat(&conn, &pinned_old);
        let mut pinned_new = chat("pin-new@x", 0, 5);
        pinned_new.name = "Pinned New".into();
        pinned_new.pinned_ts = 200;
        chats::upsert_chat(&conn, &pinned_new);
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.clone()).collect::<Vec<_>>(),
            ["pin-new@x", "pin-old@x", "new@x"]
        );
        // A freshly inserted pinned row also lands ahead of unpinned rows.
        let mut pin_mid = chat("pin-mid@x", 0, 1);
        pin_mid.name = "Pinned Mid".into();
        pin_mid.pinned_ts = 150;
        chats::upsert_chat(&conn, &pin_mid);
        let plan = s.plan_upsert(&conn, "pin-mid@x");
        assert!(matches!(plan, UpsertPlan::Insert { pos: 1, .. }));
    }

    #[test]
    fn chat_list_filter_unread_and_search() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let named = |jid: &str, name: &str, unread: i64, last_ts: i64| {
            let mut r = chat(jid, unread, last_ts);
            r.name = name.into();
            r
        };
        chats::upsert_chat(&conn, &named("ana@x", "Ana", 3, 30));
        chats::upsert_chat(&conn, &named("bruno@x", "Bruno", 2, 20));
        chats::upsert_chat(&conn, &named("anabela@x", "Anabela", 0, 10));
        let mut s = ChatListState::new();
        s.set_filter(ChatFilter::Unread);
        s.set_search_text("ana");
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.clone()).collect::<Vec<_>>(),
            ["ana@x"],
            "Unread + search 'ana' keeps only unread matches (Anabela is read)"
        );
        // Case-insensitive; clearing the search restores the chip list.
        s.set_search_text("ANA");
        s.replace(&conn);
        assert_eq!(s.rows().len(), 1);
        s.set_search_text("");
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.clone()).collect::<Vec<_>>(),
            ["ana@x", "bruno@x"]
        );
        // Search alone (All chip) matches display names.
        s.set_filter(ChatFilter::All);
        s.set_search_text("ana");
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.clone()).collect::<Vec<_>>(),
            ["ana@x", "anabela@x"]
        );
        // Delta upserts honour the active search: a non-matching new
        // chat never enters the view, a matching one does.
        chats::upsert_chat(&conn, &named("carlos@x", "Carlos", 1, 40));
        assert!(matches!(
            s.plan_upsert(&conn, "carlos@x"),
            UpsertPlan::Missing
        ));
        chats::upsert_chat(&conn, &named("diana@x", "Diana", 1, 50));
        assert!(matches!(
            s.plan_upsert(&conn, "diana@x"),
            UpsertPlan::Insert { .. }
        ));
    }

    #[test]
    fn unread_chats_counts_chats_not_messages() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Two unread chats (5 + 1 messages): the count is chats, not messages.
        chats::upsert_chat(&conn, &chat("a@x", 5, 30));
        chats::upsert_chat(&conn, &chat("b@x", 1, 20));
        chats::upsert_chat(&conn, &chat("c@x", 0, 10));
        assert_eq!(unread_chats(&conn), 2);
        // Archived and locked rows never feed the roster badge.
        let mut archived = chat("d@x", 2, 40);
        archived.archived = true;
        chats::upsert_chat(&conn, &archived);
        let mut locked = chat("e@x", 4, 50);
        locked.locked = true;
        chats::upsert_chat(&conn, &locked);
        assert_eq!(unread_chats(&conn), 2);
    }

    #[test]
    fn plan_upsert_inserts_new_and_updates_known() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn);
        let mut s = ChatListState::new();
        s.replace(&conn);
        // New chat lands sorted by recency with a single insert op.
        chats::upsert_chat(&conn, &chat("n@x", 1, 99));
        let plan = s.plan_upsert(&conn, "n@x");
        assert!(matches!(plan, UpsertPlan::Insert { pos: 0, .. }));
        s.commit_upsert(plan);
        assert_eq!(s.rows()[0].jid, "n@x");
        assert_eq!(
            s.take_ops(),
            [ModelOp::BeginInsertRows { first: 0, last: 0 }]
        );
        // Known chat updates in place with a single dataChanged op.
        chats::upsert_chat(&conn, &chat("b@x", 7, 20));
        let plan = s.plan_upsert(&conn, "b@x");
        assert!(matches!(plan, UpsertPlan::Update { .. }));
        s.commit_upsert(plan);
        assert_eq!(s.rows().iter().find(|r| r.jid == "b@x").unwrap().unread, 7);
        assert_eq!(s.take_ops(), [ModelOp::DataChanged { first: 2, last: 2 }]);
    }

    #[test]
    fn contact_changed_refreshes_its_chat() {
        use crate::backend::messages::DomainEvent;
        // Name sources (contact actions, push names) arrive as
        // ContactChanged: the list must re-resolve that chat like any
        // ChatUpserted delta so names appear without a restart.
        let jids = ChatListState::jids_for_event(&DomainEvent::ContactChanged {
            jid: "a@s.whatsapp.net".into(),
            full_name: None,
            first_name: None,
            lid_jid: None,
            pn_jid: None,
        });
        assert_eq!(jids, ["a@s.whatsapp.net".to_string()]);
    }

    #[test]
    fn plan_upsert_updates_moved_row_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // History-era row stored under the LID side.
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "12345@lid".into(),
                kind: "dm".into(),
                name: "+12345".into(),
                last_ts: 10,
                ..ChatRow::default()
            },
        );
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert_eq!(s.rows().len(), 1);
        // Learning the mapping converges the row onto the phone side; the
        // model must update the existing row, never insert a duplicate.
        chats::link_alias(&conn, "12345@lid", "5511917765309@s.whatsapp.net");
        let plan = s.plan_upsert(&conn, "5511917765309@s.whatsapp.net");
        assert!(matches!(plan, UpsertPlan::Update { .. }));
        s.commit_upsert(plan);
        assert_eq!(s.rows().len(), 1);
        assert_eq!(s.rows()[0].jid, "5511917765309@s.whatsapp.net");
    }

    #[test]
    fn unknown_jid_plans_missing() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let s = ChatListState::new();
        assert!(matches!(
            s.plan_upsert(&conn, "ghost@x"),
            UpsertPlan::Missing
        ));
    }

    #[test]
    fn locked_row_hides_name_until_authed() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut locked = chat("l@x", 2, 40);
        locked.locked = true;
        locked.name = "Secret".into();
        chats::upsert_chat(&conn, &locked);
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert_eq!(s.cell(0, ROLE_NAME, 0), Cell::Text(String::new()));
        assert_eq!(s.cell(0, ROLE_LOCKED, 0), Cell::Bool(true));
        s.unlock_with_proof("l@x", true);
        assert_eq!(s.cell(0, ROLE_NAME, 0), Cell::Text("Secret".into()));
        assert_eq!(s.cell(0, ROLE_LOCKED, 0), Cell::Bool(false));
    }

    #[test]
    fn t60_unlock_requires_proof_and_relocks() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut locked = chat("l@x", 2, 40);
        locked.locked = true;
        locked.name = "Secret".into();
        chats::upsert_chat(&conn, &locked);
        let mut s = ChatListState::new();
        s.replace(&conn);
        // Cancel/failure keeps the row locked and hidden.
        assert!(!s.unlock_with_proof("l@x", false));
        assert_eq!(s.cell(0, ROLE_LOCKED, 0), Cell::Bool(true));
        assert_eq!(s.cell(0, ROLE_NAME, 0), Cell::Text(String::new()));
        assert!(!verify_os_password("", "someuser"));
        // Success unlocks once; auto-relock hides it again.
        assert!(s.unlock_with_proof("l@x", true));
        assert_eq!(s.cell(0, ROLE_NAME, 0), Cell::Text("Secret".into()));
        s.relock_all();
        assert_eq!(s.cell(0, ROLE_LOCKED, 0), Cell::Bool(true));
        assert_eq!(s.cell(0, ROLE_NAME, 0), Cell::Text(String::new()));
    }

    #[test]
    fn t62_community_collapse_hides_child_search_expands() {
        let collapsed: std::collections::HashSet<String> =
            ["comm@g.us".to_string()].into_iter().collect();
        // Collapsed + no search: child hidden.
        assert!(!ChatListState::community_child_visible(
            "comm@g.us",
            &collapsed,
            false
        ));
        // Search active: expanded (child visible even though collapsed).
        assert!(ChatListState::community_child_visible(
            "comm@g.us",
            &collapsed,
            true
        ));
        // Not collapsed / no parent: always visible.
        assert!(ChatListState::community_child_visible(
            "comm@g.us",
            &std::collections::HashSet::new(),
            false
        ));
        assert!(ChatListState::community_child_visible(
            "", &collapsed, false
        ));
    }

    #[test]
    fn muted_compares_seconds_epoch() {
        assert!(ChatListState::is_muted_at(9_999_999_999, 100));
        assert!(!ChatListState::is_muted_at(0, 100));
        assert!(!ChatListState::is_muted_at(50, 100));
    }

    fn preview_db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // DM with a contact name and one inbound text.
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "a@s.whatsapp.net".into(),
                kind: "dm".into(),
                ..ChatRow::default()
            },
        );
        crate::store::contacts::upsert_contact(
            &conn,
            &crate::store::contacts::ContactRow {
                jid: "a@s.whatsapp.net".into(),
                saved_name: "Alice".into(),
                ..Default::default()
            },
        );
        crate::store::messages::upsert_message(
            &conn,
            &crate::store::messages::MessageRow {
                chat: "a@s.whatsapp.net".into(),
                id: "m1".into(),
                sender: "a@s.whatsapp.net".into(),
                kind: "text".into(),
                body: "hello".into(),
                ts: 10,
                ..Default::default()
            },
        );
        // Group with a subject and one member text.
        conn.execute(
            "INSERT INTO groups(jid, subject) VALUES ('g@g.us', 'Family')",
            [],
        )
        .unwrap();
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "g@g.us".into(),
                kind: "group".into(),
                ..ChatRow::default()
            },
        );
        crate::store::contacts::upsert_contact(
            &conn,
            &crate::store::contacts::ContactRow {
                jid: "m@s.whatsapp.net".into(),
                saved_name: "Bob".into(),
                ..Default::default()
            },
        );
        crate::store::messages::upsert_message(
            &conn,
            &crate::store::messages::MessageRow {
                chat: "g@g.us".into(),
                id: "m1".into(),
                sender: "m@s.whatsapp.net".into(),
                kind: "text".into(),
                body: "hi all".into(),
                ts: 20,
                ..Default::default()
            },
        );
        (dir, conn)
    }

    #[test]
    fn new_roles_resolve_display_last_and_group_sender() {
        let (_d, conn) = preview_db();
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert_eq!(s.rows().len(), 2);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        assert_eq!(s.cell(dm, ROLE_DISPLAY_NAME, 0), Cell::Text("Alice".into()));
        assert_eq!(s.cell(dm, ROLE_IS_FALLBACK_NAME, 0), Cell::Bool(false));
        assert_eq!(s.cell(dm, ROLE_LAST_MESSAGE, 0), Cell::Text("hello".into()));
        assert_eq!(s.cell(dm, ROLE_LAST_MESSAGE_IS_OWN, 0), Cell::Bool(false));
        // DMs carry no sender prefix: the peer is the display name already.
        assert_eq!(
            s.cell(dm, ROLE_LAST_MESSAGE_SENDER_NAME, 0),
            Cell::Text(String::new())
        );
        let g = s.rows().iter().position(|r| r.jid == "g@g.us").unwrap();
        assert_eq!(s.cell(g, ROLE_DISPLAY_NAME, 0), Cell::Text("Family".into()));
        assert_eq!(s.cell(g, ROLE_LAST_MESSAGE, 0), Cell::Text("hi all".into()));
        assert_eq!(
            s.cell(g, ROLE_LAST_MESSAGE_SENDER_NAME, 0),
            Cell::Text("Bob".into())
        );
    }

    #[test]
    fn fallback_name_role_flags_phone_and_raw() {
        let (_d, conn) = preview_db();
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "5511999999999@s.whatsapp.net".into(),
                kind: "dm".into(),
                ..ChatRow::default()
            },
        );
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "99999@lid".into(),
                kind: "dm".into(),
                ..ChatRow::default()
            },
        );
        let mut s = ChatListState::new();
        s.replace(&conn);
        let pn = s
            .rows()
            .iter()
            .position(|r| r.jid == "5511999999999@s.whatsapp.net")
            .unwrap();
        assert_eq!(
            s.cell(pn, ROLE_DISPLAY_NAME, 0),
            Cell::Text("+55 11 99999-9999".into())
        );
        assert_eq!(s.cell(pn, ROLE_IS_FALLBACK_NAME, 0), Cell::Bool(true));
        let lid = s.rows().iter().position(|r| r.jid == "99999@lid").unwrap();
        assert_eq!(
            s.cell(lid, ROLE_DISPLAY_NAME, 0),
            Cell::Text("99999".into())
        );
        assert_eq!(s.cell(lid, ROLE_IS_FALLBACK_NAME, 0), Cell::Bool(true));
        // Locked rows never leak the flag either.
        conn.execute("UPDATE chats SET locked = 1 WHERE jid = '99999@lid'", [])
            .unwrap();
        let mut locked = ChatListState::new();
        locked.replace(&conn);
        let li = locked
            .rows()
            .iter()
            .position(|r| r.jid == "99999@lid")
            .unwrap();
        assert_eq!(locked.cell(li, ROLE_IS_FALLBACK_NAME, 0), Cell::Bool(false));
    }

    #[test]
    fn locked_row_hides_preview_roles_until_authed() {
        let (_d, conn) = preview_db();
        conn.execute(
            "UPDATE chats SET locked = 1 WHERE jid = 'a@s.whatsapp.net'",
            [],
        )
        .unwrap();
        let mut s = ChatListState::new();
        s.replace(&conn);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        assert_eq!(s.cell(dm, ROLE_DISPLAY_NAME, 0), Cell::Text(String::new()));
        assert_eq!(s.cell(dm, ROLE_LAST_MESSAGE, 0), Cell::Text(String::new()));
        assert_eq!(s.cell(dm, ROLE_LAST_MESSAGE_IS_OWN, 0), Cell::Bool(false));
        s.unlock_with_proof("a@s.whatsapp.net", true);
        assert_eq!(s.cell(dm, ROLE_DISPLAY_NAME, 0), Cell::Text("Alice".into()));
        assert_eq!(s.cell(dm, ROLE_LAST_MESSAGE, 0), Cell::Text("hello".into()));
    }

    #[test]
    fn messages_inserted_delta_refreshes_preview() {
        let (_d, conn) = preview_db();
        let mut s = ChatListState::new();
        s.replace(&conn);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        assert_eq!(s.cell(dm, ROLE_LAST_MESSAGE, 0), Cell::Text("hello".into()));
        crate::store::messages::upsert_message(
            &conn,
            &crate::store::messages::MessageRow {
                chat: "a@s.whatsapp.net".into(),
                id: "m2".into(),
                sender: "a@s.whatsapp.net".into(),
                kind: "image".into(),
                body: String::new(),
                ts: 30,
                ..Default::default()
            },
        );
        let plan = s.plan_upsert(
            &conn,
            &ChatRow {
                jid: "a@s.whatsapp.net".into(),
                ..ChatRow::default()
            }
            .jid,
        );
        s.commit_upsert(plan);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        assert_eq!(
            s.cell(dm, ROLE_LAST_MESSAGE, 0),
            Cell::Text("📷 Photo".into())
        );
        assert_eq!(
            s.take_ops(),
            [ModelOp::DataChanged {
                first: dm as i32,
                last: dm as i32
            }]
        );
    }

    #[test]
    fn multiline_body_yields_one_line_last_message_role() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        chats::upsert_chat(
            &conn,
            &ChatRow {
                jid: "a@s.whatsapp.net".into(),
                kind: "dm".into(),
                ..ChatRow::default()
            },
        );
        crate::store::messages::upsert_message(
            &conn,
            &crate::store::messages::MessageRow {
                chat: "a@s.whatsapp.net".into(),
                id: "m1".into(),
                sender: "a@s.whatsapp.net".into(),
                kind: "text".into(),
                body: "line1\nline2\nline3\nline4\nline5".into(),
                ts: 10,
                ..Default::default()
            },
        );
        let mut s = ChatListState::new();
        s.replace(&conn);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        let Cell::Text(preview) = s.cell(dm, ROLE_LAST_MESSAGE, 0) else {
            panic!("lastMessage role must be text");
        };
        assert!(
            !preview.contains('\n'),
            "preview must be one line, got {preview:?}"
        );
        assert_eq!(preview, "line1 line2 line3 line4 line5");
    }

    #[test]
    fn locked_row_hides_last_ts_until_authed() {
        let (_d, conn) = preview_db();
        conn.execute(
            "UPDATE chats SET locked = 1, last_ts = 42 WHERE jid = 'a@s.whatsapp.net'",
            [],
        )
        .unwrap();
        let mut s = ChatListState::new();
        s.replace(&conn);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        // The date column is row metadata: locked rows show no timestamp
        // until authed, matching the other hidden preview roles.
        assert_eq!(s.cell(dm, ROLE_LAST_TS, 0), Cell::Int(0));
        s.unlock_with_proof("a@s.whatsapp.net", true);
        assert_eq!(s.cell(dm, ROLE_LAST_TS, 0), Cell::Int(42));
    }

    #[test]
    fn locked_row_hides_unread_until_authed() {
        let (_d, conn) = preview_db();
        conn.execute(
            "UPDATE chats SET locked = 1, unread = 5 WHERE jid = 'a@s.whatsapp.net'",
            [],
        )
        .unwrap();
        let mut s = ChatListState::new();
        s.replace(&conn);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        // The unread badge is row metadata: locked rows report 0 until
        // authed, matching the other hidden roles (the visible counter is
        // already forced to 0 QML-side).
        assert_eq!(s.cell(dm, ROLE_UNREAD, 0), Cell::Int(0));
        s.unlock_with_proof("a@s.whatsapp.net", true);
        assert_eq!(s.cell(dm, ROLE_UNREAD, 0), Cell::Int(5));
    }

    #[test]
    fn avatar_url_role_reads_cached_picture() {
        use crate::store::avatars::{AvatarOwner, record_avatar};
        let (_d, conn) = preview_db();
        let mut s = ChatListState::new();
        s.replace(&conn);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        // No cached picture: the role is the empty fallback.
        assert_eq!(s.cell(dm, ROLE_AVATAR_URL, 0), Cell::Text(String::new()));
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        let bytes = b"\xff\xd8fake-jpeg";
        let path =
            crate::store::avatars::write_avatar(&media, "a@s.whatsapp.net", "pic7", bytes).unwrap();
        record_avatar(&conn, AvatarOwner::Chat, "a@s.whatsapp.net", "pic7", &path);
        // The avatar delta re-reads the row (same path as a chat upsert).
        let jids = ChatListState::jids_for_event(&DomainEvent::Delta(ModelDelta::AvatarChanged {
            jid: "a@s.whatsapp.net".into(),
        }));
        assert_eq!(jids, ["a@s.whatsapp.net".to_string()]);
        let plan = s.plan_upsert(&conn, "a@s.whatsapp.net");
        s.commit_upsert(plan);
        let dm = s
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        let Cell::Text(url) = s.cell(dm, ROLE_AVATAR_URL, 0) else {
            panic!("avatarUrl role must be text");
        };
        assert!(url.starts_with("file://"), "{url}");
        assert!(url.ends_with(".jpg"), "{url}");
        // Locked rows hide the avatar like every other preview role.
        conn.execute(
            "UPDATE chats SET locked = 1 WHERE jid = 'a@s.whatsapp.net'",
            [],
        )
        .unwrap();
        let mut locked = ChatListState::new();
        locked.replace(&conn);
        let li = locked
            .rows()
            .iter()
            .position(|r| r.jid == "a@s.whatsapp.net")
            .unwrap();
        assert_eq!(
            locked.cell(li, ROLE_AVATAR_URL, 0),
            Cell::Text(String::new())
        );
    }

    #[test]
    fn action_builders_make_matching_commands() {
        use crate::backend::messages::Command;
        assert_eq!(
            archive_command("a@x", true),
            Command::ArchiveChat {
                chat: "a@x".into(),
                archived: true
            }
        );
        assert_eq!(
            pin_command("a@x", false),
            Command::PinChat {
                chat: "a@x".into(),
                pinned: false
            }
        );
        assert_eq!(
            mute_command("a@x", 8 * 3600, 1_000_000),
            Command::MuteChat {
                chat: "a@x".into(),
                until_secs: Some(1_028_800)
            }
        );
        // `0` (and negative) durations mute indefinitely.
        assert_eq!(
            mute_command("a@x", 0, 1_000_000),
            Command::MuteChat {
                chat: "a@x".into(),
                until_secs: None
            }
        );
        assert_eq!(
            unmute_command("a@x"),
            Command::UnmuteChat { chat: "a@x".into() }
        );
        assert_eq!(
            lock_command("a@x", true),
            Command::LockChat {
                chat: "a@x".into(),
                locked: true
            }
        );
        assert_eq!(
            mark_chat_read_command("a@x", true),
            Command::MarkChatRead {
                chat: "a@x".into(),
                read: true
            }
        );
        assert_eq!(
            delete_command("a@x"),
            Command::DeleteChat { chat: "a@x".into() }
        );
        assert_eq!(
            clear_command("a@x"),
            Command::ClearChat { chat: "a@x".into() }
        );
    }

    #[test]
    fn chat_action_events_route_to_their_jid() {
        use crate::backend::messages::DomainEvent;
        let jid = "a@s.whatsapp.net".to_string();
        let events = [
            DomainEvent::PinChanged {
                jid: jid.clone(),
                pinned: true,
                ts: 1,
            },
            DomainEvent::MuteChanged {
                jid: jid.clone(),
                muted: true,
                until_secs: 2,
            },
            DomainEvent::ArchiveChanged {
                jid: jid.clone(),
                archived: true,
            },
            DomainEvent::LockChanged {
                jid: jid.clone(),
                locked: true,
            },
            DomainEvent::ChatReadChanged {
                jid: jid.clone(),
                read: true,
            },
            DomainEvent::ChatDeleted { jid: jid.clone() },
            DomainEvent::ChatCleared { jid: jid.clone() },
        ];
        for ev in &events {
            assert_eq!(
                ChatListState::jids_for_event(ev).as_slice(),
                std::slice::from_ref(&jid)
            );
        }
    }

    /// F2a item 3: `contactInfo` returns every contracted JSON key for
    /// both DMs and groups.
    #[test]
    fn contact_info_json_carries_every_key() {
        use crate::store::contacts::{ContactRow, upsert_contact};
        use crate::store::groups::{GroupMeta, upsert_group, upsert_participant};
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        upsert_contact(
            &conn,
            &ContactRow {
                jid: "5511999999999@s.whatsapp.net".into(),
                saved_name: "Ann".into(),
                about: "hey there".into(),
                blocked: true,
                business_name: "Ann Shop".into(),
                ..ContactRow::default()
            },
        );
        let v: serde_json::Value =
            serde_json::from_str(&contact_info_json(&conn, "5511999999999@s.whatsapp.net"))
                .unwrap();
        for key in [
            "jid",
            "displayName",
            "phone",
            "about",
            "avatarUrl",
            "isGroup",
            "blocked",
            "isBusiness",
            "participantCount",
        ] {
            assert!(v.get(key).is_some(), "contactInfo lacks key {key}: {v}");
        }
        assert_eq!(v["jid"], "5511999999999@s.whatsapp.net");
        assert_eq!(v["displayName"], "Ann");
        assert_eq!(v["phone"], "+55 11 99999-9999");
        assert_eq!(v["about"], "hey there");
        assert_eq!(v["isGroup"], false);
        assert_eq!(v["blocked"], true);
        assert_eq!(v["isBusiness"], true);
        assert_eq!(v["participantCount"], 0);
        // T54: username/business/last-inbound keys ride along.
        assert_eq!(v["username"], "");
        assert_eq!(v["savedName"], "Ann");
        assert!(set_contact_saved_name(
            &conn,
            "5511999999999@s.whatsapp.net",
            "Annie"
        ));
        let v: serde_json::Value =
            serde_json::from_str(&contact_info_json(&conn, "5511999999999@s.whatsapp.net"))
                .unwrap();
        assert_eq!(v["savedName"], "Annie");
        assert_eq!(v["displayName"], "Annie");
        assert_eq!(v["businessName"], "Ann Shop");
        assert!(v["lastIncoming"].is_null(), "no inbound rows yet: {v}");
        // Groups resolve the subject, count participants, carry no phone.
        upsert_group(
            &conn,
            &GroupMeta {
                jid: "120363@g.us".into(),
                subject: "Hiking club".into(),
                ..Default::default()
            },
        );
        upsert_participant(&conn, "120363@g.us", "a@s.whatsapp.net", "member");
        upsert_participant(&conn, "120363@g.us", "b@s.whatsapp.net", "admin");
        let g: serde_json::Value =
            serde_json::from_str(&contact_info_json(&conn, "120363@g.us")).unwrap();
        assert_eq!(g["displayName"], "Hiking club");
        assert_eq!(g["isGroup"], true);
        assert_eq!(g["participantCount"], 2);
        assert_eq!(g["phone"], "");
    }

    fn seed_label(conn: &Connection, id: &str, name: &str, color: &str, jid: &str) {
        crate::store::labels::upsert_label(
            conn,
            &crate::store::labels::LabelRow {
                id: id.into(),
                name: name.into(),
                color: color.into(),
                deleted: false,
            },
        );
        let mut ids = crate::store::labels::chat_label_ids(conn, jid);
        ids.push(id.to_string());
        crate::store::labels::set_chat_labels(conn, jid, &ids);
    }

    #[test]
    fn label_roles_carry_names_and_colors() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn);
        seed_label(&conn, "1", "Work", "3", "a@x");
        seed_label(&conn, "2", "Trips", "7", "a@x");
        let mut s = ChatListState::new();
        s.replace(&conn);
        // Row 0 is the newest seeded chat (a@x, ts 30).
        assert_eq!(s.rows()[0].jid, "a@x");
        assert_eq!(
            s.cell(0, ROLE_LABEL_NAMES, 0),
            Cell::List(vec!["Trips".into(), "Work".into()])
        );
        assert_eq!(
            s.cell(0, ROLE_LABEL_COLORS, 0),
            Cell::List(vec!["7".into(), "3".into()])
        );
        // Unlabelled rows carry empty lists.
        assert_eq!(s.cell(1, ROLE_LABEL_NAMES, 0), Cell::List(Vec::new()));
        assert_eq!(s.cell(1, ROLE_LABEL_COLORS, 0), Cell::List(Vec::new()));
        // Locked rows hide their labels until authed (like the name).
        let mut locked = chat("l@x", 0, 99);
        locked.locked = true;
        chats::upsert_chat(&conn, &locked);
        seed_label(&conn, "3", "Secret", "1", "l@x");
        s.replace(&conn);
        assert_eq!(s.rows()[0].jid, "l@x");
        assert_eq!(s.cell(0, ROLE_LABEL_NAMES, 0), Cell::List(Vec::new()));
        s.unlock_with_proof("l@x", true);
        assert_eq!(
            s.cell(0, ROLE_LABEL_NAMES, 0),
            Cell::List(vec!["Secret".into()])
        );
    }

    #[test]
    fn label_filter_shows_only_labelled_chats() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed(&conn);
        seed_label(&conn, "1", "Work", "3", "b@x");
        let mut s = ChatListState::new();
        s.set_label_filter("1");
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.clone()).collect::<Vec<_>>(),
            ["b@x"]
        );
        s.set_label_filter("");
        s.replace(&conn);
        assert_eq!(s.rows().len(), 3);
    }

    #[test]
    fn labels_json_lists_live_labels_only() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        seed_label(&conn, "1", "Work", "3", "a@x");
        seed_label(&conn, "2", "Gone", "0", "a@x");
        crate::store::labels::delete_label(&conn, "2");
        let v: serde_json::Value = serde_json::from_str(&labels_json(&conn)).unwrap();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["id"], "1");
        assert_eq!(arr[0]["name"], "Work");
        assert_eq!(arr[0]["color"], "3");
    }

    #[test]
    fn quick_replies_json_lists_store_rows_by_shortcut() {
        // Task 32: the `quickReplies()` invokable carries every store
        // row as a JSON array in shortcut order, so the composer popup
        // can parse `{id,shortcut,body}` per element. (A QVariantList
        // return is rejected by pinned cxx-qt 0.8.1 — "Type not
        // supported by CXX-Qt!" for QList<QVariant> — so the shape
        // matches `labels_json` above.)
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::labels::quick_reply_upsert(
            &conn,
            &crate::store::labels::QuickReplyRow {
                id: "2".into(),
                shortcut: "thanks".into(),
                body: "Thank you!".into(),
            },
        );
        crate::store::labels::quick_reply_upsert(
            &conn,
            &crate::store::labels::QuickReplyRow {
                id: "1".into(),
                shortcut: "hi".into(),
                body: "Hello".into(),
            },
        );
        let v: serde_json::Value = serde_json::from_str(&quick_replies_json(&conn)).unwrap();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["id"], "1");
        assert_eq!(arr[0]["shortcut"], "hi");
        assert_eq!(arr[0]["body"], "Hello");
        assert_eq!(arr[1]["shortcut"], "thanks");
        assert_eq!(arr[1]["body"], "Thank you!");
    }

    #[test]
    fn send_or_report_surfaces_failure_on_the_error_event() {
        // M-I14: a dropped hub send must reach subscribers as an `Error`
        // event (the AppController banner path), never vanish silently.
        use crate::backend::messages::{ErrorCode, Hub};
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct CountingSink {
            errors: AtomicUsize,
        }
        impl crate::backend::messages::EventSink for CountingSink {
            fn emit(&self, ev: DomainEvent) -> bool {
                if matches!(ev, DomainEvent::Error { .. }) {
                    self.errors.fetch_add(1, Ordering::SeqCst);
                }
                true
            }
        }
        let hub = Hub::new();
        let sink = Arc::new(CountingSink {
            errors: AtomicUsize::new(0),
        });
        hub.subscribe(sink.clone());
        // No command receiver: false + one Error event, no identifiers in it.
        assert!(!send_or_report(&hub, Command::Logout));
        assert_eq!(sink.errors.load(Ordering::SeqCst), 1);
        // With a receiver: true, the command lands, no error event.
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        hub.set_command_sender(tx);
        assert!(send_or_report(&hub, Command::Logout));
        assert_eq!(rx.try_recv(), Ok(Command::Logout));
        assert_eq!(sink.errors.load(Ordering::SeqCst), 1);
        let _ = ErrorCode::Internal;
    }

    #[test]
    fn group_and_label_builders_shape_commands() {
        // M-I5: every new ChatListModel invokable rides a pure builder
        // (house pattern, like `mute_command`); blank shapes build None.
        use crate::backend::messages::groups::GroupMutation;
        assert_eq!(
            create_group_command("Hiking", "a@s.whatsapp.net, b@s.whatsapp.net"),
            Some(Command::CreateGroup {
                subject: "Hiking".into(),
                participants: vec!["a@s.whatsapp.net".into(), "b@s.whatsapp.net".into()],
            })
        );
        assert_eq!(create_group_command("  ", "a@s.whatsapp.net"), None);
        let g = "123@g.us";
        assert_eq!(
            group_mutate_command(g, "add", "a@s.whatsapp.net,b@s.whatsapp.net"),
            Some(Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::AddMembers(vec![
                    "a@s.whatsapp.net".into(),
                    "b@s.whatsapp.net".into()
                ]),
            })
        );
        assert_eq!(
            group_mutate_command(g, "remove", "a@s.whatsapp.net").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::RemoveMembers(vec!["a@s.whatsapp.net".into()]),
            }
        );
        assert_eq!(
            group_mutate_command(g, "promote", "a@s.whatsapp.net").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::Promote(vec!["a@s.whatsapp.net".into()]),
            }
        );
        assert_eq!(
            group_mutate_command(g, "demote", "a@s.whatsapp.net").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::Demote(vec!["a@s.whatsapp.net".into()]),
            }
        );
        assert_eq!(
            group_mutate_command(g, "subject", "New name").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::Subject("New name".into()),
            }
        );
        assert_eq!(
            group_mutate_command(g, "description", "About us").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::Description(Some("About us".into())),
            }
        );
        assert_eq!(
            group_mutate_command(g, "description", "").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::Description(None),
            }
        );
        assert_eq!(
            group_mutate_command(g, "announce", "true").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::Announce(true),
            }
        );
        assert_eq!(
            group_mutate_command(g, "locked", "0").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::Locked(false),
            }
        );
        assert_eq!(
            group_mutate_command(g, "leave", "").unwrap(),
            Command::GroupMutate {
                chat: g.into(),
                mutation: GroupMutation::Leave,
            }
        );
        assert_eq!(group_mutate_command(g, "explode", "x"), None);
        assert_eq!(group_mutate_command(g, "announce", "maybe"), None);
        assert_eq!(group_mutate_command(g, "add", ""), None);
        assert_eq!(group_mutate_command("", "leave", ""), None);
        assert_eq!(
            fetch_invite_link_command(g),
            Some(Command::FetchInviteLink {
                chat: g.into(),
                reset: false
            })
        );
        assert_eq!(fetch_invite_link_command(" "), None);
        assert_eq!(
            join_group_command("AbC123xYz"),
            Some(Command::JoinGroup {
                code: "AbC123xYz".into()
            })
        );
        assert_eq!(join_group_command(""), None);
    }

    #[test]
    fn label_and_quick_reply_builders_shape_commands() {
        // M-I5: rename rides the existing `CreateLabel` command — the
        // wire create is an upsert by id (backend/labels.rs), so no
        // create+delete pair is ever sent.
        let created = create_label_command("Work", "3").expect("non-blank name builds");
        let Command::CreateLabel {
            req_id,
            id,
            name,
            color,
        } = created
        else {
            panic!("expected CreateLabel");
        };
        assert!(req_id > 0 && !id.is_empty());
        assert_eq!(name, "Work");
        assert_eq!(color, "3");
        assert_eq!(create_label_command(" ", "3"), None);
        let renamed = rename_label_command(&id, "Job", "5").expect("rename builds");
        let Command::CreateLabel {
            id: rid,
            name: rname,
            color: rcolor,
            ..
        } = renamed
        else {
            panic!("expected CreateLabel for rename");
        };
        assert_eq!(rid, id);
        assert_eq!(rname, "Job");
        assert_eq!(rcolor, "5");
        assert_eq!(rename_label_command("", "Job", "5"), None);
        assert_eq!(
            delete_label_command("7"),
            Some(Command::DeleteLabel {
                label_id: "7".into()
            })
        );
        assert_eq!(delete_label_command(""), None);
        assert_eq!(
            apply_chat_labels_command("a@s.whatsapp.net", "7, 9"),
            Some(Command::ApplyChatLabels {
                jid: "a@s.whatsapp.net".into(),
                label_ids: vec!["7".into(), "9".into()],
            })
        );
        assert_eq!(
            apply_chat_labels_command("a@s.whatsapp.net", ""),
            Some(Command::ApplyChatLabels {
                jid: "a@s.whatsapp.net".into(),
                label_ids: Vec::new(),
            })
        );
        assert_eq!(apply_chat_labels_command("", "7"), None);
        assert_eq!(
            set_quick_reply_command("qr1", "/ty", "Thank you!"),
            Some(Command::SetQuickReply {
                id: "qr1".into(),
                shortcut: "/ty".into(),
                body: "Thank you!".into(),
            })
        );
        assert_eq!(set_quick_reply_command("", "/ty", "x"), None);
        assert_eq!(set_quick_reply_command("qr1", "", "x"), None);
        assert_eq!(
            delete_quick_reply_command("qr1"),
            Some(Command::DeleteQuickReply { id: "qr1".into() })
        );
        assert_eq!(delete_quick_reply_command(" "), None);
    }

    #[test]
    fn group_participants_json_carries_member_and_role() {
        // M-I5: `groupParticipants` returns the stored roster as JSON
        // with the store row's own keys.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::groups::upsert_participant(&conn, "123@g.us", "a@s.whatsapp.net", "admin");
        crate::store::groups::upsert_participant(&conn, "123@g.us", "b@s.whatsapp.net", "member");
        let json = group_participants_json(&conn, "123@g.us");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["member"], "a@s.whatsapp.net");
        assert_eq!(arr[0]["role"], "admin");
        assert_eq!(arr[1]["member"], "b@s.whatsapp.net");
        assert_eq!(arr[1]["role"], "member");
        assert_eq!(group_participants_json(&conn, "nope@g.us"), "[]");
    }

    #[test]
    fn t54_group_settings_reset_and_member_label() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::groups::upsert_group(
            &conn,
            &crate::store::groups::GroupMeta {
                jid: "123@g.us".into(),
                subject: "Hiking".into(),
                description: "weekend".into(),
                announce: true,
                locked: true,
                approval: "on".into(),
                ..Default::default()
            },
        );
        let v: serde_json::Value =
            serde_json::from_str(&group_settings_json(&conn, "123@g.us")).unwrap();
        assert_eq!(v["subject"], "Hiking");
        assert_eq!(v["announce"], true);
        assert_eq!(v["locked"], true);
        assert_eq!(v["approvalOn"], true);
        assert_eq!(v["ephemeralSecs"], 0);
        // Unknown group reads defaults, never zeros-as-meaning.
        let v: serde_json::Value =
            serde_json::from_str(&group_settings_json(&conn, "nope@g.us")).unwrap();
        assert_eq!(v["subject"], "");
        assert_eq!(v["announce"], false);
        // Reset rides FetchInviteLink with reset=true.
        assert_eq!(
            reset_invite_link_command("123@g.us"),
            Some(Command::FetchInviteLink {
                chat: "123@g.us".into(),
                reset: true,
            })
        );
        assert_eq!(reset_invite_link_command("  "), None);
        // Member label round-trips through settings_kv and rides the roster JSON.
        crate::store::groups::upsert_participant(&conn, "123@g.us", "a@s.whatsapp.net", "member");
        assert!(set_member_label(
            &conn,
            "123@g.us",
            "a@s.whatsapp.net",
            "Driver"
        ));
        assert_eq!(
            member_label(&conn, "123@g.us", "a@s.whatsapp.net"),
            "Driver"
        );
        let v: serde_json::Value =
            serde_json::from_str(&group_participants_json(&conn, "123@g.us")).unwrap();
        assert_eq!(v[0]["label"], "Driver");
        assert!(set_member_label(
            &conn,
            "123@g.us",
            "a@s.whatsapp.net",
            "  "
        ));
        assert_eq!(member_label(&conn, "123@g.us", "a@s.whatsapp.net"), "");
    }

    #[test]
    fn t55_settings_kv_prefs_and_storage() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        // Notify prefs default on; writes round-trip; bad keys refuse.
        let v: serde_json::Value = serde_json::from_str(&notify_prefs_json(&conn)).unwrap();
        assert_eq!(v["enabled"], true);
        assert_eq!(v["mentionsOnly"], false);
        assert!(set_notify_pref(&conn, "preview", false));
        assert!(!set_notify_pref(&conn, "bogus", true));
        let v: serde_json::Value = serde_json::from_str(&notify_prefs_json(&conn)).unwrap();
        assert_eq!(v["preview"], false);
        // Auto-download + keep-archived round-trips.
        assert!(set_auto_download(&conn, "never", 42));
        let v: serde_json::Value = serde_json::from_str(&auto_download_json(&conn)).unwrap();
        assert_eq!(v["mode"], "never");
        assert_eq!(v["maxBytes"], 42);
        assert!(!set_auto_download(&conn, "bogus", 0));
        assert!(keep_archived(&conn));
        assert!(set_keep_archived(&conn, false));
        assert!(!keep_archived(&conn));
        // Storage measures db + media files; clear is epoch-guarded
        // and keeps the directory + rows.
        let db_path = dir.path().join("app.db");
        let media_dir = dir.path().join("media");
        std::fs::create_dir_all(&media_dir).unwrap();
        std::fs::write(media_dir.join("a.jpg"), b"1234").unwrap();
        std::fs::write(media_dir.join("b.ogg"), b"123456").unwrap();
        let (db_bytes, media_bytes, media_files) = storage_usage_in(&db_path);
        assert!(db_bytes > 0);
        assert_eq!((media_bytes, media_files), (10, 2));
        let wrong = dir.path().join("other.db");
        assert!(
            clear_media_cache_in(&media_dir, wrong.to_string_lossy().as_ref(), Some(&db_path))
                .is_none()
        );
        assert_eq!(
            clear_media_cache_in(
                &media_dir,
                db_path.to_string_lossy().as_ref(),
                Some(&db_path)
            ),
            Some(10)
        );
        assert!(media_dir.exists());
        assert_eq!(storage_usage_in(&db_path).1, 0);
    }

    #[test]
    fn upsert_plan_misses_a_deleted_chat() {
        // M-I12: the row is gone from the store, so a held row plans a
        // targeted remove (no window reset on the delete path).
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        chats::upsert_chat(&conn, &chat("a@x", 1, 10));
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert_eq!(s.rows().len(), 1);
        chats::delete_chat_row(&conn, "a@x");
        let plan = s.plan_upsert(&conn, "a@x");
        assert!(matches!(plan, UpsertPlan::Remove { idx: 0 }), "{plan:?}");
        s.commit_upsert(plan);
        assert!(s.rows().is_empty());
        assert_eq!(
            s.take_ops(),
            [ModelOp::BeginRemoveRows { first: 0, last: 0 }]
        );
        // Not held and not stored: still nothing to do.
        assert!(matches!(
            s.plan_upsert(&conn, "ghost@x"),
            UpsertPlan::Missing
        ));
    }

    #[test]
    fn plan_upsert_canonical_queries_stay_o1_in_held_rows() {
        // M-I12: matching a held row compares cached canonical strings,
        // never re-resolves per held row. Comparative form: the counted
        // statements for one upsert must not grow with the window.
        let counted = |n_rows: usize| -> u64 {
            let dir = tempfile::tempdir().unwrap();
            let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
            for i in 0..n_rows {
                chats::upsert_chat(
                    &conn,
                    &chat(&format!("user{i}@s.whatsapp.net"), 1, 100 - i as i64),
                );
            }
            let mut s = ChatListState::new();
            s.replace(&conn);
            assert_eq!(s.rows().len(), n_rows);
            crate::store::test_reset_query_count();
            let plan = s.plan_upsert(&conn, "user0@s.whatsapp.net");
            assert!(matches!(plan, UpsertPlan::Update { .. }));
            crate::store::test_query_count()
        };
        let small = counted(3);
        let large = counted(30);
        assert!(
            large <= small + 2,
            "canonical queries grew with the window: 3 rows={small}, 30 rows={large}"
        );
    }

    #[test]
    fn filtered_upsert_removes_rows_leaving_the_filter() {
        // M-I12: on the Unread filter a row whose unread cleared leaves
        // the view through one targeted remove, not a full reset.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        chats::upsert_chat(&conn, &chat("a@x", 2, 30));
        chats::upsert_chat(&conn, &chat("b@x", 1, 20));
        let mut s = ChatListState::new();
        s.set_filter(ChatFilter::Unread);
        s.replace(&conn);
        assert_eq!(s.rows().len(), 2);
        // a@x becomes read: it no longer matches the Unread filter.
        // (Direct UPDATE: `upsert_chat` deliberately never lowers unread
        // on replay.)
        conn.execute("UPDATE chats SET unread = 0 WHERE jid = 'a@x'", [])
            .unwrap();
        let plan = s.plan_upsert(&conn, "a@x");
        assert!(matches!(plan, UpsertPlan::Remove { idx: 0 }), "{plan:?}");
        s.commit_upsert(plan);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.clone()).collect::<Vec<_>>(),
            ["b@x"]
        );
        assert_eq!(
            s.take_ops(),
            [ModelOp::BeginRemoveRows { first: 0, last: 0 }]
        );
    }

    #[test]
    fn favorite_failure_returns_false_under_a_locked_db() {
        // M-I2: `favoriteChat` checks the store result — a write that
        // cannot land (locked DB, unknown chat) reports false instead
        // of pretending the toggle stuck.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let conn = crate::store::open_p1(&path, KEY).unwrap();
        conn.pragma_update(None, "busy_timeout", "0").unwrap();
        chats::upsert_chat(&conn, &chat("a@x", 0, 10));
        let holder = crate::store::open_p1(&path, KEY).unwrap();
        holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert!(!apply_favorite(&conn, "a@x", true), "locked DB must fail");
        holder.execute_batch("ROLLBACK").unwrap();
        assert!(apply_favorite(&conn, "a@x", true));
        assert!(
            !apply_favorite(&conn, "ghost@x", true),
            "unknown chat moves no row"
        );
    }

    #[test]
    fn filtered_upsert_inserts_only_matching_new_rows() {
        // M-I12: on the Unread filter a newly matching chat inserts;
        // a non-matching one is ignored until a reset would show it.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        chats::upsert_chat(&conn, &chat("a@x", 1, 10));
        let mut s = ChatListState::new();
        s.set_filter(ChatFilter::Unread);
        s.replace(&conn);
        chats::upsert_chat(&conn, &chat("n@x", 3, 99));
        let plan = s.plan_upsert(&conn, "n@x");
        assert!(
            matches!(plan, UpsertPlan::Insert { pos: 0, .. }),
            "{plan:?}"
        );
        chats::upsert_chat(&conn, &chat("r@x", 0, 98));
        assert!(matches!(s.plan_upsert(&conn, "r@x"), UpsertPlan::Missing));
    }
    #[test]
    fn t37_archived_only_surfaces_in_archived_filter() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut arch = chat("arch@x", 3, 30);
        arch.archived = true;
        arch.favorite = true;
        arch.kind = "group".into();
        arch.pinned_ts = 99;
        chats::upsert_chat(&conn, &arch);
        chats::upsert_chat(&conn, &chat("live@x", 1, 20));
        for (filter, expect_arch) in [
            (ChatFilter::All, false),
            (ChatFilter::Unread, false),
            (ChatFilter::Favorites, false),
            (ChatFilter::Groups, false),
            (ChatFilter::Pinned, false),
            (ChatFilter::Archived, true),
        ] {
            let mut s = ChatListState::new();
            s.set_filter(filter);
            s.replace(&conn);
            let has = s.rows().iter().any(|r| r.jid == "arch@x");
            assert_eq!(has, expect_arch, "{filter:?}");
        }
        assert_eq!(filter_from_int(5), ChatFilter::Pinned);
        assert_eq!(filter_to_int(ChatFilter::Pinned), 5);
    }

    #[test]
    fn t37_mark_unread_sentinel_role_and_filter() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut marked = chat("m@x", 0, 10);
        marked.unread_marked = true;
        chats::upsert_chat(&conn, &marked);
        let mut s = ChatListState::new();
        s.set_filter(ChatFilter::Unread);
        s.replace(&conn);
        assert_eq!(s.rows().len(), 1, "marked chat belongs to Unread");
        assert!(matches!(s.cell(0, ROLE_UNREAD_MARKED, 0), Cell::Bool(true)));
        assert!(matches!(s.cell(0, ROLE_UNREAD, 0), Cell::Int(0)));
    }

    #[test]
    fn t37_mention_role_and_destination_badges() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let mut mention = chat("g@x", 4, 10);
        mention.unread_mention = 2;
        mention.kind = "group".into();
        chats::upsert_chat(&conn, &mention);
        crate::store::calls::record_call(
            &conn,
            &crate::store::calls::CallRow {
                id: "c1".into(),
                peer: "p@x".into(),
                direction: "in".into(),
                outcome: "missed".into(),
                started: 5,
                ..Default::default()
            },
        );
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert!(matches!(s.cell(0, ROLE_UNREAD_MENTION, 0), Cell::Int(2)));
        let badges = unread_by_destination(&conn);
        assert_eq!(badges.chats, 4);
        assert_eq!(badges.mentions, 2);
        assert_eq!(badges.calls_missed, 1);
    }

    #[test]
    fn t37_tie_break_is_jid_desc() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        chats::upsert_chat(&conn, &chat("a@x", 0, 10));
        chats::upsert_chat(&conn, &chat("z@x", 0, 10));
        chats::upsert_chat(&conn, &chat("m@x", 0, 10));
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert_eq!(
            s.rows().iter().map(|r| r.jid.as_str()).collect::<Vec<_>>(),
            ["z@x", "m@x", "a@x"]
        );
    }

    #[test]
    fn t37_preview_kind_precedence_and_voice_label() {
        assert_eq!(preview_kind_for("typing", "draft", true), "typing");
        assert_eq!(preview_kind_for("recording", "draft", true), "recording");
        assert_eq!(preview_kind_for("", "draft", true), "draft");
        assert_eq!(preview_kind_for("", "", true), "message");
        assert_eq!(preview_kind_for("", "", false), "none");
        assert_eq!(voice_label(14), "Voice 0:14");
        assert_eq!(voice_label(65), "Voice 1:05");
        // Caption wins over the media glyph label.
        assert_eq!(
            preview_label("image", "my caption", false, 0, false, false),
            "my caption"
        );
        assert_eq!(
            preview_label("audio", "", true, 14, true, true),
            "(You) Voice 0:14"
        );
    }

    #[test]
    fn t37_group_self_role_admin_announce_locked() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        conn.execute(
            "INSERT INTO account(id, pn) VALUES ('acc', 'me@s.whatsapp.net')",
            [],
        )
        .unwrap();
        let mut g = chat("grp@g.us", 0, 10);
        g.kind = "group".into();
        chats::upsert_chat(&conn, &g);
        crate::store::groups::upsert_group(
            &conn,
            &crate::store::groups::GroupMeta {
                jid: "grp@g.us".into(),
                subject: "G".into(),
                announce: true,
                locked: true,
                approval: "off".into(),
                add_mode: "all".into(),
                ..Default::default()
            },
        );
        crate::store::groups::upsert_participant(&conn, "grp@g.us", "me@s.whatsapp.net", "admin");
        let mut s = ChatListState::new();
        s.replace(&conn);
        assert!(matches!(s.cell(0, ROLE_SELF_ROLE, 0), Cell::Text(ref v) if v == "admin"));
        assert!(matches!(s.cell(0, ROLE_IS_ADMIN, 0), Cell::Bool(true)));
        assert!(matches!(
            s.cell(0, ROLE_GROUP_ANNOUNCE, 0),
            Cell::Bool(true)
        ));
        assert!(matches!(s.cell(0, ROLE_GROUP_LOCKED, 0), Cell::Bool(true)));
        assert!(matches!(s.cell(0, ROLE_IS_CHANNEL, 0), Cell::Bool(false)));
    }
}
