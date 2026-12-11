// SPDX-License-Identifier: GPL-3.0-or-later
//! `AppController` QML singleton: pairing state machine fed by backend `DomainEvent`s.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;
use rusqlite::Connection;

use crate::backend::messages::{
    Command, DomainEvent, EventSink, ModelDelta, PairMode, hub, next_req_id,
};
use crate::bridge::chat_list_model::{COALESCE_WINDOW, SinkGate, send_or_report};
use crate::bridge::qr_image::qr_matrix;

#[derive(Debug, Clone, PartialEq)]
pub struct ControllerState {
    pub state: &'static str,
    pub qr: Option<(u32, String)>,
    pub qr_timeout_secs: u64,
    pub qr_exhausted: bool,
    pub pair_code: String,
    pub phone: String,
    pub error: String,
    pub banned: bool,
    /// History-sync progress (0–100); -1 while idle. Fed by the backend
    /// `SyncProgress` delta path so `ChatListPage` can show it.
    pub sync_progress: i32,
    /// Own profile picture (`file://` URL or empty) for the rail footer
    /// (Task 5). Refreshed from the store, never through QML.
    /// T35: absolute pairing deadlines (epoch ms, 0 = none) propagated
    /// from the backend instead of discarded.
    pub qr_expires_at_ms: i64,
    pub qr_issued_at_ms: i64,
    pub pair_expires_at_ms: i64,
    pub pair_issued_at_ms: i64,
    /// T35: persisted font zoom (50–200, default 100) in `settings_kv`.
    pub font_zoom_percent: i32,
    /// T36 tappable notice (identity/block/report); `notice_seq`
    /// increments once per fresh notice so QML can react.
    pub notice_kind: String,
    pub notice_jid: String,
    pub notice_text: String,
    pub notice_seq: i32,
    /// T36: kind/jid of the last fire-and-forget block/report whose
    /// feedback has not surfaced yet.
    pub pending_feedback_kind: String,
    pub pending_feedback_jid: String,
    pub self_avatar_url: String,
    /// Own profile fields (Task 22): empty until the profile lot feeds
    /// them from the store; the setters below mirror edits optimistically.
    pub self_name: String,
    pub self_about: String,
    pub self_status_text: String,
}

impl Default for ControllerState {
    fn default() -> Self {
        Self {
            state: "onboarding",
            qr: None,
            qr_timeout_secs: 0,
            qr_exhausted: false,
            pair_code: String::new(),
            phone: String::new(),
            error: String::new(),
            banned: false,
            sync_progress: -1,
            qr_expires_at_ms: 0,
            qr_issued_at_ms: 0,
            pair_expires_at_ms: 0,
            pair_issued_at_ms: 0,
            font_zoom_percent: 100,
            notice_kind: String::new(),
            notice_jid: String::new(),
            notice_text: String::new(),
            notice_seq: 0,
            pending_feedback_kind: String::new(),
            pending_feedback_jid: String::new(),
            self_avatar_url: String::new(),
            self_name: String::new(),
            self_about: String::new(),
            self_status_text: String::new(),
        }
    }
}

/// Clamp a backend chunk ratio to the 0–100 QML range; `total == 0` means
/// no chunks are expected yet, so report 0 rather than dividing by zero.
fn sync_percent(done: u64, total: u64) -> i32 {
    if total == 0 {
        return 0;
    }
    let pct = done.saturating_mul(100).saturating_div(total);
    i32::try_from(pct).unwrap_or(i32::MAX).clamp(0, 100)
}

/// T35: sending is honest only in `ready`; offline/syncing/logged_out
/// keep the stored history readable but refuse new sends.
pub fn can_send(s: &ControllerState) -> bool {
    s.state == "ready"
}

/// T35: the manual-reconnect command sent by the `reconnectSession`
/// invokable (backend vetoes it after a retained server logout).
pub fn reconnect_command() -> Command {
    Command::ReconnectSession
}

/// T35: whole seconds left on the current pairing deadline at `now_ms`
/// (ceiling, 0 when expired/absent). Uses the latest deadline seen.
pub fn pairing_remaining_secs(s: &ControllerState, now_ms: i64) -> u64 {
    let expires = s.pair_expires_at_ms.max(s.qr_expires_at_ms);
    let remaining = crate::backend::messages::deadline_remaining_ms(expires, now_ms);
    u64::try_from(remaining.saturating_add(999) / 1000).unwrap_or(0)
}

pub const FONT_ZOOM_KEY: &str = "ui.font_zoom_percent";
pub const FONT_ZOOM_MIN: i32 = 50;
pub const FONT_ZOOM_MAX: i32 = 200;

pub fn clamp_font_zoom(v: i32) -> i32 {
    v.clamp(FONT_ZOOM_MIN, FONT_ZOOM_MAX)
}

pub fn load_font_zoom_percent(conn: &Connection) -> i32 {
    conn.query_row(
        "SELECT value FROM settings_kv WHERE key = ?1",
        [FONT_ZOOM_KEY],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|v| v.parse::<i32>().ok())
    .map(clamp_font_zoom)
    .unwrap_or(100)
}

/// T59/W18: effective font pixel size for a zoom percent over a base
/// size, clamped to the 11–24 range the appearance page promises.
pub fn font_pixel_size_for_zoom(percent: i32, base_pixel_size: i32) -> i32 {
    let pct = clamp_font_zoom(percent);
    let scaled = (i64::from(base_pixel_size.max(1)) * i64::from(pct) + 50) / 100;
    i32::try_from(scaled).unwrap_or(24).clamp(11, 24)
}

