//! Shared title bar controls.

use rune::{Color, El, Tx, icon, text};
use rune_kit::glyphs;

use super::lifecycle::open_workspace_window;
use super::shortcuts::open_command_palette;
use crate::state::{WindowHost as _, WorkbenchState};
use crate::theme::WorkbenchTheme;
use crate::ui_kit::button_base;

pub(crate) const NEW_WINDOW_KEY: &str = "new-workspace-window";
pub(crate) const COMMANDS_KEY: &str = "open-command-palette";
pub(crate) const TITLEBAR_SIDEBAR_KEY: &str = "titlebar-toggle-sidebar";
pub(crate) const TITLEBAR_OPEN_LAUNCHER_KEY: &str = "titlebar-open-launcher";
pub(crate) const INSPECTOR_TOGGLE_KEY: &str = "toggle-outline-inspector";

/// Dedicated command-prompt glyph (`>_`) for Command Palette (#598 D8), reserving
/// the magnifying glass strictly for Search.
static ICON_COMMAND_PALETTE: rune::Icon = rune::Icon {
    name: "pica-titlebar-command-palette",
    view: 16.0,
    body: r#"<path d="M3.0 4.6L6.8 8.0L3.0 11.4M8.2 11.4H13.0" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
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
        &glyphs::FOLDER,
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

/// Opens the closed command registry in the originating native window, displaying
/// its live bound shortcut from `KeybindingStore` rather than a hardcoded chord (#542).
///
/// When `compact` is `true` (narrow viewports such as `NOTEBOOK_MIN_SIZE` with
/// Windows caption insets), collapses to a crisp search icon button while
/// preserving `COMMANDS_KEY`, accessible `label`, and shortcut tooltip.
pub(crate) fn command_palette_button(
    state: &WorkbenchState,
    compact: bool,
    theme: WorkbenchTheme,
) -> El {
    let shortcut = state
        .app
        .keybindings
        .borrow()
        .label(pica_workbench::actions::SHOW_COMMAND_PALETTE_ID);
    let label = crate::i18n::tr("command_palette.title");
    let help = match shortcut.as_deref() {
        Some(sc) => format!("{}  {sc}", crate::i18n::tr("menu.command_palette")),
        None => crate::i18n::tr("menu.command_palette"),
    };
    let btn = button_base(COMMANDS_KEY, label, theme)
        .help(help)
        .h(28.0)
        .px(if compact { 7.0 } else { 8.0 })
        .gap(if compact { 0.0 } else { 5.0 })
        .items_center()
        .radius(6.0)
        .fill(theme.hover)
        .hover(theme.active_tab)
        .press(theme.active_tab)
        .on_press(|state: &mut WorkbenchState, tx: &mut Tx| {
            let key = WorkbenchState::event_key(tx).to_owned();
            open_command_palette(state, &key, tx);
        })
        .child(
            icon(&ICON_COMMAND_PALETTE, 15.0)
                .color(theme.muted.alpha(0.9))
                .a11y_hidden(),
        );
    if compact {
        btn
    } else {
        btn.children(shortcut.map(|sc| {
            text(sc)
                .font(theme.mono_xs)
                .color(theme.muted)
                .a11y_hidden()
        }))
    }
}
