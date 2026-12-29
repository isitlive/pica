#![allow(clippy::unwrap_used)]
use super::*;
use crate::commands::{CommandId, READ_ONLY_REASON, availability};
use crate::test_support::{TestRuntime, TestWorkbench, cmd_key, has_live_key};
use crate::view::EDITOR_KEY;

fn note() -> TestRuntime {
    TestWorkbench::new()
        .enable_all_plugins()
        .with_files(&[("first.md", "# First"), ("second.md", "# Second")])
        .auto_save(pica_settings::AutoSaveMode::Off)
        .open_markdown("first.md")
        .boot_strict((1200., 760.), false)
}

fn run_command(rt: &mut TestRuntime, id: CommandId) {
    rt.with_tx(|s, tx| {
        crate::workbench_chrome::actions::run(s, crate::state::MAIN_WINDOW_KEY, id, tx);
    });
    rt.settle();
}

#[test]
fn quick_open_owns_navigation_and_returns_to_its_origin() {
    let mut rt = note();
    run_command(&mut rt, CommandId::FocusWriting);
    rt.press(cmd_key('p'));
    assert!(rt.settle_until(3000, 10, |r| has_live_key(r, "quick-open-row-1")));
    for key in ['n', 'p'] {
        rt.press(KeyEvent {
            key: Key::Command(key),
            mods: rune::Mods {
                ctrl: true,
                ..Default::default()
            },
        });
        rt.settle();
        assert!(rt.main_win().sub.quick_open.is_open());
        assert_eq!(rt.main_win().pane.tabs().tabs().len(), 1);
        assert_eq!(
            std::fs::read_dir(rt.root())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
                .count(),
            2
        );
    }
    rt.press_key(Key::Escape);
    rt.settle();
    assert!(rt.main_win().focus_writing);
    assert!(rt.element(EDITOR_KEY).focused);
    rt.press_key(Key::Escape);
    rt.settle();
    assert!(!rt.main_win().focus_writing);
    rt.press(cmd_key(','));
    rt.settle();
    assert!(rt.element("settings-search").focused);
}

#[test]
fn utility_tabs_and_reading_mode_never_edit_a_background_note() {
    let mut rt = note();
    let id = rt.active_doc();
    rt.state.insert_text("draft ");
    let before = rt.doc_text(id);
    run_command(&mut rt, CommandId::OpenFolders);
    for cmd in [
        CommandId::Undo,
        CommandId::ToggleDraft,
        CommandId::FormatDocument,
        CommandId::LocalHistory,
        CommandId::InsertMedia,
    ] {
        assert!(availability(&rt.state, cmd).is_err());
    }
    rt.with_tx(|state, tx| {
        crate::workbench_host::dispatch_menu_command(
            state,
            crate::state::MAIN_WINDOW_KEY,
            crate::menus::MenuCommand::Command(CommandId::Undo),
            tx,
        );
    });
    assert_eq!(rt.doc_text(id), before);
    run_command(&mut rt, CommandId::CloseTab);
    assert_eq!(rt.active_doc(), id);
    assert_eq!(rt.doc_text(id), before);
    run_command(&mut rt, CommandId::ReadingProjection);
    assert!(rt.element(EDITOR_KEY).focused);
    rt.press(cmd_key('f'));
    rt.settle();
    assert!(rt.element(crate::find::QUERY_KEY).focused);
    assert!(!rt.has_key(crate::find::REPLACEMENT_KEY));
    rt.press_key(Key::Escape);
    rt.settle();
    for cmd in [
        CommandId::Undo,
        CommandId::ToggleDraft,
        CommandId::FormatDocument,
        CommandId::ToggleBold,
    ] {
        assert_eq!(availability(&rt.state, cmd), Err(READ_ONLY_REASON));
    }
    run_command(&mut rt, CommandId::Find);
    assert!(rt.has_key(crate::find::QUERY_KEY));
    assert!(!rt.has_key(crate::find::REPLACEMENT_KEY));
    rt.press_key(Key::Escape);
    rt.settle();
    run_command(&mut rt, CommandId::CloseTab);
    assert!(rt.has_key("unsaved-prompt-cancel"));
    rt.click_settle("unsaved-prompt-cancel");
    assert_eq!(rt.doc_text(id), before);
    assert_eq!(
        std::fs::read_to_string(rt.root().join("first.md")).unwrap(),
        "# First"
    );
}

#[test]
fn settings_search_can_be_reached_and_dismissed() {
    let mut rt = note();
    rt.press(cmd_key(','));
    rt.settle();
    run_command(&mut rt, CommandId::WorkspaceSearch);
    assert!(
        rt.element(crate::workspace_search::SEARCH_FIELD_KEY)
            .focused
    );
    rt.press_key(Key::Escape);
    rt.settle();
    assert!(rt.element("settings-search").focused);
    assert!(!rt.main_win().settings_panel.show_files);
}

