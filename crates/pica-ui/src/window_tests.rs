#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;

use pica_buffer::BufferOffset;
use pica_editor::ProjectionPolicy;
use rune::{CloseResponse, Env, Ime, Key, QuitReason, QuitResponse, Runtime, Tx};
use tempfile::TempDir;

use super::lifecycle::close_request;
use super::*;
use crate::input;
use crate::state::{MAIN_WINDOW_KEY, WindowHost, WorkbenchRead, WorkbenchState};
use crate::test_support::TestWorkbench;

fn workspace() -> (TempDir, WorkbenchState) {
    TestWorkbench::new()
        .with_files(&[
            ("first.md", "first 中文🙂\r\n"),
            ("second.md", "second\r\n"),
        ])
        .auto_save(pica_settings::AutoSaveMode::Off)
        .open_markdown("first.md")
        .into_state()
}

fn runtime(state: WorkbenchState) -> Runtime<WorkbenchState> {
    let mut runtime = app(state).headless_runtime(WORKBENCH_DEFAULT_SIZE, Env::new(true, 1.0));
    runtime.frame(0.0);
    runtime
}

fn open_second(runtime: &mut Runtime<WorkbenchState>) -> String {
    runtime.update(|state, tx| {
        crate::workbench_host::dispatch_menu_command(
            state,
            MAIN_WINDOW_KEY,
            crate::menus::MenuCommand::Action(pica_workbench::actions::NEW_WINDOW_ID),
            tx,
        );
    });
    runtime.frame(1.0 / 60.0);
    assert_eq!(runtime.shared_window_keys(), ["workspace-1"]);
    "workspace-1".to_owned()
}

#[test]
fn dynamic_windows_share_document_text_but_not_panes_tabs_or_projection() {
    let (_temp, state) = workspace();
    let mut runtime = runtime(state);
    let main = runtime.state.active_document().unwrap();
    let main_pane = runtime
        .state
        .windows
        .get(MAIN_WINDOW_KEY)
        .unwrap()
        .pane
        .pane(main)
        .unwrap();
    let key = open_second(&mut runtime);
    let second = runtime.state.route_open(&key, "./first.md").unwrap();
    assert_eq!(main, second);
    assert_eq!(
        runtime
            .state
            .workspace
            .document(main)
            .unwrap()
            .pane_ids()
            .count(),
        2
    );
    let second_pane = runtime
        .state
        .windows
        .get(&key)
        .unwrap()
        .pane
        .pane(main)
        .unwrap();
    assert_ne!(main_pane, second_pane);
    runtime.with_window(&key, |window| {
        window.frame(1.0 / 60.0);
        assert!(
            window
                .elements()
                .into_iter()
                .filter_map(|element| element.text)
                .any(|text| text.contains("first 中文🙂"))
        );
    });

    runtime.click("editor");
    // Drain any async hit-test from clicking the editor body, then pin caret at
    // offset 0 so typing deterministically prepends regardless of click timing.
    runtime.frame(1.0 / 60.0);
    runtime.update(|state, _| {
        let _ = state.select_buffer_range(BufferOffset::new(0)..BufferOffset::new(0), false);
    });
    runtime.key(Key::Text("主窗口🙂 ".to_owned()).into());
    runtime.frame(1.0 / 60.0);
    assert_eq!(
        runtime.state.document_text(main).as_deref(),
        Some("主窗口🙂 first 中文🙂\r\n")
    );
    runtime.with_window(&key, |window| {
        window.frame(1.0 / 60.0);
        assert!(
            window
                .elements()
                .into_iter()
                .filter_map(|element| element.text)
                .any(|text| text.contains("主窗口🙂 first 中文🙂")),
            "the secondary Rune element tree must redraw the shared edit"
        );
    });
    assert_eq!(
        runtime
            .state
            .view(Some(&key))
            .unwrap()
            .document_is_dirty(main),
        Some(true)
    );
    runtime.state.route(&key, |window| {
        window.select_buffer_range(BufferOffset::new(20)..BufferOffset::new(23), false);
    });
    let peer_selection = runtime
        .state
        .view(Some(&key))
        .unwrap()
        .document_and_pane(second)
        .unwrap()
        .1
        .selections()
        .clone();
    runtime
        .state
        .route(MAIN_WINDOW_KEY, |window| {
            window.select_buffer_range(BufferOffset::new(0)..BufferOffset::new(3), false);
            window.set_projection(ProjectionPolicy::LiveWysiwyg);
        })
        .unwrap();
    assert_eq!(
        runtime.state.view(Some(&key)).unwrap().projection(),
        Some(ProjectionPolicy::RawSource)
    );
    assert_eq!(
        runtime
            .state
            .view(Some(&key))
            .unwrap()
            .document_and_pane(second)
            .unwrap()
            .1
            .selections(),
        &peer_selection
    );

    runtime.with_window(&key, |window| {
        if window.find("files-row-second.md").is_none() {
            window.click(TITLEBAR_SIDEBAR_KEY);
            window.frame(1.0 / 60.0);
        }
        window.click("files-row-second.md");
        window.frame(1.0 / 60.0);
    });
    let other = runtime
        .state
        .view(Some(&key))
        .unwrap()
        .active_document()
        .unwrap();
    assert_eq!(
        runtime.state.document_path(other).unwrap().as_str(),
        "second.md"
    );
    assert_eq!(runtime.state.active_document(), Some(main));
}

