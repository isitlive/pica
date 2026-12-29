//! Bottom status bar types, actions, badge helpers, and bar view assembly.

use super::notifications::{NotificationCenterHost, notice_severity_style};
use super::status_bar_controls::{
    agent_status_button, append_target_controls, bottom_dock_status_button, count_summary,
    feishu_badge_button, status_badge_button,
};
use super::task_center::{TaskCenterHost, task_activity_summary};
use super::{
    BADGE_COUNT_CAP, ICON_BELL, ResultAction, STATUS_ACTIVITY_KEY, STATUS_BAR_HEIGHT,
    STATUS_BAR_KEY, STATUS_COMPACT_WIDTH, STATUS_PROBLEMS_KEY, SaveIndicatorKind,
    SavedElapsedBucket, save_status_view, small_ghost_button,
};
use crate::i18n::{tr, tr_fmt};
use crate::theme::WorkbenchTheme;
use pica_buffer::{BufferOffset, Rope};
use pica_media::MediaKind;
use pica_settings::PluginSettings;
use pica_workbench::plugins::ids::FEISHU;
use pica_workbench::tasks::TaskId;
use pica_workbench::{LineColumn, NoticeSeverity, line_column};
use pica_workspace::DocumentId;
use rune::{El, Tx, el, icon, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, ControlSize, IconButton, IconButtonVariant, Kit, Spinner, glyphs,
};

/// Feishu sync status badge displayed for linked notes (`feishu` plugin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FeishuSyncBadge {
    /// Local note matches base and no remote change is known.
    Synced,
    /// Local edits differ from base.
    LocalChanges,
    /// Last check found newer remote changes.
    RemoteUpdated,
    /// Both local and remote sides changed.
    Conflict,
}

/// PDF zoom label shown in the status bar's clickable page/zoom readout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PdfZoomDisplay {
    /// Fit page width to viewport.
    FitWidth,
    /// Fit whole page inside viewport.
    FitPage,
    /// Explicit zoom percentage (e.g. `125` → `"125%"`).
    Percent(u16),
}

/// Read-only PDF status shown when a PDF tab is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PdfStatusInfo {
    /// 1-based active page index.
    pub page: usize,
    /// Total number of pages.
    pub page_count: usize,
    /// Current zoom display mode or percentage.
    pub zoom: PdfZoomDisplay,
}

impl PdfStatusInfo {
    /// Localized page label (e.g. `"Page 2 / 10"`).
    #[must_use]
    pub(crate) fn page_label(&self) -> String {
        tr_fmt!("pdf.page_status", page => self.page, count => self.page_count)
    }

    /// Localized zoom label (e.g. `"Fit width"` or `"125%"`).
    #[must_use]
    pub(crate) fn zoom_label(&self) -> String {
        match self.zoom {
            PdfZoomDisplay::FitWidth => tr("pdf.zoom_fit_width"),
            PdfZoomDisplay::FitPage => tr("pdf.zoom_fit_page"),
            PdfZoomDisplay::Percent(percent) => tr_fmt!("pdf.zoom_percent", percent => percent),
        }
    }
}

/// Active tab indicator rendered on the right half of the status bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActiveTargetStatus {
    /// Editable text or Markdown document with 1-based cursor coordinates.
    Editor {
        /// 1-based scalar line and column via [`pica_workbench::line_column`].
        position: LineColumn,
        /// Live cached word/character/reading-time count for the active document.
        word_count: Option<crate::usage_stats::ActiveDocWordCount>,
    },
    /// Read-only PDF tab (`pdf_reader` plugin).
    Pdf(PdfStatusInfo),
    /// Read-only image, audio, or video tab (`media_preview` plugin).
    Media(MediaKind),
}

impl ActiveTargetStatus {
    /// Computes an editor status directly from `rope` and `caret` using [`line_column`].
    #[must_use]
    pub(crate) fn from_editor_rope(rope: &Rope, caret: BufferOffset) -> Self {
        Self::Editor {
            position: line_column(rope, caret),
            word_count: None,
        }
    }

