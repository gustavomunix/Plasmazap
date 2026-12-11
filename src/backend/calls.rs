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
    pub group: Option<String>,
    pub transaction_id: Option<u32>,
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
}

impl OfferInfo {
    pub fn new(call_id: &str, peer: &str, video: bool) -> Self {
        Self {
            call_id: call_id.to_string(),
            peer: peer.to_string(),
            video,
            group: None,
            transaction_id: None,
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

    /// Fresh silence ports for one call: `(mic_rx, spk_tx, mic_tx, spk_rx)`.
    /// The caller keeps `mic_tx`/`spk_rx` for the call's life.
    fn silence_ports() -> (
        whatsapp_rust::async_channel::Receiver<Vec<i16>>,
        whatsapp_rust::async_channel::Sender<Vec<i16>>,
        whatsapp_rust::async_channel::Sender<Vec<i16>>,
        whatsapp_rust::async_channel::Receiver<Vec<i16>>,
    ) {
        let (mic_tx, mic_rx) = whatsapp_rust::async_channel::bounded(8);
        let (spk_tx, spk_rx) = whatsapp_rust::async_channel::bounded(8);
        (mic_rx, spk_tx, mic_tx, spk_rx)
    }
}

#[async_trait]
impl VoipLink for ClientVoipLink {
    async fn place(&self, peer: &str, _video: bool) -> Result<String, CallError> {
        let peer_jid: Jid = peer.parse().map_err(|_| CallError::InvalidPeer)?;
        let (mic_rx, spk_tx, mic_tx, _spk_rx) = Self::silence_ports();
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
        let (mic_rx, spk_tx, mic_tx, _spk_rx) = Self::silence_ports();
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
}

/// The facade the rest of the backend talks to: registry + typed events
/// over a [`VoipLink`]. One entry per live call; `end`/`decline` release it.
pub struct VoipFacade {
    link: Arc<dyn VoipLink>,
    registry: Mutex<HashMap<String, CallInfo>>,
    events: Mutex<Vec<CallEvent>>,
}

impl VoipFacade {
    pub fn new(link: Arc<dyn VoipLink>) -> Self {
        Self {
            link,
            registry: Mutex::new(HashMap::new()),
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

    /// The live call under `call_id`, if the registry still holds it.
    pub fn info(&self, call_id: &str) -> Option<CallInfo> {
        Self::lock(&self.registry).get(call_id).cloned()
    }

    /// Number of live calls in the registry.
    pub fn len(&self) -> usize {
        Self::lock(&self.registry).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Place a call to `peer`; on success the registry holds it as
    /// [`CallPhase::Outgoing`] and a [`CallEvent::Placed`] is emitted.
    pub async fn place(&self, peer: &str, video: bool) -> Result<CallInfo, CallError> {
        if peer.trim().is_empty() {
            return Err(CallError::InvalidPeer);
        }
        let call_id = self.link.place(peer, video).await?;
        let info = CallInfo {
            call_id,
            peer: peer.to_string(),
            kind: CallKind::from_video(video),
            phase: CallPhase::Outgoing,
            group: None,
            transaction_id: None,
        };
        Self::lock(&self.registry).insert(info.call_id.clone(), info.clone());
        self.emit(CallEvent::Placed(info.clone()));
        Ok(info)
    }

    /// Register a ringing offer (already reduced to [`OfferInfo`]).
    pub fn on_offer(&self, offer: OfferInfo) -> CallInfo {
        let info = CallInfo {
            call_id: offer.call_id,
            peer: offer.peer,
            kind: CallKind::from_video(offer.video),
            phase: CallPhase::Incoming,
            group: offer.group,
            transaction_id: offer.transaction_id,
        };
        Self::lock(&self.registry).insert(info.call_id.clone(), info.clone());
        self.emit(CallEvent::Incoming(info.clone()));
        info
    }

    /// Register a live crate offer: reduce it to [`OfferInfo`] for the
    /// registry and hand the crate object to the link for accept/decline.
    /// Non-offer actions register nothing and return `None`.
    pub fn on_offer_call(&self, incoming: IncomingCall) -> Option<CallInfo> {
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
        };
        self.link.note_incoming(incoming);
        Some(self.on_offer(offer))
    }

    /// Answer the ringing call `call_id`; success moves it to
    /// [`CallPhase::Active`] and emits [`CallEvent::Accepted`].
    pub async fn accept(&self, call_id: &str) -> Result<CallInfo, CallError> {
        let info = {
            let reg = Self::lock(&self.registry);
            let info = reg
                .get(call_id)
                .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
            if info.phase != CallPhase::Incoming {
                return Err(CallError::WrongPhase {
                    call_id: call_id.to_string(),
                    phase: info.phase,
                });
            }
            info.clone()
        };
        self.link.accept(call_id).await?;
        let mut info = info;
        info.phase = CallPhase::Active;
        Self::lock(&self.registry).insert(call_id.to_string(), info.clone());
        self.emit(CallEvent::Accepted(info.clone()));
        Ok(info)
    }

    /// Refuse the ringing call `call_id`; the registry entry is released.
    pub async fn decline(&self, call_id: &str) -> Result<CallInfo, CallError> {
        let info = {
            let reg = Self::lock(&self.registry);
            let info = reg
                .get(call_id)
                .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
            if info.phase != CallPhase::Incoming {
                return Err(CallError::WrongPhase {
                    call_id: call_id.to_string(),
                    phase: info.phase,
                });
            }
            info.clone()
        };
        self.link.decline(call_id).await?;
        Self::lock(&self.registry).remove(call_id);
        self.emit(CallEvent::Declined(info.clone()));
        Ok(info)
    }

    /// End the live call `call_id`; the registry entry is released and a
    /// [`CallEvent::Ended`] is emitted. Unknown ids are an error, never a
    /// silent success.
    pub async fn end(&self, call_id: &str) -> Result<CallInfo, CallError> {
        let info = Self::lock(&self.registry)
            .remove(call_id)
            .ok_or_else(|| CallError::UnknownCall(call_id.to_string()))?;
        if let Err(e) = self.link.end(call_id).await {
            // Restore the entry: the call is still live on the wire.
            Self::lock(&self.registry).insert(call_id.to_string(), info.clone());
            return Err(e);
        }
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
        let offered = facade.on_offer(OfferInfo::new("c1", "peer@s.whatsapp.net", true));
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
