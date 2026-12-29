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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LintRules {
    /// `VML001`: whitespace before a line ending, except hard breaks/literals.
    pub trailing_whitespace: LintLevel,
    /// `VML002`: different bullet markers in one adjacent visual list.
    pub mixed_list_markers: LintLevel,
    /// `VML003`: more consecutive blank lines than the configured limit.
    pub consecutive_blank_lines: LintLevel,
    /// `VML004`: aesthetic visual-contrast / over-emphasis warning when too much
    /// of a paragraph or document is bold/highlighted, flattening hierarchy.
    pub emphasis_contrast: LintLevel,
}

impl LintRules {
    /// Returns `true` when every built-in style lint rule is disabled.
    #[must_use]
    pub const fn all_off(&self) -> bool {
        matches!(self.trailing_whitespace, LintLevel::Off)
            && matches!(self.mixed_list_markers, LintLevel::Off)
            && matches!(self.consecutive_blank_lines, LintLevel::Off)
            && matches!(self.emphasis_contrast, LintLevel::Off)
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

/// Configurable visual-contrast / information-density parameters for `VML004`
/// (`[aesthetics]` in `.pica-lint.toml`).
///
/// Each emphasis syntax carries a configurable weight so teams can define how
/// strongly `**bold**`, `==highlight==`, `*italic*`, and `` `code` `` consume
/// visual emphasis budget. When weighted emphasis exceeds the configured ceiling,
/// Pica reports low visual contrast (like LaTeX overfull/badness diagnostics).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AestheticsOptions {
    /// Minimum visible character count before evaluating a paragraph's emphasis ratio.
    pub min_paragraph_chars: usize,
    /// Minimum total visible prose characters before evaluating document-wide ratio.
    pub min_document_chars: usize,
    /// Maximum weighted emphasis ratio (`0.05..=1.0`) for one paragraph.
    pub max_paragraph_emphasis_ratio: f64,
    /// Maximum weighted emphasis ratio (`0.05..=1.0`) across the whole document.
    pub max_document_emphasis_ratio: f64,
    /// Information-density weight for `**strong**` spans.
    pub strong_weight: f64,
    /// Information-density weight for `==highlight==` spans.
    pub highlight_weight: f64,
    /// Information-density weight for `*emphasis*` spans.
    pub emphasis_weight: f64,
    /// Information-density weight for `` `code` `` spans.
    pub code_span_weight: f64,
}

impl Default for AestheticsOptions {
    fn default() -> Self {
        Self {
            min_paragraph_chars: 40,
            min_document_chars: 240,
            max_paragraph_emphasis_ratio: 0.55,
            max_document_emphasis_ratio: 0.35,
            strong_weight: 1.0,
            highlight_weight: 1.4,
            emphasis_weight: 0.6,
            code_span_weight: 0.35,
        }
    }
}

impl PartialEq for AestheticsOptions {
    fn eq(&self, other: &Self) -> bool {
        self.min_paragraph_chars == other.min_paragraph_chars
            && self.min_document_chars == other.min_document_chars
            && self.max_paragraph_emphasis_ratio.to_bits()
                == other.max_paragraph_emphasis_ratio.to_bits()
            && self.max_document_emphasis_ratio.to_bits()
                == other.max_document_emphasis_ratio.to_bits()
            && self.strong_weight.to_bits() == other.strong_weight.to_bits()
            && self.highlight_weight.to_bits() == other.highlight_weight.to_bits()
            && self.emphasis_weight.to_bits() == other.emphasis_weight.to_bits()
            && self.code_span_weight.to_bits() == other.code_span_weight.to_bits()
    }
}

impl Eq for AestheticsOptions {}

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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LintConfig {
    /// The configuration schema version. This field is required in a file.
    pub version: u32,
    /// Rule levels.
    #[serde(default)]
    pub rules: LintRules,
    /// Rule parameters.
    #[serde(default)]
    pub options: LintOptions,
    /// Aesthetic emphasis-contrast parameters (`[aesthetics]`).
    #[serde(default)]
    pub aesthetics: AestheticsOptions,
    /// Optional workspace-defined custom regex lint rules (`[[custom_rules]]`).
    #[serde(default)]
    pub custom_rules: Vec<CustomLintRule>,
}

impl Default for LintConfig {
    fn default() -> Self {
        Self {
            version: LINT_CONFIG_VERSION,
            rules: LintRules::default(),
            options: LintOptions::default(),
            aesthetics: AestheticsOptions::default(),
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
        validate_aesthetics(&self.aesthetics)?;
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

fn validate_aesthetics(a: &AestheticsOptions) -> Result<(), LintConfigError> {
    if a.min_paragraph_chars == 0 || a.min_paragraph_chars > 10_000 {
        return Err(LintConfigError::InvalidAesthetics(
            "aesthetics.min_paragraph_chars must be in 1..=10000".to_owned(),
        ));
    }
    if a.min_document_chars == 0 || a.min_document_chars > 100_000 {
        return Err(LintConfigError::InvalidAesthetics(
            "aesthetics.min_document_chars must be in 1..=100000".to_owned(),
        ));
    }
    for (name, val) in [
        (
            "aesthetics.max_paragraph_emphasis_ratio",
            a.max_paragraph_emphasis_ratio,
        ),
        (
            "aesthetics.max_document_emphasis_ratio",
            a.max_document_emphasis_ratio,
        ),
    ] {
        if !val.is_finite() || !(0.05..=1.0).contains(&val) {
            return Err(LintConfigError::InvalidAesthetics(format!(
                "{name} must be finite and in 0.05..=1.0, got {val}"
            )));
        }
    }
    for (name, val) in [
        ("aesthetics.strong_weight", a.strong_weight),
        ("aesthetics.highlight_weight", a.highlight_weight),
        ("aesthetics.emphasis_weight", a.emphasis_weight),
        ("aesthetics.code_span_weight", a.code_span_weight),
    ] {
        if !val.is_finite() || !(0.0..=5.0).contains(&val) {
            return Err(LintConfigError::InvalidAesthetics(format!(
                "{name} must be finite and in 0.0..=5.0, got {val}"
            )));
        }
    }
    Ok(())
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
    /// An `[aesthetics]` parameter is out of range or non-finite.
    InvalidAesthetics(String),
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
            Self::InvalidAesthetics(reason) => f.write_str(reason),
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
