//! Application menus built from a single declarative [`MenuSpec`] tree over
//! the closed command/action registries, active plugins, keybindings, and recents.
//! Supplies native OS [`rune::MenuItem`]s and the in-window [`rune_kit::Menubar`].

use crate::commands::CommandId;
use crate::i18n::tr;
use crate::keybindings::KeybindingsHost;
use crate::state::{WindowHost as _, WorkbenchState};
use pica_settings::{PluginSettings, RecentEntry};
use pica_workbench::actions::{self, ActionSurface, ActionTarget, MenuSection};
use rune::{El, Tx};
use rune_kit::{ControlSize, Kit, Menu, MenuEntry, MenuItem as KitMenuItem, Menubar, MenubarMenu};

#[cfg(test)]
#[path = "menus_tests.rs"]
mod tests;

/// Action emitted when any menu item (native or in-window) is invoked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuCommand {
    /// Dispatch a registered product action ID from `pica_workbench::actions`.
    Action(&'static str),
    /// Dispatch a registered command from `crate::commands::CommandId`.
    Command(CommandId),
    /// Open an existing file picker.
    OpenFile,
    /// Open a recent file or workspace path.
    OpenRecent(String),
    /// Clear recent history.
    ClearRecents,
    /// Save the active document (or open Settings draft).
    Save,
    /// Save As dialog.
    SaveAs,
    /// Rename the active entry (`F2`).
    RenameEntry,
    /// Close the active tab.
    CloseTab,
    Cut,
    Copy,
    Paste,
    PastePlain,
    /// Cycle Light / Dark theme.
    ToggleTheme,
    /// Editor or PDF zoom in (`Mod+=`).
    ZoomIn,
    /// Editor or PDF zoom out (`Mod+-`).
    ZoomOut,
    /// Reset editor or PDF zoom (`Mod+0`).
    ZoomReset,
    /// Navigate back in history.
    GoBack,
    /// Navigate forward in history.
    GoForward,
    /// Close active pane (`Mod+Shift+W`).
    ClosePane,
    /// Activate previous tab.
    PrevTab,
    /// Activate next tab.
    NextTab,
    /// Open Settings → Statistics.
    OpenStatistics,
    /// Open Settings → About.
    About,
    /// Open Settings → About and run a manual release check.
    CheckUpdates,
}

/// Snapshot of state needed to render the menubar without borrowing mutable state.
#[derive(Clone, Debug)]
pub(crate) struct MenuSnapshot {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub open_menu: Option<String>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub open_submenu: Option<String>,
    pub plugins: PluginSettings,
    pub target: ActionTarget,
    pub is_read_only: bool,
    pub is_workspace: bool,
    pub is_single_file: bool,
    pub is_quick_note: bool,
    pub recents: Vec<RecentEntry>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub has_active_tab: bool,
    pub has_closed_tab: bool,
    pub can_split: bool,
    pub can_close_pane: bool,
    pub sidebar_visible: bool,
    pub outline_visible: bool,
    pub comments_visible: bool,
    pub focus_writing: bool,
    pub agent_read_only: bool,
}

