//! Integration tests for local `127.0.0.1` HTTP `/v1/*`, `/v1/events` SSE,
//! scoped bearer tokens, `0600` discovery files, and secret redaction.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use pica_ipc::{
    ClientKind, Endpoint, Handshake, HttpDiscoveryRecord, HttpHandler, HttpRpcRequest,
    HttpServerConfig, LocalHttpServer, REDACTED_PLACEHOLDER, Redacted, ScopedTokens, SseEvent,
    TokenScope,
};
use serde_json::{Value, json};

struct TestHandler;

impl HttpHandler for TestHandler {
    fn status(&self, scope: TokenScope) -> Value {
        json!({
            "running": true,
            "scope": scope.as_str(),
            "token_count": 3,
            "auth_token": "super-secret-owner-token",
            "credentials": {
                "github_token": "ghp_live_secret_123",
                "password": "my-secret-password"
            },
            "nested": {
                "api_key": "sk-secret-999",
                "workspace": "/tmp/notes-中文"
            }
        })
    }

    fn rpc(&self, scope: TokenScope, request: HttpRpcRequest) -> Result<Value, (String, String)> {
        if request.command == "doc_missing" {
            return Err(("not_found".to_owned(), "document missing".to_owned()));
        }
        Ok(json!({
            "command": request.command,
            "scope": scope.as_str(),
            "args": request.args,
            "client_secret": "must-not-leak-in-rpc",
        }))
    }
}

struct RawHttpResponse {
    status: u16,
    headers: String,
    body: Value,
}

