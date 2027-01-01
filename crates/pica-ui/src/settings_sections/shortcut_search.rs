//! One categorized set of results for the section rail, scroll target, and shortcut list.
use pica_workbench::actions::{
    EXPORT_DOCUMENT_ID, FIND_DOCUMENT_ID, FORMAT_DOCUMENT_ID, INSERT_MEDIA_ID, LIST_BOOKMARKS_ID,
    LOCAL_HISTORY_ID, NEW_WINDOW_ID, NEXT_BOOKMARK_ID, OPEN_SETTINGS_ID, PREV_BOOKMARK_ID,
    QUICK_NOTE_ID, REPLACE_DOCUMENT_ID, TOGGLE_BOOKMARK_ID, TOGGLE_DRAFT_ID, TOGGLE_OUTLINE_ID,
    TOGGLE_PROJECTION_ID, TOGGLE_SECTION_FOLD_ID, WORKSPACE_SEARCH_ID, rebindable_actions,
};
use pica_workbench::keybindings::{KeyChord, ShortcutPlatform};
use rune::{El, col, row, text};

use super::SettingsSection;
use crate::i18n::tr;
use crate::keybindings::fixed_binding_title;
use crate::settings::SettingsPanel;
use crate::theme::WorkbenchTheme;

/// Logical shortcut groups rendered as separate cards in Settings -> Keyboard shortcuts (#740).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ShortcutCategory {
    WindowTabs,
    FilesWorkspace,
    NavigationView,
    SearchBookmarks,
    EditingFormatting,
}

impl ShortcutCategory {
    pub(super) const ALL: [Self; 5] = [
        Self::WindowTabs,
        Self::FilesWorkspace,
        Self::NavigationView,
        Self::SearchBookmarks,
        Self::EditingFormatting,
    ];

    pub(super) const fn key_suffix(self) -> &'static str {
        match self {
            Self::WindowTabs => "window-tabs",
            Self::FilesWorkspace => "files-workspace",
            Self::NavigationView => "navigation-view",
            Self::SearchBookmarks => "search-bookmarks",
            Self::EditingFormatting => "editing-formatting",
        }
    }

    pub(super) fn title(self) -> String {
        tr(match self {
            Self::WindowTabs => "keybindings.cat_window_tabs",
            Self::FilesWorkspace => "keybindings.cat_files_workspace",
            Self::NavigationView => "keybindings.cat_navigation_view",
            Self::SearchBookmarks => "keybindings.cat_search_bookmarks",
            Self::EditingFormatting => "keybindings.cat_editing_formatting",
        })
    }

    pub(super) fn for_action(action_id: &str) -> Self {
        match action_id {
            OPEN_SETTINGS_ID | NEW_WINDOW_ID | QUICK_NOTE_ID => Self::WindowTabs,
            EXPORT_DOCUMENT_ID | LOCAL_HISTORY_ID | TOGGLE_DRAFT_ID => Self::FilesWorkspace,
            TOGGLE_OUTLINE_ID | TOGGLE_PROJECTION_ID | TOGGLE_SECTION_FOLD_ID => {
                Self::NavigationView
            }
            FIND_DOCUMENT_ID | REPLACE_DOCUMENT_ID | WORKSPACE_SEARCH_ID | TOGGLE_BOOKMARK_ID
            | NEXT_BOOKMARK_ID | PREV_BOOKMARK_ID | LIST_BOOKMARKS_ID => Self::SearchBookmarks,
            INSERT_MEDIA_ID | FORMAT_DOCUMENT_ID => Self::EditingFormatting,
            _ => Self::EditingFormatting,
        }
    }

    pub(super) fn for_fixed_owner(owner: &str) -> Self {
        match owner {
            "Close Tab" | "Close Pane" | "Split Right" | "Focus Next Pane"
            | "Reopen Closed Tab" | "Previous Tab" | "Next Tab" | "Switch Tab" | "Quit" => {
                Self::WindowTabs
            }
            "New File" | "Open Folder" | "Open File" | "Save" | "Save As" | "Rename" => {
                Self::FilesWorkspace
            }
            "Quick Open" | "Toggle Sidebar" | "Go Back" | "Go Forward" | "Zoom In" | "Zoom Out"
            | "Actual Size" => Self::NavigationView,
            _ => Self::EditingFormatting,
        }
    }
}

