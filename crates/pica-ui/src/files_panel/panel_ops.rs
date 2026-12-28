//! `FilesPanel` state transitions, tree/drill-down navigation, dialogs, and mutations.

#[cfg(test)]
use crate::files_panel::FilesTreeRow;
use crate::files_panel::note_titles::NoteTitleCache;
use crate::files_panel::{
    ContextMenuState, CreateDialogState, CreateKind, DeleteDialogState, FilesAction, FilesDialog,
    FilesPanel, FilesTree, IncompleteRenameState, MAX_MOVE_FOLDERS, MoveDialogState,
    MoveFolderOption, MoveRefusal, Nav, RenameDialogState, SiteMarks, SiteReason, create_error,
    import_error, join_name, markdown_extension_warning, move_plan, move_refusal_message, nav_down,
    nav_end, nav_home, nav_left, nav_right, nav_up, path_error, rename_selection,
    skipped_import_notice, validated_entry_name, validated_name, workspace_name,
};
use crate::i18n::{tr, tr_fmt};
use pica_buffer::TransactionOrigin;
use pica_settings::FileOpenGesture;
use pica_workspace::{
    EntryKind, FileChanges, WorkspaceError, WorkspacePath, WorkspaceSession,
    page_hidden_by_front_matter,
};
use rune::{Key, KeyEvent, Mods, PointerPress, TextEdit};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

// ── dialogs.rs ─────────────────────────────────────────────────────────────────
// Create, Rename, IncompleteRename, Move-to-Folder, and Move-to-Trash modal workflows.

impl FilesPanel {
    // ── Create dialog ────────────────────────────────────────────────────────

    /// Opens the Create modal dialog inside `directory` (`None` = root).
    pub(crate) fn start_create(&mut self, kind: CreateKind, directory: Option<WorkspacePath>) {
        self.close_menus();
        self.dialog_input = TextEdit::new("");
        self.dialog = Some(FilesDialog::Create(CreateDialogState {
            kind,
            directory,
            error: None,
        }));
    }

    /// Opens the Create modal dialog using the current tree selection.
    pub(crate) fn start_create_in_selection(&mut self, kind: CreateKind) {
        self.start_create(kind, self.creation_directory());
    }

    pub(crate) fn creation_directory(&self) -> Option<WorkspacePath> {
        match self.selected_kind {
            Some(EntryKind::Directory) => self.selected.clone(),
            _ => self.selected.as_ref()?.parent(),
        }
    }

    /// Validates and creates the entry in the active Create dialog.
    pub(crate) fn confirm_create(&mut self, session: &mut WorkspaceSession) -> Vec<FilesAction> {
        let Some(FilesDialog::Create(create)) = self.dialog.clone() else {
            return Vec::new();
        };
        let validated = match validated_name(&self.dialog_input.text, create.kind) {
            Ok(name) => name,
            Err(key) => {
                self.set_dialog_error(Some(tr(key)));
                return Vec::new();
            }
        };
        let relative = join_name(create.directory.as_ref(), &validated);
        let created = session.resolve(&relative).and_then(|path| {
            match create.kind {
                CreateKind::MarkdownFile => session.create_file(&path, "", false)?,
                CreateKind::Directory => session.create_dir(&path)?,
            }
            Ok(path)
        });
        let path = match created {
            Ok(path) => path,
            Err(error) => {
                self.set_dialog_error(Some(create_error(create.kind, &error)));
                return Vec::new();
            }
        };
        if let Some(dir) = create.directory.as_ref() {
            self.tree.expand_with_ancestors(dir);
        }
        if create.kind == CreateKind::Directory {
            self.tree.expand(path.clone());
        }
        self.tree.refresh(session);
        self.refresh_note_titles(session);
        self.selected = Some(path.clone());
        self.selected_kind = Some(match create.kind {
            CreateKind::Directory => EntryKind::Directory,
            CreateKind::MarkdownFile => EntryKind::Markdown,
        });
        self.close_dialog();
        self.sync_open_documents(session);
        self.rebuild_row_hidden(session);
        let mut actions = vec![FilesAction::FilesMutated];
        if create.kind == CreateKind::MarkdownFile {
            actions.push(FilesAction::OpenFile(path.as_str().to_owned()));
        }
        actions
    }

    // ── Rename & incomplete scan confirmation ────────────────────────────────

    /// Starts renaming the selected row, or the active document (`F2` target).
    pub(crate) fn start_rename_selected(&mut self) {
        let target = self.selected.clone().or_else(|| self.active.clone());
        if let Some(path) = target {
            self.start_rename(path);
        }
    }

    /// Opens the Rename modal dialog with the Markdown stem pre-selected.
    pub(crate) fn start_rename(&mut self, from: WorkspacePath) {
        self.close_menus();
        self.select_path(&from);
        let mut edit = TextEdit::new(from.file_name());
        let sel = rename_selection(&from);
        edit.anchor = sel.start;
        edit.focus = sel.end;
        self.dialog_input = edit;
        self.dialog = Some(FilesDialog::Rename(RenameDialogState {
            from,
            extension_approved: None,
            error: None,
        }));
    }

    /// Non-blocking extension-change warning for the active Rename dialog.
    #[must_use]
    pub(crate) fn rename_warning(&self) -> Option<String> {
        let FilesDialog::Rename(rename) = self.dialog.as_ref()? else {
            return None;
        };
        markdown_extension_warning(&rename.from, &self.dialog_input.text)
    }

