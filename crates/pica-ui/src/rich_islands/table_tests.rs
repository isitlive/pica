#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pica_buffer::BufferMetadata;
use pica_editor::{ProjectionPolicy, ViewportProjection, present_block};
use pica_markdown::DialectFlags;
use rune::{Cx, Env, Runtime};

use super::*;

fn session(source: &str) -> (DocumentSession, PaneId) {
    let mut doc = DocumentSession::new(
        Rope::from(source),
        BufferMetadata::default(),
        DialectFlags::pica(),
    );
    let pane = doc.attach_pane();
    (doc, pane)
}

fn first_table_model(doc: &DocumentSession) -> TableModel {
    let map = ViewportProjection::new(
        doc.text(),
        doc.syntax(),
        ProjectionPolicy::LiveWysiwyg,
        &[],
        None,
    );
    let block = present_block(doc.text(), doc.syntax(), &map, 0).expect("table block");
    TableModel::from_leaf(doc.text(), doc.syntax(), &block.leaves[0], doc.revision())
        .expect("table model")
}

#[test]
fn table_action_guards_protect_header_row_and_last_column() {
    let header_single = table_action_items(0, 0, 1);
    assert_eq!(header_single.len(), 6);
    // Insert Row Above & Delete Row disabled on header row.
    assert!(!header_single[0].enabled);
    assert!(header_single[1].enabled);
    assert!(!header_single[2].enabled);
    // Delete Column disabled when only 1 column remains.
    assert!(header_single[3].enabled);
    assert!(header_single[4].enabled);
    assert!(!header_single[5].enabled);

    let body_multi = table_action_items(1, 1, 3);
    assert!(body_multi[0].enabled);
    assert!(body_multi[1].enabled);
    assert!(body_multi[2].enabled);
    assert!(body_multi[5].enabled);

    // Ragged extra column past header column_count disables column ops.
    let ragged = table_action_items(1, 2, 2);
    assert!(!ragged[3].enabled);
    assert!(!ragged[4].enabled);
    assert!(!ragged[5].enabled);
}

#[test]
fn apply_table_op_and_navigation_mutate_session_with_cjk_and_undo() {
    let source = "| 名称 | 价格 |\n| :--- | ---: |\n| 苹果 | 3 |\n";
    let (mut doc, pane) = session(source);
    let start = BufferOffset::new(source.find("苹果").unwrap());
    doc.pane_mut(pane)
        .unwrap()
        .set_selections(SelectionSet::caret(start));

    // Insert row below body row 1.
    apply_table_op(&mut doc, pane, &TableOp::InsertRow { at: 2 }).expect("insert row");
    assert_eq!(
        TableView::at(doc.syntax(), BufferOffset::ZERO)
            .unwrap()
            .body_row_count(),
        2
    );

    // Guarded header delete fails cleanly without corrupting buffer.
    let err = apply_table_op_at(
        &mut doc,
        pane,
        BufferOffset::ZERO,
        &TableOp::DeleteRow { row: 0 },
    )
    .unwrap_err();
    assert_eq!(err, TableApplyError::Table(TableError::HeaderRow));

    // Cell navigation via TableNavPolicy enters cell (0, 1).
    assert!(enter_table_cell(&mut doc, pane, BufferOffset::ZERO, 0, 1).unwrap());
    let caret = doc.pane(pane).unwrap().selections().primary().head;
    let table = TableView::at(doc.syntax(), BufferOffset::ZERO).unwrap();
    assert_eq!(table.cell_at(caret), Some((0, 1)));
    assert!(navigate_table(&mut doc, pane, TableNavigation::Next).unwrap());
}

