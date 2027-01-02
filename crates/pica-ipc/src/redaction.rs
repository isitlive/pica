//! Constant-time secret comparisons, [`Redacted`] wrappers, and recursive JSON
//! sanitization for IPC/HTTP state responses.
//!
//! Sensitive values (tokens, secrets, credentials, passwords) must never leak
//! through [`std::fmt::Debug`], [`std::fmt::Display`], or diagnostic status
//! endpoints.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Canonical placeholder emitted wherever a sensitive value is redacted.
pub const REDACTED_PLACEHOLDER: &str = "[redacted]";

/// Wraps a sensitive value so its [`fmt::Debug`] and [`fmt::Display`]
/// representations always emit [`REDACTED_PLACEHOLDER`] (`"[redacted]"`).
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Redacted<T = String>(T);

impl<T> Redacted<T> {
    /// Wraps `value` in a redacting container.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// Borrows the underlying sensitive value explicitly.
    #[must_use]
    pub const fn expose(&self) -> &T {
        &self.0
    }

    /// Consumes the wrapper and returns the underlying value.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl From<String> for Redacted<String> {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for Redacted<String> {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

impl PartialEq for Redacted<String> {
    fn eq(&self, other: &Self) -> bool {
        constant_time_str_eq(&self.0, &other.0)
    }
}

impl Eq for Redacted<String> {}

/// Constant-time byte-slice comparison for bearer tokens and IPC secrets.
///
/// Always inspects every byte when lengths match and passes the accumulated
/// XOR mask through [`std::hint::black_box`] to inhibit early-exit branch
/// optimizations.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// Constant-time UTF-8 string comparison for tokens and secrets.
#[must_use]
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    constant_time_eq(a.as_bytes(), b.as_bytes())
}

/// Returns `true` if a JSON object key names a sensitive credential/secret
/// field whose value must be redacted in status and diagnostic outputs.
#[must_use]
pub fn is_sensitive_key(key: &str) -> bool {
    if key.is_ascii() {
        return is_sensitive_key_ascii(key.as_bytes());
    }
    is_sensitive_key_unicode(key)
}

/// Zero-allocation ASCII fast path for [`is_sensitive_key`].
///
/// Splits camelCase / PascalCase / acronyms / kebab-case / snake_case directly
/// over `&[u8]` without allocating `Vec<char>`, `String`, `Vec<&str>`, or joined
/// buffers.
fn is_sensitive_key_ascii(bytes: &[u8]) -> bool {
    let len = bytes.len();
    let mut prev_word: Option<&[u8]> = None;
    let mut word_count = 0usize;
    let mut has_hard_secret = false;
    let mut has_soft_secret = false;
    let mut has_count_modifier = false;

    let mut i = 0;
    while i < len {
        // Skip separators.
        while i < len && matches!(bytes[i], b'-' | b'_' | b'.' | b' ') {
            i += 1;
        }
        if i >= len {
            break;
        }
        let start = i;
        i += 1;
        while i < len {
            let b = bytes[i];
            if matches!(b, b'-' | b'_' | b'.' | b' ') {
                break;
            }
            if b.is_ascii_uppercase() {
                let prev = bytes[i - 1];
                let prev_is_lower_or_digit = prev.is_ascii_lowercase() || prev.is_ascii_digit();
                let ends_acronym = prev.is_ascii_uppercase()
                    && bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase);
                if prev_is_lower_or_digit || ends_acronym {
                    break;
                }
            }
            i += 1;
        }
        let word = &bytes[start..i];
        word_count += 1;

        if let Some(prev) = prev_word
            && is_compound_secret_ascii(prev, word)
        {
            return true;
        }
        prev_word = Some(word);

        if is_hard_secret_word_ascii(word) {
            has_hard_secret = true;
        } else if is_soft_secret_word_ascii(word) {
            has_soft_secret = true;
        } else if is_count_modifier_ascii(word) {
            has_count_modifier = true;
        }
    }

    if word_count == 0 {
        return false;
    }
    if has_hard_secret {
        return true;
    }
    has_soft_secret && !has_count_modifier
}

fn eq_ci(word: &[u8], lower: &[u8]) -> bool {
    word.eq_ignore_ascii_case(lower)
}

