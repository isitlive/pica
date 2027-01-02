//! Thin std-only live-first CLI launcher shim (`pica-cli-shim`).
//!
//! For live control-plane commands on Unix, speaks Pica's length-prefixed JSON
//! IPC protocol (`pica-ipc` v2) directly over the running desktop's `desktop.sock`
//! in <1 ms without loading the ~150 MiB Rune/desktop binary. For headless,
//! offline, non-fast-path commands, or on Windows, falls back seamlessly to
//! spawning the sibling `pica-desktop --cli ...` executable.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    #[cfg(unix)]
    if let Some(code) = unix_live_fast_path::try_dispatch_live() {
        return code;
    }
    spawn_desktop_cli()
}

fn spawn_desktop_cli() -> ExitCode {
    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => {
            eprintln!("pica: failed to locate executable: {err}");
            return ExitCode::FAILURE;
        }
    };
    let target_name = if cfg!(windows) {
        "pica-desktop.exe"
    } else {
        "pica-desktop"
    };
    let target = exe.with_file_name(target_name);
    match Command::new(&target)
        .arg("--cli")
        .args(std::env::args_os().skip(1))
        .status()
    {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            None => ExitCode::FAILURE,
        },
        Err(err) => {
            eprintln!("pica: failed to launch {}: {err}", target.display());
            ExitCode::FAILURE
        }
    }
}

#[cfg(unix)]
mod unix_live_fast_path {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::time::Duration;

    const MAX_FRAME_BYTES: usize = 32 << 20;
    const IO_TIMEOUT: Duration = Duration::from_secs(30);