    /// Validates and commits the Rename dialog, enforcing the two-step
    /// extension-change warning and workspace-wide Markdown reference rewrite.
    pub(crate) fn confirm_rename(&mut self, session: &mut WorkspaceSession) -> Vec<FilesAction> {
        let Some(FilesDialog::Rename(rename)) = self.dialog.clone() else {
            return Vec::new();
        };
        if self.dialog_input.text == rename.from.file_name() {
            self.close_dialog();
            return Vec::new();
        }
        let name = match validated_entry_name(&self.dialog_input.text) {
            Ok(valid) => valid.to_owned(),
            Err(key) => {
                self.set_dialog_error(Some(tr(key)));
                return Vec::new();
            }
        };
        if markdown_extension_warning(&rename.from, &name).is_some()
            && rename.extension_approved.as_deref() != Some(name.as_str())
        {
            if let Some(FilesDialog::Rename(state)) = self.dialog.as_mut() {
                state.extension_approved = Some(name);
                state.error = None;
            }
            return Vec::new();
        }
        let relative = join_name(rename.from.parent().as_ref(), &name);
        match self.relocate_entry(session, &rename.from, &relative, false) {
            Ok(actions) => {
                if !matches!(self.dialog, Some(FilesDialog::IncompleteRename(_))) {
                    self.close_dialog();
                }
                actions
            }
            Err(error) => {
                self.set_dialog_error(Some(path_error(
                    "files.rename_failed",
                    &rename.from,
                    &format_workspace_error(&error),
                )));
                Vec::new()
            }
        }
    }

    /// Confirms the explicit Incomplete Scan dialog and proceeds with the
    /// rename using `RenameReferences::allow_incomplete`.
    pub(crate) fn confirm_incomplete_rename(
        &mut self,
        session: &mut WorkspaceSession,
    ) -> Vec<FilesAction> {
        let Some(FilesDialog::IncompleteRename(pending)) = self.dialog.take() else {
            return Vec::new();
        };
        self.dialog_input = TextEdit::new("");
        match self.relocate_entry(session, &pending.from, &pending.relative, true) {
            Ok(actions) => actions,
            Err(error) => {
                self.tree.refresh(session);
                self.refresh_note_titles(session);
                self.rebuild_row_hidden(session);
                let msg = path_error(
                    "files.move_failed",
                    &pending.from,
                    &format_workspace_error(&error),
                );
                vec![FilesAction::ShowError(msg)]
            }
        }
    }

    // ── Move-to-Folder dialog ────────────────────────────────────────────────

    /// Opens the interactive Move-to-Folder modal picker for `from`.
    pub(crate) fn start_move_dialog(&mut self, from: WorkspacePath, session: &WorkspaceSession) {
        self.close_menus();
        self.select_path(&from);
        let options = collect_move_folders(session, self.tree.show_gitignored(), &from);
        let filtered: Vec<usize> = (0..options.len()).collect();
        let selected = filtered
            .iter()
            .position(|&idx| options[idx].refusal.is_none())
            .unwrap_or(0);
        self.dialog_input = TextEdit::new("");
        self.dialog = Some(FilesDialog::MoveToFolder(MoveDialogState {
            from,
            options,
            filtered,
            selected,
            error: None,
        }));
    }

    /// Re-filters destinations in the Move-to-Folder picker against `dialog_input`.
    pub(crate) fn update_move_filter(&mut self) {
        let Some(FilesDialog::MoveToFolder(state)) = self.dialog.as_mut() else {
            return;
        };
        let query = self.dialog_input.text.trim().to_lowercase();
        state.filtered = state
            .options
            .iter()
            .enumerate()
            .filter(|(_, opt)| query.is_empty() || opt.label.to_lowercase().contains(&query))
            .map(|(i, _)| i)
            .collect();
        state.selected = state
            .filtered
            .iter()
            .position(|&idx| state.options[idx].refusal.is_none())
            .unwrap_or(0);
        state.error = None;
    }

    /// Moves the Move-to-Folder picker selection up or down.
    pub(crate) fn step_move_selection(&mut self, delta: isize) {
        let Some(FilesDialog::MoveToFolder(state)) = self.dialog.as_mut() else {
            return;
        };
        if state.filtered.is_empty() {
            state.selected = 0;
            return;
        }
        let len = state.filtered.len() as isize;
        state.selected = (state.selected as isize + delta).rem_euclid(len) as usize;
        state.error = None;
    }

    /// Commits the highlighted destination in the Move-to-Folder picker.
    pub(crate) fn confirm_move_dialog(
        &mut self,
        session: &mut WorkspaceSession,
    ) -> Vec<FilesAction> {
        let Some(FilesDialog::MoveToFolder(state)) = self.dialog.clone() else {
            return Vec::new();
        };
        let Some(option) = state
            .filtered
            .get(state.selected)
            .and_then(|&idx| state.options.get(idx))
        else {
            return Vec::new();
        };
        if let Some(refusal) = option.refusal {
            self.set_dialog_error(Some(move_refusal_message(refusal)));
            return Vec::new();
        }
        self.close_dialog();
        self.move_entry(session, &state.from, option.target.as_ref())
    }

    // ── Move to Trash ────────────────────────────────────────────────────────

    /// Opens the Move-to-Trash confirmation dialog for `path`.
    pub(crate) fn start_delete(&mut self, path: WorkspacePath) {
        self.close_menus();
        self.dialog_input = TextEdit::new("");
        self.dialog = Some(FilesDialog::Delete(DeleteDialogState { path }));
    }

