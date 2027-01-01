use std::rc::Rc;

use rune::{El, ShortcutError, col, row, text};
use rune_kit::headless::{ShortcutRecorder, ShortcutRejection};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Keybind, glyphs};

use crate::i18n::{tr, tr_fmt};
use crate::keybindings::rune_shortcut_to_chord;
use crate::settings::{PanelLens, SettingsPanel};
use crate::theme::WorkbenchTheme;

use super::shortcut_search::{ShortcutCategory, ShortcutTarget, fixed_row, matching_shortcuts};
use super::{section_block, small_button};

/// Builds the categorized Keybindings section using `rune_kit::ShortcutRecorder`
/// for every rebindable workbench action plus conflict confirmation and Reset All.
pub(crate) fn keybindings_section<S: 'static>(
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let kit = theme.kit();
    let query = panel.search_query().trim().to_ascii_lowercase();
    let mut block = section_block(
        tr("keybindings.section_title"),
        tr("settings.kb_hint"),
        theme,
    );

    if let Some((target_id, chord, conflict_id)) = panel.pending_keybinding_conflict() {
        let confirm_lens = Rc::clone(&lens);
        let cancel_lens = Rc::clone(&lens);
        let label = chord.label(panel.keybindings().platform());
        let conflict_msg = tr_fmt!(
            "keybindings.conflict_action",
            chord => label,
            names => SettingsPanel::shortcut_title(conflict_id),
            target => SettingsPanel::shortcut_title(target_id);
            "Shortcut conflict"
        );
        let (_, warn_bg) = theme.callout_colors(crate::theme::CalloutFamily::Warning);
        block = block.child(
            row()
                .key("settings-keybinding-conflict-banner")
                .w_full()
                .px(10.0)
                .py(8.0)
                .fill(warn_bg)
                .border_sides([0.0, 0.0, 0.0, 2.0], theme.warning.alpha(0.65))
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(
                    text(conflict_msg)
                        .font(theme.detail)
                        .color(theme.ink)
                        .wrap_anywhere()
                        .grow(1.0),
                )
                .child(
                    row()
                        .gap(6.0)
                        .child(small_button(
                            "settings-keybinding-conflict-replace",
                            tr("keybindings.replace"),
                            theme,
                            move |host, _tx| {
                                confirm_lens(host).confirm_keybinding_conflict();
                            },
                        ))
                        .child(small_button(
                            "settings-keybinding-conflict-cancel",
                            tr("keybindings.cancel"),
                            theme,
                            move |host, _tx| {
                                cancel_lens(host).clear_keybinding_conflict();
                            },
                        )),
                ),
        );
    }

    for issue in panel.keybindings().file_issues() {
        block = block.child(
            text(format!("keybindings.toml: {issue}"))
                .font(theme.detail)
                .color(theme.warning)
                .wrap_anywhere(),
        );
    }

    let mut has_overrides = false;
    let mut grouped: Vec<(ShortcutCategory, bool, Vec<El>)> = ShortcutCategory::ALL
        .into_iter()
        .map(|cat| (cat, false, Vec::new()))
        .collect();

    for item in matching_shortcuts(panel) {
        let Some((_, has_exact, bucket)) =
            grouped.iter_mut().find(|(cat, _, _)| *cat == item.category)
        else {
            continue;
        };
        if item.exact {
            *has_exact = true;
        }
        let action_id = match item.target {
            ShortcutTarget::Editable(id) => id,
            ShortcutTarget::Fixed { key, label } => {
                bucket.push(fixed_row(key, item.title, label, theme));
                continue;
            }
        };
        let title = item.title;
        let rec_state = panel.recorder_state(action_id);
        let rec_lens = Rc::clone(&lens);
        let change_lens = Rc::clone(&lens);
        // Keep Rune's native physical-key capture and localize its visible hints.
        let keys = rec_state.keycaps();
        let content = if keys.is_empty() {
            let hint = if rec_state.is_recording() {
                "keybindings.listening"
            } else {
                "keybindings.record"
            };
            text(tr(hint)).font(theme.detail).color(theme.muted)
        } else {
            Keybind::new(&keys).build(&kit)
        };
        let mut field = row()
            .w(176.0)
            .h(32.0)
            .px(8.0)
            .items_center()
            .radius(6.0)
            .fill(theme.sunken)
            .hover(theme.hover)
            .focus_ring(1.5, 1.0, theme.accent)
            .child(content.a11y_hidden());
        if rec_state.rejection().is_some() {
            field = field.outline(1.0, 0.0, theme.error);
        }
        let recorder = ShortcutRecorder::new(
            format!("settings-kb-rec-{action_id}"),
            &rec_state,
            field,
            move |host| rec_lens(host).recorder_state_mut(action_id),
        )
        .label(title.clone())
        .placeholders(tr("keybindings.record"), tr("keybindings.listening"))
        .recording_description(tr("settings.kb_hint"))
        .on_change(move |host, shortcut, tx| {
            let panel = change_lens(host);
            let platform = panel.keybindings().platform();
            match shortcut {
                None => {
                    panel
                        .unbind_action(action_id)
                        .map_err(|_| ShortcutError::PermissionDenied)?;
                    Ok(())
                }
                Some(sc) => {
                    let Some(chord) = rune_shortcut_to_chord(sc, platform) else {
                        return Err(ShortcutError::Unsupported);
                    };
                    let result = panel.rebind_action(action_id, chord);
                    if panel.pending_keybinding_conflict().is_some() {
                        tx.scroll_into_view("settings-keybinding-conflict-banner");
                    }
                    result
                }
            }
        })
        .build();
        let mut control = col().w(176.0).gap(4.0).child(recorder);
        if let Some(rejection) = rec_state.rejection() {
            let copy = match rejection {
                ShortcutRejection::Error(ShortcutError::Conflict) => tr("keybindings.in_use"),
                ShortcutRejection::Error(ShortcutError::PermissionDenied) => {
                    tr("keybindings.save_failed")
                }
                ShortcutRejection::Error(_) => tr("keybindings.invalid"),
                ShortcutRejection::Message(message) => message.clone(),
            };
            control = control.child(ShortcutRecorder::<S>::error_alert(
                text(copy)
                    .font(theme.caption)
                    .color(theme.error)
                    .w_full()
                    .wrap_anywhere(),
            ));
        }

        let mut controls = row().items_center().gap(6.0);
        if panel.keybindings().has_override(action_id) {
            has_overrides = true;
            let reset = Rc::clone(&lens);
            controls = controls.child(small_button(
                format!("settings-kb-reset-{action_id}"),
                tr("settings.reset"),
                theme,
                move |host, _tx| reset(host).reset_action_binding(action_id),
            ));
        }
        controls = controls.child(control);
        // Keep the recorder column stationary when a binding is cleared.
        let clear = if panel.keybindings().chord(action_id).is_some() {
            let unbind = Rc::clone(&lens);
            let label = tr("settings.kb_clear");
            IconButton::new(&glyphs::CLOSE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(format!("{label} · {title}"))
                .help(label)
                .on_press(move |host: &mut S| {
                    let _ = unbind(host).unbind_action(action_id);
                })
                .build(&kit)
                .key(format!("settings-kb-unbind-{action_id}"))
        } else {
            rune::el().w(28.0)
        };
        bucket.push(
            row()
                .key(format!("settings-kb-row-{action_id}"))
                .flex_wrap()
                .w_full()
                .py(4.0)
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text(title).font(theme.ui).color(theme.ink).wrap_anywhere()),
                )
                .child(controls.child(clear)),
        );
    }

    // When searching, float any category containing an exact chord match to the top
    // so exact hits like `Cmd+P` or `Cmd+F` always appear first.
    if !query.is_empty() {
        grouped.sort_by_key(|(_, has_exact, _)| !*has_exact);
    }

    for (category, _, rows) in grouped {
        if rows.is_empty() {
            continue;
        }
        block = block.child(crate::setting_item::setting_group_card(
            format!("settings-group-keybindings-{}", category.key_suffix()),
            Some(category.title()),
            rows,
            theme,
        ));
    }

    if !has_overrides || !query.is_empty() {
        return block;
    }
    let reset_all_lens = Rc::clone(&lens);
    block.child(row().w_full().pt(6.0).child(small_button(
        "settings-kb-reset-all",
        tr("keybindings.reset_all"),
        theme,
        move |host, _tx| {
            reset_all_lens(host).reset_all_keybindings();
        },
    )))
}
