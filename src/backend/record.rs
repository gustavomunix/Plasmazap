// SPDX-License-Identifier: GPL-3.0-or-later
//! PTT recording (W6/T33, spike S2 decision D7): QAudioSource-class PCM
//! capture at 16 kHz mono → waveform64 → OGG/Opus, mirroring WN
//! `audio/recorder.rs` `PreparedNote`/`prepare`. The Qt capture binding
//! itself lands with the composer bridge (W14); this module owns the
//! pure prepare/encode/send half the spike proved testable without a
//! microphone.

use std::sync::atomic::{AtomicBool, Ordering};

use whatsapp_rust::voip::audio::WaOpusEncoder;

use crate::backend::media::UploadedMedia;
use crate::backend::send::{SendDeps, SendError, SendLink};

/// Codec rate every voice note is prepared at (WN `TARGET_SAMPLE_RATE`).
pub const TARGET_SAMPLE_RATE: u32 = 16_000;
/// Longest voice note: ten minutes (WN `MAX_RECORDING_SECS`). Capture
/// stops growing past this rather than recording unbounded.
pub const MAX_RECORDING_SECS: usize = 600;
/// Shortest accepted voice note: under one second is a tap, not a note.
pub const MIN_RECORDING_SECS: u32 = 1;
/// Waveform buckets carried beside the bytes (WN `WAVEFORM_SAMPLES`).
pub const WAVEFORM_SAMPLES: usize = 64;
/// PCM frames per Opus packet at 16 kHz (60 ms, the crate's frame).
const OPUS_FRAME_SAMPLES: usize = 960;
/// Ogg Opus granule clock: RFC 7845 counts in 48 kHz units whatever the
/// input rate was, so 16 kHz samples advance the granule by 3 each.
const GRANULE_CLOCK_RATIO: i64 = 3;

/// Why a recording could not become (or stay) a voice note.
#[derive(Debug, Clone, PartialEq)]
pub enum RecordError {
    /// Shorter than [`MIN_RECORDING_SECS`]; nothing was prepared.
    TooShort { duration_secs: u32 },
    /// The user cancelled; the capture is discarded whole.
    Cancelled,
    /// The Opus encoder refused the samples.
    Encode(String),
    /// T49: the captured file is not decodeable PCM16 WAV (the Qt
    /// recorder's output contract for the composer bridge).
    Decode(String),
}

impl std::fmt::Display for RecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecordError::TooShort { duration_secs } => {
                write!(f, "recording too short: {duration_secs}s")
            }
            RecordError::Cancelled => write!(f, "recording cancelled"),
            RecordError::Encode(e) => write!(f, "opus encode failed: {e}"),
            RecordError::Decode(e) => write!(f, "recording decode failed: {e}"),
        }
    }
}

impl std::error::Error for RecordError {}

/// One capture, at the rate the device actually ran. WN `RecordedAudio`.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedAudio {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl RecordedAudio {
    pub fn new(samples: Vec<f32>, sample_rate: u32) -> Self {
        Self {
            samples,
            sample_rate,
        }
    }

    /// Whole seconds at the capture rate.
    pub fn duration_secs(&self) -> u32 {
        if self.sample_rate == 0 {
            0
        } else {
            (self.samples.len() as u64 / u64::from(self.sample_rate)) as u32
        }
    }

    /// Linear-interpolation resample to 16 kHz mono. The S2 capture path
    /// already delivers 16 kHz (QAudioSource resamples in the backend);
    /// this covers devices that ran at their own rate, mirroring WN
    /// `resample_to_16khz` at prepare time.
    pub fn resample_to_16khz(&self) -> Vec<f32> {
        if self.sample_rate == TARGET_SAMPLE_RATE || self.sample_rate == 0 {
            return self.samples.clone();
        }
        let ratio = f64::from(self.sample_rate) / f64::from(TARGET_SAMPLE_RATE);
        let out_len = (self.samples.len() as f64 / ratio) as usize;
        let mut out = Vec::with_capacity(out_len);
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let lo = pos as usize;
            let hi = (lo + 1).min(self.samples.len() - 1);
            let frac = (pos - lo as f64) as f32;
            out.push(self.samples[lo] * (1.0 - frac) + self.samples[hi] * frac);
        }
        out
    }

    /// The pure half of preparing a voice note (WN `RecordedAudio::prepare`):
    /// resample to 16 kHz, cap at the 600 s ceiling, measure waveform64,
    /// refuse under one second.
    pub fn prepare(&self) -> Result<PreparedNote, RecordError> {
        let duration_secs = self.duration_secs();
        if duration_secs < MIN_RECORDING_SECS {
            return Err(RecordError::TooShort { duration_secs });
        }
        let mut samples = self.resample_to_16khz();
        samples.truncate(MAX_RECORDING_SECS * TARGET_SAMPLE_RATE as usize);
        let duration_secs = (samples.len() as u64 / u64::from(TARGET_SAMPLE_RATE)) as u32;
        let waveform = generate_waveform(&samples);
        Ok(PreparedNote {
            samples,
            waveform,
            duration_secs,
        })
    }
}

