//! Identity- and epoch-aware diagnostic cache regressions.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::diagnostics_support::apply;
use pica_buffer::{BufferOffset, TextEdit};
use pica_markdown::{DiagnosticCode, DialectFlags, InputEdit, SyntaxTree, diagnostics};

fn replace(
    tree: &SyntaxTree,
    old: &str,
    range: std::ops::Range<usize>,
    text: &str,
) -> (SyntaxTree, String) {
    let new = format!("{}{text}{}", &old[..range.start], &old[range.end..]);
    let edit = InputEdit::covering(&[TextEdit::replace(
        BufferOffset::new(range.start)..BufferOffset::new(range.end),
        text,
    )])
    .unwrap();
    (tree.reparse(new.as_str(), edit), new)
}

#[test]
fn untouched_blocks_hit_and_all_cached_coordinates_are_rebased() {
    let source = "first paragraph\n\nUse `代码🙂 here\n";
    let tree = SyntaxTree::parse(source, DialectFlags::pica());
    let before = diagnostics(&tree, source);
    let initial = tree.diagnostic_cache_stats();
    assert_eq!(initial.misses, tree.top_level_count() as u64);
    assert!(initial.bytes > 0);
    assert!(initial.bytes <= (64 + 16) * 1024 * 1024);
    assert_eq!(diagnostics(&tree, source), before);
    assert_eq!(
        tree.diagnostic_cache_stats().entries,
        tree.top_level_count()
    );

    let (after, source) = replace(&tree, source, 0..0, "前缀🙂 ");
    assert_eq!(after.reference_epoch(), tree.reference_epoch());
    let set = diagnostics(&after, &source);
    let diagnostic = set
        .iter()
        .find(|item| item.code == DiagnosticCode::Vmd003)
        .unwrap();
    assert_eq!(
        &source[diagnostic.span.start.get()..diagnostic.span.end.get()],
        "`"
    );
    let fixed = apply(&source, &diagnostic.fixes[0]);
    let reparsed = SyntaxTree::parse(fixed.as_str(), DialectFlags::pica());
    assert!(
        !diagnostics(&reparsed, &fixed)
            .iter()
            .any(|d| d.code == DiagnosticCode::Vmd003)
    );
    assert!(after.diagnostic_cache_stats().hits >= 1);
    assert_eq!(
        set,
        diagnostics(
            &SyntaxTree::parse(source.as_str(), DialectFlags::pica()),
            source.as_str()
        )
    );
}

#[test]
fn reference_changes_invalidate_untouched_blocks() {
    let source = "see [text][defined]\n\n[defined]: /one\n";
    let tree = SyntaxTree::parse(source, DialectFlags::pica());
    let before = diagnostics(&tree, source);
    assert!(!before.iter().any(|d| d.code == DiagnosticCode::Vmd101));
    let misses = tree.diagnostic_cache_stats().misses;
    let at = source.rfind("[defined]").unwrap();
    let (after, source) = replace(&tree, source, at + 1..at + 8, "renamed");
    assert_ne!(after.reference_epoch(), tree.reference_epoch());
    let set = diagnostics(&after, &source);
    assert!(set.iter().any(|d| d.code == DiagnosticCode::Vmd101));
    assert!(after.diagnostic_cache_stats().misses > misses);
    assert_eq!(
        set,
        diagnostics(
            &SyntaxTree::parse(source.as_str(), DialectFlags::pica()),
            source.as_str()
        )
    );
}

#[test]
fn a_document_larger_than_the_cache_keeps_its_complete_diagnostics() {
    let source = "Use `代码🙂 here\n";
    let tree = SyntaxTree::parse(source, DialectFlags::pica());
    assert!(!diagnostics(&tree, source).is_empty());
    assert!(tree.diagnostic_cache_stats().entries > 0);

    let paragraphs = "paragraph\n\n".repeat(33_000);
    let (large, source) = replace(&tree, source, 0..0, &paragraphs);
    assert!(large.top_level_count() > 65_536);
    let first = diagnostics(&large, source.as_str());
    let diagnostic = first
        .iter()
        .find(|item| item.code == DiagnosticCode::Vmd003)
        .unwrap();
    assert_eq!(
        &source[diagnostic.span.start.get()..diagnostic.span.end.get()],
        "`"
    );
    let stats = large.diagnostic_cache_stats();
    assert_eq!(
        stats.entries,
        large.top_level_count(),
        "documents above 65,536 blocks retain persistent incremental block caching"
    );
    assert_eq!(diagnostics(&large, source.as_str()), first);
    assert_eq!(
        large.diagnostic_cache_stats(),
        stats,
        "the full result is cached"
    );

    // Editing one block in a >65,536-block document must reuse untouched blocks
    // incrementally and match a fresh parse byte-for-byte.
    let (edited, edited_source) = replace(&large, source.as_str(), 0..9, "updated");
    let inc = diagnostics(&edited, edited_source.as_str());
    let after_stats = edited.diagnostic_cache_stats();
    assert!(
        after_stats.hits > stats.hits + 60_000,
        "expected >60k incremental cache hits on >65k-block edit, got {} -> {}",
        stats.hits,
        after_stats.hits
    );
    let full = SyntaxTree::parse(edited_source.as_str(), DialectFlags::pica());
    assert_eq!(inc, diagnostics(&full, edited_source.as_str()));
}

