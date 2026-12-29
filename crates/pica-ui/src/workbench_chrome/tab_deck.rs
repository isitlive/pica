//! Inline expanding multi-row Tab Deck rendered directly beneath the titlebar.
//!
//! Replaces the narrow right-edge dropdown with a spacious full-width flex-wrap
//! deck of rounded tab chips so users with many open tabs can visually scan every
//! tab, immediately identify the active tab, switch in one click, or tidy up
//! unneeded tabs right in place.

use rune::{Color, Cursor, El, Icon, ScrollSpec, col, icon, row, spacer, text};
use rune_kit::{Badge, BadgeVariant, ControlSize, IconButton, IconButtonVariant, glyphs};

use super::dock_view::pane_tab_title;
use super::width::{FRAME_RADIUS, SHELL_INSET};
use crate::dock::PaneSlotId;
use crate::i18n::tr;
use crate::state::{WinKey, WindowView, WorkbenchRead as _, WorkbenchState};
use crate::theme::WorkbenchTheme;
use crate::ui_kit::button_base;

/// Crisp 4-pane grid icon used for the titlebar Tab Deck toggle button.
pub(crate) static ICON_TAB_DECK: Icon = Icon {
    name: "pica-tab-deck",
    view: 16.0,
    body: concat!(
        r#"<rect x="2.2" y="2.2" width="4.8" height="4.8" rx="1.2" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
        r#"<rect x="9.0" y="2.2" width="4.8" height="4.8" rx="1.2" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
        r#"<rect x="2.2" y="9.0" width="4.8" height="4.8" rx="1.2" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
        r#"<rect x="9.0" y="9.0" width="4.8" height="4.8" rx="1.2" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
    ),
};

/// Renders the animated inline multi-row Tab Deck slot directly below the titlebar.
pub(crate) fn tab_deck_view(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    window_key: &str,
    theme: WorkbenchTheme,
) -> El {
    let window = window_view.window;
    let active_popover = crate::ui_layers::resolve_active_popover(state, window, window_key);
    let open_slot = (active_popover == Some(crate::ui_layers::ActivePopoverLayer::TabOverflow))
        .then(|| window.sub.tab_overflow_open())
        .flatten();

    let disclosure = theme.kit().motion.disclosure;
    let mut slot = col()
        .key("tab-deck-slot")
        .w_full()
        .shrink_by(0.0)
        .min_w(0.0)
        .clip_soft(0.0)
        .frame_motion(disclosure);

    let Some(pane_slot) = open_slot else {
        return slot.h(0.0);
    };
    let Some(pane) = window.sub.dock.panes.get(&pane_slot) else {
        return slot.h(0.0);
    };

    let wk = WinKey::new(window_key);
    let kit = theme.kit();
    let active_tab = pane.active_tab();
    let parents = crate::view::tab_parents(window_view);
    let tab_count = pane.tab_count();

    let mut chips = row()
        .key("tab-overflow-scroll")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .px(12.0)
        .py(10.0)
        .gap(6.0)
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

        let select_btn = row()
            .key(format!("tab-overflow-item-{idx}"))
            .role("menuitem")
            .label(a11y_title.clone())
            .help(a11y_title)
            .focusable(true)
            .preserve_focus_on_press(true)
            .cursor(Cursor::Pointer)
            .min_w(0.0)
            .h_full()
            .pl(9.0)
            .pr(4.0)
            .gap(6.0)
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
                        theme.ink.alpha(0.86)
                    })
                    .max_w(220.0)
                    .truncate()
                    .min_w(0.0),
            )
            .children(parent_dir.map(|dir| {
                text(dir)
                    .font(theme.micro)
                    .color(theme.muted)
                    .max_w(110.0)
                    .truncate()
                    .min_w(0.0)
            }))
            .children(dirty.then(|| {
                rune::el()
                    .size(5.0, 5.0)
                    .shrink_by(0.0)
                    .radius(2.5)
                    .fill(theme.accent)
                    .a11y_hidden()
            }));

        let close_btn = button_base(format!("tab-overflow-close-{idx}"), tr("tabs.close"), theme)
            .preserve_focus_on_press(true)
            .size(20.0, 20.0)
            .shrink_by(0.0)
            .center()
            .radius(4.0)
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
                icon(&glyphs::CLOSE, 9.5)
                    .color(theme.muted.alpha(0.8))
                    .a11y_hidden(),
            );

        let chip = row()
            .key(format!("tab-overflow-chip-{idx}"))
            .h(30.0)
            .pr(4.0)
            .items_center()
            .radius(7.0)
            .fill(if is_active {
                theme.active_tab
            } else {
                theme.sunken
            })
            .border(
                1.0,
                if is_active {
                    theme.accent.alpha(if theme.dark { 0.55 } else { 0.45 })
                } else {
                    theme.rule.alpha(0.45)
                },
            )
            .hover(if is_active {
                theme.active_tab
            } else {
                theme.hover
            })
            .child(select_btn)
            .child(close_btn);

        chips = chips.child(chip);
    }

    let others = active_tab
        .map(|t| pane.tabs_other_than(t))
        .unwrap_or_default();

    let mut header = row()
        .key("tab-deck-header")
        .w_full()
        .min_w(0.0)
        .h(34.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.5))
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
                .px(8.0)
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

    header = header.child(
        IconButton::new(&glyphs::CLOSE)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(tr("definitions.close"))
            .help(tr("definitions.close"))
            .on_press(wk.on_win_tx(|w, tx| {
                w.sub.clear_popover();
                crate::window::shortcuts::restore_surface_focus(w, tx);
            }))
            .build(&kit)
            .key("tab-deck-close"),
    );

    let card = col()
        .key("tab-overflow-menu")
        .role("region")
        .label(tr("shell.tab_overflow"))
        .w_full()
        .min_w(0.0)
        .radius(FRAME_RADIUS)
        .clip_rounded(FRAME_RADIUS)
        .fill(theme.paper)
        .border(1.0, theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 }))
        .on_escape(wk.on_win_tx(|w, tx| {
            w.sub.clear_popover();
            crate::window::shortcuts::restore_surface_focus(w, tx);
        }))
        .child(header)
        .child(
            rune_kit::scroll_bar(&kit, "tab-overflow-scrollbar", "tab-overflow-scroll", chips)
                .w_full()
                .max_h(210.0),
        );

    let deck_transition = crate::ui_kit::floating_bar_transition(-4.0);

    slot = slot.child(
        col()
            .key("tab-deck-tray")
            .w_full()
            .min_w(0.0)
            .px(SHELL_INSET)
            .pb(SHELL_INSET)
            .fill(theme.canvas)
            .transition(deck_transition)
            .child(card),
    );
    slot
}

/// Compact titlebar trigger button for toggling the inline multi-row Tab Deck.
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
