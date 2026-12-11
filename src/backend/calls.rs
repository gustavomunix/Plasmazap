// SPDX-License-Identifier: GPL-3.0-or-later
//! VoIP facade (W6/T31) over the pinned crate's `voip` feature (spike S1:
//! `src/client/voip.rs` place/accept/reject/terminate + `src/voip/facade.rs`
//! builders, already enabled in `Cargo.toml`). Signaling is real; the media
//! ports (microphone/speaker PCM, camera H.264) are the app's job per S1 —
//! [`ClientVoipLink`] starts calls on silence ports until the capture bridge
//! (W9+) injects device ports, and says so in its docs rather than faking
//! audio. The registry mirrors WN `session/calls/registry` CallRegistry
//! shape at facade scale: one entry per live call, released on end.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use whatsapp_rust::Jid;
use whatsapp_rust::client::Client;
use whatsapp_rust::wacore::types::call::IncomingCall;

/// Whether a call was offered as voice or video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    Audio,
    Video,
}

impl CallKind {
    pub fn from_video(video: bool) -> Self {
        if video { Self::Video } else { Self::Audio }
    }

    pub fn is_video(self) -> bool {
        matches!(self, Self::Video)
    }
}

/// Where a call is in its life, from this device's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPhase {
    /// We placed it; the peer has not answered yet.
    Outgoing,
    /// An offer is ringing here.
    Incoming,
    /// Connected.
    Active,
}

/// Summary of one live call, held in the facade registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallInfo {
    pub call_id: String,
    pub peer: String,
    pub kind: CallKind,
    pub phase: CallPhase,
    /// Whether this device placed the call. Carried through `Active`
    /// (WN `ActiveCall.is_outgoing`): once connected, direction is gone
    /// from the phase alone, and the conversation log needs it.
    pub outgoing: bool,
    pub group: Option<String>,
    /// Transaction of the roster currently held, when the crate numbered
    /// it (T32: older transactions never replace a newer roster).
    pub transaction_id: Option<u32>,
    /// Current group roster (peer JIDs), empty for 1:1 calls.
    pub roster: Vec<String>,
    /// Unix seconds when the call last entered its current phase
    /// (ringing for `Incoming`/`Outgoing`, connect time for `Active`).
    pub started_at: i64,
    /// T40: microphone muted on this device.
    pub muted: bool,
}

/// What became of an offer handed to [`VoipFacade::on_offer`] (WN
/// `core/calls::Admission`): the call on screen, parked behind it, or
/// refused because both slots were taken. The third outcome obliges the
/// caller to refuse the offer now — it is ringing at somebody with
/// nothing here holding its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// It became the call on screen (or a redelivery of it).
    Ringing,
    /// One call was already up, so it is parked in call-waiting.
    Parked,
    /// A call was up and one already parked. Nothing changed.
    Refused,
}

/// What a finished call is written into the conversation as (WN
/// `system_notice::CallOutcome`). The store row derives from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallOutcome {
    /// Answered, and ran for this many seconds.
    Completed(u32),
    /// Rang out, or was never answered.
    Missed,
    /// Someone hung up on purpose before it connected.
    Declined,
}

impl CallOutcome {
    /// The `calls.outcome` store value.
    pub fn store_outcome(self) -> &'static str {
        match self {
            CallOutcome::Completed(_) => "completed",
            CallOutcome::Missed => "missed",
            CallOutcome::Declined => "declined",
        }
    }

    /// Talking seconds for `Completed`; 0 for the ringing outcomes.
    pub fn duration_secs(self) -> u32 {
        match self {
            CallOutcome::Completed(secs) => secs,
            CallOutcome::Missed | CallOutcome::Declined => 0,
        }
    }

    /// The one outcome worth a badge: an inbound call nobody answered.
    /// Declined-locally and completed calls were both participated in.
    pub fn is_missed_inbound(self, outgoing: bool) -> bool {
        !outgoing && matches!(self, CallOutcome::Missed)
    }
}

/// Optional call powers that stay disabled until their capture spike
/// proves the app-side half (T32: do not fake them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallCapability {
    ScreenShare,
    AddParticipant,
}

/// Whether `cap` can be driven today. Screen-share signaling exists in
/// the crate (S1) but screen capture (PipeWire portal) is app-side and
/// unproved; add-participant needs group admission wiring. Both refuse
/// honestly instead of pretending.
pub fn capability(cap: CallCapability) -> Result<(), CallError> {
    Err(CallError::Unsupported(match cap {
        CallCapability::ScreenShare => {
            "screen share needs screen capture (PipeWire portal); not wired yet"
        }
        CallCapability::AddParticipant => {
            "add-participant needs group-call admission wiring; not wired yet"
        }
    }))
}

/// An incoming offer reduced to what the facade needs before any crate call
/// object exists (tests, and signaling redeliveries). The live path fills
/// this from [`IncomingCall`] via [`VoipFacade::on_offer_call`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferInfo {
    pub call_id: String,
    pub peer: String,
    pub video: bool,
    pub group: Option<String>,
    pub transaction_id: Option<u32>,
    /// Group roster snapshot carried by this offer/redelivery, if any.
    pub roster: Vec<String>,
}

