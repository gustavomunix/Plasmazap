// SPDX-License-Identifier: GPL-3.0-or-later
//! Media transfer (P2-1): auto/on-demand download, upload, reupload-on-expiry.
//!
//! Policy plus small flows over [`MediaTransport`] (faked in tests; the live
//! `Client` in production behind `LinkDriver`, see `session.rs`). Bytes at
//! rest stay in the encrypted [`crate::store::media`] cache; the `media`
//! table only indexes them. Progress surfaces as
//! `ModelDelta::MediaProgress` deltas through the sink, completion as
//! `ModelDelta::MediaReady`.
//!
//! Locking rule: every flow locks the shared DB in short scopes and never
//! holds the guard across an await or a second lock (`std::Mutex` is not
//! reentrant — nesting deadlocks the event loop). Helpers that need the
//! connection take `&Connection`, never `&SharedDb`.
//!
//! Crate APIs used (whatsapp-rust v0.8.0, verified against the pinned tag):
//! `Client::download` (`src/download.rs:1284`),
//! `Client::upload` (`src/upload.rs:482`),
//! `Client::media_reupload().request()` (`src/features/media_reupload.rs`),
//! `DownloadParams::{encrypted, reupload}` + `DownloadLimits::new`
//! (`src/download.rs`, `src/download/budget.rs`).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rusqlite::Connection;
use whatsapp_rust::download::{DownloadLimits, DownloadParams, MediaType};

use super::messages::{DomainEvent, ErrorCode, EventSink, ModelDelta};
use crate::store::media::{
    MediaRow, get_media, insert_media, mark_media_cached, update_media_cdn, update_media_state,
    write_media_file,
};

/// Shared `app.db` handle (same shape as the intake path uses).
pub type SharedDb = Arc<Mutex<Connection>>;

/// Kinds the client fetches without being asked (P2-1): thumbnails plus
/// small images/stickers. Video/audio/documents stay on-demand.
pub const AUTO_DOWNLOAD_KINDS: &[&str] = &["image", "sticker"];

/// Auto-download byte cap (wire and plaintext): anything bigger waits for an
/// explicit `DownloadMedia` command.
pub const AUTO_DOWNLOAD_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// On-demand cap: explicit user downloads above this are refused instead of
/// stalling the transfer queue.
pub const ON_DEMAND_MAX_BYTES: u64 = 128 * 1024 * 1024;

/// Crate media type for one timeline `kind`; `None` for text/reaction/poll
/// and anything the CDN never serves.
pub fn media_type_for_kind(kind: &str) -> Option<MediaType> {
    match kind {
        "image" => Some(MediaType::Image),
        "video" | "ptv" => Some(MediaType::Video),
        "audio" => Some(MediaType::Audio),
        "document" => Some(MediaType::Document),
        "sticker" => Some(MediaType::Sticker),
        _ => None,
    }
}

/// Store-kind fallback from a MIME type (the `media` index is MIME-first;
/// the timeline row carries the authoritative kind, which wins when known).
pub fn kind_for_mime(mime: &str) -> &'static str {
    if mime.starts_with("image/") {
        "image"
    } else if mime.starts_with("video/") {
        "video"
    } else if mime.starts_with("audio/") {
        "audio"
    } else {
        "document"
    }
}

/// Whether `kind`/`size` downloads on its own (P2-1 auto rule): an auto kind
/// under the cap. On-demand commands bypass this and use the larger
/// [`ON_DEMAND_MAX_BYTES`] cap inside [`ensure_cached`].
pub fn should_auto_download(kind: &str, size: i64) -> bool {
    size >= 0 && (size as u64) <= AUTO_DOWNLOAD_MAX_BYTES && AUTO_DOWNLOAD_KINDS.contains(&kind)
}

/// Auto-download mode setting (T23): `never` downloads nothing on its
/// own, `auto` is the P2-1 rule, `always` admits any kind under the cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoDownloadMode {
    Never,
    Auto,
    Always,
}

/// Effective auto-download policy (T23): mode plus byte cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoDownloadPolicy {
    pub mode: AutoDownloadMode,
    pub max_bytes: u64,
}

impl Default for AutoDownloadPolicy {
    fn default() -> Self {
        Self {
            mode: AutoDownloadMode::Auto,
            max_bytes: AUTO_DOWNLOAD_MAX_BYTES,
        }
    }
}

/// Policy-gated auto-download rule (T23). `size < 0` (unknown) never
/// auto-downloads under any mode.
pub fn should_auto_download_with_policy(
    kind: &str,
    size: i64,
    policy: &AutoDownloadPolicy,
) -> bool {
    if size < 0 || (size as u64) > policy.max_bytes {
        return false;
    }
    match policy.mode {
        AutoDownloadMode::Never => false,
        AutoDownloadMode::Always => true,
        AutoDownloadMode::Auto => AUTO_DOWNLOAD_KINDS.contains(&kind),
    }
}

