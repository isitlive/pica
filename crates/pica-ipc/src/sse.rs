//! Pure-stdlib Server-Sent Events (SSE) encoder and thread-safe broadcaster.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use serde::{Deserialize, Serialize};

const DEFAULT_SUBSCRIBER_CAPACITY: usize = 256;

/// One parsed or outbound Server-Sent Event frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseEvent {
    /// Optional event type (`event:` field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    /// Optional event identifier (`id:` field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional client retry hint in milliseconds (`retry:` field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_ms: Option<u64>,
    /// Joined payload from one or more `data:` lines.
    pub data: String,
}

impl SseEvent {
    /// Creates an event carrying `event` type and string `data`.
    #[must_use]
    pub fn new(event: impl Into<String>, data: impl Into<String>) -> Self {
        Self {
            event: Some(event.into()),
            id: None,
            retry_ms: None,
            data: data.into(),
        }
    }

    /// Creates a JSON-encoded event payload.
    ///
    /// # Errors
    ///
    /// Returns a JSON serialization error if `payload` cannot be encoded.
    pub fn json(
        event: impl Into<String>,
        payload: &serde_json::Value,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            event: Some(event.into()),
            id: None,
            retry_ms: None,
            data: serde_json::to_string(payload)?,
        })
    }

    /// Attaches an SSE `id:` field.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Attaches an SSE `retry:` hint in milliseconds.
    #[must_use]
    pub const fn with_retry_ms(mut self, retry_ms: u64) -> Self {
        self.retry_ms = Some(retry_ms);
        self
    }

    /// Encodes the event as a valid `text/event-stream` wire frame terminated by `\n\n`.
    #[must_use]
    pub fn to_wire_bytes(&self) -> Vec<u8> {
        let mut out = String::new();
        if let Some(id) = &self.id {
            let safe = strip_line_breaks(id);
            out.push_str("id: ");
            out.push_str(&safe);
            out.push('\n');
        }
        if let Some(event) = &self.event {
            let safe = strip_line_breaks(event);
            out.push_str("event: ");
            out.push_str(&safe);
            out.push('\n');
        }
        if let Some(retry_ms) = self.retry_ms {
            out.push_str("retry: ");
            out.push_str(&retry_ms.to_string());
            out.push('\n');
        }
        if self.data.is_empty() {
            out.push_str("data:\n");
        } else {
            // Split on `\r\n`, `\n`, and bare `\r` so no raw CR can ever
            // truncate data or inject extra SSE fields/events on the wire.
            let bytes = self.data.as_bytes();
            let mut start = 0;
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'\r' || bytes[i] == b'\n' {
                    out.push_str("data: ");
                    out.push_str(&self.data[start..i]);
                    out.push('\n');
                    if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                        i += 2;
                    } else {
                        i += 1;
                    }
                    start = i;
                } else {
                    i += 1;
                }
            }
            out.push_str("data: ");
            out.push_str(&self.data[start..]);
            out.push('\n');
        }
        out.push('\n');
        out.into_bytes()
    }
}

fn strip_line_breaks(input: &str) -> String {
    input
        .chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0')
        .collect()
}

/// Thread-safe fan-out broadcaster for live SSE subscribers.
///
/// Uses bounded channels per subscriber (`try_send`) so one stalled client
/// cannot block publishers or other subscribers.
#[derive(Clone, Debug)]
pub struct EventBroadcaster {
    next_id: Arc<AtomicU64>,
    subscribers: Arc<Mutex<BroadcasterState>>,
}

#[derive(Debug, Default)]
struct BroadcasterState {
    closed: bool,
    senders: HashMap<u64, mpsc::SyncSender<SseEvent>>,
}

/// Active subscription handle that automatically unregisters on drop.
pub struct EventSubscription {
    id: u64,
    rx: mpsc::Receiver<SseEvent>,
    subscribers: Arc<Mutex<BroadcasterState>>,
}

impl EventSubscription {
    /// Waits up to `timeout` for the next broadcast event.
    pub fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<SseEvent, mpsc::RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }
}

impl Drop for EventSubscription {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.subscribers.lock() {
            guard.senders.remove(&self.id);
        }
    }
}

impl Default for EventBroadcaster {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBroadcaster {
    /// Creates an empty broadcaster.
    #[must_use]
    pub fn new() -> Self {
        Self {
            next_id: Arc::new(AtomicU64::new(1)),
            subscribers: Arc::new(Mutex::new(BroadcasterState::default())),
        }
    }

    /// Registers a new bounded subscriber, or returns `None` if already closed.
    #[must_use]
    pub fn subscribe(&self) -> Option<EventSubscription> {
        let mut guard = self.subscribers.lock().ok()?;
        if guard.closed {
            return None;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(DEFAULT_SUBSCRIBER_CAPACITY);
        guard.senders.insert(id, tx);
        Some(EventSubscription {
            id,
            rx,
            subscribers: Arc::clone(&self.subscribers),
        })
    }

    /// Publishes `event` to all connected subscribers, pruning disconnected ones.
    /// Returns the number of subscribers that accepted the event.
    pub fn publish(&self, event: SseEvent) -> usize {
        let Ok(mut guard) = self.subscribers.lock() else {
            return 0;
        };
        if guard.closed {
            return 0;
        }
        let mut delivered = 0;
        let mut dead = Vec::new();
        for (&id, tx) in &guard.senders {
            match tx.try_send(event.clone()) {
                Ok(()) => delivered += 1,
                Err(mpsc::TrySendError::Disconnected(_)) => dead.push(id),
                Err(mpsc::TrySendError::Full(_)) => {}
            }
        }
        for id in dead {
            guard.senders.remove(&id);
        }
        delivered
    }

    /// Current number of live SSE subscribers.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.subscribers
            .lock()
            .map_or(0, |guard| guard.senders.len())
    }

    /// Marks the broadcaster closed and drops all subscriber senders so waiting
    /// SSE threads exit immediately.
    pub fn close(&self) {
        if let Ok(mut guard) = self.subscribers.lock() {
            guard.closed = true;
            guard.senders.clear();
        }
    }
}
