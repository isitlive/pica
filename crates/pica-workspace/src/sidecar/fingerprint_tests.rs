#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

#[test]
fn duplicate_tables_get_stable_occurrence_keys_and_column_changes_invalidate() {
    let doc = "\
# Report

| Name | Score |
| --- | --- |
| Alice | 95 |

Paragraph between tables.

|  Name  |  Score  |
| --- | --- |
| Bob | 88 |
";
    let fps = compute_document_fingerprints(doc);
    assert_eq!(fps.tables.len(), 2);
    assert_eq!(fps.tables[0].base_hash, fps.tables[1].base_hash);
    assert_eq!(fps.tables[0].occurrence, 0);
    assert_eq!(fps.tables[1].occurrence, 1);
    assert_ne!(fps.tables[0].table_key, fps.tables[1].table_key);
    assert_eq!(fps.tables[0].column_count, 2);
    assert_eq!(fps.tables[0].headers, vec!["Name", "Score"]);
    assert!(doc[fps.tables[0].byte_range.clone()].starts_with("| Name | Score |"));

    // Adding a column changes table_key so stale presentation overlays cannot misapply.
    let altered = "| Name | Score | Grade |\n| --- | --- | --- |\n| Alice | 95 | A |\n";
    let altered_fps = compute_document_fingerprints(altered);
    assert_eq!(altered_fps.tables.len(), 1);
    assert_ne!(altered_fps.tables[0].base_hash, fps.tables[0].base_hash);
}

#[test]
fn fingerprints_code_blocks_callouts_and_custom_fold_card_blocks() {
    let doc = "\
```rust
fn main() {}
```

```rust
fn main() {}
```

    indented_line();

> [!NOTE] Heads up
> Important detail.

:::fold Expand details
Hidden body content.
:::

:::card Overview
Summary card body.
:::
";
    let fps = compute_document_fingerprints(doc);
    assert_eq!(fps.folds.len(), 6);
    assert_eq!(fps.folds[0].kind, FoldBlockKind::FencedCode);
    assert_eq!(fps.folds[1].kind, FoldBlockKind::FencedCode);
    assert_eq!(fps.folds[0].base_hash, fps.folds[1].base_hash);
    assert_eq!(fps.folds[0].occurrence, 0);
    assert_eq!(fps.folds[1].occurrence, 1);
    assert_eq!(fps.folds[2].kind, FoldBlockKind::IndentedCode);
    assert_eq!(fps.folds[3].kind, FoldBlockKind::Callout);
    assert_eq!(fps.folds[4].kind, FoldBlockKind::CustomFold);
    assert_eq!(fps.folds[5].kind, FoldBlockKind::CustomCard);
}
use crate::sidecar::{BlockPresentation, HlcStamp, LwwEntry, TablePresentation};
use pica_buffer::{BufferOffset, InputEdit, Rope};

const TABLE: &str = "| A | B |\n| --- | --- |\n| 甲 | 1 |\n\n";
const CODE: &str = "~~~rust\nfn main() {}\n~~~\n\n";

fn verify(index: &mut PresentationIndex, tree: &SyntaxTree, text: &str) {
    index.update(tree, &Rope::from(text));
    let full = compute_document_fingerprints(text);
    assert_eq!(index.entries.len(), full.tables.len() + full.folds.len());
    let mut stored = DocumentPresentationRecord::default();
    let stamp = HlcStamp::new(1, 1, "test");
    for t in &full.tables {
        assert_eq!(
            index.table_key(t.byte_range.clone()),
            Some(t.table_key.as_str())
        );
        stored.tables.insert(
            t.table_key.clone(),
            LwwEntry::live(
                TablePresentation {
                    widths: vec![Some(125.0)],
                    ..Default::default()
                },
                stamp.clone(),
            ),
        );
    }
    for f in &full.folds {
        assert_eq!(
            index.fold_key(f.byte_range.clone(), &[f.kind]),
            Some(f.fold_key.as_str())
        );
        stored.blocks.insert(
            f.fold_key.clone(),
            LwwEntry::live(
                BlockPresentation {
                    folded: Some(true),
                    ..Default::default()
                },
                stamp.clone(),
            ),
        );
    }
    stored.blocks.insert(
        "fold:lost#0".into(),
        LwwEntry::live(BlockPresentation::default(), stamp.clone()),
    );
    stored.tables.insert(
        "broken".into(),
        LwwEntry::live(TablePresentation::default(), stamp),
    );
    assert_eq!(index.resolve(&stored), resolve_presentation(&stored, &full));
}

fn replace(tree: &SyntaxTree, text: &mut String, old: &str, new: &str) -> SyntaxTree {
    let start = text.find(old).unwrap();
    text.replace_range(start..start + old.len(), new);
    tree.reparse(
        text,
        InputEdit {
            start: BufferOffset::new(start),
            old_end: BufferOffset::new(start + old.len()),
            new_end: BufferOffset::new(start + new.len()),
        },
    )
}

#[test]
fn edits_before_duplicates_retain_canonical_keys_and_ranges() {
    let mut index = PresentationIndex::default();
    let mut text = format!(
        "# 记录\n\n{TABLE}{CODE}{TABLE}{CODE}> [!NOTE] 内容\n> ~~~rust\n> fn main() {{}}\n> ~~~\n\n尾声\n"
    );
    let mut tree = SyntaxTree::parse(&text, DialectFlags::pica());
    verify(&mut index, &tree, &text);
    for (old, new) in [
        ("记录", "题🙂"),
        (TABLE, ""),
        (CODE, ""),
        ("", TABLE),
        ("", CODE),
        ("甲", "乙"),
        ("A", "新"),
        ("尾声", "尾声\n\n:::fold 标题\n\n内容\n\n:::\n"),
        ("内容\n\n:::", "内容\n\n?"),
        ("?", ":::"),
    ] {
        tree = replace(&tree, &mut text, old, new);
        verify(&mut index, &tree, &text);
    }
    for i in 0..48 {
        tree = replace(&tree, &mut text, "尾声", "尾声★");
        if i == 3 || i == 47 {
            verify(&mut index, &tree, &text);
        }
    }
    verify(&mut index, &SyntaxTree::parse("", DialectFlags::pica()), "");
}

#[test]
fn empty_metadata_keeps_repeated_block_keys_lazy_and_shared() {
    let source = format!("{TABLE}{CODE}").repeat(800);
    let tree = SyntaxTree::parse(&source, DialectFlags::pica());
    let mut index = PresentationIndex::default();
    index.update(&tree, &source);
    assert_eq!(
        index.resolve(&DocumentPresentationRecord::default()),
        ResolvedDocumentPresentation::default()
    );
    assert_eq!(index.entries.len(), 1600);
    assert!(index.entries.iter().all(|e| e.key.get().is_none()));
    assert!(Arc::ptr_eq(
        &index.entries[1].block,
        &index.entries[1599].block
    ));
    let end = source.len() - 6;
    assert!(
        index
            .fold_key(end..end + 1, &[FoldBlockKind::FencedCode])
            .unwrap()
            .ends_with("#799")
    );
    assert_eq!(
        index
            .entries
            .iter()
            .filter(|e| e.key.get().is_some())
            .count(),
        1
    );
}
