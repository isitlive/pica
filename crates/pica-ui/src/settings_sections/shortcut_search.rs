//! One set of results for the section rail, scroll target and shortcut list.
use pica_workbench::actions::rebindable_actions;
use pica_workbench::keybindings::KeyChord;
use rune::{El, col, row, text};

use super::SettingsSection;
use crate::i18n::tr;
use crate::keybindings::fixed_binding_title;
use crate::settings::SettingsPanel;
use crate::theme::WorkbenchTheme;

pub(super) enum ShortcutTarget {
    Editable(&'static str),
    Fixed { key: String, label: String },
}

pub(super) struct ShortcutRow {
    pub(super) title: String,
    pub(super) target: ShortcutTarget,
    exact: bool,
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
    let query = panel.search_query().trim();
    let mut matches = Vec::new();
    let mut add =
        |name: &str, title: String, chord: Option<&KeyChord>, id: Option<&'static str>| {
            let label = chord.map(|c| c.label(kb.platform())).unwrap_or_default();
            let spec = chord.map(KeyChord::to_spec).unwrap_or_default();
            let plus = spec.replace('-', "+");
            if !query.is_empty()
                && !SettingsSection::Keybindings
                    .row_matches(query, &[name, &title, &label, &spec, &plus])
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
                title,
                target,
                exact,
            });
        };
    for action in rebindable_actions() {
        add(
            action.id,
            tr(action.title_key),
            kb.chord(action.id),
            Some(action.id),
        );
    }
    for binding in kb.fixed_bindings() {
        add(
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
                .fill(theme.sunken),
        )
}