fn http_request(
    port: u16,
    method: &str,
    path: &str,
    auth_header: Option<&str>,
    body: Option<&[u8]>,
) -> RawHttpResponse {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect loopback HTTP");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .expect("write timeout");

    let payload = body.unwrap_or(&[]);
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n",
        payload.len()
    );
    if !payload.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(auth) = auth_header {
        req.push_str("Authorization: ");
        req.push_str(auth);
        req.push_str("\r\n");
    }
    req.push_str("Connection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).expect("write request");
    if !payload.is_empty() {
        stream.write_all(payload).expect("write body");
    }
    stream.flush().expect("flush");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8(raw).expect("utf8 http response");
    let (head, body_str) = text.split_once("\r\n\r\n").expect("http header separator");
    let status_line = head.lines().next().expect("status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("numeric status");
    let body: Value = serde_json::from_str(body_str).expect("json body");
    RawHttpResponse {
        status,
        headers: head.to_owned(),
        body,
    }
}

#[test]
fn loopback_http_auth_401_403_and_full_scope_matrix() {
    let dir = tempfile::tempdir().expect("tempdir");
    let endpoint = Endpoint::new(dir.path().join("ipc"));
    let discovery_path = endpoint.http_info_path();

    let server = LocalHttpServer::bind(
        HttpServerConfig {
            discovery_path: Some(discovery_path.clone()),
            ..HttpServerConfig::default()
        },
        TestHandler,
    )
    .expect("bind local http server");

    assert!(server.addr().ip().is_loopback());
    let port = server.port();
    assert!(port > 0);

    // Discovery file round-trips cleanly and points strictly to 127.0.0.1.
    let discovery = HttpDiscoveryRecord::read_from(&discovery_path).expect("read discovery");
    assert_eq!(discovery.host, "127.0.0.1");
    assert_eq!(discovery.port, port);
    assert_eq!(discovery.pid, std::process::id());

    let owner = format!("Bearer {}", discovery.tokens.token_for(TokenScope::Owner));
    let agent = format!("Bearer {}", discovery.tokens.token_for(TokenScope::Agent));
    let read_only = format!(
        "Bearer {}",
        discovery.tokens.token_for(TokenScope::ReadOnly)
    );
    let wrong = format!("Bearer {}", "ff".repeat(32));

    // 1. Missing, malformed, or wrong bearer tokens return 401 on every endpoint.
    for (method, path, body) in [
        ("GET", "/v1/health", None),
        ("GET", "/v1/status", None),
        ("GET", "/v1/events", None),
        (
            "POST",
            "/v1/rpc",
            Some(br#"{"command":"ui_status"}"#.as_slice()),
        ),
    ] {
        let missing = http_request(port, method, path, None, body);
        assert_eq!(missing.status, 401, "{method} {path} without token");
        assert!(missing.headers.contains("WWW-Authenticate: Bearer"));

        let bad_scheme = http_request(port, method, path, Some("Basic dXNlcjpwYXNz"), body);
        assert_eq!(bad_scheme.status, 401, "{method} {path} wrong scheme");

        let invalid = http_request(port, method, path, Some(&wrong), body);
        assert_eq!(invalid.status, 401, "{method} {path} wrong token");
    }

    // 2. ReadOnly token: GET /v1/health, GET /v1/status, read RPC allowed; mutating & admin RPCs -> 403.
    let health = http_request(port, "GET", "/v1/health", Some(&read_only), None);
    assert_eq!(health.status, 200);
    assert_eq!(health.body["ok"], true);
    assert_eq!(health.body["scope"], "read_only");

    let status = http_request(port, "GET", "/v1/status", Some(&read_only), None);
    assert_eq!(status.status, 200);
    assert_eq!(status.body["running"], true);
    assert_eq!(status.body["token_count"], 3);
    // Secret redaction in JSON status response.
    assert_eq!(status.body["auth_token"], REDACTED_PLACEHOLDER);
    assert_eq!(status.body["credentials"], REDACTED_PLACEHOLDER);
    assert_eq!(status.body["nested"]["api_key"], REDACTED_PLACEHOLDER);
    assert_eq!(status.body["nested"]["workspace"], "/tmp/notes-中文");

    let ro_read_rpc = http_request(
        port,
        "POST",
        "/v1/rpc",
        Some(&read_only),
        Some(br#"{"command":"doc_read","args":{"path":"note.md"}}"#),
    );
    assert_eq!(ro_read_rpc.status, 200);
    assert_eq!(ro_read_rpc.body["ok"], true);
    assert_eq!(ro_read_rpc.body["data"]["scope"], "read_only");
    assert_eq!(
        ro_read_rpc.body["data"]["client_secret"],
        REDACTED_PLACEHOLDER
    );

    let ro_mutate = http_request(
        port,
        "POST",
        "/v1/rpc",
        Some(&read_only),
        Some(br#"{"command":"doc_edit_section","args":{"path":"note.md"}}"#),
    );
    assert_eq!(ro_mutate.status, 403);
    assert_eq!(ro_mutate.body["error"]["code"], "forbidden");
    assert_eq!(ro_mutate.body["error"]["required_scope"], "agent");
    assert_eq!(ro_mutate.body["error"]["actual_scope"], "read_only");

    let ro_admin = http_request(
        port,
        "POST",
        "/v1/rpc",
        Some(&read_only),
        Some(br#"{"command":"daemon_stop","args":{}}"#),
    );
    assert_eq!(ro_admin.status, 403);
    assert_eq!(ro_admin.body["error"]["required_scope"], "owner");

    // 3. Agent token: can run workspace/doc mutations, rejected with 403 on owner-only commands.
    let agent_write = http_request(
        port,
        "POST",
        "/v1/rpc",
        Some(&agent),
        Some(br#"{"command":"doc_edit_section","args":{"path":"note.md"}}"#),
    );
    assert_eq!(agent_write.status, 200);
    assert_eq!(agent_write.body["data"]["scope"], "agent");

    for admin_cmd in ["daemon_stop", "ui_proposal_accept", "admin_reset"] {
        let body = format!(r#"{{"command":"{admin_cmd}","args":{{}}}}"#);
        let res = http_request(port, "POST", "/v1/rpc", Some(&agent), Some(body.as_bytes()));
        assert_eq!(res.status, 403, "agent must be blocked from {admin_cmd}");
        assert_eq!(res.body["error"]["required_scope"], "owner");
        assert_eq!(res.body["error"]["actual_scope"], "agent");
    }

    // 4. Owner token: allowed everywhere including owner/admin commands.
    let owner_admin = http_request(
        port,
        "POST",
        "/v1/rpc",
        Some(&owner),
        Some(br#"{"command":"daemon_stop","args":{}}"#),
    );
    assert_eq!(owner_admin.status, 200);
    assert_eq!(owner_admin.body["data"]["scope"], "owner");

    // 5. Unknown route -> 404; handler not_found -> 404.
    let not_found = http_request(port, "GET", "/v1/unknown", Some(&owner), None);
    assert_eq!(not_found.status, 404);
    let rpc_missing = http_request(
        port,
        "POST",
        "/v1/rpc",
        Some(&owner),
        Some(br#"{"command":"doc_missing","args":{}}"#),
    );
    assert_eq!(rpc_missing.status, 404);

    // 6. Clean shutdown removes the discovery file.
    server.shutdown();
    assert!(!discovery_path.exists());
}

#[cfg(unix)]
#[test]
fn discovery_file_and_parent_directory_have_private_unix_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let endpoint = Endpoint::new(dir.path().join("private-ipc"));
    let discovery_path = endpoint.http_info_path();

    let server = LocalHttpServer::bind(
        HttpServerConfig {
            discovery_path: Some(discovery_path.clone()),
            ..HttpServerConfig::default()
        },
        TestHandler,
    )
    .expect("bind");

    let dir_mode = std::fs::metadata(endpoint.directory())
        .expect("dir meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700, "IPC directory must be 0700");

    let file_mode = std::fs::metadata(&discovery_path)
        .expect("discovery meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(file_mode, 0o600, "HTTP discovery file must be 0600");

    drop(server);
    assert!(!discovery_path.exists());
}

#[test]
fn secrets_are_never_emitted_in_debug_output() {
    let tokens = ScopedTokens::generate().expect("generate tokens");
    let owner_raw = tokens.token_for(TokenScope::Owner).to_owned();
    let agent_raw = tokens.token_for(TokenScope::Agent).to_owned();
    let ro_raw = tokens.token_for(TokenScope::ReadOnly).to_owned();

    let hs = Handshake::new(ClientKind::Cli).with_auth_token(owner_raw.clone());
    let hs_dbg = format!("{hs:?}");
    assert!(hs_dbg.contains(REDACTED_PLACEHOLDER), "{hs_dbg}");
    assert!(!hs_dbg.contains(&owner_raw), "{hs_dbg}");

    let tokens_dbg = format!("{tokens:?}");
    assert!(tokens_dbg.contains(REDACTED_PLACEHOLDER), "{tokens_dbg}");
    for raw in [&owner_raw, &agent_raw, &ro_raw] {
        assert!(!tokens_dbg.contains(raw), "{tokens_dbg}");
    }

    let record = HttpDiscoveryRecord {
        version: 1,
        host: "127.0.0.1".to_owned(),
        port: 9999,
        pid: 42,
        tokens: tokens.clone(),
    };
    let rec_dbg = format!("{record:?}");
    assert!(rec_dbg.contains(REDACTED_PLACEHOLDER), "{rec_dbg}");
    for raw in [&owner_raw, &agent_raw, &ro_raw] {
        assert!(!rec_dbg.contains(raw), "{rec_dbg}");
    }

    let cfg = HttpServerConfig {
        tokens: Some(tokens.clone()),
        ..HttpServerConfig::default()
    };
    let cfg_dbg = format!("{cfg:?}");
    assert!(cfg_dbg.contains(REDACTED_PLACEHOLDER), "{cfg_dbg}");
    assert!(!cfg_dbg.contains(&owner_raw), "{cfg_dbg}");

    let server = LocalHttpServer::bind(cfg, TestHandler).expect("bind");
    let srv_dbg = format!("{server:?}");
    assert!(srv_dbg.contains(REDACTED_PLACEHOLDER), "{srv_dbg}");
    for raw in [&owner_raw, &agent_raw, &ro_raw] {
        assert!(!srv_dbg.contains(raw), "{srv_dbg}");
    }

    let redacted = Redacted::new("top-secret-key".to_owned());
    assert_eq!(format!("{redacted:?}"), REDACTED_PLACEHOLDER);
    assert_eq!(format!("{redacted}"), REDACTED_PLACEHOLDER);
}

fn drain_sse_frames(buf: &mut Vec<u8>) -> Vec<SseEvent> {
    let mut out = Vec::new();
    while let Some(pos) = buf.windows(2).position(|w| w == b"\n\n") {
        let frame = String::from_utf8(buf.drain(..pos + 2).collect()).expect("utf8 sse frame");
        let (mut event, mut id, mut retry_ms, mut data_lines) = (None, None, None, Vec::new());
        for line in frame.lines() {
            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            if let Some((k, v)) = line.split_once(':') {
                let v = v.strip_prefix(' ').unwrap_or(v);
                match k {
                    "event" => event = Some(v.to_owned()),
                    "id" => id = Some(v.to_owned()),
                    "retry" => retry_ms = v.parse().ok(),
                    "data" => data_lines.push(v),
                    _ => {}
                }
            }
        }
        if !data_lines.is_empty() {
            out.push(SseEvent {
                event,
                id,
                retry_ms,
                data: data_lines.join("\n"),
            });
        }
    }
    out
}

#[test]
fn live_sse_stream_delivers_events_and_cleans_up_on_disconnect() {
    let server = LocalHttpServer::bind(HttpServerConfig::default(), TestHandler).expect("bind");
    let port = server.port();
    let ro_token = server.tokens().token_for(TokenScope::ReadOnly).to_owned();

    // Connect a ReadOnly SSE subscriber to GET /v1/events.
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect sse");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let req = format!(
        "GET /v1/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {ro_token}\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).expect("write sse req");
    stream.flush().expect("flush");

    // Read response headers + initial `: connected\n\n` handshake.
    let mut raw = Vec::new();
    let mut buf = [0_u8; 512];
    let header_end = loop {
        let n = stream.read(&mut buf).expect("read sse head");
        assert!(n > 0, "SSE stream closed prematurely");
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };
    let head = std::str::from_utf8(&raw[..header_end]).expect("utf8 headers");
    assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
    assert!(head.contains("text/event-stream"), "{head}");

    // Wait briefly until subscriber is registered (already registered before headers).
    assert_eq!(server.broadcaster().subscriber_count(), 1);

    let mut sse_buf = raw[header_end + 4..].to_vec();
    let mut received = drain_sse_frames(&mut sse_buf);

    // Publish two live events (including multi-line UTF-8 / CJK / emoji).
    let ev1 = SseEvent::json("file_changed", &json!({ "path": "笔记🙂.md", "seq": 1 }))
        .expect("json event")
        .with_id("1");
    let ev2 = SseEvent::new("doc_saved", "line 1\nline 2 中文").with_id("2");

    assert_eq!(server.publish_event(ev1.clone()), 1);
    assert_eq!(server.publish_event(ev2.clone()), 1);

    let deadline = Instant::now() + Duration::from_secs(3);
    while received.len() < 2 && Instant::now() < deadline {
        let n = stream.read(&mut buf).expect("read sse event");
        assert!(n > 0, "unexpected EOF waiting for SSE events");
        sse_buf.extend_from_slice(&buf[..n]);
        received.extend(drain_sse_frames(&mut sse_buf));
    }

    assert_eq!(received.len(), 2, "expected both SSE events: {received:?}");
    assert_eq!(received[0], ev1);
    assert_eq!(received[1], ev2);

    // Close the client socket and verify clean subscriber disconnect!
    drop(stream);
    let disconnect_deadline = Instant::now() + Duration::from_secs(2);
    while server.broadcaster().subscriber_count() > 0 && Instant::now() < disconnect_deadline {
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(
        server.broadcaster().subscriber_count(),
        0,
        "server must unregister SSE subscriber cleanly after client disconnect"
    );

    server.shutdown();
}