#[derive(Clone, Copy)]
enum ShortcutSpec {
    None,
    Action(&'static str),
    Command(CommandId),
    Mod(&'static str),
    ModShift(&'static str),
    Fixed(&'static str),
    Platform {
        disp_mac: &'static str,
        disp_other: &'static str,
        native_mac: &'static str,
        native_other: &'static str,
    },
}

fn parse_display_shortcut(label: &str) -> Option<rune::Shortcut> {
    if label.is_empty() {
        return None;
    }
    if cfg!(target_os = "macos") {
        let mut parts = Vec::new();
        let mut rest = label;
        loop {
            if let Some(next) = rest.strip_prefix('⌘') {
                parts.push("Cmd");
                rest = next;
            } else if let Some(next) = rest.strip_prefix('⇧') {
                parts.push("Shift");
                rest = next;
            } else if let Some(next) = rest.strip_prefix('⌥') {
                parts.push("Alt");
                rest = next;
            } else {
                break;
            }
        }
        let key = match rest {
            "↵" => "Return",
            "→" => "Right",
            "←" => "Left",
            other => other,
        };
        parts.push(key);
        parts.join("+").parse().ok()
    } else {
        label.replace("Enter", "Return").parse().ok()
    }
}

impl ShortcutSpec {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn display_label(self, keybindings: &KeybindingsHost) -> Option<String> {
        let primary = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        match self {
            Self::None => None,
            Self::Action(id) => keybindings.label(id),
            Self::Command(cmd) => {
                let s = cmd.spec().shortcut_label(keybindings);
                (!s.is_empty()).then_some(s)
            }
            Self::Mod(k) => Some(format!("{primary}{k}")),
            Self::ModShift(k) => Some(format!("{primary}Shift+{k}")),
            Self::Fixed(k) => Some(k.to_owned()),
            Self::Platform {
                disp_mac,
                disp_other,
                ..
            } => Some(
                if cfg!(target_os = "macos") {
                    disp_mac
                } else {
                    disp_other
                }
                .to_owned(),
            ),
        }
    }

    fn native_shortcut(self, keybindings: &KeybindingsHost) -> Option<rune::Shortcut> {
        let prefix = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        match self {
            Self::None => None,
            Self::Action(id) => action_shortcut(keybindings, id),
            Self::Command(cmd) => action_shortcut(keybindings, cmd.id())
                .or_else(|| cmd.spec().shortcut().and_then(parse_display_shortcut)),
            Self::Mod(k) => format!("{prefix}+{k}").parse().ok(),
            Self::ModShift(k) => format!("{prefix}+Shift+{k}").parse().ok(),
            Self::Fixed(k) => k.parse().ok(),
            Self::Platform {
                native_mac,
                native_other,
                ..
            } => if cfg!(target_os = "macos") {
                native_mac
            } else {
                native_other
            }
            .parse()
            .ok(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuScope {
    Both,
    MenubarOnly,
}

struct MenuItemSpec {
    native_id: &'static str,
    label: String,
    shortcut: ShortcutSpec,
    enabled: bool,
    checked: Option<bool>,
    cmd: MenuCommand,
    scope: MenuScope,
}

enum MenuEntrySpec {
    Item(MenuItemSpec),
    Submenu {
        id: &'static str,
        title: String,
        entries: Vec<MenuEntrySpec>,
    },
    Separator(MenuScope),
    Recents,
    PluginSection(MenuSection),
}

struct MenuSpec {
    menubar_key: &'static str,
    native_top: &'static str,
    title: String,
    entries: Vec<MenuEntrySpec>,
}

fn action_shortcut(keybindings: &KeybindingsHost, action_id: &str) -> Option<rune::Shortcut> {
    keybindings
        .chord(action_id)
        .and_then(|chord| chord.strokes.first())
        .and_then(crate::keybindings::stroke_to_rune_shortcut)
}

fn plugin_actions_for(
    snapshot: &MenuSnapshot,
    section: MenuSection,
) -> Vec<actions::ResolvedAction> {
    actions::visible_actions(ActionSurface::Menu, &snapshot.target, &snapshot.plugins)
        .into_iter()
        .filter(|resolved| {
            resolved.spec.menu_section == Some(section)
                && !matches!(
                    resolved.spec.id,
                    actions::OPEN_SETTINGS_ID
                        | actions::NEW_WINDOW_ID
                        | actions::SHOW_COMMAND_PALETTE_ID
                        | actions::TOGGLE_OUTLINE_ID
                        | actions::TOGGLE_PROJECTION_ID
                        | actions::WORKSPACE_SEARCH_ID
                        | actions::LIST_BOOKMARKS_ID
                        | actions::INSERT_MEDIA_ID
                        | actions::INSERT_PDF_PAGE_LINK_ID
                        | actions::FORMAT_DOCUMENT_ID
                )
        })
        .collect()
}

fn recent_label(recent: &RecentEntry) -> (String, String) {
    let path_str = recent.path.display().to_string();
    let label = recent
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&path_str)
        .to_owned();
    (label, path_str)
}

macro_rules! menu_entries {
    (@push $out:ident;) => {};
    (@push $out:ident; cmd $id:literal, $label:expr, $en:expr => $cmd:expr; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::Item(MenuItemSpec {
            native_id: $id, label: $label, shortcut: ShortcutSpec::Command($cmd), enabled: $en,
            checked: None, cmd: MenuCommand::Command($cmd), scope: MenuScope::Both,
        }));
        menu_entries!(@push $out; $($rest)*);
    };
    (@push $out:ident; cmd_check $id:literal, $label:expr, $en:expr, $chk:expr => $cmd:expr; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::Item(MenuItemSpec {
            native_id: $id, label: $label, shortcut: ShortcutSpec::Command($cmd), enabled: $en,
            checked: Some($chk), cmd: MenuCommand::Command($cmd), scope: MenuScope::Both,
        }));
        menu_entries!(@push $out; $($rest)*);
    };
    (@push $out:ident; item $id:literal, $label:expr, $sc:expr, $en:expr => $cmd:expr; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::Item(MenuItemSpec {
            native_id: $id, label: $label, shortcut: $sc, enabled: $en,
            checked: None, cmd: $cmd, scope: MenuScope::Both,
        }));
        menu_entries!(@push $out; $($rest)*);
    };
    (@push $out:ident; bar $label:expr, $sc:expr, $en:expr => $cmd:expr; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::Item(MenuItemSpec {
            native_id: "", label: $label, shortcut: $sc, enabled: $en,
            checked: None, cmd: $cmd, scope: MenuScope::MenubarOnly,
        }));
        menu_entries!(@push $out; $($rest)*);
    };
    (@push $out:ident; sep; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::Separator(MenuScope::Both));
        menu_entries!(@push $out; $($rest)*);
    };
    (@push $out:ident; bar_sep; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::Separator(MenuScope::MenubarOnly));
        menu_entries!(@push $out; $($rest)*);
    };
    (@push $out:ident; recents; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::Recents);
        menu_entries!(@push $out; $($rest)*);
    };
    (@push $out:ident; plugins $sec:expr; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::PluginSection($sec));
        menu_entries!(@push $out; $($rest)*);
    };
    (@push $out:ident; sub $id:literal, $title:expr => [$($inner:tt)*]; $($rest:tt)*) => {
        $out.push(MenuEntrySpec::Submenu {
            id: $id,
            title: $title,
            entries: menu_entries![$($inner)*],
        });
        menu_entries!(@push $out; $($rest)*);
    };
    ($($tt:tt)*) => {{
        #[allow(unused_imports)]
        use CommandId as Cmd;
        #[allow(unused_imports)]
        use MenuCommand as C;
        #[allow(unused_imports)]
        use ShortcutSpec as S;
        let mut out = Vec::new();
        menu_entries!(@push out; $($tt)*);
        out
    }};
}

