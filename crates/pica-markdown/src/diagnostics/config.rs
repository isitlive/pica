//! Serializable, workspace-shared lint configuration. No file I/O lives here.

use std::collections::BTreeSet;
use std::fmt;

use regex::RegexBuilder;
use serde::{Deserialize, Serialize};

use super::DiagnosticSeverity;

/// The only configuration schema this version understands.
pub const LINT_CONFIG_VERSION: u32 = 1;
/// The smallest allowed number of consecutive blank lines.
pub const MIN_CONSECUTIVE_BLANK_LINES: u32 = 1;
/// The largest allowed number of consecutive blank lines.
pub const MAX_CONSECUTIVE_BLANK_LINES: u32 = 16;
/// Maximum number of user-defined regex rules allowed in `.pica-lint.toml`.
pub const MAX_CUSTOM_LINT_RULES: usize = 64;
/// Compiled regex size cap per custom rule (1 MiB) to guard against ReDoS bloat.
pub const MAX_CUSTOM_REGEX_SIZE_BYTES: usize = 1 << 20;

/// Whether a lint rule is disabled, warns, or is an error.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LintLevel {
    /// Do not run or report the rule.
    Off,
    /// Report an informational hint.
    Info,
    /// Report a warning.
    #[default]
    Warn,
    /// Report an error (blocks `pica verify`, just like LaTeX strict typesetting).
    Error,
}

impl LintLevel {
    /// The diagnostic severity, when the rule is enabled.
    pub(crate) const fn severity(self) -> DiagnosticSeverity {
        match self {
            Self::Info => DiagnosticSeverity::Info,
            Self::Off | Self::Warn => DiagnosticSeverity::Warning,
            Self::Error => DiagnosticSeverity::Error,
        }
    }
}

/// Rule switches. Missing fields use the defaults.
///
/// Legacy `emphasis_contrast` entries in existing `.pica-lint.toml` files are
/// accepted and silently ignored for backward compatibility.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LintRules {
    /// `VML001`: whitespace before a line ending, except hard breaks/literals.
    pub trailing_whitespace: LintLevel,
    /// `VML002`: different bullet markers in one adjacent visual list.
    pub mixed_list_markers: LintLevel,
    /// `VML003`: more consecutive blank lines than the configured limit.
    pub consecutive_blank_lines: LintLevel,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawLintRules {
    trailing_whitespace: LintLevel,
    mixed_list_markers: LintLevel,
    consecutive_blank_lines: LintLevel,
    #[serde(rename = "emphasis_contrast")]
    _legacy_emphasis_contrast: Option<serde::de::IgnoredAny>,
}

impl<'de> Deserialize<'de> for LintRules {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawLintRules::deserialize(deserializer)?;
        Ok(Self {
            trailing_whitespace: raw.trailing_whitespace,
            mixed_list_markers: raw.mixed_list_markers,
            consecutive_blank_lines: raw.consecutive_blank_lines,
        })
    }
}

impl LintRules {
    /// Returns `true` when every built-in style lint rule is disabled.
    #[must_use]
    pub const fn all_off(&self) -> bool {
        matches!(self.trailing_whitespace, LintLevel::Off)
            && matches!(self.mixed_list_markers, LintLevel::Off)
            && matches!(self.consecutive_blank_lines, LintLevel::Off)
    }
}

/// Parameters shared by the structural style lint rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LintOptions {
    /// How many blank lines are allowed before `VML003` reports the excess.
    pub max_consecutive_blank_lines: u32,
}

impl Default for LintOptions {
    fn default() -> Self {
        Self {
            max_consecutive_blank_lines: 1,
        }
    }
}

/// Document region matched by a user-defined regex rule (`[[custom_rules]]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CustomLintScope {
    /// Visible Markdown prose (excludes code blocks, code spans, math, HTML, frontmatter).
    #[default]
    Prose,
    /// Entire raw Markdown source text.
    Raw,
    /// ATX and Setext heading text only.
    Heading,
    /// Fenced/indented code bodies and inline code spans.
    Code,
    /// Block and inline math bodies.
    Math,
}

/// One user-defined regex lint rule (`[[custom_rules]]` in `.pica-lint.toml`),
/// surfaced as `VML005` with `rule_id = Some(id)` in Desktop Problems,
/// `pica check`, and `pica verify`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomLintRule {
    /// Stable lowercase slug (e.g. `no-todo`, `prefer-pica-casing`).
    pub id: String,
    /// Diagnostic severity (`off`, `info`, `warn`, `error`).
    #[serde(default)]
    pub severity: LintLevel,
    /// Which syntactic region of the Markdown document to scan.
    #[serde(default)]
    pub scope: CustomLintScope,
    /// Rust regex pattern compiled with bounded size.
    pub pattern: String,
    /// Human-readable diagnostic message displayed when matched.
    pub message: String,
    /// Optional regex replacement template (`$1`, `$0`, ...) offering a 1-click QuickFix.
    #[serde(default)]
    pub replacement: Option<String>,
}

