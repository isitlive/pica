//! Integration & geometric layout-audit tests for Issue `#504` desktop UI:
//! fingerprint-guarded table/block presentation overlays, W3C `TextQuoteSelector`
//! Comments sidebar, CLI ↔ Desktop bidirectional sync, external `.md` reload
//! relocation/pruning, Single-File zero-pollution isolation, and bilingual
//! light/dark/narrow `layout_audit`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use pica_settings::{Language, ThemeSetting};
use pica_sync::sha256_hex;
use pica_workspace::{
    BlockPresentation, CellMerge, SidecarStore, TablePresentation, compute_document_fingerprints,
};

use crate::layout_audit::{audit_runtime, settle_math_and_layout};
use crate::state::{MAIN_WINDOW_KEY, RightInspectorTab, WorkbenchState};
use crate::test_support::{TestRuntime, TestWorkbench};
use crate::window::INSPECTOR_TOGGLE_KEY;

const SAMPLE_DOC: &str = "\
# Sidecar Overlay Specification

This opening paragraph discusses fingerprint-guarded table widths and lossless prose comments.

| Column A | Column B | Column C |
| --- | --- | --- |
| Alpha item | Beta long description text here | Gamma |
| Delta item | Epsilon secondary value | Zeta |

```rust
fn compute_layout(width: f32) -> f32 {
    let clamped = width.clamp(64.0, 720.0);
    clamped * 1.25
}
```

> [!NOTE]- Collapsible callout
> Hidden callout detail line that stays lossless.
";

fn file_sha256(path: &Path) -> String {
    sha256_hex(&fs::read(path).expect("read file for sha256"))
}

fn poll_workbench(rt: &mut TestRuntime) {
    rt.update(|s, tx| {
        crate::workbench_host::poll_all(s, MAIN_WINDOW_KEY, tx.clock(), tx);
    });
    rt.step();
}

fn set_language(rt: &mut TestRuntime, lang: Language) {
    rt.update(|s, _| {
        s.windows
            .get_mut(MAIN_WINDOW_KEY)
            .unwrap()
            .settings_panel
            .set_language(lang);
        s.app.locale.apply(lang);
    });
    rt.step();
}

fn seed_rich_sidecar(root: &Path, doc_rel: &str, text: &str) -> (String, String) {
    let fps = compute_document_fingerprints(text);
    let table_key = fps.tables[0].table_key.clone();
    let code_key = fps
        .folds
        .iter()
        .find(|f| f.kind == pica_workspace::FoldBlockKind::FencedCode)
        .expect("fenced code fold")
        .fold_key
        .clone();

    let mut store = SidecarStore::open(root, "pica-cli").unwrap();
    store
        .set_table_presentation(
            doc_rel,
            &table_key,
            TablePresentation {
                widths: vec![Some(190.0), None, None],
                nowrap: vec![false, true, false],
                merges: vec![CellMerge {
                    row: 1,
                    col: 0,
                    row_span: 1,
                    col_span: 2,
                }],
            },
        )
        .unwrap();
    store
        .set_block_presentation(
            doc_rel,
            &code_key,
            BlockPresentation {
                code_wrap: Some(true),
                folded: None,
            },
        )
        .unwrap();
    (table_key, code_key)
}

#[test]
fn damaged_display_settings_do_not_pretend_to_save_or_replace_the_file() {
    let wb = TestWorkbench::new()
        .with_file("note.md", SAMPLE_DOC)
        .enable_all_plugins()
        .open_markdown("note.md")
        .live();
    let root = wb.root().to_path_buf();
    let path = SidecarStore::open(&root, "another-device")
        .unwrap()
        .meta_shard_path("note.md")
        .unwrap();
    let mut rt = wb.boot_strict((1280.0, 820.0), false);
    poll_workbench(&mut rt);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "{damaged").unwrap();

    let code = rt.find_key_prefix("code-fold-btn-b").unwrap();
    rt.click_frame(&code);
    assert!(!rt.has_key_prefix("code-folded-summary-b"));
    assert!(
        rt.main_win()
            .sub
            .doc_ephemeral
            .values()
            .all(|e| e.ephemeral_folded_code.is_empty())
    );
    assert!(rt.has_text(&crate::i18n::tr("documents.presentation_error")));

    rt.place_caret_at("compute_layout");
    let wrap_btn = rt.find_key_prefix("code-wrap-btn-b").unwrap();
    rt.click_frame(&wrap_btn);
    assert!(
        rt.main_win()
            .sub
            .doc_ephemeral
            .values()
            .all(|e| e.ephemeral_code_wrap.is_empty())
    );
    assert!(!rt.has_key_prefix(&wrap_btn.replace("-btn-", "-")));

    let table = rt.find_key_prefix("rich-table-r").unwrap();
    rt.click_frame(&format!("{table}-r0-c0"));
    rt.click_frame(&format!("{table}-actions-trigger"));
    rt.click_frame(&format!("{table}-actions-pres-widen"));
    assert!(
        rt.main_win()
            .sub
            .sidecar
            .active()
            .unwrap()
            .resolved
            .presentation
            .tables
            .is_empty()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "{damaged");
    assert_eq!(
        fs::read_to_string(root.join("note.md")).unwrap(),
        SAMPLE_DOC
    );

    fs::remove_file(path).unwrap();
    rt.place_caret(0);
    rt.click_frame(&code);
    assert!(rt.has_key_prefix("code-folded-summary-b"));
}