/// Single authoritative menu tree shared by both [`menubar_view`] and [`native_menu_items`].
fn build_menu_specs(snapshot: &MenuSnapshot) -> Vec<MenuSpec> {
    let has_doc = snapshot.target.document().is_some();
    let has_tab = snapshot.has_active_tab || snapshot.target != ActionTarget::NoDocument;
    let editable = has_doc && !snapshot.is_read_only;
    let is_pdf = matches!(snapshot.target, ActionTarget::Pdf);
    let can_edit_md = snapshot.target.is_markdown() && !snapshot.is_read_only;

    vec![
        MenuSpec {
            menubar_key: "menu-file",
            native_top: "File",
            title: tr("menu.file"),
            entries: menu_entries![
                cmd "native-file-new", tr("menu.new_file"), true => Cmd::NewNote;
                cmd "native-file-quick-note", tr("welcome.quick_note"), true => Cmd::QuickNote;
                item "native-file-new-window", tr("menu.new_window"), S::Action(actions::NEW_WINDOW_ID), true => C::Action(actions::NEW_WINDOW_ID);
                cmd "native-file-launcher", tr("menu.show_launcher"), true => Cmd::ShowLauncher;
                item "native-file-open-file", tr("menu.open_file"), S::ModShift("O"), true => C::OpenFile;
                cmd "native-file-open-folder", tr("menu.open_folder"), true => Cmd::OpenFolder;
                recents;
                item "native-file-save", tr("menu.save"), S::Mod("S"), editable => C::Save;
                item "native-file-save-as", tr("menu.save_as"), S::ModShift("S"), has_doc => C::SaveAs;
                cmd "native-file-local-history", tr("desk.history"), has_doc => Cmd::LocalHistory;
                cmd "native-file-move-workspace", tr("shell.move_to_workspace"), has_doc && (snapshot.is_single_file || snapshot.is_quick_note) => Cmd::MoveToWorkspace;
                cmd "native-file-promote-workspace", tr("shell.open_folder_as_workspace"), snapshot.is_single_file => Cmd::PromoteToWorkspace;
                cmd "native-file-print", tr("menu.print"), has_doc || is_pdf => Cmd::PrintDocument;
                item "native-file-rename", tr("menu.rename_entry"), S::Fixed("F2"), has_doc && snapshot.is_workspace => C::RenameEntry;
                plugins MenuSection::File;
                cmd "native-file-publish-panel", tr("publish_center.panel"), snapshot.is_workspace && snapshot.plugins.enabled(pica_workbench::plugins::ids::SITE_PUBLISHING) => Cmd::OpenPublish;
                sep;
                bar tr("menu.settings"), S::Action(actions::OPEN_SETTINGS_ID), true => C::Action(actions::OPEN_SETTINGS_ID);
                item "native-file-close-tab", tr("menu.close_tab"), S::Mod("W"), has_tab => C::CloseTab;
                cmd "native-file-reopen-tab", tr("menu.reopen_closed_tab"), snapshot.has_closed_tab => Cmd::ReopenClosedTab;
                bar_sep;
                bar tr("menu.about"), S::None, true => C::About;
                bar tr("settings.about_check_updates"), S::None, true => C::CheckUpdates;
                bar tr("menu.quit"), S::Mod("Q"), true => C::Command(Cmd::Quit);
            ],
        },
        MenuSpec {
            menubar_key: "menu-edit",
            native_top: "Edit",
            title: tr("menu.edit"),
            entries: menu_entries![
                cmd "native-edit-undo", tr("menu.undo"), editable && snapshot.can_undo => Cmd::Undo;
                cmd "native-edit-redo", tr("menu.redo"), editable && snapshot.can_redo => Cmd::Redo;
                sep;
                item "native-edit-cut", tr("menu.cut"), S::Mod("X"), editable => C::Cut;
                item "native-edit-copy", tr("menu.copy"), S::Mod("C"), has_doc => C::Copy;
                item "native-edit-paste", tr("menu.paste"), S::Mod("V"), editable => C::Paste;
                item "native-edit-paste-plain", tr("menu.paste_plain"), S::ModShift("V"), editable => C::PastePlain;
                cmd "native-edit-select-all", tr("menu.select_all"), has_doc => Cmd::SelectAll;
                sep;
                sub "native-edit-format", tr("menu.format") => [
                    cmd "native-format-bold", tr("menu.bold"), can_edit_md => Cmd::ToggleBold;
                    cmd "native-format-italic", tr("menu.italic"), can_edit_md => Cmd::ToggleItalic;
                    cmd "native-format-code", tr("menu.inline_code"), can_edit_md => Cmd::ToggleCode;
                    cmd "native-format-strike", tr("menu.strikethrough"), can_edit_md => Cmd::ToggleStrikethrough;
                    cmd "native-format-highlight", tr("menu.highlight"), can_edit_md => Cmd::ToggleHighlight;
                    sep;
                    cmd "native-format-link", tr("menu.insert_link"), can_edit_md => Cmd::InsertLink;
                    item "native-format-document", tr("menu.format_document"), S::Action(actions::FORMAT_DOCUMENT_ID), can_edit_md => C::Action(actions::FORMAT_DOCUMENT_ID);
                ];
                sub "native-edit-heading", tr("menu.heading") => [
                    cmd "native-heading-0", tr("menu.paragraph"), can_edit_md => Cmd::SetParagraph;
                    sep;
                    cmd "native-heading-1", tr("menu.heading_1"), can_edit_md => Cmd::SetHeading1;
                    cmd "native-heading-2", tr("menu.heading_2"), can_edit_md => Cmd::SetHeading2;
                    cmd "native-heading-3", tr("menu.heading_3"), can_edit_md => Cmd::SetHeading3;
                    cmd "native-heading-4", tr("menu.heading_4"), can_edit_md => Cmd::SetHeading4;
                    cmd "native-heading-5", tr("menu.heading_5"), can_edit_md => Cmd::SetHeading5;
                    cmd "native-heading-6", tr("menu.heading_6"), can_edit_md => Cmd::SetHeading6;
                ];
                sub "native-edit-lists", tr("menu.lists_blocks") => [
                    cmd "native-list-unordered", tr("menu.unordered_list"), can_edit_md => Cmd::ToggleUnorderedList;
                    cmd "native-list-ordered", tr("menu.ordered_list"), can_edit_md => Cmd::ToggleOrderedList;
                    cmd "native-list-task", tr("menu.task_list"), can_edit_md => Cmd::ToggleTaskList;
                    cmd "native-task-toggle", tr("menu.toggle_task"), can_edit_md => Cmd::ToggleTaskCheckbox;
                    sep;
                    cmd "native-blockquote", tr("menu.blockquote"), can_edit_md => Cmd::ToggleBlockquote;
                ];
                sub "native-edit-insert", tr("menu.insert") => [
                    cmd "native-insert-table", tr("menu.insert_table"), can_edit_md => Cmd::InsertTable;
                    cmd "native-insert-code", tr("menu.insert_code_block"), can_edit_md => Cmd::InsertCodeBlock;
                    cmd "native-insert-math", tr("menu.insert_math_block"), can_edit_md => Cmd::InsertMathBlock;
                    cmd "native-insert-hr", tr("menu.insert_horizontal_rule"), can_edit_md => Cmd::InsertHorizontalRule;
                    sep;
                    item "native-insert-media", tr("menu.insert_media"), S::Action(actions::INSERT_MEDIA_ID), can_edit_md => C::Action(actions::INSERT_MEDIA_ID);
                    item "native-insert-pdf-link", tr("menu.insert_pdf_page_link"), S::Action(actions::INSERT_PDF_PAGE_LINK_ID), can_edit_md => C::Action(actions::INSERT_PDF_PAGE_LINK_ID);
                ];
                sep;
                cmd "native-edit-find", tr("menu.find"), has_doc || is_pdf => Cmd::Find;
                item "native-edit-replace", tr("menu.replace"), S::Action(actions::REPLACE_DOCUMENT_ID), editable => C::Action(actions::REPLACE_DOCUMENT_ID);
                cmd "native-edit-add-comment", tr("menu.add_comment"), snapshot.target.is_markdown() => Cmd::AddComment;
                plugins MenuSection::Edit;
            ],
        },
        MenuSpec {
            menubar_key: "menu-view",
            native_top: "View",
            title: tr("menu.view"),
            entries: menu_entries![
                cmd_check "native-view-sidebar", tr("menu.toggle_sidebar"), true, snapshot.sidebar_visible => Cmd::ToggleSidebar;
                cmd_check "native-view-outline", tr("menu.toggle_outline"), true, snapshot.outline_visible => Cmd::ToggleOutline;
                cmd_check "native-view-comments", tr("menu.toggle_comments"), true, snapshot.comments_visible => Cmd::ToggleComments;
                cmd_check "native-view-focus", tr("menu.focus_writing"), snapshot.is_workspace && has_doc, snapshot.focus_writing => Cmd::FocusWriting;
                cmd "native-view-notifications", tr("menu.view_notifications"), true => Cmd::ToggleNotifications;
                item "native-view-palette", tr("command_palette.title"), S::Action(actions::SHOW_COMMAND_PALETTE_ID), true => C::Action(actions::SHOW_COMMAND_PALETTE_ID);
                sep;
                item "native-view-projection", tr("menu.toggle_projection"), S::Action(actions::TOGGLE_PROJECTION_ID), snapshot.target.is_markdown() => C::Action(actions::TOGGLE_PROJECTION_ID);
                item "native-view-theme", tr("menu.toggle_theme"), S::None, true => C::ToggleTheme;
                cmd "native-view-syntax-studio", tr("syntax_studio.title"), true => Cmd::OpenSyntaxStudio;
                cmd_check "native-view-agent-ro", tr("menu.agent_read_only"), true, snapshot.agent_read_only => Cmd::ToggleAgentReadOnly;
                sep;
                item "native-view-zoom-in", tr("menu.zoom_in"), S::Platform { disp_mac: "⌘+", disp_other: "Ctrl++", native_mac: "Cmd+=", native_other: "Ctrl+=" }, true => C::ZoomIn;
                item "native-view-zoom-out", tr("menu.zoom_out"), S::Mod("-"), true => C::ZoomOut;
                item "native-view-zoom-reset", tr("menu.actual_size"), S::Mod("0"), true => C::ZoomReset;
                plugins MenuSection::View;
            ],
        },
        MenuSpec {
            menubar_key: "menu-go",
            native_top: "Go",
            title: tr("menu.go"),
            entries: menu_entries![
                item "native-go-back", tr("menu.go_back"), S::Platform { disp_mac: "⌘[", disp_other: "Alt+←", native_mac: "Cmd+[", native_other: "Alt+Left" }, snapshot.can_go_back => C::GoBack;
                item "native-go-forward", tr("menu.go_forward"), S::Platform { disp_mac: "⌘]", disp_other: "Alt+→", native_mac: "Cmd+]", native_other: "Alt+Right" }, snapshot.can_go_forward => C::GoForward;
                sep;
                cmd "native-go-quick-open", tr(if snapshot.is_workspace { "menu.go_to_file" } else { "quick_open.open_tabs" }), snapshot.is_workspace || has_tab => Cmd::QuickOpen;
                cmd "native-go-search-workspace", tr("menu.search_workspace"), snapshot.is_workspace => Cmd::WorkspaceSearch;
                cmd "native-go-folders", tr("activity.folders"), snapshot.is_workspace => Cmd::OpenFolders;
                cmd "native-go-bookmarks", tr("menu.list_bookmarks"), snapshot.target.is_markdown() => Cmd::ListBookmarks;
            ],
        },
        MenuSpec {
            menubar_key: "menu-window",
            native_top: "Window",
            title: tr("menu.window"),
            entries: menu_entries![
                cmd "native-window-split-right", tr("menu.split_right"), snapshot.can_split => Cmd::SplitRight;
                item "native-window-close-pane", tr("menu.close_pane"), S::ModShift("W"), snapshot.can_close_pane => C::ClosePane;
                cmd "native-window-focus-next-pane", tr("menu.focus_next_pane"), snapshot.can_close_pane => Cmd::FocusNextPane;
                sep;
                item "native-window-prev-tab", tr("menu.previous_tab"), S::ModShift("["), true => C::PrevTab;
                item "native-window-next-tab", tr("menu.next_tab"), S::ModShift("]"), true => C::NextTab;
            ],
        },
    ]
}

