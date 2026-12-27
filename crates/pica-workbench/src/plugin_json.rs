//! Budget-enforcing JSON validation and parsing backed by `serde_json`.
//!
//! Enforces byte length before parsing, nesting depth via a string-aware byte
//! scan (so payloads deeper than `serde_json`'s own recursion limit still report
//! [`PayloadBudgetError::DepthExceeded`]), and total node count after parsing.

use serde_json::Value;

use crate::plugin_contract::{PAYLOAD_MAX_BYTES, PAYLOAD_MAX_DEPTH, PAYLOAD_MAX_NODES};

/// Hard resource budget for a single JSON payload crossing the plugin boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadBudget {
    /// Maximum nesting depth for arrays and objects (default `16`).
    pub max_depth: usize,
    /// Maximum total JSON values/nodes (default `4096`).
    pub max_nodes: usize,
    /// Maximum serialized UTF-8 byte length (default `256 KiB`).
    pub max_bytes: usize,
}

impl Default for PayloadBudget {
    fn default() -> Self {
        Self {
            max_depth: PAYLOAD_MAX_DEPTH,
            max_nodes: PAYLOAD_MAX_NODES,
            max_bytes: PAYLOAD_MAX_BYTES,
        }
    }
}

/// Measured statistics for a validated JSON payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadStats {
    /// Maximum observed nesting depth (`0` for scalar root, `1` for flat object/array).
    pub depth: usize,
    /// Total number of parsed JSON value nodes.
    pub nodes: usize,
    /// Serialized input length in bytes.
    pub bytes: usize,
}

/// Errors returned when validating or parsing a bounded JSON payload.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PayloadBudgetError {
    /// Input exceeded `PayloadBudget::max_bytes`.
    #[error("plugin payload exceeded byte limit ({actual} > {limit} bytes)")]
    BytesExceeded {
        /// Actual byte length.
        actual: usize,
        /// Configured ceiling.
        limit: usize,
    },
    /// Nesting depth exceeded `PayloadBudget::max_depth`.
    #[error("plugin payload exceeded maximum nesting depth of {limit}")]
    DepthExceeded {
        /// Configured depth ceiling.
        limit: usize,
    },
    /// Total node count exceeded `PayloadBudget::max_nodes`.
    #[error("plugin payload exceeded maximum node count of {limit}")]
    NodesExceeded {
        /// Configured node ceiling.
        limit: usize,
    },
    /// Input was not valid RFC 8259 JSON.
    #[error("invalid JSON payload: {0}")]
    InvalidJson(String),
}

/// Parses `input` via `serde_json` while strictly enforcing `budget` on bytes,
/// nesting depth, and node count.
pub(crate) fn parse_json_with_budget(
    input: &str,
    budget: PayloadBudget,
) -> Result<(Value, PayloadStats), PayloadBudgetError> {
    if input.len() > budget.max_bytes {
        return Err(PayloadBudgetError::BytesExceeded {
            actual: input.len(),
            limit: budget.max_bytes,
        });
    }
    check_nesting_depth(input.as_bytes(), budget.max_depth)?;
    let value: Value = serde_json::from_str(input)
        .map_err(|err| PayloadBudgetError::InvalidJson(err.to_string()))?;
    let mut nodes = 0;
    let mut max_depth_seen = 0;
    measure_value(&value, 0, budget, &mut nodes, &mut max_depth_seen)?;
    Ok((
        value,
        PayloadStats {
            depth: max_depth_seen,
            nodes,
            bytes: input.len(),
        },
    ))
}

/// Validates a JSON payload against `budget` without retaining its parsed DOM.
///
/// # Errors
///
/// Returns [`PayloadBudgetError`] if the payload exceeds byte, depth, or node
/// ceilings, or is malformed JSON.
pub fn validate_payload_budget(
    raw_json: &str,
    budget: PayloadBudget,
) -> Result<PayloadStats, PayloadBudgetError> {
    let (_, stats) = parse_json_with_budget(raw_json, budget)?;
    Ok(stats)
}