/// A capture turned into everything a voice note is made of, short of
/// the codec (WN `PreparedNote`). Samples are mono at 16 kHz; the
/// waveform is measured here, after the resample, on what a recipient
/// will actually hear.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedNote {
    pub samples: Vec<f32>,
    pub waveform: Vec<u8>,
    pub duration_secs: u32,
}

/// A voice note already encoded, with everything drawn from it: the
/// waveform travels beside the bytes (WN `EncodedNote`).
#[derive(Debug, Clone, PartialEq)]
pub struct EncodedNote {
    pub bytes: Vec<u8>,
    pub waveform: Vec<u8>,
    pub duration_secs: u32,
}

/// WN `waveform::generate_waveform`: 64 RMS buckets, each bucket getting
/// its proportional slice (at least one sample), normalized to 0..=100.
/// Silence (or empty input) is all zeros.
pub fn generate_waveform(samples: &[f32]) -> Vec<u8> {
    if samples.is_empty() {
        return vec![0u8; WAVEFORM_SAMPLES];
    }
    let len = samples.len();
    let rms_values: Vec<f32> = (0..WAVEFORM_SAMPLES)
        .map(|i| {
            let start = i * len / WAVEFORM_SAMPLES;
            let end = (((i + 1) * len).div_ceil(WAVEFORM_SAMPLES)).clamp(start + 1, len);
            let chunk = &samples[start..end];
            let sum_squares: f32 = chunk.iter().map(|s| s * s).sum();
            (sum_squares / chunk.len() as f32).sqrt()
        })
        .collect();
    let max_rms = rms_values.iter().copied().fold(f32::MIN, f32::max);
    if max_rms < f32::EPSILON {
        return vec![0u8; WAVEFORM_SAMPLES];
    }
    rms_values
        .iter()
        .map(|rms| ((rms / max_rms) * 100.0) as u8)
        .collect()
}

/// Prepare unless cancelled: the cancel check runs before and after the
/// (potentially long) resample, so a cancel during prepare still
/// discards the whole note.
pub fn prepare_or_cancelled(
    recorded: &RecordedAudio,
    cancelled: &AtomicBool,
) -> Result<PreparedNote, RecordError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(RecordError::Cancelled);
    }
    let note = recorded.prepare()?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(RecordError::Cancelled);
    }
    Ok(note)
}

/// Encode a prepared note as an OGG/Opus stream with libopus (through
/// the crate's `WaOpusEncoder`, 16 kHz mono, 24 kbps) and a minimal
/// RFC 7845 mux: OpusHead page, OpusTags page, then 60 ms audio packets
/// with granule positions on the 48 kHz Ogg clock.
pub fn encode_ogg_opus(note: &PreparedNote) -> Result<Vec<u8>, RecordError> {
    let mut encoder = WaOpusEncoder::new().map_err(|e| RecordError::Encode(e.to_string()))?;
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut frame = vec![0i16; OPUS_FRAME_SAMPLES];
    for chunk in note.samples.chunks(OPUS_FRAME_SAMPLES) {
        for (slot, sample) in frame.iter_mut().zip(chunk.iter()) {
            *slot = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
        }
        for slot in frame.iter_mut().skip(chunk.len()) {
            *slot = 0;
        }
        let packet = encoder
            .encode(&frame)
            .map_err(|e| RecordError::Encode(e.to_string()))?;
        packets.push(packet);
    }

    let serial: u32 = 0x5074_5441; // "PTTA", arbitrary stable stream id
    let mut out = Vec::new();
    let mut seq: u32 = 0;
    out.extend(ogg_page(serial, &mut seq, 0, 0x02, &[opus_head_packet()]));
    let tags_eos = packets.is_empty();
    out.extend(ogg_page(
        serial,
        &mut seq,
        0,
        if tags_eos { 0x04 } else { 0x00 },
        &[opus_tags_packet()],
    ));
    let mut granule: i64 = 0;
    let mut i = 0;
    while i < packets.len() {
        // Group packets into ~4 KiB pages; granule counts decoded
        // samples on the 48 kHz clock, advancing per packet in frame.
        let start = i;
        let mut body_len = 0usize;
        while i < packets.len() && body_len < 4096 {
            body_len += packets[i].len();
            granule += OPUS_FRAME_SAMPLES as i64 * GRANULE_CLOCK_RATIO;
            i += 1;
        }
        let flags = if i == packets.len() { 0x04 } else { 0x00 };
        out.extend(ogg_page(
            serial,
            &mut seq,
            granule,
            flags,
            &packets[start..i],
        ));
    }
    Ok(out)
}