#[test]
fn md_sha256_zero_mutation_across_table_block_and_comment_ui_actions() {
    let wb = TestWorkbench::new()
        .with_file("note.md", SAMPLE_DOC)
        .enable_all_plugins()
        .open_markdown("note.md")
        .live();
    let md_path = wb.root().join("note.md");
    let before_sha = file_sha256(&md_path);
    let mut rt = wb.boot_strict((1280.0, 820.0), false);
    poll_workbench(&mut rt);

    // 1. Apply table width, nowrap, and display-only horizontal merge via desktop menu actions.
    let table_key = rt
        .find_key_prefix("rich-table-r")
        .expect("rendered 2D table");
    let actions_btn = format!("{table_key}-actions-trigger");
    rt.click_frame(&format!("{table_key}-r0-c0"));
    rt.click_frame(&actions_btn);
    let widen_key = format!("{table_key}-actions-pres-widen");
    assert!(rt.has_key(&widen_key), "Display Overlay widen menu item");
    rt.click_frame(&widen_key);

    rt.click_frame(&actions_btn);
    rt.click_frame(&format!("{table_key}-actions-pres-nowrap"));

    rt.click_frame(&format!("{table_key}-r1-c0"));
    rt.click_frame(&actions_btn);
    rt.click_frame(&format!("{table_key}-actions-pres-merge-right"));

    let active_sc = rt.main_win().sub.sidecar.active().expect("sidecar loaded");
    assert_eq!(active_sc.resolved.presentation.tables.len(), 1);
    let tbl_pres = &active_sc.resolved.presentation.tables[0].presentation;
    assert!(tbl_pres.widths.first().and_then(|w| *w).is_some());
    assert_eq!(tbl_pres.nowrap.first().copied(), Some(true));
    assert_eq!(
        tbl_pres.merges,
        vec![CellMerge {
            row: 1,
            col: 0,
            row_span: 1,
            col_span: 2
        }]
    );

    // 2. Toggle code block soft-wrap & fold + callout fold via desktop buttons.
    rt.place_caret_at("compute_layout");
    let wrap_btn = rt.find_key_prefix("code-wrap-btn-b").expect("wrap button");
    rt.click_frame(&wrap_btn);
    assert!(rt.has_key_prefix(&wrap_btn.replace("-btn-", "-")));

    rt.place_caret(0);
    let fold_btn = rt.find_key_prefix("code-fold-btn-b").expect("fold button");
    rt.click_frame(&fold_btn);
    assert!(rt.has_key_prefix("code-folded-summary-b"));

    let callout_btn = rt
        .find_key_prefix("callout-fold-b")
        .expect("callout fold button");
    rt.click_frame(&callout_btn);

    let blocks = &rt
        .main_win()
        .sub
        .sidecar
        .active()
        .unwrap()
        .resolved
        .presentation
        .blocks;
    assert!(
        blocks
            .iter()
            .any(|b| b.presentation.code_wrap == Some(true) && b.presentation.folded == Some(true))
    );
    assert!(blocks.iter().any(|b| b.presentation.folded == Some(false)));

    // 3. Hard invariant C-1..C-4: .md bytes & buffer dirty flag are 100% untouched!
    let doc_id = rt.active_doc();
    assert_eq!(file_sha256(&md_path), before_sha);
    assert_eq!(rt.active_text(), SAMPLE_DOC);
    assert!(!rt.state.workspace.document(doc_id).unwrap().is_dirty());
}