    /// Moves the confirmed entry to the system trash through `WorkspaceSession`.
    pub(crate) fn confirm_delete(&mut self, session: &mut WorkspaceSession) -> Vec<FilesAction> {
        let Some(FilesDialog::Delete(delete)) = self.dialog.clone() else {
            return Vec::new();
        };
        match session.delete(&delete.path) {
            Ok(()) => {
                if self
                    .selected
                    .as_ref()
                    .is_some_and(|sel| sel.rebase(&delete.path, &delete.path).is_some())
                {
                    self.selected = None;
                    self.selected_kind = None;
                }
                self.close_dialog();
                self.tree.refresh(session);
                self.note_titles.remove(delete.path.as_str());
                self.refresh_note_titles(session);
                self.reload_site_marks(session);
                self.sync_open_documents(session);
                self.rebuild_row_hidden(session);
                vec![FilesAction::Trashed(delete.path), FilesAction::FilesMutated]
            }
            Err(error) => {
                let msg = path_error(
                    "files.delete_failed",
                    &delete.path,
                    &format_workspace_error(&error),
                );
                self.close_dialog();
                vec![FilesAction::ShowError(msg)]
            }
        }
    }

    // ── Live dialog validation ───────────────────────────────────────────────

    /// Live-validates the active Create/Rename/Move dialog after text changes.
    pub(crate) fn validate_active_dialog(&mut self, session: &WorkspaceSession) {
        match self.dialog.clone() {
            Some(FilesDialog::Create(create)) => {
                let err = validated_name(&self.dialog_input.text, create.kind)
                    .map_err(tr)
                    .and_then(|name| {
                        let rel = join_name(create.directory.as_ref(), &name);
                        session
                            .resolve(&rel)
                            .and_then(|p| session.check_create(&p))
                            .map_err(|e| create_error(create.kind, &e))
                    })
                    .err();
                self.set_dialog_error(err);
            }
            Some(FilesDialog::Rename(rename)) => {
                let err = if self.dialog_input.text == rename.from.file_name() {
                    None
                } else {
                    validated_entry_name(&self.dialog_input.text)
                        .map_err(tr)
                        .and_then(|name| {
                            let rel = join_name(rename.from.parent().as_ref(), name);
                            session
                                .resolve(&rel)
                                .and_then(|p| session.check_rename(&rename.from, &p))
                                .map_err(|e| {
                                    path_error(
                                        "files.rename_failed",
                                        &rename.from,
                                        &format_workspace_error(&e),
                                    )
                                })
                        })
                        .err()
                };
                if let Some(FilesDialog::Rename(state)) = self.dialog.as_mut() {
                    if state.extension_approved.as_deref() != Some(self.dialog_input.text.trim()) {
                        state.extension_approved = None;
                    }
                    state.error = err;
                }
            }
            Some(FilesDialog::MoveToFolder(_)) => self.update_move_filter(),
            _ => {}
        }
    }
}

// ── mutations.rs ─────────────────────────────────────────────────────────────────
// Filesystem mutation execution: move/relocate with reference rewrites, external imports,
// website visibility toggling, and move-destination folder discovery.

impl FilesPanel {
    /// Moves `from` into `target` (`None` = workspace root), validating via
    /// [`move_plan`] and rewriting workspace-wide Markdown references.
    pub(crate) fn move_entry(
        &mut self,
        session: &mut WorkspaceSession,
        from: &WorkspacePath,
        target: Option<&WorkspacePath>,
    ) -> Vec<FilesAction> {
        self.drag_destination = None;
        self.hover_expand = None;
        let relative = match move_plan(from, target) {
            Ok(rel) => rel,
            Err(refusal) => return vec![FilesAction::ShowNotice(move_refusal_message(refusal))],
        };
        if let Some(dir) = target {
            self.tree.expand_with_ancestors(dir);
        }
        match self.relocate_entry(session, from, &relative, false) {
            Ok(actions) => actions,
            Err(error) => {
                self.tree.refresh(session);
                self.refresh_note_titles(session);
                self.rebuild_row_hidden(session);
                let msg = path_error("files.move_failed", from, &format_workspace_error(&error));
                vec![FilesAction::ShowError(msg)]
            }
        }
    }

    /// Imports external OS files/folders dropped onto `target` via `ImportPlan`.
    pub(crate) fn import_external(
        &mut self,
        session: &WorkspaceSession,
        sources: &[PathBuf],
        target: Option<&WorkspacePath>,
    ) -> Vec<FilesAction> {
        self.drag_destination = None;
        self.hover_expand = None;
        if sources.is_empty() {
            return Vec::new();
        }
        let outcome = session
            .plan_import(sources, target)
            .and_then(|plan| plan.run());
        if let Some(dir) = target {
            self.tree.expand_with_ancestors(dir);
        }
        self.tree.refresh(session);
        self.refresh_note_titles(session);
        self.rebuild_row_hidden(session);
        match outcome {
            Ok(outcome) => {
                if let Some(first) = outcome.created.first() {
                    self.select_path(first);
                }
                let mut actions = vec![FilesAction::FilesMutated];
                if !outcome.skipped.is_empty() {
                    actions.push(FilesAction::ShowNotice(skipped_import_notice(
                        outcome.skipped.len(),
                    )));
                }
                actions
            }
            Err(WorkspaceError::Cancelled) => Vec::new(),
            Err(error) => {
                let msg = import_error(target, &error);
                vec![FilesAction::ShowError(msg)]
            }
        }
    }