#[test]
fn incremental_diagnostics_with_lints_matches_full_parse_across_edits() {
    use pica_markdown::{LintConfig, diagnostics_with_lints};

    let cfg = LintConfig::default();
    let initial = "# Title\n\npara with space   \n\n\n\n- one\n* two\n\npara at end  ";
    let mut tree = SyntaxTree::parse(initial, DialectFlags::pica());
    let mut doc = initial.to_owned();
    assert_eq!(
        diagnostics_with_lints(&tree, doc.as_str(), &cfg),
        diagnostics_with_lints(
            &SyntaxTree::parse(doc.as_str(), DialectFlags::pica()),
            doc.as_str(),
            &cfg
        )
    );

    // 1. Edit first heading -> shifts all downstream VML001/VML002/VML003 blocks.
    let (next, next_doc) = replace(&tree, &doc, 2..7, "Longer Heading Title");
    tree = next;
    doc = next_doc;
    assert_eq!(
        diagnostics_with_lints(&tree, doc.as_str(), &cfg),
        diagnostics_with_lints(
            &SyntaxTree::parse(doc.as_str(), DialectFlags::pica()),
            doc.as_str(),
            &cfg
        )
    );

    // 2. Break the adjacent list run by inserting a blank line between `- one` and `* two`.
    let star_at = doc.find("* two").unwrap();
    let (next, next_doc) = replace(&tree, &doc, star_at..star_at, "\n");
    tree = next;
    doc = next_doc;
    assert_eq!(
        diagnostics_with_lints(&tree, doc.as_str(), &cfg),
        diagnostics_with_lints(
            &SyntaxTree::parse(doc.as_str(), DialectFlags::pica()),
            doc.as_str(),
            &cfg
        )
    );

    // 3. Rejoin the adjacent list run and verify VML002 reappears identically.
    let star_at = doc.find("* two").unwrap();
    let (next, next_doc) = replace(&tree, &doc, star_at - 1..star_at, "");
    tree = next;
    doc = next_doc;
    let inc = diagnostics_with_lints(&tree, doc.as_str(), &cfg);
    assert!(inc.iter().any(|d| d.code == DiagnosticCode::Vml002));
    assert_eq!(
        inc,
        diagnostics_with_lints(
            &SyntaxTree::parse(doc.as_str(), DialectFlags::pica()),
            doc.as_str(),
            &cfg
        )
    );

    // 4. Delete trailing paragraph so an earlier block becomes EOF.
    let end_para = doc.find("\n\npara at end").unwrap();
    let (next, next_doc) = replace(&tree, &doc, end_para..doc.len(), "");
    tree = next;
    doc = next_doc;
    assert_eq!(
        diagnostics_with_lints(&tree, doc.as_str(), &cfg),
        diagnostics_with_lints(
            &SyntaxTree::parse(doc.as_str(), DialectFlags::pica()),
            doc.as_str(),
            &cfg
        )
    );
}

#[test]
fn has_custom_fence_tracks_edits_in_o1() {
    let plain = "# Heading\n\nJust normal prose.\n\n```rust\n:::\n```\n";
    let tree = SyntaxTree::parse(plain, DialectFlags::pica());
    assert!(!tree.has_custom_fence());

    let (with_fence, with_fence_src) = replace(
        &tree,
        plain,
        plain.len()..plain.len(),
        "\n:::note\nhello\n:::\n",
    );
    assert!(with_fence.has_custom_fence());

    let fence_start = with_fence_src.find(":::note").unwrap();
    let (removed, _) = replace(
        &with_fence,
        &with_fence_src,
        fence_start..with_fence_src.len(),
        "",
    );
    assert!(!removed.has_custom_fence());
}