#[test]
fn empty_glossary_has_no_dead_filters_and_escape_returns_to_writing() {
    let mut rt = note();
    run_command(&mut rt, CommandId::OpenGlossaryBrowser);
    assert!(rt.has_key("glossary-browser-empty"));
    assert!(!rt.has_key("glossary-browser-search"));
    rt.press_key(Key::Escape);
    rt.settle();
    assert!(rt.element(EDITOR_KEY).focused);
}

#[test]
fn closing_the_last_resource_clears_the_active_view_and_allows_reopening() {
    use crate::test_support::{MINIMAL_PDF_BYTES, MINIMAL_PNG_BYTES, cmd_shift_key};
    use crate::workbench_host::ActiveSurface;
    for (name, data) in [
        ("map.png", MINIMAL_PNG_BYTES),
        ("guide.pdf", MINIMAL_PDF_BYTES),
    ] {
        let mut rt = TestWorkbench::new()
            .enable_all_plugins()
            .with_file(name, data)
            .boot_strict((1070., 680.), false);
        rt.with_tx(|s, tx| {
            crate::workbench_host::open_workspace_path(
                s,
                crate::state::MAIN_WINDOW_KEY,
                name,
                false,
                tx,
            )
            .unwrap();
        });
        rt.settle();
        let shown = rt.main_win().sub.active_surface.clone();
        assert!(matches!(
            shown,
            ActiveSurface::Resource(_) | ActiveSurface::Pdf(_)
        ));
        rt.press(cmd_key('w'));
        rt.settle();
        let sub = &rt.main_win().sub;
        assert!(sub.dock.active_tab().is_none());
        assert_eq!(sub.active_surface, ActiveSurface::Document, "{name}");
        assert!(sub.resource_tabs.is_empty());
        assert!(sub.pdf_tabs.is_empty());
        rt.press(cmd_shift_key('t'));
        rt.settle();
        assert_eq!(rt.main_win().sub.active_surface, shown);
    }
}

#[test]
fn narrow_window_history_is_searchable_and_escape_returns_to_writing() {
    let mut rt = TestWorkbench::new()
        .with_file("note.md", "# 标题\n\n正文 🌊")
        .open_markdown("note.md")
        .live()
        .boot((640., 480.), true);
    run_command(&mut rt, CommandId::LocalHistory);
    assert!(rt.has_key("local-history-dialog"));
    rt.press_key(Key::Escape);
    rt.settle();
    assert!(!rt.has_key("local-history-dialog"));
    assert!(rt.element(EDITOR_KEY).focused);
    assert_eq!(rt.active_text(), "# 标题\n\n正文 🌊");
}

#[test]
fn rebound_history_shortcut_opens_the_read_only_timeline_without_exposing_restore() {
    let mut rt = note();
    let mut event = cmd_key('y');
    event.mods.alt = true;
    let chord = if cfg!(target_os = "macos") {
        "cmd-alt-y"
    } else {
        "ctrl-alt-y"
    };
    rt.state
        .app
        .keybindings
        .borrow_mut()
        .rebind(
            pica_workbench::actions::LOCAL_HISTORY_ID,
            pica_workbench::keybindings::KeyChord::parse(chord).unwrap(),
            false,
        )
        .unwrap();
    let before = rt.active_text();
    rt.set_projection(pica_editor::ProjectionPolicy::Reading);
    rt.press(event);
    rt.settle();
    assert!(rt.has_key("local-history-dialog"));
    assert!(!rt.has_key("history-restore-full-btn"));
    rt.press_key(Key::Escape);
    assert_eq!(rt.active_text(), before);
}

#[test]
fn overlay_routing_handles_quick_open_and_escape() {
    let mut rt = note();
    rt.press(cmd_key('p'));
    rt.settle();
    assert!(rt.main_win().sub.quick_open.is_open());
    assert!(rt.main_win().has_blocking_overlay());

    rt.press_key(Key::Escape);
    rt.settle();
    assert!(!rt.main_win().sub.quick_open.is_open());
    assert!(!rt.main_win().has_blocking_overlay());
}

