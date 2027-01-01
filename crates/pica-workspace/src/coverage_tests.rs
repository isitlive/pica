#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;

use pica_buffer::Rope;

use crate::inbox::{NoteHandoffOptions, TargetCollisionPolicy, plan_note_handoff};
use crate::sidecar::{
    BlockPresentation, BookmarkRecord, DocumentPresentationRecord, HlcStamp, LwwEntry,
    MetaShardFile, PruneStalePresentationReport, ResolvedDocumentPresentation,
    build_line_bookmark_record, compute_document_fingerprints, resolve_bookmarks,
    resolve_presentation,
};

#[test]
fn presentation_bookmarks_and_resolution_cover_all_branches() {
    assert!(BlockPresentation::default().is_empty());
    assert!(
        !(BlockPresentation {
            code_wrap: Some(true),
            folded: None
        })
        .is_empty()
    );

    let long_line = format!(
        "# {}\n\n---\n\n\nBody text after blank\n",
        "VeryLongTitle".repeat(6)
    );
    let rope = Rope::from(long_line.as_str());
    let bm_heading = build_line_bookmark_record("bm-1".to_owned(), 1, &rope, 100);
    assert!(bm_heading.label.ends_with('…'));
    let bm_sym = build_line_bookmark_record("bm-2".to_owned(), 3, &rope, 200);
    assert_eq!(bm_sym.label, "---");
    let bm_blank = build_line_bookmark_record("bm-3".to_owned(), 4, &rope, 300);
    assert!(bm_blank.label.contains("VeryLongTitle"));
    let bm_clamped = build_line_bookmark_record("bm-4".to_owned(), 999, &rope, 400);
    assert!(bm_clamped.line <= rope.line_count());

    assert!(resolve_bookmarks(&[], &rope).is_empty());
    let prepended = Rope::from(format!("# Prepended\n\n{long_line}"));
    let relocated = resolve_bookmarks(
        &[
            bm_sym.clone(),
            BookmarkRecord {
                id: "bm-orphan".to_owned(),
                line: 2,
                label: "gone".to_owned(),
                selector: Some(crate::sidecar::TextQuoteSelector {
                    exact: "definitely-not-present-anywhere".to_owned(),
                    prefix: String::new(),
                    suffix: String::new(),
                    block_path: None,
                }),
                created_at_ms: 500,
            },
        ],
        &prepended,
    );
    assert_eq!(relocated.len(), 2);
    assert!(relocated[0].line <= relocated[1].line);

    let mut rec_a = DocumentPresentationRecord::default();
    assert!(rec_a.is_empty());
    let md = "```rust\nfn demo() {}\n```\n\n| A | B |\n| - | - |\n| 1 | 2 |\n";
    let fp = compute_document_fingerprints(md);
    let fold_key = fp.folds[0].fold_key.clone();
    rec_a.blocks.insert(
        fold_key.clone(),
        LwwEntry::live(
            BlockPresentation {
                code_wrap: Some(true),
                folded: Some(false),
            },
            HlcStamp::new(10, 0, "dev-a"),
        ),
    );
    rec_a.blocks.insert(
        "stale-fold".to_owned(),
        LwwEntry::live(
            BlockPresentation {
                code_wrap: None,
                folded: Some(true),
            },
            HlcStamp::new(11, 0, "dev-a"),
        ),
    );
    let mut rec_b = DocumentPresentationRecord::default();
    rec_b.bookmarks.insert(
        "bm-2".to_owned(),
        LwwEntry::live(bm_sym, HlcStamp::new(13, 0, "dev-b")),
    );
    let merged = rec_a.merge(rec_b);
    assert!(!merged.is_empty());
    assert!(merged.live_block(&fold_key).is_some());
    assert_eq!(merged.live_bookmarks().len(), 1);

    let resolved: ResolvedDocumentPresentation = resolve_presentation(&merged, &fp);
    assert!(resolved.block(&fold_key).is_some());
    assert!(resolved.has_stale_keys());
    assert_eq!(resolved.stale_fold_keys, vec!["stale-fold".to_owned()]);

    let shard = MetaShardFile::new("dev-a");
    assert_eq!(shard.device_id, "dev-a");
    assert!(shard.documents.is_empty());
    assert!(PruneStalePresentationReport::default().is_empty());
}