/// T59: WCAG 2.x contrast ratio between two sRGB colors (1.0–21.0).
pub fn wcag_contrast_ratio(fg: (u8, u8, u8), bg: (u8, u8, u8)) -> f64 {
    fn luminance(rgb: (u8, u8, u8)) -> f64 {
        let channel = |v: u8| {
            let c = f64::from(v) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgb.0) + 0.7152 * channel(rgb.1) + 0.0722 * channel(rgb.2)
    }
    let (a, b) = (luminance(fg), luminance(bg));
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// T59: Breeze light/dark bubble token pairs `(mode, text, bubble)`
/// mirroring `MessageBackground.qml` (own = tint(bg, positive, 0.2),
/// other = alternateBackground). Text must clear WCAG AA 4.5:1.
pub type Rgb = (u8, u8, u8);

pub const BUBBLE_TOKEN_PAIRS: [(&str, Rgb, Rgb); 4] = [
    ("light-own", (0x23, 0x26, 0x29), (0xd2, 0xe8, 0xd8)),
    ("light-other", (0x23, 0x26, 0x29), (0xef, 0xf0, 0xf1)),
    ("dark-own", (0xef, 0xf0, 0xf1), (0x24, 0x41, 0x34)),
    ("dark-other", (0xef, 0xf0, 0xf1), (0x31, 0x36, 0x3b)),
];

pub fn store_font_zoom_percent(conn: &Connection, v: i32) -> bool {
    conn.execute(
        "INSERT INTO settings_kv(key, value) VALUES(?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (FONT_ZOOM_KEY, clamp_font_zoom(v).to_string()),
    )
    .is_ok()
}

/// T36: raise a notice unless the identical one is already showing.
fn raise_notice(s: &mut ControllerState, kind: &str, jid: &str, text: String) {
    if s.notice_kind == kind && s.notice_jid == jid && s.notice_text == text && s.notice_seq > 0 {
        return;
    }
    s.notice_kind = kind.to_string();
    s.notice_jid = jid.to_string();
    s.notice_text = text;
    s.notice_seq += 1;
}

pub fn dismiss_notice(s: &mut ControllerState) {
    s.notice_kind.clear();
    s.notice_jid.clear();
    s.notice_text.clear();
}

/// T36: JID whose security code the visible identity notice opens.
pub fn notice_security_jid(s: &ControllerState) -> Option<String> {
    (s.notice_kind == "identity" && !s.notice_jid.is_empty()).then(|| s.notice_jid.clone())
}

/// T36: remember a block/report awaiting its correlated feedback.
pub fn note_pending_feedback(s: &mut ControllerState, kind: &str, jid: &str) {
    s.pending_feedback_kind = kind.to_string();
    s.pending_feedback_jid = jid.to_string();
}

fn fail_pending_feedback(s: &mut ControllerState, message: &str) {
    if s.pending_feedback_kind.is_empty() {
        return;
    }
    let kind = std::mem::take(&mut s.pending_feedback_kind);
    let jid = std::mem::take(&mut s.pending_feedback_jid);
    let label = if kind == "report" {
        "Report failed"
    } else {
        "Block failed"
    };
    raise_notice(s, &kind, &jid, format!("{label}: {message}"));
}

pub fn reduce(s: &mut ControllerState, ev: &DomainEvent) {
    match ev {
        DomainEvent::NeedsOnboarding => {
            s.state = "onboarding";
            s.qr = None;
            s.qr_timeout_secs = 0;
            s.qr_exhausted = false;
            s.pair_code.clear();
            s.phone.clear();
            s.error.clear();
            s.banned = false;
            s.sync_progress = -1;
            s.qr_expires_at_ms = 0;
            s.qr_issued_at_ms = 0;
            s.pair_expires_at_ms = 0;
            s.pair_issued_at_ms = 0;
        }
        // W3/T15 (D3): a server logout with copy keeps its own screen
        // (`logged_out`, message preserved); the explicit-wipe event
        // carries no copy and is followed by `NeedsOnboarding`, which
        // owns the reset above.
        DomainEvent::LoggedOut { message, .. } if !message.is_empty() => {
            s.state = "logged_out";
            s.qr = None;
            s.qr_timeout_secs = 0;
            s.qr_exhausted = false;
            s.pair_code.clear();
            s.error = message.clone();
            s.banned = false;
            s.sync_progress = -1;
            s.qr_expires_at_ms = 0;
            s.qr_issued_at_ms = 0;
            s.pair_expires_at_ms = 0;
            s.pair_issued_at_ms = 0;
        }
        DomainEvent::LoggedOut { .. } => {
            s.state = "onboarding";
            s.qr = None;
            s.qr_timeout_secs = 0;
            s.qr_exhausted = false;
            s.pair_code.clear();
            s.phone.clear();
            s.error.clear();
            s.banned = false;
            s.sync_progress = -1;
        }
        DomainEvent::QrCode {
            code,
            expires_at_ms,
            issued_at_ms,
        } => {
            s.state = "pairing";
            // T35: the absolute deadline is stored even when the payload
            // is unencodable, so remaining time never resurrects.
            s.qr_expires_at_ms = *expires_at_ms;
            s.qr_issued_at_ms = *issued_at_ms;
            // Keep the previous code when the new payload is unencodable
            // instead of leaving the page stuck on "Waiting for a code…".
            if let Some(matrix) = qr_matrix(code) {
                s.qr = Some(matrix);
                // W3/T17: remaining life from the absolute deadline
                // (ceiling to whole seconds) — re-delivery cannot
                // resurrect a fresh relative timeout.
                let remaining =
                    crate::backend::messages::deadline_remaining_ms(
                        *expires_at_ms,
                        crate::backend::messages::wall_now_ms(),
                    );
                s.qr_timeout_secs = u64::try_from(remaining.saturating_add(999) / 1000).unwrap_or(0);
            } else {
                let remaining = crate::backend::messages::deadline_remaining_ms(
                    *expires_at_ms,
                    crate::backend::messages::wall_now_ms(),
                );
                s.qr_timeout_secs =
                    u64::try_from(remaining.saturating_add(999) / 1000).unwrap_or(0);
            }
            s.qr_exhausted = false;
            s.error.clear();
        }
        DomainEvent::QrExhausted => s.qr_exhausted = true,
        DomainEvent::PairCode {
            code,
            expires_at_ms,
            issued_at_ms,
        } => {
            s.state = "pairing";
            s.pair_expires_at_ms = *expires_at_ms;
            s.pair_issued_at_ms = *issued_at_ms;
            s.pair_code = format_pair_code(code);
            s.error.clear();
        }
        DomainEvent::PairCodeError { message } => s.error = message.clone(),
        DomainEvent::Error { message, .. } => {
            s.error = message.clone();
            fail_pending_feedback(s, message);
        }
        DomainEvent::Delta(ModelDelta::IdentityChanged { jid }) => {
            raise_notice(
                s,
                "identity",
                jid,
                "Identity changed. Verify the security code.".to_string(),
            );
        }
        DomainEvent::Delta(ModelDelta::BotsChanged {
            error: Some(code), ..
        }) if s.pending_feedback_kind == "report" => {
            let msg = format!("{code:?}");
            fail_pending_feedback(s, &msg);
        }
        DomainEvent::Delta(ModelDelta::BlocklistChanged) => {
            s.pending_feedback_kind.clear();
            s.pending_feedback_jid.clear();
        }
        DomainEvent::Paired { pn, .. } => {
            s.state = "syncing";
            s.phone = pn.clone().unwrap_or_default();
            s.error.clear();
            // A fresh pairing supersedes any earlier ban notice (Task 11).
            s.banned = false;
        }
        DomainEvent::Connecting => {
            if s.state != "ready" {
                s.state = "syncing";
            }
        }
        DomainEvent::Connected => {
            s.state = "ready";
            s.error.clear();
            // Reaching ready clears a stale ban the same way pairing does.
            s.banned = false;
            // Sync is done once we are ready; drop back to the idle marker
            // so the chat list empty state shows its static fallback again.
            s.sync_progress = -1;
        }
        DomainEvent::TemporaryBan { message } => {
            s.banned = true;
            s.error = message.clone();
        }
        // W3/T17: a disconnect is visible — never `ready`, reason shown.
        DomainEvent::Disconnected { reason } => {
            s.state = "disconnected";
            s.error = reason.clone();
        }
        DomainEvent::Syncing => {
            if s.state != "ready" {
                s.state = "syncing";
            }
        }
        // L1b knock-on (mechanical exhaustiveness): chat/delta traffic does
        // not affect the pairing state machine; L1c models consume it.
        // History-sync traffic only moves `sync_progress`, never `state`.
        DomainEvent::SyncProgress { done, total } => {
            s.sync_progress = sync_percent(*done, *total);
        }
        DomainEvent::HistorySynced { progress, .. } => {
            // The actor already forwards `Some(p)` as `SyncProgress`, so this
            // arm only matters for the terminal `None` completion signal.
            match progress {
                Some(p) => s.sync_progress = (*p).clamp(0, 100) as i32,
                None => s.sync_progress = -1,
            }
        }
        DomainEvent::MessageReceived { .. }
        | DomainEvent::ReceiptChanged { .. }
        | DomainEvent::PresenceChanged { .. }
        | DomainEvent::ChatPresenceChanged { .. }
        | DomainEvent::ContactChanged { .. }
        | DomainEvent::BusinessNameChanged { .. }
        | DomainEvent::GroupChanged { .. }
        // Task 13 chat-action traffic: the chat list models consume it;
        // the pairing state machine does not move on it.
        | DomainEvent::PinChanged { .. }
        | DomainEvent::MuteChanged { .. }
        | DomainEvent::ArchiveChanged { .. }
        | DomainEvent::LockChanged { .. }
        | DomainEvent::ChatReadChanged { .. }
        | DomainEvent::ChatDeleted { .. }
        | DomainEvent::ChatCleared { .. }
        // Task 19 message-ops traffic: the message model consumes it;
        // the pairing state machine does not move on it.
        | DomainEvent::MessageStarred { .. }
        | DomainEvent::MessageDeleted { .. }
        // The models consume `DatabaseReady` directly; the pairing state
        // machine does not move on it.
        | DomainEvent::DatabaseReady
        | DomainEvent::Delta(_) => {}
    }
}

/// Retry preparation shared by the `retry()` invokable and its unit test:
/// drop the surfaced error so the syncing page can try again.
pub fn retry_reset(s: &mut ControllerState) {
    s.error.clear();
}

/// Digits only with country code; accepts `+`, `00` prefix, spaces, `()`, `-`, `.`. 7–15 digits.
pub fn normalize_phone(input: &str) -> Option<String> {
    let mut digits = String::new();
    for c in input.trim().chars() {
        match c {
            '0'..='9' => digits.push(c),
            ' ' | '(' | ')' | '-' | '.' => {}
            '+' if digits.is_empty() => {}
            _ => return None,
        }
    }
    let digits = digits
        .strip_prefix("00")
        .map(str::to_owned)
        .unwrap_or(digits);
    (7..=15).contains(&digits.len()).then_some(digits)
}

pub fn format_pair_code(code: &str) -> String {
    let code: String = code.chars().filter(|c| *c != '-').collect();
    if code.chars().count() == 8 {
        // Char-boundary-safe split: byte `split_at(4)` panics on multi-byte input.
        let head: String = code.chars().take(4).collect();
        let tail: String = code.chars().skip(4).collect();
        format!("{head}-{tail}")
    } else {
        code
    }
}

// notes §E (QML singleton, auto_cxx_name on the block) and §A (Threading).
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, state)]
        #[qproperty(i32, qr_side)]
        #[qproperty(QString, qr_modules)]
        #[qproperty(i32, qr_timeout_secs)]
        #[qproperty(bool, qr_exhausted)]
        #[qproperty(QString, pair_code)]
        #[qproperty(QString, phone_number)]
        #[qproperty(QString, error_text)]
        #[qproperty(bool, banned)]
        #[qproperty(i32, sync_progress)]
        #[qproperty(i64, qr_expires_at_ms)]
        #[qproperty(i64, qr_issued_at_ms)]
        #[qproperty(i64, pair_expires_at_ms)]
        #[qproperty(i64, pair_issued_at_ms)]
        #[qproperty(bool, can_send)]
        #[qproperty(i32, font_zoom_percent)]
        #[qproperty(QString, notice_kind)]
        #[qproperty(QString, notice_jid)]
        #[qproperty(QString, notice_text)]
        #[qproperty(i32, notice_seq)]
        #[qproperty(QString, self_avatar_url)]
        // Custom WRITE writers: the generated property setters would be
        // `setSelfName`/`setSelfAbout` slots, clashing with the invokables
        // of the same QML names below (ambiguous C++ overloads).
        #[qproperty(QString, self_name, READ, WRITE = write_self_name, NOTIFY)]
        #[qproperty(QString, self_about, READ, WRITE = write_self_about, NOTIFY)]
        #[qproperty(QString, self_status_text)]
        /// T55: package version for the About page.
        #[qproperty(QString, version)]
        type AppController = super::AppControllerRust;

        #[qinvokable]
        fn start_qr_pairing(self: Pin<&mut AppController>);
        #[qinvokable]
        fn start_code_pairing(self: Pin<&mut AppController>, phone: &QString) -> bool;
        #[qinvokable]
        fn logout(self: Pin<&mut AppController>);
        #[qinvokable]
        fn clear_error(self: Pin<&mut AppController>);
        #[qinvokable]
        fn retry(self: Pin<&mut AppController>);
        #[qinvokable]
        fn reconnect_session(self: Pin<&mut AppController>);
        #[qinvokable]
        fn apply_font_zoom_percent(self: Pin<&mut AppController>, percent: i32);
        #[qinvokable]
        fn open_notice_security_code(self: Pin<&mut AppController>);
        #[qinvokable]
        fn dismiss_notice(self: Pin<&mut AppController>);
        // Task 22 (wave-4 core): each invokable sends its matching
        // `Command`; the backend stubs answer `Unsupported` until their
        // lots land.
        #[qinvokable]
        fn set_self_name(self: Pin<&mut AppController>, name: &QString);
        #[qinvokable]
        fn set_self_about(self: Pin<&mut AppController>, about: &QString);
        #[qinvokable]
        fn set_self_photo(self: Pin<&mut AppController>, url: &QString);
        #[qinvokable]
        fn remove_self_photo(self: Pin<&mut AppController>);
        #[qinvokable]
        fn security_code(self: Pin<&mut AppController>, jid: &QString);
        #[qinvokable]
        fn refresh_blocklist(self: Pin<&mut AppController>);
        #[qinvokable]
        fn refresh_privacy(self: Pin<&mut AppController>);
        #[qinvokable]
        fn set_privacy(self: Pin<&mut AppController>, category: &QString, value: &QString);
        #[qinvokable]
        fn report_spam(self: Pin<&mut AppController>, jid: &QString);
        // Task 28: contact-info block/unblock entries. The commands
        // route to the privacy backend stub until its lot lands.
        #[qinvokable]
        fn block_user(self: Pin<&mut AppController>, jid: &QString);
        #[qinvokable]
        fn unblock_user(self: Pin<&mut AppController>, jid: &QString);
        #[qinvokable]
        fn refresh_bots(self: Pin<&mut AppController>);
        #[qinvokable]
        fn set_link_previews_disabled(self: Pin<&mut AppController>, disabled: bool);
    }

    unsafe extern "RustQt" {
        #[cxx_name = "writeSelfName"]
        fn write_self_name(self: Pin<&mut AppController>, value: QString);

        #[cxx_name = "writeSelfAbout"]
        fn write_self_about(self: Pin<&mut AppController>, value: QString);
    }

    impl cxx_qt::Threading for AppController {}
    impl cxx_qt::Initialize for AppController {}
}

