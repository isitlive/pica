use pica_workbench::i18n::PRIMARY_MODIFIER_LABEL;
use rune::{El, InputMode, Key, KeyEvent, Tx, col, el, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize};

use crate::i18n::{tr, tr_fmt};
use crate::theme::{WorkbenchTheme, focus_color};

use super::layout::PdfZoomMode;
use super::state::{PdfAction, PdfKeyResult, PdfLoadState, PdfTabState};
use super::view_pages::{
    PlaceholderKind, goto_dialog_overlay, pages_viewport_view, state_placeholder_view,
};

/// Builds the complete Rune-native read-only PDF viewer surface.
///
/// Includes the top PDF toolbar, optional in-PDF Find bar, optional notice banner,
/// virtualized continuous page list (`El::virtual_rows` + `El::virtual_row_heights`) with
/// `El::pixels_fit` page bitmaps, `rune::canvas` highlight overlays, interactive link hit areas,
/// loading/cancelled/failed states, and the frosted Go-to-Page dialog overlay.
pub(crate) fn view<S: 'static>(
    tab: &PdfTabState,
    theme: WorkbenchTheme,
    width: f32,
    get: impl for<'a> Fn(&'a S) -> &'a PdfTabState + Clone + 'static,
    get_mut: impl for<'a> Fn(&'a mut S) -> &'a mut PdfTabState + Clone + 'static,
    on_action: impl Fn(&mut S, PdfAction, &mut Tx) + Clone + 'static,
) -> El {
    let kit = theme.kit();
    let key_mut = get_mut.clone();
    let key_action = on_action.clone();

    let mut column = col()
        .key(tab.el_key("pdf-column"))
        .w_full()
        .h_full()
        .fill(theme.sunken);

    let ready = tab.page_count() > 0;
    if ready {
        column = column.child(toolbar_view(
            tab,
            theme,
            width,
            &kit,
            get_mut.clone(),
            on_action.clone(),
        ));
    }
    if ready && tab.find.is_open() {
        column = column.child(find_bar_view(
            tab,
            theme,
            width,
            &kit,
            get_mut.clone(),
            on_action.clone(),
        ));
    }

    let body = match &tab.load_state {
        PdfLoadState::Ready(_) => {
            pages_viewport_view(tab, theme, &kit, get, get_mut.clone(), on_action.clone())
        }
        PdfLoadState::Loading => state_placeholder_view(
            tab,
            theme,
            &kit,
            PlaceholderKind::Loading,
            get_mut.clone(),
            on_action.clone(),
        ),
        PdfLoadState::Cancelled => state_placeholder_view(
            tab,
            theme,
            &kit,
            PlaceholderKind::Cancelled,
            get_mut.clone(),
            on_action.clone(),
        ),
        PdfLoadState::Failed(err) => state_placeholder_view(
            tab,
            theme,
            &kit,
            PlaceholderKind::Failed(err.clone()),
            get_mut.clone(),
            on_action.clone(),
        ),
    };
    column = column.child(body);

    let mut root = el()
        .key(tab.root_key())
        .w_full()
        .h_full()
        .focusable(true)
        .on_key(move |state: &mut S, event: &KeyEvent, tx: &mut Tx| {
            match key_mut(state).handle_key(event, tx) {
                PdfKeyResult::Ignored => false,
                PdfKeyResult::Handled => true,
                PdfKeyResult::Action(action) => {
                    key_action(state, action, tx);
                    true
                }
            }
        })
        .child(column);

    if ready && tab.goto.is_open() {
        root = root.child(goto_dialog_overlay(tab, theme, &kit, get_mut, on_action));
    }

    root
}