#[test]
fn table_island_view_renders_accessible_grid_anchored_menu_and_preview_bars() {
    let source = "| 名称 | 价格 |\n| :---: | ---: |\n| 苹果 | 3 |\n| 香蕉 | 5 |\n";
    let (doc, _pane) = session(source);
    let model = first_table_model(&doc);
    let mut menu_state = TableMenuState::new();
    menu_state.open_for(model.range.clone(), (1, 0));
    menu_state.set_hovered(Some(TableOp::InsertRow { at: 1 }));

    struct App {
        model: TableModel,
        menu: TableMenuState,
        applied: Vec<TableOp>,
        deleted: usize,
    }

    fn view(s: &App, _cx: &mut Cx<App>) -> El {
        let mut overlay = Vec::new();
        let callbacks = TableCallbacks::<App> {
            inspector_trigger: false,
            on_cell_click: Rc::new(|app, range, r, c, _| {
                app.menu.set_active_cell(range, (r, c));
            }),
            on_toggle_menu: Rc::new(|app, range, cell, _| {
                app.menu.toggle_for(range, cell);
            }),
            on_close_menu: Rc::new(|app, _| {
                app.menu.close();
            }),
            on_hover_op: Rc::new(|app, op, _| {
                app.menu.set_hovered(op);
            }),
            on_apply_op: Rc::new(|app, _range, op, _| {
                app.applied.push(op);
            }),
            on_delete_table: Some(Rc::new(|app, _range, _| {
                app.deleted += 1;
            })),
            on_open_definition: None,
            on_follow_link: None,
            on_preview_image: None,
        };
        let table = table_island_view(
            &s.model,
            &s.menu,
            WorkbenchTheme::new(false),
            callbacks,
            &mut overlay,
        );
        col().w_full().h_full().child(table).children(overlay)
    }

    let mut rt = Runtime::new(
        App {
            model,
            menu: menu_state,
            applied: Vec::new(),
            deleted: 0,
        },
        view,
        (900.0, 640.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let elements = rt.elements();

    assert!(
        elements
            .iter()
            .any(|e| e.role == "table" && e.label.as_deref() == Some("Table: 3 rows, 2 columns"))
    );
    assert_eq!(elements.iter().filter(|e| e.role == "row").count(), 3);
    assert_eq!(
        elements.iter().filter(|e| e.role == "columnheader").count(),
        2
    );
    assert_eq!(elements.iter().filter(|e| e.role == "cell").count(), 4);
    assert!(elements.iter().any(|e| e.role == "menu"));
    let menu_items = elements.iter().filter(|e| e.role == "menuitem").count();
    assert_eq!(
        menu_items, 7,
        "menu must expose only the 6 structural row/col ops + Delete Table (zero alignment/overlay bloat)"
    );
    assert!(
        elements.iter().all(|e| e.role != "menuitemradio"),
        "column alignment radio items must be removed"
    );
}

#[test]
fn table_cells_render_inline_math_in_headers_and_body_cells() {
    let md =
        "| 函数 $f(x)$ | 导数 $f'(x)$ |\n| --- | --- |\n| **幂函数** $x^2$ 与 `pow` | $2x$ |\n";
    let (doc, _) = session(md);
    let model = first_table_model(&doc);
    assert_eq!(model.header_math[0].len(), 1);
    assert_eq!(model.header_math[0][0].source, "f(x)");
    assert_eq!(model.header_math[1][0].source, "f'(x)");
    assert_eq!(model.body_math[0][0][0].source, "x^2");
    assert_eq!(model.body_math[0][1][0].source, "2x");

    use crate::rich_islands::math::{TABLE_BODY_FONT_SIZE, TABLE_HEADER_FONT_SIZE};
    let math = MathStore::new();
    let theme = WorkbenchTheme::new(true);
    // Prime & settle all 4 table formulas.
    for (src, sz) in [
        ("f(x)", TABLE_HEADER_FONT_SIZE),
        ("f'(x)", TABLE_HEADER_FONT_SIZE),
        ("x^2", TABLE_BODY_FONT_SIZE),
        ("2x", TABLE_BODY_FONT_SIZE),
    ] {
        let _ = inline_math_box_sized(&math, src, sz, theme.ink, 2.0);
    }
    let start = std::time::Instant::now();
    while !math.is_settled() {
        math.poll();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    math.poll();

    struct App {
        model: TableModel,
        menu: TableMenuState,
        math: MathStore,
    }
    fn view(s: &App, _cx: &mut Cx<App>) -> El {
        let callbacks = TableCallbacks::<App> {
            inspector_trigger: false,
            on_cell_click: Rc::new(|_, _, _, _, _| {}),
            on_toggle_menu: Rc::new(|_, _, _, _| {}),
            on_close_menu: Rc::new(|_, _| {}),
            on_hover_op: Rc::new(|_, _, _| {}),
            on_apply_op: Rc::new(|_, _, _, _| {}),
            on_delete_table: None,
            on_open_definition: None,
            on_follow_link: None,
            on_preview_image: None,
        };
        table_island_view_with_edit(
            s.model.clone(),
            [680., 720.],
            &s.menu,
            WorkbenchTheme::new(true),
            callbacks,
            None,
            false,
            None,
            Some(TableMathContext {
                store: &s.math,
                scale: 2.0,
            }),
            None,
            None,
            None,
            None,
        )
    }
    let mut rt = Runtime::new(
        App {
            model,
            menu: TableMenuState::new(),
            math,
        },
        view,
        (800.0, 400.0),
        Env::new(true, 2.0),
    );
    rt.frame(0.0);
    let imgs: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "img")
        .filter_map(|e| e.label)
        .collect();
    for expected in ["f(x)", "f'(x)", "x^2", "2x"] {
        assert!(
            imgs.iter().any(|l| l == expected),
            "table cell formula `{expected}` must render as inline img widget; got {imgs:?}"
        );
    }
}

#[test]
fn table_tab_appends_row_and_enter_navigates_appends_or_exits() {
    let md = "| A | B |\n| --- | --- |\n| 1 | 2 |\n";
    let mut doc = DocumentSession::new(
        Rope::from(md),
        BufferMetadata::default(),
        DialectFlags::pica(),
    );
    let pane = doc.attach_pane();
    let table_start = BufferOffset::ZERO;

    // Place caret in bottom-right cell (row 1, col 1) -> Tab appends row 2 & enters (2, 0).
    assert!(enter_table_cell(&mut doc, pane, table_start, 1, 1).unwrap());
    assert!(table_tab_or_append_row(&mut doc, pane, false).unwrap());
    let table = TableView::at(doc.syntax(), table_start).expect("table");
    assert_eq!(table.body_row_count(), 2);
    let head = doc.pane(pane).unwrap().selections().primary().head;
    assert_eq!(table.cell_at(head), Some((2, 0)));

    // Row 2 is blank -> Enter exits cleanly past the table!
    assert!(table_enter_row(&mut doc, pane).unwrap());
    let after_exit = doc.pane(pane).unwrap().selections().primary().head;
    assert_eq!(after_exit, table.range().end);

    // From header (0, 1) -> Enter moves down to (1, 1).
    assert!(enter_table_cell(&mut doc, pane, table_start, 0, 1).unwrap());
    assert!(table_enter_row(&mut doc, pane).unwrap());
    let table2 = TableView::at(doc.syntax(), table_start).expect("table");
    let head2 = doc.pane(pane).unwrap().selections().primary().head;
    assert_eq!(table2.cell_at(head2), Some((1, 1)));
}

#[test]
fn navigate_table_vertical_blocked_in_raw_source_and_reading_while_live_fill_and_undo_work() {
    let ragged = "| A | B | C |\n| --- | --- | --- |\n| 1 |\n";
    let mut doc = DocumentSession::new(
        Rope::from(ragged),
        BufferMetadata::default(),
        DialectFlags::pica(),
    );
    let pane = doc.attach_pane();
    let col_c = BufferOffset::new(ragged.find('C').unwrap());

    // RawSource: vertical table navigation is rejected defensively without
    // mutating text, revision, undo history, or caret offset.
    doc.pane_mut(pane)
        .unwrap()
        .set_projection(ProjectionPolicy::RawSource);
    doc.pane_mut(pane)
        .unwrap()
        .set_selections(SelectionSet::caret(col_c));
    let rev_before = doc.revision();
    assert!(!navigate_table(&mut doc, pane, TableNavigation::Below).unwrap());
    assert_eq!(doc.text().to_string(), ragged);
    assert_eq!(doc.revision(), rev_before);
    assert!(!doc.can_undo());
    assert_eq!(doc.pane(pane).unwrap().selections().primary().head, col_c);

    // Also rejected for Above in RawSource.
    let body_one = BufferOffset::new(ragged.find('1').unwrap());
    doc.pane_mut(pane)
        .unwrap()
        .set_selections(SelectionSet::caret(body_one));
    assert!(!navigate_table(&mut doc, pane, TableNavigation::Above).unwrap());
    assert_eq!(doc.text().to_string(), ragged);
    assert_eq!(doc.revision(), rev_before);
    assert!(!doc.can_undo());
    assert_eq!(
        doc.pane(pane).unwrap().selections().primary().head,
        body_one
    );

    // Reading: every table navigation direction is blocked.
    doc.pane_mut(pane)
        .unwrap()
        .set_projection(ProjectionPolicy::Reading);
    doc.pane_mut(pane)
        .unwrap()
        .set_selections(SelectionSet::caret(col_c));
    for dir in [
        TableNavigation::Below,
        TableNavigation::Above,
        TableNavigation::Next,
        TableNavigation::Previous,
    ] {
        assert!(!navigate_table(&mut doc, pane, dir).unwrap());
    }
    assert_eq!(doc.text().to_string(), ragged);
    assert_eq!(doc.revision(), rev_before);
    assert!(!doc.can_undo());

    // LiveWysiwyg: Down from header column 2 fills missing cells in the
    // ragged body row, and a single undo restores the exact original text.
    doc.pane_mut(pane)
        .unwrap()
        .set_projection(ProjectionPolicy::LiveWysiwyg);
    doc.pane_mut(pane)
        .unwrap()
        .set_selections(SelectionSet::caret(col_c));
    assert!(navigate_table(&mut doc, pane, TableNavigation::Below).unwrap());
    assert_ne!(doc.text().to_string(), ragged);
    assert_ne!(doc.revision(), rev_before);
    assert!(doc.can_undo());
    let table = TableView::at(doc.syntax(), BufferOffset::ZERO).expect("table");
    let landed = doc.pane(pane).unwrap().selections().primary().head;
    assert_eq!(table.cell_at(landed), Some((1, 2)));

    doc.undo(Some(pane)).unwrap().unwrap();
    assert_eq!(doc.text().to_string(), ragged);
    assert_eq!(doc.revision(), rev_before);
}

#[test]
fn table_same_position_in_split_panes_has_distinct_grid_and_cell_keys() {
    use crate::test_support::{TestWorkbench, cmd_key};
    let mut rt = TestWorkbench::new()
        .with_file(
            "table.md",
            "前言\n\n| A | B |\n| --- | --- |\n| 甲 | 乙 |\n",
        )
        .enable_all_plugins()
        .open_markdown("table.md")
        .live()
        .boot_strict((1350., 800.), false);
    rt.focus_editor();
    rt.press(cmd_key('\\'));
    rt.settle_frames(6);
    assert_eq!(rt.main_win().sub.dock.pane_count(), 2);
    let mut cells = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key)
        .filter(|key| key.contains("rich-table-r") && key.ends_with("-r1-c0"))
        .collect::<Vec<_>>();
    assert_eq!(cells.len(), 2, "{cells:?}");
    cells.sort_unstable();
    assert_ne!(cells[0], cells[1]);
    rt.place_caret_at("乙");
    let triggers = |rt: &crate::test_support::TestRuntime| {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key)
            .filter(|key| key.ends_with("-actions-trigger"))
            .collect::<Vec<_>>()
    };
    let entries = triggers(&rt);
    assert_eq!(entries.len(), 1, "{entries:?}");
    rt.click_frame(&entries[0]);
    assert!(rt.main_win().sub.table_menu.open);
    let after = triggers(&rt);
    assert_eq!(after, entries);
    rt.press_key(rune::Key::Escape);
    let before = rt.main_win().sub.dock.active_pane;
    let active_prefix = rt.main_win().active_pane_key_prefix();
    let other = cells
        .iter()
        .find(|k| !k.starts_with(&active_prefix))
        .expect("cell in inactive split pane");
    rt.pointer_click(other);
    assert_ne!(rt.main_win().sub.dock.active_pane, before);
    rt.press_key(rune::Key::Text("Q".into()));
    assert!(
        rt.active_text()
            .lines()
            .last()
            .unwrap()
            .split('|')
            .nth(1)
            .unwrap()
            .contains('Q'),
        "{}",
        rt.active_text()
    );
    let snapshots = rt.main_win().snapshot_cache.borrow();
    assert_eq!(
        snapshots.values().filter(|s| !s.reveal.is_empty()).count(),
        1
    );
}