impl OfferInfo {
    pub fn new(call_id: &str, peer: &str, video: bool) -> Self {
        Self {
            call_id: call_id.to_string(),
            peer: peer.to_string(),
            video,
            group: None,
            transaction_id: None,
            roster: Vec::new(),
        }
    }
}

/// Typed lifecycle events emitted by [`VoipFacade`], in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEvent {
    Placed(CallInfo),
    Incoming(CallInfo),
    Accepted(CallInfo),
    Ended(CallInfo),
    Declined(CallInfo),
}

/// Facade failures. Never carries keys or media material — call ids and
/// phases only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// Empty peer string for `place`.
    InvalidPeer,
    /// No live call under this id in the registry.
    UnknownCall(String),
    /// The call exists but is not in the phase the verb needs.
    WrongPhase { call_id: String, phase: CallPhase },
    /// Accept was asked for an offer the live link never received.
    MissingIncoming(String),
    /// The stage already holds a call (`current` is its id); placing a
    /// second one would desync the registry from the link.
    Busy { current: String },
    /// The capability exists in the crate but its app-side half (screen
    /// capture, group admission) is not wired yet. Static reason, safe
    /// to show as the disabled tooltip.
    Unsupported(&'static str),
    /// The underlying link (crate voip) failed.
    Link(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::InvalidPeer => write!(f, "invalid call peer"),
            CallError::UnknownCall(id) => write!(f, "unknown call {id}"),
            CallError::WrongPhase { call_id, phase } => {
                write!(f, "call {call_id} is {phase:?}, not answerable")
            }
            CallError::MissingIncoming(id) => write!(f, "no incoming offer held for {id}"),
            CallError::Busy { current } => write!(f, "call {current} is already up"),
            CallError::Unsupported(reason) => write!(f, "unsupported: {reason}"),
            CallError::Link(e) => write!(f, "voip link error: {e}"),
        }
    }
}

impl std::error::Error for CallError {}

/// Transport behind the facade: faked in tests, [`ClientVoipLink`] live.
///
/// Verified against the pinned crate (S1): `Voip::call` (`client/voip.rs:1219`)
/// builder `.audio(src, sink).start()`, `Voip::accept` (`:1208`),
/// `Voip::reject` (`:1127`), `CallHandle::terminate` (`voip/facade.rs:5195`).
#[async_trait]
pub trait VoipLink: Send + Sync {
    /// Place a 1:1 call; resolves to the crate call id.
    async fn place(&self, peer: &str, video: bool) -> Result<String, CallError>;
    /// Answer a ringing offer held by the link (see `note_incoming`).
    async fn accept(&self, call_id: &str) -> Result<(), CallError>;
    /// Refuse a ringing offer held by the link.
    async fn decline(&self, call_id: &str) -> Result<(), CallError>;
    /// End a live call (peer notified where the crate supports it).
    async fn end(&self, call_id: &str) -> Result<(), CallError>;
    /// Hand a freshly parsed offer to the link so `accept`/`decline` can
    /// drive it. Default: the link keeps no crate call objects (fakes).
    fn note_incoming(&self, _incoming: IncomingCall) {}
    /// T40: mute/unmute the mic. Default: honest unsupported.
    async fn set_muted(&self, _call_id: &str, _muted: bool) -> Result<(), CallError> {
        Err(CallError::Unsupported("mute is not wired on this link"))
    }
}

/// Offline [`VoipLink`]: every verb fails as [`CallError::Link`], so the
/// facade surfaces an explicit error instead of pretending a call exists.
pub struct NoVoipLink;

#[async_trait]
impl VoipLink for NoVoipLink {
    async fn place(&self, _peer: &str, _video: bool) -> Result<String, CallError> {
        Err(CallError::Link("not connected".to_string()))
    }

    async fn accept(&self, _call_id: &str) -> Result<(), CallError> {
        Err(CallError::Link("not connected".to_string()))
    }

    async fn decline(&self, _call_id: &str) -> Result<(), CallError> {
        Err(CallError::Link("not connected".to_string()))
    }

    async fn end(&self, _call_id: &str) -> Result<(), CallError> {
        Err(CallError::Link("not connected".to_string()))
    }
}

/// Live [`VoipLink`] over `whatsapp_rust::client::Client` (feature `voip`).
///
/// Media ports: S1 proved the crate transports caller-supplied PCM/H.264
/// and never captures devices itself. Until the Qt capture bridge lands
/// (W9+), calls start on silence ports (bounded channels nobody feeds):
/// signaling, ringing and hangup are real, no audio is pretended.
pub struct ClientVoipLink {
    client: Arc<Client>,
    handles: Mutex<HashMap<String, whatsapp_rust::voip::CallHandle>>,
    pending_incoming: Mutex<HashMap<String, IncomingCall>>,
    /// Mic senders held for the call's life so the source channel stays
    /// open (a closed source reads as a muted device, not a hangup).
    mic_senders: Mutex<HashMap<String, whatsapp_rust::async_channel::Sender<Vec<i16>>>>,
}

