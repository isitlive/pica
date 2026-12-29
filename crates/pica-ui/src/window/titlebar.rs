//! Shared title bar controls.

use rune::{Color, El, Tx, icon};
use rune_kit::glyphs;

use super::lifecycle::open_workspace_window;
use crate::state::{WindowHost as _, WorkbenchState};
use crate::theme::WorkbenchTheme;
use crate::ui_kit::button_base;

pub(crate) const NEW_WINDOW_KEY: &str = "new-workspace-window";
pub(crate) const TITLEBAR_SIDEBAR_KEY: &str = "titlebar-toggle-sidebar";
pub(crate) const TITLEBAR_OPEN_LAUNCHER_KEY: &str = "titlebar-open-launcher";
pub(crate) const INSPECTOR_TOGGLE_KEY: &str = "toggle-outline-inspector";

/// Distinct 2x2 workspace-switcher grid glyph so the titlebar Launcher button
/// never visually collides with the File Explorer folder icon below it.
static ICON_WORKSPACE_SWITCHER: rune::Icon = rune::Icon {
    name: "pica-titlebar-workspace-switcher",
    view: 16.0,
    body: r#"<rect x="2.2" y="2.2" width="4.8" height="4.8" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.35"/><rect x="9.0" y="2.2" width="4.8" height="4.8" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.35"/><rect x="2.2" y="9.0" width="4.8" height="4.8" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.35"/><rect x="9.0" y="9.0" width="4.8" height="4.8" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.35"/>"#,
};

fn titlebar_icon_btn(
    key: &'static str,
    glyph: &'static rune::Icon,
    label: String,
    help: String,
    pressed: bool,
    theme: WorkbenchTheme,
    on_press: impl Fn(&mut WorkbenchState, &mut Tx) + 'static,
) -> El {
    button_base(key, label, theme)
        .help(help)
        .checked(pressed)
        .size(28.0, 28.0)
        .shrink_by(0.0)
        .center()
        .radius(6.0)
        .fill(if pressed {
            theme.active_tab
        } else {
            Color::TRANSPARENT
        })
        .preserve_focus_on_press(true)
        .on_press(on_press)
        .child(
            icon(glyph, 18.0)
                .color(if pressed {
                    theme.ink
                } else {
                    theme.muted.alpha(0.9)
                })
                .a11y_hidden(),
        )
}
pub(crate) fn sidebar_toggle_button(open: bool, theme: WorkbenchTheme) -> El {
    let label = crate::i18n::tr("status.toggle_sidebar");
    let shortcut = if cfg!(target_os = "macos") {
        "⌘⇧B"
    } else {
        "Ctrl+Shift+B"
    };
    titlebar_icon_btn(
        TITLEBAR_SIDEBAR_KEY,
        &rune_kit::shell::SIDEBAR,
        label.clone(),
        format!("{label}  {shortcut}"),
        open,
        theme,
        |state, tx| {
            let key = WorkbenchState::event_key(tx).to_owned();
            crate::workbench_host::dispatch_status_action(
                state,
                &key,
                crate::status_chrome::StatusAction::ToggleSidebar,
                tx,
            );
        },
    )
    .preserve_focus_on_press(true)
}

/// Titlebar Workspace Launcher / workspace-switcher icon button.
///
/// Shares the same `GhostMuted` hover/press chrome as sibling titlebar controls
/// while exposing explicit Launcher / Switch Workspace label and hover help so
/// it is never confused with the sidebar file tree or a file-info button.
pub(crate) fn open_launcher_button(window_key: &crate::state::WinKey, theme: WorkbenchTheme) -> El {
    let label = crate::i18n::tr("shell.open_launcher");
    let help = crate::i18n::tr("shell.open_launcher_help");
    titlebar_icon_btn(
        TITLEBAR_OPEN_LAUNCHER_KEY,
        &ICON_WORKSPACE_SWITCHER,
        label,
        help,
        false,
        theme,
        window_key.on_tx(crate::workbench_host::show_workspace_launcher),
    )
}

pub(crate) fn outline_inspector_button(open: bool, theme: WorkbenchTheme) -> El {
    let label = crate::i18n::tr("panels.inspector");
    titlebar_icon_btn(
        INSPECTOR_TOGGLE_KEY,
        &rune_kit::shell::INSPECTOR,
        label.clone(),
        label,
        open,
        theme,
        |state, tx| {
            let key = WorkbenchState::event_key(tx).to_owned();
            if let Some(w) = state.windows.get_mut(&key) {
                if w.outline_inspector_open {
                    w.outline_inspector_open = false;
                } else {
                    let tab = w.right_inspector_tab;
                    crate::workbench_chrome::actions::show(w, tab);
                }
            }
        },
    )
}

pub(crate) fn new_window_button(theme: WorkbenchTheme) -> El {
    titlebar_icon_btn(
        NEW_WINDOW_KEY,
        &glyphs::PLUS,
        crate::i18n::tr("shell.new_window_btn"),
        crate::i18n::tr("menu.new_window"),
        false,
        theme,
        open_workspace_window,
    )
}