#[test]
fn table_long_rows_mount_near_viewport_and_edit_after_scrolling() {
    use crate::test_support::TestWorkbench;
    for virtual_doc in [false, true] {
        let mut md = String::from("前言\n\n| 日期 | 降雨量 |\n| --- | --- |\n");
        for i in 1..=400 {
            md.push_str(&format!("| 第{i}天 | 样本{i} |\n"));
        }
        if virtual_doc {
            md.push_str(&"\n其他观察。\n".repeat(72));
        }
        let mut rt = TestWorkbench::new()
            .with_file("table.md", &md)
            .enable_all_plugins()
            .open_markdown("table.md")
            .live()
            .boot_strict((1060., 720.), false);
        rt.focus_editor();
        rt.settle_frames(4);
        assert_eq!(rt.has_key("document-virtual-blocks"), virtual_doc);
        let mounted = |rt: &crate::test_support::TestRuntime| -> Vec<usize> {
            rt.elements()
                .into_iter()
                .filter(|e| !e.exiting)
                .filter_map(|e| {
                    let key = e.key.as_deref()?;
                    key.strip_prefix("rich-table-r")?
                        .split_once("-row-")?
                        .1
                        .parse()
                        .ok()
                })
                .collect()
        };
        let first = mounted(&rt);
        assert!(
            (3..80).contains(&first.len()),
            "{virtual_doc}, initial count {}",
            first.len()
        );
        assert!(first.contains(&1));
        rt.scroll_wheel("document-scroll", 12, -320.);
        rt.settle_frames(8);
        let after = mounted(&rt);
        assert!(
            (3..80).contains(&after.len()),
            "{virtual_doc}, scrolled count {}",
            after.len()
        );
        assert!(
            !after.contains(&1),
            "{virtual_doc}, still mounted {after:?}"
        );
        let [_, y, _, h] = rt.element_rect("document-scroll");
        let (index, key) = after
            .iter()
            .find_map(|&index| {
                if index < 24 {
                    return None;
                }
                let key = rt.find_key_suffix(&format!("-r{index}-c1"))?;
                let (_, cy) = rt.find(&key)?;
                (cy > y + 55. && cy < y + h - 30.).then_some((index, key))
            })
            .expect("a visible data row under the pointer");
        rt.pointer_click(&key);
        rt.press_key(rune::Key::Text("A".into()));
        rt.settle_frames(4);
        let edited = rt.active_text();
        assert_ne!(edited, md);
        assert!(
            edited.lines().nth(index + 3).unwrap().contains('A'),
            "row {index}"
        );
        assert!(mounted(&rt).len() < 80);
        rt.press_cmd('z');
        assert_eq!(rt.active_text(), md);
    }
}

