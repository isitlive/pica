//! Per-window background task lifecycle state machine and formatting helpers.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use pica_workbench::tasks::{
    Completion, Phase, Progress as CoreProgress, Registry, Scope, Task, TaskActor, TaskId,
    TaskKind, TaskToken,
};
use rune::{Color, Icon};
use rune_kit::glyphs;

use super::{
    ICON_BOT, ICON_CLOUD_SYNC, ICON_EXTERNAL_LINK, ICON_PENCIL, ResultAction, TaskActionPayload,
};
use crate::i18n::{tr, tr_fmt};
use crate::theme::WorkbenchTheme;

/// Task progress snapshot parameterized with [`ResultAction`] and stage status text.
pub(crate) type TaskProgress = CoreProgress<ResultAction, String>;
/// Active or historical task record stored inside [`TaskCenterHost`].
pub(crate) type TaskEntry = Task<ResultAction, String>;
/// Shared workbench task registry wrapped by [`TaskCenterHost`].
pub(crate) type TaskRegistry = Registry<ResultAction, String>;

/// Per-window background task store wrapping [`pica_workbench::tasks::Registry`].
///
/// Popover visibility is owned solely by [`crate::workbench_host::ActivePopover::ActivityCenter`].
/// Opening or closing the Activity Center clears unread badges without deleting
/// completed history until the user explicitly dismisses a row or clears all.
pub(crate) struct TaskCenterHost {
    registry: TaskRegistry,
    cancellations: BTreeMap<u64, Box<dyn FnOnce()>>,
    results: BTreeMap<u64, Vec<TaskActionPayload>>,
    attention: bool,
    /// Completed task IDs not yet seen by the user.
    unread: BTreeSet<u64>,
    expanded: BTreeSet<u64>,
}

impl Default for TaskCenterHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TaskCenterHost {
    fn drop(&mut self) {
        for (_, cancel) in std::mem::take(&mut self.cancellations) {
            cancel();
        }
    }
}