    /// Attaches live document word count statistics to an editor status readout.
    #[must_use]
    pub(crate) fn with_word_count(mut self, wc: crate::usage_stats::ActiveDocWordCount) -> Self {
        if let Self::Editor { word_count, .. } = &mut self {
            *word_count = Some(wc);
        }
        self
    }
}

/// Status bar element key for the active editor input-method & case readout.
pub(crate) const STATUS_INPUT_MODALITY_KEY: &str = "status-input-modality";

/// Read-only snapshot rendered by [`status_bar_view`].
#[derive(Clone, Debug)]
pub(crate) struct StatusBarProps {
    /// Window width in logical points (`< 720.0` enables compact badge layout).
    pub viewport_width: f32,
    /// Prominent circular badge + elapsed save timer for the active document.
    pub document_save: Option<SaveIndicatorKind>,
    /// Elapsed time bucket since the active document last saved.
    pub saved_elapsed: Option<SavedElapsedBucket>,
    /// True in title-tab distraction-free writing mode (hides redundant counters).
    pub compact_writing: bool,
    /// Active official plugin settings (`markdown_checks`, `agent_review`, `feishu`).
    pub plugins: PluginSettings,
    /// Workspace diagnostic count (`markdown_checks`).
    pub problem_count: usize,
    /// Pending Agent Review proposal/hunk/branch count.
    pub review_pending_count: usize,
    /// Whether the Agent/MCP Read-Only Safety Lock is currently engaged.
    pub agent_read_only: bool,
    /// Whether the workspace unified bottom workbench dock is available (collapses
    /// bottom-right Problems/Agent/Activity triggers into one clean dock toggle).
    pub workspace_bottom_dock: bool,
    /// Whether the workspace unified bottom workbench dock is currently expanded.
    pub bottom_dock_open: bool,
    /// Whether the unified Activity & Notices popover is currently open.
    pub activity_open: bool,
    /// Whether the unified Agent popover is currently open.
    pub agent_open: bool,
    /// Feishu sync status for the active linked note (`feishu`).
    pub feishu_status: Option<FeishuSyncBadge>,
    /// Active target readout (editor cursor/projection, PDF page/zoom, or Media kind).
    pub target: Option<ActiveTargetStatus>,
    /// Active input language, engine and modifiers.
    pub input_modality: Option<crate::input_modality::CaretModality>,
    /// User-configurable compact status-bar labels for input methods & modifiers.
    pub ime_display: pica_settings::ImeDisplayConfig,
}

impl Default for StatusBarProps {
    fn default() -> Self {
        Self {
            viewport_width: 1200.0,
            document_save: None,
            saved_elapsed: None,
            compact_writing: false,
            plugins: PluginSettings::new(),
            problem_count: 0,
            review_pending_count: 0,
            agent_read_only: false,
            workspace_bottom_dock: false,
            bottom_dock_open: false,
            activity_open: false,
            agent_open: false,
            feishu_status: None,
            target: None,
            input_modality: None,
            ime_display: pica_settings::ImeDisplayConfig::default(),
        }
    }
}