#[test]
fn adaptive_table_layout_hugs_narrow_content_fits_medium_without_scroll_and_scrolls_ultra_wide() {
    let theme = WorkbenchTheme::new(false);
    let sheet = DocumentStyleSheet::resolve(
        theme,
        &pica_settings::TypographySettings::default(),
        &pica_settings::SyntaxStylesSettings::default(),
    );

    // 1. Narrow 2-col table: shrinks snugly around content instead of stretching full page width.
    let (narrow_doc, _) =
        session("| 参数 | 值 |\n| --- | --- |\n| timeout | 30s |\n| retry | 3 |\n");
    let narrow_model = first_table_model(&narrow_doc);
    let narrow = compute_adaptive_table_layout(&narrow_model, 720.0, &sheet);
    assert!(!narrow.wide);
    assert!(
        narrow.card_width < 320.0,
        "narrow 2-col table should hug content snugly, got {}",
        narrow.card_width
    );

    // 2. Medium 5-col table with short + long descriptions: fits inside 680px with ZERO horizontal scroll,
    //    keeping short columns compact while allocating remaining width to the long description column.
    let (med_doc, _) = session(concat!(
        "| ID | 名称 | 状态 | 负责人 | 详细说明 |\n",
        "| --- | --- | --- | --- | --- |\n",
        "| 1 | 词法分析 | 完成 | 张三 | 将源代码字符流切分为规范的词法单元并记录行列位置信息以便后续语法分析阶段使用 |\n",
        "| 2 | 语法分析 | 进行中 | 李四 | 根据上下文无关文法构建抽象语法树并在发现错误时执行恢复策略 |\n",
    ));
    let med_model = first_table_model(&med_doc);
    let med = compute_adaptive_table_layout(&med_model, 680.0, &sheet);
    assert!(
        !med.wide,
        "5-col docs table should wrap cleanly inside 680px without horizontal scroll"
    );
    assert!((med.card_width - 680.0).abs() <= 1.0);
    assert!(
        med.col_widths[4] > med.col_widths[0] * 2.5,
        "long description column ({}) must get far more width than ID column ({})",
        med.col_widths[4],
        med.col_widths[0]
    );

    // 3. Ultra-wide 12-col table on a narrow 560px viewport: cleanly activates horizontal scroll fallback.
    let (ultra_doc, _) = session(concat!(
        "| C1 | C2 | C3 | C4 | C5 | C6 | C7 | C8 | C9 | C10 | C11 | C12 |\n",
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
        "| v1 | v2 | v3 | v4 | v5 | v6 | v7 | v8 | v9 | v10 | v11 | v12 |\n",
    ));
    let ultra_model = first_table_model(&ultra_doc);
    let ultra = compute_adaptive_table_layout(&ultra_model, 560.0, &sheet);
    assert!(
        ultra.wide,
        "12-col table at 560px should fall back to scroll_x"
    );
    assert!(ultra.grid_width > 560.0);
}