#[test]
fn external_md_edit_safely_prunes_broken_table_presentation() {
    let wb = TestWorkbench::new()
        .with_file("note.md", SAMPLE_DOC)
        .enable_all_plugins()
        .open_markdown("note.md")
        .live();
    let root = wb.root().to_path_buf();
    let md_path = root.join("note.md");
    let (table_key, _code_key) = seed_rich_sidecar(&root, "note.md", SAMPLE_DOC);
    let mut rt = wb.boot_strict((1280.0, 820.0), false);
    poll_workbench(&mut rt);

    // Phase A: Minor external edit shifts byte offsets while preserving table.
    let minor_edited = format!("> External header note prepended.\n\n{SAMPLE_DOC}");
    fs::write(&md_path, &minor_edited).unwrap();
    rt.update(|s, tx| {
        crate::workbench_host::reconcile_open_documents(s, MAIN_WINDOW_KEY, tx);
        crate::workbench_host::poll_all(s, MAIN_WINDOW_KEY, tx.clock(), tx);
    });
    rt.step();

    let after_minor = rt.main_win().sub.sidecar.active().unwrap();
    assert_eq!(after_minor.resolved.presentation.tables.len(), 1);
    assert_eq!(
        after_minor.resolved.presentation.tables[0]
            .presentation
            .widths[0],
        Some(190.0)
    );
    assert_eq!(after_minor.resolved.presentation.blocks.len(), 1);

    // Phase B: External edit rewrites table schema (3 cols -> 2 cols).
    let broken_doc = "\
# Rewritten Specification

Completely different prose without the old quote sentence.

| Metric | Score |
| --- | --- |
| Latency | 4ms |
";
    fs::write(&md_path, broken_doc).unwrap();
    rt.update(|s, tx| {
        crate::workbench_host::reconcile_open_documents(s, MAIN_WINDOW_KEY, tx);
        crate::workbench_host::poll_all(s, MAIN_WINDOW_KEY, tx.clock(), tx);
    });
    rt.step();

    let after_break = rt.main_win().sub.sidecar.active().unwrap();
    assert!(
        after_break.resolved.presentation.tables.is_empty(),
        "stale 3-col table overlay must never misapply to rewritten 2-col table"
    );

    let disk_store = SidecarStore::open(&root, "verifier").unwrap();
    assert!(
        disk_store
            .get_table_presentation("note.md", &table_key)
            .unwrap()
            .is_none(),
        "stale table key must be tombstoned after structural breakage"
    );
}

#[test]
fn single_file_mode_zero_pollution() {
    let dir = tempfile::tempdir().unwrap();
    let solo = dir.path().join("standalone.md");
    fs::write(&solo, SAMPLE_DOC).unwrap();
    let before_sha = file_sha256(&solo);

    let state = WorkbenchState::open_single_file_for_tests(&solo).unwrap();
    let mut rt = TestRuntime::boot_app(Some(dir), state, (1120.0, 760.0), false, true);
    rt.with_tx(crate::workbench_host::on_app_ready);
    poll_workbench(&mut rt);
    assert!(!rt.main_win().sub.sidecar.is_enabled());

    // Code wrap & fold work ephemerally in memory; table display overlay menu stays hidden.
    if let Some(wrap_btn) = rt.find_key_prefix("code-wrap-btn-b") {
        rt.click_frame(&wrap_btn);
        assert!(rt.has_key_prefix(&wrap_btn.replace("-btn-", "-")));
    }
    rt.place_caret(0);
    if let Some(fold_btn) = rt.find_key_prefix("code-fold-btn-b") {
        rt.click_frame(&fold_btn);
        assert!(rt.has_key_prefix("code-folded-summary-b"));
    }
    if let Some(table_key) = rt.find_key_prefix("rich-table-r") {
        rt.click_frame(&format!("{table_key}-r0-c0"));
        if rt.has_key(&format!("{table_key}-actions-trigger")) {
            rt.click_frame(&format!("{table_key}-actions-trigger"));
            assert!(!rt.has_key(&format!("{table_key}-actions-pres-widen")));
        }
    }

    let host_dir = solo.parent().unwrap();
    assert!(!host_dir.join(pica_workspace::SIDECAR_META_DIR).exists());
    assert_eq!(file_sha256(&solo), before_sha);
}