/// Validates a JSON payload against the contract default budget
/// (`depth <= 16`, `nodes <= 4096`, `bytes <= 256 KiB`).
///
/// # Errors
///
/// Returns [`PayloadBudgetError`] on any budget breach or invalid JSON syntax.
pub fn validate_default_payload_budget(raw_json: &str) -> Result<PayloadStats, PayloadBudgetError> {
    validate_payload_budget(raw_json, PayloadBudget::default())
}

fn check_nesting_depth(bytes: &[u8], max_depth: usize) -> Result<(), PayloadBudgetError> {
    let mut in_string = false;
    let mut escaped = false;
    let mut depth = 0usize;
    for &byte in bytes {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > max_depth {
                    return Err(PayloadBudgetError::DepthExceeded { limit: max_depth });
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

fn measure_value(
    value: &Value,
    parent_depth: usize,
    budget: PayloadBudget,
    nodes: &mut usize,
    max_depth_seen: &mut usize,
) -> Result<(), PayloadBudgetError> {
    *nodes += 1;
    if *nodes > budget.max_nodes {
        return Err(PayloadBudgetError::NodesExceeded {
            limit: budget.max_nodes,
        });
    }
    match value {
        Value::Array(items) => {
            let next_depth = parent_depth + 1;
            if next_depth > budget.max_depth {
                return Err(PayloadBudgetError::DepthExceeded {
                    limit: budget.max_depth,
                });
            }
            *max_depth_seen = (*max_depth_seen).max(next_depth);
            for item in items {
                measure_value(item, next_depth, budget, nodes, max_depth_seen)?;
            }
        }
        Value::Object(map) => {
            let next_depth = parent_depth + 1;
            if next_depth > budget.max_depth {
                return Err(PayloadBudgetError::DepthExceeded {
                    limit: budget.max_depth,
                });
            }
            *max_depth_seen = (*max_depth_seen).max(next_depth);
            for item in map.values() {
                measure_value(item, next_depth, budget, nodes, max_depth_seen)?;
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_depth_nodes_and_bytes_budgets() {
        let valid = r#"{"ok":true,"title":"中文 🙂","items":[1,2,3]}"#;
        let stats = validate_default_payload_budget(valid).unwrap();
        assert_eq!(stats.depth, 2);
        assert_eq!(stats.nodes, 7);

        // Depth > 16 (and > serde_json's recursion limit) rejected immediately.
        let deep = format!("{}{}", "[".repeat(17), "]".repeat(17));
        assert!(matches!(
            validate_default_payload_budget(&deep),
            Err(PayloadBudgetError::DepthExceeded { limit: 16 })
        ));
        let very_deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert!(matches!(
            validate_default_payload_budget(&very_deep),
            Err(PayloadBudgetError::DepthExceeded { limit: 16 })
        ));
        let exact_16 = format!("{}{}", "[".repeat(16), "]".repeat(16));
        assert!(validate_default_payload_budget(&exact_16).is_ok());

        // Braces inside string literals do not count toward nesting depth.
        let quoted_braces = format!("\"{}\"", "{".repeat(40));
        assert_eq!(
            validate_default_payload_budget(&quoted_braces)
                .unwrap()
                .depth,
            0
        );

        // Nodes > 4096 rejected immediately.
        let many_nodes = format!(
            "[{}]",
            std::iter::repeat_n("1", 4096).collect::<Vec<_>>().join(",")
        );
        assert!(matches!(
            validate_default_payload_budget(&many_nodes),
            Err(PayloadBudgetError::NodesExceeded { limit: 4096 })
        ));

        // Bytes > 256 KiB rejected immediately.
        let huge = format!("\"{}\"", "x".repeat(PAYLOAD_MAX_BYTES + 1));
        assert!(matches!(
            validate_default_payload_budget(&huge),
            Err(PayloadBudgetError::BytesExceeded {
                limit: PAYLOAD_MAX_BYTES,
                ..
            })
        ));
    }

    #[test]
    fn pretty_round_trip_preserves_utf8_cjk_and_escapes() {
        let original = serde_json::json!({
            "text": "line1\n\"quoted\"\\中文😀",
            "count": 42,
            "tags": [true, null],
        });
        let serialized = serde_json::to_string_pretty(&original).unwrap();
        let (parsed, _) = parse_json_with_budget(&serialized, PayloadBudget::default()).unwrap();
        assert_eq!(parsed, original);
    }
}
