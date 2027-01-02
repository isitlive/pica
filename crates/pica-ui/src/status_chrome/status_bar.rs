//! Bottom status bar types, actions, badge helpers, and calm symmetric bar assembly.

use super::status_bar_controls::{
    agent_status_button, append_target_controls, bottom_dock_status_button, feishu_badge_button,
};
use super::{
    BADGE_COUNT_CAP, STATUS_BAR_HEIGHT, STATUS_BAR_KEY, STATUS_COMPACT_WIDTH, SaveIndicatorKind,
    SavedElapsedBucket, save_status_view,
};
use crate::i18n::{tr, tr_fmt};
use crate::theme::WorkbenchTheme;
#[cfg(test)]
use pica_buffer::{BufferOffset, Rope};
use pica_media::MediaKind;
use pica_settings::PluginSettings;
use pica_workbench::LineColumn;
#[cfg(test)]
use pica_workbench::line_column;
use pica_workbench::plugins::ids::FEISHU;
use rune::{El, Tx, el, row, spacer, text};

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
    /// Editable text or Markdown document with live word/reading-time count.
    Editor {
        /// 1-based scalar line and column (kept for tests/inspection; not rendered in bar).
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
    /// Builds an editor status without computing unused caret `line_column` on
    /// every frame (`status_bar_controls` renders only `word_count`).
    #[must_use]
    pub(crate) const fn editor(word_count: Option<crate::usage_stats::ActiveDocWordCount>) -> Self {
        Self::Editor {
            position: LineColumn { line: 1, column: 1 },
            word_count,
        }
    }

    /// Computes an editor status directly from `rope` and `caret` using [`line_column`].
    #[cfg(test)]
    #[must_use]
    pub(crate) fn from_editor_rope(rope: &Rope, caret: BufferOffset) -> Self {
        Self::Editor {
            position: line_column(rope, caret),
            word_count: None,
        }
    }

    /// Attaches live document word count statistics to an editor status readout.
    #[cfg(test)]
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

/// Read-only snapshot rendered by [`status_bar_view_with_doc_tools`].
#[derive(Clone, Debug)]
pub(crate) struct StatusBarProps {
    /// Window width in logical points (`< 720.0` enables compact badge layout).
    pub viewport_width: f32,
    /// Prominent circular badge + elapsed save timer for the active document.
    pub document_save: Option<SaveIndicatorKind>,
    /// Elapsed time bucket since the active document last saved.
    pub saved_elapsed: Option<SavedElapsedBucket>,
    /// True in title-tab distraction-free writing mode.
    pub compact_writing: bool,
    /// Active official plugin settings (`feishu`, etc.).
    pub plugins: PluginSettings,
    /// Workspace diagnostic count (tooltip only; never shown as a `99+` pill).
    pub problem_count: usize,
    /// Pending Agent Review proposal/hunk/branch count.
    pub review_pending_count: usize,
    /// Whether the Agent Read-Only Safety Lock is currently engaged.
    pub agent_read_only: bool,
    /// Whether the workspace unified bottom workbench dock is available.
    pub workspace_bottom_dock: bool,
    /// Whether the workspace unified bottom workbench dock is currently expanded.
    pub bottom_dock_open: bool,
    /// Whether the unified Agent popover is currently open.
    pub agent_open: bool,
    /// Feishu sync status for the active linked note (`feishu`).
    pub feishu_status: Option<FeishuSyncBadge>,
    /// Active target readout (word count chip, PDF page/zoom, or Media kind).
    pub target: Option<ActiveTargetStatus>,
    /// Active input language, engine and modifiers.
    pub input_modality: Option<crate::input_modality::CaretModality>,
    /// User-configurable compact status-bar labels for input methods & modifiers.
    pub ime_display: pica_settings::ImeDisplayConfig,
    /// Active per-display whole-UI zoom percentage (`100` when unzoomed).
    pub display_zoom_percent: u16,
    /// Active display name shown in the zoom pill tooltip.
    pub display_zoom_label: Option<String>,
    /// Whether the interactive display calibration card is currently open.
    pub display_zoom_calibrating: bool,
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
            agent_open: false,
            feishu_status: None,
            target: None,
            input_modality: None,
            ime_display: pica_settings::ImeDisplayConfig::default(),
            display_zoom_percent: 100,
            display_zoom_label: None,
            display_zoom_calibrating: false,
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
    /// Toggle the unified workspace Bottom Workbench Dock (`Problems | Agent Review`).
    ToggleBottomDock,
    /// Toggle the `Agent Review` tab inside the bottom workbench dock.
    ToggleReviewDock,
    /// Explicitly set the Agent write mode (`ReadOnly`, `Review`, or `Auto`).
    SetAgentWriteMode(pica_settings::AgentWriteMode),
    /// Open Usage & Workspace Statistics popover.
    OpenStatistics,
    /// Trigger Feishu sync for the active linked note.
    SyncFeishu,
    /// Open the PDF Go-to-Page dialog.
    OpenPdfGoToPage,
    /// Cycle the active PDF viewer's zoom preset (`FitWidth → 100% → 125% → 150% → FitPage`).
    CyclePdfZoom,
    /// Open or close the interactive per-display UI zoom calibration card.
    ToggleDisplayZoomCalibration,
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

/// Test helper rendering the status bar without left-side document tools.
#[cfg(test)]
pub(crate) fn status_bar_view<S: 'static>(
    props: &StatusBarProps,
    theme: WorkbenchTheme,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + Clone + 'static,
) -> El {
    status_bar_view_with_doc_tools(props, None, theme, on_action)
}

/// Renders the calm, vertically symmetric bottom status bar:
/// - Left: Save status badge | View mode switcher (`实时预览 ▾`) (+ optional Feishu badge)
/// - Right: IME readout (`中 ⇧`) · lightweight document stats chip · quiet bottom dock icon
pub(crate) fn status_bar_view_with_doc_tools<S: 'static>(
    props: &StatusBarProps,
    doc_tools: Option<El>,
    theme: WorkbenchTheme,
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

    if let Some(save_kind) = props.document_save {
        let cb_save = on_action.clone();
        let click_action = match save_kind {
            SaveIndicatorKind::Conflict => StatusAction::CompareConflict,
            SaveIndicatorKind::PendingReview(_) => StatusAction::ToggleReviewDock,
            _ => StatusAction::SaveActiveDocument,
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
                el().key("status-bar-doc-sep")
                    .w(1.0)
                    .h(12.0)
                    .fill(theme.rule.alpha(0.55))
                    .shrink_by(0.0)
                    .frame_motion(rune::Anim::INSTANT)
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

    bar = bar.child(
        spacer()
            .key("status-bar-spacer")
            .frame_motion(rune::Anim::INSTANT),
    );

    // Place the compact configurable IME/Shift readout at the leftmost edge of the
    // right-aligned cluster so toggling Shift expands leftward with 0px neighbor shift.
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
        bar = append_target_controls(bar, target, compact, theme, &kit, on_action.clone());
    }

    if props.display_zoom_percent != 100 || props.display_zoom_calibrating {
        let cb_zoom = on_action.clone();
        let tip = match &props.display_zoom_label {
            Some(name) => tr_fmt!(
                "display_zoom.status_tooltip_named",
                name => name,
                percent => props.display_zoom_percent
            ),
            None => tr_fmt!(
                "display_zoom.status_tooltip",
                percent => props.display_zoom_percent
            ),
        };
        let pill_btn = rune_kit::Button::new(format!("{}%", props.display_zoom_percent))
            .variant(if props.display_zoom_calibrating {
                rune_kit::ButtonVariant::Neutral
            } else {
                rune_kit::ButtonVariant::GhostMuted
            })
            .control_size(rune_kit::ControlSize::Small)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                cb_zoom(s, StatusAction::ToggleDisplayZoomCalibration, tx);
            })
            .build(&kit)
            .key(crate::display_zoom::STATUS_DISPLAY_ZOOM_KEY)
            .label(tip.clone())
            .help(tip)
            .cursor(rune::Cursor::Pointer)
            .frame_motion(rune::Anim::INSTANT);
        bar = bar.child(pill_btn);
    }

    if props.workspace_bottom_dock {
        bar = bar.child(bottom_dock_status_button(
            props,
            theme,
            &kit,
            on_action.clone(),
        ));
    } else {
        bar = bar.child(agent_status_button(
            props.review_pending_count,
            props.agent_read_only,
            props.agent_open,
            compact,
            &kit,
            on_action,
        ));
    }

    bar
}