#[test]
fn bilingual_light_dark_and_narrow_layout_audit_with_bookmarks_and_table_overlays() {
    let scenarios = [
        (
            "en-light-wide",
            Language::English,
            ThemeSetting::Light,
            (1280.0, 820.0),
            false,
        ),
        (
            "en-dark-wide",
            Language::English,
            ThemeSetting::Dark,
            (1280.0, 820.0),
            true,
        ),
        (
            "zh-light-wide",
            Language::SimplifiedChinese,
            ThemeSetting::Light,
            (1280.0, 820.0),
            false,
        ),
        (
            "zh-dark-narrow",
            Language::SimplifiedChinese,
            ThemeSetting::Dark,
            (680.0, 740.0),
            true,
        ),
    ];

    for (label, lang, theme, (w, h), dark) in scenarios {
        let wb = TestWorkbench::new()
            .with_file("note.md", SAMPLE_DOC)
            .enable_all_plugins()
            .open_markdown("note.md")
            .live();
        seed_rich_sidecar(wb.root(), "note.md", SAMPLE_DOC);
        let mut rt = wb.boot_strict((w, h), dark);
        let _locale = crate::i18n::with_test_locale(crate::i18n::resolve(lang, &[]));
        set_language(&mut rt, lang);
        rt.set_theme(theme);
        poll_workbench(&mut rt);

        if w >= crate::workbench_chrome::OUTLINE_INSPECTOR_MIN_VIEWPORT {
            if !rt.main_win().outline_inspector_open {
                rt.click_frame(INSPECTOR_TOGGLE_KEY);
            }
            rt.click_frame("inspector-tab-bookmarks");
            assert_eq!(
                rt.main_win().right_inspector_tab,
                RightInspectorTab::Bookmarks
            );
        }
        settle_math_and_layout(&mut rt);
        audit_runtime(&rt).assert_clean(&format!("sidecar-bookmarks-{label}"));
    }
}

#[test]
fn nested_code_actions_copy_wrap_and_fold_only_the_chosen_fence() {
    for standalone in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("snippets.md");
        let md = "Intro\r\n\r\n> ~~~js\r\n> first()\r\n> ~~~\r\n>\r\n> ~~~rust\r\n> second();\r\n>   第三行();\r\n> ~~~\r\n";
        fs::write(&file, md).unwrap();
        let mut rt = if standalone {
            let state = WorkbenchState::open_single_file_for_tests(&file).unwrap();
            let mut rt = TestRuntime::boot_app(Some(dir), state, (1120.0, 760.0), false, true);
            rt.with_tx(crate::workbench_host::on_app_ready);
            rt
        } else {
            TestWorkbench::new()
                .with_file("snippets.md", md)
                .open_markdown("snippets.md")
                .reading()
                .boot_strict((1120.0, 760.0), true)
        };
        let clip = rune::clipboard::memory();
        rt.use_clipboard(&clip);
        poll_workbench(&mut rt);
        rt.set_projection(pica_editor::ProjectionPolicy::Reading);
        rt.settle();
        let keys = |rt: &TestRuntime, prefix: &str| {
            rt.elements()
                .into_iter()
                .filter(|e| !e.exiting)
                .filter_map(|e| e.key)
                .filter(|k| k.starts_with(prefix))
                .collect::<Vec<_>>()
        };
        let buttons = keys(&rt, "code-copy-btn-b");
        assert_eq!(buttons.len(), 2);
        assert_ne!(buttons[0], buttons[1]);
        for (i, expected) in [(0, "first()"), (1, "second();\n  第三行();")] {
            rt.click_frame(&buttons[i]);
            assert_eq!(
                clip.text().map(|s| s.as_str().to_owned()).as_deref(),
                Some(expected)
            );
            let copied = crate::i18n::tr("editor.copied_code");
            assert_eq!(
                rt.elements()
                    .into_iter()
                    .filter(|e| !e.exiting && e.text.as_deref() == Some(copied.as_str()))
                    .count(),
                1
            );
        }
        rt.click_frame(&buttons[1].replace("copy-btn", "wrap-btn"));
        assert_eq!(
            keys(&rt, "code-wrap-b")
                .iter()
                .filter(|k| !k.starts_with("code-wrap-btn"))
                .count(),
            1
        );
        rt.click_frame(&buttons[1].replace("copy-btn", "fold-btn"));
        let summary = buttons[1].replace("copy-btn", "folded-summary");
        assert_eq!(keys(&rt, "code-folded-summary-b"), vec![summary.clone()]);
        rt.click_frame(&summary);
        assert!(keys(&rt, "code-folded-summary-b").is_empty());
        assert_eq!(rt.active_text(), md);
    }
}