impl ClientVoipLink {
    pub fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            handles: Mutex::new(HashMap::new()),
            pending_incoming: Mutex::new(HashMap::new()),
            mic_senders: Mutex::new(HashMap::new()),
        }
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Fresh silence ports for one call. The caller keeps `mic_tx` for
    /// the call's life so the source channel stays open.
    fn silence_ports() -> SilencePorts {
        let (mic_tx, mic_rx) = whatsapp_rust::async_channel::bounded(8);
        let (spk_tx, spk_rx) = whatsapp_rust::async_channel::bounded(8);
        SilencePorts {
            mic_rx,
            spk_tx,
            mic_tx,
            _spk_rx: spk_rx,
        }
    }
}

/// One call's worth of silent PCM ports (see `ClientVoipLink` docs).
struct SilencePorts {
    mic_rx: whatsapp_rust::async_channel::Receiver<Vec<i16>>,
    spk_tx: whatsapp_rust::async_channel::Sender<Vec<i16>>,
    mic_tx: whatsapp_rust::async_channel::Sender<Vec<i16>>,
    _spk_rx: whatsapp_rust::async_channel::Receiver<Vec<i16>>,
}

#[async_trait]
impl VoipLink for ClientVoipLink {
    async fn place(&self, peer: &str, _video: bool) -> Result<String, CallError> {
        let peer_jid: Jid = peer.parse().map_err(|_| CallError::InvalidPeer)?;
        let ports = Self::silence_ports();
        let SilencePorts {
            mic_rx,
            spk_tx,
            mic_tx,
            _spk_rx,
        } = ports;
        // Video plane: S1 proved `.video(source, sink)` needs app-supplied
        // H.264 access units; no camera bridge exists yet, so a video call
        // starts audio-only and the registry keeps the offered kind. The
        // bridge injects real ports here in W9+.
        let handle = self
            .client
            .voip()
            .call(&peer_jid)
            .audio(mic_rx, spk_tx)
            .start()
            .await
            .map_err(|e| CallError::Link(e.to_string()))?;
        let call_id = handle.call_id().to_string();
        Self::lock(&self.mic_senders).insert(call_id.clone(), mic_tx);
        Self::lock(&self.handles).insert(call_id.clone(), handle);
        Ok(call_id)
    }

    async fn accept(&self, call_id: &str) -> Result<(), CallError> {
        let incoming = Self::lock(&self.pending_incoming)
            .remove(call_id)
            .ok_or_else(|| CallError::MissingIncoming(call_id.to_string()))?;
        let ports = Self::silence_ports();
        let SilencePorts {
            mic_rx,
            spk_tx,
            mic_tx,
            _spk_rx,
        } = ports;
        let handle = self
            .client
            .voip()
            .accept(&incoming)
            .audio(mic_rx, spk_tx)
            .start()
            .await
            .map_err(|e| CallError::Link(e.to_string()))?;
        Self::lock(&self.mic_senders).insert(call_id.to_string(), mic_tx);
        Self::lock(&self.handles).insert(call_id.to_string(), handle);
        Ok(())
    }

    async fn decline(&self, call_id: &str) -> Result<(), CallError> {
        let incoming_opt = Self::lock(&self.pending_incoming).remove(call_id);
        match incoming_opt {
            Some(incoming) => self
                .client
                .voip()
                .reject(&incoming)
                .await
                .map_err(|e| CallError::Link(e.to_string())),
            None => Err(CallError::MissingIncoming(call_id.to_string())),
        }
    }

    async fn end(&self, call_id: &str) -> Result<(), CallError> {
        let handle = Self::lock(&self.handles).remove(call_id);
        Self::lock(&self.mic_senders).remove(call_id);
        match handle {
            Some(handle) => {
                handle.terminate().await;
                Ok(())
            }
            None => Err(CallError::UnknownCall(call_id.to_string())),
        }
    }

    fn note_incoming(&self, incoming: IncomingCall) {
        let call_id = incoming.action.call_id().to_string();
        Self::lock(&self.pending_incoming).insert(call_id, incoming);
    }

    async fn set_muted(&self, call_id: &str, muted: bool) -> Result<(), CallError> {
        let handle = Self::lock(&self.handles)
            .get(call_id)
            .cloned()
            .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
        handle
            .set_muted(muted)
            .await
            .map_err(|e| CallError::Link(e.to_string()))
    }
}