/// Read the policy from `settings_kv` (`media.auto_download_mode`,
/// `media.auto_download_max_bytes`); absent/invalid values fall back to
/// the current default — never widened beyond it.
pub fn auto_download_policy(conn: &Connection) -> AutoDownloadPolicy {
    let get = |key: &str| -> Option<String> {
        conn.query_row("SELECT value FROM settings_kv WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .ok()
    };
    let mode = match get("media.auto_download_mode").as_deref() {
        Some("never") => AutoDownloadMode::Never,
        Some("always") => AutoDownloadMode::Always,
        _ => AutoDownloadMode::Auto,
    };
    let max_bytes = get("media.auto_download_max_bytes")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(AUTO_DOWNLOAD_MAX_BYTES);
    AutoDownloadPolicy { mode, max_bytes }
}

/// Cooperative transfer cancel token (T23): the actor's
/// `CancelMediaTransfer` sets it; counting writers/readers and the
/// chunked transports stop at the next checkpoint (spike S3: abort =
/// dropar o future / parar no próximo I/O — nunca afirmar cancel com
/// o sink publicado).
#[derive(Clone, Default)]
pub struct TransferCancel {
    flag: Arc<AtomicBool>,
}

impl TransferCancel {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// Progress callback for one transfer (T23): `(received, total)` with
/// `total == 0` meaning unknown/indeterminate. Returning `false`
/// aborts the transfer.
pub type ProgressFn = Arc<dyn Fn(u64, u64) -> bool + Send + Sync>;

/// Sentinel `LinkDriver` error string for a cancelled transfer (T23),
/// mapped back to [`MediaError::Cancelled`] by [`LinkTransport`].
pub const CANCELLED_MSG: &str = "media transfer cancelled";

/// Upload size cap per timeline `kind` (M-I7, F5a): WhatsApp-bound small
/// kinds (audio notes, stickers) cap at the auto-download ceiling; the
/// rest cap at the on-demand ceiling. Checked against the file's stat
/// size before a single byte is read (see [`read_upload_capped`]).
pub fn upload_cap_for_kind(kind: &str) -> u64 {
    match kind {
        "audio" | "sticker" => AUTO_DOWNLOAD_MAX_BYTES,
        _ => ON_DEMAND_MAX_BYTES,
    }
}

/// Stat + cap + read one upload file (M-I7, F5a): an over-cap file errors
/// [`MediaError::TooLarge`] from its metadata alone — no whole-file read,
/// no upload call. A file that grows between stat and read is re-checked
/// against the cap after reading.
pub async fn read_upload_capped(path: &Path, kind: &str) -> Result<Vec<u8>, MediaError> {
    let cap = upload_cap_for_kind(kind);
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|e| MediaError::Cache(e.to_string()))?;
    if meta.len() > cap {
        return Err(MediaError::TooLarge {
            size: meta.len(),
            cap,
        });
    }
    let data = tokio::fs::read(path)
        .await
        .map_err(|e| MediaError::Cache(e.to_string()))?;
    if data.len() as u64 > cap {
        return Err(MediaError::TooLarge {
            size: data.len() as u64,
            cap,
        });
    }
    Ok(data)
}

/// CDN coordinates for one indexed media row (M-C1 retry path): rebuilds
/// the [`UploadedMedia`] a fresh upload would have returned, from the
/// stored columns. `None` when any coordinate is missing (the row cannot
/// be re-sent without re-uploading the bytes). The `url` stays empty:
/// sends address the CDN copy by `direct_path`.
pub fn uploaded_from_media_row(row: &MediaRow) -> Option<UploadedMedia> {
    Some(UploadedMedia {
        url: String::new(),
        direct_path: row.direct_path.clone()?,
        media_key: row.media_key.clone()?.try_into().ok()?,
        file_sha256: row.sha256.clone()?.try_into().ok()?,
        file_enc_sha256: row.enc_sha256.clone()?.try_into().ok()?,
        file_length: u64::try_from(row.size).unwrap_or(0),
        jpeg_thumbnail: row.thumb_blob.clone(),
        seconds: row.duration.and_then(|d| u32::try_from(d).ok()),
        ptt: row.mime == "audio/ogg" && row.waveform.is_some(),
        waveform: row.waveform.clone(),
        width: row.width.and_then(|w| u32::try_from(w).ok()),
        height: row.height.and_then(|h| u32::try_from(h).ok()),
    })
}

/// Uploaded CDN coordinates. `Debug` is manual: keys and URLs stay redacted.
#[derive(Clone)]
pub struct UploadedMedia {
    pub url: String,
    pub direct_path: String,
    pub media_key: [u8; 32],
    pub file_sha256: [u8; 32],
    pub file_enc_sha256: [u8; 32],
    pub file_length: u64,
    /// JPEG poster for video sends (T21); `None` until a poster exists.
    pub jpeg_thumbnail: Option<Vec<u8>>,
    /// Voice-note duration in seconds (T21); set by the recorder path.
    pub seconds: Option<u32>,
    /// Push-to-talk flag for audio sends (T21).
    pub ptt: bool,
    /// Waveform64-ish amplitude bytes for voice notes (T21).
    pub waveform: Option<Vec<u8>>,
    /// Pixel dimensions for video/PTV sends (W6/T34); `None` when the
    /// capture path did not report them.
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl std::fmt::Debug for UploadedMedia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadedMedia")
            .field("direct_path", &"<redacted>")
            .field("media_key", &"<redacted>")
            .field("file_sha256", &self.file_sha256)
            .field("file_enc_sha256", &self.file_enc_sha256)
            .field("file_length", &self.file_length)
            .finish()
    }
}

/// Transfer failures. Never carries keys, URLs, phone numbers or contents —
/// only ids and sizes, safe to log and to surface in `DomainEvent::Error`.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaError {
    /// The CDN/transport failed (message carries no secrets).
    Transport(String),
    /// The CDN copy expired (or the index has no CDN columns): the caller
    /// must ask the phone for a reupload before retrying.
    Expired,
    /// No store row for this media id.
    MissingRow,
    /// Store kind with no CDN media type.
    UnsupportedKind(String),
    /// The plaintext is bigger than the applicable cap.
    TooLarge { size: u64, cap: u64 },
    /// Encrypted-cache write/read failure.
    Cache(String),
    /// The user cancelled the transfer (T23).
    Cancelled,
}

impl MediaError {
    /// Bridge/result code: transport, cache and expiry problems are link
    /// problems; malformed commands are internal.
    pub fn error_code(&self) -> ErrorCode {
        match self {
            MediaError::Transport(_)
            | MediaError::Cache(_)
            | MediaError::Expired
            | MediaError::Cancelled => ErrorCode::Link,
            MediaError::MissingRow
            | MediaError::UnsupportedKind(_)
            | MediaError::TooLarge { .. } => ErrorCode::Internal,
        }
    }
}

/// Narrow transport behind the flows: faked in tests, the live `Client`
/// in production (via `LinkDriver`, bridged below).
#[async_trait]
pub trait MediaTransport: Send + Sync {
    /// Download and decrypt `params` into plaintext bytes.
    async fn download(
        &self,
        params: &DownloadParams,
        limits: DownloadLimits,
    ) -> Result<Vec<u8>, MediaError>;
    /// Encrypt and upload plaintext `data`; returns the CDN coordinates.
    async fn upload(
        &self,
        data: Vec<u8>,
        media_type: MediaType,
    ) -> Result<UploadedMedia, MediaError>;
    /// Download with byte-counted progress (T23, spike S3): transports
    /// that stream report intermediates; the whole-buffer default
    /// reports only completion — never a fake 0→100 ramp. `false` from
    /// `progress` or a set `cancel` aborts with [`MediaError::Cancelled`]
    /// and no bytes are published.
    async fn download_with_progress(
        &self,
        params: &DownloadParams,
        limits: DownloadLimits,
        progress: &ProgressFn,
        cancel: &TransferCancel,
    ) -> Result<Vec<u8>, MediaError> {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        let bytes = self.download(params, limits).await?;
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        progress(bytes.len() as u64, bytes.len() as u64);
        Ok(bytes)
    }
    /// Upload with byte-counted progress (T23): same honesty rule as
    /// [`Self::download_with_progress`] — streaming transports count
    /// reader bytes, the one-shot default reports completion only.
    async fn upload_with_progress(
        &self,
        data: Vec<u8>,
        media_type: MediaType,
        progress: &ProgressFn,
        cancel: &TransferCancel,
    ) -> Result<UploadedMedia, MediaError> {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        let total = data.len() as u64;
        let up = self.upload(data, media_type).await?;
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        progress(total, total);
        Ok(up)
    }
    /// Ask the phone to re-host an expired object (`Client::media_reupload`):
    /// the fresh `direct_path`, or `None` when the phone reports it gone.
    async fn reupload_path(
        &self,
        chat: &str,
        msg_id: &str,
        sender: Option<String>,
        from_me: bool,
        media_key: [u8; 32],
    ) -> Result<Option<String>, MediaError>;
}

