//! Integration tests for `pica inbox` (list/read/new/move/merge + dry-run/json)
//! and `.pica-meta` sidecar cleanup in `pica clean --sidecars`.

use std::fs;
use std::io::Cursor;

use clap::Parser as _;
use pica_cli::{Cli, Outcome, run as run_cli};
use pica_workspace::{BlockPresentation, SidecarStore};
use serde_json::Value;

fn png_1x1() -> Vec<u8> {
    // Valid minimal 1x1 RGB PNG.
    let mut png = Vec::new();
    png.extend_from_slice(&[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ]);
    png
}

fn invoke(argv: &[&str], stdin_bytes: &[u8]) -> (Result<Outcome, pica_cli::CliError>, String) {
    let mut full = vec!["pica"];
    full.extend_from_slice(argv);
    let cli = Cli::try_parse_from(full).expect("parse cli");
    let mut input = Cursor::new(stdin_bytes);
    let mut out = Vec::new();
    let res = run_cli(&cli, &mut input, &mut out);
    (res, String::from_utf8(out).expect("utf8 stdout"))
}

#[test]
fn inbox_list_read_new_move_and_merge_with_media_and_dry_run() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path().join("inbox");
    let ws = tmp.path().join("workspace");
    fs::create_dir_all(inbox.join(".pica-assets/images")).unwrap();
    fs::create_dir_all(ws.join("notes")).unwrap();

    let inbox_s = inbox.to_str().unwrap();
    let ws_s = ws.to_str().unwrap();

    // Seed an inbox note with a local image in inbox `.pica-assets/images/`.
    fs::write(inbox.join(".pica-assets/images/pic.png"), png_1x1()).unwrap();
    fs::write(
        inbox.join("2026-12-29-1000.md"),
        "# Quick Idea\n\nSee image: ![diagram](.pica-assets/images/pic.png)\n",
    )
    .unwrap();
    fs::write(inbox.join("2026-12-29-0900.md"), "").unwrap();

    // 1. `pica inbox list --json` & `--non-empty`
    let (res, out) = invoke(&["inbox", "--inbox-dir", inbox_s, "list", "--json"], b"");
    assert_eq!(res.unwrap(), Outcome::Success);
    let list_json: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(list_json["count"], 2);

    let (res, out) = invoke(
        &[
            "inbox",
            "--inbox-dir",
            inbox_s,
            "list",
            "--non-empty",
            "--json",
        ],
        b"",
    );
    assert_eq!(res.unwrap(), Outcome::Success);
    let filtered: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(filtered["count"], 1);
    assert_eq!(filtered["notes"][0]["rel_path"], "2026-12-29-1000.md");

    // 2. `pica inbox read --json`
    let (res, out) = invoke(
        &[
            "inbox",
            "--inbox-dir",
            inbox_s,
            "read",
            "2026-12-29-1000.md",
            "--json",
        ],
        b"",
    );
    assert_eq!(res.unwrap(), Outcome::Success);
    let read_json: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(read_json["title"], "Quick Idea");
    assert!(
        read_json["content"]
            .as_str()
            .unwrap()
            .contains("![diagram](.pica-assets/images/pic.png)")
    );

    // 3. `pica inbox move --dry-run --json` does not mutate disk
    let (res, out) = invoke(
        &[
            "inbox",
            "--inbox-dir",
            inbox_s,
            "move",
            "2026-12-29-1000.md",
            "--workspace",
            ws_s,
            "--dir",
            "notes",
            "--dry-run",
            "--json",
        ],
        b"",
    );
    assert_eq!(res.unwrap(), Outcome::Success);
    let dry_move: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(dry_move["dry_run"], true);
    assert_eq!(dry_move["ready"], true);
    assert_eq!(dry_move["resources"].as_array().unwrap().len(), 1);
    assert!(inbox.join("2026-12-29-1000.md").is_file());
    assert!(!ws.join("notes/Quick Idea.md").exists());

    // 4. Real `pica inbox move --json` migrates media, rewrites link, removes source
    let (res, out) = invoke(
        &[
            "inbox",
            "--inbox-dir",
            inbox_s,
            "move",
            "2026-12-29-1000.md",
            "--workspace",
            ws_s,
            "--dir",
            "notes",
            "--json",
        ],
        b"",
    );
    assert_eq!(res.unwrap(), Outcome::Success);
    let move_json: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(move_json["ok"], true);
    assert_eq!(move_json["report"]["migrated_media"], 1);
    assert_eq!(move_json["report"]["rewritten_links"], 1);
    assert_eq!(move_json["report"]["removed_source"], true);
    assert!(!inbox.join("2026-12-29-1000.md").exists());
    let moved_rel = move_json["report"]["target_rel_path"].as_str().unwrap();
    let moved_body = fs::read_to_string(ws.join(moved_rel)).unwrap();
    assert!(moved_body.contains("../.pica-assets/images/"));

    // 5. `pica inbox new --stdin --json` + `pica inbox merge --heading` (with media + dry-run)
    fs::write(
        ws.join("notes/target.md"),
        "# Project Log\n\n## Ideas\n\nExisting idea.\n\n## Next\n\nDone.\n",
    )
    .unwrap();
    fs::write(inbox.join(".pica-assets/images/shot.png"), png_1x1()).unwrap();
    let (res, out) = invoke(
        &[
            "inbox",
            "--inbox-dir",
            inbox_s,
            "new",
            "--title",
            "Capture",
            "--stdin",
            "--json",
        ],
        b"Attached ![shot](.pica-assets/images/shot.png)\n",
    );
    assert_eq!(res.unwrap(), Outcome::Success);
    let created_json: Value = serde_json::from_str(&out).unwrap();
    let created_rel = created_json["rel_path"].as_str().unwrap().to_owned();

    // Dry-run merge first
    let (res, out) = invoke(
        &[
            "inbox",
            "--inbox-dir",
            inbox_s,
            "merge",
            &created_rel,
            "--workspace",
            ws_s,
            "--target",
            "notes/target.md",
            "--heading",
            "Ideas",
            "--dry-run",
            "--json",
        ],
        b"",
    );
    assert_eq!(res.unwrap(), Outcome::Success);
    let dry_merge: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(dry_merge["dry_run"], true);
    assert_eq!(dry_merge["ready"], true);
    assert!(inbox.join(&created_rel).is_file());

    // Real merge
    let (res, out) = invoke(
        &[
            "inbox",
            "--inbox-dir",
            inbox_s,
            "merge",
            &created_rel,
            "--workspace",
            ws_s,
            "--target",
            "notes/target.md",
            "--heading",
            "Ideas",
            "--separator",
            "---",
            "--json",
        ],
        b"",
    );
    assert_eq!(res.unwrap(), Outcome::Success);
    let merge_json: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(merge_json["ok"], true);
    assert_eq!(merge_json["report"]["removed_source"], true);
    assert_eq!(merge_json["report"]["rewritten_links"], 1);
    assert!(!inbox.join(&created_rel).exists());

    let merged_doc = fs::read_to_string(ws.join("notes/target.md")).unwrap();
    let ideas_pos = merged_doc.find("## Ideas").unwrap();
    let capture_pos = merged_doc.find("# Capture").unwrap();
    let next_pos = merged_doc.find("## Next").unwrap();
    assert!(
        ideas_pos < capture_pos && capture_pos < next_pos,
        "{merged_doc}"
    );
    assert!(
        merged_doc.contains("../.pica-assets/images/"),
        "{merged_doc}"
    );
}