/// T49: decode a PCM16 WAV capture (the Qt recorder's output on the
/// composer bridge: mono, device rate) into [`RecordedAudio`].
/// Stereo files downmix to the first channel; anything else (float,
/// 8/24-bit, non-WAV containers) refuses honestly.
pub fn decode_wav_pcm16(bytes: &[u8]) -> Result<RecordedAudio, RecordError> {
    fn u16le(bytes: &[u8], at: usize) -> Option<u16> {
        bytes
            .get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32le(bytes: &[u8], at: usize) -> Option<u32> {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    let err = |msg: &str| RecordError::Decode(msg.to_string());
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(err("not a RIFF/WAVE file"));
    }
    let (mut channels, mut sample_rate, mut data): (u16, u32, Option<&[u8]>) = (0, 0, None);
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32le(bytes, at + 4).unwrap_or(0) as usize;
        let body_at = at + 8;
        let body = bytes
            .get(body_at..body_at.saturating_add(size))
            .ok_or_else(|| err("truncated chunk"))?;
        match id {
            b"fmt " => {
                if u16le(body, 0) != Some(1) || u16le(body, 14) != Some(16) {
                    return Err(err("only PCM16 WAV is supported"));
                }
                channels = u16le(body, 2).unwrap_or(0);
                sample_rate = u32le(body, 4).unwrap_or(0);
            }
            b"data" => data = Some(body),
            _ => {}
        }
        at = body_at + size + (size % 2);
    }
    if channels == 0 || sample_rate == 0 {
        return Err(err("missing fmt chunk"));
    }
    let data = data.ok_or_else(|| err("missing data chunk"))?;
    let frame = channels as usize * 2;
    let mut samples = Vec::with_capacity(data.len() / frame.max(1));
    for chunk in data.chunks_exact(frame) {
        let v = i16::from_le_bytes([chunk[0], chunk[1]]);
        samples.push(f32::from(v) / 32768.0);
    }
    Ok(RecordedAudio {
        samples,
        sample_rate,
    })
}

/// Prepare + encode in one step (WN's desktop route: one piece of work
/// for whichever worker the caller has).
pub fn prepare_and_encode(recorded: &RecordedAudio) -> Result<EncodedNote, RecordError> {
    let note = recorded.prepare()?;
    encode_note(&note)
}

fn encode_note(note: &PreparedNote) -> Result<EncodedNote, RecordError> {
    let bytes = encode_ogg_opus(note)?;
    Ok(EncodedNote {
        bytes,
        waveform: note.waveform.clone(),
        duration_secs: note.duration_secs,
    })
}

fn opus_head_packet() -> Vec<u8> {
    let mut pkt = Vec::with_capacity(19);
    pkt.extend_from_slice(b"OpusHead");
    pkt.push(1); // version
    pkt.push(1); // mono
    pkt.extend_from_slice(&0u16.to_le_bytes()); // preskip
    pkt.extend_from_slice(&TARGET_SAMPLE_RATE.to_le_bytes());
    pkt.extend_from_slice(&0i16.to_le_bytes()); // output gain
    pkt.push(0); // channel mapping family: mono
    pkt
}

fn opus_tags_packet() -> Vec<u8> {
    let mut pkt = Vec::with_capacity(16);
    pkt.extend_from_slice(b"OpusTags");
    pkt.extend_from_slice(&0u32.to_le_bytes()); // vendor length
    pkt.extend_from_slice(&0u32.to_le_bytes()); // user comment count
    pkt
}