/// Build validated CDN params from a stored index row. `reuploaded` selects
/// the `DownloadParams::reupload` shape (no ciphertext-hash check: a phone
/// reupload mints different ciphertext); otherwise the `encrypted` shape.
/// `None` when the row lacks CDN columns (never indexed with them, or the
/// copy expired and no reupload landed yet).
pub fn build_download_params(
    row: &MediaRow,
    kind: &str,
    reuploaded: bool,
) -> Option<DownloadParams> {
    let media_type = media_type_for_kind(kind)?;
    let direct_path = row.direct_path.clone()?;
    let media_key = row.media_key.clone()?;
    let sha256 = row.sha256.clone()?;
    let size = u64::try_from(row.size).unwrap_or(0);
    if reuploaded {
        DownloadParams::reupload(direct_path, &media_key, &sha256, size, media_type).ok()
    } else {
        let enc_sha256 = row.enc_sha256.clone()?;
        DownloadParams::encrypted(
            direct_path,
            &media_key,
            &sha256,
            &enc_sha256,
            size,
            media_type,
        )
        .ok()
    }
}

/// Timeline message carrying `media_id`: the address a reupload request
/// needs, plus the authoritative kind. `None` when no row references it.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaMessage {
    pub chat: String,
    pub msg_id: String,
    pub sender: String,
    pub from_me: bool,
    pub kind: String,
}

pub fn find_message_for_media(conn: &Connection, media_id: &str) -> Option<MediaMessage> {
    conn.query_row(
        "SELECT chat, id, sender, from_me, kind FROM messages WHERE media_id = ?1 LIMIT 1",
        [media_id],
        |r| {
            Ok(MediaMessage {
                chat: r.get(0)?,
                msg_id: r.get(1)?,
                sender: r.get(2)?,
                from_me: r.get(3)?,
                kind: r.get(4)?,
            })
        },
    )
    .ok()
}

/// Authoritative kind for `media_id`: the timeline row's kind, else the
/// MIME fallback. Takes the already-locked connection (never locks: see
/// the module locking rule).
fn message_kind(conn: &Connection, media_id: &str) -> Option<String> {
    find_message_for_media(conn, media_id).map(|m| m.kind)
}

/// Fraction of `received`/`total` as an integer percent (`-1` when unknown).
pub fn progress_percent(received: u64, total: u64) -> i64 {
    if total == 0 {
        return -1;
    }
    (received as u128 * 100 / total as u128).min(100) as i64
}

/// Download `media_id` into the encrypted cache, asking the phone for a
/// reupload when the CDN copy expired. Idempotent: a `cached` row whose file
/// still decrypts is returned untouched (no bytes move, one `MediaReady`
/// still fires so models converge).
///
/// Emits `MediaProgress{0,total}` at start, `MediaProgress{n,total}` per
/// completed fetch, then `MediaReady` — or a single `Error{Link}` naming
/// only the media id on failure (the row moves to `failed`).
pub async fn ensure_cached(
    link: &Arc<dyn MediaTransport>,
    db: &SharedDb,
    dir: &Path,
    file_key: &[u8; 32],
    media_id: &str,
    sink: &Arc<dyn EventSink>,
) -> Result<MediaRow, MediaError> {
    ensure_cached_with_cancel(
        link,
        db,
        dir,
        file_key,
        media_id,
        sink,
        &TransferCancel::new(),
    )
    .await
}

/// [`ensure_cached`] with a cancel token (T23). Progress is byte-counted
/// by the transport (spike S3); a set token aborts with
/// [`MediaError::Cancelled`] and nothing is published to the cache.
#[allow(clippy::too_many_arguments)]
pub async fn ensure_cached_with_cancel(
    link: &Arc<dyn MediaTransport>,
    db: &SharedDb,
    dir: &Path,
    file_key: &[u8; 32],
    media_id: &str,
    sink: &Arc<dyn EventSink>,
    cancel: &TransferCancel,
) -> Result<MediaRow, MediaError> {
    let (row, kind) = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        let row = get_media(&conn, media_id).ok_or(MediaError::MissingRow)?;
        let kind =
            message_kind(&conn, media_id).unwrap_or_else(|| kind_for_mime(&row.mime).to_string());
        (row, kind)
    };
    // Fast path: indexed as cached and the file still decrypts.
    if row.state == "cached"
        && crate::store::media::load_media_file(dir, file_key, media_id).is_ok()
    {
        emit_ready(sink, media_id);
        return Ok(row);
    }
    // Caps: auto kinds get the auto cap, everything else the on-demand cap.
    let cap = if AUTO_DOWNLOAD_KINDS.contains(&kind.as_str()) {
        AUTO_DOWNLOAD_MAX_BYTES
    } else {
        ON_DEMAND_MAX_BYTES
    };
    let size = u64::try_from(row.size).unwrap_or(0);
    if size > cap {
        mark_failed(db, sink, media_id);
        return Err(MediaError::TooLarge { size, cap });
    }
    if cancel.is_cancelled() {
        mark_failed(db, sink, media_id);
        return Err(MediaError::Cancelled);
    }
    update_media_state_locked(db, media_id, "downloading");
    let progress = make_progress(sink.clone(), media_id, size, cancel.clone());
    // First attempt with the indexed CDN columns. Any download failure
    // (except cancel) reads as expiry (a gone copy and a down network
    // both need the reupload leg to distinguish them); missing columns
    // skip straight to it.
    let first = match build_download_params(&row, &kind, false) {
        Some(p) => Some(
            link.download_with_progress(&p, DownloadLimits::new(cap, cap), &progress, cancel)
                .await,
        ),
        None => None,
    };
    let bytes = match first {
        Some(Ok(b)) => b,
        Some(Err(MediaError::Cancelled)) => {
            mark_failed(db, sink, media_id);
            return Err(MediaError::Cancelled);
        }
        _ => reupload_and_fetch(link, db, media_id, &row, cap, sink, &progress, cancel).await?,
    };
    if cancel.is_cancelled() {
        mark_failed(db, sink, media_id);
        return Err(MediaError::Cancelled);
    }
    finish_cached(db, dir, file_key, &row, &bytes, sink)
}