#[test]
fn handoff_plan_covers_error_self_same_workspace_bom_and_dedup_branches() {
    let dir = tempfile::tempdir().unwrap();
    let src_root = dir.path().join("src");
    let dst_root = dir.path().join("dst");
    let file_as_dst = dir.path().join("not-a-dir");
    fs::create_dir_all(src_root.join("subdir")).unwrap();
    fs::create_dir_all(&dst_root).unwrap();
    fs::write(&file_as_dst, b"x").unwrap();

    fs::write(
        src_root.join("note.md"),
        "\u{feff}# Note\n\n[self](note.md)\n[other](other.md)\n[esc](../outside.png)\n[miss](missing.png)\n[dir](subdir)\n[miss2](missing.png)\n",
    )
    .unwrap();
    fs::write(src_root.join("other.md"), "# Other\n").unwrap();

    // Target root is a regular file.
    assert!(
        plan_note_handoff(&NoteHandoffOptions {
            source_root: src_root.clone(),
            source_rel: "note.md".to_owned(),
            markdown_override: None,
            target_root: file_as_dst,
            target_dir: String::new(),
            desired_filename: "moved.md".to_owned(),
            collision_policy: TargetCollisionPolicy::AutoSuffix,
            remove_source: false,
            clean_source_vault: false,
        })
        .is_err()
    );

    // Cross-workspace plan surfaces all blocking issues & strips UTF-8 BOM.
    let cross_plan = plan_note_handoff(&NoteHandoffOptions {
        source_root: src_root.clone(),
        source_rel: "note.md".to_owned(),
        markdown_override: None,
        target_root: dir.path().join("future-dst"),
        target_dir: String::new(),
        desired_filename: "moved.md".to_owned(),
        collision_policy: TargetCollisionPolicy::AutoSuffix,
        remove_source: false,
        clean_source_vault: false,
    })
    .unwrap();
    assert!(cross_plan.has_bom);
    assert!(cross_plan.blocking_issues.len() >= 4);

    // Same-workspace plan with markdown_override and remove_source=true.
    let same_plan = plan_note_handoff(&NoteHandoffOptions {
        source_root: src_root.clone(),
        source_rel: "note.md".to_owned(),
        markdown_override: Some("# Override\n\n[other](other.md)\n[self](note.md)\n".to_owned()),
        target_root: src_root,
        target_dir: "moved".to_owned(),
        desired_filename: "renamed.md".to_owned(),
        collision_policy: TargetCollisionPolicy::FailIfExists,
        remove_source: true,
        clean_source_vault: false,
    })
    .unwrap();
    assert!(same_plan.blocking_issues.is_empty());
    assert_eq!(same_plan.planned_rewrites, 2);

    // `markdown_override` with `remove_source: true` on an absent source skips `source_base`.
    let absent_override = plan_note_handoff(&NoteHandoffOptions {
        source_root: dst_root.clone(),
        source_rel: "absent.md".to_owned(),
        markdown_override: Some("hi".to_owned()),
        target_root: dst_root.clone(),
        target_dir: String::new(),
        desired_filename: "out.md".to_owned(),
        collision_policy: TargetCollisionPolicy::AutoSuffix,
        remove_source: true,
        clean_source_vault: false,
    })
    .unwrap();
    assert!(absent_override.blocking_issues.is_empty());

    // Missing source path without `markdown_override` returns an explicit error.
    assert!(
        plan_note_handoff(&NoteHandoffOptions {
            source_root: dst_root.clone(),
            source_rel: "absent.md".to_owned(),
            markdown_override: None,
            target_root: dst_root,
            target_dir: String::new(),
            desired_filename: "out.md".to_owned(),
            collision_policy: TargetCollisionPolicy::AutoSuffix,
            remove_source: false,
            clean_source_vault: false,
        })
        .is_err()
    );
}