/// One Ogg page holding `packets`, CRC computed over the page with the
/// CRC field zeroed (RFC 3533). Packets longer than 255 bytes span
/// segments per the format (a 0-length segment ends an exact multiple).
fn ogg_page(serial: u32, seq: &mut u32, granule: i64, flags: u8, packets: &[Vec<u8>]) -> Vec<u8> {
    let mut segments: Vec<u8> = Vec::new();
    let mut body: Vec<u8> = Vec::new();
    for packet in packets {
        let mut rest = packet.as_slice();
        while rest.len() >= 255 {
            segments.push(255);
            body.extend_from_slice(&rest[..255]);
            rest = &rest[255..];
        }
        segments.push(rest.len() as u8);
        body.extend_from_slice(rest);
    }
    let mut page = Vec::with_capacity(27 + segments.len() + body.len());
    page.extend_from_slice(b"OggS");
    page.push(0); // version
    page.push(flags);
    page.extend_from_slice(&granule.to_le_bytes());
    page.extend_from_slice(&serial.to_le_bytes());
    page.extend_from_slice(&seq.to_le_bytes());
    *seq += 1;
    page.extend_from_slice(&0u32.to_le_bytes()); // CRC placeholder
    page.push(segments.len() as u8);
    page.extend_from_slice(&segments);
    page.extend_from_slice(&body);
    let crc = ogg_crc(&page);
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    page
}

/// Ogg CRC32: MSB-first polynomial 0x04c11db7, init 0, no final XOR.
fn ogg_crc(data: &[u8]) -> u32 {
    let mut crc: u32 = 0;
    for &byte in data {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// The capture half, injected: the production implementation wraps the
/// S2-proved QAudioSource path (16 kHz mono Float, resampled in the
/// backend) in the composer bridge wave (W14). Everything past capture
/// is this module's, identical whoever filled the buffers.
pub trait PcmCapture: Send + Sync {
    fn capture(&self) -> Result<RecordedAudio, RecordError>;
}

/// Capture → prepare (cancel-aware) → encode, discarding whole on cancel.
pub fn record_ptt(
    capture: &dyn PcmCapture,
    cancelled: &AtomicBool,
) -> Result<EncodedNote, RecordError> {
    let recorded = capture.capture()?;
    let note = prepare_or_cancelled(&recorded, cancelled)?;
    encode_note(&note)
}

/// Stamp the note's metadata onto an uploaded object for the audio
/// proto: seconds, ptt flag, waveform64 (T21 fields).
pub fn apply_to_upload(note: &EncodedNote, uploaded: &mut UploadedMedia) {
    uploaded.seconds = Some(note.duration_secs);
    uploaded.ptt = true;
    uploaded.waveform = Some(note.waveform.clone());
    uploaded.file_length = note.bytes.len() as u64;
}

/// Announce `recording` presence for `chat` (Task 19's motor consumer):
/// the peer sees the recording verb while the note is captured.
pub async fn announce_recording(
    link: &dyn SendLink,
    chat: &str,
    recording: bool,
) -> Result<(), SendError> {
    link.set_recording(chat, recording).await
}

/// Send a prepared voice note: consume the already-uploaded object
/// (`send.rs` only consumes the ready file) and send as `audio` with
/// the note's T21 metadata stamped on.
pub async fn send_ptt(
    deps: &SendDeps,
    req_id: u64,
    chat: &str,
    quoted_id: Option<&str>,
    media_id: &str,
    note: &EncodedNote,
    uploaded: &mut UploadedMedia,
) -> Result<(), SendError> {
    apply_to_upload(note, uploaded);
    crate::backend::send::send_media(
        deps,
        req_id,
        chat,
        "audio",
        "audio/ogg",
        None,
        quoted_id,
        false,
        media_id,
        uploaded,
    )
    .await
}

// ---------------------------------------------------------------------------
// PTV (W6/T34, D8 second stage; S2 decision 2): QCamera + QMediaRecorder
// in one QMediaCaptureSession produce a short mp4; the preview surface is
// QML (composer/camera bridge wave). This module owns capture validation
// and the `ptv_message` send, exactly like the PTT half above.
// ---------------------------------------------------------------------------

/// PTV clips are short by design (a circular inset note, not a video
/// file): captures past this are reported capped at the ceiling.
pub const MAX_PTV_SECS: u32 = 60;

/// One camera capture: encoded mp4 bytes plus what the recorder reported.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedVideo {
    pub bytes: Vec<u8>,
    pub duration_secs: u32,
    pub width: u32,
    pub height: u32,
}

/// A PTV ready to send: the mp4 bytes (already encoded by the camera
/// recorder) and the metadata the `ptv_message` proto carries.
#[derive(Debug, Clone, PartialEq)]
pub struct PtvNote {
    pub bytes: Vec<u8>,
    pub duration_secs: u32,
    pub width: u32,
    pub height: u32,
}

/// The camera half, injected: the production implementation drives
/// `QCamera` + `QMediaRecorder` (mp4) in one `QMediaCaptureSession`
/// (S2) behind the composer/camera bridge. Everything past capture —
/// validation, cancel, send — is this module's.
pub trait CameraCapture: Send + Sync {
    fn capture_ptv(&self) -> Result<RecordedVideo, RecordError>;
}

/// Validate one capture into a sendable PTV: empty encodes refuse,
/// under one second refuses (same floor as PTT), over the ceiling is
/// reported capped rather than growing unbounded.
pub fn prepare_ptv(video: RecordedVideo) -> Result<PtvNote, RecordError> {
    if video.bytes.is_empty() {
        return Err(RecordError::Encode("empty camera capture".to_string()));
    }
    if video.duration_secs < MIN_RECORDING_SECS {
        return Err(RecordError::TooShort {
            duration_secs: video.duration_secs,
        });
    }
    Ok(PtvNote {
        duration_secs: video.duration_secs.min(MAX_PTV_SECS),
        bytes: video.bytes,
        width: video.width,
        height: video.height,
    })
}

/// Capture → validate, discarding whole on cancel.
pub fn record_ptv(
    capture: &dyn CameraCapture,
    cancelled: &AtomicBool,
) -> Result<PtvNote, RecordError> {
    let video = capture.capture_ptv()?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(RecordError::Cancelled);
    }
    prepare_ptv(video)
}

