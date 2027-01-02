//! Native pure-Rust writers for HTML5, Markdown, Plain text, and Typst `.typ`
//! directly from Pica's Pandoc JSON AST (built from the `pica-markdown` CST).
//!
//! These eliminate Pandoc subprocess spawns completely for HTML, Static Sites,
//! Markdown, Plain text, Typst, and Stage-1 of PDF generation while keeping
//! the offline bundled Pandoc path intact for DOCX, EPUB, ODT, RTF, LaTeX,
//! and PPTX.

pub(crate) mod html;
pub(crate) mod markdown;
pub(crate) mod plain;
pub(crate) mod typst;

use std::fmt::Write as _;

use serde_json::Value;

use crate::ast::node::tag_of;
use crate::error::ExportError;
use crate::pandoc::{ExportFormat, ExportRequest};
use crate::runtime::ReadyRuntime;

/// Renders `request` into a UTF-8 output string using the native Rust writer
/// for `request.format`, or returns `Ok(None)` for formats handled by Pandoc.
pub(crate) fn render_native(
    runtime: &ReadyRuntime,
    request: &ExportRequest<'_>,
) -> Result<Option<String>, ExportError> {
    match request.format {
        ExportFormat::Html => Ok(Some(html::render(request)?)),
        ExportFormat::Markdown => Ok(Some(markdown::render(request))),
        ExportFormat::Plain => Ok(Some(plain::render(request))),
        ExportFormat::Typst => Ok(Some(typst::render(runtime, request, request.standalone)?)),
        ExportFormat::Pdf => Ok(Some(typst::render(runtime, request, true)?)),
        ExportFormat::Docx
        | ExportFormat::Epub
        | ExportFormat::Odt
        | ExportFormat::Rtf
        | ExportFormat::Latex
        | ExportFormat::Pptx => Ok(None),
    }
}

/// Extracts `(id, classes, key-value pairs)` from a Pandoc `Attr` array.
pub(crate) struct AttrRef<'a> {
    pub id: &'a str,
    pub classes: Vec<&'a str>,
    pub pairs: Vec<(&'a str, &'a str)>,
}

pub(crate) fn parse_attr(value: &Value) -> AttrRef<'_> {
    let Some(arr) = value.as_array() else {
        return AttrRef {
            id: "",
            classes: Vec::new(),
            pairs: Vec::new(),
        };
    };
    let id = arr.first().and_then(Value::as_str).unwrap_or("");
    let classes = arr
        .get(1)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let pairs = arr
        .get(2)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|pair| {
                    let pair = pair.as_array()?;
                    Some((pair.first()?.as_str()?, pair.get(1)?.as_str()?))
                })
                .collect()
        })
        .unwrap_or_default();
    AttrRef { id, classes, pairs }
}

/// Extracts plain text from an array of Pandoc inline values.
pub(crate) fn inlines_plain_text(inlines: &[Value]) -> String {
    let mut out = String::new();
    collect_plain_inlines(inlines, &mut out);
    out
}

fn collect_plain_inlines(inlines: &[Value], out: &mut String) {
    for item in inlines {
        match tag_of(item) {
            Some("Str") => {
                if let Some(s) = item.get("c").and_then(Value::as_str) {
                    out.push_str(s);
                }
            }
            Some("Space" | "SoftBreak") => out.push(' '),
            Some("LineBreak") => out.push('\n'),
            Some("Code") => {
                if let Some(code) = item.pointer("/c/1").and_then(Value::as_str) {
                    out.push_str(code);
                }
            }
            Some("Math") => {
                if let Some(tex) = item.pointer("/c/1").and_then(Value::as_str) {
                    out.push_str(tex);
                }
            }
            Some("Emph" | "Strong" | "Strikeout" | "Superscript" | "Subscript" | "SmallCaps") => {
                if let Some(children) = item.get("c").and_then(Value::as_array) {
                    collect_plain_inlines(children, out);
                }
            }
            Some("Link" | "Image" | "Span") => {
                if let Some(children) = item.pointer("/c/1").and_then(Value::as_array) {
                    collect_plain_inlines(children, out);
                }
            }
            Some("Quoted") => {
                if let Some(children) = item.pointer("/c/1").and_then(Value::as_array) {
                    collect_plain_inlines(children, out);
                }
            }
            _ => {}
        }
    }
}

/// Reads a Pandoc `MetaValue` as a plain string if possible.
pub(crate) fn meta_plain_string(value: &Value) -> Option<String> {
    match tag_of(value) {
        Some("MetaString") => value.get("c").and_then(Value::as_str).map(str::to_owned),
        Some("MetaBool") => value
            .get("c")
            .and_then(Value::as_bool)
            .map(|b| b.to_string()),
        Some("MetaInlines") => value
            .get("c")
            .and_then(Value::as_array)
            .map(|items| inlines_plain_text(items)),
        Some("MetaBlocks") => {
            let blocks = value.get("c").and_then(Value::as_array)?;
            let mut buf = String::new();
            for block in blocks {
                if let Some(inlines) = block.get("c").and_then(Value::as_array) {
                    if !buf.is_empty() {
                        buf.push(' ');
                    }
                    collect_plain_inlines(inlines, &mut buf);
                }
            }
            Some(buf)
        }
        _ => None,
    }
}

/// Extracts a list of plain strings from a `MetaString` or `MetaList`.
pub(crate) fn meta_string_list(value: &Value) -> Vec<String> {
    match tag_of(value) {
        Some("MetaList") => value
            .get("c")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(meta_plain_string).collect())
            .unwrap_or_default(),
        _ => meta_plain_string(value).into_iter().collect(),
    }
}

/// Looks up a metadata key from `request.metadata` (CLI/request overrides) or
/// `document.meta`.
pub(crate) fn lookup_meta(request: &ExportRequest<'_>, key: &str) -> Option<String> {
    if let Some((_, val)) = request.metadata.iter().rev().find(|(k, _)| k == key) {
        return Some(val.clone());
    }
    request
        .document
        .as_value()
        .get("meta")
        .and_then(|m| m.get(key))
        .and_then(meta_plain_string)
}

/// Validates metadata keys just as `pandoc_args` does (non-empty, no `'='`).
pub(crate) fn validate_metadata(request: &ExportRequest<'_>) -> Result<(), ExportError> {
    for (key, _) in request.metadata {
        if key.is_empty() || key.contains('=') {
            return Err(ExportError::invalid_argument(format!(
                "metadata key {key:?} is empty or contains '='"
            )));
        }
    }
    Ok(())
}

/// Standard RFC 4648 base64 encoding without extra crate dependencies.
pub(crate) fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Percent-decodes a relative path segment for local file resolution.
pub(crate) fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            decoded.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(decoded).unwrap_or_else(|_| input.to_owned())
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Appends `value` with HTML entity escaping into `out`.
pub(crate) fn push_html_escaped(out: &mut String, text: &str) {
    let mut start = 0;
    for (idx, ch) in text.char_indices() {
        let esc = match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            _ => continue,
        };
        out.push_str(&text[start..idx]);
        out.push_str(esc);
        start = idx + ch.len_utf8();
    }
    out.push_str(&text[start..]);
}

/// Formats a decimal integer without extra allocations.
pub(crate) fn push_usize(out: &mut String, n: usize) {
    let _ = write!(out, "{n}");
}
