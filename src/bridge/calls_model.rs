// SPDX-License-Identifier: GPL-3.0-or-later
//! `CallsModel` (T40): QML singleton over the W6 voip facade. The actor
//! owns the facade and emits `ModelDelta::CallChanged` snapshots; this
//! bridge mirrors the stage call (peer/phase/roster/mute) and sends
//! place/accept/decline/end/mute `Command`s. Camera toggling is honest:
//! the crate transports app-supplied H.264 and no capture bridge exists
//! yet, so `setCamera` refuses visibly instead of pretending.

use std::pin::Pin;
use std::sync::Arc;

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;

use crate::backend::messages::{Command, DomainEvent, EventSink, ModelDelta, hub};
use crate::bridge::chat_list_model::send_or_report;

pub fn place_call_command(peer: &str, video: bool) -> Option<Command> {
    (!peer.trim().is_empty()).then(|| Command::PlaceCall {
        peer: peer.to_string(),
        video,
    })
}

pub fn accept_call_command(call_id: &str) -> Option<Command> {
    (!call_id.is_empty()).then(|| Command::AcceptCall {
        call_id: call_id.to_string(),
    })
}

pub fn decline_call_command(call_id: &str) -> Option<Command> {
    (!call_id.is_empty()).then(|| Command::DeclineCall {
        call_id: call_id.to_string(),
    })
}

pub fn end_call_command(call_id: &str) -> Option<Command> {
    (!call_id.is_empty()).then(|| Command::EndCall {
        call_id: call_id.to_string(),
    })
}

pub fn set_call_muted_command(call_id: &str, muted: bool) -> Option<Command> {
    (!call_id.is_empty()).then(|| Command::SetCallMuted {
        call_id: call_id.to_string(),
        muted,
    })
}

/// Pure overlay state: one stage call snapshot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallsState {
    pub call_id: String,
    pub peer: String,
    pub phase: String,
    pub video: bool,
    pub muted: bool,
    pub roster: Vec<String>,
    /// T57 correction: parked call-waiting offer (empty when none).
    pub waiting_call_id: String,
    pub waiting_peer: String,
}

impl CallsState {
    /// Apply one snapshot; `true` when the overlay should appear
    /// (a live call reached the stage) — the `callStateChanged` signal
    /// fires on every apply, the overlay opens on this edge.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        call_id: &str,
        peer: &str,
        phase: &str,
        video: bool,
        muted: bool,
        roster: &[String],
        waiting_call_id: &str,
        waiting_peer: &str,
        ended: bool,
    ) -> bool {
        if ended {
            *self = Self::default();
            return false;
        }
        let became_live = self.call_id.is_empty() || self.call_id != call_id;
        self.call_id = call_id.to_string();
        self.peer = peer.to_string();
        self.phase = phase.to_string();
        self.video = video;
        self.muted = muted;
        self.roster = roster.to_vec();
        self.waiting_call_id = waiting_call_id.to_string();
        self.waiting_peer = waiting_peer.to_string();
        became_live && !self.call_id.is_empty()
    }

    pub fn is_live(&self) -> bool {
        !self.call_id.is_empty()
    }

    pub fn has_waiting(&self) -> bool {
        !self.waiting_call_id.is_empty()
    }
}

