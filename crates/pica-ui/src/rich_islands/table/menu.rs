//! Quiet card-style table action strip (`[⋯]` + `[🗑]`) and anchored structural
//! row/column operations menu.

use std::ops::Range;
use std::rc::Rc;

use pica_buffer::BufferOffset;
use pica_editor::TableOp;
use rune::{Cursor, El, Icon, Tx, el, icon, row, spacer, text};
use rune_kit::{Menu, Placement};

use crate::i18n::tr;
use crate::theme::WorkbenchTheme;
use crate::ui_kit::button_base;

use super::model::*;
use super::ops::*;
use super::view::*;

/// Clean three-dot overflow icon for the table structural operations menu.
static ICON_TABLE_MORE: Icon = Icon {
    name: "pica-table-more",
    view: 16.0,
    body: r#"<circle cx="3.5" cy="8" r="1.25" fill="currentColor"/><circle cx="8" cy="8" r="1.25" fill="currentColor"/><circle cx="12.5" cy="8" r="1.25" fill="currentColor"/>"#,
};

/// Clean stroke trash icon for one-click undoable table deletion.
static ICON_TABLE_DELETE: Icon = Icon {
    name: "pica-table-delete",
    view: 16.0,
    body: r#"<path d="M2.8 4.2H13.2M6 4.2V2.8H10V4.2M4.4 4.2L5 13.2H11L11.6 4.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Builds the quiet top-right card action bar (`[⋯] | [🗑]`) sitting cleanly
/// above the table card so it never collides with narrow column headers.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_table_action_bar<S: 'static>(
    model: &TableModel,
    table_key: &str,
    menu_key: &str,
    ref_cell: (usize, usize),
    is_open: bool,
    visible_at_rest: bool,
    theme: WorkbenchTheme,
    callbacks: &TableCallbacks<S>,
) -> El {
    let kit = theme.kit();
    let toggle_range = model.range.clone();
    let on_toggle = Rc::clone(&callbacks.on_toggle_menu);
    let more_tip = tr("table.current_scope");
    let mut more_btn = button_base(format!("{menu_key}-button"), more_tip.clone(), theme)
        .motion(rune::Spring::NONE)
        .help(more_tip)
        .preserve_focus_on_press(true)
        .expanded(is_open)
        .size(22.0, 22.0)
        .shrink_by(0.0)
        .center()
        .radius(4.0)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            on_toggle(s, toggle_range.clone(), ref_cell, tx);
        });
    if is_open {
        more_btn = more_btn.fill(theme.accent.alpha(0.14));
    } else if !visible_at_rest {
        more_btn = more_btn.group_opacity(0.0, 1.0);
    }
    let more_btn = more_btn.child(
        icon(&ICON_TABLE_MORE, 13.0)
            .color(if is_open { theme.accent } else { theme.muted })
            .a11y_hidden(),
    );

    let trigger = Menu::new(menu_key)
        .trigger(more_btn)
        .open(is_open)
        .build_trigger(&kit);

    let mut cluster = row()
        .motion(rune::Spring::NONE)
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .child(trigger);

    if let Some(on_delete) = &callbacks.on_delete_table {
        let mut sep = el()
            .w(1.0)
            .h(12.0)
            .mx(2.0)
            .fill(theme.rule.alpha(0.55))
            .a11y_hidden();
        if !visible_at_rest {
            sep = sep.group_opacity(0.0, 1.0);
        }
        let del_tip = tr("table.delete_table");
        let del_range = model.range.clone();
        let on_del = Rc::clone(on_delete);
        let mut del_btn = button_base(format!("{table_key}-delete-button"), del_tip.clone(), theme)
            .motion(rune::Spring::NONE)
            .help(del_tip)
            .preserve_focus_on_press(true)
            .size(22.0, 22.0)
            .shrink_by(0.0)
            .center()
            .radius(4.0)
            .hover(theme.error.alpha(if theme.dark { 0.20 } else { 0.14 }))
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_del(s, del_range.clone(), tx);
            });
        if !visible_at_rest {
            del_btn = del_btn.group_opacity(0.0, 1.0);
        }
        del_btn = del_btn.child(
            icon(&ICON_TABLE_DELETE, 13.0)
                .color(theme.muted)
                .a11y_hidden(),
        );
        cluster = cluster.child(sep).child(del_btn);
    }

    row()
        .key(format!("{table_key}-corner-ops"))
        .motion(rune::Spring::NONE)
        .w_full()
        .pb(3.0)
        .items_center()
        .child(spacer())
        .child(cluster)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn mount_table_menu_overlay<S: 'static>(
    model: &TableModel,
    menu_key: &str,
    ref_cell: (usize, usize),
    show_ops_menu: bool,
    preview_op: Option<&TableOp>,
    theme: WorkbenchTheme,
    callbacks: &TableCallbacks<S>,
    overlay_layer: &mut Vec<El>,
) {
    if !show_ops_menu {
        return;
    }
    let kit = theme.kit();
    let (ref_row, ref_col) = ref_cell;
    let on_close = Rc::clone(&callbacks.on_close_menu);
    let mut menu = Menu::new(menu_key)
        .label(tr("table.actions"))
        .open(true)
        .placement(Placement::BottomEnd)
        .min_width(240.0)
        .on_close_tx(move |s: &mut S, tx: &mut Tx| {
            on_close(s, tx);
        });

    let items = table_action_items(ref_row, ref_col, model.schema_columns);
    for (idx, item) in items.into_iter().enumerate() {
        if let Some(ref section) = item.section {
            if idx > 0 {
                menu = menu.separator();
            }
            menu = menu.group_label(section);
        }
        let is_previewed = preview_op == Some(&item.op);
        let row_el = menu_action_row(
            menu_key,
            idx,
            model.range.clone(),
            item,
            is_previewed,
            theme,
            callbacks,
        );
        menu = menu.custom(row_el);
    }

    if let Some(on_delete) = &callbacks.on_delete_table {
        menu = menu.separator();
        let label = tr("table.delete_table");
        let range = model.range.clone();
        let del_cb = Rc::clone(on_delete);
        let close_cb = Rc::clone(&callbacks.on_close_menu);
        let del_row = row()
            .key(format!("{menu_key}-delete-table"))
            .role("menuitem")
            .label(label.clone())
            .min_h(28.0)
            .px(10.0)
            .py(4.0)
            .gap(8.0)
            .items_center()
            .radius(4.0)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(theme.error.alpha(if theme.dark { 0.18 } else { 0.12 }))
            .focus_ring(1.5, 1.0, theme.accent)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                close_cb(s, tx);
                del_cb(s, range.clone(), tx);
            })
            .child(
                icon(&ICON_TABLE_DELETE, 13.0)
                    .color(theme.error)
                    .a11y_hidden(),
            )
            .child(
                text(label)
                    .font(theme.ui)
                    .color(theme.error)
                    .shrink()
                    .a11y_hidden(),
            );
        menu = menu.custom(del_row);
    }

    menu.build_overlay(&kit, overlay_layer);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn menu_action_row<S: 'static>(
    menu_key: &str,
    idx: usize,
    table_range: Range<BufferOffset>,
    item: TableActionItem,
    is_previewed: bool,
    theme: WorkbenchTheme,
    callbacks: &TableCallbacks<S>,
) -> El {
    let ink = if !item.enabled {
        theme.muted
    } else if item.danger {
        theme.error
    } else {
        theme.ink
    };

    let mut row_el = row()
        .key(format!("{menu_key}-op-{idx}"))
        .role("menuitem")
        .label(item.label.clone())
        .min_h(28.0)
        .px(10.0)
        .py(4.0)
        .gap(8.0)
        .items_center()
        .radius(4.0)
        .disabled(!item.enabled)
        .focusable(item.enabled);

    if is_previewed && item.enabled {
        row_el = row_el.fill(theme.hover);
    } else if item.enabled {
        row_el = row_el.hover(theme.hover).focus_ring(1.5, 1.0, theme.accent);
    }

    if item.enabled {
        let focus_op = item.op.clone();
        let on_focus = Rc::clone(&callbacks.on_hover_op);
        let apply_op = item.op.clone();
        let on_apply = Rc::clone(&callbacks.on_apply_op);
        let on_close = Rc::clone(&callbacks.on_close_menu);

        // Paint hover purely via Rune `.hover(...)` without committing `view()` on every
        // menu item crossed by the pointer; keyboard focus keeps structural previews active.
        row_el = row_el
            .cursor(Cursor::Pointer)
            .on_focus_change(move |s: &mut S, focused: bool, tx: &mut Tx| {
                on_focus(s, focused.then(|| focus_op.clone()), tx);
            })
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_apply(s, table_range.clone(), apply_op.clone(), tx);
                on_close(s, tx);
            });
    } else {
        row_el = row_el.opacity(0.55);
    }

    row_el.child(
        text(item.label)
            .font(theme.ui)
            .color(ink)
            .shrink()
            .a11y_hidden(),
    )
}
