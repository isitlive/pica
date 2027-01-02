//! JSON response character-budget capping with UTF-8 safe truncation envelopes.

use std::io;

use serde_json::{Map, Value, json};

/// Zero-allocation [`io::Write`] adapter that counts Unicode scalar values in a
/// valid UTF-8 byte stream (such as `serde_json::to_writer`) by counting
/// non-continuation bytes (`(b & 0xC0) != 0x80`).
struct CharCountWriter {
    chars: usize,
}

impl CharCountWriter {
    const fn new() -> Self {
        Self { chars: 0 }
    }
}

impl io::Write for CharCountWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.chars += buf.iter().filter(|&&b| (b & 0xC0) != 0x80).count();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Counts the Unicode scalar length of `value`'s compact JSON encoding without
/// allocating a `String`.
fn serialized_char_len(value: &Value) -> usize {
    let mut counter = CharCountWriter::new();
    let _ = serde_json::to_writer(&mut counter, value);
    counter.chars
}

/// Returns the number of Unicode scalar values emitted when `ch` is encoded
/// inside a JSON string literal (matching `serde_json`'s escaping rules).
const fn json_escaped_char_len(ch: char) -> usize {
    match ch {
        '"' | '\\' | '\u{08}' | '\u{0C}' | '\n' | '\r' | '\t' => 2,
        c if (c as u32) < 0x20 => 6, // `\u00XX`
        _ => 1,
    }
}

/// Caps a JSON response payload to `max_chars` characters, preserving key
/// metadata fields and returning a valid JSON truncation envelope on UTF-8
/// character boundaries.
pub(crate) fn cap_response_value(value: Value, max_chars: usize) -> Value {
    if max_chars == 0 {
        return value;
    }
    let original_chars = serialized_char_len(&value);
    if original_chars <= max_chars {
        return value;
    }

    let serialized = value.to_string();
    let notice = format!(
        "Response truncated ({original_chars} chars > {max_chars} char budget). \
         Narrow with doc_outline, section_slug, block_ref, line_range, or byte_offset."
    );
    let mut envelope = Map::new();
    envelope.insert("truncated".to_owned(), Value::Bool(true));
    envelope.insert("original_chars".to_owned(), json!(original_chars));
    envelope.insert("max_response_chars".to_owned(), json!(max_chars));
    envelope.insert("notice".to_owned(), Value::String(notice));
    if let Some(obj) = value.as_object() {
        for key in [
            "path",
            "revision",
            "total_lines",
            "next_offset",
            "concurrent_agents",
            "status",
            "dry_run",
            "atomic",
            "all_succeeded",
            "completed",
            "total",
        ] {
            if let Some(val) = obj.get(key) {
                envelope.insert(key.to_owned(), val.clone());
            }
        }
    }

    let base_val = Value::Object(envelope);
    let base_len = serialized_char_len(&base_val);
    // Exact JSON framing cost of adding `,"excerpt":""` to a non-empty JSON object:
    // `,` (1) + `"excerpt"` (9) + `:` (1) + `""` (2) = 13 chars.
    const EXCERPT_FIELD_OVERHEAD: usize = 13;
    if max_chars > base_len + EXCERPT_FIELD_OVERHEAD {
        let escaped_budget = max_chars - base_len - EXCERPT_FIELD_OVERHEAD;
        let mut used = 0usize;
        let mut cut_byte = 0usize;
        for (byte_idx, ch) in serialized.char_indices() {
            let cost = json_escaped_char_len(ch);
            if used + cost > escaped_budget {
                break;
            }
            used += cost;
            cut_byte = byte_idx + ch.len_utf8();
        }
        let mut envelope = match base_val {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        envelope.insert(
            "excerpt".to_owned(),
            Value::String(serialized[..cut_byte].to_owned()),
        );
        let candidate_val = Value::Object(envelope);
        if serialized_char_len(&candidate_val) <= max_chars {
            return candidate_val;
        }
    } else if base_len <= max_chars {
        return base_val;
    }

    json!({
        "truncated": true,
        "original_chars": original_chars,
        "max_response_chars": max_chars,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_payload_passes_through_without_truncation() {
        let input = json!({ "path": "a.md", "text": "hello 中文🙂" });
        let out = cap_response_value(input.clone(), 40_000);
        assert_eq!(out, input);
    }

    #[test]
    fn oversized_payload_with_cjk_and_escapes_respects_exact_char_budget() {
        let input = json!({
            "path": "notes/测试.md",
            "revision": 7,
            "text": "line1 \"quoted\" \\slash\n中文段落🙂".repeat(80),
        });
        for budget in [300, 420, 600, 1024] {
            let out = cap_response_value(input.clone(), budget);
            assert_eq!(out["truncated"], true);
            assert_eq!(out["max_response_chars"], budget);
            let actual = out.to_string().chars().count();
            assert!(
                actual <= budget,
                "budget={budget} exceeded: actual={actual}"
            );
            assert!(
                out.get("excerpt").is_some(),
                "budget={budget} should include excerpt"
            );
        }
    }
}
