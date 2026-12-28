//! Document-first chrome visibility helpers and command invocation.
//! Global command search lives solely in the centered `CommandPalette`
//! (`Cmd/Ctrl+Shift+P` / `Cmd/Ctrl+K`); formatting lives in the selection bar.
use super::*;
use crate::commands::{self, CommandId as Cmd};
use crate::state::{RightInspectorTab as Tab, WindowState};

static LIST: Icon = Icon {
    name: "action-list",
    view: 16.,
    body: r#"<path d="M2 4h12M2 8h9M2 12h6" stroke="currentColor" stroke-linecap="round" stroke-width="1.4"/>"#,
};

pub(crate) fn writing(w: &WindowState) -> bool {
    w.sub.session_mode.is_workspace()
        && w.active_document_id().is_some()
        && !w.syntax_studio.is_open()
        && !w.settings_panel.is_open()
        && matches!(effective_surface(w), ActiveSurface::Document)
}

pub(crate) fn focused(w: &WindowState) -> bool {
    writing(w) && w.focus_writing
}

/// These workbench tabs own their commands and share the compact task-page chrome.
pub(crate) fn tool_tab(surface: &ActiveSurface) -> bool {
    matches!(
        surface,
        ActiveSurface::Tasks
            | ActiveSurface::Artifacts
            | ActiveSurface::Problems
            | ActiveSurface::FolderBrowser
    )
}

pub(crate) fn activity_visible(w: &WindowState) -> bool {
    w.sub.session_mode.is_workspace()
        && !w.syntax_studio.is_open()
        && (!w.settings_panel.is_open() || w.settings_panel.show_files)
        && !focused(w)
}

pub(crate) fn leading(w: &WindowState, wk: &WinKey, sidebar_open: bool, t: WorkbenchTheme) -> El {
    let mut lead = row().items_center().gap(5.).shrink_by(0.);
    if !cfg!(target_os = "macos") {
        let mut toggle = button_base("workbench-menu-toggle", tr("desk.menu"), t);
        // The tooltip would otherwise cover File while the menu is expanded.
        if !w.menu_expanded {
            toggle = toggle.help(format!("{}  F10", tr("desk.menu")));
        }
        lead = lead.child(
            toggle
                .expanded(w.menu_expanded)
                .items_center()
                .gap(5.)
                .px(7.)
                .h(28.)
                .radius(6.)
                .hover(t.hover)
                .on_press(wk.on_win(toggle_menu))
                .child(icon(&LIST, 15.).color(t.muted))
                .children(
                    (w.sub.viewport_width >= 760.)
                        .then(|| text(tr("desk.menu")).font(t.detail).color(t.ink)),
                ),
        );
    }
    lead = lead.child(crate::window::sidebar_toggle_button(
        sidebar_open && !focused(w),
        t,
    ));
    if !focused(w) {
        lead = lead.child(crate::window::open_launcher_button(wk, t));
        if w.sub.session_mode.is_workspace() {
            lead = lead.child(crate::window::new_window_button(t));
        }
    }
    lead
}

pub(crate) fn toggle_menu(w: &mut WindowState) {
    w.focus_writing = false;
    w.menu_expanded = !w.menu_expanded;
    w.sub.open_menu = None;
    w.sub.open_submenu = None;
}

pub(crate) fn show(w: &mut WindowState, tab: Tab) {
    w.focus_writing = false;
    w.set_search_open(false);
    if !both_panels_fit(w) {
        w.sub.sidebar_collapsed = true;
    }
    if tab == Tab::Comments
        && w.sub.session_mode.is_workspace()
        && (!w.outline_inspector_open || w.right_inspector_tab != tab)
    {
        w.sub.sidecar.mark_disk_dirty();
    }
    w.outline_inspector_open = true;
    w.right_inspector_tab = tab;
}

pub(crate) fn available_commands(s: &WorkbenchState, k: &str) -> commands::Palette {
    let mut palette = commands::Palette::default();
    if let Some(view) = s.view(Some(k)) {
        palette.open();
        palette.prioritize(|id| commands::availability(&view, id).is_ok());
    }
    palette
}

/// Opens the transient modal Command Palette without mutating Focus Mode or
/// persistent right-sidebar layout (#542).
pub(crate) fn invoke(s: &mut WorkbenchState, k: &str, tx: &mut Tx) {
    crate::window::open_command_palette(s, k, tx);
}

pub(crate) fn run(s: &mut WorkbenchState, k: &str, cmd: Cmd, tx: &mut Tx) {
    if s.view(Some(k))
        .is_none_or(|v| commands::availability(&v, cmd).is_err())
    {
        return;
    }
    tx.focus(s.active_editor_key(k), false);
    if let Some(effect) = commands::execute(s, tx, cmd) {
        crate::workbench_host::dispatch_command_effect(s, k, effect, tx);
    }
}