/// The complete `.pica-lint.toml` value.
///
/// Legacy `[aesthetics]` sections in existing `.pica-lint.toml` files are
/// accepted and silently ignored for backward compatibility.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LintConfig {
    /// The configuration schema version. This field is required in a file.
    pub version: u32,
    /// Rule levels.
    #[serde(default)]
    pub rules: LintRules,
    /// Rule parameters.
    #[serde(default)]
    pub options: LintOptions,
    /// Optional workspace-defined custom regex lint rules (`[[custom_rules]]`).
    #[serde(default)]
    pub custom_rules: Vec<CustomLintRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLintConfig {
    version: u32,
    #[serde(default)]
    rules: LintRules,
    #[serde(default)]
    options: LintOptions,
    #[serde(default, rename = "aesthetics")]
    _legacy_aesthetics: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    custom_rules: Vec<CustomLintRule>,
}

impl<'de> Deserialize<'de> for LintConfig {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawLintConfig::deserialize(deserializer)?;
        Ok(Self {
            version: raw.version,
            rules: raw.rules,
            options: raw.options,
            custom_rules: raw.custom_rules,
        })
    }
}

impl Default for LintConfig {
    fn default() -> Self {
        Self {
            version: LINT_CONFIG_VERSION,
            rules: LintRules::default(),
            options: LintOptions::default(),
            custom_rules: Vec::new(),
        }
    }
}

impl LintConfig {
    /// Rejects versions and parameters this implementation cannot honor.
    pub fn validate(&self) -> Result<(), LintConfigError> {
        if self.version != LINT_CONFIG_VERSION {
            return Err(LintConfigError::UnsupportedVersion(self.version));
        }
        let max = self.options.max_consecutive_blank_lines;
        if !(MIN_CONSECUTIVE_BLANK_LINES..=MAX_CONSECUTIVE_BLANK_LINES).contains(&max) {
            return Err(LintConfigError::InvalidBlankLineLimit(max));
        }
        if self.custom_rules.len() > MAX_CUSTOM_LINT_RULES {
            return Err(LintConfigError::TooManyCustomRules {
                actual: self.custom_rules.len(),
                limit: MAX_CUSTOM_LINT_RULES,
            });
        }
        let mut seen_ids = BTreeSet::new();
        for rule in &self.custom_rules {
            if !is_valid_rule_id(&rule.id) {
                return Err(LintConfigError::InvalidCustomRule {
                    id: rule.id.clone(),
                    reason: "id must be 1..=64 ASCII chars in [a-z0-9._-]".to_owned(),
                });
            }
            if !seen_ids.insert(rule.id.as_str()) {
                return Err(LintConfigError::InvalidCustomRule {
                    id: rule.id.clone(),
                    reason: "duplicate custom rule id".to_owned(),
                });
            }
            if rule.message.trim().is_empty() || rule.message.len() > 256 {
                return Err(LintConfigError::InvalidCustomRule {
                    id: rule.id.clone(),
                    reason: "message must be 1..=256 bytes".to_owned(),
                });
            }
            if rule.pattern.is_empty() {
                return Err(LintConfigError::InvalidCustomRule {
                    id: rule.id.clone(),
                    reason: "pattern must not be empty".to_owned(),
                });
            }
            if let Err(err) = RegexBuilder::new(&rule.pattern)
                .size_limit(MAX_CUSTOM_REGEX_SIZE_BYTES)
                .build()
            {
                return Err(LintConfigError::InvalidCustomRule {
                    id: rule.id.clone(),
                    reason: format!("invalid regex: {err}"),
                });
            }
        }
        Ok(())
    }
}

fn is_valid_rule_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && !id.ends_with('.')
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// A syntactically valid configuration value that Pica cannot honor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LintConfigError {
    /// The file targets another schema.
    UnsupportedVersion(u32),
    /// The blank-line limit is outside its documented range.
    InvalidBlankLineLimit(u32),
    /// Too many `[[custom_rules]]` entries.
    TooManyCustomRules {
        /// Actual count.
        actual: usize,
        /// Hard ceiling.
        limit: usize,
    },
    /// One `[[custom_rules]]` entry has an invalid id, message, or regex.
    InvalidCustomRule {
        /// Rule identifier.
        id: String,
        /// Explanation.
        reason: String,
    },
}

impl fmt::Display for LintConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(version) => write!(
                f,
                "unsupported lint config version {version}; expected {LINT_CONFIG_VERSION}"
            ),
            Self::InvalidBlankLineLimit(value) => write!(
                f,
                "options.max_consecutive_blank_lines must be in \
                 {MIN_CONSECUTIVE_BLANK_LINES}..={MAX_CONSECUTIVE_BLANK_LINES}, got {value}"
            ),
            Self::TooManyCustomRules { actual, limit } => write!(
                f,
                "custom_rules has {actual} entries; maximum allowed is {limit}"
            ),
            Self::InvalidCustomRule { id, reason } => {
                write!(f, "invalid custom_rules entry '{id}': {reason}")
            }
        }
    }
}

impl std::error::Error for LintConfigError {}