impl TaskCenterHost {
    /// Creates an empty task store.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            registry: Registry::default(),
            cancellations: BTreeMap::new(),
            results: BTreeMap::new(),
            attention: false,
            unread: BTreeSet::new(),
            expanded: BTreeSet::new(),
        }
    }

    /// Registers a queued task with the default actor for `kind` and returns its generation-0 [`TaskToken`].
    pub(crate) fn begin(
        &mut self,
        kind: TaskKind,
        scope: Scope,
        title: impl Into<String>,
    ) -> TaskToken {
        self.registry.begin(kind, scope, title.into())
    }

    /// Registers a queued task with an explicit [`TaskActor`] and returns its generation-0 [`TaskToken`].
    pub(crate) fn begin_with_actor(
        &mut self,
        kind: TaskKind,
        scope: Scope,
        actor: TaskActor,
        title: impl Into<String>,
    ) -> TaskToken {
        self.registry
            .begin_with_actor(kind, scope, actor, title.into())
    }

    /// Advances `token` to a new [`Phase`] and replaces its cancellation hook.
    pub(crate) fn enter(
        &mut self,
        token: TaskToken,
        phase: Phase,
        progress: TaskProgress,
        cancel: Option<Box<dyn FnOnce()>>,
    ) -> Option<TaskToken> {
        let next = self
            .registry
            .enter(token, phase, progress, cancel.is_some())?;
        self.cancellations.remove(&next.id.0);
        if let Some(cb) = cancel {
            self.cancellations.insert(next.id.0, cb);
        }
        Some(next)
    }

    /// Updates progress for a running task; returns `true` when stored progress changed.
    pub(crate) fn report(&mut self, token: TaskToken, progress: TaskProgress) -> bool {
        self.registry.report(token, progress)
    }

    /// Moves `token` into bounded completion history and marks it unread.
    pub(crate) fn finish(
        &mut self,
        token: TaskToken,
        outcome: Completion,
        message: impl Into<String>,
        warnings: Vec<String>,
        actions: impl IntoIterator<Item = TaskActionPayload>,
    ) -> bool {
        if !self
            .registry
            .finish(token, outcome, message.into(), warnings)
        {
            return false;
        }
        self.cancellations.remove(&token.id.0);
        let notable = self.registry.history().front().is_some_and(|done| {
            outcome == Completion::Failed
                || matches!(
                    done.kind,
                    TaskKind::Export
                        | TaskKind::SiteExport
                        | TaskKind::Publish
                        | TaskKind::Import
                        | TaskKind::Sync
                        | TaskKind::Agent
                )
        });
        self.unread.insert(token.id.0);
        if notable {
            self.attention = true;
        }
        let actions: Vec<_> = actions.into_iter().collect();
        if !actions.is_empty() {
            self.results.insert(token.id.0, actions);
        }
        self.prune_auxiliary_maps();
        true
    }

    fn prune_auxiliary_maps(&mut self) {
        self.results
            .retain(|id, _| self.registry.history().iter().any(|t| t.token.id.0 == *id));
        self.unread
            .retain(|id| self.registry.history().iter().any(|t| t.token.id.0 == *id));
        self.expanded.retain(|id| {
            self.registry.active().iter().any(|t| t.token.id.0 == *id)
                || self.registry.history().iter().any(|t| t.token.id.0 == *id)
        });
        if self.unread.is_empty() {
            self.attention = false;
        }
    }

    /// Returns the [`TaskKind`] of an active task, if still running.
    #[must_use]
    pub(crate) fn active_kind(&self, id: TaskId) -> Option<TaskKind> {
        self.registry
            .active()
            .iter()
            .find(|t| t.token.id == id)
            .map(|t| t.kind)
    }

    /// Requests cancellation of the active task identified by `id` and runs its callback once.
    pub(crate) fn cancel(&mut self, id: TaskId) -> bool {
        let Some(token) = self
            .registry
            .active()
            .iter()
            .find(|t| t.token.id == id)
            .map(|t| t.token)
        else {
            return false;
        };
        self.cancel_token(token)
    }

    /// Requests cancellation of the exact active task generation `token`.
    pub(crate) fn cancel_token(&mut self, token: TaskToken) -> bool {
        if !self.registry.request_cancel(token) {
            return false;
        }
        if let Some(cancel) = self.cancellations.remove(&token.id.0) {
            cancel();
        }
        true
    }

    /// Cancels or retires all active tasks owned by the disabled plugin `plugin_id`.
    pub(crate) fn retire_plugin(&mut self, plugin_id: &'static str) -> usize {
        self.retire_matching(Scope::Plugin(plugin_id), None)
    }

    fn retire_matching(&mut self, scope: Scope, kind: Option<TaskKind>) -> usize {
        let matching: Vec<_> = self
            .registry
            .active()
            .iter()
            .filter(|t| t.scope == scope && kind.is_none_or(|k| t.kind == k))
            .map(|t| (t.token, t.phase, t.cancellable))
            .collect();
        let mut affected = 0;
        for (token, phase, cancellable) in matching {
            let changed = if phase == Phase::WaitingForConfirmation
                || (phase == Phase::Queued && !cancellable)
            {
                self.finish(token, Completion::Cancelled, String::new(), Vec::new(), [])
            } else {
                self.cancel_token(token)
            };
            if changed {
                affected += 1;
            }
        }
        affected
    }

    /// Active tasks in creation order.
    #[must_use]
    pub(crate) fn active(&self) -> &[TaskEntry] {
        self.registry.active()
    }

    /// Completed tasks, newest first, bounded by `pica_workbench::tasks::Registry`.
    #[must_use]
    pub(crate) fn history(&self) -> &VecDeque<TaskEntry> {
        self.registry.history()
    }

    /// Number of currently active tasks.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn active_count(&self) -> usize {
        self.registry.active().len()
    }

    /// Whether the unseen-result attention flag is set.
    #[must_use]
    pub(crate) fn attention(&self) -> bool {
        self.attention
    }

    /// Number of completed tasks that have not yet been viewed by the user.
    #[must_use]
    pub(crate) fn unread_count(&self) -> usize {
        self.unread.len()
    }

    /// Number of active or historical tasks requiring attention (failed,
    /// waiting for confirmation, or finished with warnings).
    #[must_use]
    pub(crate) fn attention_task_count(&self) -> usize {
        self.registry
            .active()
            .iter()
            .chain(self.registry.history().iter())
            .filter(|t| task_needs_attention(t))
            .count()
    }

    /// Whether any retained task has failed.
    #[must_use]
    pub(crate) fn has_failed_task(&self) -> bool {
        self.registry
            .history()
            .iter()
            .any(|t| t.phase == Phase::Finished(Completion::Failed))
    }

    /// Whether completed task `id` has not been marked read yet.
    #[must_use]
    pub(crate) fn is_unread(&self, id: TaskId) -> bool {
        self.unread.contains(&id.0)
    }

    /// Marks all completed tasks as read without erasing completion history.
    pub(crate) fn mark_all_read(&mut self) {
        self.unread.clear();
        self.attention = false;
    }

    /// Dismisses one completed task immediately (active tasks are unaffected).
    pub(crate) fn dismiss_task(&mut self, id: TaskId) -> bool {
        if !self.registry.dismiss(id) {
            return false;
        }
        self.prune_auxiliary_maps();
        true
    }

    /// Clears all completed tasks immediately (active tasks remain running).
    pub(crate) fn clear_completed(&mut self) -> usize {
        let removed = self.registry.clear_history();
        self.unread.clear();
        self.attention = false;
        self.prune_auxiliary_maps();
        removed
    }

    /// Whether details for `id` are currently expanded.
    #[must_use]
    pub(crate) fn is_expanded(&self, id: TaskId) -> bool {
        self.expanded.contains(&id.0)
    }

    /// Toggles expanded error/warning details for `id`.
    pub(crate) fn toggle_expanded(&mut self, id: TaskId) -> bool {
        if self.expanded.remove(&id.0) {
            false
        } else {
            self.expanded.insert(id.0);
            true
        }
    }

    /// Follow-up actions attached to finished task `id`.
    #[must_use]
    pub(crate) fn actions_for(&self, id: TaskId) -> &[TaskActionPayload] {
        self.results.get(&id.0).map_or(&[], Vec::as_slice)
    }

    /// Formats the complete diagnostic payload copied by `"Copy details"`.
    #[must_use]
    pub(crate) fn details_clipboard_text(task: &TaskEntry) -> String {
        let mut lines = Vec::new();
        if let CoreProgress::Stage {
            label,
            step,
            total,
            status,
        } = &task.progress
        {
            lines.push(format_stage(label, *step, *total));
            if !status.is_empty() {
                lines.push(status.clone());
            }
        }
        lines.extend(
            std::iter::once(&task.message)
                .chain(&task.warnings)
                .filter(|line| !line.is_empty())
                .cloned(),
        );
        lines.join("\n")
    }
}

