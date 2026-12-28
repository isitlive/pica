//! Unified Published Artifact (`#425`) revision history and virtual diff state
//! folded directly inside the `LocalHistory` modal.

use std::path::PathBuf;

use pica_workbench::review_engine::{
    ArtifactHistoryService, ArtifactHistoryView, ArtifactRestorePlan, ArtifactSummary,
};
use rune::Waker;

use crate::async_slot::{TaskSlot, WakerSlot};
use crate::diff_ui::{DiffLayoutMode, VirtualDiffFile, VirtualDiffState};
use crate::i18n::tr_fmt;

/// Element key for the Published Artifacts pane inside `LocalHistory`.
pub(crate) const ARTIFACT_PAGE_KEY: &str = "artifact-history-page";
/// Element key for the Published Artifacts list rail.
pub(crate) const ARTIFACT_LIST_KEY: &str = "artifact-history-list";
/// Element key for the virtual diff viewport inside Published Artifacts.
pub(crate) const ARTIFACT_DIFF_KEY: &str = "artifact-history-diff";

/// Filter tabs inside the unified `LocalHistory` modal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum HistorySourceTab {
    #[default]
    All,
    Local,
    Published,
}

/// Comparison target for the selected published artifact revision diff.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ArtifactDiffCompareTarget {
    #[default]
    PreviousRevision,
    LiveFile,
}

/// Interactive UI commands dispatched for published artifacts inside `LocalHistory`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArtifactCommand {
    SelectArtifact(String),
    SelectRevision(u32),
    SetCompareTarget(ArtifactDiffCompareTarget),
    SetDiffMode(DiffLayoutMode),
    ToggleDiffWrap,
    RestoreSelected,
}

/// Host effects emitted when restoring or inspecting a published artifact revision.
#[derive(Clone, Debug)]
pub(crate) enum ArtifactAction {
    /// Selected revision prepared without touching disk; host commits
    /// `plan.restored_content` through a `Mod+Z`-undoable `DocumentSession`
    /// transaction and then calls [`ArtifactHistoryHost::record_restored_after_commit`].
    RestoreOpen {
        plan: Box<ArtifactRestorePlan>,
    },
    /// Closed target file restored to disk and recorded in the ledger.
    Restored,
    Notice(String),
}

struct ArtifactLoadOutput {
    summaries: Vec<ArtifactSummary>,
    history: Option<ArtifactHistoryView>,
    selected_id: Option<String>,
    selected_version: Option<u32>,
    compare_target: ArtifactDiffCompareTarget,
    diff_file: Option<VirtualDiffFile>,
    selected_content: Option<String>,
    error: Option<String>,
}

/// Stateful host for `#425` published artifact revisions owned by `WindowSubsystems`.
pub(crate) struct ArtifactHistoryHost {
    workspace_root: PathBuf,
    prefer_sync: bool,
    visible: bool,
    pub(crate) summaries: Vec<ArtifactSummary>,
    pub(crate) history: Option<ArtifactHistoryView>,
    pub(crate) selected_id: Option<String>,
    pub(crate) selected_version: Option<u32>,
    pub(crate) compare_target: ArtifactDiffCompareTarget,
    selected_content: Option<String>,
    pub(crate) diff: VirtualDiffState,
    pub(crate) error: Option<String>,
    waker: WakerSlot,
    load_slot: TaskSlot<ArtifactLoadOutput>,
}

impl ArtifactHistoryHost {
    #[must_use]
    pub(crate) fn new(workspace_root: PathBuf, prefer_sync: bool) -> Self {
        let waker = WakerSlot::new();
        let load_slot = TaskSlot::with_waker(waker.clone());
        let mut diff = VirtualDiffState::default();
        diff.set_show_file_headers(false);
        Self {
            workspace_root,
            prefer_sync,
            visible: false,
            summaries: Vec::new(),
            history: None,
            selected_id: None,
            selected_version: None,
            compare_target: ArtifactDiffCompareTarget::PreviousRevision,
            selected_content: None,
            diff,
            error: None,
            waker,
            load_slot,
        }
    }