/// T40: wall-clock seconds for the actor's call-log duration math.
pub fn now_secs_pub() -> i64 {
    now_secs()
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The one call on screen plus the one parked behind it (WN `CallState`):
/// a single sequence, not two independent options, so promotion rules
/// live in exactly one place ([`FacadeState::promote_waiting`]).
#[derive(Default)]
struct FacadeState {
    stage: Option<CallInfo>,
    waiting: Option<CallInfo>,
}

enum Taken {
    Stage(CallInfo),
    Waiting(CallInfo),
}

impl FacadeState {
    fn find(&self, call_id: &str) -> Option<CallInfo> {
        self.stage
            .iter()
            .chain(self.waiting.iter())
            .find(|c| c.call_id == call_id)
            .cloned()
    }

    fn find_mut(&mut self, call_id: &str) -> Option<&mut CallInfo> {
        match &mut self.stage {
            Some(info) if info.call_id == call_id => Some(info),
            _ => match &mut self.waiting {
                Some(info) if info.call_id == call_id => Some(info),
                _ => None,
            },
        }
    }

    fn take(&mut self, call_id: &str) -> Option<Taken> {
        if matches!(&self.stage, Some(info) if info.call_id == call_id) {
            self.stage.take().map(Taken::Stage)
        } else if matches!(&self.waiting, Some(info) if info.call_id == call_id) {
            self.waiting.take().map(Taken::Waiting)
        } else {
            None
        }
    }

    fn restore(&mut self, taken: Taken) {
        match taken {
            Taken::Stage(info) => self.stage = Some(info),
            Taken::Waiting(info) => self.waiting = Some(info),
        }
    }

    fn into_info_clone(taken: &Taken) -> CallInfo {
        match taken {
            Taken::Stage(info) | Taken::Waiting(info) => info.clone(),
        }
    }

    /// Let the parked offer onto an empty stage. The one place that
    /// decides promotion: with a caller waiting and nothing on stage,
    /// the facade would claim idle while a phone rings unseen.
    fn promote_waiting(&mut self) {
        if self.stage.is_none() {
            self.stage = self.waiting.take();
        }
    }

    fn len(&self) -> usize {
        self.stage.is_some() as usize + self.waiting.is_some() as usize
    }

    fn waiting(&self) -> Option<CallInfo> {
        self.waiting.clone()
    }
}

/// WN `refresh_group` rules: a transactionless snapshot cannot replace a
/// roster that has a transaction, and an older transaction never
/// replaces a newer roster (snapshots resolve out of server order).
fn apply_roster(info: &mut CallInfo, tx: Option<u32>, roster: &[String]) -> bool {
    if tx.is_none() && info.transaction_id.is_some() {
        return false;
    }
    if let (Some(current), Some(new)) = (info.transaction_id, tx)
        && new < current
    {
        return false;
    }
    if tx == info.transaction_id && roster == info.roster.as_slice() {
        return false;
    }
    info.roster = roster.to_vec();
    if tx.is_some() {
        info.transaction_id = tx;
    }
    true
}

/// The facade the rest of the backend talks to: the T32 state machine
/// (stage + call-waiting + roster transactions) and typed events over a
/// [`VoipLink`]. `end`/`decline`/`finish` release the stage (promoting
/// any parked offer); [`VoipFacade::finish`] also writes the
/// conversation log row through `src/store/calls.rs`.
pub struct VoipFacade {
    link: Arc<dyn VoipLink>,
    state: Mutex<FacadeState>,
    events: Mutex<Vec<CallEvent>>,
}

impl VoipFacade {
    pub fn new(link: Arc<dyn VoipLink>) -> Self {
        Self {
            link,
            state: Mutex::new(FacadeState::default()),
            events: Mutex::new(Vec::new()),
        }
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn emit(&self, event: CallEvent) {
        Self::lock(&self.events).push(event);
    }

    /// Snapshot of every event emitted so far, in order.
    pub fn events(&self) -> Vec<CallEvent> {
        Self::lock(&self.events).clone()
    }

    /// Take the event log, leaving it empty.
    pub fn drain_events(&self) -> Vec<CallEvent> {
        std::mem::take(&mut *Self::lock(&self.events))
    }

    /// T57 correction: snapshot of the parked call-waiting offer, for
    /// the waiting strip in the call card.
    pub fn waiting_info(&self) -> Option<CallInfo> {
        Self::lock(&self.state).waiting()
    }

    /// The live call under `call_id` (stage or call-waiting), if held.
    pub fn info(&self, call_id: &str) -> Option<CallInfo> {
        Self::lock(&self.state).find(call_id)
    }

    /// Live calls held: stage plus parked waiting offer (0, 1 or 2).
    pub fn len(&self) -> usize {
        Self::lock(&self.state).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Missed-call badge count from the store log (T32 new data: inbound
    /// missed rows). Delegates to the one store query so bridge, list
    /// and badge can never disagree.
    pub fn missed_badge(&self, conn: &rusqlite::Connection) -> i64 {
        crate::store::calls::missed_call_count(conn)
    }

    /// Replace the group roster of the held call `call_id` under the
    /// transaction rules ([`apply_roster`]). Returns whether it changed.
    pub fn refresh_roster(&self, call_id: &str, tx: Option<u32>, roster: &[String]) -> bool {
        let mut state = Self::lock(&self.state);
        match state.find_mut(call_id) {
            Some(info) => apply_roster(info, tx, roster),
            None => false,
        }
    }

    /// Place a call to `peer`; on success the stage holds it as
    /// [`CallPhase::Outgoing`] and a [`CallEvent::Placed`] is emitted.
    /// Placing while a call is already up is [`CallError::Busy`], never a
    /// silent replacement.
    /// T40: mute/unmute the live call and stamp the registry copy.
    pub async fn set_muted(&self, call_id: &str, muted: bool) -> Result<CallInfo, CallError> {
        self.link.set_muted(call_id, muted).await?;
        let mut state = Self::lock(&self.state);
        let info = state
            .find_mut(call_id)
            .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
        info.muted = muted;
        Ok(info.clone())
    }

    pub async fn place(&self, peer: &str, video: bool) -> Result<CallInfo, CallError> {
        if peer.trim().is_empty() {
            return Err(CallError::InvalidPeer);
        }
        {
            let state = Self::lock(&self.state);
            if let Some(current) = &state.stage {
                return Err(CallError::Busy {
                    current: current.call_id.clone(),
                });
            }
        }
        let call_id = self.link.place(peer, video).await?;
        let info = CallInfo {
            call_id,
            peer: peer.to_string(),
            kind: CallKind::from_video(video),
            phase: CallPhase::Outgoing,
            outgoing: true,
            group: None,
            transaction_id: None,
            roster: Vec::new(),
            started_at: now_secs(),
            muted: false,
        };
        Self::lock(&self.state).stage = Some(info.clone());
        self.emit(CallEvent::Placed(info.clone()));
        Ok(info)
    }

    /// Register an offer (already reduced to [`OfferInfo`]) under the
    /// admission rules: first rings, second parks, third refused.
    /// Redeliveries of a held call refresh its roster (transaction
    /// rules) without ringing or parking it again.
    pub fn on_offer(&self, offer: OfferInfo) -> Admission {
        let mut state = Self::lock(&self.state);
        if let Some(info) = state.find_mut(&offer.call_id) {
            if !offer.roster.is_empty() || offer.transaction_id.is_some() {
                apply_roster(info, offer.transaction_id, &offer.roster);
            }
            return if matches!(state.stage.as_ref(), Some(c) if c.call_id == offer.call_id) {
                Admission::Ringing
            } else {
                Admission::Parked
            };
        }
        let info = CallInfo {
            call_id: offer.call_id,
            peer: offer.peer,
            kind: CallKind::from_video(offer.video),
            phase: CallPhase::Incoming,
            outgoing: false,
            group: offer.group,
            transaction_id: offer.transaction_id,
            roster: offer.roster,
            started_at: now_secs(),
            muted: false,
        };
        if state.stage.is_none() {
            state.stage = Some(info.clone());
            self.emit(CallEvent::Incoming(info));
            Admission::Ringing
        } else if state.waiting.is_none() {
            state.waiting = Some(info.clone());
            self.emit(CallEvent::Incoming(info));
            Admission::Parked
        } else {
            Admission::Refused
        }
    }

    /// Register a live crate offer: reduce it to [`OfferInfo`] for the
    /// registry and hand the crate object to the link for accept/decline.
    /// Non-offer actions register nothing and return `None`.
    pub fn on_offer_call(&self, incoming: IncomingCall) -> Option<Admission> {
        use whatsapp_rust::wacore::types::call::CallAction;
        let CallAction::Offer {
            call_id,
            is_video,
            group_jid,
            ..
        } = &incoming.action
        else {
            return None;
        };
        let offer = OfferInfo {
            call_id: call_id.clone(),
            peer: incoming.from.to_string(),
            video: *is_video,
            group: group_jid.as_ref().map(|j| j.to_string()),
            transaction_id: incoming.group.as_ref().map(|g| g.transaction_id),
            roster: incoming
                .group
                .as_ref()
                .map(|g| g.participants.iter().map(|p| p.jid.to_string()).collect())
                .unwrap_or_default(),
        };
        self.link.note_incoming(incoming);
        Some(self.on_offer(offer))
    }

    /// Answer the ringing call on stage; success moves it to
    /// [`CallPhase::Active`] (connect time recorded) and emits
    /// [`CallEvent::Accepted`]. A parked waiting call cannot be
    /// accepted past the stage.
    pub async fn accept(&self, call_id: &str) -> Result<CallInfo, CallError> {
        let info = {
            let state = Self::lock(&self.state);
            let info = state
                .find(call_id)
                .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
            let on_stage = matches!(&state.stage, Some(c) if c.call_id == call_id);
            if !on_stage || info.phase != CallPhase::Incoming {
                return Err(CallError::WrongPhase {
                    call_id: call_id.to_string(),
                    phase: info.phase,
                });
            }
            info
        };
        self.link.accept(call_id).await?;
        let mut info = info;
        info.phase = CallPhase::Active;
        info.started_at = now_secs();
        if let Some(slot) = Self::lock(&self.state).find_mut(call_id) {
            *slot = info.clone();
        }
        self.emit(CallEvent::Accepted(info.clone()));
        Ok(info)
    }

    /// Refuse the ringing call `call_id`. On stage, the parked offer is
    /// promoted behind it; in call-waiting, only the parked offer is
    /// refused and the live call is untouched.
    pub async fn decline(&self, call_id: &str) -> Result<CallInfo, CallError> {
        let info = {
            let state = Self::lock(&self.state);
            let info = state
                .find(call_id)
                .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
            if info.phase != CallPhase::Incoming {
                return Err(CallError::WrongPhase {
                    call_id: call_id.to_string(),
                    phase: info.phase,
                });
            }
            info
        };
        self.link.decline(call_id).await?;
        {
            let mut state = Self::lock(&self.state);
            let taken = state.take(call_id);
            if matches!(taken, Some(Taken::Stage(_))) {
                state.promote_waiting();
            }
        }
        self.emit(CallEvent::Declined(info.clone()));
        Ok(info)
    }

    /// End the live call `call_id` (stage or waiting); the held slot is
    /// released, a parked offer promoted, and [`CallEvent::Ended`]
    /// emitted. Unknown ids are an error, never a silent success. A
    /// link failure restores the entry: the call is still live.
    pub async fn end(&self, call_id: &str) -> Result<CallInfo, CallError> {
        let taken = Self::lock(&self.state)
            .take(call_id)
            .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
        let info = FacadeState::into_info_clone(&taken);
        if let Err(e) = self.link.end(call_id).await {
            Self::lock(&self.state).restore(taken);
            return Err(e);
        }
        {
            let mut state = Self::lock(&self.state);
            if matches!(taken, Taken::Stage(_)) {
                state.promote_waiting();
            }
        }
        self.emit(CallEvent::Ended(info.clone()));
        Ok(info)
    }

    /// Finish `call_id` with an explicit conversation outcome: end it
    /// on the link, write the `calls` row through the store (Task 9
    /// schema), fire `on_recorded` once with the inserted row, promote
    /// any parked offer, and emit [`CallEvent::Ended`]. If the store
    /// write fails the error surfaces and no callback fires — the call
    /// is over on the wire, so the facade slot stays released rather
    /// than resurrecting a dead call.
    pub async fn finish<F: FnOnce(&crate::store::calls::CallRow)>(
        &self,
        call_id: &str,
        outcome: CallOutcome,
        conn: &rusqlite::Connection,
        started: i64,
        duration: i64,
        on_recorded: F,
    ) -> Result<CallInfo, CallError> {
        let taken = Self::lock(&self.state)
            .take(call_id)
            .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
        let info = FacadeState::into_info_clone(&taken);
        if let Err(e) = self.link.end(call_id).await {
            Self::lock(&self.state).restore(taken);
            return Err(e);
        }
        let was_stage = matches!(taken, Taken::Stage(_));
        let row = crate::store::calls::CallRow {
            id: info.call_id.clone(),
            peer: info.peer.clone(),
            group: info.group.clone(),
            video: info.kind.is_video(),
            direction: if info.outgoing { "out" } else { "in" }.to_string(),
            outcome: outcome.store_outcome().to_string(),
            started,
            duration,
        };
        let recorded = crate::store::calls::record_call(conn, &row);
        {
            let mut state = Self::lock(&self.state);
            if was_stage {
                state.promote_waiting();
            }
        }
        if !recorded {
            return Err(CallError::Link("call log write failed".to_string()));
        }
        on_recorded(&row);
        self.emit(CallEvent::Ended(info.clone()));
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T31 FakeLink: records every verb, hands out sequential call ids.
    #[derive(Default)]
    struct FakeLink {
        calls: Mutex<Vec<String>>,
        next: Mutex<u64>,
    }

    impl FakeLink {
        fn verbs(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl VoipLink for FakeLink {
        async fn place(&self, peer: &str, video: bool) -> Result<String, CallError> {
            let mut next = self.next.lock().unwrap();
            *next += 1;
            let call_id = format!("call-{}", *next);
            self.calls
                .lock()
                .unwrap()
                .push(format!("place:{peer}:{}", video as u8));
            Ok(call_id)
        }

        async fn accept(&self, call_id: &str) -> Result<(), CallError> {
            self.calls.lock().unwrap().push(format!("accept:{call_id}"));
            Ok(())
        }

        async fn decline(&self, call_id: &str) -> Result<(), CallError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("decline:{call_id}"));
            Ok(())
        }

        async fn end(&self, call_id: &str) -> Result<(), CallError> {
            self.calls.lock().unwrap().push(format!("end:{call_id}"));
            Ok(())
        }
    }

    fn facade() -> (Arc<FakeLink>, VoipFacade) {
        let link = Arc::new(FakeLink::default());
        let facade = VoipFacade::new(link.clone());
        (link, facade)
    }

    /// T31: place→Outgoing, with registry entry and Placed event.
    #[tokio::test]
    async fn place_registers_outgoing() {
        let (link, facade) = facade();
        let info = facade.place("peer@s.whatsapp.net", false).await.unwrap();
        assert_eq!(info.phase, CallPhase::Outgoing);
        assert_eq!(info.kind, CallKind::Audio);
        assert_eq!(facade.info(&info.call_id), Some(info.clone()));
        assert_eq!(facade.events(), vec![CallEvent::Placed(info)]);
        assert_eq!(link.verbs(), vec!["place:peer@s.whatsapp.net:0"]);
    }

    /// T31: offer→Incoming, accept→Active.
    #[tokio::test]
    async fn offer_then_accept_activates() {
        let (link, facade) = facade();
        assert_eq!(
            facade.on_offer(OfferInfo::new("c1", "peer@s.whatsapp.net", true)),
            Admission::Ringing
        );
        let offered = facade.info("c1").unwrap();
        assert_eq!(offered.phase, CallPhase::Incoming);
        assert_eq!(offered.kind, CallKind::Video);
        let active = facade.accept("c1").await.unwrap();
        assert_eq!(active.phase, CallPhase::Active);
        assert_eq!(facade.info("c1"), Some(active.clone()));
        assert_eq!(
            facade.events(),
            vec![CallEvent::Incoming(offered), CallEvent::Accepted(active),]
        );
        assert_eq!(link.verbs(), vec!["accept:c1"]);
    }

    /// T31: end releases the registry entry; a second end is an error.
    #[tokio::test]
    async fn end_releases_registry() {
        let (link, facade) = facade();
        let info = facade.place("peer@s.whatsapp.net", false).await.unwrap();
        let ended = facade.end(&info.call_id).await.unwrap();
        assert_eq!(ended.call_id, info.call_id);
        assert!(facade.is_empty());
        assert_eq!(facade.info(&info.call_id), None);
        let again = facade.end(&info.call_id).await;
        assert_eq!(again, Err(CallError::UnknownCall(info.call_id.clone())));
        assert_eq!(
            link.verbs(),
            vec![
                "place:peer@s.whatsapp.net:0".to_string(),
                format!("end:{}", info.call_id)
            ]
        );
        assert_eq!(
            facade.events(),
            vec![CallEvent::Placed(info.clone()), CallEvent::Ended(info)]
        );
    }

    /// T31: decline only answers a ringing incoming call and frees it.
    #[tokio::test]
    async fn decline_releases_incoming() {
        let (_link, facade) = facade();
        facade.on_offer(OfferInfo::new("c1", "peer@s.whatsapp.net", false));
        let declined = facade.decline("c1").await.unwrap();
        assert_eq!(declined.phase, CallPhase::Incoming);
        assert!(facade.is_empty());
        assert!(matches!(
            facade.accept("c1").await,
            Err(CallError::UnknownCall(_))
        ));
    }

    /// T32 (WN core/calls Admission): first offer rings, second parks in
    /// call-waiting, third is refused without displacing either.
    #[test]
    fn admission_ringing_parked_refused() {
        let (_link, facade) = facade();
        assert_eq!(
            facade.on_offer(OfferInfo::new("c1", "a@s.whatsapp.net", false)),
            Admission::Ringing
        );
        assert_eq!(
            facade.on_offer(OfferInfo::new("c2", "b@s.whatsapp.net", false)),
            Admission::Parked
        );
        assert_eq!(
            facade.on_offer(OfferInfo::new("c3", "c@s.whatsapp.net", false)),
            Admission::Refused
        );
        // Redelivery of the ringing call neither parks nor refuses it.
        assert_eq!(
            facade.on_offer(OfferInfo::new("c1", "a@s.whatsapp.net", false)),
            Admission::Ringing
        );
        assert_eq!(facade.info("c1").unwrap().phase, CallPhase::Incoming);
        assert_eq!(facade.info("c2").unwrap().phase, CallPhase::Incoming);
        assert_eq!(facade.info("c3"), None);
        assert_eq!(facade.len(), 2);
    }

    /// T32 (WN refresh_group): an older transaction must not put back an
    /// older roster; a transactionless refresh cannot replace a roster
    /// that has one; a newer transaction replaces it.
    #[test]
    fn roster_ignores_out_of_order_transactions() {
        let (_link, facade) = facade();
        let mut offer = OfferInfo::new("g1", "group@g.us", true);
        offer.group = Some("group@g.us".to_string());
        offer.transaction_id = Some(9);
        assert_eq!(facade.on_offer(offer), Admission::Ringing);
        assert!(facade.refresh_roster("g1", Some(10), &["a@s.whatsapp.net".into()]));
        assert!(!facade.refresh_roster("g1", Some(2), &["stale@s.whatsapp.net".into()]));
        assert!(!facade.refresh_roster("g1", None, &["stale@s.whatsapp.net".into()]));
        let info = facade.info("g1").unwrap();
        assert_eq!(info.transaction_id, Some(10));
        assert_eq!(info.roster, vec!["a@s.whatsapp.net".to_string()]);
    }

    /// T32: declining the parked waiting call leaves the active call up.
    #[tokio::test]
    async fn decline_waiting_keeps_active() {
        let (link, facade) = facade();
        facade.on_offer(OfferInfo::new("c1", "a@s.whatsapp.net", false));
        facade.accept("c1").await.unwrap();
        assert_eq!(
            facade.on_offer(OfferInfo::new("c2", "b@s.whatsapp.net", false)),
            Admission::Parked
        );
        let declined = facade.decline("c2").await.unwrap();
        assert_eq!(declined.call_id, "c2");
        let active = facade.info("c1").unwrap();
        assert_eq!(active.call_id, "c1");
        assert_eq!(active.phase, CallPhase::Active);
        assert_eq!(facade.info("c2"), None);
        assert_eq!(link.verbs(), vec!["accept:c1", "decline:c2"]);
    }

    /// T57 correction: the parked waiting offer is snapshot-able for
    /// the call-waiting strip (stage stays the active call).
    #[tokio::test]
    async fn waiting_snapshot_exposes_parked_offer() {
        let (_link, facade) = facade();
        facade.on_offer(OfferInfo::new("c1", "a@s.whatsapp.net", false));
        facade.accept("c1").await.unwrap();
        assert_eq!(
            facade.on_offer(OfferInfo::new("c2", "b@s.whatsapp.net", false)),
            Admission::Parked
        );
        let waiting = facade.waiting_info().expect("parked offer must snapshot");
        assert_eq!(waiting.call_id, "c2");
        assert_eq!(waiting.peer, "b@s.whatsapp.net");
        assert_eq!(waiting.phase, CallPhase::Incoming);
        facade.decline("c2").await.unwrap();
        assert!(facade.waiting_info().is_none());
    }

    /// T32: ending the ringing call promotes the parked offer to the stage.
    #[tokio::test]
    async fn ending_stage_promotes_waiting() {
        let (_link, facade) = facade();
        facade.on_offer(OfferInfo::new("c1", "a@s.whatsapp.net", false));
        facade.on_offer(OfferInfo::new("c2", "b@s.whatsapp.net", true));
        facade.end("c1").await.unwrap();
        let promoted = facade.info("c2").unwrap();
        assert_eq!(promoted.phase, CallPhase::Incoming);
        assert_eq!(promoted.kind, CallKind::Video);
        assert_eq!(facade.len(), 1);
    }

    /// T32: conversation log — insert through the store, read the row
    /// back, and the callback fires once with that row. A missed inbound
    /// call is the only outcome that badges.
    #[tokio::test]
    async fn finish_inserts_store_row_and_fires_callback() {
        let (_link, facade) = facade();
        let dir = tempfile::tempdir().unwrap();
        let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let conn = crate::store::open_p1(&dir.path().join("app.db"), key).unwrap();
        facade.on_offer(OfferInfo::new("c1", "a@s.whatsapp.net", true));
        let seen: Arc<Mutex<Vec<crate::store::calls::CallRow>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_cb = seen.clone();
        let info = facade
            .finish("c1", CallOutcome::Missed, &conn, 1_700, 0, |row| {
                seen_cb.lock().unwrap().push(row.clone());
            })
            .await
            .unwrap();
        assert_eq!(info.call_id, "c1");
        assert!(facade.is_empty());
        let recorded = seen.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].id, "c1");
        assert_eq!(recorded[0].peer, "a@s.whatsapp.net");
        assert_eq!(recorded[0].direction, "in");
        assert_eq!(recorded[0].outcome, "missed");
        assert!(recorded[0].video);
        // Read back through the store: the row really landed.
        let listed =
            crate::store::calls::list_calls(&conn, crate::store::calls::CallFilter::All, 10, 0);
        assert_eq!(listed.len(), recorded.len());
        assert_eq!(listed[0].id, recorded[0].id);
        assert_eq!(listed[0].outcome, recorded[0].outcome);
        assert_eq!(listed[0].started, recorded[0].started);
        assert_eq!(crate::store::calls::missed_call_count(&conn), 1);
        assert_eq!(facade.missed_badge(&conn), 1);
    }

    /// T32: completed carries talking seconds; screen-share and
    /// add-participant stay honestly disabled until a capture spike.
    #[test]
    fn outcome_kinds_and_disabled_capabilities() {
        assert_eq!(CallOutcome::Completed(65).store_outcome(), "completed");
        assert_eq!(CallOutcome::Completed(65).duration_secs(), 65);
        assert_eq!(CallOutcome::Missed.store_outcome(), "missed");
        assert_eq!(CallOutcome::Declined.store_outcome(), "declined");
        assert!(CallOutcome::Missed.is_missed_inbound(false));
        assert!(!CallOutcome::Missed.is_missed_inbound(true));
        assert!(!CallOutcome::Declined.is_missed_inbound(false));
        assert!(matches!(
            capability(CallCapability::ScreenShare),
            Err(CallError::Unsupported(_))
        ));
        assert!(matches!(
            capability(CallCapability::AddParticipant),
            Err(CallError::Unsupported(_))
        ));
    }

    /// T31: an outgoing call cannot be accepted; empty peer cannot be placed.
    #[tokio::test]
    async fn wrong_phase_and_invalid_peer_are_errors() {
        let (_link, facade) = facade();
        assert_eq!(facade.place("", false).await, Err(CallError::InvalidPeer));
        assert!(facade.is_empty());
        let info = facade.place("peer@s.whatsapp.net", false).await.unwrap();
        assert_eq!(
            facade.accept(&info.call_id).await,
            Err(CallError::WrongPhase {
                call_id: info.call_id.clone(),
                phase: CallPhase::Outgoing,
            })
        );
    }
}
