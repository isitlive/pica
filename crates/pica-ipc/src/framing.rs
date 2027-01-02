//! Length-prefixed JSON frames and shared [`FramedStream`] / [`FramedConnection`] RPC layer.

use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::deadline::{DeadlineReader, StreamTimeout};
use crate::protocol::{ClientKind, Handshake, LEGACY_VERSION, PROTOCOL_VERSION, Request, Response};
use crate::redaction::constant_time_str_eq;
use crate::transport::{
    FRAME_TIMEOUT, IpcError, MAX_HANDSHAKE_BYTES, MAX_MESSAGE_BYTES, REQUEST_TIMEOUT,
};

/// Initial stack/heap buffer size for single-write framing and buffered reads.
const FRAME_BUF_INITIAL: usize = 4096;
/// Length of the big-endian frame prefix in bytes.
const PREFIX_LEN: usize = 4;

struct BoundedBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl BoundedBuffer {
    fn with_prefix_reserved(limit: usize) -> Self {
        let cap = FRAME_BUF_INITIAL.min(limit.saturating_add(PREFIX_LEN));
        let mut bytes = Vec::with_capacity(cap.max(PREFIX_LEN));
        bytes.extend_from_slice(&[0_u8; PREFIX_LEN]);
        Self { bytes, limit }
    }

    fn body_len(&self) -> usize {
        self.bytes.len().saturating_sub(PREFIX_LEN)
    }
}

impl Write for BoundedBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > self.limit.saturating_sub(self.body_len()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::OutOfMemory,
                "IPC frame over the limit",
            ));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Writes one big-endian-length-prefixed JSON value bounded by `max_bytes`.
pub fn write_json<T: Serialize>(
    output: &mut impl Write,
    value: &T,
    max_bytes: usize,
) -> Result<(), IpcError> {
    let mut buffer = BoundedBuffer::with_prefix_reserved(max_bytes.min(u32::MAX as usize));
    serde_json::to_writer(&mut buffer, value).map_err(|error| {
        if error.is_io() {
            IpcError::FrameTooLarge { limit: max_bytes }
        } else {
            IpcError::Protocol(error.to_string())
        }
    })?;
    let length = u32::try_from(buffer.body_len())
        .map_err(|_| IpcError::FrameTooLarge { limit: max_bytes })?;
    buffer.bytes[..PREFIX_LEN].copy_from_slice(&length.to_be_bytes());
    output.write_all(&buffer.bytes)?;
    output.flush()?;
    Ok(())
}

/// Reads one big-endian-length-prefixed JSON value bounded by `max_bytes`.
///
/// `Ok(None)` signals clean EOF before the next frame header; truncated or
/// oversized frames return an error before allocating.
pub fn read_json<T: DeserializeOwned>(
    input: &mut impl Read,
    max_bytes: usize,
) -> Result<Option<T>, IpcError> {
    let mut prefix = [0_u8; 4];
    let mut read = 0;
    while read < prefix.len() {
        let count = input.read(&mut prefix[read..])?;
        if count == 0 {
            if read == 0 {
                return Ok(None);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated IPC frame length",
            )
            .into());
        }
        read += count;
    }
    let length = u32::from_be_bytes(prefix) as usize;
    if length > max_bytes {
        return Err(IpcError::FrameTooLarge { limit: max_bytes });
    }
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| IpcError::Protocol(error.to_string()))
}

/// Shared length-prefixed JSON stream over any `Read + Write` transport.
pub struct FramedStream<S> {
    stream: S,
    frame_timeout: Duration,
    /// Last known `SO_RCVTIMEO` applied to `stream` (`None` = unknown,
    /// `Some(None)` = infinite idle wait, `Some(Some(d))` = finite timeout `d`).
    known_read_timeout: Option<Option<Duration>>,
    /// Any trailing bytes read beyond the end of the previous frame (pipelining).
    pending: Vec<u8>,
    pending_pos: usize,
}