    pub(crate) fn install_waker(&mut self, waker: Waker) {
        self.waker.install(waker);
    }

    #[must_use]
    pub(crate) fn is_loading(&self) -> bool {
        self.load_slot.is_running()
    }

    pub(crate) fn set_visible(&mut self, visible: bool, live_override: Option<String>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.trigger_load(live_override);
        } else {
            self.load_slot.cancel();
            self.diff.set_files(Vec::new());
            self.selected_content = None;
        }
    }

    pub(crate) fn focus_path(&mut self, rel_path: &str, live_override: Option<String>) {
        if let Some(id) = self
            .summaries
            .iter()
            .find(|s| s.path == rel_path)
            .map(|s| s.id.clone())
        {
            self.selected_id = Some(id);
            self.selected_version = None;
        }
        self.trigger_load(live_override);
    }

    #[must_use]
    pub(crate) fn selected_target_path(&self) -> Option<&str> {
        self.history
            .as_ref()
            .map(|h| h.record.path.as_str())
            .or_else(|| {
                let id = self.selected_id.as_deref()?;
                self.summaries
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.path.as_str())
            })
    }

    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = self.diff.poll_background();
        if let Some(output) = self.load_slot.poll() {
            self.apply_load_output(output);
            changed = true;
        }
        changed
    }

    pub(crate) fn handle_command(
        &mut self,
        command: ArtifactCommand,
        live_override: Option<String>,
        target_is_open: bool,
    ) -> Vec<ArtifactAction> {
        match command {
            ArtifactCommand::SelectArtifact(id) => {
                if self.selected_id.as_deref() != Some(id.as_str()) {
                    self.selected_id = Some(id);
                    self.selected_version = None;
                    self.trigger_load(live_override);
                }
            }
            ArtifactCommand::SelectRevision(ver) => {
                if self.selected_version != Some(ver) {
                    self.selected_version = Some(ver);
                    self.trigger_load(live_override);
                }
            }
            ArtifactCommand::SetCompareTarget(target) => {
                if self.compare_target != target {
                    self.compare_target = target;
                    self.trigger_load(live_override);
                }
            }
            ArtifactCommand::SetDiffMode(mode) => self.diff.set_mode(mode),
            ArtifactCommand::ToggleDiffWrap => self.diff.toggle_wrap(),
            ArtifactCommand::RestoreSelected => {
                return self.restore_selected(live_override, target_is_open);
            }
        }
        Vec::new()
    }

    /// Records a prepared restore plan in the ledger after the host commits
    /// an undoable `DocumentSession` transaction for an open document.
    pub(crate) fn record_restored_after_commit(
        &mut self,
        plan: &ArtifactRestorePlan,
    ) -> Result<u32, String> {
        let service = ArtifactHistoryService::new(&self.workspace_root);
        let record = service
            .record_restored_revision(plan)
            .map_err(|err| err.to_string())?;
        self.selected_version = Some(record.version);
        self.error = None;
        self.trigger_load(Some(plan.restored_content.clone()));
        Ok(record.version)
    }

    /// Restores the selected published revision. When `target_is_open` is `true`,
    /// prepares a verified restore plan without touching disk so the host commits
    /// it through a `Mod+Z`-undoable `DocumentSession` transaction.
    fn restore_selected(
        &mut self,
        live_override: Option<String>,
        target_is_open: bool,
    ) -> Vec<ArtifactAction> {
        let (Some(id), Some(version)) = (self.selected_id.clone(), self.selected_version) else {
            return Vec::new();
        };
        let service = ArtifactHistoryService::new(&self.workspace_root);
        if target_is_open {
            return match service.prepare_restore(&id, version, live_override.as_deref()) {
                Ok(plan) => vec![ArtifactAction::RestoreOpen {
                    plan: Box::new(plan),
                }],
                Err(err) => {
                    let msg = err.to_string();
                    self.error = Some(msg.clone());
                    vec![ArtifactAction::Notice(msg)]
                }
            };
        }
        match service.restore_revision_to_disk(&id, version) {
            Ok(res) => {
                let path = res.plan.target_path.as_str().to_owned();
                let next_version = res.updated_record.version;
                let content = res.plan.restored_content;
                self.selected_version = Some(next_version);
                self.error = None;
                self.trigger_load(Some(content));
                let notice = tr_fmt!(
                    "artifacts.restored_notice",
                    path => path.clone(),
                    from => version,
                    to => next_version
                );
                vec![ArtifactAction::Restored, ArtifactAction::Notice(notice)]
            }
            Err(err) => {
                let msg = err.to_string();
                self.error = Some(msg.clone());
                vec![ArtifactAction::Notice(msg)]
            }
        }
    }

    fn trigger_load(&mut self, live_override: Option<String>) {
        let (root, req_id, req_ver, target) = (
            self.workspace_root.clone(),
            self.selected_id.clone(),
            self.selected_version,
            self.compare_target,
        );
        if self.prefer_sync || cfg!(test) || rune::is_headless() {
            let output = load_artifact_snapshot(root, req_id, req_ver, target, live_override);
            self.apply_load_output(output);
        } else {
            self.load_slot.spawn("pica-artifacts-load", move || {
                load_artifact_snapshot(root, req_id, req_ver, target, live_override)
            });
        }
    }

    fn apply_load_output(&mut self, output: ArtifactLoadOutput) {
        self.summaries = output.summaries;
        self.history = output.history;
        self.selected_id = output.selected_id;
        self.selected_version = output.selected_version;
        self.compare_target = output.compare_target;
        self.selected_content = output.selected_content;
        self.error = output.error;
        self.diff.set_files(output.diff_file.into_iter().collect());
    }
}

