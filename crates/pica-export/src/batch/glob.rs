//! Path glob matcher backed by `regex` for batch export include/exclude filters.
//!
//! Uses `regex::Regex` (Unicode-scalar aware and linear-time) instead of
//! `globset` because `globset` forces byte-mode `(?-u)` matching where `?`
//! breaks on multi-byte CJK characters.

use regex::Regex;

/// A compiled glob pattern matching workspace-relative `/`-separated paths.
#[derive(Clone, Debug)]
pub(crate) struct GlobPattern {
    raw: String,
    regex: Regex,
}

impl PartialEq for GlobPattern {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

impl Eq for GlobPattern {}

impl GlobPattern {
    /// Compiles a user-supplied glob pattern (falls back to literal matching for
    /// malformed bracket syntax so user filter typos never panic).
    #[must_use]
    pub(crate) fn compile(pattern: &str) -> Self {
        let raw = normalize_pattern(pattern);
        let regex_src = glob_to_regex(&raw);
        let regex = Regex::new(&regex_src).unwrap_or_else(|_| {
            let prefix = if raw.contains('/') { "^" } else { "(?:^|/)" };
            let literal = format!("{prefix}{}$", regex::escape(&raw));
            Regex::new(&literal).unwrap_or_else(|_| unreachable!("escaped literal regex is valid"))
        });
        Self { raw, regex }
    }

    /// Returns the normalized pattern text.
    #[cfg(test)]
    pub(crate) fn as_str(&self) -> &str {
        &self.raw
    }

    /// Returns `true` if `rel_path` (normalized `/`-separated workspace path)
    /// matches this pattern.
    #[must_use]
    pub(crate) fn matches(&self, rel_path: &str) -> bool {
        let normalized = rel_path.trim_start_matches("./").trim_start_matches('/');
        self.regex.is_match(normalized)
    }
}

fn glob_to_regex(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 16);
    out.push_str(if pattern.contains('/') {
        "^"
    } else {
        "(?:^|/)"
    });
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if i + 1 < chars.len() && chars[i + 1] == '*' => {
                if i + 2 < chars.len() && chars[i + 2] == '/' {
                    out.push_str("(?:.+/)?");
                    i += 3;
                } else {
                    out.push_str(".*");
                    i += 2;
                }
            }
            '*' => {
                out.push_str("[^/]*");
                i += 1;
            }
            '?' => {
                out.push_str("[^/]");
                i += 1;
            }
            '[' => {
                if let Some((class_re, next)) = parse_char_class(&chars, i) {
                    out.push_str(&class_re);
                    i = next;
                } else {
                    out.push_str(r"\[");
                    i += 1;
                }
            }
            ch => {
                let mut buf = [0u8; 4];
                out.push_str(&regex::escape(ch.encode_utf8(&mut buf)));
                i += 1;
            }
        }
    }
    out.push('$');
    out
}

fn parse_char_class(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut i = start + 1;
    let negated = if i < chars.len() && matches!(chars[i], '!' | '^') {
        i += 1;
        true
    } else {
        false
    };
    let body_start = i;
    while i < chars.len() {
        if chars[i] == ']' && i > body_start {
            let mut out = String::from(if negated { "[^/" } else { "[" });
            let body = &chars[body_start..i];
            let mut j = 0;
            while j < body.len() {
                let lo = body[j];
                if j + 2 < body.len() && body[j + 1] == '-' {
                    let hi = body[j + 2];
                    if negated {
                        push_class_char(&mut out, lo);
                        out.push('-');
                        push_class_char(&mut out, hi);
                    } else if lo <= '/' && '/' <= hi {
                        if lo < '/' {
                            push_class_char(&mut out, lo);
                            out.push('-');
                            push_class_char(&mut out, '.');
                        }
                        if hi > '/' {
                            push_class_char(&mut out, '0');
                            out.push('-');
                            push_class_char(&mut out, hi);
                        }
                    } else {
                        push_class_char(&mut out, lo);
                        out.push('-');
                        push_class_char(&mut out, hi);
                    }
                    j += 3;
                } else {
                    if negated || lo != '/' {
                        push_class_char(&mut out, lo);
                    }
                    j += 1;
                }
            }
            if !negated && out.len() == 1 {
                return Some((String::from(r"[^\u{0}-\u{10FFFF}]"), i + 1));
            }
            out.push(']');
            return Some((out, i + 1));
        }
        i += 1;
    }
    None
}

fn push_class_char(out: &mut String, ch: char) {
    if matches!(ch, '\\' | '[' | ']' | '-' | '^' | '&' | '~') {
        out.push('\\');
    }
    out.push(ch);
}

fn normalize_pattern(raw: &str) -> String {
    let trimmed = raw.trim().replace('\\', "/");
    let stripped = trimmed.trim_start_matches("./").trim_start_matches('/');
    let mut out = String::with_capacity(stripped.len());
    let mut prev_double_star = false;
    for part in stripped.split('/') {
        if part.is_empty() {
            continue;
        }
        if part == "**" {
            if prev_double_star {
                continue;
            }
            prev_double_star = true;
        } else {
            prev_double_star = false;
        }
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(part);
    }
    out
}

/// Evaluates include and exclude glob sets against `rel_path`.
#[must_use]
pub(crate) fn matches_filters(
    rel_path: &str,
    includes: &[GlobPattern],
    excludes: &[GlobPattern],
) -> bool {
    if !includes.is_empty() && !includes.iter().any(|pat| pat.matches(rel_path)) {
        return false;
    }
    !excludes.iter().any(|pat| pat.matches(rel_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_handles_stars_doublestars_unicode_and_classes() {
        let p1 = GlobPattern::compile("docs/**/*.md");
        assert!(p1.matches("docs/a.md"));
        assert!(p1.matches("docs/sub/deep/笔记.md"));
        assert!(!p1.matches("notes/a.md"));

        let p2 = GlobPattern::compile("*.md");
        assert!(p2.matches("readme.md"));
        assert!(p2.matches("docs/guide.md"));
        assert!(!p2.matches("docs/image.png"));

        let p3 = GlobPattern::compile("notes/草稿-?.md");
        assert!(p3.matches("notes/草稿-1.md"));
        assert!(p3.matches("notes/草稿-中.md"));
        assert!(!p3.matches("notes/草稿-12.md"));

        let p4 = GlobPattern::compile("archive/**");
        assert!(p4.matches("archive/2025/a.md"));
        assert!(!p4.matches("docs/archive/a.md"));

        let p5 = GlobPattern::compile("v[0-9].md");
        assert!(p5.matches("v3.md"));
        assert!(!p5.matches("va.md"));
        assert_eq!(p5.as_str(), "v[0-9].md");

        let p6 = GlobPattern::compile("v[!0-9].md");
        assert!(p6.matches("va.md"));
        assert!(!p6.matches("v3.md"));
        assert!(!p6.matches("v/.md"));

        let p7 = GlobPattern::compile("bad[unclosed.md");
        assert!(p7.matches("bad[unclosed.md"));
        assert!(!p7.matches("badu.md"));

        let p8 = GlobPattern::compile("rev[z-a].md");
        assert!(p8.matches("rev[z-a].md"));
    }
}