impl<S> fmt::Debug for FramedStream<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FramedStream")
            .field("frame_timeout", &self.frame_timeout)
            .finish_non_exhaustive()
    }
}

impl<S> FramedStream<S> {
    /// Wraps `stream` with the default per-frame timeout.
    #[must_use]
    pub const fn new(stream: S) -> Self {
        Self {
            stream,
            frame_timeout: FRAME_TIMEOUT,
            known_read_timeout: None,
            pending: Vec::new(),
            pending_pos: 0,
        }
    }

    /// Borrows the underlying stream.
    #[must_use]
    pub const fn get_ref(&self) -> &S {
        &self.stream
    }

    /// Mutably borrows the underlying stream.
    pub const fn get_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    /// Unwraps and returns the underlying stream.
    #[must_use]
    pub fn into_inner(self) -> S {
        self.stream
    }

    fn pending_slice(&self) -> &[u8] {
        &self.pending[self.pending_pos..]
    }

    fn consume_pending(&mut self, count: usize) {
        self.pending_pos += count;
        if self.pending_pos >= self.pending.len() {
            self.pending.clear();
            self.pending_pos = 0;
        }
    }
}

impl<S: Read + Write> FramedStream<S> {
    /// Writes one bounded JSON frame.
    pub fn write_frame<T: Serialize>(
        &mut self,
        value: &T,
        max_bytes: usize,
    ) -> Result<(), IpcError> {
        write_json(&mut self.stream, value, max_bytes)
    }

    /// Reads one bounded JSON frame directly without modifying socket timeouts.
    pub fn read_frame<T: DeserializeOwned>(
        &mut self,
        max_bytes: usize,
    ) -> Result<Option<T>, IpcError> {
        read_json(&mut self.stream, max_bytes)
    }
}

impl<S: Read + Write + StreamTimeout> FramedStream<S> {
    /// Sets both read and write socket timeouts and updates the frame deadline.
    pub fn set_timeouts(&mut self, timeout: Duration) -> Result<(), IpcError> {
        self.frame_timeout = timeout;
        self.stream.set_stream_read_timeout(Some(timeout))?;
        self.stream.set_stream_write_timeout(Some(timeout))?;
        self.known_read_timeout = Some(Some(timeout));
        Ok(())
    }

    /// Extends the per-request I/O bound for long-running operations.
    pub fn use_long_request_timeout(&mut self) -> Result<(), IpcError> {
        self.set_timeouts(REQUEST_TIMEOUT)
    }

    /// Reads one bounded JSON frame within a total monotonic `budget`.
    pub fn read_frame_with_deadline<T: DeserializeOwned>(
        &self,
        budget: Duration,
        max_bytes: usize,
    ) -> Result<Option<T>, IpcError> {
        read_json(&mut DeadlineReader::new(&self.stream, budget), max_bytes)
    }