fn load_artifact_snapshot(
    workspace_root: PathBuf,
    requested_id: Option<String>,
    requested_version: Option<u32>,
    compare_target: ArtifactDiffCompareTarget,
    live_override: Option<String>,
) -> ArtifactLoadOutput {
    let mut out = ArtifactLoadOutput {
        summaries: Vec::new(),
        history: None,
        selected_id: None,
        selected_version: None,
        compare_target,
        diff_file: None,
        selected_content: None,
        error: None,
    };
    let service = ArtifactHistoryService::new(&workspace_root);
    let summaries = match service.list_artifacts() {
        Ok(list) => list,
        Err(err) => {
            out.error = Some(err.to_string());
            return out;
        }
    };
    let selected_id = requested_id
        .filter(|id| summaries.iter().any(|s| s.id == *id))
        .or_else(|| summaries.first().map(|s| s.id.clone()));
    out.summaries = summaries;
    let Some(id) = selected_id else {
        return out;
    };
    out.selected_id = Some(id.clone());
    let history = match service.inspect_history(&id) {
        Ok(h) => h,
        Err(err) => {
            out.error = Some(err.to_string());
            return out;
        }
    };
    let selected_version = requested_version
        .filter(|v| {
            history
                .revisions_newest_first
                .iter()
                .any(|r| r.version == *v)
        })
        .or_else(|| history.revisions_newest_first.first().map(|r| r.version));
    let Some(version) = selected_version else {
        out.history = Some(history);
        return out;
    };
    out.selected_version = Some(version);
    let selected_content = match service.read_revision(&id, version) {
        Ok(detail) => detail.content,
        Err(err) => {
            out.history = Some(history);
            out.error = Some(err.to_string());
            return out;
        }
    };
    let (before, after) = match compare_target {
        ArtifactDiffCompareTarget::PreviousRevision => {
            let prev = history
                .revisions_newest_first
                .iter()
                .find(|r| r.version < version)
                .and_then(|r| service.read_revision(&id, r.version).ok())
                .map(|d| d.content)
                .unwrap_or_default();
            (prev, selected_content.clone())
        }
        ArtifactDiffCompareTarget::LiveFile => {
            let live = live_override
                .or_else(|| std::fs::read_to_string(workspace_root.join(&history.record.path)).ok())
                .unwrap_or_default();
            (selected_content.clone(), live)
        }
    };
    out.diff_file = (before != after)
        .then(|| VirtualDiffFile::from_texts(history.record.path.clone(), &before, &after, 3));
    out.selected_content = Some(selected_content);
    out.history = Some(history);
    out
}