#[test]
fn clean_sidecars_removes_orphaned_pica_meta_entries_only() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    fs::write(ws.join("keep.md"), "# Keep\n").unwrap();
    fs::write(ws.join("gone.md"), "# Gone\n").unwrap();
    let mut store = SidecarStore::open(ws, "dev-test").unwrap();
    store
        .set_block_presentation(
            "keep.md",
            "fold:h1",
            BlockPresentation {
                code_wrap: None,
                folded: Some(true),
            },
        )
        .unwrap();
    store
        .set_block_presentation(
            "gone.md",
            "fold:h1",
            BlockPresentation {
                code_wrap: None,
                folded: Some(true),
            },
        )
        .unwrap();
    fs::remove_file(ws.join("gone.md")).unwrap();

    let ws_s = ws.to_str().unwrap();
    let (res, out) = invoke(
        &[
            "clean",
            "--workspace",
            ws_s,
            "--sidecars",
            "--dry-run",
            "--json",
        ],
        b"",
    );
    assert_eq!(res.unwrap(), Outcome::Success);
    let dry: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(dry["sidecars"]["removed_meta_entries"], 1);
    assert!(dry["sidecars"].get("removed_comment_files").is_none());

    let (res, out) = invoke(&["clean", "--workspace", ws_s, "--sidecars", "--json"], b"");
    assert_eq!(res.unwrap(), Outcome::Success);
    let applied: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(applied["sidecars"]["removed_meta_entries"], 1);
    assert_eq!(
        store
            .get_block_presentation("keep.md", "fold:h1")
            .unwrap()
            .and_then(|b| b.folded),
        Some(true)
    );
}