#[test]
fn table_ragged_and_empty_cells_keep_unicode_spans_without_rectangular_padding() {
    let mut md = String::from("| **标题** | 结果 |\n| --- | --- |\n");
    for _ in 0..128 {
        md.push_str("| 🦊 |\n");
    }
    md.push_str("| | $a$ | <kbd>中</kbd> &amp; 文 | ![图](chart.png) | $b$ |\n");
    let (doc, _) = session(&md);
    let model = first_table_model(&doc);
    assert_eq!((model.columns, model.schema_columns), (5, 2));
    assert_eq!(model.header, ["标题", "结果"]);
    assert!(model.header_spans[0][0].style.contains(RunStyle::STRONG));
    assert!(model.body[..128].iter().all(|row| row == &["🦊"]));
    assert_eq!(model.cell_ranges.iter().map(Vec::len).sum::<usize>(), 135);
    assert!(model.cell_ranges[129][0].is_empty());
    assert_eq!(model.body[128][2], "中 & 文");
    assert_eq!(model.body_safe_html[128][2][0].range, 0.."中".len());
    assert_eq!(model.body_images[128][3][0].destination, "chart.png");
    assert_eq!(
        model.body_math[128]
            .iter()
            .map(Vec::len)
            .collect::<Vec<_>>(),
        [0, 1, 0, 0, 1]
    );
    assert_eq!(doc.text().to_string(), md);
}

