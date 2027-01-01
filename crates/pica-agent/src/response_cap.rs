//! JSON response character-budget capping with UTF-8 safe truncation envelopes.

use serde_json::{Map, Value, json};

/// Caps a JSON response payload to `max_chars` characters, preserving key
/// metadata fields and returning a valid JSON truncation envelope on UTF-8
/// character boundaries.
pub(crate) fn cap_response_value(value: Value, max_chars: usize) -> Value {
    let serialized = value.to_string();
    let original_chars = serialized.chars().count();
    if max_chars == 0 || original_chars <= max_chars {
        return value;
    }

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

    let base_len = Value::Object(envelope.clone()).to_string().chars().count();
    let overhead = 24;
    if max_chars > base_len + overhead {
        let mut preview_chars = max_chars - base_len - overhead;
        loop {
            let excerpt: String = serialized.chars().take(preview_chars).collect();
            let mut candidate = envelope.clone();
            candidate.insert("excerpt".to_owned(), Value::String(excerpt));
            let candidate_val = Value::Object(candidate);
            let actual_len = candidate_val.to_string().chars().count();
            if actual_len <= max_chars {
                return candidate_val;
            }
            if preview_chars == 0 {
                break;
            }
            let excess = actual_len - max_chars;
            preview_chars = preview_chars.saturating_sub(excess.max(preview_chars / 4).max(1));
        }
    }

    let fallback_val = Value::Object(envelope);
    if fallback_val.to_string().chars().count() <= max_chars {
        return fallback_val;
    }

    json!({
        "truncated": true,
        "original_chars": original_chars,
        "max_response_chars": max_chars,
    })
}
