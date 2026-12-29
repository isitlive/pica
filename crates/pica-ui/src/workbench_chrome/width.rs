//! Width and recessed-shell stage framing shared by the canvas, hit testing, and virtualized document.
use super::*;

/// Unified corner radius for the elevated document stage frame (matches `kit.radius.xl`).
pub(crate) const FRAME_RADIUS: f32 = 10.0;

/// Calm breathing inset around elevated floating cards inside the recessed shell.
pub(crate) const SHELL_INSET: f32 = 8.0;
/// Resting bottom gutter directly above the symmetric 32pt status bar
/// (`20pt` controls centered in `32pt` yield exact `6pt` above and `6pt` below).
pub(crate) const BOTTOM_INSET: f32 = 0.0;

/// Default, minimum, and expanded heights (points) for the unified bottom workbench dock.
pub(crate) const BOTTOM_DOCK_DEFAULT_H: f32 = 280.0;
pub(crate) const BOTTOM_DOCK_MIN_H: f32 = 176.0;

/// Whether the unified resizable bottom workbench dock (`Problems | Agent Review`)
/// is currently visible inside `workspace-stage-col`.
#[must_use]
pub(crate) fn bottom_dock_visible(window: &crate::state::WindowState) -> bool {
    window.sub.problems_drawer_open
        && !window.syntax_studio.is_open()
        && !actions::focused(window)
        && window.sub.session_mode.is_workspace()
}

/// Maximum interactive height (points) allowed for the bottom dock given the
/// window's current viewport height, always keeping readable document space above.
#[must_use]
pub(crate) fn bottom_dock_max_height(window: &crate::state::WindowState) -> f32 {
    let vh = window.sub.viewport_height.max(360.0);
    // Keep at least titlebar + status bar + ~120pt of document card visible above.
    (vh - 178.0).clamp(BOTTOM_DOCK_MIN_H, (vh * 0.68).max(BOTTOM_DOCK_MIN_H))
}

/// Effective height (points) occupied by `problems-drawer-slot` when open.
#[must_use]
pub(crate) fn effective_bottom_dock_height(window: &crate::state::WindowState) -> f32 {
    let max_h = bottom_dock_max_height(window);
    if window.sub.bottom_dock_expanded {
        max_h
    } else {
        window.bottom_dock_height.clamp(BOTTOM_DOCK_MIN_H, max_h)
    }
}

/// Whether the left navigation sidebar fits alongside the open split columns
/// without crushing panes below `Dock::min_pane_size(240.0)`.
#[must_use]
pub(crate) fn sidebar_fits(w: &crate::state::WindowState) -> bool {
    let columns = w.sub.dock.columns();
    if columns <= 1 {
        return true;
    }
    let sidebar_w = w.sub.sidebar_width.clamp(
        pica_settings::SIDEBAR_WIDTH_MIN,
        pica_settings::SIDEBAR_WIDTH_MAX,
    );
    w.sub.viewport_width
        >= sidebar_w + ACTIVITY_BAR_WIDTH + SHELL_INSET + 2. + crate::dock::minimum_width(columns)
}

/// Whether the left workspace sidebar (`navigation-column`) is actually mounted.
/// Yields automatically when multiple split columns leave insufficient width.
#[must_use]
pub(crate) fn sidebar_visible(window: &crate::state::WindowState) -> bool {
    if window.syntax_studio.is_open()
        || actions::focused(window)
        || window.sub.session_mode.hide_workspace_chrome()
        || window.sub.session_mode.is_quick_note()
    {
        return false;
    }
    if window.settings_panel.is_open() && window.settings_panel.show_files {
        return true;
    }
    !window.sub.sidebar_collapsed
        && (sidebar_fits(window) || window.sub.sidebar_tab == SidebarTab::Search)
}

/// Close the search panel after opening a result when it displaced a pane.
pub(crate) fn compact_search(w: &crate::state::WindowState) -> bool {
    w.is_search_open() && sidebar_visible(w) && !sidebar_fits(w)
}