fn is_compound_secret_ascii(prev: &[u8], cur: &[u8]) -> bool {
    if eq_ci(cur, b"key") || eq_ci(cur, b"keys") {
        return eq_ci(prev, b"api")
            || eq_ci(prev, b"access")
            || eq_ci(prev, b"private")
            || eq_ci(prev, b"signing")
            || eq_ci(prev, b"session")
            || eq_ci(prev, b"encryption")
            || eq_ci(prev, b"master");
    }
    if eq_ci(cur, b"header") || eq_ci(cur, b"headers") {
        return eq_ci(prev, b"auth");
    }
    if eq_ci(cur, b"cookie") || eq_ci(cur, b"cookies") {
        return eq_ci(prev, b"set");
    }
    false
}

fn is_hard_secret_word_ascii(word: &[u8]) -> bool {
    eq_ci(word, b"secret")
        || eq_ci(word, b"secrets")
        || eq_ci(word, b"password")
        || eq_ci(word, b"passwd")
        || eq_ci(word, b"credential")
        || eq_ci(word, b"credentials")
}

fn is_soft_secret_word_ascii(word: &[u8]) -> bool {
    eq_ci(word, b"token")
        || eq_ci(word, b"tokens")
        || eq_ci(word, b"passwords")
        || eq_ci(word, b"passphrase")
        || eq_ci(word, b"apikey")
        || eq_ci(word, b"authorization")
        || eq_ci(word, b"bearer")
        || eq_ci(word, b"cookie")
        || eq_ci(word, b"cookies")
}

fn is_count_modifier_ascii(word: &[u8]) -> bool {
    eq_ci(word, b"count") || eq_ci(word, b"max") || eq_ci(word, b"limit")
}

fn is_sensitive_key_unicode(key: &str) -> bool {
    let normalized = normalize_key_words(key);
    let words: Vec<&str> = normalized.split('_').filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return false;
    }

    let joined = words.join("_");
    let has_compound_secret = words.windows(2).any(|pair| {
        matches!(
            pair,
            ["api", "key" | "keys"]
                | ["access", "key" | "keys"]
                | ["private", "key" | "keys"]
                | ["signing", "key" | "keys"]
                | ["session", "key" | "keys"]
                | ["encryption", "key" | "keys"]
                | ["master", "key" | "keys"]
                | ["auth", "header" | "headers"]
                | ["set", "cookie" | "cookies"]
        )
    });
    if has_compound_secret
        || matches!(
            joined.as_str(),
            "apikey"
                | "api_key"
                | "access_key"
                | "private_key"
                | "signing_key"
                | "session_key"
                | "encryption_key"
                | "master_key"
                | "auth_header"
                | "authorization"
                | "bearer"
                | "cookie"
                | "cookies"
                | "set_cookie"
        )
    {
        return true;
    }

    if words
        .iter()
        .any(|w| matches!(*w, "count" | "max" | "limit"))
        && !words.iter().any(|w| {
            matches!(
                *w,
                "secret" | "secrets" | "password" | "passwd" | "credential" | "credentials"
            )
        })
    {
        return false;
    }

    words.iter().any(|word| {
        matches!(
            *word,
            "token"
                | "tokens"
                | "secret"
                | "secrets"
                | "password"
                | "passwords"
                | "passwd"
                | "passphrase"
                | "credential"
                | "credentials"
                | "apikey"
                | "authorization"
                | "bearer"
                | "cookie"
                | "cookies"
        )
    })
}

