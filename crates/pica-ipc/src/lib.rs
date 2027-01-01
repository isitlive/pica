//! Bounded, versioned local IPC for Pica's desktop single-instance host.
//!
//! The transport carries secondary-launch open requests and structured `pica`
//! CLI control-plane commands. It never owns a workspace or UI state. On Unix
//! targets, sockets live in a current-user-only `0700` directory with `0600`
//! permissions. On Windows, listeners bind strictly to `127.0.0.1` and verify
//! per-instance random auth tokens stored in `0600` discovery files inside the
//! current user's private directory.

mod deadline;
mod framing;
pub mod loopback;
mod protocol;
mod redaction;
mod transport;

pub use deadline::StreamTimeout;
pub use framing::{FramedConnection, FramedStream, read_json, write_json};
pub use protocol::{ClientKind, Handshake, PROTOCOL_VERSION, Request, Response};
pub use redaction::{
    REDACTED_PLACEHOLDER, Redacted, constant_time_eq, constant_time_str_eq, is_sensitive_key,
    redact_sensitive_json, redact_sensitive_json_in_place,
};
#[cfg(test)]
mod coverage_tests;

pub use transport::{
    Endpoint, IpcClient, IpcConnection, IpcError, MAX_HANDSHAKE_BYTES, MAX_MESSAGE_BYTES,
    PendingConnection, SingleInstance,
};