/// User interactions emitted by the status bar and its floating popovers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StatusAction {
    /// Save the active document immediately (clicking Unsaved / Failed save badge).
    SaveActiveDocument,
    /// Open disk-conflict comparison dialog (clicking Conflict save badge).
    CompareConflict,
    /// Toggle left sidebar visibility (`Mod+Shift+B`).
    ToggleSidebar,
    /// Toggle the unified workspace Bottom Workbench Dock (`Problems | Agent Review | Activity`).
    ToggleBottomDock,
    /// Open or focus the Workspace Problems tab in the bottom workbench dock.
    ShowProblems,
    /// Open or focus the Agent Review tab in the bottom workbench dock.
    OpenReviewDock,
    /// Toggle the unified Agent popover anchored to the status bar.
    ToggleAgentCenter,
    /// Close the unified Agent popover.
    CloseAgentCenter,
    /// Explicitly set the Agent/MCP Read-Only Safety Lock (`true` = ReadOnly).
    SetAgentReadOnly(bool),
    /// Open Settings / Usage & Workspace Statistics popover.
    OpenStatistics,
    /// Trigger Feishu sync for the active linked note.
    SyncFeishu,
    /// Open the PDF Go-to-Page dialog.
    OpenPdfGoToPage,
    /// Cycle the active PDF viewer's zoom preset (`FitWidth → 100% → 125% → 150% → FitPage`).
    CyclePdfZoom,
    /// Toggle the unified Activity & Notices popover (`Mod+Shift+N`).
    ToggleActivityCenter,
    /// Close the unified Activity & Notices popover.
    CloseActivityCenter,
    /// Clear all persistent notices and completed tasks in the Activity Center.
    ClearAllActivity,
    /// Open the document linked to a notice entry.
    OpenNoticeDocument(DocumentId),
    /// Dismiss one notice entry by its generation.
    DismissNotice(u64),
    /// Request cancellation of an active task.
    CancelTask(TaskId),
    /// Dismiss one completed task from the Activity Center.
    DismissTask(TaskId),
    /// Expand or collapse error/warning details for a task row.
    ToggleTaskDetails(TaskId),
    /// Execute a completed task's or toast's [`ResultAction`].
    RunResultAction(ResultAction),
}

/// Formats a badge count with the `99+` upper cap.
#[must_use]
pub(crate) fn format_badge_count(count: usize) -> String {
    if count > BADGE_COUNT_CAP {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

/// Whether `viewport_width` falls into the compact `< 720px` status bar layout.
#[must_use]
pub(crate) fn is_compact_status_bar(viewport_width: f32) -> bool {
    viewport_width < STATUS_COMPACT_WIDTH
}

/// Renders the bottom status bar and appends any open frosted popovers
/// (anchored above the bar via [`El::anchored_fit`]) to `overlays`.
#[cfg(test)]
pub(crate) fn status_bar_view<S: 'static>(
    props: &StatusBarProps,
    tasks: &TaskCenterHost,
    notices: &NotificationCenterHost,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + Clone + 'static,
) -> El {
    status_bar_view_with_doc_tools(props, tasks, notices, None, theme, overlays, on_action)
}

/// Renders the bottom status bar with optional left-aligned document controls
/// (view-mode switcher `实时预览` and bookmarks trigger).
pub(crate) fn status_bar_view_with_doc_tools<S: 'static>(
    props: &StatusBarProps,
    tasks: &TaskCenterHost,
    notices: &NotificationCenterHost,
    doc_tools: Option<El>,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + Clone + 'static,
) -> El {
    let kit = theme.kit();
    let compact = is_compact_status_bar(props.viewport_width);

    let mut bar = row()
        .key(STATUS_BAR_KEY)
        .role("status")
        .w_full()
        .h(STATUS_BAR_HEIGHT)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .fill(theme.canvas);
    let writing = props.compact_writing;
    if let Some(save_kind) = props.document_save {
        let cb_save = on_action.clone();
        let click_action = if save_kind == SaveIndicatorKind::Conflict {
            StatusAction::CompareConflict
        } else {
            StatusAction::SaveActiveDocument
        };
        bar = bar.child(
            save_status_view(
                "status-document-label".to_owned(),
                save_kind,
                props.saved_elapsed,
                compact,
                theme,
                Some(move |s: &mut S, tx: &mut Tx| {
                    cb_save(s, click_action.clone(), tx);
                }),
            )
            .frame_motion(rune::Anim::INSTANT),
        );
    }

    if let Some(tools) = doc_tools {
        if props.document_save.is_some() {
            bar = bar.child(
                el().w(1.0)
                    .h(12.0)
                    .fill(theme.rule.alpha(0.55))
                    .shrink_by(0.0)
                    .a11y_hidden(),
            );
        }
        bar = bar.child(tools);
    }

    if props.plugins.enabled(FEISHU)
        && let Some(feishu_state) = props.feishu_status
    {
        bar = bar.child(feishu_badge_button(
            feishu_state,
            compact,
            &kit,
            on_action.clone(),
        ));
    }

    bar = bar.child(spacer());

    // Place the compact configurable IME/Shift readout at the leftmost edge of the
    // right-aligned cluster (adjacent to the flexible spacer) so toggling Shift
    // expands leftward into open space with 0px neighbor shift.
    if let Some(modality) = props.input_modality {
        let color = if modality.is_cjk() || modality.composing {
            theme.accent
        } else {
            theme.strong
        };
        let short_label = modality.compact_status_label(&props.ime_display);
        let full_tip = modality.status_label();
        bar = bar.child(
            text(short_label)
                .key(STATUS_INPUT_MODALITY_KEY)
                .label(full_tip.clone())
                .help(full_tip)
                .font(theme.caption_strong)
                .color(color)
                .min_w(0.0)
                .truncate()
                .frame_motion(rune::Anim::INSTANT)
                .motion_intent(rune::MotionIntent::STEP | rune::MotionIntent::CUT),
        );
    }

    if let Some(target) = props.target {
        bar = append_target_controls(
            bar,
            target,
            compact,
            !writing,
            theme,
            &kit,
            on_action.clone(),
        );
    }

    if props.workspace_bottom_dock {
        bar = bar.child(bottom_dock_status_button(
            props,
            tasks,
            notices,
            compact,
            theme,
            &kit,
            on_action.clone(),
        ));
    } else {
        if props.problem_count > 0 {
            let summary = count_summary(
                &tr("status.workspace_problems"),
                props.problem_count,
                "status.workspace_problems_count",
            );
            let cb = on_action.clone();
            bar = bar.child(status_badge_button(
                STATUS_PROBLEMS_KEY,
                &glyphs::CIRCLE_X,
                tr("panels.problems"),
                summary,
                props.problem_count,
                BadgeVariant::Danger,
                compact,
                &kit,
                move |s: &mut S, tx| cb(s, StatusAction::ShowProblems, tx),
            ));
        }

        bar = bar.child(agent_status_button(
            props.review_pending_count,
            props.agent_read_only,
            props.agent_open,
            compact,
            &kit,
            on_action.clone(),
        ));

        bar = bar.child(
            activity_center_trigger(
                tasks,
                notices,
                props.activity_open,
                compact,
                theme,
                &kit,
                on_action.clone(),
            )
            .frame_motion(rune::Anim::INSTANT),
        );
    }

    if props.activity_open {
        mount_activity_center_popover(tasks, notices, theme, overlays, on_action);
    }

    bar
}