    pub(super) fn try_dispatch_live() -> Option<ExitCode> {
        let raw_args: Vec<String> = std::env::args().skip(1).collect();
        if raw_args.is_empty()
            || raw_args.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "--headless" | "--help" | "-h" | "--version" | "-V"
                )
            })
        {
            return None;
        }
        let req = parse_fast_live_command(&raw_args)?;
        let socket_path = resolve_socket_path(req.ipc_dir.as_deref())?;
        let data_json = send_live_ipc(
            &socket_path,
            req.workspace.as_deref(),
            &req.command,
            &req.args_json,
            req.client.as_deref(),
        )?;
        let mut stdout = std::io::stdout().lock();
        if req.plain_text_field {
            let text = extract_json_string_field(&data_json, "text")?;
            stdout.write_all(text.as_bytes()).ok()?;
            if !text.ends_with('\n') {
                stdout.write_all(b"\n").ok()?;
            }
        } else {
            stdout.write_all(data_json.as_bytes()).ok()?;
            if !data_json.ends_with('\n') {
                stdout.write_all(b"\n").ok()?;
            }
        }
        stdout.flush().ok()?;
        Some(ExitCode::SUCCESS)
    }

    pub(super) struct FastLiveRequest {
        pub(super) ipc_dir: Option<PathBuf>,
        pub(super) workspace: Option<PathBuf>,
        pub(super) command: String,
        pub(super) args_json: String,
        pub(super) client: Option<String>,
        pub(super) plain_text_field: bool,
    }

    pub(super) fn parse_fast_live_command(args: &[String]) -> Option<FastLiveRequest> {
        match args.first()?.as_str() {
            "status" => parse_status(args.get(1..)?),
            "call" => parse_call(args.get(1..)?),
            "doc" => parse_doc(args.get(1..)?),
            "ui" => parse_ui(args.get(1..)?),
            _ => None,
        }
    }

    fn parse_status(args: &[String]) -> Option<FastLiveRequest> {
        let mut json = false;
        let mut ipc_dir = None;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--json" => json = true,
                "--ipc-dir" => {
                    i += 1;
                    ipc_dir = Some(PathBuf::from(args.get(i)?));
                }
                "--workspace" => {
                    i += 1;
                    let _ = args.get(i)?;
                }
                _ => return None,
            }
            i += 1;
        }
        if !json {
            return None;
        }
        Some(FastLiveRequest {
            ipc_dir,
            workspace: None,
            command: "ui_status".to_owned(),
            args_json: "{}".to_owned(),
            client: Some("pica-cli".to_owned()),
            plain_text_field: false,
        })
    }

    fn parse_call(args: &[String]) -> Option<FastLiveRequest> {
        let mut command: Option<String> = None;
        let mut args_json = "{}".to_owned();
        let mut workspace: Option<PathBuf> = None;
        let mut ipc_dir: Option<PathBuf> = None;
        let mut client: Option<String> = None;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--stdio" | "--dry-run" | "--atomic" => return None,
                "--live" | "--json" => {}
                "--args-json" => {
                    i += 1;
                    args_json = args.get(i)?.clone();
                }
                "--workspace" => {
                    i += 1;
                    workspace = Some(PathBuf::from(args.get(i)?));
                }
                "--ipc-dir" => {
                    i += 1;
                    ipc_dir = Some(PathBuf::from(args.get(i)?));
                }
                "--client" => {
                    i += 1;
                    client = Some(args.get(i)?.clone());
                }
                other if !other.starts_with('-') && command.is_none() => {
                    command = Some(other.to_owned());
                }
                _ => return None,
            }
            i += 1;
        }
        let command = command?;
        let trimmed = args_json.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return None;
        }
        let hint = if matches!(
            command.as_str(),
            "ui_status" | "ui_open" | "ui_focus" | "ui_audit" | "ui_reload_settings"
        ) {
            None
        } else {
            Some(canonical_ws(workspace.as_deref()))
        };
        Some(FastLiveRequest {
            ipc_dir,
            workspace: hint,
            command,
            args_json: trimmed.to_owned(),
            client: client.or_else(|| Some("pica-cli".to_owned())),
            plain_text_field: false,
        })
    }

    fn parse_ui(args: &[String]) -> Option<FastLiveRequest> {
        let mut sub: Option<&str> = None;
        let mut workspace: Option<PathBuf> = None;
        let mut ipc_dir: Option<PathBuf> = None;
        let mut client: Option<String> = None;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--live" | "--json" => {}
                "--workspace" => {
                    i += 1;
                    workspace = Some(PathBuf::from(args.get(i)?));
                }
                "--ipc-dir" => {
                    i += 1;
                    ipc_dir = Some(PathBuf::from(args.get(i)?));
                }
                "--client" => {
                    i += 1;
                    client = Some(args.get(i)?.clone());
                }
                other @ ("audit" | "context" | "changes") if sub.is_none() => sub = Some(other),
                _ => return None,
            }
            i += 1;
        }
        let (command, needs_ws) = match sub? {
            "audit" => ("ui_audit", false),
            "context" => ("editor_get_context", true),
            "changes" => ("ui_changes_list", true),
            _ => return None,
        };
        Some(FastLiveRequest {
            ipc_dir,
            workspace: needs_ws.then(|| canonical_ws(workspace.as_deref())),
            command: command.to_owned(),
            args_json: "{}".to_owned(),
            client: client.or_else(|| Some("pica-cli".to_owned())),
            plain_text_field: false,
        })
    }

    fn parse_doc(args: &[String]) -> Option<FastLiveRequest> {
        let mut sub: Option<&str> = None;
        let mut path: Option<String> = None;
        let mut json = false;
        let mut section: Option<String> = None;
        let mut block_ref: Option<String> = None;
        let mut start_line: Option<u64> = None;
        let mut end_line: Option<u64> = None;
        let mut workspace: Option<PathBuf> = None;
        let mut ipc_dir: Option<PathBuf> = None;
        let mut client: Option<String> = None;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--live" => {}
                "--json" => json = true,
                "--workspace" => {
                    i += 1;
                    workspace = Some(PathBuf::from(args.get(i)?));
                }
                "--ipc-dir" => {
                    i += 1;
                    ipc_dir = Some(PathBuf::from(args.get(i)?));
                }
                "--client" => {
                    i += 1;
                    client = Some(args.get(i)?.clone());
                }
                "--section" => {
                    i += 1;
                    section = Some(args.get(i)?.clone());
                }
                "--block-ref" => {
                    i += 1;
                    block_ref = Some(args.get(i)?.clone());
                }
                "--start-line" => {
                    i += 1;
                    start_line = Some(args.get(i)?.parse().ok()?);
                }
                "--end-line" => {
                    i += 1;
                    end_line = Some(args.get(i)?.parse().ok()?);
                }
                other @ ("read" | "outline") if sub.is_none() => sub = Some(other),
                other if !other.starts_with('-') && sub.is_some() && path.is_none() => {
                    path = Some(other.to_owned());
                }
                _ => return None,
            }
            i += 1;
        }
        let sub = sub?;
        let path = path?;
        let ws = canonical_ws(workspace.as_deref());
        match sub {
            "outline" if json && section.is_none() && block_ref.is_none() => {
                let mut payload = String::from("{\"path\":");
                push_json_string(&mut payload, &path);
                payload.push('}');
                Some(FastLiveRequest {
                    ipc_dir,
                    workspace: Some(ws),
                    command: "doc_outline".to_owned(),
                    args_json: payload,
                    client: client.or_else(|| Some("pica-cli".to_owned())),
                    plain_text_field: false,
                })
            }
            "read" => {
                if start_line.is_some() != end_line.is_some() {
                    return None;
                }
                let mut payload = String::from("{\"path\":");
                push_json_string(&mut payload, &path);
                if let Some(sec) = section {
                    payload.push_str(",\"section_slug\":");
                    push_json_string(&mut payload, &sec);
                }
                if let Some(br) = block_ref {
                    payload.push_str(",\"block_ref\":");
                    push_json_string(&mut payload, &br);
                }
                if let (Some(s), Some(e)) = (start_line, end_line) {
                    payload.push_str(&format!(",\"line_range\":{{\"start\":{s},\"end\":{e}}}"));
                }
                if !json {
                    payload.push_str(",\"include_blocks\":false");
                }
                payload.push('}');
                Some(FastLiveRequest {
                    ipc_dir,
                    workspace: Some(ws),
                    command: "doc_read".to_owned(),
                    args_json: payload,
                    client: client.or_else(|| Some("pica-cli".to_owned())),
                    plain_text_field: !json,
                })
            }
            _ => None,
        }
    }

    fn canonical_ws(explicit: Option<&Path>) -> PathBuf {
        let base = explicit.unwrap_or_else(|| Path::new("."));
        std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf())
    }

    fn resolve_socket_path(explicit_ipc_dir: Option<&Path>) -> Option<PathBuf> {
        let dir = if let Some(dir) = explicit_ipc_dir {
            dir.to_path_buf()
        } else if let Some(env_dir) = std::env::var_os("PICA_IPC_DIR")
            && !env_dir.is_empty()
        {
            PathBuf::from(env_dir)
        } else if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
            && !runtime.is_empty()
        {
            PathBuf::from(runtime).join("pica")
        } else {
            use std::os::unix::fs::MetadataExt as _;
            let uid = std::fs::metadata("/proc/self")
                .or_else(|_| std::fs::metadata(std::env::temp_dir()))
                .ok()?
                .uid();
            std::env::temp_dir().join(format!("pica-{uid}"))
        };
        Some(dir.join("desktop.sock"))
    }

    pub(super) fn send_live_ipc(
        socket_path: &Path,
        workspace: Option<&Path>,
        command: &str,
        args_json: &str,
        client: Option<&str>,
    ) -> Option<String> {
        let mut stream = UnixStream::connect(socket_path).ok()?;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

        let mut hs = String::from("{\"version\":2,\"kind\":\"cli\",\"workspace\":");
        match workspace.and_then(Path::to_str) {
            Some(ws) => push_json_string(&mut hs, ws),
            None => hs.push_str("null"),
        }
        hs.push('}');
        write_frame(&mut stream, hs.as_bytes()).ok()?;

        let ready = read_frame(&mut stream).ok()?;
        if !ready.contains("\"type\":\"ready\"") && !ready.contains("\"type\": \"ready\"") {
            return None;
        }

        let mut req = String::from("{\"type\":\"command\"");
        if let Some(ws) = workspace.and_then(Path::to_str) {
            req.push_str(",\"workspace\":");
            push_json_string(&mut req, ws);
        }
        req.push_str(",\"command\":");
        push_json_string(&mut req, command);
        req.push_str(",\"args\":");
        req.push_str(args_json);
        if let Some(client) = client {
            req.push_str(",\"client\":");
            push_json_string(&mut req, client);
        }
        req.push('}');
        write_frame(&mut stream, req.as_bytes()).ok()?;

        let reply = read_frame(&mut stream).ok()?;
        extract_command_result_data(&reply)
    }

    fn write_frame(stream: &mut UnixStream, body: &[u8]) -> std::io::Result<()> {
        let len = u32::try_from(body.len()).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "frame too large")
        })?;
        let mut buf = Vec::with_capacity(4 + body.len());
        buf.extend_from_slice(&len.to_be_bytes());
        buf.extend_from_slice(body);
        stream.write_all(&buf)?;
        stream.flush()
    }

    fn read_frame(stream: &mut UnixStream) -> std::io::Result<String> {
        let mut prefix = [0_u8; 4];
        stream.read_exact(&mut prefix)?;
        let len = u32::from_be_bytes(prefix) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "frame too large",
            ));
        }
        let mut body = vec![0_u8; len];
        stream.read_exact(&mut body)?;
        String::from_utf8(body)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
    }

    pub(super) fn push_json_string(out: &mut String, s: &str) {
        out.push('"');
        for ch in s.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => {
                    use std::fmt::Write as _;
                    let _ = write!(out, "\\u{:04x}", c as u32);
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }

    /// Extracts the raw JSON value of `"data"` from a `Response::CommandResult`
    /// (`{"type":"command_result","data":...}`). Returns `None` on errors so the
    /// shim falls back to the full CLI for structured error formatting/fallback.
    pub(super) fn extract_command_result_data(reply: &str) -> Option<String> {
        let trimmed = reply.trim();
        let bytes = trimmed.as_bytes();
        if bytes.first() != Some(&b'{') || bytes.last() != Some(&b'}') {
            return None;
        }
        let mut is_command_result = false;
        let mut data_slice: Option<&str> = None;
        let mut pos = 1;
        while pos < bytes.len() - 1 {
            skip_ws(bytes, &mut pos);
            if pos >= bytes.len() - 1 || bytes[pos] == b'}' {
                break;
            }
            let (key, next) = parse_json_string(trimmed, pos)?;
            pos = next;
            skip_ws(bytes, &mut pos);
            if bytes.get(pos) != Some(&b':') {
                return None;
            }
            pos += 1;
            skip_ws(bytes, &mut pos);
            let val_start = pos;
            let val_end = skip_json_value(bytes, pos)?;
            let val_raw = &trimmed[val_start..val_end];
            if key == "type" && val_raw == "\"command_result\"" {
                is_command_result = true;
            } else if key == "data" {
                data_slice = Some(val_raw);
            }
            pos = val_end;
            skip_ws(bytes, &mut pos);
            if bytes.get(pos) == Some(&b',') {
                pos += 1;
            }
        }
        if is_command_result {
            data_slice.map(str::to_owned)
        } else {
            None
        }
    }

    pub(super) fn extract_json_string_field(obj_json: &str, wanted: &str) -> Option<String> {
        let trimmed = obj_json.trim();
        let bytes = trimmed.as_bytes();
        if bytes.first() != Some(&b'{') || bytes.last() != Some(&b'}') {
            return None;
        }
        let mut pos = 1;
        while pos < bytes.len() - 1 {
            skip_ws(bytes, &mut pos);
            if pos >= bytes.len() - 1 || bytes[pos] == b'}' {
                break;
            }
            let (key, next) = parse_json_string(trimmed, pos)?;
            pos = next;
            skip_ws(bytes, &mut pos);
            if bytes.get(pos) != Some(&b':') {
                return None;
            }
            pos += 1;
            skip_ws(bytes, &mut pos);
            if key == wanted {
                let (val, _) = parse_json_string(trimmed, pos)?;
                return Some(val);
            }
            pos = skip_json_value(bytes, pos)?;
            skip_ws(bytes, &mut pos);
            if bytes.get(pos) == Some(&b',') {
                pos += 1;
            }
        }
        None
    }

    fn skip_ws(bytes: &[u8], pos: &mut usize) {
        while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\r' | b'\n') {
            *pos += 1;
        }
    }

    fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
        match *bytes.get(start)? {
            b'"' => skip_json_string(bytes, start),
            b'{' | b'[' => {
                let mut depth = 0usize;
                let mut i = start;
                while i < bytes.len() {
                    match bytes[i] {
                        b'"' => i = skip_json_string(bytes, i)?,
                        b'{' | b'[' => {
                            depth += 1;
                            i += 1;
                        }
                        b'}' | b']' => {
                            depth = depth.checked_sub(1)?;
                            i += 1;
                            if depth == 0 {
                                return Some(i);
                            }
                        }
                        _ => i += 1,
                    }
                }
                None
            }
            _ => {
                let mut i = start;
                while i < bytes.len()
                    && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
                {
                    i += 1;
                }
                (i > start).then_some(i)
            }
        }
    }

    fn skip_json_string(bytes: &[u8], start: usize) -> Option<usize> {
        if bytes.get(start) != Some(&b'"') {
            return None;
        }
        let mut i = start + 1;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'"' => return Some(i + 1),
                _ => i += 1,
            }
        }
        None
    }

    fn parse_json_string(input: &str, start: usize) -> Option<(String, usize)> {
        let bytes = input.as_bytes();
        if bytes.get(start) != Some(&b'"') {
            return None;
        }
        let mut out = String::new();
        let mut i = start + 1;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => return Some((out, i + 1)),
                b'\\' => {
                    i += 1;
                    match *bytes.get(i)? {
                        b'"' => {
                            out.push('"');
                            i += 1;
                        }
                        b'\\' => {
                            out.push('\\');
                            i += 1;
                        }
                        b'/' => {
                            out.push('/');
                            i += 1;
                        }
                        b'b' => {
                            out.push('\u{08}');
                            i += 1;
                        }
                        b'f' => {
                            out.push('\u{0C}');
                            i += 1;
                        }
                        b'n' => {
                            out.push('\n');
                            i += 1;
                        }
                        b'r' => {
                            out.push('\r');
                            i += 1;
                        }
                        b't' => {
                            out.push('\t');
                            i += 1;
                        }
                        b'u' => {
                            let hex = input.get(i + 1..i + 5)?;
                            let code = u16::from_str_radix(hex, 16).ok()?;
                            i += 5;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // UTF-16 surrogate pair
                                if bytes.get(i) != Some(&b'\\') || bytes.get(i + 1) != Some(&b'u') {
                                    return None;
                                }
                                let lo_hex = input.get(i + 2..i + 6)?;
                                let lo = u16::from_str_radix(lo_hex, 16).ok()?;
                                if !(0xDC00..=0xDFFF).contains(&lo) {
                                    return None;
                                }
                                i += 6;
                                let combined = 0x10000
                                    + ((u32::from(code) - 0xD800) << 10)
                                    + (u32::from(lo) - 0xDC00);
                                out.push(char::from_u32(combined)?);
                            } else {
                                out.push(char::from_u32(u32::from(code))?);
                            }
                        }
                        _ => return None,
                    }
                }
                _ => {
                    let ch = input[i..].chars().next()?;
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
        }
        None
    }

    #[cfg(test)]
    mod tests {
        use std::os::unix::net::UnixListener;

        use super::*;

        #[test]
        fn extracts_command_result_data_and_string_fields() {
            let reply = r#"{"type":"command_result","data":{"text":"hello \"中文\" \uD83D\uDE42\n","revision":3}}"#;
            let data = extract_command_result_data(reply).expect("data");
            assert_eq!(
                extract_json_string_field(&data, "text").as_deref(),
                Some("hello \"中文\" 🙂\n")
            );
            assert!(
                extract_command_result_data(r#"{"type":"error","code":"x","message":"y"}"#)
                    .is_none()
            );
        }

        #[test]
        fn direct_unix_ipc_round_trip_succeeds() {
            let dir = std::env::temp_dir().join(format!(
                "pica-shim-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            std::fs::create_dir_all(&dir).expect("mkdir");
            let sock = dir.join("desktop.sock");
            let listener = UnixListener::bind(&sock).expect("bind");

            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("accept");
                let hs = read_frame(&mut stream).expect("hs");
                assert!(hs.contains("\"version\":2"));
                write_frame(&mut stream, br#"{"type":"ready","version":2}"#).expect("ready");
                let req = read_frame(&mut stream).expect("req");
                assert!(req.contains("\"command\":\"ui_status\""));
                write_frame(
                    &mut stream,
                    br#"{"type":"command_result","data":{"live":true,"pid":42}}"#,
                )
                .expect("resp");
            });

            let data = send_live_ipc(&sock, None, "ui_status", "{}", Some("pica-cli"))
                .expect("live response");
            assert_eq!(data, r#"{"live":true,"pid":42}"#);
            server.join().expect("server");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