/// Splits camelCase / kebab-case / snake_case identifiers into lowercase
/// underscore-separated words.
fn normalize_key_words(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let mut out = String::with_capacity(key.len() + 4);
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '-' || ch == '_' || ch == '.' || ch == ' ' {
            if !out.ends_with('_') {
                out.push('_');
            }
        } else if ch.is_ascii_uppercase() {
            let prev = i.checked_sub(1).map(|j| chars[j]);
            let next = chars.get(i + 1).copied();
            let prev_is_lower_or_digit =
                prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit());
            let ends_acronym = prev.is_some_and(|p| p.is_ascii_uppercase())
                && next.is_some_and(|n| n.is_ascii_lowercase());
            if (prev_is_lower_or_digit || ends_acronym) && !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

/// Returns a recursively sanitized copy of `value` where every sensitive field
/// (monotonically including nested objects/arrays under a sensitive key) is
/// replaced with [`REDACTED_PLACEHOLDER`].
#[must_use]
pub fn redact_sensitive_json(value: &Value) -> Value {
    let mut cloned = value.clone();
    redact_sensitive_json_in_place(&mut cloned);
    cloned
}

/// Recursively sanitizes `value` in place, replacing non-null values of any
/// sensitive key with [`REDACTED_PLACEHOLDER`].
pub fn redact_sensitive_json_in_place(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, entry) in map.iter_mut() {
                if is_sensitive_key(key) {
                    if !entry.is_null() {
                        *entry = Value::String(REDACTED_PLACEHOLDER.to_owned());
                    }
                } else {
                    redact_sensitive_json_in_place(entry);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_sensitive_json_in_place(item);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn redacted_wrapper_hides_value_in_debug_and_display() {
        let secret = Redacted::from("top-secret-token-value");
        assert_eq!(format!("{secret:?}"), "[redacted]");
        assert_eq!(format!("{secret}"), "[redacted]");
        assert!(!format!("{secret:#?}").contains("top-secret"));
        assert_eq!(secret.expose(), "top-secret-token-value");
    }

    #[test]
    fn constant_time_comparison_matches_exact_bytes() {
        assert!(constant_time_str_eq("abcdef", "abcdef"));
        assert!(!constant_time_str_eq("abcdef", "abcdeg"));
        assert!(!constant_time_str_eq("abcdef", "abcde"));
    }

    #[test]
    fn json_redaction_monotonically_scrubs_nested_secrets_and_preserves_safe_fields() {
        let input = json!({
            "running": true,
            "pid": 1234,
            "token_count": 3,
            "auth_token": "raw-token-1",
            "tokens": { "owner": "raw-owner", "agent": "raw-agent" },
            "nested": {
                "apiKey": "sk-live-123",
                "APIToken": "tok-acronym-1",
                "OAuthToken": "tok-acronym-2",
                "JWTSecret": "sec-acronym-3",
                "client_secret": "shh",
                "password": "hunter2",
                "credentials": ["a", "b"],
                "empty_secret": null,
                "workspace": "/tmp/notes"
            },
            "items": [
                { "authorization": "Bearer xyz", "label": "ok" }
            ]
        });
        let clean = redact_sensitive_json(&input);
        assert_eq!(clean["running"], true);
        assert_eq!(clean["pid"], 1234);
        assert_eq!(clean["token_count"], 3);
        assert_eq!(clean["auth_token"], "[redacted]");
        assert_eq!(clean["tokens"], "[redacted]");
        assert_eq!(clean["nested"]["apiKey"], "[redacted]");
        assert_eq!(clean["nested"]["APIToken"], "[redacted]");
        assert_eq!(clean["nested"]["OAuthToken"], "[redacted]");
        assert_eq!(clean["nested"]["JWTSecret"], "[redacted]");
        assert_eq!(clean["nested"]["client_secret"], "[redacted]");
        assert_eq!(clean["nested"]["password"], "[redacted]");
        assert_eq!(clean["nested"]["credentials"], "[redacted]");
        assert!(clean["nested"]["empty_secret"].is_null());
        assert_eq!(clean["nested"]["workspace"], "/tmp/notes");
        assert_eq!(clean["items"][0]["authorization"], "[redacted]");
        assert_eq!(clean["items"][0]["label"], "ok");
    }

    #[test]
    fn ascii_fast_path_matches_unicode_classifier_on_edge_cases() {
        let cases = [
            "",
            "___",
            "apiKey",
            "github_api_key",
            "oauthApiKeys",
            "APIToken",
            "OAuthToken",
            "JWTSecret",
            "token_count",
            "maxTokens",
            "tokenLimit",
            "secret_count",
            "password_limit",
            "ssh_private_key",
            "aws_access_key",
            "vault_encryption_key",
            "authHeader",
            "set-cookie",
            "SetCookie",
            "authorization",
            "authorization_count",
            "bearer",
            "workspace",
            "active_document",
            "v2Token",
            "foo.bar-secret",
        ];
        for key in cases {
            assert_eq!(
                is_sensitive_key_ascii(key.as_bytes()),
                is_sensitive_key_unicode(key),
                "mismatch for key {key:?}"
            );
        }
        assert!(is_sensitive_key("用户_token"));
        assert!(!is_sensitive_key("用户_name"));
    }
}