/// Whether `task` belongs in the "Needs attention" section of the Activity Center.
#[must_use]
pub(super) fn task_needs_attention(task: &TaskEntry) -> bool {
    task.phase == Phase::Finished(Completion::Failed)
        || task.phase == Phase::WaitingForConfirmation
        || (matches!(task.phase, Phase::Finished(_)) && !task.warnings.is_empty())
}

/// Formats the concise localized actor/origin label for a task.
pub(crate) fn task_actor_label(actor: &TaskActor) -> String {
    match actor {
        TaskActor::Core => tr("tasks.actor_core"),
        TaskActor::Formatter => tr("tasks.actor_formatter"),
        TaskActor::Exporter => tr("tasks.actor_exporter"),
        TaskActor::Publisher => tr("tasks.actor_publisher"),
        TaskActor::Backup => tr("tasks.actor_backup"),
        TaskActor::Media => tr("tasks.actor_media"),
        TaskActor::Feishu => tr("tasks.actor_feishu"),
        TaskActor::Agent(Some(name)) if !name.trim().is_empty() => {
            let normalized =
                pica_workbench::review_engine::AgentAttribution::from_client(name).display_name;
            let short: String = normalized.chars().take(20).collect();
            format!("{} · {short}", tr("tasks.actor_agent"))
        }
        TaskActor::Agent(_) => tr("tasks.actor_agent"),
    }
}

