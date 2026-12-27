//! Issue #595: 5 Agent-pitfall diagnostic rules (`VMD007`, `VMD008`, `VMD009`,
//! `VMD105`, `VMD106`) and fast top-level `BlockIndex` lookup.

use crate::diagnostics_support::{apply, diags, with_code};
use pica_markdown::{
    BlockIndex, BlockRef, CodeActionKind, DiagnosticCode, DiagnosticSeverity, DialectFlags,
    SyntaxTree,
};

#[test]
fn vmd007_detects_nested_fence_and_escalates_outer_delimiters() {
    // Premature split: outer ```markdown closed by inner ``` leaving stray trailing ```.
    let broken = "```markdown\nExample:\n```rust\nfn main() {}\n```\n```\n";
    let found = with_code(broken, DiagnosticCode::Vmd007);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].severity, DiagnosticSeverity::Error);
    let fix = found[0]
        .fixes
        .iter()
        .find(|f| f.kind == CodeActionKind::EscalateCodeFence && f.is_preferred)
        .expect("EscalateCodeFence preferred fix");
    let fixed = apply(broken, fix);
    assert!(fixed.starts_with("````markdown\n"), "fixed={fixed:?}");
    assert!(fixed.ends_with("````\n"), "fixed={fixed:?}");
    assert!(
        diags(&fixed).is_empty(),
        "escalated fence should clear VMD007 and VMD001: {:?}",
        diags(&fixed)
    );
}

#[test]
fn vmd008_detects_unpaired_and_misplaced_fold_markers_and_ignores_code() {
    let valid_in_code = "```md\n:::fold unclosed inside code\n<!-- fold -->\n```\n";
    assert!(with_code(valid_in_code, DiagnosticCode::Vmd008).is_empty());

    let unclosed_dir = ":::fold Details\nHidden body\n";
    let found = with_code(unclosed_dir, DiagnosticCode::Vmd008);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].severity, DiagnosticSeverity::Error);
    let fix = found[0]
        .fixes
        .iter()
        .find(|f| f.kind == CodeActionKind::CloseFoldMarker && f.is_preferred)
        .expect("CloseFoldMarker fix");
    let fixed = apply(unclosed_dir, fix);
    assert!(
        with_code(&fixed, DiagnosticCode::Vmd008).is_empty(),
        "fixed={fixed:?}"
    );

    let unclosed_html = "<!-- fold -->\nBody\n";
    let html_found = with_code(unclosed_html, DiagnosticCode::Vmd008);
    assert_eq!(html_found.len(), 1);
    let fixed_html = apply(unclosed_html, &html_found[0].fixes[0]);
    assert!(with_code(&fixed_html, DiagnosticCode::Vmd008).is_empty());

    let cross_nested = "<!-- fold -->\n\n:::fold Inner\n\n<!-- /fold -->\n\n:::\n";
    let cross = with_code(cross_nested, DiagnosticCode::Vmd008);
    assert!(
        cross
            .iter()
            .any(|d| d.args.iter().any(|(k, v)| k == "kind" && v == "misplaced")),
        "{cross:?}"
    );

    let stray_close = "Paragraph\n\n:::\n";
    let stray = with_code(stray_close, DiagnosticCode::Vmd008);
    assert_eq!(stray.len(), 1);
    assert!(
        stray[0]
            .args
            .iter()
            .any(|(k, v)| k == "kind" && v == "unmatched_close")
    );
}

#[test]
fn vmd009_detects_inline_math_boundary_spaces_and_fullwidth_punctuation() {
    let doc = "Value $ x + y $ and $a，b＋（c）$ and valid $\\text{中文，说明}+1$.\n";
    let found = with_code(doc, DiagnosticCode::Vmd009);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0]
            .args
            .iter()
            .any(|(k, v)| k == "kind" && v == "boundary_whitespace")
    );
    assert!(
        found[1]
            .args
            .iter()
            .any(|(k, v)| k == "kind" && v == "fullwidth_punctuation")
    );

    let fix0 = found[0]
        .fixes
        .iter()
        .find(|f| f.kind == CodeActionKind::NormalizeInlineMath && f.is_preferred)
        .unwrap();
    let step1 = apply(doc, fix0);
    assert!(step1.contains("$x + y$"), "step1={step1:?}");

    let found2 = with_code(&step1, DiagnosticCode::Vmd009);
    assert_eq!(found2.len(), 1);
    let step2 = apply(&step1, &found2[0].fixes[0]);
    assert!(step2.contains("$a,b+(c)$"), "step2={step2:?}");
    assert!(step2.contains("$\\text{中文，说明}+1$"), "step2={step2:?}");
    assert!(with_code(&step2, DiagnosticCode::Vmd009).is_empty());
}

#[test]
fn vmd105_detects_heading_level_skip_and_duplicate_anchor_slugs() {
    let doc = "# Title\n\n### Skipped\n\n## Intro\n\n## Intro\n";
    let found = with_code(doc, DiagnosticCode::Vmd105);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0]
            .args
            .iter()
            .any(|(k, v)| k == "kind" && v == "level_skip")
    );
    let fix = found[0]
        .fixes
        .iter()
        .find(|f| f.kind == CodeActionKind::NormalizeHeadingLevel && f.is_preferred)
        .expect("NormalizeHeadingLevel fix");
    let fixed = apply(doc, fix);
    assert!(fixed.contains("## Skipped\n"), "fixed={fixed:?}");
    assert!(
        found[1]
            .args
            .iter()
            .any(|(k, v)| k == "kind" && v == "duplicate_slug")
    );
}

#[test]
fn vmd106_detects_host_absolute_paths_without_flagging_site_root_or_web_urls() {
    let doc = "\
[mac](/Users/alice/Desktop/spec.md)\n\
![win](C:\\Users\\bob\\pic.png)\n\
[uri](file:///home/dev/a.md)\n\
[home](~/notes/todo.md)\n\
[ok-site](/docs/getting-started)\n\
[ok-web](https://example.com/Users/alice)\n\
[ok-rel](./images/pic.png)\n\
";
    let found = with_code(doc, DiagnosticCode::Vmd106);
    assert_eq!(found.len(), 4, "{found:?}");
    for diag in &found {
        assert!(
            diag.fixes
                .iter()
                .any(|f| f.kind == CodeActionKind::RewriteRelativePath)
        );
    }
}

#[test]
fn fast_top_level_block_ref_resolution_matches_full_index() {
    let doc = "# Heading\n\nParagraph one.\n\n| A | B |\n| - | - |\n| 1 | 2 |\n";
    let tree = SyntaxTree::parse(doc, DialectFlags::pica());
    let full = BlockIndex::build(&tree, doc);
    for block in full.top_level_blocks() {
        let parsed = BlockRef::parse(&block.block_ref).unwrap();
        let fast = BlockIndex::try_resolve_top_level_exact(&tree, doc, &parsed)
            .expect("exact fast-path match");
        assert_eq!(&fast, block);
    }
}