/// Returns `(left_inset, right_inset, bottom_inset, border_px)` around the
/// elevated `document-stage-card` inside the recessed shell, shared identically
/// by `document_stage_frame` and `estimated_pane_width` so layout estimates never drift.
#[must_use]
pub(crate) fn document_stage_insets(window: &crate::state::WindowState) -> (f32, f32, f32, f32) {
    if window.syntax_studio.is_open() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    if actions::focused(window) {
        // Focus Mode: a single sheet of paper resting inside uniform 8pt recessed
        // canvas gutters on left, right, and bottom with status bar hidden.
        return (SHELL_INSET, SHELL_INSET, SHELL_INSET, 1.0);
    }
    let is_quick_note = window.sub.session_mode.is_quick_note();
    let sidebar_open =
        (is_quick_note && !window.sub.inbox_sidebar_collapsed) || sidebar_visible(window);
    let activity_only = !sidebar_open && actions::activity_visible(window);
    let right_chrome_visible = outline_inspector_visible(window);
    // Keep a consistent ~8pt recessed visual gutter around the elevated stage card:
    // sidebar/inspector resize handles already provide 6pt of gutter on their side,
    // and the activity bar's centered 36px buttons provide 6pt of internal margin.
    let inset_l = if sidebar_open || activity_only {
        2.0
    } else {
        SHELL_INSET
    };
    let inset_r = if right_chrome_visible {
        2.0
    } else {
        SHELL_INSET
    };
    let inset_b = BOTTOM_INSET;
    (inset_l, inset_r, inset_b, 1.0)
}

/// Wraps the main document column inside a Darkline-style recessed shell tray
/// and rounded `FRAME_RADIUS` stage card.
pub(crate) fn document_stage_frame(
    window: &crate::state::WindowState,
    theme: WorkbenchTheme,
    recovery_banner: El,
    surface: El,
) -> El {
    let (inset_l, inset_r, inset_b, border) = document_stage_insets(window);
    let paper_radius = if border > 0.0 { FRAME_RADIUS } else { 0.0 };
    let disclosure = theme.kit().motion.disclosure;
    let mut stage = col()
        .key("document-stage-card")
        .frame_motion(disclosure)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .radius(paper_radius)
        .clip_rounded(paper_radius)
        .fill(theme.paper);
    if border > 0.0 {
        stage = stage.border(
            border,
            theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 }),
        );
    }
    col()
        .key("workspace-main")
        .frame_motion(disclosure)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .pl(inset_l)
        .pr(inset_r)
        .pb(inset_b)
        .child(
            stage.child(recovery_banner).child(
                col()
                    .key("main-surface-slot")
                    .frame_motion(disclosure)
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(surface),
            ),
        )
}

pub(crate) fn estimated_pane_width(
    window: &crate::state::WindowState,
    pane_slot: Option<crate::dock::PaneSlotId>,
) -> f32 {
    let width = dock_width(window);
    if width < crate::dock::minimum_width(window.sub.dock.columns()) {
        width
    } else {
        window.sub.dock.slot_width(pane_slot, width)
    }
}

pub(crate) fn sidebar_limit(window: &crate::state::WindowState) -> f32 {
    (window.sub.viewport_width - ACTIVITY_BAR_WIDTH - SHELL_INSET - 2. - crate::dock::MIN_COLUMN)
        .clamp(
            pica_settings::SIDEBAR_WIDTH_MIN,
            pica_settings::SIDEBAR_WIDTH_MAX,
        )
}

pub(super) fn dock_width(window: &crate::state::WindowState) -> f32 {
    let inspector_w = right_inspector_width(window);
    let activity_w = if actions::activity_visible(window) {
        ACTIVITY_BAR_WIDTH
    } else {
        0.0
    };
    let sidebar_w = if window.sub.session_mode.is_quick_note() {
        if window.sub.inbox_sidebar_collapsed || window.syntax_studio.is_open() {
            0.0
        } else {
            window.sub.inbox_sidebar_width
        }
    } else if sidebar_visible(window) {
        window
            .sub
            .sidebar_width
            .clamp(pica_settings::SIDEBAR_WIDTH_MIN, sidebar_limit(window))
    } else {
        0.0
    };
    let (inset_l, inset_r, _, border) = document_stage_insets(window);
    let stage_chrome_x = inset_l + inset_r + border * 2.0;
    (window.sub.viewport_width - activity_w - inspector_w - sidebar_w - stage_chrome_x)
        .max(crate::dock::MIN_COLUMN)
}

impl crate::state::WindowState {
    /// Use the available stage after the optional file rail yields to the
    /// new column count. Do not hide the notebook inbox to make space.
    pub(crate) fn room_for_split(&self, slot: crate::dock::PaneSlotId) -> bool {
        let fixed = if self.sub.session_mode.is_quick_note() && !self.sub.inbox_sidebar_collapsed {
            self.sub.inbox_sidebar_width
        } else if actions::activity_visible(self) && !sidebar_visible(self) {
            ACTIVITY_BAR_WIDTH
        } else {
            SHELL_INSET
        };
        self.sub.viewport_width - fixed - SHELL_INSET - 2. >= self.sub.dock.width_after_split(slot)
    }

    pub(crate) fn can_split_active(&self) -> bool {
        self.sub.dock.can_split_active() && self.room_for_split(self.sub.dock.active_pane)
    }
}