    /// Reads one bounded JSON frame using a single buffered read fast path when
    /// the entire frame fits within `FRAME_BUF_INITIAL`, falling back to
    /// `DeadlineReader` for larger or fragmented frames.
    fn read_frame_buffered<T: DeserializeOwned>(
        &mut self,
        budget: Duration,
        max_bytes: usize,
        idle_wait: bool,
    ) -> Result<Option<T>, IpcError> {
        // Fast path: if pipelined bytes already hold a complete frame, decode directly.
        if self.pending_slice().len() >= PREFIX_LEN {
            let prefix = [
                self.pending[self.pending_pos],
                self.pending[self.pending_pos + 1],
                self.pending[self.pending_pos + 2],
                self.pending[self.pending_pos + 3],
            ];
            let length = u32::from_be_bytes(prefix) as usize;
            if length > max_bytes {
                return Err(IpcError::FrameTooLarge { limit: max_bytes });
            }
            let total = PREFIX_LEN.saturating_add(length);
            if self.pending_slice().len() >= total {
                let start = self.pending_pos + PREFIX_LEN;
                let end = start + length;
                let value = serde_json::from_slice(&self.pending[start..end])
                    .map(Some)
                    .map_err(|error| IpcError::Protocol(error.to_string()));
                self.consume_pending(total);
                return value;
            }
        }

        // First read: either infinite idle wait (server between requests) or
        // bounded deadline read (client waiting for response).
        let mut stack_buf = [0_u8; FRAME_BUF_INITIAL];
        let initial_bytes: &[u8] = if !self.pending_slice().is_empty() {
            // Drain any short leftover prefix (< 4 bytes or partial body) first.
            &[]
        } else if idle_wait {
            if self.known_read_timeout != Some(None) {
                self.stream.set_stream_read_timeout(None)?;
                self.known_read_timeout = Some(None);
            }
            let count = loop {
                match self.stream.read(&mut stack_buf) {
                    Ok(count) => break count,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error.into()),
                }
            };
            if count == 0 {
                return Ok(None);
            }
            &stack_buf[..count]
        } else {
            let configured = self.known_read_timeout.flatten();
            let mut reader =
                DeadlineReader::with_configured_timeout(&self.stream, budget, configured);
            let count = loop {
                match reader.read(&mut stack_buf) {
                    Ok(count) => break count,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(error) => {
                        if reader.touched_timeout() {
                            self.known_read_timeout = None;
                        }
                        return Err(error.into());
                    }
                }
            };
            if reader.touched_timeout() {
                self.known_read_timeout = None;
            }
            if count == 0 {
                return Ok(None);
            }
            &stack_buf[..count]
        };

        // Single-read fast path: entire frame arrived in `initial_bytes`!
        if self.pending_slice().is_empty() && initial_bytes.len() >= PREFIX_LEN {
            let prefix = [
                initial_bytes[0],
                initial_bytes[1],
                initial_bytes[2],
                initial_bytes[3],
            ];
            let length = u32::from_be_bytes(prefix) as usize;
            if length > max_bytes {
                return Err(IpcError::FrameTooLarge { limit: max_bytes });
            }
            let total = PREFIX_LEN.saturating_add(length);
            if initial_bytes.len() >= total {
                if initial_bytes.len() > total {
                    self.pending.clear();
                    self.pending_pos = 0;
                    self.pending.extend_from_slice(&initial_bytes[total..]);
                }
                return serde_json::from_slice(&initial_bytes[PREFIX_LEN..total])
                    .map(Some)
                    .map_err(|error| IpcError::Protocol(error.to_string()));
            }
        }

        // Multi-chunk / fragmented frame: combine any buffered prefix bytes with
        // a monotonic `DeadlineReader` for the remainder of this frame.
        let mut head = Vec::with_capacity(self.pending_slice().len() + initial_bytes.len());
        if !self.pending_slice().is_empty() {
            head.extend_from_slice(self.pending_slice());
            self.pending.clear();
            self.pending_pos = 0;
        }
        head.extend_from_slice(initial_bytes);