// notes §E (QML singleton, auto_cxx_name on the block).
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
        #[qproperty(QString, call_id)]
        #[qproperty(QString, peer)]
        #[qproperty(QString, phase)]
        #[qproperty(bool, video)]
        #[qproperty(bool, muted)]
        #[qproperty(QString, roster_json)]
        #[qproperty(QString, waiting_call_id)]
        #[qproperty(QString, waiting_peer)]
        #[qproperty(QString, error_text)]
        type CallsModel = super::CallsModelRust;

        #[qinvokable]
        fn place_call(self: Pin<&mut CallsModel>, peer: &QString, video: bool) -> bool;
        #[qinvokable]
        fn accept_call(self: Pin<&mut CallsModel>, call_id: &QString) -> bool;
        #[qinvokable]
        fn decline_call(self: Pin<&mut CallsModel>, call_id: &QString) -> bool;
        #[qinvokable]
        fn end_call(self: Pin<&mut CallsModel>, call_id: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "setMuted"]
        fn apply_muted(self: Pin<&mut CallsModel>, call_id: &QString, muted: bool) -> bool;
        #[qinvokable]
        fn set_camera(self: Pin<&mut CallsModel>, call_id: &QString, on: bool) -> bool;
        /// T57: call history JSON (All/Missed), `[]` without a database.
        #[qinvokable]
        #[cxx_name = "callHistory"]
        fn call_history(self: Pin<&mut CallsModel>, missed_only: bool, limit: i32) -> QString;
        /// T57: join by call link. Honest refusal: no backend command
        /// exists yet, so even a valid link reports why and returns
        /// false without touching the network (invalid links never
        /// reach any join path either).
        #[qinvokable]
        #[cxx_name = "joinCallLink"]
        fn join_call_link(self: Pin<&mut CallsModel>, link: &QString) -> bool;

        /// Fired on every call snapshot change; QML opens/closes the
        /// call overlay from `phase`/`callId` (T40/T57).
        /// Verified signal-emit shape against cxx-qt 0.8 (see `notifier.rs`).
        #[qsignal]
        fn call_state_changed(self: Pin<&mut CallsModel>);
    }

    impl cxx_qt::Threading for CallsModel {}
    impl cxx_qt::Initialize for CallsModel {}
}

pub struct CallsModelRust {
    call_id: QString,
    peer: QString,
    phase: QString,
    video: bool,
    muted: bool,
    roster_json: QString,
    waiting_call_id: QString,
    waiting_peer: QString,
    error_text: QString,
    state: CallsState,
}

impl Default for CallsModelRust {
    fn default() -> Self {
        Self {
            call_id: QString::default(),
            peer: QString::default(),
            phase: QString::default(),
            video: false,
            muted: false,
            roster_json: QString::from("[]"),
            waiting_call_id: QString::default(),
            waiting_peer: QString::default(),
            error_text: QString::default(),
            state: CallsState::default(),
        }
    }
}

struct QtSink(CxxQtThread<qobject::CallsModel>);

impl EventSink for QtSink {
    fn emit(&self, ev: DomainEvent) -> bool {
        if !matches!(ev, DomainEvent::Delta(ModelDelta::CallChanged { .. })) {
            return true;
        }
        self.0.queue(move |o| o.apply_event(&ev)).is_ok()
    }
}

impl cxx_qt::Initialize for qobject::CallsModel {
    fn initialize(self: Pin<&mut Self>) {
        hub().subscribe(Arc::new(QtSink(self.qt_thread())));
    }
}

impl qobject::CallsModel {
    fn apply_event(mut self: Pin<&mut Self>, ev: &DomainEvent) {
        let DomainEvent::Delta(ModelDelta::CallChanged {
            call_id,
            peer,
            phase,
            video,
            muted,
            roster,
            waiting_call_id,
            waiting_peer,
            ended,
        }) = ev
        else {
            return;
        };
        self.as_mut().rust_mut().state.apply(
            call_id,
            peer,
            phase,
            *video,
            *muted,
            roster,
            waiting_call_id,
            waiting_peer,
            *ended,
        );
        let s = self.as_ref().rust().state.clone();
        self.as_mut().set_call_id(QString::from(&s.call_id));
        self.as_mut().set_peer(QString::from(&s.peer));
        self.as_mut().set_phase(QString::from(&s.phase));
        self.as_mut().set_video(s.video);
        self.as_mut().set_muted(s.muted);
        self.as_mut()
            .set_roster_json(QString::from(&serde_json::json!(s.roster).to_string()));
        self.as_mut()
            .set_waiting_call_id(QString::from(&s.waiting_call_id));
        self.as_mut()
            .set_waiting_peer(QString::from(&s.waiting_peer));
        self.as_mut().call_state_changed();
    }

    fn fail(mut self: Pin<&mut Self>, message: &str) -> bool {
        self.as_mut().set_error_text(QString::from(message));
        false
    }

    fn send_built(self: Pin<&mut Self>, cmd: Option<Command>, refused: &str) -> bool {
        match cmd {
            Some(cmd) => send_or_report(hub(), cmd),
            None => self.fail(refused),
        }
    }