#[test]
fn notebook_search_shortcuts_focus_inputs_without_searching_sibling_files() {
    use crate::workbench_host::WindowSessionMode;
    for mode in [
        WindowSessionMode::SingleFile {
            file_rel: "first.md".into(),
        },
        WindowSessionMode::QuickNote {
            session_placeholders: Default::default(),
        },
    ] {
        let mut rt = note();
        let doc = rt.active_doc();
        rt.main_win_mut().sub.session_mode = mode;
        rt.focus_editor();
        rt.press_cmd('a');
        rt.press_cmd('p');
        rt.settle();
        assert!(rt.element(crate::quick_open::QUICK_OPEN_QUERY_KEY).focused);
        assert!(rt.settle_until(3000, 2, |r| {
            !r.state.windows[crate::state::MAIN_WINDOW_KEY]
                .sub
                .quick_open
                .rows()
                .is_empty()
        }));
        assert!(
            rt.main_win()
                .sub
                .quick_open
                .rows()
                .iter()
                .all(|r| r.path == "first.md")
        );
        rt.press_key(Key::Text("second".to_owned()));
        rt.press_key(Key::Escape);
        rt.settle();
        rt.focus_editor();
        rt.press(crate::test_support::shortcut_shift_key('f'));
        rt.settle();
        assert!(rt.element(crate::find::QUERY_KEY).focused);
        rt.press_cmd('a');
        rt.press_key(Key::Text("topic".to_owned()));
        assert_eq!(rt.doc_text(doc), "# First");
        assert!(!rt.state.workspace.document(doc).unwrap().is_dirty());
    }
}

#[test]
fn workspace_search_keeps_focus_across_the_docked_width_threshold() {
    use crate::workspace_search::SEARCH_FIELD_KEY;
    for (initial, next) in [(781., 900.), (782., 640.), (900., 640.)] {
        let mut rt = note();
        let doc = rt.active_doc();
        rt.press_cmd('\\');
        rt.resize_settled((initial, 550.), 1.);
        assert_eq!(rt.main_win().sub.dock.pane_count(), 2);
        rt.focus_editor();
        rt.press_cmd('a');
        rt.press(crate::test_support::shortcut_shift_key('f'));
        rt.settle();
        assert!(rt.element(SEARCH_FIELD_KEY).focused);
        rt.resize_settled((next, 550.), 1.);
        assert!(rt.element(SEARCH_FIELD_KEY).focused);
        rt.press_cmd('a');
        rt.press_key(Key::Text("topic".to_owned()));
        assert_eq!(rt.doc_text(doc), "# First");
        assert_eq!(rt.main_win().search_host.search().query(), "topic");
        rt.press_key(Key::Text(
            " long query that should scroll horizontally in the search box".into(),
        ));
        rt.settle();
        let field = rt.element(SEARCH_FIELD_KEY);
        let [x, _, w, _] = field.rect;
        let [cx, _, _, _] = field.caret.unwrap();
        assert!(field.single_line_scroll > 0. && cx >= x && cx <= x + w);
        assert_eq!(rt.doc_text(doc), "# First");
        rt.press_cmd('a');
        rt.press_key(Key::Text("topic".into()));
        assert_eq!(rt.main_win().search_host.search().query(), "topic");
        rt.press_key(Key::Escape);
        rt.settle();
        assert!(!rt.has_key(SEARCH_FIELD_KEY));
    }
}

#[test]
fn quick_open_results_fit_and_reveal_the_selected_row_at_minimum_height() {
    let mut wb = TestWorkbench::new()
        .with_file("note.md", "sample")
        .open_markdown("note.md");
    for i in 0..25 {
        wb = wb.with_file(&format!("meeting-{i:02}.md"), "topic");
    }
    let mut rt = wb.boot_strict((640., 420.), false);
    rt.press_cmd('p');
    rt.press_key(Key::Text("meeting".into()));
    assert!(rt.settle_until(4000, 2, |r| {
        r.state.windows[crate::state::MAIN_WINDOW_KEY]
            .sub
            .quick_open
            .rows()
            .len()
            >= 25
    }));
    rt.press_key(Key::Up);
    rt.settle();
    let [_, top, _, height] = rt.element_rect("quick-open-card");
    assert!(top >= 0. && top + height <= 420.);
    let [_, last, _, h] = rt.element_rect("quick-open-row-24");
    assert!(
        last >= top && last + h <= top + height,
        "{last} {h} {top} {height}"
    );
}

#[test]
fn unsaved_defaults_to_cancel_and_activates_only_the_focused_choice() {
    for confirm in [Key::Enter, Key::Text(" ".into())] {
        let mut rt = note();
        rt.focus_editor();
        rt.press_key(Key::Text("changed".into()));
        rt.settle();
        let edited = rt.active_text();
        assert!(edited.contains("changed"));
        let path = rt.root().join("first.md");
        rt.press_cmd('w');
        rt.settle();
        assert!(rt.element("unsaved-prompt-cancel").focused);
        rt.press_key(confirm.clone());
        rt.settle();
        assert!(rt.main_win().sub.unsaved_prompt.is_none());
        assert_eq!(rt.active_text(), edited);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# First");
        rt.press_cmd('w');
        rt.settle();
        rt.press_key(Key::Tab);
        rt.settle();
        assert!(rt.element("unsaved-prompt-save").focused);
        rt.press_key(confirm);
        rt.settle();
        assert!(rt.main_win().sub.unsaved_prompt.is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
    }
}
