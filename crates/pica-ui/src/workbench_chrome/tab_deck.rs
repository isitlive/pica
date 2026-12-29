//! Floating anchored Tab List popover opened from the titlebar/pane overflow trigger.
//!
//! Renders as a zero-shift floating vertical card (`300pt` wide, `FRAME_RADIUS`
//! corners, subtle hairline border & elevation shadow) anchored directly below the
//! overflow trigger button so expanding tabs never pushes down the workbench cards.

use rune::{Color, Cursor, El, Icon, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{Badge, BadgeVariant, glyphs};

use super::dock_view::pane_tab_title;
use super::overlays::{AnchoredMenuConfig, anchored_menu_overlay};
use super::width::FRAME_RADIUS;
use crate::dock::PaneSlotId;
use crate::i18n::tr;
use crate::state::{WinKey, WindowView, WorkbenchRead as _, WorkbenchState};
use crate::theme::WorkbenchTheme;
use crate::ui_kit::button_base;

/// Crisp stacked-tabs / list-dropdown icon used for the titlebar Tab List toggle
/// button (visually distinct from the 4-square workspace-switcher grid icon).
pub(crate) static ICON_TAB_DECK: Icon = Icon {
    name: "pica-tab-deck",
    view: 16.0,
    body: concat!(
        r#"<path d="M2.5 4.2H13.5M2.5 8.0H9.8M2.5 11.8H8.6" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" fill="none"/>"#,
        r#"<path d="M10.4 9.3L12.5 11.5L14.6 9.3" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    ),
};

/// Mounts the floating anchored Tab List popover into `overlays` when open.
pub(crate) fn mount_tab_overflow_popover(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    window_key: &str,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    let window = window_view.window;
    let active_popover = crate::ui_layers::resolve_active_popover(state, window, window_key);
    let Some(pane_slot) = (active_popover
        == Some(crate::ui_layers::ActivePopoverLayer::TabOverflow))
    .then(|| window.sub.tab_overflow_open())
    .flatten() else {
        return;
    };
    let Some(pane) = window.sub.dock.panes.get(&pane_slot) else {
        return;
    };

    let wk = WinKey::new(window_key);
    let kit = theme.kit();
    let active_tab = pane.active_tab();
    let parents = crate::view::tab_parents(window_view);
    let tab_count = pane.tab_count();

    let mut list = col()
        .key("tab-overflow-scroll")
        .w_full()
        .min_w(0.0)
        .padding(6.0)
        .gap(3.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });

    for (idx, (_h, tab)) in pane.iter_tabs().enumerate() {
        let is_active = active_tab == Some(tab);
        let is_preview = pane.is_preview(tab);
        let base_title = pane_tab_title(window_view, tab);
        let parent_dir = match tab {
            crate::dock::PaneTab::Document(id) => parents.get(id).copied(),
            _ => None,
        };
        let a11y_title = match parent_dir {
            Some(dir) => format!("{dir} / {base_title}"),
            None => base_title.clone(),
        };
        let dirty = matches!(
            tab,
            crate::dock::PaneTab::Document(id)
                if window_view.document_is_dirty(*id).unwrap_or(false)
        );
        let tab_glyph = match tab {
            crate::dock::PaneTab::Folders => &glyphs::FOLDER,
            _ => &glyphs::FILE_TEXT,
        };
        let tab_pick = tab.clone();
        let tab_close = tab.clone();

        let title_block = if let Some(dir) = parent_dir {
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(base_title)
                        .font(if is_preview {
                            theme.detail.italic()
                        } else if is_active {
                            theme.label_sm
                        } else {
                            theme.detail
                        })
                        .color(if is_active {
                            theme.ink
                        } else {
                            theme.ink.alpha(0.88)
                        })
                        .truncate()
                        .min_w(0.0)
                        .a11y_hidden(),
                )
                .child(
                    text(dir)
                        .font(theme.micro)
                        .color(theme.muted)
                        .truncate()
                        .min_w(0.0)
                        .a11y_hidden(),
                )
        } else {
            text(base_title)
                .font(if is_preview {
                    theme.detail.italic()
                } else if is_active {
                    theme.label_sm
                } else {
                    theme.detail
                })
                .color(if is_active {
                    theme.ink
                } else {
                    theme.ink.alpha(0.88)
                })
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden()
        };

        let select_btn = row()
            .key(format!("tab-overflow-item-{idx}"))
            .role("menuitem")
            .label(a11y_title.clone())
            .help(a11y_title)
            .focusable(true)
            .preserve_focus_on_press(true)
            .cursor(Cursor::Pointer)
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .pl(8.0)
            .pr(4.0)
            .gap(7.0)
            .items_center()
            .on_press(wk.on_tx(move |s, k, tx| {
                s.with_window_mut(k, |w| w.sub.clear_popover());
                crate::workbench_host::activate_pane_tab(s, k, pane_slot, &tab_pick, tx);
            }))
            .child(
                icon(tab_glyph, 13.0)
                    .color(if is_active { theme.accent } else { theme.muted })
                    .shrink_by(0.0)
                    .a11y_hidden(),
            )
            .child(title_block)
            .children(dirty.then(|| {
                el().size(5.5, 5.5)
                    .shrink_by(0.0)
                    .radius(3.0)
                    .fill(theme.accent)
                    .a11y_hidden()
            }));

        let close_btn = button_base(format!("tab-overflow-close-{idx}"), tr("tabs.close"), theme)
            .preserve_focus_on_press(true)
            .size(22.0, 22.0)
            .shrink_by(0.0)
            .center()
            .radius(5.0)
            .hover(theme.hover)
            .on_press(wk.on_tx(move |s, k, tx| {
                crate::workbench_host::close_pane_tab_guarded(s, k, pane_slot, &tab_close, tx);
                s.with_window_mut(k, |w| {
                    if w.sub
                        .dock
                        .panes
                        .get(&pane_slot)
                        .is_none_or(|p| p.tab_count() <= 1)
                    {
                        w.sub.clear_popover();
                    }
                });
            }))
            .child(
                icon(&glyphs::CLOSE, 10.0)
                    .color(theme.muted.alpha(0.8))
                    .a11y_hidden(),
            );

        let item_row = row()
            .key(format!("tab-overflow-chip-{idx}"))
            .w_full()
            .min_w(0.0)
            .min_h(34.0)
            .pr(4.0)
            .items_center()
            .radius(6.0)
            .fill(if is_active {
                theme.active_tab
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if is_active {
                    theme.accent.alpha(if theme.dark { 0.45 } else { 0.35 })
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover(if is_active {
                theme.active_tab
            } else {
                theme.hover
            })
            .child(select_btn)
            .child(close_btn);

        list = list.child(item_row);
    }

    let others = active_tab
        .map(|t| pane.tabs_other_than(t))
        .unwrap_or_default();

    let mut header = row()
        .key("tab-deck-header")
        .w_full()
        .min_w(0.0)
        .h(36.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.48))
        .child(
            icon(&ICON_TAB_DECK, 13.0)
                .color(theme.muted)
                .shrink_by(0.0)
                .a11y_hidden(),
        )
        .child(
            text(tr("shell.tab_overflow"))
                .font(theme.label_sm)
                .color(theme.ink)
                .single_line(),
        )
        .child(
            Badge::new(tab_count.to_string())
                .variant(BadgeVariant::Subtle)
                .mono()
                .build(&kit),
        )
        .child(spacer());

    if !others.is_empty() {
        let others_close = others;
        header = header.child(
            button_base("tab-deck-close-others", tr("tabs.close_others"), theme)
                .preserve_focus_on_press(true)
                .h(22.0)
                .px(7.0)
                .radius(5.0)
                .items_center()
                .hover(theme.hover)
                .on_press(wk.on_tx(move |s, k, tx| {
                    s.with_window_mut(k, |w| w.sub.clear_popover());
                    crate::workbench_host::close_many_tabs_guarded(
                        s,
                        k,
                        pane_slot,
                        others_close.clone(),
                        tx,
                    );
                }))
                .child(
                    text(tr("tabs.close_others"))
                        .font(theme.caption)
                        .color(theme.muted)
                        .single_line()
                        .a11y_hidden(),
                ),
        );
    }

    let anchor_key = if window.sub.dock.pane_count() > 1 {
        format!("{}-tab-overflow", pane_slot.key())
    } else {
        "tab-overflow-btn".to_owned()
    };

    anchored_menu_overlay(
        AnchoredMenuConfig {
            backdrop_key: "tab-overflow-backdrop",
            card_key: "tab-overflow-menu",
            role: "menu",
            label: tr("shell.tab_overflow"),
            anchor_key: &anchor_key,
            align: rune::Align::End,
            width: 300.0,
            max_width: Some(320.0),
            radius: FRAME_RADIUS,
            scroll_key: "tab-overflow-scroll",
            scrollbar_key: "tab-overflow-scrollbar",
            max_height: 360.0,
            absorb_card_press: true,
        },
        Some(header),
        list,
        theme,
        wk.on_win_tx(|w, tx| {
            w.sub.clear_popover();
            crate::window::shortcuts::restore_surface_focus(w, tx);
        }),
        overlays,
    );
}

/// Compact titlebar trigger button for toggling the floating Tab List popover.
pub(crate) fn tab_deck_trigger_button(
    key: impl Into<String>,
    slot: PaneSlotId,
    tab_count: usize,
    expanded: bool,
    theme: WorkbenchTheme,
    wk: &WinKey,
) -> El {
    let tip = tr("shell.tab_overflow");
    let mut btn = button_base(key, tip.clone(), theme)
        .expanded(expanded)
        .preserve_focus_on_press(true)
        .help(tip)
        .h(26.0)
        .px(if tab_count > 1 { 7.0 } else { 6.0 })
        .gap(4.0)
        .items_center()
        .radius(6.0)
        .shrink_by(0.0)
        .fill(if expanded {
            theme.active_tab
        } else {
            Color::TRANSPARENT
        })
        .hover(if expanded {
            theme.active_tab
        } else {
            theme.hover
        })
        .on_press(wk.on_win(move |w| {
            if w.sub.tab_overflow_open() == Some(slot) {
                w.sub.clear_popover();
            } else {
                w.sub
                    .set_popover(crate::workbench_host::ActivePopover::TabOverflow(slot));
            }
        }))
        .child(
            icon(&ICON_TAB_DECK, 13.5)
                .color(if expanded { theme.accent } else { theme.muted })
                .a11y_hidden(),
        );
    if tab_count > 1 {
        btn = btn.child(
            text(tab_count.to_string())
                .font(theme.mono_xs.features(crate::theme::TNUM))
                .color(if expanded { theme.ink } else { theme.muted })
                .single_line()
                .a11y_hidden(),
        );
    }
    btn
}