#[test]
fn table_rich_cells_support_br_multiline_links_images_sup_sub_math_display_and_selection() {
    let md = concat!(
        "| Multiline & Link | Media & Scripts | Math & Footnote |\n",
        "| --- | --- | --- |\n",
        "| Line 1<br>Line 2<br />Line 3 | ![](empty.png) and x^2^ H~2~O | $$E=mc^2$$ and [^pica] |\n",
        "| [Pica Docs](https://pica.dev) | ![Chart](chart.png) | $a+b$ &mdash; ok |\n\n",
        "[^pica]: Native Markdown workbench.\n",
    );
    let (doc, _) = session(md);
    let model = first_table_model(&doc);

    // 1. `<br>` / `<br />` project to real `\n` while source Rope stays lossless.
    assert_eq!(model.body[0][0], "Line 1\nLine 2\nLine 3");
    assert!(doc.text().to_string().contains("<br>"));
    assert!(doc.text().to_string().contains("<br />"));

    // 2. Empty-alt and named images both populate `CellImageSpan`.
    assert_eq!(model.body_images[0][1].len(), 1);
    assert_eq!(model.body_images[0][1][0].destination, "empty.png");
    assert_eq!(model.body_images[1][1].len(), 1);
    assert_eq!(model.body_images[1][1][0].destination, "chart.png");
    assert_eq!(model.body_images[1][1][0].alt, "Chart");

    // 3. Superscript, subscript, link destination, entity decode, and math display mode preserved.
    assert!(
        model.body_spans[0][1]
            .iter()
            .any(|s| s.style.contains(RunStyle::SUPERSCRIPT))
    );
    assert!(
        model.body_spans[0][1]
            .iter()
            .any(|s| s.style.contains(RunStyle::SUBSCRIPT))
    );
    assert!(
        model.body_spans[1][0]
            .iter()
            .any(|s| s.link.as_deref() == Some("https://pica.dev"))
    );
    assert_eq!(model.body_math[0][2].len(), 1);
    assert!(model.body_math[0][2][0].display);
    assert_eq!(model.body_math[1][2].len(), 1);
    assert!(!model.body_math[1][2][0].display);
    assert!(model.body[1][2].contains('—'));

    // 4. Headless Rune render: verify `role="img"`, footnote popover trigger,
    //    `Cmd/Ctrl+Click` link navigation, and cross-table selection highlight!
    let footnotes = pica_markdown::FootnoteIndex::extract(doc.syntax(), doc.text());
    let full_selection = BufferOffset::ZERO..doc.text().end();

    struct App {
        model: TableModel,
        menu: TableMenuState,
        footnotes: Rc<pica_markdown::FootnoteIndex>,
        selection: Option<Range<BufferOffset>>,
        clicked_cells: Vec<(usize, usize)>,
        followed_links: Vec<String>,
        opened_defs: usize,
    }
    fn view(s: &App, _cx: &mut Cx<App>) -> El {
        let callbacks = TableCallbacks::<App> {
            inspector_trigger: false,
            on_cell_click: Rc::new(|app, _, r, c, _| app.clicked_cells.push((r, c))),
            on_toggle_menu: Rc::new(|_, _, _, _| {}),
            on_close_menu: Rc::new(|_, _| {}),
            on_hover_op: Rc::new(|_, _, _| {}),
            on_apply_op: Rc::new(|_, _, _, _| {}),
            on_delete_table: None,
            on_open_definition: Some(Rc::new(|app, _, _| app.opened_defs += 1)),
            on_follow_link: Some(Rc::new(|app, dest, _| {
                app.followed_links.push(dest.to_owned());
            })),
            on_preview_image: None,
        };
        table_island_view_with_edit(
            s.model.clone(),
            [680., 720.],
            &s.menu,
            WorkbenchTheme::new(false),
            callbacks,
            None,
            false,
            None,
            None,
            None,
            Some(&s.footnotes),
            None,
            s.selection.as_ref(),
        )
    }

    let table_key = model.element_key().to_owned();
    let mut rt = Runtime::new(
        App {
            model,
            menu: TableMenuState::new(),
            footnotes: Rc::new(footnotes),
            selection: Some(full_selection),
            clicked_cells: Vec::new(),
            followed_links: Vec::new(),
            opened_defs: 0,
        },
        view,
        (900.0, 640.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);

    let els = rt.elements();
    // Cross-table selection marks inactive cells as selected (`item_selected`).
    let selected_cells = els
        .iter()
        .filter(|e| (e.role == "cell" || e.role == "columnheader") && e.item_selected)
        .count();
    assert_eq!(
        selected_cells, 9,
        "all 9 header+body cells should be selected"
    );

    // Empty-alt image and named image mount visible non-blank `role="img"` elements.
    let imgs: Vec<_> = els
        .iter()
        .filter(|e| e.role == "img" && e.rect[2] > 10.0 && e.rect[3] > 10.0)
        .collect();
    assert_eq!(
        imgs.len(),
        2,
        "both empty-alt and named table images must render non-blank"
    );

    // Multiline `<br>` cell is taller than a single-line cell.
    let multi_rect = els
        .iter()
        .find(|e| e.key.as_deref() == Some(&format!("{table_key}-r1-c0")))
        .expect("multiline cell")
        .rect;
    let single_rect = els
        .iter()
        .find(|e| e.key.as_deref() == Some(&format!("{table_key}-r2-c0")))
        .expect("single-line cell")
        .rect;
    assert!(
        multi_rect[3] > single_rect[3] + 16.0,
        "3-line <br> cell ({}) must be taller than 1-line cell ({})",
        multi_rect[3],
        single_rect[3]
    );

    // Click `[^pica]` footnote trigger -> opens popover callback.
    let fn_key = els
        .iter()
        .find_map(|e| {
            e.key
                .as_ref()
                .filter(|k| k.starts_with("footnote-ref-"))
                .cloned()
        })
        .expect("table footnote chip");
    rt.click(&fn_key);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.opened_defs, 1);

    // Clear selection and test `Cmd/Ctrl+Click` on non-active link cell `(2, 0)`.
    rt.state.selection = None;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    let link_cell_key = format!("{table_key}-r2-c0");
    let link_rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(link_cell_key.as_str()))
        .expect("link cell")
        .rect;
    let (cx, cy) = (
        link_rect[0] + link_rect[2] * 0.5,
        link_rect[1] + link_rect[3] * 0.5,
    );
    rt.physical_input(rune::PhysicalInput::Modifiers(
        crate::test_support::platform_primary_mods(),
    ));
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(1.0 / 60.0);
    rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()));
    assert_eq!(rt.state.followed_links, vec!["https://pica.dev".to_owned()]);
    assert!(
        rt.state.clicked_cells.is_empty(),
        "Mod+Click on link cell must open link without entering cell edit mode"
    );
}