/// Mounts the Activity & Notices popover and its click-outside backdrop into `overlays`.
///
/// Kept callable independently from [`status_bar_view`] so the workbench can keep the
/// status bar inside a stable `rune::region_with` without remounting the bar whenever
/// the popover opens or closes.
pub(crate) fn mount_activity_center_popover<S: 'static>(
    tasks: &TaskCenterHost,
    notices: &NotificationCenterHost,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + 'static,
) {
    let on_action = std::rc::Rc::new(on_action);
    let close_cb = std::rc::Rc::clone(&on_action);
    overlays.push(crate::ui_kit::status_bar_popover_scrim(
        "activity-center-scrim",
        move |s: &mut S, tx| {
            close_cb(s, StatusAction::CloseActivityCenter, tx);
        },
    ));
    overlays.push(super::activity_center_popover_view(
        tasks,
        notices,
        STATUS_ACTIVITY_KEY,
        theme,
        move |s: &mut S, action, tx| on_action(s, action, tx),
    ));
}

/// Far-right unified trigger for background tasks and persistent notices.
///
/// Always expresses non-idle states with clear text or unmistakable shapes
/// rather than relying on color-only dots:
/// 1. Running: spinner + task title / count
/// 2. Attention (persistent notices or failed/warning tasks): alert icon + count
/// 3. Unread completed: checkmark + count
/// 4. Idle: quiet muted bell icon
fn activity_center_trigger<S: 'static>(
    tasks: &TaskCenterHost,
    notices: &NotificationCenterHost,
    open: bool,
    compact: bool,
    theme: WorkbenchTheme,
    kit: &Kit,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + 'static,
) -> El {
    let active = tasks.active();
    let active_count = active.len();
    let attention_count = notices.len() + tasks.attention_task_count();
    let unread = tasks.unread_count();

    if active_count > 0 {
        let tip = active.last().map_or_else(
            || tr("activity.title"),
            |task| {
                tr_fmt!(
                    "tasks.active_label",
                    count => active_count,
                    status => task_activity_summary(task)
                )
            },
        );
        let label = if compact {
            format_badge_count(active_count)
        } else if active_count == 1 {
            active[0].title.clone()
        } else {
            tr_fmt!("activity.running_multi", count => format_badge_count(active_count))
        };
        let spinner = Spinner::new()
            .size(12.5)
            .color(theme.accent)
            .build(kit)
            .key("status-activity-spinner")
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
        let a11y = format!("{} · {label}", tr("activity.title"));
        return small_ghost_button(a11y)
            .expanded(open)
            .leading(spinner)
            .label_with(move |font, ink| {
                text(label)
                    .key("status-activity-label")
                    .font(font)
                    .color(ink)
                    .max_w(136.0)
                    .truncate()
                    .min_w(0.0)
                    .transition(rune::Transition::none())
                    .motion_intent(rune::MotionIntent::CUT)
            })
            .help(tip)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleActivityCenter, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_ACTIVITY_KEY);
    }

    if attention_count > 0 {
        let capped = format_badge_count(attention_count);
        let has_error = tasks.has_failed_task()
            || notices
                .prominent()
                .is_some_and(|n| n.severity() == NoticeSeverity::Error);
        let (glyph, variant) = if has_error {
            (&glyphs::CIRCLE_X, BadgeVariant::Danger)
        } else if let Some(prominent) = notices.prominent() {
            let (sev_icon, _) = notice_severity_style(prominent.severity(), theme);
            let var = match prominent.severity() {
                NoticeSeverity::Error => BadgeVariant::Danger,
                NoticeSeverity::Warning => BadgeVariant::Warning,
                NoticeSeverity::Info => BadgeVariant::Subtle,
            };
            (sev_icon, var)
        } else {
            (&glyphs::WARNING, BadgeVariant::Warning)
        };
        let full_label = tr_fmt!("activity.alerts_short", count => capped.clone());
        let badge_text = if compact { capped } else { full_label.clone() };
        let tip = notices.prominent().map_or_else(
            || full_label.clone(),
            |n| format!("{} ({})", n.summary(), tr("activity.title")),
        );
        let badge = Badge::new(badge_text)
            .variant(variant)
            .icon(glyph)
            .mono()
            .build(kit)
            .key("status-activity-alert-badge")
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
        return small_ghost_button(full_label)
            .expanded(open)
            .label_with(move |_, _| badge)
            .help(tip)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleActivityCenter, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_ACTIVITY_KEY);
    }

    // Calm idle state: never shout permanent "已完成 N" text on the status bar;
    // completed background tasks remain inspectable inside the Activity dock tab.
    let tip = if unread > 0 {
        tr_fmt!("tasks.unread_label", count => unread)
    } else {
        tr("activity.title")
    };
    let glyph_el = el()
        .key("status-activity-idle-icon")
        .size(16.0, 16.0)
        .center()
        .transition(rune::Transition::none())
        .motion_intent(rune::MotionIntent::CUT)
        .child(icon(&ICON_BELL, 13.5).color(if open { theme.accent } else { theme.muted }));
    IconButton::from_el(glyph_el)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .expanded(open)
        .label(tip.clone())
        .help(tip)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            on_action(s, StatusAction::ToggleActivityCenter, tx)
        })
        .build(kit)
        .cursor(rune::Cursor::Pointer)
        .key(STATUS_ACTIVITY_KEY)
}
