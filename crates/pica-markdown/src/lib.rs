//! The single Markdown front end of Pica.
//!
//! Every consumer in the product — live rendering, source mode, structural
//! commands, diagnostics, workspace indexes, export and the Agent engine — reads
//! the same incremental lossless Green/Red concrete syntax tree built here.
//! See `docs/markdown-frontend.zh-CN.md`.
//!
//! This crate performs no file or network I/O and must never depend on `gpui`.

mod block;
mod block_ref;
mod block_ref_fast;
pub mod cst;
pub mod custom_syntax;
mod debug;
mod diagnostics;
mod dialect;
pub mod footnotes;
pub mod frontmatter;
mod green;
mod html;
mod html_safety;
mod inline;
mod lexer;
mod lru;
mod outline;
mod red;
mod refs;
mod syntax_kind;
pub mod tags;
mod text;
mod tree;
mod uri;

pub use block_ref::{
    BlockIndex, BlockRef, BlockRefParseError, BlockRefResolution, FINGERPRINT_ALPHABET,
    FINGERPRINT_LEN, IndexedBlock, MAX_EXCERPT_CHARS, StaleBlockRef, StaleRefReason,
    block_kind_name, compute_block_fingerprint, format_path, summarize_excerpt,
};
pub use custom_syntax::{
    BlockAttributeOverrides, BlockExportStrategy, BorderLineStyle, CompiledSyntaxRules,
    ConflictKind, ConflictSeverity, CustomBlockKind, CustomBlockMatch, CustomBlockRule,
    CustomInlineRule, CustomSyntaxRuleSet, EditSemantics, ExportDegradeTarget,
    InlineExportStrategy, InlineRuleMatch, SyntaxCheckReport, SyntaxConflict,
    WORKSPACE_SYNTAX_FILE, check_syntax_rules, collect_protected_ranges,
    degrade_markdown_for_export,
};
pub use debug::debug_tree;
pub use diagnostics::{
    CodeAction, CodeActionKind, CustomLintRule, CustomLintScope, Diagnostic, DiagnosticCacheStats,
    DiagnosticCode, DiagnosticSet, DiagnosticSeverity, LINT_CONFIG_VERSION, LintConfig,
    LintConfigError, LintFixError, LintLevel, LintOptions, LintRules, MAX_CONSECUTIVE_BLANK_LINES,
    MAX_CUSTOM_LINT_RULES, MIN_CONSECUTIVE_BLANK_LINES, diagnostics, diagnostics_with_lints,
    diagnostics_with_lints_cancellable, preferred_diagnostic_edits, preferred_lint_edits,
};
pub use dialect::DialectFlags;
pub use footnotes::{FootnoteDef, FootnoteIndex};
pub use green::{GreenChild, GreenNode, GreenToken, NodeFlags};
pub use html::{HtmlOptions, RawHtml, UrlPolicy, render_html};
pub use html_safety::{
    HtmlImageTag, HtmlIssue, HtmlIssueKind, HtmlMediaAttr, is_safe_url, rewrite_html_images,
    sanitize_html, scan_html, scan_html_img_tags, scan_html_link_attrs, scan_html_media_attrs,
    scan_html_media_references,
};
pub use inline::{InlineCacheStats, decode_reference, parse_inline, unescape};
pub use lexer::{Tokens, token_text_matches, tokenize};
pub use outline::{OutlineItem, block_preview_text, outline, slugify};
/// The change hull accepted by [`SyntaxTree::reparse`], re-exported from
/// `pica-buffer` so the buffer and the parser share one definition.
pub use pica_buffer::InputEdit;
pub use red::{RedElement, RedNode, RedToken};
pub use refs::{FootnoteEntry, LinkDefinition, ReferenceIndex, ReferenceSnapshot, normalize_label};
pub use syntax_kind::{SyntaxKind, TokenKind};
pub use tree::{BlockChange, SyntaxId, SyntaxTree};
pub use uri::{is_link_scheme_allowed, uri_scheme};
