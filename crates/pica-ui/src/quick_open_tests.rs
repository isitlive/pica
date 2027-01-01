use super::*;
use crate::test_support::{TestWorkbench, platform_primary_mods};

#[test]
fn quick_open_split_before_ranking_keeps_the_original_pane() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("one.md", "Source")
        .with_file("two.md", "Target")
        .open_markdown("one.md")
        .live()
        .boot_strict((1400., 760.), false);
    let first = rt.main_win().sub.dock.active_pane;
    let source = rt.active_doc();
    rt.press_cmd('p');
    rt.key(Key::Text("two.md".into()).into());
    assert!(rt.main_win().sub.quick_open.busy());
    rt.press(KeyEvent {
        key: Key::Enter,
        mods: platform_primary_mods(),
    });
    assert!(rt.settle_until(3000, 3, |r| {
        !r.state.windows[crate::state::MAIN_WINDOW_KEY]
            .sub
            .quick_open
            .is_open()
    }));
    assert_eq!(rt.active_text(), "Target");
    let dock = &rt.main_win().sub.dock;
    assert_eq!(dock.pane_count(), 2);
    assert_eq!(
        dock.panes[&first].active_tab(),
        Some(&crate::dock::PaneTab::Document(source))
    );
}

#[test]
fn quick_open_section_is_one_back_step_across_documents() {
    let lead = format!("# Other\n\n{}", "Introduction.\n\n".repeat(10));
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("one.md", "Source")
        .with_file("two.md", format!("{lead}## Destination\n\nTarget\n"))
        .open_markdown("one.md")
        .live()
        .boot_strict((1200., 760.), false);
    let source = rt.active_doc();
    rt.place_caret(3);
    rt.press_cmd('p');
    rt.key(Key::Text("Destination".into()).into());
    rt.press_key(Key::Enter);
    assert!(rt.settle_until(3000, 3, |r| {
        !r.state.windows[crate::state::MAIN_WINDOW_KEY]
            .sub
            .quick_open
            .is_open()
    }));
    let target = rt.active_doc();
    assert_ne!(target, source);
    assert_eq!(rt.caret_head(target), lead.len());
    rt.click_settle("location-return");
    assert_eq!(rt.active_doc(), source);
    assert_eq!(rt.caret_head(source), 3);
    rt.click_settle("location-forward");
    assert_eq!(rt.active_doc(), target);
    assert_eq!(rt.caret_head(target), lead.len());
}

#[test]
fn late_titles_and_unsaved_sections_outrank_filename_prefixes_across_large_workspaces() {
    let dir = tempfile::tempdir().expect("tempdir");
    for n in 0..1502 {
        std::fs::write(dir.path().join(format!("{n:04}.md")), "# 课件").expect("write");
    }
    for n in 0..60 {
        std::fs::write(dir.path().join(format!("强化学习-{n}.md")), "# 无关").expect("write");
    }
    std::fs::write(dir.path().join("课程.md"), "# 强化学习\n").expect("write");
    std::fs::write(dir.path().join("项目.md"), "# 实验\n").expect("write");
    let mut session = WorkspaceSession::open(dir.path(), Default::default()).expect("open");
    let id = session
        .open_document(&ws(&session, "项目.md"))
        .expect("open note");
    let doc = session.document_mut(id).expect("doc");
    doc.commit(
        None,
        &pica_buffer::Transaction::new(vec![pica_buffer::TextEdit::insert(
            doc.text().end(),
            "\n## 强化学习\n\n未保存".to_owned(),
        )]),
        None,
        crate::state::monotonic_now_timestamp(),
    )
    .expect("edit");
    let files = session.markdown_files().expect("files");
    let index = NoteIndex::new(&session);
    let query = |needle: &str| {
        Query {
            files: &files,
            recents: &[],
            starred: &[],
            index: Some(&index),
            query: needle,
            cancel: &ScanCancel::new(),
        }
        .run(|_| {})
    };
    let cold = query("强化学习");
    assert_eq!(cold.rows.len(), ROW_LIMIT);
    assert_eq!(
        cold.rows[0].action(),
        QuickOpenAction::OpenPath("课程.md".to_owned())
    );
    assert_eq!(
        cold.rows[1].action(),
        QuickOpenAction::OpenHeading {
            path: "项目.md".to_owned(),
            heading: "强化学习".to_owned(),
        }
    );
    assert!(cold.meta["项目.md"].preview.contains("未保存"));
    assert_eq!(query("强化学习").rows, cold.rows);
    assert_eq!(
        query("项目").rows[0].action(),
        QuickOpenAction::OpenPath("项目.md".to_owned())
    );
}

fn ws(root: &WorkspaceSession, rel: &str) -> WorkspacePath {
    root.resolve(rel).expect("valid path")
}