        let configured = if idle_wait {
            None
        } else {
            self.known_read_timeout.flatten()
        };
        let mut reader = DeadlineReader::with_configured_timeout(&self.stream, budget, configured);
        let result = read_json(&mut head.as_slice().chain(&mut reader), max_bytes);
        if reader.touched_timeout() {
            self.known_read_timeout = None;
        }
        result
    }

    /// Performs the server-side bounded handshake and optional constant-time token verification.
    pub fn accept_handshake(
        stream: S,
        expected_token: Option<&str>,
    ) -> Result<(Self, Handshake), IpcError> {
        let mut framed = Self::new(stream);
        framed.set_timeouts(FRAME_TIMEOUT)?;
        let handshake = framed
            .read_frame_with_deadline::<Handshake>(FRAME_TIMEOUT, MAX_HANDSHAKE_BYTES)
            .map_err(|error| match error {
                IpcError::Protocol(_) => IpcError::Protocol("invalid handshake".to_owned()),
                other => other,
            })?
            .ok_or_else(|| IpcError::Protocol("missing handshake".to_owned()))?;

        if let Some(expected) = expected_token {
            let token_ok = handshake
                .auth_token
                .as_deref()
                .is_some_and(|presented| constant_time_str_eq(presented, expected));
            if !token_ok {
                let _ = framed.write_frame(
                    &Response::error("unauthorized", "invalid or missing loopback IPC auth token"),
                    MAX_HANDSHAKE_BYTES,
                );
                return Err(IpcError::Protocol(
                    "invalid or missing loopback IPC auth token".to_owned(),
                ));
            }
        }

        if !matches!(handshake.version, LEGACY_VERSION | PROTOCOL_VERSION) {
            let peer = handshake.version;
            framed.write_frame(
                &Response::error(
                    "version_mismatch",
                    format!("host supports IPC protocols {LEGACY_VERSION} and {PROTOCOL_VERSION}"),
                ),
                MAX_HANDSHAKE_BYTES,
            )?;
            return Err(IpcError::VersionMismatch {
                local: PROTOCOL_VERSION,
                peer,
            });
        }

        framed.write_frame(
            &Response::Ready {
                version: handshake.version,
            },
            MAX_HANDSHAKE_BYTES,
        )?;
        Ok((framed, handshake))
    }

    /// Performs the client-side bounded handshake over `stream`.
    pub fn connect_handshake(stream: S, handshake: &Handshake) -> Result<Self, IpcError> {
        let mut framed = Self::new(stream);
        framed.set_timeouts(FRAME_TIMEOUT)?;
        let version_requested = handshake.version;
        framed.write_frame(handshake, MAX_HANDSHAKE_BYTES)?;
        match framed.read_frame_with_deadline::<Response>(FRAME_TIMEOUT, MAX_HANDSHAKE_BYTES)? {
            Some(Response::Ready { version }) if version == version_requested => Ok(framed),
            Some(Response::Ready { version }) => Err(IpcError::VersionMismatch {
                local: version_requested,
                peer: version,
            }),
            Some(Response::Error {
                code,
                message,
                hint,
            }) => Err(IpcError::Remote {
                code,
                message,
                hint,
            }),
            Some(_) => Err(IpcError::Protocol(
                "expected a handshake response".to_owned(),
            )),
            None => Err(IpcError::Protocol(
                "host closed during the handshake".to_owned(),
            )),
        }
    }

    /// Receives one server-side request (indefinite idle wait, bounded mid-frame).
    pub fn receive_request(&mut self) -> Result<Option<Request>, IpcError> {
        self.read_frame_buffered(FRAME_TIMEOUT, MAX_MESSAGE_BYTES, true)
    }

    /// Sends one server-side response.
    pub fn respond(&mut self, response: &Response) -> Result<(), IpcError> {
        self.write_frame(response, MAX_MESSAGE_BYTES)
    }

    /// Sends one client-side request and waits for its bounded response.
    pub fn request(&mut self, request: &Request) -> Result<Response, IpcError> {
        self.write_frame(request, MAX_MESSAGE_BYTES)?;
        match self.read_frame_buffered::<Response>(self.frame_timeout, MAX_MESSAGE_BYTES, false)? {
            Some(Response::Error {
                code,
                message,
                hint,
            }) => Err(IpcError::Remote {
                code,
                message,
                hint,
            }),
            Some(response) => Ok(response),
            None => Err(IpcError::Protocol(
                "host closed before responding".to_owned(),
            )),
        }
    }

    /// Sends a [`Request::Command`] and unwraps its JSON result payload.
    pub fn command_request(
        &mut self,
        workspace: Option<PathBuf>,
        command: impl Into<String>,
        args: serde_json::Value,
        client_name: Option<String>,
        mode: Option<String>,
    ) -> Result<serde_json::Value, IpcError> {
        match self.request(&Request::Command {
            workspace,
            command: command.into(),
            args,
            client: client_name,
            mode,
        })? {
            Response::CommandResult { data } => Ok(data),
            _ => Err(IpcError::Protocol(
                "expected a command_result response".to_owned(),
            )),
        }
    }
}