/// Builds the cross-platform in-window [`Menubar`] backed by `rune-kit`.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn menubar_view<S: 'static>(
    snapshot: &MenuSnapshot,
    keybindings: &KeybindingsHost,
    kit: &Kit,
    overlays: &mut Vec<El>,
    on_open_change: impl Fn(&mut S, Option<String>) + Clone + 'static,
    on_submenu_change: impl Fn(&mut S, Option<String>) + Clone + 'static,
    on_command: impl Fn(&mut S, MenuCommand, &mut Tx) + Clone + 'static,
) -> El {
    let open = snapshot.open_menu.as_deref();
    let open_sub = snapshot.open_submenu.as_deref();
    let make_item = |label: String,
                     shortcut: Option<String>,
                     enabled: bool,
                     checked: Option<bool>,
                     cmd: MenuCommand| {
        let on_cmd = on_command.clone();
        let on_close = on_open_change.clone();
        let on_close_sub = on_submenu_change.clone();
        let mut entry = KitMenuItem::new(label).disabled(!enabled);
        if let Some(sc) = shortcut {
            entry = entry.shortcut(sc);
        }
        if let Some(is_checked) = checked {
            entry = entry.checked(is_checked);
        }
        entry.on_select_tx(move |state: &mut S, tx| {
            on_close_sub(state, None);
            on_close(state, None);
            on_cmd(state, cmd.clone(), tx);
        })
    };

    let submenu = |id: &'static str, title: String, entries: Vec<_>| {
        let on_sub = on_submenu_change.clone();
        KitMenuItem::new(title)
            .key(id)
            .disabled(entries.is_empty())
            .submenu(entries, open_sub == Some(id))
            .on_submenu(move |state: &mut S, is_open| {
                on_sub(state, is_open.then(|| id.to_owned()));
            })
    };

    let mut bar = Menubar::new("workbench-menubar")
        .control_size(ControlSize::Small)
        .open(open)
        .on_open_change({
            let on_change = on_open_change.clone();
            let on_sub = on_submenu_change.clone();
            move |state: &mut S, next| {
                on_sub(state, None);
                on_change(state, next.map(str::to_owned));
            }
        });

    for spec in build_menu_specs(snapshot) {
        let mut menu = Menu::new(spec.menubar_key).open(open == Some(spec.menubar_key));
        for entry_spec in spec.entries {
            match entry_spec {
                MenuEntrySpec::Item(it) => {
                    menu = menu.item(make_item(
                        it.label,
                        it.shortcut.display_label(keybindings),
                        it.enabled,
                        it.checked,
                        it.cmd,
                    ));
                }
                MenuEntrySpec::Submenu { id, title, entries } => {
                    let mut sub_entries = Vec::with_capacity(entries.len());
                    for sub_entry in entries {
                        match sub_entry {
                            MenuEntrySpec::Item(it) => {
                                sub_entries.push(MenuEntry::item(make_item(
                                    it.label,
                                    it.shortcut.display_label(keybindings),
                                    it.enabled,
                                    it.checked,
                                    it.cmd,
                                )));
                            }
                            MenuEntrySpec::Separator(_) => sub_entries.push(MenuEntry::Separator),
                            _ => {}
                        }
                    }
                    menu = menu.item(submenu(id, title, sub_entries));
                }
                MenuEntrySpec::Separator(_) => menu = menu.separator(),
                MenuEntrySpec::Recents => {
                    let mut entries = Vec::new();
                    for recent in snapshot.recents.iter().take(10) {
                        let (label, path) = recent_label(recent);
                        entries.push(MenuEntry::item(make_item(
                            label,
                            None,
                            true,
                            None,
                            MenuCommand::OpenRecent(path),
                        )));
                    }
                    if !entries.is_empty() {
                        entries.push(MenuEntry::Separator);
                        entries.push(MenuEntry::item(make_item(
                            tr("menu.clear_recents"),
                            None,
                            true,
                            None,
                            MenuCommand::ClearRecents,
                        )));
                    }
                    menu = menu
                        .item(submenu(
                            "native-file-open-recent",
                            tr("menu.open_recent"),
                            entries,
                        ))
                        .separator();
                }
                MenuEntrySpec::PluginSection(section) => {
                    let plugins = plugin_actions_for(snapshot, section);
                    if !plugins.is_empty() {
                        menu = menu.separator();
                        for resolved in plugins {
                            menu = menu.item(make_item(
                                resolved.spec.title(),
                                keybindings.label(resolved.spec.id),
                                resolved.enabled,
                                None,
                                MenuCommand::Action(resolved.spec.id),
                            ));
                        }
                    }
                }
            }
        }
        bar = bar.menu(MenubarMenu::new(spec.title, menu));
    }

    bar.build(kit, overlays)
}