/// Progress closure forwarding byte counts to `MediaProgress` deltas
/// (T23): a transport `total` of 0 falls back to the declared size, and
/// stays 0 (indeterminate, percent -1) when neither is known. A set
/// cancel token makes the closure refuse further progress.
fn make_progress(
    sink: Arc<dyn EventSink>,
    media_id: &str,
    declared_total: u64,
    cancel: TransferCancel,
) -> ProgressFn {
    let media_id = media_id.to_string();
    Arc::new(move |received: u64, total: u64| {
        if cancel.is_cancelled() {
            return false;
        }
        let total = if total > 0 { total } else { declared_total };
        emit_progress(&sink, &media_id, received, total);
        true
    })
}

/// Reupload leg of [`ensure_cached`]: find the referencing message, ask the
/// phone to re-host, refresh the index CDN columns, and fetch with the
/// `reupload` params shape. `Err(Expired)` (row → `expired`) when no message
/// references the media or the phone reports it gone; transport failures
/// mark the row `failed` and surface the original error.
#[allow(clippy::too_many_arguments)]
async fn reupload_and_fetch(
    link: &Arc<dyn MediaTransport>,
    db: &SharedDb,
    media_id: &str,
    row: &MediaRow,
    cap: u64,
    sink: &Arc<dyn EventSink>,
    progress: &ProgressFn,
    cancel: &TransferCancel,
) -> Result<Vec<u8>, MediaError> {
    let media_key: [u8; 32] = row
        .media_key
        .clone()
        .and_then(|k| <[u8; 32]>::try_from(k).ok())
        .ok_or_else(|| {
            mark_expired(db, sink, media_id);
            MediaError::Expired
        })?;
    let msg = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        find_message_for_media(&conn, media_id)
    }
    .ok_or_else(|| {
        mark_expired(db, sink, media_id);
        MediaError::Expired
    })?;
    let fresh = link
        .reupload_path(
            &msg.chat,
            &msg.msg_id,
            Some(msg.sender),
            msg.from_me,
            media_key,
        )
        .await;
    let fresh = match fresh {
        Ok(f) => f,
        Err(e) => {
            mark_failed(db, sink, media_id);
            return Err(e);
        }
    };
    let fresh = fresh.ok_or_else(|| {
        mark_expired(db, sink, media_id);
        MediaError::Expired
    })?;
    let params = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        update_media_cdn(
            &conn,
            media_id,
            &fresh,
            &media_key,
            row.sha256.clone().unwrap_or_default().as_slice(),
            row.enc_sha256.clone().unwrap_or_default().as_slice(),
            row.size,
        );
        let row = get_media(&conn, media_id).ok_or(MediaError::Expired)?;
        let kind =
            message_kind(&conn, media_id).unwrap_or_else(|| kind_for_mime(&row.mime).to_string());
        build_download_params(&row, &kind, true).ok_or(MediaError::Expired)?
    };
    link.download_with_progress(&params, DownloadLimits::new(cap, cap), progress, cancel)
        .await
        .inspect_err(|_| mark_failed(db, sink, media_id))
}

/// Encrypt `bytes` under the account key, index the row as `cached` with a
/// thumbnail for image-likes, and emit `MediaReady`.
fn finish_cached(
    db: &SharedDb,
    dir: &Path,
    file_key: &[u8; 32],
    row: &MediaRow,
    bytes: &[u8],
    sink: &Arc<dyn EventSink>,
) -> Result<MediaRow, MediaError> {
    let path = write_media_file(dir, file_key, &row.id, bytes)
        .inspect_err(|_| mark_failed(db, sink, &row.id))
        .map_err(|e| MediaError::Cache(e.to_string()))?;
    {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        mark_media_cached(
            &conn,
            &row.id,
            &path.to_string_lossy(),
            bytes.len() as i64,
            make_thumb(&row.mime, bytes),
        );
        get_media(&conn, &row.id).ok_or(MediaError::MissingRow)
    }
    .inspect(|_| emit_ready(sink, &row.id))
}

/// Upload plaintext `data` for sending (images/videos/documents): encrypts to
/// the CDN, indexes the row (content-addressed by the returned plaintext
/// SHA-256, the same id scheme `translate` uses) with a local encrypted copy
/// + thumbnail, then emits completion progress and `MediaReady`. Uploads are
///   one-shot in the crate API, so there is a single progress event.
#[allow(clippy::too_many_arguments)]
pub async fn upload_new_with_cancel(
    link: &Arc<dyn MediaTransport>,
    db: &SharedDb,
    dir: &Path,
    file_key: &[u8; 32],
    data: Vec<u8>,
    mime: &str,
    kind: &str,
    sink: &Arc<dyn EventSink>,
    cancel: &TransferCancel,
) -> Result<MediaRow, MediaError> {
    upload_new_inner(link, db, dir, file_key, data, mime, kind, sink, cancel).await
}