pub(super) enum ShortcutTarget {
    Editable(&'static str),
    Fixed { key: String, label: String },
}

pub(super) struct ShortcutRow {
    pub(super) category: ShortcutCategory,
    pub(super) title: String,
    pub(super) target: ShortcutTarget,
    pub(super) exact: bool,
}

pub(crate) fn first_shortcut_key(panel: &SettingsPanel) -> Option<String> {
    matching_shortcuts(panel)
        .into_iter()
        .next()
        .map(|row| match row.target {
            ShortcutTarget::Editable(id) => format!("settings-kb-row-{id}"),
            ShortcutTarget::Fixed { key, .. } => key,
        })
}

pub(super) fn matching_shortcuts(panel: &SettingsPanel) -> Vec<ShortcutRow> {
    let kb = panel.keybindings();
    let platform = kb.platform();
    let query = panel.search_query().trim();
    let mut matches = Vec::new();
    let add = |matches: &mut Vec<ShortcutRow>,
               category: ShortcutCategory,
               name: &str,
               title: String,
               chord: Option<&KeyChord>,
               id: Option<&'static str>| {
        let label = chord.map(|c| c.label(platform)).unwrap_or_default();
        let spec = chord.map(KeyChord::to_spec).unwrap_or_default();
        let plus = spec.replace('-', "+");
        let cat_title = category.title();
        if !query.is_empty()
            && !SettingsSection::Keybindings
                .row_matches(query, &[name, &title, &cat_title, &label, &spec, &plus])
        {
            return;
        }
        let exact = !query.is_empty()
            && [&label, &spec, &plus]
                .iter()
                .any(|s| s.eq_ignore_ascii_case(query));
        let target = match id {
            Some(action) => ShortcutTarget::Editable(action),
            None => ShortcutTarget::Fixed {
                key: format!("settings-kb-fixed-{spec}"),
                label,
            },
        };
        matches.push(ShortcutRow {
            category,
            title,
            target,
            exact,
        });
    };

    for action in rebindable_actions() {
        add(
            &mut matches,
            ShortcutCategory::for_action(action.id),
            action.id,
            tr(action.title_key),
            kb.chord(action.id),
            Some(action.id),
        );
    }

    let mut emitted_switch_tab = false;
    let mut emitted_heading_level = false;
    for binding in kb.fixed_bindings() {
        // When browsing (empty query), collapse repetitive 1..9 tab switches and
        // 0..6 heading levels into one crisp range row each; keep every individual
        // binding searchable when the user types a specific chord like `Cmd+3`.
        if query.is_empty() && binding.owner == "Switch Tab" {
            if !emitted_switch_tab {
                emitted_switch_tab = true;
                let range_label = match platform {
                    ShortcutPlatform::Mac => "⌘1 – ⌘9".to_owned(),
                    ShortcutPlatform::Other => "Ctrl+1 – Ctrl+9".to_owned(),
                };
                matches.push(ShortcutRow {
                    category: ShortcutCategory::WindowTabs,
                    title: fixed_binding_title("Switch Tab"),
                    target: ShortcutTarget::Fixed {
                        key: "settings-kb-fixed-switch-tab".to_owned(),
                        label: range_label,
                    },
                    exact: false,
                });
            }
            continue;
        }
        if query.is_empty() && binding.owner == "Heading Level" {
            if !emitted_heading_level {
                emitted_heading_level = true;
                let range_label = match platform {
                    ShortcutPlatform::Mac => "⌥⌘0 – ⌥⌘6".to_owned(),
                    ShortcutPlatform::Other => "Ctrl+Alt+0 – 6".to_owned(),
                };
                matches.push(ShortcutRow {
                    category: ShortcutCategory::EditingFormatting,
                    title: fixed_binding_title("Heading Level"),
                    target: ShortcutTarget::Fixed {
                        key: "settings-kb-fixed-heading-level".to_owned(),
                        label: range_label,
                    },
                    exact: false,
                });
            }
            continue;
        }
        add(
            &mut matches,
            ShortcutCategory::for_fixed_owner(&binding.owner),
            &binding.owner,
            fixed_binding_title(&binding.owner),
            Some(&binding.chord),
            None,
        );
    }
    // Keep partial matches such as Ctrl+F2 after the exact Ctrl+F match.
    matches.sort_by_key(|row| !row.exact);
    matches
}

pub(super) fn fixed_row(key: String, title: String, label: String, theme: WorkbenchTheme) -> El {
    let note = tr("keybindings.fixed");
    row()
        .key(key)
        .w_full()
        .items_center()
        .gap(10.)
        .py(6.)
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(3.)
                .child(
                    text(title)
                        .font(theme.ui)
                        .color(theme.ink)
                        .w_full()
                        .wrap_anywhere(),
                )
                .child(
                    text(note)
                        .font(theme.detail)
                        .color(theme.muted)
                        .w_full()
                        .wrap_anywhere(),
                ),
        )
        .child(
            text(label)
                .font(theme.detail.mono())
                .color(theme.ink)
                .px(8.)
                .py(5.)
                .radius(5.)
                .fill(theme.sunken)
                .shrink_by(0.0),
        )
}