    /// Hides or shows `path` on the published website via `.pica-site.toml`.
    pub(crate) fn toggle_site_visibility(
        &mut self,
        session: &WorkspaceSession,
        path: &WorkspacePath,
        kind: EntryKind,
    ) -> Vec<FilesAction> {
        if !self.site_enabled || !matches!(kind, EntryKind::Markdown | EntryKind::Directory) {
            return Vec::new();
        }
        let reason = self.compute_site_reason(session, path, kind);
        if let Some(blocker) = reason.as_ref().and_then(SiteReason::blocker) {
            return vec![FilesAction::ShowNotice(blocker)];
        }
        let hide = reason.is_none();
        match session.set_site_hidden(path, kind == EntryKind::Directory, hide) {
            Ok(list) => {
                self.site.list = list;
                self.site.error = None;
                self.rebuild_row_hidden(session);
                vec![
                    FilesAction::ToggleSiteVisibility(path.as_str().to_owned()),
                    FilesAction::FilesMutated,
                ]
            }
            Err(error) => {
                let message = tr_fmt!("site_visibility.write_failed", message => error);
                vec![FilesAction::ShowError(message)]
            }
        }
    }

    fn relocate_entry(
        &mut self,
        session: &mut WorkspaceSession,
        from: &WorkspacePath,
        relative: &str,
        allow_incomplete: bool,
    ) -> Result<Vec<FilesAction>, WorkspaceError> {
        let to = session.resolve(relative)?;
        session.check_rename(from, &to)?;
        let plan = session.plan_rename_references(from, &to)?;
        let plan = if allow_incomplete {
            plan.allow_incomplete()
        } else {
            plan
        };
        // A report means the move already happened, even if a later atomic
        // link rewrite failed. Always rebase open documents and recovery first.
        match session.apply_rename_references_report(plan, TransactionOrigin::User) {
            Ok(report) => {
                self.tree.path_renamed(from, &to, session);
                self.note_titles.remove(from.as_str());
                self.note_titles.remove(to.as_str());
                self.refresh_note_titles(session);
                self.selected = self
                    .selected
                    .take()
                    .map(|p| p.rebase(from, &to).unwrap_or(p));
                self.active = self.active.take().map(|p| p.rebase(from, &to).unwrap_or(p));
                self.select_path(&to);
                self.reload_site_marks(session);
                self.sync_open_documents(session);
                self.rebuild_row_hidden(session);
                let mut actions = vec![
                    FilesAction::Renamed {
                        from: from.clone(),
                        to,
                        changed_documents: report.changed,
                    },
                    FilesAction::FilesMutated,
                ];
                let mut failed = report
                    .files
                    .iter()
                    .filter_map(|file| file.error.as_ref().map(|error| (&file.path, error)));
                if let Some((path, error)) = failed.next() {
                    let reason = match error {
                        WorkspaceError::Io { source, .. }
                            if source.kind() == std::io::ErrorKind::PermissionDenied =>
                        {
                            tr("files.link_write_denied")
                        }
                        WorkspaceError::Io { source, .. } => source.kind().to_string(),
                        other => format_workspace_error(other),
                    };
                    actions.push(FilesAction::ShowError(tr_fmt!(
                        "files.rename_partial",
                        count => 1 + failed.count(), path => path, error => reason
                    )));
                }
                Ok(actions)
            }
            Err(WorkspaceError::IncompleteRenamePlan { skipped }) => {
                self.dialog_input = TextEdit::new("");
                self.dialog = Some(FilesDialog::IncompleteRename(IncompleteRenameState {
                    from: from.clone(),
                    relative: relative.to_owned(),
                    skipped,
                }));
                Ok(Vec::new())
            }
            Err(error) => Err(error),
        }
    }
}

fn collect_move_folders(
    session: &WorkspaceSession,
    show_gitignored: bool,
    from: &WorkspacePath,
) -> Vec<MoveFolderOption> {
    let mut out = vec![MoveFolderOption {
        target: None,
        label: tr("files.workspace_root"),
        refusal: move_plan(from, None).err(),
    }];
    let mut stack: Vec<Option<WorkspacePath>> = vec![None];
    while let Some(dir) = stack.pop() {
        if out.len() >= MAX_MOVE_FOLDERS {
            break;
        }
        let Ok(entries) = session.list_dir_for_tree(dir.as_ref(), show_gitignored) else {
            continue;
        };
        let mut subdirs = Vec::new();
        for entry in entries {
            if entry.kind != EntryKind::Directory {
                continue;
            }
            let refusal = move_plan(from, Some(&entry.path)).err();
            let path = entry.path;
            out.push(MoveFolderOption {
                label: path.as_str().to_owned(),
                refusal,
                target: Some(path.clone()),
            });
            if !matches!(refusal, Some(MoveRefusal::Itself | MoveRefusal::Descendant))
                && out.len() < MAX_MOVE_FOLDERS
            {
                subdirs.push(Some(path));
            }
        }
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }
    out
}

// ── navigation.rs ─────────────────────────────────────────────────────────────────
// Pointer clicks, context menus, hover-expand, and Tree keyboard navigation.

impl FilesPanel {
    /// Expands or collapses `dir` and updates row visibility marks.
    pub(crate) fn toggle_directory(&mut self, dir: &WorkspacePath, session: &WorkspaceSession) {
        self.context_menu = None;
        self.select_path(dir);
        self.tree.toggle(dir, session);
        self.rebuild_row_hidden(session);
    }

    /// Advances hover-to-expand on a collapsed folder during an internal drag.
    pub(crate) fn poll_hover_expand(&mut self, now_secs: f64, session: &WorkspaceSession) -> bool {
        let Some((dir, due)) = self.hover_expand.as_ref() else {
            return false;
        };
        if now_secs < *due {
            return false;
        }
        let dir = dir.clone();
        self.hover_expand = None;
        if !self.tree.is_expanded(&dir) {
            self.tree.toggle(&dir, session);
            self.rebuild_row_hidden(session);
            true
        } else {
            false
        }
    }

