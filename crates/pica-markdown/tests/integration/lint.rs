//! Default and configured CST-backed Markdown style lints.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pica_buffer::TextEdit;
use pica_markdown::{
    DiagnosticCode, DiagnosticSet, DiagnosticSeverity, DialectFlags, InputEdit, LintConfig,
    LintConfigError, LintLevel, LintOptions, LintRules, SyntaxTree, diagnostics,
    diagnostics_with_lints, preferred_lint_edits,
};

fn configured(text: &str, config: &LintConfig) -> DiagnosticSet {
    let tree = SyntaxTree::parse(text, DialectFlags::pica());
    diagnostics_with_lints(&tree, text, config)
}

fn only(text: &str, code: DiagnosticCode) -> pica_markdown::Diagnostic {
    let set = configured(text, &LintConfig::default());
    let found: Vec<_> = set.iter().filter(|item| item.code == code).collect();
    assert_eq!(found.len(), 1, "{text:?}: {set:?}");
    found[0].clone()
}

fn apply_edits(text: &str, edits: &[TextEdit]) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    for edit in edits {
        let start = edit.range.start.get();
        let end = edit.range.end.get();
        assert!(cursor <= start && start <= end && end <= text.len());
        assert!(text.is_char_boundary(start) && text.is_char_boundary(end));
        out.push_str(&text[cursor..start]);
        out.push_str(&edit.replacement);
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn apply_only(text: &str, code: DiagnosticCode) -> String {
    let diagnostic = only(text, code);
    let fix = diagnostic
        .fixes
        .iter()
        .find(|fix| fix.is_preferred)
        .expect("preferred fix");
    apply_edits(text, &fix.edits)
}

#[test]
fn defaults_are_zero_configuration_and_do_not_change_legacy_diagnostics() {
    let text = "para\n\nhard  \nbreak\n\n- one\n- two\n";
    let tree = SyntaxTree::parse(text, DialectFlags::pica());
    let legacy = diagnostics(&tree, text);
    assert!(legacy.iter().all(|item| !item.code.is_lint()));
    assert!(
        configured(text, &LintConfig::default()).is_empty(),
        "{:?}",
        configured(text, &LintConfig::default())
    );
}

#[test]
fn trailing_whitespace_respects_hard_breaks_and_literal_nodes() {
    let clean = "hard  \r\nbreak\r\nbackslash\\\r\nnext\r\n\r\n```\r\nliteral  \r\n```\r\n\r\n    indented \r\n\r\n`code \nspan`\r\n";
    let set = configured(clean, &LintConfig::default());
    assert!(
        set.iter().all(|item| item.code != DiagnosticCode::Vml001),
        "{set:?}"
    );

    for (text, expected) in [
        ("中文😀 \nnext\n", "中文😀\nnext\n"),
        ("tab\t\r\nnext\r\n", "tab\r\nnext\r\n"),
        ("eof😀  ", "eof😀"),
    ] {
        let diagnostic = only(text, DiagnosticCode::Vml001);
        let range = diagnostic.span.start.get()..diagnostic.span.end.get();
        assert!(matches!(&text[range], " " | "\t" | "  "));
        let fixed = apply_only(text, DiagnosticCode::Vml001);
        assert_eq!(fixed, expected);
        assert!(configured(&fixed, &LintConfig::default()).is_empty());
    }

    // Empty nested list marker keeps its single trailing space (#487, #620).
    let empty_nested = "1. a\n   - \n";
    let nested_diags = configured(empty_nested, &LintConfig::default());
    assert!(
        nested_diags
            .iter()
            .all(|item| item.code != DiagnosticCode::Vml001),
        "{nested_diags:?}"
    );
    let extra_nested = "1. a\n   -   \n";
    let fixed_nested = apply_only(extra_nested, DiagnosticCode::Vml001);
    assert_eq!(fixed_nested, "1. a\n   - \n");
}

#[test]
fn lint_levels_can_be_disabled_or_promoted_independently() {
    let text = "one \n\n\n- a\n* b\n";
    let mut config = LintConfig {
        rules: LintRules {
            trailing_whitespace: LintLevel::Error,
            mixed_list_markers: LintLevel::Off,
            consecutive_blank_lines: LintLevel::Off,
            emphasis_contrast: LintLevel::Off,
        },
        ..LintConfig::default()
    };
    let set = configured(text, &config);
    assert_eq!(set.len(), 1, "{set:?}");
    assert_eq!(set.as_slice()[0].code, DiagnosticCode::Vml001);
    assert_eq!(set.as_slice()[0].severity, DiagnosticSeverity::Error);

    config.rules.trailing_whitespace = LintLevel::Off;
    assert!(configured(text, &config).is_empty());
}

#[test]
fn adjacent_visual_lists_share_one_marker_but_blank_lines_start_a_new_group() {
    let text = "- one\n* two\n+ three\n\n- separate\n* after blank\n";
    let set = configured(text, &LintConfig::default());
    let mixed: Vec<_> = set
        .iter()
        .filter(|item| item.code == DiagnosticCode::Vml002)
        .collect();
    assert_eq!(mixed.len(), 3, "{set:?}");
    assert!(mixed.iter().all(|item| item.args[0].1 == "-"));

    let config = LintConfig {
        rules: LintRules {
            trailing_whitespace: LintLevel::Off,
            consecutive_blank_lines: LintLevel::Off,
            ..LintRules::default()
        },
        ..LintConfig::default()
    };
    let edits = preferred_lint_edits(&configured(text, &config)).expect("batch edits");
    let fixed = apply_edits(text, &edits);
    assert_eq!(
        fixed,
        "- one\n- two\n- three\n\n- separate\n- after blank\n"
    );
    assert!(configured(&fixed, &config).is_empty());
}

#[test]
fn excess_blank_lines_are_removed_without_touching_crlf_or_unicode() {
    let text = "前😀\r\n\r\n \r\n\r\n后\r\n";
    let diagnostic = only(text, DiagnosticCode::Vml003);
    assert_eq!(diagnostic.args[0].1, "3");
    let fixed = apply_only(text, DiagnosticCode::Vml003);
    assert_eq!(fixed, "前😀\r\n\r\n后\r\n");

    let config = LintConfig {
        options: LintOptions {
            max_consecutive_blank_lines: 3,
        },
        ..LintConfig::default()
    };
    let relaxed = configured(text, &config);
    assert!(
        relaxed
            .iter()
            .all(|item| item.code != DiagnosticCode::Vml003),
        "{relaxed:?}"
    );
}

#[test]
fn batch_fix_subsumes_overlap_and_preserves_incremental_equivalence() {
    let text = "前😀 \r\n\r\n \r\n\r\n- one\r\n* two\r\n";
    let tree = SyntaxTree::parse(text, DialectFlags::pica());
    let before = diagnostics_with_lints(&tree, text, &LintConfig::default());
    assert!(
        before
            .iter()
            .any(|item| item.code == DiagnosticCode::Vml001)
    );
    assert!(
        before
            .iter()
            .any(|item| item.code == DiagnosticCode::Vml003)
    );
    let edits = preferred_lint_edits(&before).expect("compatible batch");
    let fixed = apply_edits(text, &edits);
    assert_eq!(fixed, "前😀\r\n\r\n- one\r\n- two\r\n");

    let input = InputEdit::covering(&edits).expect("nonempty fix hull");
    let incremental = tree.reparse(fixed.as_str(), input);
    let full = SyntaxTree::parse(fixed.as_str(), DialectFlags::pica());
    assert_eq!(incremental.green(), full.green());
    assert_eq!(incremental.references(), full.references());
    assert_eq!(
        diagnostics_with_lints(&incremental, fixed.as_str(), &LintConfig::default()),
        diagnostics_with_lints(&full, fixed.as_str(), &LintConfig::default())
    );
    assert!(configured(&fixed, &LintConfig::default()).is_empty());
}

#[test]
fn invalid_configuration_values_are_explicit_errors() {
    let mut config = LintConfig {
        version: 2,
        ..LintConfig::default()
    };
    assert_eq!(
        config.validate(),
        Err(LintConfigError::UnsupportedVersion(2))
    );
    config.version = 1;
    for value in [0, 17] {
        config.options.max_consecutive_blank_lines = value;
        assert_eq!(
            config.validate(),
            Err(LintConfigError::InvalidBlankLineLimit(value))
        );
    }
}

#[test]
fn table_padding_merges_with_trailing_space_deletion_issue_622() {
    let text = "| a | b |\n|---|---|\n| 1 | \n";
    let tree = SyntaxTree::parse(text, DialectFlags::pica());
    let set = diagnostics_with_lints(&tree, text, &LintConfig::default());
    let edits =
        pica_markdown::preferred_diagnostic_edits(&set).expect("compatible insert + delete");
    let fixed = apply_edits(text, &edits);
    assert_eq!(fixed, "| a | b |\n|---|---|\n| 1 | |\n");
    let after_tree = SyntaxTree::parse(&fixed, DialectFlags::pica());
    assert!(diagnostics_with_lints(&after_tree, &fixed, &LintConfig::default()).is_empty());
}

#[test]
fn lint_cache_hits_reuses_structural_when_all_off_and_invalidates_on_config_or_reparse() {
    let text = "line with space  \n\n\n\n- one\n* two\n";
    let tree = SyntaxTree::parse(text, DialectFlags::pica());
    let default_cfg = LintConfig::default();
    let first = diagnostics_with_lints(&tree, text, &default_cfg);
    assert!(!first.is_empty());
    let stats_after_first = tree.diagnostic_cache_stats();
    assert!(stats_after_first.bytes > 0);
    let second = diagnostics_with_lints(&tree, text, &default_cfg);
    assert_eq!(first, second);

    // Changing LintConfig invalidates and recomputes.
    let mut stricter = default_cfg.clone();
    stricter.options.max_consecutive_blank_lines = 4;
    let adjusted = diagnostics_with_lints(&tree, text, &stricter);
    assert!(adjusted.iter().all(|d| d.code != DiagnosticCode::Vml003));
    assert_ne!(first, adjusted);

    // All-off config matches structural diagnostics directly.
    let off = LintConfig {
        rules: pica_markdown::LintRules {
            trailing_whitespace: LintLevel::Off,
            mixed_list_markers: LintLevel::Off,
            consecutive_blank_lines: LintLevel::Off,
            emphasis_contrast: LintLevel::Off,
        },
        ..LintConfig::default()
    };
    assert!(off.rules.all_off());
    assert_eq!(
        diagnostics_with_lints(&tree, text, &off),
        pica_markdown::diagnostics(&tree, text)
    );

    // Reparsing invalidates the cached linted result.
    let fixed = "line without space\n\n- one\n- two\n";
    let edit = InputEdit::covering(&[pica_buffer::TextEdit::replace(
        pica_buffer::BufferOffset::ZERO..pica_buffer::BufferOffset::new(text.len()),
        fixed.to_owned(),
    )])
    .expect("covering edit");
    let reparsed = tree.reparse(fixed, edit);
    assert!(diagnostics_with_lints(&reparsed, fixed, &default_cfg).is_empty());
}

#[test]
fn vml004_flags_over_emphasized_prose_and_allows_balanced_notes() {
    let balanced = "这是一个结构清晰的段落，只在**核心概念**上使用一次加粗，其余文字保持正常字重以便快速扫读。\n";
    let balanced_set = configured(balanced, &LintConfig::default());
    assert!(
        balanced_set
            .iter()
            .all(|d| d.code != DiagnosticCode::Vml004),
        "balanced prose should not warn: {balanced_set:?}"
    );

    let overdone = "**这一整段几乎全部都是加粗重点**，而且还叠加了==大段高亮标记强调每一个词==，导致读者根本看不出重点在哪里。\n";
    let set = configured(overdone, &LintConfig::default());
    let vml004: Vec<_> = set
        .iter()
        .filter(|d| d.code == DiagnosticCode::Vml004)
        .collect();
    assert_eq!(vml004.len(), 1, "{set:?}");
    assert_eq!(vml004[0].severity, DiagnosticSeverity::Warning);

    // Promoting `emphasis_contrast` to `error` enforces LaTeX-style strict aesthetics.
    let mut strict = LintConfig::default();
    strict.rules.emphasis_contrast = LintLevel::Error;
    let strict_set = configured(overdone, &strict);
    assert_eq!(
        strict_set
            .iter()
            .find(|d| d.code == DiagnosticCode::Vml004)
            .expect("VML004")
            .severity,
        DiagnosticSeverity::Error
    );
}

#[test]
fn vml005_custom_regex_rules_respect_scope_and_apply_capture_quickfix() {
    let cfg: LintConfig = toml::from_str(
        r#"
version = 1

[rules]
trailing_whitespace = "off"
mixed_list_markers = "off"
consecutive_blank_lines = "off"
emphasis_contrast = "off"

[[custom_rules]]
id = "no-todo"
severity = "error"
scope = "prose"
pattern = "TODO\\(([^)]+)\\)"
message = "Resolve TODO tag before publishing"
replacement = "DONE($1)"
"#,
    )
    .expect("parse custom lint toml");
    cfg.validate().expect("valid config");

    let text =
        "# Notes\n\nPlease fix TODO(auth) soon, not `TODO(code)`.\n\n```\nTODO(fenced)\n```\n";
    let set = configured(text, &cfg);
    assert_eq!(set.len(), 1, "code spans & fences must be ignored: {set:?}");
    let diag = &set.as_slice()[0];
    assert_eq!(diag.code, DiagnosticCode::Vml005);
    assert_eq!(diag.rule_code(), "no-todo");
    assert_eq!(diag.severity, DiagnosticSeverity::Error);
    assert_eq!(diag.fixes.len(), 1);

    let edits = pica_markdown::preferred_lint_edits(&set).expect("preferred edits");
    assert_eq!(
        apply_edits(text, &edits),
        "# Notes\n\nPlease fix DONE(auth) soon, not `TODO(code)`.\n\n```\nTODO(fenced)\n```\n"
    );
}