#[allow(clippy::too_many_arguments)]
pub async fn upload_new(
    link: &Arc<dyn MediaTransport>,
    db: &SharedDb,
    dir: &Path,
    file_key: &[u8; 32],
    data: Vec<u8>,
    mime: &str,
    kind: &str,
    sink: &Arc<dyn EventSink>,
) -> Result<MediaRow, MediaError> {
    upload_new_inner(
        link,
        db,
        dir,
        file_key,
        data,
        mime,
        kind,
        sink,
        &TransferCancel::new(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn upload_new_inner(
    link: &Arc<dyn MediaTransport>,
    db: &SharedDb,
    dir: &Path,
    file_key: &[u8; 32],
    data: Vec<u8>,
    mime: &str,
    kind: &str,
    sink: &Arc<dyn EventSink>,
    cancel: &TransferCancel,
) -> Result<MediaRow, MediaError> {
    let media_type =
        media_type_for_kind(kind).ok_or_else(|| MediaError::UnsupportedKind(kind.into()))?;
    let total = data.len() as u64;
    let thumb = make_thumb(mime, &data);
    // M-I7 (F5a): write the encrypted local copy under a provisional id
    // first, then move the plaintext into the upload exactly once (no
    // clone). The upload result names the content-addressed id, so the
    // provisional file renames onto it; a failed upload removes it.
    let mut prov = [0u8; 16];
    getrandom::fill(&mut prov).map_err(|_| MediaError::Cache("random source".into()))?;
    let prov_id = format!("pending-{}", hex_bytes(&prov));
    let prov_path = write_media_file(dir, file_key, &prov_id, &data)
        .map_err(|e| MediaError::Cache(e.to_string()))?;
    // T23: byte-counted upload progress under the provisional id (the
    // content-addressed id only exists once the upload returns); the
    // completion event below still keys on the real id.
    let progress = make_progress(sink.clone(), &prov_id, total, cancel.clone());
    let up = match link
        .upload_with_progress(data, media_type, &progress, cancel)
        .await
    {
        Ok(u) => u,
        Err(e) => {
            let _ = std::fs::remove_file(&prov_path);
            mark_failed(db, sink, &format!("upload-{kind}"));
            return Err(e);
        }
    };
    let media_id = hex_bytes(&up.file_sha256);
    let path = crate::store::media::media_path(dir, &media_id)
        .map_err(|e| MediaError::Cache(e.to_string()))?;
    std::fs::rename(&prov_path, &path).map_err(|e| MediaError::Cache(e.to_string()))?;
    let row = MediaRow {
        id: media_id.clone(),
        mime: mime.to_string(),
        size: total as i64,
        sha256: Some(up.file_sha256.to_vec()),
        enc_sha256: Some(up.file_enc_sha256.to_vec()),
        direct_path: Some(up.direct_path),
        media_key: Some(up.media_key.to_vec()),
        local_path: Some(path.to_string_lossy().into_owned()),
        thumb_blob: thumb,
        state: "cached".to_string(),
        ..MediaRow::default()
    };
    {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        // Complete fresh row: nothing to preserve, plain insert.
        insert_media(&conn, &row);
    }
    emit_progress(sink, &media_id, total, total.max(1));
    emit_ready(sink, &media_id);
    Ok(row)
}

fn emit_progress(sink: &Arc<dyn EventSink>, media_id: &str, received: u64, total: u64) {
    sink.emit(DomainEvent::Delta(ModelDelta::MediaProgress {
        media_id: media_id.to_string(),
        received,
        total,
    }));
}

fn emit_ready(sink: &Arc<dyn EventSink>, media_id: &str) {
    sink.emit(DomainEvent::Delta(ModelDelta::MediaReady {
        media_id: media_id.to_string(),
    }));
}

fn update_media_state_locked(db: &SharedDb, media_id: &str, state: &str) {
    let conn = db.lock().unwrap_or_else(|e| e.into_inner());
    update_media_state(&conn, media_id, state);
}

/// Terminal product failure: row → `failed` plus one `Error{Link}` naming
/// only the media id (never keys, URLs or contents).
fn mark_failed(db: &SharedDb, sink: &Arc<dyn EventSink>, media_id: &str) {
    update_media_state_locked(db, media_id, "failed");
    sink.emit(DomainEvent::Error {
        code: ErrorCode::Link,
        message: format!("media transfer failed for {media_id}"),
    });
}

/// The phone reports the object gone: row → `expired` so a later message
/// (or a new upload) can revive it. Still an `Error{Link}` so the UI clears
/// its spinner.
fn mark_expired(db: &SharedDb, sink: &Arc<dyn EventSink>, media_id: &str) {
    update_media_state_locked(db, media_id, "expired");
    sink.emit(DomainEvent::Error {
        code: ErrorCode::Link,
        message: format!("media expired for {media_id}"),
    });
}

fn make_thumb(mime: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    // T21: images thumb from their own pixels; videos get a poster attempt
    // from the same decoder (a real first-frame grab needs a video decoder
    // the crate does not ship — decode failure honestly yields `None`).
    if mime.starts_with("image/") || mime.starts_with("video/") {
        crate::store::media::make_thumbnail_jpeg(bytes)
    } else {
        None
    }
}

fn hex_bytes(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0xf) as usize] as char);
    }
    out
}

/// Bridge: the actor's [`super::actor::LinkDriver`] as a [`MediaTransport`].
/// `LinkDriver` defaults keep fakes offline-capable; the live link
/// (`session.rs`) implements the three media methods over the crate client.
pub struct LinkTransport {
    link: Arc<dyn super::actor::LinkDriver>,
}

impl LinkTransport {
    pub fn new(link: Arc<dyn super::actor::LinkDriver>) -> Self {
        Self { link }
    }
}

#[async_trait]
impl MediaTransport for LinkTransport {
    async fn download(
        &self,
        params: &DownloadParams,
        limits: DownloadLimits,
    ) -> Result<Vec<u8>, MediaError> {
        self.link
            .download_media(params, limits)
            .await
            .map_err(MediaError::Transport)
    }

    async fn upload(
        &self,
        data: Vec<u8>,
        media_type: MediaType,
    ) -> Result<UploadedMedia, MediaError> {
        self.link
            .upload_media(data, media_type)
            .await
            .map_err(MediaError::Transport)
    }

    async fn download_with_progress(
        &self,
        params: &DownloadParams,
        limits: DownloadLimits,
        progress: &ProgressFn,
        cancel: &TransferCancel,
    ) -> Result<Vec<u8>, MediaError> {
        self.link
            .download_media_progress(params, limits, progress, cancel)
            .await
            .map_err(|e| {
                if e == CANCELLED_MSG {
                    MediaError::Cancelled
                } else {
                    MediaError::Transport(e)
                }
            })
    }

    async fn upload_with_progress(
        &self,
        data: Vec<u8>,
        media_type: MediaType,
        progress: &ProgressFn,
        cancel: &TransferCancel,
    ) -> Result<UploadedMedia, MediaError> {
        self.link
            .upload_media_progress(data, media_type, progress, cancel)
            .await
            .map_err(|e| {
                if e == CANCELLED_MSG {
                    MediaError::Cancelled
                } else {
                    MediaError::Transport(e)
                }
            })
    }

    async fn reupload_path(
        &self,
        chat: &str,
        msg_id: &str,
        sender: Option<String>,
        from_me: bool,
        media_key: [u8; 32],
    ) -> Result<Option<String>, MediaError> {
        self.link
            .reupload_media_path(
                chat.to_string(),
                msg_id.to_string(),
                sender,
                from_me,
                media_key,
            )
            .await
            .map_err(MediaError::Transport)
    }
}