    /// Handles a pointer click on the row matching `path`.
    pub(crate) fn click_row(
        &mut self,
        path: &WorkspacePath,
        click_count: usize,
        gesture: FileOpenGesture,
        session: &WorkspaceSession,
    ) -> Option<FilesAction> {
        let open_action: Option<fn(String) -> FilesAction> = match (gesture, click_count) {
            (FileOpenGesture::Preview, 1) => Some(FilesAction::PreviewFile),
            (FileOpenGesture::Preview | FileOpenGesture::DoubleClick, 2)
            | (FileOpenGesture::SingleClick, 1) => Some(FilesAction::OpenFile),
            _ => None,
        };
        self.select_or_open(path, open_action, click_count == 1, session)
    }

    /// Activates `path` via keyboard (`Enter`): toggles expand/collapse for folders
    /// and opens files.
    pub(crate) fn activate_row(
        &mut self,
        path: &WorkspacePath,
        session: &WorkspaceSession,
    ) -> Option<FilesAction> {
        let kind = self.kind_of(path)?;
        if kind == EntryKind::Directory {
            self.toggle_directory(path, session);
            None
        } else {
            self.select_or_open(path, Some(FilesAction::OpenFile), false, session)
        }
    }

    /// Opens the right-click context menu for a specific row.
    pub(crate) fn open_row_context_menu(&mut self, path: &WorkspacePath, point: PointerPress) {
        let Some(kind) = self.kind_of(path) else {
            return;
        };
        let directory = if kind == EntryKind::Directory {
            Some(path.clone())
        } else {
            path.parent()
        };
        self.selected = Some(path.clone());
        self.selected_kind = Some(kind);
        self.workspace_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            point,
            entry: Some(path.clone()),
            entry_kind: Some(kind),
            directory,
        });
    }

    /// Opens the right-click context menu on blank space (workspace root).
    pub(crate) fn open_root_context_menu(&mut self, point: PointerPress) {
        self.selected = None;
        self.selected_kind = None;
        self.workspace_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            point,
            entry: None,
            entry_kind: None,
            directory: None,
        });
    }

    /// Closes any open context or toolbar menu.
    pub(crate) fn close_menus(&mut self) {
        self.context_menu = None;
        self.workspace_menu_open = false;
    }

    /// Closes any active modal dialog without mutating the filesystem.
    pub(crate) fn close_dialog(&mut self) {
        self.dialog = None;
        self.dialog_input = TextEdit::new("");
    }

    /// Handles a tree keyboard event (`Up`/`Down`/`Left`/`Right`/`Home`/`End`/
    /// `Enter`/`F2`/`Delete`/`Mod+Backspace`/`Escape`).
    ///
    /// Returns `(consumed, actions, scroll_to_row_key)`.
    pub(crate) fn handle_key(
        &mut self,
        event: &KeyEvent,
        gesture: FileOpenGesture,
        session: &WorkspaceSession,
    ) -> (bool, Vec<FilesAction>, Option<String>) {
        if self.dialog.is_some() {
            return (false, Vec::new(), None);
        }
        let plain = event.mods == Mods::default();
        let mod_backspace = event.key == Key::Backspace
            && (event.mods.cmd || event.mods.ctrl)
            && !event.mods.alt
            && !event.mods.shift;

        match &event.key {
            Key::Up if plain => self.step_nav(
                nav_up(self.tree.rows(), self.selected_index()),
                true,
                gesture,
                session,
            ),
            Key::Down if plain => self.step_nav(
                nav_down(self.tree.rows(), self.selected_index()),
                true,
                gesture,
                session,
            ),
            Key::Left if plain => self.step_nav(
                nav_left(self.tree.rows(), self.selected_index()),
                false,
                gesture,
                session,
            ),
            Key::Right if plain => self.step_nav(
                nav_right(self.tree.rows(), self.selected_index()),
                false,
                gesture,
                session,
            ),
            Key::Home if plain => self.step_nav(nav_home(self.tree.rows()), true, gesture, session),
            Key::End if plain => self.step_nav(nav_end(self.tree.rows()), true, gesture, session),
            Key::Enter if plain => {
                if let Some(path) = self.selected_visible_path() {
                    let action = self.activate_row(&path, session);
                    (true, action.into_iter().collect(), None)
                } else {
                    (false, Vec::new(), None)
                }
            }
            Key::Function(2) if plain => {
                if self.selected.is_some() || self.active.is_some() {
                    self.start_rename_selected();
                    (true, Vec::new(), None)
                } else {
                    (false, Vec::new(), None)
                }
            }
            Key::Delete | Key::Backspace
                if (event.key == Key::Delete && plain) || mod_backspace =>
            {
                if let Some(path) = self.selected_visible_path() {
                    self.start_delete(path);
                    (true, Vec::new(), None)
                } else {
                    (false, Vec::new(), None)
                }
            }
            Key::Escape if plain => {
                if self.context_menu.is_some() || self.workspace_menu_open {
                    self.close_menus();
                    (true, Vec::new(), None)
                } else {
                    (false, Vec::new(), None)
                }
            }
            _ => (false, Vec::new(), None),
        }
    }

    fn step_nav(
        &mut self,
        step: Nav,
        preview: bool,
        gesture: FileOpenGesture,
        session: &WorkspaceSession,
    ) -> (bool, Vec<FilesAction>, Option<String>) {
        self.close_menus();
        match step {
            Nav::Select(index) => {
                let Some(row) = self.tree.rows().get(index).cloned() else {
                    return (false, Vec::new(), None);
                };
                self.select_path(&row.entry.path);
                let mut actions = Vec::new();
                if preview
                    && gesture == FileOpenGesture::Preview
                    && row.entry.kind != EntryKind::Directory
                {
                    actions.push(FilesAction::PreviewFile(row.entry.path.as_str().to_owned()));
                }
                (true, actions, Some(row.row_key))
            }
            Nav::Toggle(index) => {
                let Some(path) = self.tree.rows().get(index).map(|r| r.entry.path.clone()) else {
                    return (false, Vec::new(), None);
                };
                self.tree.toggle(&path, session);
                self.rebuild_row_hidden(session);
                (true, Vec::new(), None)
            }
            Nav::Stay => (true, Vec::new(), None),
        }
    }

    fn select_or_open(
        &mut self,
        path: &WorkspacePath,
        open_file: Option<fn(String) -> FilesAction>,
        browse_folder: bool,
        session: &WorkspaceSession,
    ) -> Option<FilesAction> {
        let row = self
            .tree
            .rows()
            .iter()
            .find(|r| &r.entry.path == path)?
            .clone();
        self.selected = Some(row.entry.path.clone());
        self.selected_kind = Some(row.entry.kind);
        self.close_menus();
        match row.entry.kind {
            EntryKind::Directory if browse_folder => {
                self.tree.toggle(&row.entry.path, session);
                self.rebuild_row_hidden(session);
                None
            }
            EntryKind::Markdown | EntryKind::Pdf | EntryKind::Other => {
                open_file.map(|make| make(row.entry.path.as_str().to_owned()))
            }
            EntryKind::Directory => None,
        }
    }
}

