// SPDX-License-Identifier: GPL-3.0-or-later
//! Commands (bridge → backend) and domain events (backend → bridge), plus the hub joining them.

use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq)]
pub enum PairMode {
    Qr,
    /// `phone` is digits only, normalised by the bridge.
    Code { phone: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    StartPairing(PairMode),
    /// Re-run startup: resume the paired active account after a resume-path
    /// failure (e.g. keystore down at relaunch). Ignored while the link runs.
    Retry,
    Logout,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ErrorCode {
    Keystore,
    Storage,
    Link,
    AlreadyRunning,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DomainEvent {
    NeedsOnboarding,
    QrCode { code: String, timeout_secs: u64 },
    QrExhausted,
    PairCode { code: String, timeout_secs: u64 },
    PairCodeError { message: String },
    Paired { account_id: String, pn: Option<String> },
    Connecting,
    Connected,
    Disconnected,
    LoggedOut { account_id: String },
    TemporaryBan { message: String },
    Error { code: ErrorCode, message: String },
}

pub trait EventSink: Send + Sync {
    /// Returns `false` when the sink is gone.
    fn emit(&self, ev: DomainEvent) -> bool;
}

#[derive(Default)]
pub struct Hub {
    commands: Mutex<Option<mpsc::UnboundedSender<Command>>>,
    sinks: Mutex<Vec<Arc<dyn EventSink>>>,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_command_sender(&self, tx: mpsc::UnboundedSender<Command>) {
        *self.commands.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    }

    pub fn send(&self, cmd: Command) -> bool {
        let guard = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().is_some_and(|tx| tx.send(cmd).is_ok())
    }

    pub fn subscribe(&self, sink: Arc<dyn EventSink>) {
        self.sinks.lock().unwrap_or_else(|e| e.into_inner()).push(sink);
    }
}

impl EventSink for Hub {
    fn emit(&self, ev: DomainEvent) -> bool {
        let snapshot = self.sinks.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let dead: Vec<Arc<dyn EventSink>> =
            snapshot.into_iter().filter(|s| !s.emit(ev.clone())).collect();
        if !dead.is_empty() {
            self.sinks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|s| !dead.iter().any(|d| Arc::ptr_eq(d, s)));
        }
        true
    }
}

/// Process-global hub.
pub fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(Hub::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::mpsc;

    struct CountingSink {
        calls: AtomicUsize,
        alive: bool,
    }

    impl EventSink for CountingSink {
        fn emit(&self, _ev: DomainEvent) -> bool {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.alive
        }
    }

    #[test]
    fn hub_send_without_sender_returns_false() {
        let hub = Hub::new();
        assert!(!hub.send(Command::Logout));
    }

    #[test]
    fn hub_send_reaches_receiver() {
        let hub = Hub::new();
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.set_command_sender(tx);
        assert!(hub.send(Command::Logout));
        assert_eq!(rx.try_recv(), Ok(Command::Logout));
    }

    #[test]
    fn hub_drops_dead_sinks() {
        let hub = Hub::new();
        let a = Arc::new(CountingSink { calls: AtomicUsize::new(0), alive: true });
        let b = Arc::new(CountingSink { calls: AtomicUsize::new(0), alive: false });
        hub.subscribe(a.clone());
        hub.subscribe(b.clone());
        assert!(hub.emit(DomainEvent::Connected));
        assert!(hub.emit(DomainEvent::Connected));
        assert_eq!(a.calls.load(Ordering::SeqCst), 2);
        assert_eq!(b.calls.load(Ordering::SeqCst), 1);
    }
}