/// Bridge the other way: any [`MediaTransport`] as an `Arc` the flows take.
pub fn transport_of(link: Arc<dyn super::actor::LinkDriver>) -> Arc<dyn MediaTransport> {
    Arc::new(LinkTransport::new(link))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEDIA_KEY: [u8; 32] = [0x5a; 32];

    #[derive(Default)]
    struct RecordingSink(Mutex<Vec<DomainEvent>>);

    impl EventSink for RecordingSink {
        fn emit(&self, ev: DomainEvent) -> bool {
            self.0.lock().unwrap().push(ev);
            true
        }
    }

    impl RecordingSink {
        fn progress(&self) -> Vec<(String, u64, u64)> {
            self.0
                .lock()
                .unwrap()
                .iter()
                .filter_map(|e| match e {
                    DomainEvent::Delta(ModelDelta::MediaProgress {
                        media_id,
                        received,
                        total,
                    }) => Some((media_id.clone(), *received, *total)),
                    _ => None,
                })
                .collect()
        }

        fn readies(&self) -> Vec<String> {
            self.0
                .lock()
                .unwrap()
                .iter()
                .filter_map(|e| match e {
                    DomainEvent::Delta(ModelDelta::MediaReady { media_id }) => {
                        Some(media_id.clone())
                    }
                    _ => None,
                })
                .collect()
        }
    }

    /// Fake CDN: fails downloads until the reupload leg runs (expired copy),
    /// then serves `bytes` at the fresh path.
    struct FakeTransport {
        bytes: Vec<u8>,
        expired: Mutex<bool>,
        reupload_to: Option<String>,
        uploaded: Mutex<Option<UploadedMedia>>,
        chunked: bool,
    }

    impl FakeTransport {
        fn serving(bytes: Vec<u8>) -> Self {
            Self {
                bytes,
                expired: Mutex::new(false),
                reupload_to: None,
                uploaded: Mutex::new(None),
                chunked: false,
            }
        }

        fn expired_then(bytes: Vec<u8>, reupload_to: Option<String>) -> Self {
            Self {
                bytes,
                expired: Mutex::new(true),
                reupload_to,
                uploaded: Mutex::new(None),
                chunked: false,
            }
        }
    }

    #[async_trait]
    impl MediaTransport for FakeTransport {
        async fn download(
            &self,
            _params: &DownloadParams,
            _limits: DownloadLimits,
        ) -> Result<Vec<u8>, MediaError> {
            if *self.expired.lock().unwrap() {
                return Err(MediaError::Expired);
            }
            Ok(self.bytes.clone())
        }

        async fn download_with_progress(
            &self,
            params: &DownloadParams,
            limits: DownloadLimits,
            progress: &ProgressFn,
            cancel: &TransferCancel,
        ) -> Result<Vec<u8>, MediaError> {
            if !self.chunked {
                return self.download(params, limits).await;
            }
            if *self.expired.lock().unwrap() {
                return Err(MediaError::Expired);
            }
            let total = self.bytes.len() as u64;
            for quarter in 1..=4u64 {
                if cancel.is_cancelled() {
                    return Err(MediaError::Cancelled);
                }
                if !progress(total * quarter / 4, total) {
                    return Err(MediaError::Cancelled);
                }
            }
            Ok(self.bytes.clone())
        }

        async fn upload(
            &self,
            data: Vec<u8>,
            _media_type: MediaType,
        ) -> Result<UploadedMedia, MediaError> {
            let guard = self.uploaded.lock().unwrap();
            guard
                .clone()
                .map(|mut r| {
                    r.file_length = data.len() as u64;
                    r
                })
                .ok_or(MediaError::Transport("no upload programmed".into()))
        }

        async fn reupload_path(
            &self,
            _chat: &str,
            _msg_id: &str,
            _sender: Option<String>,
            _from_me: bool,
            _media_key: [u8; 32],
        ) -> Result<Option<String>, MediaError> {
            *self.expired.lock().unwrap() = false;
            Ok(self.reupload_to.clone())
        }
    }

    fn jpeg_bytes() -> Vec<u8> {
        let img = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut buf = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90)
            .encode_image(&image::DynamicImage::ImageRgb8(img))
            .unwrap();
        buf
    }

    fn harness() -> (
        tempfile::TempDir,
        SharedDb,
        std::path::PathBuf,
        Arc<RecordingSink>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let conn = crate::store::open_p1(&dir.path().join("app.db"), key).unwrap();
        let media_dir = dir.path().join("media");
        (
            dir,
            Arc::new(Mutex::new(conn)),
            media_dir,
            Arc::new(RecordingSink::default()),
        )
    }

    fn index_row(conn: &Connection, id: &str, mime: &str, size: i64, state: &str) {
        insert_media(
            conn,
            &MediaRow {
                id: id.into(),
                mime: mime.into(),
                size,
                sha256: Some(vec![1u8; 32]),
                enc_sha256: Some(vec![2u8; 32]),
                direct_path: Some("/enc/file".into()),
                media_key: Some(MEDIA_KEY.to_vec()),
                state: state.into(),
                ..MediaRow::default()
            },
        );
    }

    fn reference(conn: &Connection, media_id: &str) {
        conn.execute("INSERT INTO chats(jid) VALUES ('c@s.whatsapp.net')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO messages(chat, id, sender, from_me, kind, media_id) VALUES
             ('c@s.whatsapp.net', 'M1', 'c@s.whatsapp.net', 0, 'image', ?1)",
            [media_id],
        )
        .unwrap();
    }

    fn esink(sink: &Arc<RecordingSink>) -> Arc<dyn EventSink> {
        sink.clone()
    }

    #[test]
    fn policy_maps_kinds_and_caps() {
        assert_eq!(media_type_for_kind("image"), Some(MediaType::Image));
        assert_eq!(media_type_for_kind("video"), Some(MediaType::Video));
        assert_eq!(media_type_for_kind("audio"), Some(MediaType::Audio));
        assert_eq!(media_type_for_kind("document"), Some(MediaType::Document));
        assert_eq!(media_type_for_kind("sticker"), Some(MediaType::Sticker));
        assert_eq!(media_type_for_kind("text"), None);
        assert_eq!(media_type_for_kind("poll"), None);
        assert_eq!(kind_for_mime("image/jpeg"), "image");
        assert_eq!(kind_for_mime("video/mp4"), "video");
        assert_eq!(kind_for_mime("audio/ogg"), "audio");
        assert_eq!(kind_for_mime("application/pdf"), "document");
        // Auto: images/stickers under the cap; video/audio/documents never.
        assert!(should_auto_download("image", 1024));
        assert!(should_auto_download(
            "sticker",
            AUTO_DOWNLOAD_MAX_BYTES as i64
        ));
        assert!(!should_auto_download(
            "image",
            AUTO_DOWNLOAD_MAX_BYTES as i64 + 1
        ));
        assert!(!should_auto_download("video", 1024));
        assert!(!should_auto_download("audio", 1024));
        assert!(!should_auto_download("document", 1024));
        assert!(!should_auto_download("image", -1));
    }

    /// T23: the auto-download policy reads its setting — never blocks
    /// everything, always admits any kind under the cap, auto keeps the
    /// P2-1 rule; defaults preserve current behaviour.
    #[test]
    fn auto_download_policy_modes() {
        let never = AutoDownloadPolicy {
            mode: AutoDownloadMode::Never,
            max_bytes: AUTO_DOWNLOAD_MAX_BYTES,
        };
        assert!(!should_auto_download_with_policy("image", 1024, &never));
        let always = AutoDownloadPolicy {
            mode: AutoDownloadMode::Always,
            max_bytes: AUTO_DOWNLOAD_MAX_BYTES,
        };
        assert!(should_auto_download_with_policy("video", 1024, &always));
        assert!(!should_auto_download_with_policy(
            "video",
            AUTO_DOWNLOAD_MAX_BYTES as i64 + 1,
            &always
        ));
        let auto = AutoDownloadPolicy::default();
        assert!(should_auto_download_with_policy("image", 1024, &auto));
        assert!(!should_auto_download_with_policy("video", 1024, &auto));
        assert_eq!(
            should_auto_download("image", 1024),
            should_auto_download_with_policy("image", 1024, &auto)
        );
    }

    #[test]
    fn auto_download_policy_from_settings() {
        let (_tmp, db, _dir, _sink) = harness();
        let conn = db.lock().unwrap();
        assert_eq!(auto_download_policy(&conn), AutoDownloadPolicy::default());
        conn.execute(
            "INSERT INTO settings_kv(key, value) VALUES ('media.auto_download_mode', 'never')",
            [],
        )
        .unwrap();
        assert_eq!(auto_download_policy(&conn).mode, AutoDownloadMode::Never);
    }

    /// T23: a chunked transport reports real 25/50/75/100 progress.
    #[tokio::test]
    async fn download_chunked_emits_quarter_progress() {
        let (_tmp, db, dir, sink) = harness();
        let plain = jpeg_bytes();
        {
            let conn = db.lock().unwrap();
            index_row(
                &conn,
                "mid-chunk",
                "image/jpeg",
                plain.len() as i64,
                "pending",
            );
            reference(&conn, "mid-chunk");
        }
        let esink = esink(&sink);
        let mut fake = FakeTransport::serving(plain.clone());
        fake.chunked = true;
        let link: Arc<dyn MediaTransport> = Arc::new(fake);
        let row = ensure_cached_with_cancel(
            &link,
            &db,
            &dir,
            &MEDIA_KEY,
            "mid-chunk",
            &esink,
            &TransferCancel::new(),
        )
        .await
        .unwrap();
        assert_eq!(row.state, "cached");
        let prog = sink.progress();
        let received: Vec<u64> = prog.iter().map(|p| p.1).collect();
        let total = plain.len() as u64;
        assert_eq!(
            received,
            vec![total / 4, total / 2, total * 3 / 4, total],
            "{prog:?}"
        );
        for p in &prog {
            assert_eq!(progress_percent(p.1, p.2), (p.1 * 100 / p.2) as i64);
        }
    }

    /// T23: cancelling stops the transfer — explicit `Cancelled`, row
    /// not cached, no ready.
    #[tokio::test]
    async fn download_cancel_stops_transfer() {
        let (_tmp, db, dir, sink) = harness();
        let plain = jpeg_bytes();
        {
            let conn = db.lock().unwrap();
            index_row(
                &conn,
                "mid-cancel",
                "image/jpeg",
                plain.len() as i64,
                "pending",
            );
            reference(&conn, "mid-cancel");
        }
        let esink = esink(&sink);
        let mut fake = FakeTransport::serving(plain.clone());
        fake.chunked = true;
        let link: Arc<dyn MediaTransport> = Arc::new(fake);
        let cancel = TransferCancel::new();
        cancel.cancel();
        let err =
            ensure_cached_with_cancel(&link, &db, &dir, &MEDIA_KEY, "mid-cancel", &esink, &cancel)
                .await
                .unwrap_err();
        assert_eq!(err, MediaError::Cancelled);
        assert!(sink.readies().is_empty());
        let conn = db.lock().unwrap();
        assert_ne!(get_media(&conn, "mid-cancel").unwrap().state, "cached");
    }

    #[test]
    fn progress_percent_folds_to_int() {
        assert_eq!(progress_percent(0, 100), 0);
        assert_eq!(progress_percent(50, 100), 50);
        assert_eq!(progress_percent(100, 100), 100);
        assert_eq!(progress_percent(7, 0), -1);
    }

    #[tokio::test]
    async fn download_caches_bytes_and_emits_progress_then_ready() {
        let (_tmp, db, dir, sink) = harness();
        let plain = jpeg_bytes();
        {
            let conn = db.lock().unwrap();
            index_row(&conn, "mid-dl", "image/jpeg", plain.len() as i64, "pending");
            reference(&conn, "mid-dl");
        }
        let esink = esink(&sink);
        let mut fake = FakeTransport::serving(plain.clone());
        fake.chunked = true;
        let link: Arc<dyn MediaTransport> = Arc::new(fake);
        let row = ensure_cached(&link, &db, &dir, &MEDIA_KEY, "mid-dl", &esink)
            .await
            .unwrap();
        assert_eq!(row.state, "cached");
        assert!(row.local_path.is_some_and(|p| !p.is_empty()));
        assert!(row.thumb_blob.is_some_and(|t| !t.is_empty()));
        // The bytes round-trip through the encrypted cache.
        let back = crate::store::media::load_media_file(&dir, &MEDIA_KEY, "mid-dl").unwrap();
        assert_eq!(back, plain);
        // Progress ends at n (intermediates depend on the transport),
        // then exactly one ready.
        let prog = sink.progress();
        assert!(!prog.is_empty(), "{prog:?}");
        assert_eq!(prog.last().unwrap().1, plain.len() as u64);
        assert_eq!(sink.readies(), vec!["mid-dl".to_string()]);
    }

    #[tokio::test]
    async fn cached_row_short_circuits_without_bytes_moving() {
        let (_tmp, db, dir, sink) = harness();
        let plain = jpeg_bytes();
        {
            let conn = db.lock().unwrap();
            index_row(
                &conn,
                "mid-hit",
                "image/jpeg",
                plain.len() as i64,
                "pending",
            );
            reference(&conn, "mid-hit");
        }
        let esink = esink(&sink);
        let link: Arc<dyn MediaTransport> = Arc::new(FakeTransport::serving(plain.clone()));
        ensure_cached(&link, &db, &dir, &MEDIA_KEY, "mid-hit", &esink)
            .await
            .unwrap();
        let before = sink.progress().len();
        let row = ensure_cached(&link, &db, &dir, &MEDIA_KEY, "mid-hit", &esink)
            .await
            .unwrap();
        assert_eq!(row.state, "cached");
        // No new progress events: the second call moved no bytes…
        assert_eq!(sink.progress().len(), before);
        // …but models still converge through a repeated ready.
        assert_eq!(
            sink.readies(),
            vec!["mid-hit".to_string(), "mid-hit".to_string()]
        );
    }

    #[tokio::test]
    async fn redownload_after_expiry_refreshes_cdn_and_caches() {
        let (_tmp, db, dir, sink) = harness();
        let plain = jpeg_bytes();
        {
            let conn = db.lock().unwrap();
            index_row(
                &conn,
                "mid-exp",
                "image/jpeg",
                plain.len() as i64,
                "pending",
            );
            reference(&conn, "mid-exp");
        }
        let esink = esink(&sink);
        // CDN copy gone; the phone re-hosts at a fresh path.
        let link: Arc<dyn MediaTransport> = Arc::new(FakeTransport::expired_then(
            plain.clone(),
            Some("/enc/fresh".into()),
        ));
        let row = ensure_cached(&link, &db, &dir, &MEDIA_KEY, "mid-exp", &esink)
            .await
            .unwrap();
        assert_eq!(row.state, "cached");
        // The index rotated to the reuploaded path for good.
        let conn = db.lock().unwrap();
        let stored = get_media(&conn, "mid-exp").unwrap();
        assert_eq!(stored.direct_path.as_deref(), Some("/enc/fresh"));
        drop(conn);
        // …and the fresh bytes round-trip through the encrypted cache.
        let back = crate::store::media::load_media_file(&dir, &MEDIA_KEY, "mid-exp").unwrap();
        assert_eq!(back, plain);
        assert_eq!(sink.readies(), vec!["mid-exp".to_string()]);
    }

    #[tokio::test]
    async fn expired_without_reupload_marks_expired() {
        let (_tmp, db, dir, sink) = harness();
        {
            let conn = db.lock().unwrap();
            index_row(&conn, "mid-gone", "image/jpeg", 100, "pending");
            reference(&conn, "mid-gone");
        }
        let esink = esink(&sink);
        // Phone reports the object gone: no fresh path.
        let link: Arc<dyn MediaTransport> = Arc::new(FakeTransport::expired_then(Vec::new(), None));
        let err = ensure_cached(&link, &db, &dir, &MEDIA_KEY, "mid-gone", &esink)
            .await
            .unwrap_err();
        assert_eq!(err, MediaError::Expired);
        let conn = db.lock().unwrap();
        assert_eq!(get_media(&conn, "mid-gone").unwrap().state, "expired");
    }

    #[tokio::test]
    async fn upload_indexes_row_with_cdn_and_cache() {
        let (_tmp, db, dir, sink) = harness();
        let data = jpeg_bytes();
        let fake = FakeTransport::serving(Vec::new());
        *fake.uploaded.lock().unwrap() = Some(UploadedMedia {
            url: String::new(),
            direct_path: "/enc/up".into(),
            media_key: MEDIA_KEY,
            file_sha256: [7u8; 32],
            file_enc_sha256: [8u8; 32],
            file_length: data.len() as u64,
            jpeg_thumbnail: None,
            seconds: None,
            ptt: false,
            waveform: None,
            width: None,
            height: None,
        });
        let esink = esink(&sink);
        let link: Arc<dyn MediaTransport> = Arc::new(fake);
        let row = upload_new(
            &link,
            &db,
            &dir,
            &MEDIA_KEY,
            data.clone(),
            "image/jpeg",
            "image",
            &esink,
        )
        .await
        .unwrap();
        // Content-addressed id, CDN columns indexed, bytes cached.
        assert_eq!(row.id, hex_bytes(&[7u8; 32]));
        assert_eq!(row.direct_path.as_deref(), Some("/enc/up"));
        assert_eq!(row.media_key, Some(MEDIA_KEY.to_vec()));
        assert_eq!(row.state, "cached");
        assert!(row.thumb_blob.is_some_and(|t| !t.is_empty()));
        let back = crate::store::media::load_media_file(&dir, &MEDIA_KEY, &row.id).unwrap();
        assert_eq!(back, data);
        assert_eq!(sink.readies(), vec![row.id.clone()]);
    }

    /// M-I7 (F5a): the upload read is stat+capped before any bytes are
    /// pulled in — an over-cap (sparse) file errors `TooLarge` without a
    /// read, a small file reads whole.
    #[tokio::test]
    async fn read_upload_capped_rejects_oversize_before_read() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.webp");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(upload_cap_for_kind("sticker") + 1).unwrap();
        drop(f);
        let err = read_upload_capped(&big, "sticker").await.unwrap_err();
        assert!(
            matches!(err, MediaError::TooLarge { size, cap } if size > cap),
            "{err:?}"
        );
        let small = dir.path().join("small.bin");
        std::fs::write(&small, b"hello").unwrap();
        assert_eq!(read_upload_capped(&small, "image").await.unwrap(), b"hello");
        assert!(upload_cap_for_kind("document") > upload_cap_for_kind("sticker"));
    }

    /// M-I7 (F5a): a failed upload leaves no provisional cache file behind
    /// (the plaintext moved into the upload exactly once — no clone, no
    /// orphan).
    #[tokio::test]
    async fn failed_upload_leaves_no_cache_file() {
        let (dir, db, media_dir, sink) = harness();
        let fake = FakeTransport::serving(vec![1, 2, 3]); // no upload programmed
        let link: Arc<dyn MediaTransport> = Arc::new(fake);
        let esink = esink(&sink);
        let err = upload_new(
            &link,
            &db,
            &media_dir,
            &MEDIA_KEY,
            b"pixels".to_vec(),
            "image/jpeg",
            "image",
            &esink,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, MediaError::Transport(_)), "{err:?}");
        let leftovers = std::fs::read_dir(&media_dir)
            .map(|rd| rd.count())
            .unwrap_or(0);
        assert_eq!(leftovers, 0, "provisional cache file must be cleaned up");
        drop(dir);
    }
}