// ── state.rs ─────────────────────────────────────────────────────────────────
// `FilesPanel` construction, mode/folder synchronization, dirty/site-mark caches, and accessors.

impl FilesPanel {
    /// Creates the Files panel and loads the workspace root and site marks.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn new(session: &WorkspaceSession, site_publishing_enabled: bool) -> Self {
        Self::new_with_gitignore(session, site_publishing_enabled, false)
    }

    /// Creates the Files panel with an explicit initial `.gitignore` display mode,
    /// avoiding a duplicate startup directory scan when restoring persisted sessions.
    #[must_use]
    pub(crate) fn new_with_gitignore(
        session: &WorkspaceSession,
        site_publishing_enabled: bool,
        show_gitignored: bool,
    ) -> Self {
        let mut tree = FilesTree::new();
        tree.show_gitignored = show_gitignored;
        tree.refresh(session);
        let site = if site_publishing_enabled {
            SiteMarks::load(session)
        } else {
            SiteMarks::default()
        };
        let mut panel = Self {
            tree,
            workspace_label: workspace_name(session.root()),
            active: None,
            selected: None,
            selected_kind: None,
            dirty_paths: HashSet::new(),
            site,
            site_enabled: site_publishing_enabled,
            row_hidden: HashMap::new(),
            context_menu: None,
            workspace_menu_open: false,
            dialog: None,
            dialog_input: TextEdit::new(""),
            drag_destination: None,
            hover_expand: None,
            note_titles: NoteTitleCache::new(),
            waker: None,
            quick_access_collapsed: false,
        };
        panel.sync_open_documents(session);
        panel.refresh_note_titles(session);
        panel.rebuild_row_hidden(session);
        panel
    }

    /// Installs the Rune [`rune::Waker`] so off-thread Markdown title probes wake `poll_all`.
    pub(crate) fn install_waker(&mut self, waker: rune::Waker) {
        self.waker = Some(waker);
    }

    /// Drains any completed off-thread Markdown note-title batch, returning `true` when changed.
    pub(crate) fn poll_note_titles(&mut self) -> bool {
        self.note_titles.poll()
    }

    /// Whether off-thread Markdown note-title probing has completed and drained.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn is_note_titles_settled(&self) -> bool {
        self.note_titles.is_settled()
    }

    /// Cached extracted H1/frontmatter title for a workspace-relative Markdown path.
    #[must_use]
    pub(crate) fn cached_note_title(&self, rel: &str) -> Option<&str> {
        self.note_titles.get(rel)
    }

    /// Target directory acted on by the sidebar's visible `[Gallery]` button (#543).
    #[must_use]
    pub(crate) fn target_gallery_dir(&self) -> Option<WorkspacePath> {
        match self.selected_kind {
            Some(EntryKind::Directory) => self.selected.clone(),
            _ => self.selected.as_ref().and_then(WorkspacePath::parent),
        }
    }

    /// Synchronizes the sidebar selection to `folder` after explicit main-pane
    /// folder navigation, expanding only ancestors without collapsing unrelated branches (#544).
    pub(crate) fn sync_active_folder(
        &mut self,
        folder: Option<&WorkspacePath>,
        session: &WorkspaceSession,
    ) {
        if let Some(dir) = folder {
            let _ = self.tree.reveal_path(dir, session);
            self.selected = Some(dir.clone());
            self.selected_kind = Some(EntryKind::Directory);
            self.refresh_note_titles(session);
            self.rebuild_row_hidden(session);
        } else {
            self.selected = None;
            self.selected_kind = None;
        }
    }

    /// Toggles whether the ★ Starred & Recent quick-access strip is collapsed.
    pub(crate) fn toggle_quick_access(&mut self) {
        self.quick_access_collapsed = !self.quick_access_collapsed;
    }

    fn refresh_note_titles(&mut self, session: &WorkspaceSession) {
        let entries: Vec<_> = self.tree.rows().iter().map(|r| r.entry.clone()).collect();
        self.note_titles
            .refresh_visible(&entries, session, self.waker.as_ref());
    }

    /// Underlying lazy flattened tree model.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn tree(&self) -> &FilesTree {
        &self.tree
    }

    /// Visible flattened tree rows.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn rows(&self) -> &[FilesTreeRow] {
        self.tree.rows()
    }

    /// Whether `dir` is currently expanded.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn is_expanded(&self, dir: &WorkspacePath) -> bool {
        self.tree.is_expanded(dir)
    }

    /// Whether `.gitignore`-matched entries are shown in the interactive tree.
    #[must_use]
    pub(crate) fn show_gitignored(&self) -> bool {
        self.tree.show_gitignored()
    }

    /// Currently selected workspace entry, if any.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn selected_path(&self) -> Option<&WorkspacePath> {
        self.selected.as_ref()
    }

    /// Active document path highlighted in the tree, if any.
    #[must_use]
    pub(crate) fn active_path(&self) -> Option<&WorkspacePath> {
        self.active.as_ref()
    }

    /// Active modal dialog, if open.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn dialog(&self) -> Option<&FilesDialog> {
        self.dialog.as_ref()
    }

    /// Current modal dialog input text (Create/Rename name or Move filter).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn dialog_input_text(&self) -> &str {
        &self.dialog_input.text
    }

    /// Active context menu target, if open.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn context_menu(&self) -> Option<&ContextMenuState> {
        self.context_menu.as_ref()
    }

    /// Banner text shown while `.pica-site.toml` fails to parse or cannot be read.
    #[must_use]
    pub(crate) fn site_config_error(&self) -> Option<String> {
        if !self.site_enabled {
            return None;
        }
        let message = self.site.error.clone()?;
        Some(tr_fmt!("site_visibility.config_error", message => message))
    }

    /// Website-hidden reason cached for `path`, if hidden.
    #[must_use]
    pub(crate) fn site_reason(&self, path: &WorkspacePath) -> Option<&SiteReason> {
        self.row_hidden.get(path)
    }

    /// Whether a Files modal dialog (New File, New Folder, Rename, Delete) is open.
    #[must_use]
    pub(crate) fn has_active_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    /// Syncs dirty flags and website-visibility marks against `session` and
    /// plugin activation state.
    pub(crate) fn sync_from_session(
        &mut self,
        session: &WorkspaceSession,
        site_publishing_enabled: bool,
    ) {
        let plugin_changed = self.site_enabled != site_publishing_enabled;
        self.site_enabled = site_publishing_enabled;
        if plugin_changed {
            self.reload_site_marks(session);
        }
        self.sync_open_documents(session);
        self.rebuild_row_hidden(session);
    }

    /// Highlights the active workspace file and selects it for `F2` rename.
    pub(crate) fn set_active(&mut self, path: Option<WorkspacePath>) {
        if let Some(p) = path.as_ref() {
            self.select_path(p);
        }
        self.active = path;
    }

    /// Highlights the active workspace file and selects it for `F2` rename.
    pub(crate) fn set_active_in_session(
        &mut self,
        path: Option<WorkspacePath>,
        session: &WorkspaceSession,
    ) {
        self.set_active(path);
        self.rebuild_row_hidden(session);
    }

    /// Follows the active file: expands collapsed ancestors, selects it, and
    /// returns its visible row index so the host can scroll it into view.
    pub(crate) fn follow_active(
        &mut self,
        path: Option<&WorkspacePath>,
        session: &WorkspaceSession,
    ) -> Option<usize> {
        let path = path?;
        let index = self.tree.reveal_path(path, session)?;
        self.active = Some(path.clone());
        self.selected_kind = self.tree.rows().get(index).map(|row| row.entry.kind);
        self.selected = Some(path.clone());
        self.refresh_note_titles(session);
        self.rebuild_row_hidden(session);
        Some(index)
    }

    /// Restores the `.gitignore` display preference without emitting an action.
    pub(crate) fn restore_gitignore_visibility(
        &mut self,
        show: bool,
        session: &WorkspaceSession,
    ) -> bool {
        let changed = self.tree.set_show_gitignored(show, session);
        if changed {
            self.refresh_note_titles(session);
            self.rebuild_row_hidden(session);
        }
        changed
    }

    /// Toggles `.gitignore` entry visibility and returns the persistence action.
    pub(crate) fn toggle_gitignore_visibility(
        &mut self,
        session: &WorkspaceSession,
    ) -> Option<FilesAction> {
        let next = !self.tree.show_gitignored();
        if self.tree.set_show_gitignored(next, session) {
            self.refresh_note_titles(session);
            self.rebuild_row_hidden(session);
            Some(FilesAction::GitIgnoreVisibilityChanged(next))
        } else {
            None
        }
    }

    /// Collapses every directory in the tree.
    pub(crate) fn collapse_all(&mut self, session: &WorkspaceSession) {
        self.tree.collapse_all(session);
        self.rebuild_row_hidden(session);
    }

    /// Re-reads the workspace tree, open dirty flags, and `.pica-site.toml`.
    pub(crate) fn refresh(&mut self, session: &WorkspaceSession) {
        self.workspace_label = workspace_name(session.root());
        self.tree.refresh(session);
        self.note_titles.mark_all_stale();
        self.refresh_note_titles(session);
        if self.site_enabled {
            self.reload_site_marks(session);
        }
        self.sync_open_documents(session);
        self.rebuild_row_hidden(session);
    }

    /// Applies an incremental watcher batch to the tree and site marks.
    pub(crate) fn refresh_changes(&mut self, changes: &FileChanges, session: &WorkspaceSession) {
        self.tree.apply_changes(changes, session);
        self.note_titles.mark_changes_stale(changes);
        self.refresh_note_titles(session);
        if self.site_enabled {
            self.refresh_site_marks_for_changes(changes, session);
        }
        self.sync_open_documents(session);
        self.rebuild_row_hidden(session);
    }

    pub(in crate::files_panel) fn select_path(&mut self, path: &WorkspacePath) {
        self.selected_kind = self.kind_of(path);
        self.selected = Some(path.clone());
    }

    fn kind_of(&self, path: &WorkspacePath) -> Option<EntryKind> {
        self.tree
            .rows()
            .iter()
            .find(|row| &row.entry.path == path)
            .map(|row| row.entry.kind)
    }

    fn selected_index(&self) -> Option<usize> {
        self.selected.as_ref().and_then(|s| self.tree.row_index(s))
    }

    fn selected_visible_path(&self) -> Option<WorkspacePath> {
        let index = self.selected_index()?;
        self.tree.rows().get(index).map(|r| r.entry.path.clone())
    }

    fn set_dialog_error(&mut self, error: Option<String>) {
        match self.dialog.as_mut() {
            Some(FilesDialog::Create(s)) => s.error = error,
            Some(FilesDialog::Rename(s)) => s.error = error,
            Some(FilesDialog::MoveToFolder(s)) => s.error = error,
            _ => {}
        }
    }

    fn reload_site_marks(&mut self, session: &WorkspaceSession) {
        self.site = if self.site_enabled {
            SiteMarks::load(session)
        } else {
            SiteMarks::default()
        };
    }

    pub(in crate::files_panel) fn refresh_site_marks_for_changes(
        &mut self,
        changes: &FileChanges,
        session: &WorkspaceSession,
    ) {
        match changes {
            FileChanges::None => {}
            FileChanges::Rescan => self.reload_site_marks(session),
            FileChanges::Paths(paths) => {
                if paths
                    .iter()
                    .any(|p| p.as_str() == pica_workspace::SITE_CONFIG_FILE)
                {
                    self.site.reload_config(session);
                }
                self.site.front_matter.retain(|cached, _| {
                    !paths.iter().any(|p| {
                        cached == p
                            || cached
                                .as_str()
                                .strip_prefix(p.as_str())
                                .is_some_and(|rest| rest.starts_with('/'))
                    })
                });
            }
        }
    }

    pub(crate) fn sync_open_documents(&mut self, session: &WorkspaceSession) {
        self.dirty_paths.clear();
        for (id, path) in session.open_documents() {
            if session.document(id).is_some_and(|doc| doc.is_dirty()) {
                self.dirty_paths.insert(path.clone());
            }
        }
    }

    pub(in crate::files_panel) fn compute_site_reason(
        &mut self,
        session: &WorkspaceSession,
        path: &WorkspacePath,
        kind: EntryKind,
    ) -> Option<SiteReason> {
        if !self.site_enabled {
            return None;
        }
        let front_matter = if kind == EntryKind::Markdown {
            session
                .open_documents()
                .find(|(_, p)| *p == path)
                .and_then(|(id, _)| session.document(id))
                .map(|doc| page_hidden_by_front_matter(doc.syntax(), doc.text()))
                .unwrap_or_else(|| {
                    *self
                        .site
                        .front_matter
                        .entry(path.clone())
                        .or_insert_with(|| session.front_matter_hides(path))
                })
        } else {
            false
        };
        SiteReason::of(&self.site.list, path.as_str(), front_matter)
    }

    fn rebuild_row_hidden(&mut self, session: &WorkspaceSession) {
        self.row_hidden.clear();
        if !self.site_enabled {
            return;
        }
        let open_fm: HashMap<WorkspacePath, bool> = session
            .open_documents()
            .filter_map(|(id, path)| {
                let doc = session.document(id)?;
                Some((
                    path.clone(),
                    page_hidden_by_front_matter(doc.syntax(), doc.text()),
                ))
            })
            .collect();
        let entries: Vec<(WorkspacePath, EntryKind)> = self
            .tree
            .rows()
            .iter()
            .map(|r| (r.entry.path.clone(), r.entry.kind))
            .collect();
        for (path, kind) in entries {
            let front_matter = if kind == EntryKind::Markdown {
                open_fm.get(&path).copied().unwrap_or_else(|| {
                    *self
                        .site
                        .front_matter
                        .entry(path.clone())
                        .or_insert_with(|| session.front_matter_hides(&path))
                })
            } else {
                false
            };
            if let Some(reason) = SiteReason::of(&self.site.list, path.as_str(), front_matter) {
                self.row_hidden.insert(path, reason);
            }
        }
    }
}

pub(in crate::files_panel) fn format_workspace_error(
    error: &pica_workspace::WorkspaceError,
) -> String {
    use pica_workspace::WorkspaceError;
    let name = |path: &std::path::Path| {
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
    };
    match error {
        WorkspaceError::AlreadyExists { path } => {
            crate::i18n::tr_fmt!("files.err_name_taken",name=>name(path))
        }
        WorkspaceError::NotFound { path } => {
            crate::i18n::tr_fmt!("files.err_missing",name=>name(path))
        }
        WorkspaceError::ReadOnly { .. } => crate::i18n::tr("files.err_read_only"),
        WorkspaceError::DocumentOpen { .. } => crate::i18n::tr("files.err_document_open"),
        other => other.to_string(),
    }
}