#[test]
fn empty_query_orders_recents_first_and_fuzzy_ranks_matches() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("alpha.md"), "# A").expect("write");
    std::fs::create_dir_all(dir.path().join("docs")).expect("mkdir");
    std::fs::write(dir.path().join("docs/guide.pdf"), b"%PDF-1.4").expect("write");
    std::fs::create_dir_all(dir.path().join("notes")).expect("mkdir");
    std::fs::write(dir.path().join("notes/周报.md"), "# 周报").expect("write");
    let session = WorkspaceSession::open(dir.path(), pica_workspace::WorkspaceConfig::default())
        .expect("open");

    let files = vec![
        ws(&session, "alpha.md"),
        ws(&session, "docs/guide.pdf"),
        ws(&session, "notes/周报.md"),
    ];
    let recents = vec![ws(&session, "notes/周报.md")];
    let empty = rows_for(&files, &recents, "");
    assert_eq!(empty[0].path, "notes/周报.md");
    assert!(empty[0].is_recent);
    assert!(empty.iter().any(|r| r.path == "docs/guide.pdf" && r.is_pdf));

    let filtered = rows_for(&files, &recents, "周报");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].path, "notes/周报.md");
}

#[test]
fn pending_query_never_opens_the_previous_result_or_survives_dismissal() {
    let dir = tempfile::tempdir().unwrap();
    let session =
        WorkspaceSession::open(dir.path(), pica_workspace::WorkspaceConfig::default()).unwrap();
    let file = ws(&session, "old.md");
    let mut panel = QuickOpen::new();
    panel.open = true;
    panel.all_files = Arc::new(vec![file; 2001]);
    panel.rows = rows_for(&panel.all_files, &[], "");
    let intent = Confirm {
        split: false,
        allow_workspace_search: true,
    };
    assert!(panel.confirm(intent).is_some());
    panel.query = TextEdit::new("a.different.query");
    panel.schedule_rank();
    assert!(panel.rows.is_empty());
    assert!(panel.submit(intent).is_none());
    assert!(panel.take_ready_action().is_none());
    panel.close();
    assert!(panel.take_ready_action().is_none());
    assert!(panel.all_files.is_empty());
    panel.open = true;
    panel.loading = true;
    assert!(panel.submit(intent).is_none());
    panel.loading = false;
    assert_eq!(
        panel.take_ready_action(),
        Some(QuickOpenAction::SearchWorkspace("a.different.query".into()))
    );
    assert!(panel.take_ready_action().is_none());
}

#[test]
fn zero_match_falls_back_to_workspace_search() {
    let mut qo = QuickOpen::new();
    qo.set_query("needle");
    assert_eq!(
        qo.confirm(Confirm {
            split: false,
            allow_workspace_search: true
        }),
        Some(QuickOpenAction::SearchWorkspace("needle".to_owned()))
    );
    assert_eq!(qo.confirm(Confirm::default()), None);
}

#[test]
fn quick_open_ranks_starred_first_and_matches_h1_title_and_headings() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("01-raw.md"),
        "# 体系结构导论\n\n## 寄存器约定\n\n这里是正文第一段。\n",
    )
    .expect("write");
    std::fs::write(dir.path().join("02-other.md"), "# 笔记二\n").expect("write");
    let session = WorkspaceSession::open(dir.path(), pica_workspace::WorkspaceConfig::default())
        .expect("open");
    let files = vec![ws(&session, "01-raw.md"), ws(&session, "02-other.md")];
    let index = NoteIndex::new(&session);
    let query = |q: &str, starred: &[String]| {
        Query {
            files: &files,
            recents: &[],
            starred,
            index: Some(&index),
            query: q,
            cancel: &ScanCancel::new(),
        }
        .run(|_| {})
    };
    let meta = query("", &[]).meta;
    assert_eq!(meta["01-raw.md"].title.as_deref(), Some("体系结构导论"));
    assert!(meta["01-raw.md"].headings.iter().any(|h| h == "寄存器约定"));
    assert!(meta["01-raw.md"].preview.contains("这里是正文第一段"));

    // Empty query puts starred notes ahead of everything else.
    let empty = query("", &["02-other.md".to_owned()]).rows;
    assert_eq!(empty[0].path, "02-other.md");
    assert!(empty[0].is_starred);

    // Searching by H1 title finds `01-raw.md` even though filename has no Chinese.
    let by_title = query("体系结构", &[]).rows;
    assert_eq!(by_title.len(), 1);
    assert_eq!(by_title[0].path, "01-raw.md");

    // Searching by ## section heading finds `01-raw.md` with matched_heading populated.
    let by_heading = query("寄存器", &[]).rows;
    assert_eq!(by_heading.len(), 1);
    assert_eq!(by_heading[0].path, "01-raw.md");
    assert_eq!(by_heading[0].matched_heading.as_deref(), Some("寄存器约定"));
}