pub struct AppControllerRust {
    state: QString,
    qr_side: i32,
    qr_modules: QString,
    qr_timeout_secs: i32,
    qr_exhausted: bool,
    pair_code: QString,
    phone_number: QString,
    error_text: QString,
    banned: bool,
    sync_progress: i32,
    qr_expires_at_ms: i64,
    qr_issued_at_ms: i64,
    pair_expires_at_ms: i64,
    pair_issued_at_ms: i64,
    can_send: bool,
    font_zoom_percent: i32,
    notice_kind: QString,
    notice_jid: QString,
    notice_text: QString,
    notice_seq: i32,
    self_avatar_url: QString,
    self_name: QString,
    self_about: QString,
    self_status_text: QString,
    version: QString,
    ctl: ControllerState,
    /// Coalescing gate + parked-event backlog (M-I16, shared shape
    /// with the list models): a burst of hub events queues once and
    /// flushes as one `sync()`.
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl Default for AppControllerRust {
    fn default() -> Self {
        let ctl = ControllerState::default();
        Self {
            state: QString::from(ctl.state),
            qr_side: 0,
            qr_modules: QString::default(),
            qr_timeout_secs: 0,
            qr_exhausted: false,
            pair_code: QString::default(),
            phone_number: QString::default(),
            error_text: QString::default(),
            banned: false,
            sync_progress: ctl.sync_progress,
            qr_expires_at_ms: 0,
            qr_issued_at_ms: 0,
            pair_expires_at_ms: 0,
            pair_issued_at_ms: 0,
            can_send: false,
            font_zoom_percent: 100,
            notice_kind: QString::default(),
            notice_jid: QString::default(),
            notice_text: QString::default(),
            notice_seq: 0,
            self_avatar_url: QString::default(),
            self_name: QString::default(),
            self_about: QString::default(),
            self_status_text: QString::default(),
            version: QString::from(env!("CARGO_PKG_VERSION")),
            ctl,
            gate: Arc::new(Mutex::new(SinkGate::new())),
            backlog: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

/// Whether a QML property's current value differs from the candidate
/// (M-I16): `sync()` and the custom writers skip the setter/emission
/// entirely when it does not.
fn prop_differs(cur: &QString, new: &str) -> bool {
    cur.to_string() != new
}

// Reused handle for the published database (M-I11): `open_p1` pays the
// key KDF plus migrations, so consecutive self-field reads configure
// this `CachedConn` from `store::active_db` and ride the shared slot
// instead of reopening per event.
thread_local! {
    static SELF_DB: std::cell::RefCell<crate::store::CachedConn> =
        std::cell::RefCell::new(crate::store::CachedConn::new());
}

/// Run `f` against the published database through the reused handle,
/// or `None` when no database is published or it fails to open.
fn with_active_db<T>(f: impl FnOnce(&Connection) -> T) -> Option<T> {
    let (path, key) = crate::store::active_db::active_db()?;
    SELF_DB.with(|cell| {
        let mut db = cell.borrow_mut();
        db.set(&path.to_string_lossy(), &key);
        let ptr = db.ptr()?;
        // SAFETY: `ptr` is the shared slot's handle for this (path, key);
        // `f` runs before any further `set`/`clear` on this thread, and
        // the slot is only replaced by a different database's `set`.
        Some(f(unsafe { &*ptr }))
    })
}

/// The paired account's own picture from the published database (`""` when
/// no database is published yet or no picture is cached). Read on database
/// and avatar events only — never per frame, never through QML.
pub fn read_self_avatar_url() -> String {
    with_active_db(crate::store::avatars::self_avatar_url).unwrap_or_default()
}

/// The paired account's own `(avatar_url, push_name, about)` from
/// the published database, read through ONE reused connection (M-I11;
/// the shape before it opened the DB separately per field, then per
/// read). `None` when no database is published or it fails to open —
/// callers keep their current in-memory values instead of being
/// overwritten with empties.
pub fn read_self_fields() -> Option<(String, String, String)> {
    with_active_db(|conn| {
        let avatar = crate::store::avatars::self_avatar_url(conn);
        let (name, about) = crate::store::contacts::get_self_profile(conn);
        (avatar, name, about)
    })
}

impl qobject::AppController {
    /// Push the controller state to the QML properties, skipping every
    /// setter whose value did not change (M-I16): a burst of identical
    /// events re-emits nothing.
    fn sync(mut self: Pin<&mut Self>) {
        let c = self.as_mut().rust_mut().ctl.clone();
        let (side, modules) = c.qr.clone().unwrap_or_default();
        let side = i32::try_from(side).unwrap_or(0);
        let timeout = i32::try_from(c.qr_timeout_secs).unwrap_or(i32::MAX);
        // Snapshot the live properties first; setters below take
        // `Pin<&mut Self>`, so compares cannot borrow across them.
        let (
            cur_state,
            cur_side,
            cur_modules,
            cur_timeout,
            cur_exhausted,
            cur_pair_code,
            cur_phone,
            cur_error,
            cur_banned,
            cur_progress,
            cur_avatar,
            cur_name,
            cur_about,
            cur_status,
            cur_qr_exp,
            cur_qr_issued,
            cur_pair_exp,
            cur_pair_issued,
            cur_can_send,
            cur_font,
            cur_nkind,
            cur_njid,
            cur_ntext,
            cur_nseq,
        ) = {
            let pinned = self.as_mut();
            let r = pinned.rust();
            (
                r.state.to_string(),
                r.qr_side,
                r.qr_modules.to_string(),
                r.qr_timeout_secs,
                r.qr_exhausted,
                r.pair_code.to_string(),
                r.phone_number.to_string(),
                r.error_text.to_string(),
                r.banned,
                r.sync_progress,
                r.self_avatar_url.to_string(),
                r.self_name.to_string(),
                r.self_about.to_string(),
                r.self_status_text.to_string(),
                r.qr_expires_at_ms,
                r.qr_issued_at_ms,
                r.pair_expires_at_ms,
                r.pair_issued_at_ms,
                r.can_send,
                r.font_zoom_percent,
                r.notice_kind.to_string(),
                r.notice_jid.to_string(),
                r.notice_text.to_string(),
                r.notice_seq,
            )
        };
        if cur_state != c.state {
            self.as_mut().set_state(QString::from(c.state));
            // T59: tray connection state follows the session state.
            crate::desktop::tray::set_connection(crate::desktop::tray::tray_connection_for(
                c.state,
                c.notice_seq > 0,
            ));
        }
        if cur_side != side {
            self.as_mut().set_qr_side(side);
        }
        if cur_modules != modules {
            self.as_mut().set_qr_modules(QString::from(&modules));
        }
        if cur_timeout != timeout {
            self.as_mut().set_qr_timeout_secs(timeout);
        }
        if cur_exhausted != c.qr_exhausted {
            self.as_mut().set_qr_exhausted(c.qr_exhausted);
        }
        if cur_pair_code != c.pair_code {
            self.as_mut().set_pair_code(QString::from(&c.pair_code));
        }
        if cur_phone != c.phone {
            self.as_mut().set_phone_number(QString::from(&c.phone));
        }
        if cur_error != c.error {
            self.as_mut().set_error_text(QString::from(&c.error));
        }
        if cur_banned != c.banned {
            self.as_mut().set_banned(c.banned);
        }
        if cur_progress != c.sync_progress {
            self.as_mut().set_sync_progress(c.sync_progress);
        }
        if cur_avatar != c.self_avatar_url {
            self.as_mut()
                .set_self_avatar_url(QString::from(&c.self_avatar_url));
        }
        if cur_name != c.self_name {
            self.as_mut().write_self_name(QString::from(&c.self_name));
        }
        if cur_about != c.self_about {
            self.as_mut().write_self_about(QString::from(&c.self_about));
        }
        if cur_status != c.self_status_text {
            self.as_mut()
                .set_self_status_text(QString::from(&c.self_status_text));
        }
        if cur_qr_exp != c.qr_expires_at_ms {
            self.as_mut().set_qr_expires_at_ms(c.qr_expires_at_ms);
        }
        if cur_qr_issued != c.qr_issued_at_ms {
            self.as_mut().set_qr_issued_at_ms(c.qr_issued_at_ms);
        }
        if cur_pair_exp != c.pair_expires_at_ms {
            self.as_mut().set_pair_expires_at_ms(c.pair_expires_at_ms);
        }
        if cur_pair_issued != c.pair_issued_at_ms {
            self.as_mut().set_pair_issued_at_ms(c.pair_issued_at_ms);
        }
        let sendable = can_send(&c);
        if cur_can_send != sendable {
            self.as_mut().set_can_send(sendable);
        }
        if cur_font != c.font_zoom_percent {
            self.as_mut().set_font_zoom_percent(c.font_zoom_percent);
        }
        if cur_nkind != c.notice_kind {
            self.as_mut().set_notice_kind(QString::from(&c.notice_kind));
        }
        if cur_njid != c.notice_jid {
            self.as_mut().set_notice_jid(QString::from(&c.notice_jid));
        }
        if cur_ntext != c.notice_text {
            self.as_mut().set_notice_text(QString::from(&c.notice_text));
        }
        if cur_nseq != c.notice_seq {
            self.as_mut().set_notice_seq(c.notice_seq);
        }
    }

    fn apply(mut self: Pin<&mut Self>, ev: &DomainEvent) {
        reduce(&mut self.as_mut().rust_mut().ctl, ev);
        // The own picture lands after connect (bulk sweep) and on later
        // picture changes: re-read the store copy on exactly those events.
        // Task 27: `SelfProfileChanged` likewise re-reads avatar +
        // name/about from the store (another device's edit, or the ack
        // of our own, replaces the optimistic mirror with the truth).
        if matches!(
            ev,
            DomainEvent::DatabaseReady
                | DomainEvent::Connected
                | DomainEvent::Delta(ModelDelta::AvatarChanged { .. })
                | DomainEvent::Delta(ModelDelta::SelfProfileChanged)
        ) && let Some((avatar, name, about)) = read_self_fields()
        {
            self.as_mut().rust_mut().ctl.self_avatar_url = avatar;
            self.as_mut().rust_mut().ctl.self_name = name;
            // `selfStatusText` is the Task-22 declared mirror of
            // the about/status text: keep it populated from the
            // same stored value, never dead.
            self.as_mut().rust_mut().ctl.self_status_text = about.clone();
            self.as_mut().rust_mut().ctl.self_about = about;
        }
    }

    /// Drain the parked backlog through `apply`, then sync once
    /// (M-I16): a burst of events costs one queue, one flush, one
    /// property sync instead of one closure + sync per event.
    fn flush_backlog(mut self: Pin<&mut Self>) {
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
        for ev in &events {
            self.as_mut().apply(ev);
        }
        self.sync();
    }

    fn set_error(mut self: Pin<&mut Self>, message: String) {
        self.as_mut().rust_mut().ctl.error = message;
        self.sync();
    }

    fn start_qr_pairing(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().ctl.qr_exhausted = false;
        self.as_mut().set_error(String::new());
        send_or_report(hub(), Command::StartPairing(PairMode::Qr));
    }

    fn start_code_pairing(mut self: Pin<&mut Self>, phone: &QString) -> bool {
        let Some(phone) = normalize_phone(&phone.to_string()) else {
            let msg = crate::kde_shim::ffi::kde_i18nc(
                "@info",
                "Enter the full phone number with country code (7 to 15 digits).",
            );
            self.set_error(msg.to_string());
            return false;
        };
        self.as_mut().rust_mut().ctl.pair_code.clear();
        self.as_mut().set_error(String::new());
        send_or_report(hub(), Command::StartPairing(PairMode::Code { phone }))
    }

    fn logout(self: Pin<&mut Self>) {
        send_or_report(hub(), Command::Logout);
    }

    fn retry(mut self: Pin<&mut Self>) {
        retry_reset(&mut self.as_mut().rust_mut().ctl);
        self.sync();
        send_or_report(hub(), Command::Retry);
    }

    fn reconnect_session(self: Pin<&mut Self>) {
        send_or_report(hub(), reconnect_command());
    }

    fn apply_font_zoom_percent(mut self: Pin<&mut Self>, percent: i32) {
        let v = clamp_font_zoom(percent);
        self.as_mut().rust_mut().ctl.font_zoom_percent = v;
        // Persist in the active DB when one is published (T35);
        // in-memory value still applies for this session.
        let _ = with_active_db(|conn| {
            let _ = store_font_zoom_percent(conn, v);
        });
        self.sync();
    }

    fn clear_error(self: Pin<&mut Self>) {
        self.set_error(String::new());
    }

    // Task 22 (wave-4 core): profile/privacy/bots invokables. Each sends
    // its matching `Command` (correlated with `next_req_id` where the
    // command carries one); name/about edits also mirror into the
    // QML properties optimistically — the backend ack lands with its lot.
    fn set_self_name(mut self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.as_mut().rust_mut().ctl.self_name = name.clone();
        self.sync();
        send_or_report(
            hub(),
            Command::SetSelfName {
                req_id: next_req_id(),
                name,
            },
        );
    }

    fn set_self_about(mut self: Pin<&mut Self>, about: &QString) {
        let about = about.to_string();
        self.as_mut().rust_mut().ctl.self_about = about.clone();
        self.as_mut().rust_mut().ctl.self_status_text = about.clone();
        self.sync();
        send_or_report(
            hub(),
            Command::SetSelfAbout {
                req_id: next_req_id(),
                about,
            },
        );
    }

    fn set_self_photo(self: Pin<&mut Self>, url: &QString) {
        let raw = url.to_string();
        let path = raw.strip_prefix("file://").unwrap_or(&raw).to_string();
        send_or_report(
            hub(),
            Command::SetSelfPhoto {
                req_id: next_req_id(),
                path,
            },
        );
    }

    fn remove_self_photo(self: Pin<&mut Self>) {
        send_or_report(
            hub(),
            Command::RemoveSelfPhoto {
                req_id: next_req_id(),
            },
        );
    }

    fn security_code(self: Pin<&mut Self>, jid: &QString) {
        send_or_report(
            hub(),
            Command::SecurityCode {
                jid: jid.to_string(),
            },
        );
    }

    fn refresh_blocklist(self: Pin<&mut Self>) {
        send_or_report(
            hub(),
            Command::RefreshBlocklist {
                req_id: next_req_id(),
            },
        );
    }

    fn refresh_privacy(self: Pin<&mut Self>) {
        send_or_report(
            hub(),
            Command::RefreshPrivacy {
                req_id: next_req_id(),
            },
        );
    }

    fn set_privacy(self: Pin<&mut Self>, category: &QString, value: &QString) {
        send_or_report(
            hub(),
            Command::SetPrivacy {
                req_id: next_req_id(),
                category: category.to_string(),
                value: value.to_string(),
            },
        );
    }

    fn report_spam(self: Pin<&mut Self>, jid: &QString) {
        send_or_report(
            hub(),
            Command::ReportSpam {
                req_id: next_req_id(),
                jid: jid.to_string(),
            },
        );
    }

    fn block_user(self: Pin<&mut Self>, jid: &QString) {
        send_or_report(
            hub(),
            Command::BlockUser {
                req_id: next_req_id(),
                jid: jid.to_string(),
            },
        );
    }

    fn unblock_user(self: Pin<&mut Self>, jid: &QString) {
        send_or_report(
            hub(),
            Command::UnblockUser {
                jid: jid.to_string(),
            },
        );
    }

    fn refresh_bots(self: Pin<&mut Self>) {
        send_or_report(
            hub(),
            Command::RefreshBots {
                req_id: next_req_id(),
            },
        );
    }

    fn open_notice_security_code(self: Pin<&mut Self>) {
        if let Some(jid) = notice_security_jid(&self.rust().ctl) {
            send_or_report(hub(), Command::SecurityCode { jid });
        }
    }

    fn dismiss_notice(mut self: Pin<&mut Self>) {
        dismiss_notice(&mut self.as_mut().rust_mut().ctl);
        self.sync();
    }

    fn set_link_previews_disabled(self: Pin<&mut Self>, disabled: bool) {
        send_or_report(hub(), Command::SetLinkPreviewsDisabled { disabled });
    }

    // Custom property writers (see the `WRITE =` flags above): set the
    // field and emit the notify signal; `sync()` drives them, and QML
    // property assignment lands here without sending a command (the
    // `setSelfName`/`setSelfAbout` invokables own the command path).
    fn write_self_name(mut self: Pin<&mut Self>, value: QString) {
        // M-I16: an unchanged write emits nothing.
        if !prop_differs(&self.as_mut().rust().self_name, &value.to_string()) {
            return;
        }
        self.as_mut().rust_mut().self_name = value;
        self.as_mut().self_name_changed();
    }

    fn write_self_about(mut self: Pin<&mut Self>, value: QString) {
        if !prop_differs(&self.as_mut().rust().self_about, &value.to_string()) {
            return;
        }
        self.as_mut().rust_mut().self_about = value;
        self.as_mut().self_about_changed();
    }
}

struct QtSink {
    thread: CxxQtThread<qobject::AppController>,
    gate: Arc<Mutex<SinkGate>>,
    backlog: Arc<Mutex<Vec<DomainEvent>>>,
}

impl EventSink for QtSink {
    fn emit(&self, ev: DomainEvent) -> bool {
        // M-I16: route through the shared SinkGate like the list
        // models — at most one queue per coalescing window; parked
        // events flush via the trailing timer (one per burst).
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
        self.thread
            .queue(|mut o| o.as_mut().flush_backlog())
            .is_ok()
    }
}

impl cxx_qt::Initialize for qobject::AppController {
    fn initialize(mut self: Pin<&mut Self>) {
        let sink = Arc::new(QtSink {
            thread: self.as_mut().qt_thread(),
            gate: self.as_mut().rust_mut().gate.clone(),
            backlog: self.as_mut().rust_mut().backlog.clone(),
        });
        hub().subscribe(sink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_phone_cases() {
        assert_eq!(
            normalize_phone("+55 (11) 98765-4321").as_deref(),
            Some("5511987654321")
        );
        assert_eq!(
            normalize_phone("0055 11 98765 4321").as_deref(),
            Some("5511987654321")
        );
        assert_eq!(normalize_phone("123456"), None);
        assert_eq!(normalize_phone("1234567890123456"), None);
        assert_eq!(normalize_phone("55abc11"), None);
    }

    #[test]
    fn format_pair_code_inserts_dash() {
        assert_eq!(format_pair_code("ABCDEFGH"), "ABCD-EFGH");
    }

    #[test]
    fn reduce_full_qr_flow() {
        let mut s = ControllerState::default();
        reduce(&mut s, &DomainEvent::NeedsOnboarding);
        assert_eq!(s.state, "onboarding");
        reduce(
            &mut s,
            &DomainEvent::QrCode {
                code: "2@abc,def,ghi,jkl".into(),
                expires_at_ms: crate::backend::messages::wall_now_ms() + 60_000,
                issued_at_ms: crate::backend::messages::wall_now_ms(),
            },
        );
        assert_eq!(s.state, "pairing");
        assert!(s.qr.is_some());
        assert_eq!(s.qr_timeout_secs, 60);
        reduce(
            &mut s,
            &DomainEvent::Paired {
                account_id: "a".into(),
                pn: Some("5511987654321".into()),
            },
        );
        assert_eq!(s.state, "syncing");
        reduce(&mut s, &DomainEvent::Connected);
        assert_eq!(s.state, "ready");
        assert_eq!(s.phone, "5511987654321");
    }

    #[test]
    fn reduce_logout_clears() {
        let mut s = ControllerState::default();
        reduce(
            &mut s,
            &DomainEvent::QrCode {
                code: "x".into(),
                expires_at_ms: crate::backend::messages::wall_now_ms() + 20_000,
                issued_at_ms: crate::backend::messages::wall_now_ms(),
            },
        );
        reduce(
            &mut s,
            &DomainEvent::PairCode {
                code: "ABCDEFGH".into(),
                expires_at_ms: crate::backend::messages::wall_now_ms() + 60_000,
                issued_at_ms: crate::backend::messages::wall_now_ms(),
            },
        );
        reduce(
            &mut s,
            &DomainEvent::Paired {
                account_id: "a".into(),
                pn: Some("551199".into()),
            },
        );
        reduce(
            &mut s,
            &DomainEvent::LoggedOut {
                account_id: "a".into(),
                reason: "explicit_logout".into(),
                message: String::new(),
            },
        );
        assert_eq!(s.state, "onboarding");
        assert!(s.qr.is_none());
        assert!(s.pair_code.is_empty());
        assert!(s.phone.is_empty());
    }

    #[test]
    fn reduce_disconnected_is_visible_with_reason() {
        // W3/T17: a disconnect leaves `ready` and surfaces its reason.
        let mut s = ControllerState::default();
        reduce(&mut s, &DomainEvent::Connected);
        assert_eq!(s.state, "ready");
        reduce(
            &mut s,
            &DomainEvent::Disconnected {
                reason: "read error: boom".into(),
            },
        );
        assert_ne!(s.state, "ready");
        assert_eq!(s.error, "read error: boom");
    }

    #[test]
    fn reduce_connecting_does_not_downgrade_ready() {
        let mut s = ControllerState::default();
        reduce(&mut s, &DomainEvent::Connected);
        reduce(&mut s, &DomainEvent::Connecting);
        assert_eq!(s.state, "ready");
    }

    #[test]
    fn reduce_ban_sets_flag() {
        let mut s = ControllerState::default();
        reduce(
            &mut s,
            &DomainEvent::TemporaryBan {
                message: "banned".into(),
            },
        );
        assert!(s.banned);
        assert_eq!(s.error, "banned");
    }

    #[test]
    fn format_pair_code_multibyte_does_not_panic() {
        assert_eq!(format_pair_code("ääääääää"), "ääää-ääää");
        assert_eq!(format_pair_code("🔑🔑🔑🔑🔑🔑🔑🔑"), "🔑🔑🔑🔑-🔑🔑🔑🔑");
    }

    #[test]
    fn reduce_clears_stale_error_on_success() {
        let mut s = ControllerState::default();
        reduce(
            &mut s,
            &DomainEvent::Error {
                code: crate::backend::messages::ErrorCode::Link,
                message: "boom".into(),
            },
        );
        assert_eq!(s.error, "boom");
        reduce(
            &mut s,
            &DomainEvent::QrCode {
                code: "2@abc,def,ghi,jkl".into(),
                expires_at_ms: crate::backend::messages::wall_now_ms() + 60_000,
                issued_at_ms: crate::backend::messages::wall_now_ms(),
            },
        );
        assert!(s.error.is_empty());
        reduce(
            &mut s,
            &DomainEvent::PairCodeError {
                message: "bad code".into(),
            },
        );
        reduce(
            &mut s,
            &DomainEvent::PairCode {
                code: "ABCDEFGH".into(),
                expires_at_ms: crate::backend::messages::wall_now_ms() + 60_000,
                issued_at_ms: crate::backend::messages::wall_now_ms(),
            },
        );
        assert!(s.error.is_empty());
        reduce(
            &mut s,
            &DomainEvent::Error {
                code: crate::backend::messages::ErrorCode::Link,
                message: "again".into(),
            },
        );
        reduce(
            &mut s,
            &DomainEvent::Paired {
                account_id: "a".into(),
                pn: Some("551199".into()),
            },
        );
        assert!(s.error.is_empty());
        reduce(
            &mut s,
            &DomainEvent::Error {
                code: crate::backend::messages::ErrorCode::Link,
                message: "once more".into(),
            },
        );
        reduce(&mut s, &DomainEvent::Connected);
        assert!(s.error.is_empty());
    }

    #[test]
    fn reduce_logout_resets_error_and_banned() {
        let mut s = ControllerState::default();
        reduce(
            &mut s,
            &DomainEvent::TemporaryBan {
                message: "banned".into(),
            },
        );
        assert!(s.banned);
        reduce(
            &mut s,
            &DomainEvent::LoggedOut {
                account_id: "a".into(),
                reason: "explicit_logout".into(),
                message: String::new(),
            },
        );
        assert!(!s.banned);
        assert!(s.error.is_empty());
        reduce(
            &mut s,
            &DomainEvent::TemporaryBan {
                message: "banned".into(),
            },
        );
        reduce(&mut s, &DomainEvent::NeedsOnboarding);
        assert!(!s.banned);
        assert!(s.error.is_empty());
    }

    #[test]
    fn retry_clears_error_and_resends() {
        use crate::backend::messages::Hub;
        let mut s = ControllerState {
            error: "boom".into(),
            ..ControllerState::default()
        };
        retry_reset(&mut s);
        assert!(s.error.is_empty());
        // The resend half of `retry()`: `Command::Retry` must reach the hub.
        let hub = Hub::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        hub.set_command_sender(tx);
        assert!(hub.send(Command::Retry));
        assert_eq!(rx.try_recv(), Ok(Command::Retry));
    }

    #[test]
    fn paired_clears_ban() {
        let mut s = ControllerState::default();
        reduce(
            &mut s,
            &DomainEvent::TemporaryBan {
                message: "banned".into(),
            },
        );
        assert!(s.banned);
        reduce(
            &mut s,
            &DomainEvent::Paired {
                account_id: "a".into(),
                pn: None,
            },
        );
        assert!(!s.banned);
        assert!(s.error.is_empty());
        reduce(
            &mut s,
            &DomainEvent::TemporaryBan {
                message: "banned".into(),
            },
        );
        assert!(s.banned);
        reduce(&mut s, &DomainEvent::Connected);
        assert!(!s.banned);
        assert!(s.error.is_empty());
    }

    #[test]
    fn locked_chat_requires_auth() {
        // Data contract behind the QML blur (Task 11): a locked row exposes
        // no name and stays flagged `isLocked` until `unlock`.
        use crate::bridge::chat_list_model::{ChatListState, ROLE_LOCKED, ROLE_NAME};
        use crate::store::chats::{ChatRow, upsert_chat};
        let dir = tempfile::tempdir().unwrap();
        let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let conn = crate::store::open_p1(&dir.path().join("app.db"), key).unwrap();
        upsert_chat(
            &conn,
            &ChatRow {
                jid: "locked@x".into(),
                name: "Secret".into(),
                locked: true,
                ..ChatRow::default()
            },
        );
        let mut st = ChatListState::new();
        st.replace(&conn);
        assert_eq!(st.rows().len(), 1);
        assert!(matches!(
            st.cell(0, ROLE_LOCKED, 0),
            crate::bridge::chat_list_model::Cell::Bool(true)
        ));
        assert!(
            matches!(st.cell(0, ROLE_NAME, 0), crate::bridge::chat_list_model::Cell::Text(ref n) if n.is_empty())
        );
        assert!(st.unlock_with_proof("locked@x", true));
        assert!(matches!(
            st.cell(0, ROLE_LOCKED, 0),
            crate::bridge::chat_list_model::Cell::Bool(false)
        ));
        assert!(
            matches!(st.cell(0, ROLE_NAME, 0), crate::bridge::chat_list_model::Cell::Text(ref n) if n == "Secret")
        );
    }

    #[test]
    fn sync_progress_reaches_qml_state() {
        let mut s = ControllerState::default();
        assert_eq!(s.sync_progress, -1);
        reduce(
            &mut s,
            &DomainEvent::SyncProgress {
                done: 50,
                total: 100,
            },
        );
        assert_eq!(s.sync_progress, 50);
        reduce(
            &mut s,
            &DomainEvent::HistorySynced {
                sync_type: 0,
                progress: None,
            },
        );
        assert_eq!(s.sync_progress, -1);
        reduce(&mut s, &DomainEvent::SyncProgress { done: 3, total: 4 });
        assert_eq!(s.sync_progress, 75);
        reduce(&mut s, &DomainEvent::Connected);
        assert_eq!(s.sync_progress, -1);
    }

    #[test]
    fn self_avatar_url_reads_published_database() {
        use crate::store::active_db::{
            active_db, clear_active_db, lock_registry_for_test_blocking, set_active_db,
        };
        let _guard = lock_registry_for_test_blocking();
        clear_active_db();
        assert!(active_db().is_none());
        assert_eq!(read_self_avatar_url(), "");
        let dir = tempfile::tempdir().unwrap();
        let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let db_path = dir.path().join("app.db");
        let conn = crate::store::open_p1(&db_path, key).unwrap();
        // No picture cached yet: empty, not a crash.
        set_active_db(&db_path, key);
        assert_eq!(read_self_avatar_url(), "");
        let media = dir.path().join("media");
        let path =
            crate::store::avatars::write_avatar(&media, "self@s.whatsapp.net", "p", b"\xff\xd8s")
                .unwrap();
        crate::store::avatars::record_self_avatar(&conn, "acc1", &path);
        drop(conn);
        assert_eq!(read_self_avatar_url(), format!("file://{}", path.display()));
        clear_active_db();
        assert_eq!(read_self_avatar_url(), "");
    }

    #[test]
    fn self_profile_reads_published_database() {
        use crate::store::active_db::{
            clear_active_db, lock_registry_for_test_blocking, set_active_db,
        };
        let _guard = lock_registry_for_test_blocking();
        clear_active_db();
        assert_eq!(read_self_fields(), None);
        let dir = tempfile::tempdir().unwrap();
        let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let db_path = dir.path().join("app.db");
        let conn = crate::store::open_p1(&db_path, key).unwrap();
        set_active_db(&db_path, key);
        crate::store::contacts::set_self_name(&conn, "acc1", "Me Myself");
        crate::store::contacts::set_self_about(&conn, "acc1", "busy");
        drop(conn);
        let (avatar, name, about) = read_self_fields().expect("fields");
        assert_eq!(avatar, "");
        assert_eq!(name, "Me Myself");
        assert_eq!(about, "busy");
        clear_active_db();
        assert_eq!(read_self_fields(), None);
    }

    #[test]
    fn read_self_fields_reuses_one_connection() {
        // M-I11: consecutive reads ride ONE cached connection. Probe: once
        // the fields are read, unlink the database files — a fresh
        // `open_p1` per call would mint an empty database and lose the
        // fields, while the reused handle keeps serving the open inode.
        use crate::store::active_db::{
            clear_active_db, lock_registry_for_test_blocking, set_active_db,
        };
        let _guard = lock_registry_for_test_blocking();
        clear_active_db();
        let dir = tempfile::tempdir().unwrap();
        let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let db_path = dir.path().join("app.db");
        {
            let conn = crate::store::open_p1(&db_path, key).unwrap();
            set_active_db(&db_path, key);
            crate::store::contacts::set_self_name(&conn, "acc1", "Me Myself");
            crate::store::contacts::set_self_about(&conn, "acc1", "busy");
        }
        let first = read_self_fields().expect("fields on first read");
        assert_eq!(first.1, "Me Myself");
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db_path.display()));
        }
        let second = read_self_fields().expect("fields on second read");
        assert_eq!(
            first, second,
            "second read must reuse the cached connection"
        );
        clear_active_db();
    }

    #[test]
    fn unchanged_properties_skip_the_setter() {
        // M-I16: `sync()` compares before writing, and the custom
        // writers (`write_self_name`/`write_self_about`) skip the emit
        // when the value did not change — a burst of identical events
        // must not re-emit `selfNameChanged`.
        assert!(!prop_differs(&QString::from("Me"), "Me"));
        assert!(prop_differs(&QString::from("Me"), "You"));
        assert!(!prop_differs(&QString::default(), ""));
        assert!(prop_differs(&QString::default(), "x"));
    }

    #[test]
    fn sink_gate_coalesces_a_burst_to_one_queue() {
        // M-I16: the AppController sink routes through the shared
        // `SinkGate` — first event of a burst admits (one queue), the
        // rest park, and exactly one trailing flush is claimed.
        use crate::bridge::chat_list_model::SinkGate;
        use std::time::Instant;
        let mut g = SinkGate::new();
        let now = Instant::now();
        assert!(g.admit(now), "first event of a burst queues once");
        for _ in 0..16 {
            assert!(!g.admit(now), "burst events park in the backlog");
        }
        assert!(g.claim_trailing());
        assert!(!g.claim_trailing(), "one trailing flush per burst");
    }

    #[test]
    fn t35_qr_deadline_redelivery_calculates_remaining() {
        // T35: absolute deadlines are propagated; a QR re-delivered 30 s
        // after issue reports 30 s left from `expires_at`, not a fresh 60.
        let issued = 1_700_000_000_000i64;
        let mut s = ControllerState::default();
        reduce(
            &mut s,
            &DomainEvent::QrCode {
                code: "2@abc,def,ghi,jkl".into(),
                expires_at_ms: issued + 60_000,
                issued_at_ms: issued,
            },
        );
        assert_eq!(s.qr_issued_at_ms, issued);
        assert_eq!(s.qr_expires_at_ms, issued + 60_000);
        assert_eq!(pairing_remaining_secs(&s, issued + 30_000), 30);
        assert_eq!(pairing_remaining_secs(&s, issued + 61_000), 0);
        // Pair-code deadlines ride the same absolute shape.
        reduce(
            &mut s,
            &DomainEvent::PairCode {
                code: "ABCDEFGH".into(),
                expires_at_ms: issued + 120_000,
                issued_at_ms: issued + 10_000,
            },
        );
        assert_eq!(s.pair_issued_at_ms, issued + 10_000);
        assert_eq!(s.pair_expires_at_ms, issued + 120_000);
    }

    #[test]
    fn t35_logged_out_keeps_message_and_blocks_send() {
        let mut s = ControllerState::default();
        reduce(&mut s, &DomainEvent::Connected);
        assert!(can_send(&s));
        reduce(
            &mut s,
            &DomainEvent::LoggedOut {
                account_id: "a".into(),
                reason: "server".into(),
                message: "logged out elsewhere".into(),
            },
        );
        assert_eq!(s.state, "logged_out");
        assert_eq!(s.error, "logged out elsewhere");
        assert!(!can_send(&s), "offline/logged_out must not send");
        assert_eq!(reconnect_command(), Command::ReconnectSession);
    }

    #[test]
    fn t35_font_zoom_persists_and_clamps() {
        let dir = tempfile::tempdir().unwrap();
        let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let conn = crate::store::open_p1(&dir.path().join("app.db"), key).unwrap();
        assert_eq!(load_font_zoom_percent(&conn), 100);
        assert!(store_font_zoom_percent(&conn, 125));
        assert_eq!(load_font_zoom_percent(&conn), 125);
        assert!(store_font_zoom_percent(&conn, 999));
        assert_eq!(load_font_zoom_percent(&conn), 200);
        assert!(store_font_zoom_percent(&conn, 1));
        assert_eq!(load_font_zoom_percent(&conn), 50);
    }

    #[test]
    fn t59_font_pixel_size_and_bubble_contrast() {
        assert_eq!(font_pixel_size_for_zoom(100, 13), 13);
        assert_eq!(font_pixel_size_for_zoom(150, 13), 20);
        assert_eq!(font_pixel_size_for_zoom(200, 13), 24);
        assert_eq!(font_pixel_size_for_zoom(50, 13), 11);
        for (mode, fg, bg) in BUBBLE_TOKEN_PAIRS {
            let ratio = wcag_contrast_ratio(fg, bg);
            assert!(
                ratio >= 4.5,
                "T59: {mode} contrast {ratio:.2} must be >= 4.5"
            );
        }
        assert!((wcag_contrast_ratio((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
    }

    #[test]
    fn t36_identity_change_notice_once_until_dismissed() {
        let mut s = ControllerState::default();
        let ev = DomainEvent::Delta(ModelDelta::IdentityChanged {
            jid: "peer@s.whatsapp.net".into(),
        });
        reduce(&mut s, &ev);
        assert_eq!(s.notice_kind, "identity");
        assert_eq!(s.notice_jid, "peer@s.whatsapp.net");
        assert_eq!(s.notice_seq, 1);
        // Re-delivery of the same notice: no second emission.
        reduce(&mut s, &ev);
        assert_eq!(s.notice_seq, 1);
        // Tap target: the security code for exactly this JID.
        assert_eq!(
            notice_security_jid(&s).as_deref(),
            Some("peer@s.whatsapp.net")
        );
        dismiss_notice(&mut s);
        assert!(notice_security_jid(&s).is_none());
        // After dismissal a fresh change surfaces again.
        reduce(&mut s, &ev);
        assert_eq!(s.notice_seq, 2);
    }

    #[test]
    fn t36_block_and_report_errors_become_visible_notices() {
        let mut s = ControllerState::default();
        note_pending_feedback(&mut s, "block", "peer@s.whatsapp.net");
        reduce(
            &mut s,
            &DomainEvent::Error {
                code: crate::backend::messages::ErrorCode::Link,
                message: "boom".into(),
            },
        );
        assert_eq!(s.notice_kind, "block");
        assert!(s.notice_text.contains("boom"), "got: {}", s.notice_text);
        note_pending_feedback(&mut s, "report", "peer@s.whatsapp.net");
        reduce(
            &mut s,
            &DomainEvent::Delta(ModelDelta::BotsChanged {
                req_id: 0,
                error: Some(crate::backend::messages::ErrorCode::Link),
            }),
        );
        assert_eq!(s.notice_kind, "report");
    }

    #[test]
    fn reduce_unencodable_qr_keeps_previous_code() {
        let mut s = ControllerState::default();
        reduce(
            &mut s,
            &DomainEvent::QrCode {
                code: "2@abc,def,ghi,jkl".into(),
                expires_at_ms: crate::backend::messages::wall_now_ms() + 60_000,
                issued_at_ms: crate::backend::messages::wall_now_ms(),
            },
        );
        assert!(s.qr.is_some());
        reduce(
            &mut s,
            &DomainEvent::QrCode {
                code: String::new(),
                expires_at_ms: crate::backend::messages::wall_now_ms() + 30_000,
                issued_at_ms: crate::backend::messages::wall_now_ms(),
            },
        );
        assert!(s.qr.is_some());
        assert_eq!(s.qr_timeout_secs, 30);
    }
}