// ── native.rs ─────────────────────────────────────────────────────────────────
// Native OS menu bar and Dock menu builders driven by `menus::build_menu_specs`.

/// Installs Rune's localized label resolver for native OS menu headers.
pub(crate) fn install_rune_labels() {
    use std::sync::Once;
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        rune::set_labels(|label| match label {
            rune::Label::Menu("File") => Some(tr("menu.file")),
            rune::Label::Menu("Edit") => Some(tr("menu.edit")),
            rune::Label::Menu("View") => Some(tr("menu.view")),
            rune::Label::Menu("Go") => Some(tr("menu.go")),
            rune::Label::Menu("Window") => Some(tr("menu.window")),
            rune::Label::Cut => Some(tr("menu.cut")),
            rune::Label::Copy => Some(tr("menu.copy")),
            rune::Label::Paste => Some(tr("menu.paste")),
            rune::Label::SelectAll => Some(tr("menu.select_all")),
            rune::Label::Undo => Some(tr("menu.undo")),
            rune::Label::Redo => Some(tr("menu.redo")),
            rune::Label::About(_) => Some(tr("menu.about")),
            rune::Label::Services => Some(tr("menu.services")),
            rune::Label::Hide(_) => Some(tr("menu.hide")),
            rune::Label::HideOthers => Some(tr("menu.hide_others")),
            rune::Label::ShowAll => Some(tr("menu.show_all")),
            rune::Label::Quit(_) => Some(tr("menu.quit")),
            rune::Label::CloseTab => Some(tr("tabs.close")),
            _ => None,
        });
    });
}