pub(super) fn task_phase_style(phase: Phase, theme: WorkbenchTheme) -> (&'static str, Color) {
    match phase {
        Phase::Queued => ("tasks.queued", theme.muted),
        Phase::Running => ("tasks.running", theme.accent),
        Phase::WaitingForConfirmation => ("tasks.waiting", theme.warning),
        Phase::Cancelling => ("tasks.cancelling", theme.warning),
        Phase::Finished(Completion::Succeeded) => ("tasks.succeeded", theme.saved),
        Phase::Finished(Completion::Failed) => ("tasks.failed", theme.error),
        Phase::Finished(Completion::Cancelled) => ("tasks.cancelled", theme.muted),
    }
}

pub(super) fn task_kind_icon(kind: TaskKind, scope: Scope) -> &'static Icon {
    match (kind, scope) {
        (TaskKind::Export, Scope::Workspace | Scope::Plugin(_))
        | (TaskKind::SiteExport | TaskKind::Index, _) => &glyphs::FOLDER_OPEN,
        (TaskKind::Export, Scope::Document(_)) | (TaskKind::Open | TaskKind::Save, _) => {
            &glyphs::FILE_TEXT
        }
        (TaskKind::Format, _) => &ICON_PENCIL,
        (TaskKind::Agent, _) => &ICON_BOT,
        (TaskKind::Publish, _) => &ICON_EXTERNAL_LINK,
        (TaskKind::Import, _) => &glyphs::PLUS,
        (TaskKind::Search, _) => &glyphs::SEARCH,
        (TaskKind::Check, _) => &glyphs::WARNING,
        (TaskKind::Sync, _) => &ICON_CLOUD_SYNC,
    }
}

pub(crate) fn task_activity_summary(task: &TaskEntry) -> String {
    if task.phase != Phase::Running {
        return tr(match task.phase {
            Phase::Queued => "tasks.queued",
            Phase::Running => "tasks.running",
            Phase::WaitingForConfirmation => "tasks.waiting",
            Phase::Cancelling => "tasks.cancelling",
            Phase::Finished(Completion::Succeeded) => "tasks.succeeded",
            Phase::Finished(Completion::Failed) => "tasks.failed",
            Phase::Finished(Completion::Cancelled) => "tasks.cancelled",
        });
    }
    match &task.progress {
        CoreProgress::Label(key) => tr(key),
        CoreProgress::Operation(action) => action.label(),
        CoreProgress::Count { label, done, total } => format_count(label, *done, *total),
        CoreProgress::Stage {
            label, step, total, ..
        } => format_stage(label, *step, *total),
        CoreProgress::Import {
            file,
            files_done,
            files_total,
            bytes_done,
            bytes_total,
        } => {
            let file_str = format_import_file(*files_done, *files_total, file);
            import_percent(*bytes_done, *bytes_total).map_or_else(
                || file_str.clone(),
                |percent| {
                    tr_fmt!("tasks.status_progress", file => file_str.clone(), percent => percent)
                },
            )
        }
        CoreProgress::Indeterminate => tr("tasks.running"),
    }
}

pub(super) fn format_count(label: &str, done: usize, total: usize) -> String {
    let translated = tr(label);
    tr_fmt!("tasks.stage", name => translated.clone(), step => done, total => total)
}

pub(super) fn format_stage(label: &str, step: u8, total: u8) -> String {
    tr_fmt!("tasks.stage", name => tr(label), step => step, total => total)
}

pub(super) fn format_import_file(done: usize, total: usize, file: &str) -> String {
    if total == 0 {
        return file.to_owned();
    }
    tr_fmt!("tasks.import_file", file => file, index => done.saturating_add(1).min(total), total => total)
}

pub(super) fn import_percent(done: u64, total: u64) -> Option<u8> {
    (u128::from(done.min(total)) * 100)
        .checked_div(u128::from(total))
        .and_then(|percent| u8::try_from(percent).ok())
}
