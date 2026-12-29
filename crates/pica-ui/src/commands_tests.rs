#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use tempfile::TempDir;

use super::*;
use crate::state::WorkbenchState;
use crate::test_support::{TestWorkbench, write_workspace_file};

fn workspace() -> (TempDir, WorkbenchState) {
    TestWorkbench::new().into_state()
}

fn note(temp: &TempDir, contents: &str) {
    write_workspace_file(&temp.path().join("workspace"), "note.md", contents);
}

#[test]
fn command_ids_resolve_case_insensitively() {
    assert_eq!(CommandId::from_id("EDIT.UNDO"), Some(CommandId::Undo));
    assert_eq!(CommandId::from_id("edit.un"), None);
    assert_eq!(
        CommandId::from_id(wb_actions::QUICK_NOTE_ID),
        Some(CommandId::QuickNote)
    );
}

#[test]
fn availability_and_dirty_close_use_the_real_session() {
    let (temp, mut state) = TestWorkbench::new()
        .auto_save(pica_settings::AutoSaveMode::Off)
        .into_state();
    note(&temp, "saved");
    let mut tx = Tx::default();
    assert_eq!(
        availability(&state, CommandId::Find),
        Err(NO_DOCUMENT_REASON)
    );
    assert_eq!(execute(&mut state, &mut tx, CommandId::Save), None);
    assert!(
        state.windows[crate::state::MAIN_WINDOW_KEY]
            .sub
            .toasts
            .is_empty()
    );

    let id = state.open_markdown("note.md").unwrap();
    assert_eq!(
        availability(&state, CommandId::Undo),
        Err(NOTHING_TO_UNDO_REASON)
    );
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::Find),
        Some(CommandEffect::Find)
    );
    assert!(state.insert_text("draft "));
    assert_eq!(
        availability(&state, CommandId::Redo),
        Err(NOTHING_TO_REDO_REASON)
    );
    assert_eq!(execute(&mut state, &mut tx, CommandId::Undo), None);
    assert_eq!(state.document_text(id).as_deref(), Some("saved"));
    assert_eq!(execute(&mut state, &mut tx, CommandId::Redo), None);
    assert_eq!(state.document_text(id).as_deref(), Some("draft saved"));

    // A dirty close is refused by the workbench itself: the tab survives,
    // its shared session is intact, and the unsaved prompt explains why.
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::CloseTab),
        Some(CommandEffect::CloseTab)
    );
    crate::workbench_host::dispatch_command_effect(
        &mut state,
        crate::state::MAIN_WINDOW_KEY,
        CommandEffect::CloseTab,
        &mut tx,
    );
    assert_eq!(state.tabs().tabs(), &[id]);
    assert!(
        state.windows[crate::state::MAIN_WINDOW_KEY]
            .sub
            .unsaved_prompt
            .is_some()
    );
    crate::workbench_host::resolve_unsaved_prompt(
        &mut state,
        crate::state::MAIN_WINDOW_KEY,
        crate::workbench_host::UnsavedPromptChoice::Cancel,
        &mut tx,
    );
    assert!(
        state.windows[crate::state::MAIN_WINDOW_KEY]
            .sub
            .toasts
            .latest()
            .is_none()
    );
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::LiveProjection),
        None
    );
    assert_eq!(state.projection(), Some(ProjectionPolicy::LiveWysiwyg));
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::SourceProjection),
        None
    );
    assert_eq!(state.projection(), Some(ProjectionPolicy::RawSource));
    assert_eq!(execute(&mut state, &mut tx, CommandId::SelectAll), None);
    assert_eq!(state.selected_text().as_deref(), Some("draft saved"));
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::NewWindow),
        Some(CommandEffect::NewWindow)
    );
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::Quit),
        Some(CommandEffect::Quit)
    );

    assert_eq!(execute(&mut state, &mut tx, CommandId::Save), None);
    // CommandId::Save runs through non-blocking SaveFlow; drain its worker
    // completion via the real poll path before verifying close succeeds.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while state.app.save_flow.has_in_flight() && std::time::Instant::now() < deadline {
        crate::workbench_host::poll_all(&mut state, crate::state::MAIN_WINDOW_KEY, 0.0, &mut tx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    crate::workbench_host::poll_all(&mut state, crate::state::MAIN_WINDOW_KEY, 0.0, &mut tx);
    assert!(!state.document_is_dirty(id).unwrap());
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::CloseTab),
        Some(CommandEffect::CloseTab)
    );
    crate::workbench_host::dispatch_command_effect(
        &mut state,
        crate::state::MAIN_WINDOW_KEY,
        CommandEffect::CloseTab,
        &mut tx,
    );
    assert!(state.tabs().is_empty());
    assert!(state.workspace().document(id).is_none());
}

#[test]
fn markdown_formatting_and_insert_commands_execute_end_to_end() {
    let (temp, mut state) = workspace();
    note(&temp, "hello world");
    let id = state.open_markdown("note.md").unwrap();
    let mut tx = Tx::default();

    // Execute Heading 2, Paragraph, Task List, Task Toggle, and Insert Table end-to-end.
    assert_eq!(execute(&mut state, &mut tx, CommandId::SetHeading2), None);
    assert_eq!(state.document_text(id).as_deref(), Some("## hello world"));

    assert_eq!(execute(&mut state, &mut tx, CommandId::SetParagraph), None);
    assert_eq!(state.document_text(id).as_deref(), Some("hello world"));

    assert_eq!(
        execute(&mut state, &mut tx, CommandId::ToggleTaskList),
        None
    );
    assert_eq!(
        state.document_text(id).as_deref(),
        Some("- [ ] hello world")
    );

    assert_eq!(
        execute(&mut state, &mut tx, CommandId::ToggleTaskCheckbox),
        None
    );
    assert_eq!(
        state.document_text(id).as_deref(),
        Some("- [x] hello world")
    );

    assert_eq!(execute(&mut state, &mut tx, CommandId::InsertTable), None);
    let after_table = state.document_text(id).unwrap();
    assert!(after_table.contains("| --- | --- | --- |"));

    // Outside a fenced code block, SetCodeBlockLanguage is unavailable.
    assert_eq!(
        availability(&state, CommandId::SetCodeBlockLanguage),
        Err(NO_CODE_BLOCK_REASON)
    );
    let end = state.document_text(id).unwrap().len();
    state.route(crate::state::MAIN_WINDOW_KEY, |w| {
        w.select_buffer_range(
            pica_buffer::BufferOffset::new(end)..pica_buffer::BufferOffset::new(end),
            false,
        );
    });
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::InsertCodeBlock),
        None
    );
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::SetCodeBlockLanguage),
        Some(CommandEffect::OpenCodeLanguagePicker)
    );

    // Read-only mode blocks mutating Markdown formatting commands cleanly.
    assert_eq!(
        execute(&mut state, &mut tx, CommandId::ReadingProjection),
        None
    );
    assert_eq!(
        availability(&state, CommandId::InsertTable),
        Err(READ_ONLY_REASON)
    );
    assert_eq!(
        availability(&state, CommandId::SetHeading1),
        Err(READ_ONLY_REASON)
    );
}