/// Stamp the PTV metadata onto an uploaded object: seconds and pixel
/// dimensions for the `ptv_message` proto.
pub fn apply_ptv_to_upload(note: &PtvNote, uploaded: &mut UploadedMedia) {
    uploaded.seconds = Some(note.duration_secs);
    uploaded.width = Some(note.width);
    uploaded.height = Some(note.height);
    uploaded.file_length = note.bytes.len() as u64;
}

/// Send a prepared PTV as `ptv_message` (never plain video): consume
/// the already-uploaded mp4 through `send_media`'s `ptv` branch.
pub async fn send_ptv(
    deps: &SendDeps,
    req_id: u64,
    chat: &str,
    quoted_id: Option<&str>,
    media_id: &str,
    note: &PtvNote,
    uploaded: &mut UploadedMedia,
) -> Result<(), SendError> {
    apply_ptv_to_upload(note, uploaded);
    crate::backend::send::send_media(
        deps,
        req_id,
        chat,
        "ptv",
        "video/mp4",
        None,
        quoted_id,
        false,
        media_id,
        uploaded,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::media::UploadedMedia;
    use crate::backend::send::build_media_message;
    use std::sync::atomic::AtomicBool;

    fn sine(secs: f32, rate: u32) -> RecordedAudio {
        let n = (secs * rate as f32) as usize;
        let samples = (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin() * 0.5)
            .collect();
        RecordedAudio::new(samples, rate)
    }

    /// T33: prepare resamples to 16k mono, measures waveform64, and
    /// reports whole-second duration from the capture rate.
    #[test]
    fn prepare_waveform64_duration_and_resample() {
        let note = sine(2.0, 48_000).prepare().unwrap();
        assert_eq!(note.samples.len(), 32_000);
        assert_eq!(note.duration_secs, 2);
        assert_eq!(note.waveform.len(), WAVEFORM_SAMPLES);
        assert!(note.waveform.iter().any(|&v| v > 0));
        assert!(note.waveform.iter().all(|&v| v <= 100));
    }

    /// T33: under one second refuses (a tap is not a voice note).
    #[test]
    fn prepare_rejects_under_one_second() {
        let err = sine(0.5, 48_000).prepare().unwrap_err();
        assert!(matches!(err, RecordError::TooShort { .. }), "{err:?}");
        let empty = RecordedAudio::new(Vec::new(), 16_000).prepare();
        assert!(matches!(empty, Err(RecordError::TooShort { .. })));
    }

    /// T33: the 600 s ceiling caps the prepared samples, mirroring the
    /// capture stopping there rather than growing unbounded.
    #[test]
    fn prepare_caps_at_600_seconds() {
        let long = RecordedAudio::new(vec![0.25f32; 601 * 16_000], 16_000);
        let note = long.prepare().unwrap();
        assert_eq!(note.samples.len(), 600 * 16_000);
        assert_eq!(note.duration_secs, 600);
    }

    /// T33/WN waveform: silence is all zeros; empty input still draws 64.
    #[test]
    fn waveform_silence_is_zero() {
        assert_eq!(generate_waveform(&[]), vec![0u8; WAVEFORM_SAMPLES]);
        assert_eq!(
            generate_waveform(&[0.0f32; 1_000]),
            vec![0u8; WAVEFORM_SAMPLES]
        );
    }

    /// T33: encode produces a real OGG/Opus stream (magic + OpusHead)
    /// carrying the measured waveform and duration beside the bytes.
    #[test]
    fn encode_produces_ogg_opus() {
        let encoded = prepare_and_encode(&sine(2.0, 16_000)).unwrap();
        assert!(encoded.bytes.starts_with(b"OggS"), "OggS magic");
        assert!(
            encoded.bytes.windows(8).any(|w| w == b"OpusHead"),
            "OpusHead packet present"
        );
        assert_eq!(encoded.duration_secs, 2);
        assert_eq!(encoded.waveform.len(), WAVEFORM_SAMPLES);
        assert!(encoded.bytes.len() < 16_000, "under the 16 KB/s bar");
    }

    /// T49: PCM16 WAV captures decode to samples at the device rate;
    /// non-WAV input refuses honestly, and a decoded note encodes.
    #[test]
    fn wav_pcm16_decodes_and_encodes() {
        fn wav(samples: &[i16], channels: u16, rate: u32) -> Vec<u8> {
            let data_len = (samples.len() * 2) as u32;
            let mut v = Vec::new();
            v.extend_from_slice(b"RIFF");
            v.extend_from_slice(&(36 + data_len).to_le_bytes());
            v.extend_from_slice(b"WAVEfmt ");
            v.extend_from_slice(&16u32.to_le_bytes());
            v.extend_from_slice(&1u16.to_le_bytes());
            v.extend_from_slice(&channels.to_le_bytes());
            v.extend_from_slice(&rate.to_le_bytes());
            v.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
            v.extend_from_slice(&(channels * 2).to_le_bytes());
            v.extend_from_slice(&16u16.to_le_bytes());
            v.extend_from_slice(b"data");
            v.extend_from_slice(&data_len.to_le_bytes());
            for s in samples {
                v.extend_from_slice(&s.to_le_bytes());
            }
            v
        }
        let mono: Vec<i16> = (0..32_000u32)
            .map(|_| {
                if (0..16_000).contains(&(0 % 16_000)) {
                    8000
                } else {
                    0
                }
            })
            .collect();
        let decoded = decode_wav_pcm16(&wav(&mono, 1, 16_000)).unwrap();
        assert_eq!(decoded.sample_rate, 16_000);
        assert_eq!(decoded.duration_secs(), 2);
        let encoded = prepare_and_encode(&decoded).unwrap();
        assert_eq!(encoded.duration_secs, 2);
        assert_eq!(encoded.waveform.len(), WAVEFORM_SAMPLES);
        // Stereo downmix keeps the first channel's samples.
        let mut stereo = Vec::new();
        for s in &mono[..100] {
            stereo.push(*s);
            stereo.push(0);
        }
        let decoded = decode_wav_pcm16(&wav(&stereo, 2, 16_000)).unwrap();
        assert_eq!(decoded.samples.len(), 100);
        assert!(matches!(
            decode_wav_pcm16(b"not a wav file at all"),
            Err(RecordError::Decode(_))
        ));
    }

    /// T33: a cancelled recording is discarded, never prepared.
    #[test]
    fn cancelled_recording_is_discarded() {
        let cancelled = AtomicBool::new(true);
        let err = prepare_or_cancelled(&sine(2.0, 16_000), &cancelled).unwrap_err();
        assert!(matches!(err, RecordError::Cancelled), "{err:?}");
    }

    /// T33 (Task 21 proto): the prepared note rides the audio proto as
    /// seconds + ptt + waveform64.
    #[test]
    fn prepared_note_rides_audio_proto() {
        let encoded = prepare_and_encode(&sine(3.0, 16_000)).unwrap();
        let mut up = UploadedMedia {
            url: String::new(),
            direct_path: "/1".to_string(),
            media_key: [7u8; 32],
            file_sha256: [1u8; 32],
            file_enc_sha256: [2u8; 32],
            file_length: encoded.bytes.len() as u64,
            jpeg_thumbnail: None,
            seconds: None,
            ptt: false,
            waveform: None,
            width: None,
            height: None,
        };
        apply_to_upload(&encoded, &mut up);
        let msg =
            build_media_message("audio", "audio/ogg", String::new(), None, false, &up).unwrap();
        let audio = msg.audio_message.as_option().expect("audio proto");
        assert_eq!(audio.ptt, Some(true));
        assert_eq!(audio.seconds, Some(3));
        assert_eq!(audio.waveform.as_deref(), Some(encoded.waveform.as_slice()));
        assert_eq!(audio.waveform.as_ref().unwrap().len(), 64);
    }

    /// T34: only after T33 — a prepared PTV sends as `ptv_message`,
    /// never as a plain `video_message` (WN materialize kind split).
    #[test]
    fn ptv_proto_sets_ptv_message_not_video() {
        use crate::backend::media::media_type_for_kind;
        use whatsapp_rust::download::MediaType;
        assert_eq!(media_type_for_kind("ptv"), Some(MediaType::Video));
        let note = PtvNote {
            bytes: vec![0u8; 2048],
            duration_secs: 12,
            width: 720,
            height: 1280,
        };
        let mut up = UploadedMedia {
            url: String::new(),
            direct_path: "/1".to_string(),
            media_key: [7u8; 32],
            file_sha256: [1u8; 32],
            file_enc_sha256: [2u8; 32],
            file_length: note.bytes.len() as u64,
            jpeg_thumbnail: Some(vec![9u8, 8, 7]),
            seconds: None,
            ptt: false,
            waveform: None,
            width: None,
            height: None,
        };
        apply_ptv_to_upload(&note, &mut up);
        let msg = build_media_message("ptv", "video/mp4", String::new(), None, false, &up).unwrap();
        assert!(msg.video_message.as_option().is_none(), "not plain video");
        let ptv = msg.ptv_message.as_option().expect("ptv proto");
        assert_eq!(ptv.mimetype.as_deref(), Some("video/mp4"));
        assert_eq!(ptv.seconds, Some(12));
        assert_eq!(ptv.width, Some(720));
        assert_eq!(ptv.height, Some(1280));
        assert_eq!(ptv.jpeg_thumbnail.as_deref(), Some(&[9u8, 8, 7][..]));
    }

    /// T34: camera prepare refuses empty/short captures and a cancel
    /// discards the clip whole (same capture rules as PTT).
    #[test]
    fn ptv_prepare_rules_and_cancel() {
        let empty = RecordedVideo {
            bytes: Vec::new(),
            duration_secs: 5,
            width: 720,
            height: 1280,
        };
        assert!(matches!(prepare_ptv(empty), Err(RecordError::Encode(_))));
        let short = RecordedVideo {
            bytes: vec![1u8; 64],
            duration_secs: 0,
            width: 720,
            height: 1280,
        };
        assert!(matches!(
            prepare_ptv(short),
            Err(RecordError::TooShort { .. })
        ));
        struct FakeCamera;
        impl CameraCapture for FakeCamera {
            fn capture_ptv(&self) -> Result<RecordedVideo, RecordError> {
                Ok(RecordedVideo {
                    bytes: vec![2u8; 128],
                    duration_secs: 4,
                    width: 720,
                    height: 1280,
                })
            }
        }
        let cancelled = AtomicBool::new(true);
        assert!(matches!(
            record_ptv(&FakeCamera, &cancelled),
            Err(RecordError::Cancelled)
        ));
        let live = AtomicBool::new(false);
        let note = record_ptv(&FakeCamera, &live).unwrap();
        assert_eq!(note.duration_secs, 4);
        assert_eq!(note.bytes.len(), 128);
    }

    /// T34: the PTV ceiling caps over-long captures to a short clip.
    #[test]
    fn ptv_prepare_caps_duration() {
        let long = RecordedVideo {
            bytes: vec![3u8; 128],
            duration_secs: MAX_PTV_SECS + 30,
            width: 720,
            height: 1280,
        };
        let note = prepare_ptv(long).unwrap();
        assert_eq!(note.duration_secs, MAX_PTV_SECS);
    }
}