#[test]
fn editing_wide_tables_reveals_the_whole_cell_in_each_direction() {
    use crate::test_support::{TestRuntime, TestWorkbench, shift_key};
    use rune::Key;
    let md = "| 名字 | 说明 | 状态 | 负责人 | 备注 |\n| :--- | --- | --- | --- | --- |\n| 测试 | EnglishWordsThatHaveNoSpacesAtAllInThisSentence | 进行中 | 李 | 第一阶段 |\n| 公式 | 测试 | 已完成 | 周 | 第二阶段 |";
    let mut rt = TestWorkbench::new()
        .with_file("table.md", md)
        .enable_all_plugins()
        .open_markdown("table.md")
        .live()
        .boot_strict((560., 400.), false);
    rt.focus_editor();
    rt.place_caret_at("EnglishWords");
    rt.settle();
    let grid = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key)
        .find(|k| k.ends_with("-grid-frame"))
        .unwrap();
    let check = |rt: &TestRuntime, row: usize, col: usize| {
        let key = format!("{}-r{row}-c{col}", grid.trim_end_matches("-grid-frame"));
        let [left, _, width, _] = rt.element_rect(&grid);
        let [x, _, w, _] = rt.element_rect(&key);
        assert_eq!(rt.main_win().sub.table_menu.active_cell, Some((row, col)));
        assert!(
            w > 0. && x >= left - 1. && x + w <= left + width + 1.,
            "{key}: {x}+{w} outside {left}+{width}"
        );
    };
    for col in 2..5 {
        rt.press_key(Key::Tab);
        rt.settle();
        check(&rt, 1, col);
    }
    rt.press_key(Key::Down);
    rt.settle();
    check(&rt, 2, 4);
    rt.press_key(Key::Up);
    rt.settle();
    check(&rt, 1, 4);
    for col in (2..4).rev() {
        rt.press(shift_key(Key::Tab));
        rt.settle();
        check(&rt, 1, col);
    }
    rt.press_key(Key::Text("xyz".into()));
    rt.settle();
    assert!(rt.active_text().contains("xyz进行中"));
    check(&rt, 1, 2);
    rt.press_cmd('z');
    rt.settle();
    assert_eq!(rt.active_text(), md);
    check(&rt, 1, 2);
}

#[test]
fn scrolling_to_document_end_keeps_the_final_table_row_visible() {
    use crate::test_support::TestWorkbench;
    let md = format!(
        "{}| Name | Value |\n| --- | --- |\n| Bottom | 123 |\n",
        "Text\n\n".repeat(18)
    );
    let mut rt = TestWorkbench::new()
        .with_file("table.md", &md)
        .enable_all_plugins()
        .open_markdown("table.md")
        .live()
        .boot_strict((560., 400.), false);
    for height in [400., 420., 640., 800.] {
        rt.resize_settled((560., height), 1.);
        rt.scroll_wheel("document-scroll", 6, -500.);
        rt.settle();
        let cell = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key)
            .find(|k| k.ends_with("-r1-c0"))
            .unwrap();
        let [_, top, _, span] = rt.element_rect("document-scroll");
        let [_, y, _, h] = rt.element_rect(&cell);
        assert!(
            y >= top - 1. && y + h <= top + span + 1.,
            "height {height}: row at {y}+{h}, viewport {top}+{span}"
        );
    }
}