fn dispatch_native(state: &mut WorkbenchState, command: MenuCommand, tx: &mut Tx) {
    let key = WorkbenchState::event_key(tx).to_owned();
    crate::workbench_host::dispatch_menu_command(state, &key, command, tx);
}

/// Builds native OS [`rune::MenuItem`] entries installed on [`rune::App`].
pub(crate) fn native_menu_items(
    snapshot: &MenuSnapshot,
    keybindings: &KeybindingsHost,
) -> Vec<rune::MenuItem<WorkbenchState>> {
    let make = |id: &str,
                title: String,
                top: &'static str,
                shortcut: Option<rune::Shortcut>,
                enabled: bool,
                checked: Option<bool>,
                cmd: MenuCommand|
     -> rune::MenuItem<WorkbenchState> {
        let mut entry =
            rune::MenuItem::with_action(title, move |s: &mut WorkbenchState, tx: &mut Tx| {
                dispatch_native(s, cmd.clone(), tx);
            })
            .id(id)
            .menu(top)
            .enabled(enabled)
            .keys_first();
        if let Some(sc) = shortcut {
            entry = entry.key_equivalent(sc);
        }
        if let Some(is_checked) = checked {
            entry = entry.checked(is_checked);
        }
        entry
    };

    let mut items = Vec::new();
    items.push(
        rune::MenuItem::about(tr("menu.about"), |s, tx| {
            dispatch_native(s, MenuCommand::About, tx);
        })
        .id("native-app-about"),
    );
    items.push(
        rune::MenuItem::with_action(tr("settings.about_check_updates"), |s, tx| {
            dispatch_native(s, MenuCommand::CheckUpdates, tx);
        })
        .id("native-app-check-updates"),
    );
    let mut app_settings = rune::MenuItem::with_action(
        tr("menu.settings"),
        move |s: &mut WorkbenchState, tx: &mut Tx| {
            dispatch_native(s, MenuCommand::Action(actions::OPEN_SETTINGS_ID), tx);
        },
    )
    .id("native-app-settings")
    .keys_first();
    if let Some(sc) = action_shortcut(keybindings, actions::OPEN_SETTINGS_ID) {
        app_settings = app_settings.key_equivalent(sc);
    }
    items.push(app_settings);

    for spec in build_menu_specs(snapshot) {
        let top = spec.native_top;
        for entry_spec in spec.entries {
            match entry_spec {
                MenuEntrySpec::Item(it) if it.scope == MenuScope::Both => {
                    items.push(make(
                        it.native_id,
                        it.label,
                        top,
                        it.shortcut.native_shortcut(keybindings),
                        it.enabled,
                        it.checked,
                        it.cmd,
                    ));
                }
                MenuEntrySpec::Item(_) => {}
                MenuEntrySpec::Submenu { id, title, entries } => {
                    let mut children = Vec::with_capacity(entries.len());
                    for sub_entry in entries {
                        match sub_entry {
                            MenuEntrySpec::Item(it) if it.scope == MenuScope::Both => {
                                let cmd = it.cmd;
                                let mut child = rune::MenuItem::with_action(
                                    it.label,
                                    move |s: &mut WorkbenchState, tx: &mut Tx| {
                                        dispatch_native(s, cmd.clone(), tx);
                                    },
                                )
                                .id(it.native_id)
                                .enabled(it.enabled)
                                .keys_first();
                                if let Some(sc) = it.shortcut.native_shortcut(keybindings) {
                                    child = child.key_equivalent(sc);
                                }
                                if let Some(is_checked) = it.checked {
                                    child = child.checked(is_checked);
                                }
                                children.push(child);
                            }
                            MenuEntrySpec::Separator(MenuScope::Both) => {
                                children.push(rune::MenuItem::separator());
                            }
                            _ => {}
                        }
                    }
                    items.push(rune::MenuItem::submenu(title, children).id(id).menu(top));
                }
                MenuEntrySpec::Separator(MenuScope::Both) => {
                    items.push(rune::MenuItem::separator().menu(top));
                }
                MenuEntrySpec::Separator(MenuScope::MenubarOnly) => {}
                MenuEntrySpec::Recents => {
                    let mut recent_children = Vec::new();
                    for (idx, recent) in snapshot.recents.iter().take(10).enumerate() {
                        let (label, path_str) = recent_label(recent);
                        recent_children.push(
                            rune::MenuItem::with_action(
                                label,
                                move |s: &mut WorkbenchState, tx: &mut Tx| {
                                    dispatch_native(
                                        s,
                                        MenuCommand::OpenRecent(path_str.clone()),
                                        tx,
                                    );
                                },
                            )
                            .id(format!("native-recent-{idx}")),
                        );
                    }
                    if !recent_children.is_empty() {
                        recent_children.push(rune::MenuItem::separator());
                    }
                    recent_children.push(
                        rune::MenuItem::with_action(
                            tr("menu.clear_recents"),
                            move |s: &mut WorkbenchState, tx: &mut Tx| {
                                dispatch_native(s, MenuCommand::ClearRecents, tx);
                            },
                        )
                        .id("native-recent-clear")
                        .enabled(!snapshot.recents.is_empty()),
                    );
                    items.push(
                        rune::MenuItem::submenu(tr("menu.open_recent"), recent_children)
                            .id("native-file-open-recent")
                            .menu(top),
                    );
                    items.push(rune::MenuItem::separator().menu(top));
                }
                MenuEntrySpec::PluginSection(section) => {
                    let plugins = plugin_actions_for(snapshot, section);
                    if !plugins.is_empty() {
                        items.push(rune::MenuItem::separator().menu(top));
                        for resolved in plugins {
                            items.push(make(
                                &format!("native-action-{}", resolved.spec.id),
                                resolved.spec.title(),
                                top,
                                action_shortcut(keybindings, resolved.spec.id),
                                resolved.enabled,
                                None,
                                MenuCommand::Action(resolved.spec.id),
                            ));
                        }
                    }
                }
            }
        }
    }

    let make_dock = |id: &str, title: String, cmd: MenuCommand| -> rune::MenuItem<WorkbenchState> {
        rune::MenuItem::with_action(title, move |s: &mut WorkbenchState, tx: &mut Tx| {
            dispatch_native(s, cmd.clone(), tx);
        })
        .id(id)
        .dock()
    };
    items.push(make_dock(
        "native-dock-new-window",
        tr("menu.new_window"),
        MenuCommand::Action(actions::NEW_WINDOW_ID),
    ));
    items.push(make_dock(
        "native-dock-open-folder",
        tr("menu.open_folder"),
        MenuCommand::Command(CommandId::OpenFolder),
    ));
    items.push(rune::MenuItem::separator().dock());
    items.push(make_dock(
        "native-dock-statistics",
        tr("stats.nav_label"),
        MenuCommand::OpenStatistics,
    ));
    items.push(make_dock(
        "native-dock-settings",
        tr("menu.settings"),
        MenuCommand::Action(actions::OPEN_SETTINGS_ID),
    ));

    items
}