    fn place_call(self: Pin<&mut Self>, peer: &QString, video: bool) -> bool {
        let cmd = place_call_command(&peer.to_string(), video);
        self.send_built(cmd, "Enter a contact to call.")
    }

    fn accept_call(self: Pin<&mut Self>, call_id: &QString) -> bool {
        let cmd = accept_call_command(&call_id.to_string());
        self.send_built(cmd, "No ringing call to answer.")
    }

    fn decline_call(self: Pin<&mut Self>, call_id: &QString) -> bool {
        let cmd = decline_call_command(&call_id.to_string());
        self.send_built(cmd, "No ringing call to decline.")
    }

    fn end_call(self: Pin<&mut Self>, call_id: &QString) -> bool {
        let cmd = end_call_command(&call_id.to_string());
        self.send_built(cmd, "No live call to end.")
    }

    fn apply_muted(self: Pin<&mut Self>, call_id: &QString, muted: bool) -> bool {
        let cmd = set_call_muted_command(&call_id.to_string(), muted);
        self.send_built(cmd, "No live call to mute.")
    }

    fn set_camera(self: Pin<&mut Self>, _call_id: &QString, _on: bool) -> bool {
        // Honest refusal: no camera capture/H.264 bridge exists yet.
        self.fail("Camera is not available yet.")
    }

    fn call_history(self: Pin<&mut Self>, missed_only: bool, limit: i32) -> QString {
        let Some((path, key)) = crate::store::active_db::active_db() else {
            return QString::from("[]");
        };
        match crate::store::open_p1(&path, &key) {
            Ok(conn) => {
                QString::from(call_history_json(&conn, missed_only, i64::from(limit)).as_str())
            }
            Err(_) => QString::from("[]"),
        }
    }

    fn join_call_link(self: Pin<&mut Self>, link: &QString) -> bool {
        // Honest refusal (T57): the backend exposes no join-by-link
        // command (spike pending), so never pretend to join.
        if parse_call_link(&link.to_string()).is_none() {
            return self.fail("That is not a valid call link.");
        }
        self.fail("Joining a call by link is not available yet.")
    }
}

/// T57 correction: the single ringtone owner (QML) rings only while a
/// live call is incoming/outgoing — never on `active`, never without
/// a call. Mirrors the QML `shouldRing` binding exactly.
pub fn ringtone_should_play(call_id: &str, phase: &str) -> bool {
    !call_id.is_empty() && matches!(phase, "incoming" | "outgoing" | "ringing")
}

/// T57: validate a WhatsApp call link; returns the code or `None`.
pub fn parse_call_link(link: &str) -> Option<String> {
    let link = link.trim();
    let marker = "call.whatsapp.com/";
    let pos = link.find(marker)?;
    let rest = &link[pos + marker.len()..];
    let segment = rest.rsplit('/').next().unwrap_or("");
    let code: String = segment
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (!code.is_empty()).then_some(code)
}