#[test]
fn live_table_centers_narrow_card_never_falls_back_to_raw_markdown_and_deletes_with_undo() {
    use crate::test_support::TestWorkbench;
    use rune::Key;

    let md = concat!(
        "前文段落。\n\n",
        "| 参数 | 值 |\n",
        "| :--- | ---: |\n",
        "| timeout | 30s |\n",
        "| retry | 3 |\n\n",
        "后文段落。\n",
    );
    let mut rt = TestWorkbench::new()
        .with_file("table.md", md)
        .enable_all_plugins()
        .open_markdown("table.md")
        .live()
        .boot_strict((1200., 800.), false);
    rt.focus_editor();
    rt.settle();

    // 1. Narrow table card is snug (< half the page) and centered inside its wrapper.
    let table_key = rt
        .find_key_prefix("rich-table-r")
        .expect("rendered 2D table");
    let wrap_rect = rt.element_rect(&format!("table-wrap-{table_key}"));
    let card_rect = rt.element_rect(&table_key);
    assert!(
        card_rect[2] < wrap_rect[2] * 0.65,
        "narrow table width {} should snugly hug content inside page width {}",
        card_rect[2],
        wrap_rect[2]
    );
    let left_gap = card_rect[0] - wrap_rect[0];
    let right_gap = (wrap_rect[0] + wrap_rect[2]) - (card_rect[0] + card_rect[2]);
    assert!(
        (left_gap - right_gap).abs() <= 2.5,
        "narrow table card must be centered: left_gap={left_gap}, right_gap={right_gap}"
    );
    assert!(
        rt.find_key_suffix("-col-resize-0").is_none(),
        "manual column resize grips must be removed"
    );

    // 2. Placing caret directly on delimiter row `| :--- | ---: |` never falls back to raw Markdown,
    //    and arrow navigation glides smoothly across cell boundaries without hitting the delimiter row.
    let delim = md.find(":---").unwrap();
    rt.place_caret(delim);
    rt.settle();
    assert!(
        rt.has_key(&table_key),
        "table must stay rendered as 2D card even if caret hits delimiter row"
    );
    assert!(
        !rt.has_text(":---"),
        "raw delimiter syntax must never leak into Live WYSIWYG"
    );

    // From end of header col 1 ("值"), pressing Right glides cleanly into body cell (1, 0) ("timeout").
    let header_end = md.find("值").unwrap() + "值".len();
    rt.place_caret(header_end);
    rt.press_key(Key::Right);
    rt.settle();
    assert_eq!(rt.main_win().sub.table_menu.active_cell, Some((1, 0)));
    // Pressing Left from start of body cell (1, 0) glides back to header col 1 without raw fallback.
    rt.press_key(Key::Left);
    rt.settle();
    assert_eq!(rt.main_win().sub.table_menu.active_cell, Some((0, 1)));
    assert!(rt.has_key(&table_key));

    // 3. Top toolbar sits strictly above the table card border (zero overlap with header cells)
    //    and geometry passes layout_audit cleanly.
    let del_btn = format!("{table_key}-delete-button");
    let trig_btn = format!("{table_key}-actions-trigger");
    let del_rect = rt.element_rect(&del_btn);
    let trig_rect = rt.element_rect(&trig_btn);
    assert!(
        del_rect[1] + del_rect[3] <= card_rect[1] + 0.5,
        "delete button {del_rect:?} must sit strictly above table card {card_rect:?}"
    );
    assert!(
        trig_rect[1] + trig_rect[3] <= card_rect[1] + 0.5,
        "actions trigger {trig_rect:?} must sit strictly above table card {card_rect:?}"
    );
    crate::layout_audit::audit_runtime(&rt).assert_clean("adaptive-narrow-table-live");

    // 4. One-click Delete Table button removes the table + paired blank line cleanly, and Cmd/Ctrl+Z restores verbatim.
    assert!(
        rt.has_key(&del_btn),
        "top toolbar must expose Delete Table button"
    );
    rt.click_frame(&del_btn);
    rt.settle();
    assert_eq!(rt.active_text(), "前文段落。\n\n后文段落。\n");
    assert!(rt.find_key_prefix("rich-table-r").is_none());

    rt.press_cmd('z');
    rt.settle();
    assert_eq!(rt.active_text(), md);
    let restored_key = rt
        .find_key_prefix("rich-table-r")
        .expect("undo must restore rendered 2D table");

    // 5. Delete Table via `⋯` menu also works cleanly, and Reading mode hides both buttons.
    rt.place_caret_at("timeout");
    let trigger = format!("{restored_key}-actions-trigger");
    rt.click_frame(&trigger);
    let menu_del = format!("{restored_key}-actions-delete-table");
    assert!(rt.has_key(&menu_del));
    rt.click_frame(&menu_del);
    rt.settle();
    assert_eq!(rt.active_text(), "前文段落。\n\n后文段落。\n");
    rt.press_cmd('z');
    rt.settle();
    assert_eq!(rt.active_text(), md);

    let restored_key_2 = rt
        .find_key_prefix("rich-table-r")
        .expect("second undo must restore rendered 2D table");
    rt.set_projection(ProjectionPolicy::Reading);
    rt.settle();
    assert!(!rt.has_key(&format!("{restored_key_2}-delete-button")));
    assert!(!rt.has_key(&format!("{restored_key_2}-actions-trigger")));
    assert_eq!(rt.active_text(), md);
    crate::layout_audit::audit_runtime(&rt).assert_clean("adaptive-narrow-table-reading");
}