fn toolbar_view<S: 'static>(
    tab: &PdfTabState,
    theme: WorkbenchTheme,
    width: f32,
    kit: &rune_kit::Kit,
    get_mut: impl for<'a> Fn(&'a mut S) -> &'a mut PdfTabState + Clone + 'static,
    on_action: impl Fn(&mut S, PdfAction, &mut Tx) + Clone + 'static,
) -> El {
    let stacked = width < 470.;
    let toolbar = if stacked {
        col()
    } else {
        row().justify_between()
    }
    .key(tab.el_key("pdf-toolbar"))
    .role("toolbar")
    .w_full()
    .px(if stacked { 5. } else { 10. })
    .py(5.)
    .gap(if stacked { 3. } else { 6. })
    .items_center()
    .fill(theme.paper)
    .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule);
    let count = tab.page_count();
    let current = tab.current_page();
    let compact = width < 720.;
    let page_label = if compact {
        format!("{current}/{count}")
    } else {
        tr_fmt!("pdf.page_status", page => current, count => count)
    };
    let gap = if compact { 1. } else { 4. };

    let prev_mut = get_mut.clone();
    let prev_act = on_action.clone();
    let next_mut = get_mut.clone();
    let next_act = on_action.clone();
    let goto_mut = get_mut.clone();
    let zoom_out_mut = get_mut.clone();
    let zoom_pct_mut = get_mut.clone();
    let zoom_in_mut = get_mut.clone();
    let fit_w_mut = get_mut.clone();
    let fit_p_mut = get_mut.clone();
    let find_mut = get_mut.clone();
    let link_mut = get_mut;
    let link_act = on_action;

    let toggle_fit_tip = tr_fmt!("pdf.zoom_toggle_fit", modifier => PRIMARY_MODIFIER_LABEL);
    let zoom_pct = tab.zoom.percent_label(tab.resolved_scale());

    let left = row()
        .items_center()
        .gap(gap)
        .child(
            Button::new("‹")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(current <= 1)
                .help(tr("pdf.previous_page"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    let target = prev_mut(state).current_page().saturating_sub(1);
                    if let Some(landed) = prev_mut(state).jump_to_page_tx(target, tx) {
                        prev_act(state, PdfAction::JumpedToPage(landed), tx);
                    }
                })
                .build(kit)
                .label(tr("pdf.previous_page"))
                .key(tab.el_key("pdf-prev-page")),
        )
        .child(
            Button::new(page_label)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .help(tr("pdf.goto_title"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    goto_mut(state).open_goto(Some(tx));
                })
                .build(kit)
                .key(tab.el_key("pdf-page-indicator")),
        )
        .child(
            Button::new("›")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(current >= count)
                .help(tr("pdf.next_page"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    let target = next_mut(state).current_page().saturating_add(1);
                    if let Some(landed) = next_mut(state).jump_to_page_tx(target, tx) {
                        next_act(state, PdfAction::JumpedToPage(landed), tx);
                    }
                })
                .build(kit)
                .label(tr("pdf.next_page"))
                .key(tab.el_key("pdf-next-page")),
        );

    let center = row()
        .items_center()
        .gap(gap)
        .child(
            Button::new("−")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .help(tr("menu.zoom_out"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    zoom_out_mut(state).zoom_out(Some(tx));
                })
                .build(kit)
                .label(tr("menu.zoom_out"))
                .key(tab.el_key("pdf-zoom-out")),
        )
        .child(
            Button::new(zoom_pct)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .help(toggle_fit_tip)
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    zoom_pct_mut(state).toggle_fit(Some(tx));
                })
                .build(kit)
                .key(tab.el_key("pdf-zoom-percent")),
        )
        .child(
            Button::new("+")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .help(tr("menu.zoom_in"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    zoom_in_mut(state).zoom_in(Some(tx));
                })
                .build(kit)
                .label(tr("menu.zoom_in"))
                .key(tab.el_key("pdf-zoom-in")),
        )
        .child(
            Button::new(tr(if compact {
                "pdf.fit_width_short"
            } else {
                "pdf.zoom_fit_width"
            }))
            .help(tr("pdf.zoom_fit_width"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .pressed(matches!(tab.zoom, PdfZoomMode::FitWidth))
            .on_press(move |state: &mut S, tx: &mut Tx| {
                fit_w_mut(state).reset_zoom(Some(tx));
            })
            .build(kit)
            .label(tr("pdf.zoom_fit_width"))
            .key(tab.el_key("pdf-fit-width")),
        )
        .child(
            Button::new(tr(if compact {
                "pdf.fit_page_short"
            } else {
                "pdf.zoom_fit_page"
            }))
            .help(tr("pdf.zoom_fit_page"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .pressed(matches!(tab.zoom, PdfZoomMode::FitPage))
            .on_press(move |state: &mut S, tx: &mut Tx| {
                fit_p_mut(state).fit_page(Some(tx));
            })
            .build(kit)
            .label(tr("pdf.zoom_fit_page"))
            .key(tab.el_key("pdf-fit-page")),
        );

    let right = row()
        .items_center()
        .gap(gap)
        .child(
            Button::new(tr("find.placeholder_find"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .pressed(tab.find.is_open())
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    let pdf = find_mut(state);
                    if pdf.find.is_open() {
                        pdf.close_find(Some(tx));
                    } else {
                        pdf.open_find(Some(tx));
                    }
                })
                .build(kit)
                .key(tab.el_key("pdf-find-toggle")),
        )
        .child(
            Button::new(tr(if compact {
                "pdf.link_short"
            } else {
                "menu.insert_pdf_page_link"
            }))
            .help(tr("menu.insert_pdf_page_link"))
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(move |state: &mut S, tx: &mut Tx| {
                let pdf = link_mut(state);
                let action = PdfAction::InsertPageLink {
                    path: pdf.path.clone(),
                    page: pdf.current_page,
                };
                link_act(state, action, tx);
            })
            .build(kit)
            .label(tr("menu.insert_pdf_page_link"))
            .key(tab.el_key("pdf-insert-page-link")),
        );

    if stacked {
        toolbar
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(left)
                    .child(right),
            )
            .child(center)
    } else {
        toolbar.child(left).child(center).child(right)
    }
}

fn find_bar_view<S: 'static>(
    tab: &PdfTabState,
    theme: WorkbenchTheme,
    width: f32,
    kit: &rune_kit::Kit,
    get_mut: impl for<'a> Fn(&'a mut S) -> &'a mut PdfTabState + Clone + 'static,
    on_action: impl Fn(&mut S, PdfAction, &mut Tx) + Clone + 'static,
) -> El {
    let edit_mut = get_mut.clone();
    let change_mut = get_mut.clone();
    let key_mut = get_mut.clone();
    let key_act = on_action.clone();
    let case_mut = get_mut.clone();
    let prev_mut = get_mut.clone();
    let prev_act = on_action.clone();
    let next_mut = get_mut.clone();
    let next_act = on_action;
    let close_mut = get_mut;

    let stacked = width < 460.;
    let field = text_input(&tab.find.query, theme.ui)
        .key(tab.find_input_key())
        .single_line()
        .input_mode(InputMode::Search)
        .placeholder(tr("find.placeholder_find"), theme.muted)
        .color(theme.ink)
        .caret(theme.accent, theme.selection)
        .grow(1.0)
        .min_w(0.0)
        .label(tr("find.placeholder_find"))
        .px(8.0)
        .py(5.0)
        .radius(5.0)
        .fill(theme.paper)
        .outline(1.0, 0.0, theme.rule)
        .focus_ring(1.5, 1.0, focus_color(theme))
        .on_edit(move |state: &mut S| edit_mut(state).find.query_edit())
        .on_input_change(move |state: &mut S, _tx| {
            change_mut(state).trigger_find_search();
        })
        .on_input_key(move |state: &mut S, event: &KeyEvent, tx| match event.key {
            Key::Escape => {
                key_mut(state).close_find(Some(tx));
                true
            }
            Key::Enter => {
                if let Some(page) = key_mut(state).step_find(!event.mods.shift, Some(tx)) {
                    key_act(state, PdfAction::JumpedToPage(page), tx);
                }
                true
            }
            _ => false,
        });

    let status = tab.find.status_label();

    let controls = row()
        .gap(if stacked { 3. } else { 6. })
        .items_center()
        .child(
            Button::new("Aa")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .pressed(tab.find.case_sensitive())
                .help(tr("find.case"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    let pdf = case_mut(state);
                    tx.focus(pdf.find_input_key(), false);
                    pdf.find.toggle_case_sensitive();
                    pdf.trigger_find_search();
                })
                .build(kit)
                .preserve_focus_on_press(true)
                .label(tr("find.case"))
                .key(tab.el_key("pdf-find-case")),
        )
        .child(
            text(status.clone())
                .help(status)
                .min_w(0.)
                .truncate()
                .shrink()
                .key(tab.el_key("pdf-find-status"))
                .font(theme.detail)
                .color(theme.muted)
                .px(4.0),
        )
        .child(
            Button::new("↑")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(tab.find.match_count() == 0)
                .help(tr("find.previous"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    if let Some(page) = prev_mut(state).step_find(false, Some(tx)) {
                        prev_act(state, PdfAction::JumpedToPage(page), tx);
                    }
                })
                .build(kit)
                .preserve_focus_on_press(true)
                .label(tr("find.previous"))
                .key(tab.el_key("pdf-find-prev")),
        )
        .child(
            Button::new("↓")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(tab.find.match_count() == 0)
                .help(tr("find.next"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    if let Some(page) = next_mut(state).step_find(true, Some(tx)) {
                        next_act(state, PdfAction::JumpedToPage(page), tx);
                    }
                })
                .build(kit)
                .preserve_focus_on_press(true)
                .label(tr("find.next"))
                .key(tab.el_key("pdf-find-next")),
        )
        .child(
            Button::new("×")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .help(tr("find.close"))
                .on_press(move |state: &mut S, tx: &mut Tx| {
                    close_mut(state).close_find(Some(tx));
                })
                .build(kit)
                .label(tr("find.close"))
                .key(tab.el_key("pdf-find-close")),
        );

    let bar = if stacked { col() } else { row().items_center() }
        .key(tab.el_key("pdf-find-bar"))
        .w_full()
        .px(if stacked { 6. } else { 10. })
        .py(5.)
        .gap(if stacked { 3. } else { 6. })
        .fill(theme.raised)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule);
    if stacked {
        bar.child(row().w_full().child(field))
            .child(controls.w_full().justify_between())
    } else {
        bar.child(field).child(controls)
    }
}