/// T57: duration label `m:ss` / `h:mm:ss`.
pub fn format_call_duration(secs: i64) -> String {
    let s = secs.max(0);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// T57: call history JSON (`[{id,peer,peerName,video,direction,outcome,started,duration,durationLabel}]`).
pub fn call_history_json(conn: &rusqlite::Connection, missed_only: bool, limit: i64) -> String {
    let filter = if missed_only {
        crate::store::calls::CallFilter::Missed
    } else {
        crate::store::calls::CallFilter::All
    };
    let rows = crate::store::calls::list_calls(conn, filter, limit.clamp(1, 500), 0);
    serde_json::json!(
        rows.iter()
            .map(|r| serde_json::json!({
                "id": r.id, "peer": r.peer,
                "peerName": crate::store::names::resolve_sender_name(conn, &r.peer),
                "video": r.video, "direction": r.direction, "outcome": r.outcome,
                "started": r.started, "duration": r.duration,
                "durationLabel": format_call_duration(r.duration),
            }))
            .collect::<Vec<_>>()
    )
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t40_overlay_edge_and_mute_roster_snapshot() {
        let mut s = CallsState::default();
        assert!(!s.is_live());
        // First snapshot: overlay edge.
        assert!(s.apply(
            "c1",
            "peer@x",
            "incoming",
            true,
            false,
            &["peer@x".into()],
            "",
            "",
            false
        ));
        assert!(s.is_live());
        assert_eq!(s.phase, "incoming");
        assert!(s.video);
        // Same call update: no new edge.
        assert!(!s.apply(
            "c1",
            "peer@x",
            "active",
            true,
            true,
            &["peer@x".into(), "me@x".into()],
            "",
            "",
            false
        ));
        assert!(s.muted);
        assert_eq!(s.roster.len(), 2);
        // Ended clears.
        assert!(!s.apply("c1", "peer@x", "active", true, true, &[], "", "", true));
        assert!(!s.is_live());
    }

    #[test]
    fn t40_call_command_builders_refuse_blank_ids() {
        assert_eq!(
            place_call_command("peer@s.whatsapp.net", true),
            Some(Command::PlaceCall {
                peer: "peer@s.whatsapp.net".into(),
                video: true,
            })
        );
        assert!(place_call_command("  ", false).is_none());
        assert!(accept_call_command("").is_none());
        assert_eq!(
            end_call_command("c1"),
            Some(Command::EndCall {
                call_id: "c1".into()
            })
        );
        assert_eq!(
            set_call_muted_command("c1", true),
            Some(Command::SetCallMuted {
                call_id: "c1".into(),
                muted: true,
            })
        );
    }

    #[test]
    fn t57_waiting_snapshot_mirrors_parked_call() {
        let mut s = CallsState::default();
        s.apply(
            "c1",
            "a@x",
            "active",
            false,
            false,
            &["a@x".into()],
            "c2",
            "b@x",
            false,
        );
        assert_eq!(s.waiting_call_id, "c2");
        assert_eq!(s.waiting_peer, "b@x");
        assert!(s.has_waiting());
        s.apply(
            "c1",
            "a@x",
            "active",
            false,
            false,
            &["a@x".into()],
            "",
            "",
            false,
        );
        assert!(!s.has_waiting());
        s.apply("c1", "a@x", "active", false, false, &[], "c2", "b@x", true);
        assert!(!s.is_live());
        assert!(!s.has_waiting(), "ended snapshot must clear waiting");
    }

    #[test]
    fn t57_ringtone_plays_only_while_ringing() {
        assert!(ringtone_should_play("c1", "incoming"));
        assert!(ringtone_should_play("c1", "outgoing"));
        assert!(ringtone_should_play("c1", "ringing"));
        assert!(!ringtone_should_play("c1", "active"));
        assert!(!ringtone_should_play("c1", ""));
        assert!(!ringtone_should_play("", "incoming"));
    }

    #[test]
    fn t57_call_link_duration_and_history() {
        assert_eq!(
            parse_call_link("https://call.whatsapp.com/video/AbC123"),
            Some("AbC123".into())
        );
        assert_eq!(parse_call_link("not a link"), None);
        assert_eq!(parse_call_link("https://call.whatsapp.com/"), None);
        assert_eq!(format_call_duration(65), "1:05");
        assert_eq!(format_call_duration(3661), "1:01:01");
        assert_eq!(format_call_duration(-5), "0:00");
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(
            &dir.path().join("app.db"),
            "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        )
        .unwrap();
        for (id, dirn, outcome, dur) in [("c1", "in", "completed", 65), ("c2", "in", "missed", 0)] {
            assert!(crate::store::calls::record_call(
                &conn,
                &crate::store::calls::CallRow {
                    id: id.into(),
                    peer: "peer@s.whatsapp.net".into(),
                    group: None,
                    video: false,
                    direction: dirn.into(),
                    outcome: outcome.into(),
                    started: 1700000000,
                    duration: dur,
                }
            ));
        }
        let all: serde_json::Value =
            serde_json::from_str(&call_history_json(&conn, false, 50)).unwrap();
        assert_eq!(all.as_array().unwrap().len(), 2);
        let missed: serde_json::Value =
            serde_json::from_str(&call_history_json(&conn, true, 50)).unwrap();
        assert_eq!(missed.as_array().unwrap().len(), 1);
        assert_eq!(missed[0]["id"], "c2");
        assert_eq!(all[1]["durationLabel"], "1:05");
    }
}