#[test]
fn real_window_ime_and_unknown_keys_cannot_edit_another_window() {
    let (_temp, state) = workspace();
    let mut runtime = runtime(state);
    let key = open_second(&mut runtime);
    let id = runtime.state.route_open(&key, "first.md").unwrap();
    runtime.with_window(&key, |window| {
        window.click("editor");
        window.ime(Ime::Preedit("にほ".to_owned(), None, Vec::new()));
        window.frame(1.0 / 60.0);
        assert_eq!(window.state.composition_text(), None);
        assert_eq!(
            window.state.view(Some(&key)).unwrap().composition_text(),
            Some("にほ")
        );
        window.ime(Ime::Commit("日本🙂".to_owned()));
        window.frame(1.0 / 60.0);
    });
    assert_eq!(runtime.state.composition_text(), None);
    assert_eq!(
        runtime.state.document_text(id).as_deref(),
        Some("日本🙂first 中文🙂\r\n")
    );
    let before = runtime.state.document_revision(id);
    runtime.set_window_key(Some("missing"));
    runtime.update(|state, tx| {
        assert!(!input::ime(state, &Ime::Commit("wrong".to_owned()), tx));
        assert!(!input::key(
            state,
            &Key::Text("wrong".to_owned()).into(),
            tx
        ));
    });
    runtime.set_window_key(Some(MAIN_WINDOW_KEY));
    assert_eq!(runtime.state.document_revision(id), before);
}

#[test]
fn quit_prompt_rechecks_edits_made_in_a_second_window() {
    let (_temp, state) = workspace();
    let mut runtime = runtime(state);
    let key = open_second(&mut runtime);
    let second = runtime.state.route_open(&key, "second.md").unwrap();
    runtime.click("editor");
    runtime.frame(0.1);
    runtime.key(Key::Text("A".into()).into());
    runtime.frame(0.1);
    assert!(runtime.state.is_dirty());
    runtime.update(|s, tx| {
        crate::workbench_chrome::actions::run(
            s,
            MAIN_WINDOW_KEY,
            crate::commands::CommandId::Quit,
            tx,
        );
    });
    runtime.frame(0.1);
    runtime.settle_all();
    assert!(runtime.find("unsaved-prompt-save").is_some());
    runtime.with_window(&key, |window| {
        window.frame(0.1);
        window.click("editor");
        window.frame(0.1);
        window.key(Key::Text("B".into()).into());
        window.frame(0.1);
    });
    assert_eq!(runtime.state.document_is_dirty(second), Some(true));
    runtime.click("unsaved-prompt-save");
    runtime.frame(0.1);
    runtime.settle_all();
    assert_ne!(runtime.shell_request, Some(rune::el::Shell::Quit));
    let prompt = runtime.state.windows[MAIN_WINDOW_KEY]
        .sub
        .unsaved_prompt
        .as_ref()
        .unwrap();
    assert!(prompt.documents.contains(&second));
    runtime.click("unsaved-prompt-save");
    runtime.frame(0.1);
    assert_eq!(runtime.shell_request, Some(rune::el::Shell::Quit));
    assert_eq!(runtime.state.document_is_dirty(second), Some(false));
}