/// An accepted, authenticated local IPC connection over any framed stream.
#[derive(Debug)]
pub struct FramedConnection<S> {
    framed: FramedStream<S>,
    kind: ClientKind,
    workspace: Option<PathBuf>,
}

impl<S: Read + Write + StreamTimeout> FramedConnection<S> {
    /// Performs server-side handshake and wraps the authenticated connection.
    pub fn accept(stream: S, expected_token: Option<&str>) -> Result<Self, IpcError> {
        let (framed, handshake) = FramedStream::accept_handshake(stream, expected_token)?;
        Ok(Self {
            framed,
            kind: handshake.kind,
            workspace: handshake.workspace,
        })
    }

    /// The role negotiated during the handshake.
    #[must_use]
    pub const fn kind(&self) -> ClientKind {
        self.kind
    }

    /// The canonical workspace requested by a CLI client.
    #[must_use]
    pub fn workspace(&self) -> Option<&Path> {
        self.workspace.as_deref()
    }

    /// Receives one request, or `None` after clean EOF.
    pub fn receive(&mut self) -> Result<Option<Request>, IpcError> {
        self.framed.receive_request()
    }

    /// Sends one response.
    pub fn respond(&mut self, response: &Response) -> Result<(), IpcError> {
        self.framed.respond(response)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn frames_round_trip_and_stop_at_clean_eof() {
        let mut bytes = Vec::new();
        write_json(&mut bytes, &"中文🙂", 128).expect("write");
        write_json(&mut bytes, &42_u64, 128).expect("write");
        let mut input = Cursor::new(bytes);
        assert_eq!(
            read_json::<String>(&mut input, 128).expect("first"),
            Some("中文🙂".to_owned())
        );
        assert_eq!(read_json::<u64>(&mut input, 128).expect("second"), Some(42));
        assert_eq!(read_json::<u64>(&mut input, 128).expect("eof"), None);
    }

    #[test]
    fn framed_stream_generic_read_write_round_trips() {
        let mut framed = FramedStream::new(Cursor::new(Vec::<u8>::new()));
        framed.write_frame(&"hello-中文", 128).expect("write");
        framed.write_frame(&99_u32, 128).expect("write");
        framed.get_mut().set_position(0);
        assert_eq!(
            framed.read_frame::<String>(128).expect("read"),
            Some("hello-中文".to_owned())
        );
        assert_eq!(framed.read_frame::<u32>(128).expect("read"), Some(99));
        assert_eq!(framed.read_frame::<u32>(128).expect("eof"), None);
    }

    #[test]
    fn oversized_frames_are_rejected_before_allocation() {
        let mut bytes = Vec::new();
        write_json(&mut bytes, &"too long", 4).expect_err("limit");
        assert!(
            bytes.is_empty(),
            "an oversized value writes no partial frame"
        );

        let mut input = Cursor::new(1024_u32.to_be_bytes());
        assert!(matches!(
            read_json::<String>(&mut input, 16),
            Err(IpcError::FrameTooLarge { limit: 16 })
        ));
    }

    #[test]
    fn encoding_stops_at_the_limit_without_building_the_whole_value() {
        let huge = vec!["x".repeat(1 << 20); 64];
        let mut bytes = Vec::new();
        assert!(matches!(
            write_json(&mut bytes, &huge, 1024),
            Err(IpcError::FrameTooLarge { limit: 1024 })
        ));
        assert!(bytes.is_empty());
        write_json(&mut bytes, &"x".repeat(10), 12).expect("exactly at the limit");
    }

    #[test]
    fn truncated_and_malformed_frames_do_not_pass_as_eof() {
        assert!(read_json::<String>(&mut Cursor::new(vec![0, 0]), 16).is_err());
        assert!(read_json::<String>(&mut Cursor::new(vec![0, 0, 0, 1, b'x']), 16).is_err());
    }
}