#[test]
fn primary_close_checks_dirty_secondary_windows() {
    let (_temp, state) = workspace();
    let mut runtime = runtime(state);
    let key = open_second(&mut runtime);
    let first = runtime.state.active_document().unwrap();
    let second = runtime.state.route_open(&key, "second.md").unwrap();
    runtime.state.route(&key, |window| {
        assert!(window.insert_text("副窗口未保存🙂"));
    });
    assert_eq!(runtime.state.active_document(), Some(first));
    assert_eq!(
        runtime.state.view(Some(&key)).unwrap().active_document(),
        Some(second)
    );
    assert!(!runtime.state.window_is_dirty(MAIN_WINDOW_KEY).unwrap());
    assert!(runtime.state.window_is_dirty(&key).unwrap());
    assert_eq!(runtime.window_key(), Some(MAIN_WINDOW_KEY));
    let response = close_request(&mut runtime.state, &mut Tx::default());
    assert_eq!(runtime.window_key(), Some(MAIN_WINDOW_KEY));
    assert_eq!(response, CloseResponse::Defer);
    assert_eq!(
        runtime
            .state
            .view(Some(&key))
            .unwrap()
            .window
            .sub
            .toasts
            .latest()
            .map(|t| t.title.as_str()),
        Some("Save unsaved changes in second.md before closing this window.")
    );
    assert_eq!(runtime.request_quit(QuitReason::User), QuitResponse::Defer);
    assert!(!runtime.quitted());
    assert_eq!(
        runtime.request_quit(QuitReason::SessionEnd),
        QuitResponse::Quit
    );
    assert!(runtime.quitted());
}

#[test]
fn failed_window_open_releases_its_local_window_state() {
    let (_temp, mut state) = workspace();
    let key = state.allocate_window_key(MAIN_WINDOW_KEY);
    state.add_window(&key).unwrap();
    let id = state.route_open(&key, "first.md").unwrap();
    assert_eq!(state.workspace.document(id).unwrap().pane_ids().count(), 2);
    state.remove_window(&key);
    state.route(MAIN_WINDOW_KEY, |window| {
        window.report(crate::state::WorkbenchError::Host("open failed".to_owned()));
    });
    assert!(!state.windows.contains_key(&key));
    assert_eq!(state.workspace.document(id).unwrap().pane_ids().count(), 1);
    assert_eq!(
        state.windows[MAIN_WINDOW_KEY]
            .sub
            .toasts
            .latest()
            .map(|t| t.title.as_str()),
        Some("open failed")
    );
}

#[test]
fn close_checks_inactive_dirty_tabs_and_detaches_only_the_closed_window() {
    let (temp, state) = workspace();
    let mut runtime = runtime(state);
    let key = open_second(&mut runtime);
    let first = runtime.state.route_open(&key, "first.md").unwrap();
    runtime.state.route_open(&key, "second.md").unwrap();
    assert!(runtime.state.insert_text("draft "));
    assert!(!runtime.request_close_window(&key));
    assert!(runtime.state.windows.contains_key(&key));
    assert_eq!(
        runtime.state.view(Some(&key)).unwrap().active_document(),
        Some(first)
    );
    assert!(runtime.state.workspace.document(first).is_some());
    assert!(
        runtime
            .state
            .view(Some(&key))
            .unwrap()
            .window
            .sub
            .toasts
            .latest()
            .is_some()
    );
    assert_eq!(runtime.request_quit(QuitReason::User), QuitResponse::Defer);
    assert!(!runtime.quitted());

    runtime
        .state
        .route(&key, |window| window.save_active())
        .unwrap()
        .unwrap();
    assert!(runtime.request_close_window(&key));
    assert!(!runtime.state.windows.contains_key(&key));
    assert!(runtime.state.workspace.document(first).is_some());
    assert_eq!(
        runtime
            .state
            .workspace
            .document(first)
            .unwrap()
            .pane_ids()
            .count(),
        1
    );
    assert_eq!(
        fs::read_to_string(temp.path().join("workspace/first.md")).unwrap(),
        "draft first 中文🙂\r\n"
    );
    assert_eq!(runtime.request_quit(QuitReason::User), QuitResponse::Quit);
    assert!(runtime.quitted());
}
