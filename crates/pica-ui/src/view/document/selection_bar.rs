//! Selection tools float above the bottom of the active document viewport.
//! Replaces the permanent right-rail `Actions` formatting tab without stealing focus
//! or disturbing layout; stays hidden during active CJK IME composition.

use pica_buffer::TextSource as _;
use rune::{Color, El, Icon, Tx, col, el, icon, row, text};

use crate::commands::CommandId as Cmd;
use crate::i18n::tr;
use crate::state::{WinKey, WindowView, WorkbenchRead, WorkbenchState};
use crate::theme::{WorkbenchTheme, frosted_surface};
use crate::ui_kit::button_base;
use crate::workbench_chrome::actions;
use crate::workbench_chrome::agent::{self, Excerpt};

static ICON_COPY: Icon = Icon {
    name: "selbar-copy",
    view: 16.0,
    body: r#"<rect x="5.2" y="5.2" width="8.0" height="8.6" rx="1.4" fill="none" stroke="currentColor" stroke-width="1.35"/><path d="M10.8 5.2V3.6C10.8 2.83 10.17 2.2 9.4 2.2H3.6C2.83 2.2 2.2 2.83 2.2 3.6V9.4C2.2 10.17 2.83 10.8 3.6 10.8H5.2" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
};
static ICON_BOLD: Icon = Icon {
    name: "selbar-bold",
    view: 16.0,
    body: r#"<path d="M4 2h4.7c4.6 0 5.1 4.5 2.3 5.7C14.5 8.5 14 14 9 14H4ZM6.6 4v2.9h2c2.2 0 2.2-2.9 0-2.9Zm0 4.9V12H9c2.4 0 2.4-3.1 0-3.1Z" fill="currentColor" fill-rule="evenodd"/>"#,
};
static ICON_ITALIC: Icon = Icon {
    name: "selbar-italic",
    view: 16.0,
    body: r#"<path d="M7 2h6v1.5h-2L7 12.5h2V14H3v-1.5h2l4-9H7Z" fill="currentColor"/>"#,
};
static ICON_CODE: Icon = Icon {
    name: "selbar-code",
    view: 16.0,
    body: r#"<path d="M5.5 4.5L2 8l3.5 3.5M10.5 4.5L14 8l-3.5 3.5M9 3.5l-2 9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static ICON_STRIKE: Icon = Icon {
    name: "selbar-strike",
    view: 16.0,
    body: r#"<path d="M2.5 8h11M11 4.8C10.5 3.7 9.3 3 8 3c-1.8 0-3 .9-3 2.1 0 .9.5 1.6 1.6 2M5 11.2c.5 1.1 1.7 1.8 3 1.8 1.9 0 3.2-.9 3.2-2.2 0-.6-.2-1.1-.7-1.5" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
};
static ICON_HIGHLIGHT: Icon = Icon {
    name: "selbar-highlight",
    view: 16.0,
    body: r#"<path d="M3 13h10M4.5 9.8L10.3 4l2.2 2.2-5.8 5.8-2.7.5.5-2.7Z" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>"#,
};
static ICON_LINK: Icon = Icon {
    name: "selbar-link",
    view: 16.0,
    body: r#"<path d="M6.5 9.5l3-3M5.5 11.5a2.5 2.5 0 0 1-3.5-3.5l2-2a2.5 2.5 0 0 1 3.5 0M10.5 4.5a2.5 2.5 0 0 1 3.5 3.5l-2 2a2.5 2.5 0 0 1-3.5 0" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
};
static ICON_COMMENT: Icon = Icon {
    name: "selbar-comment",
    view: 16.0,
    body: r#"<path d="M2.5 3.5h11v8H6l-3.5 2.2V3.5Z" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>"#,
};

/// Only the card appearing, expanding or changing position can trigger a reveal.
/// Use real line geometry and never follow an offscreen selection on wheel scroll.
fn reveal_above_bar(
    wk: &WinKey,
    target: String,
) -> impl Fn(&mut WorkbenchState, [f32; 4], &mut Tx) + 'static {
    let wk = wk.clone();
    move |_, [_, top, _, _], tx| {
        tx.live_only();
        tx.read_layout(
            target.clone(),
            wk.on_action_tx(move |s, k, rect: Option<[f32; 4]>, tx| {
                tx.live_only();
                let Some(w) = s.windows.get(k) else {
                    return;
                };
                let (Some([_, y, _, h]), Some([_, vy, _, vh])) = (rect, w.editor_scroll_rect)
                else {
                    return;
                };
                let delta = y + h + 10. - top;
                if (vy..vy + vh).contains(&y) && delta > 0. && delta < vh {
                    tx.scroll_to_instant(
                        w.active_scroll_key(),
                        0.,
                        w.editor_scroll_y.get() + delta,
                    );
                }
            }),
        );
    }
}

/// Keep the command row stationary while the selection or document moves.
pub(super) fn selection_bar(
    host: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    theme: WorkbenchTheme,
    pane_width: f32,
    has_corner: bool,
) -> Option<(El, f32)> {
    let window = window_view.window;
    let doc_id = window.active_document_id()?;
    let (doc, pane) = window_view.document_and_pane(doc_id)?;
    let selection = pane.selections().primary();
    if selection.is_empty()
        || window
            .workspace_hit_highlights(doc_id, None, pane, doc.revision())
            .is_some()
        || window.pointer_pressing
        || pane.marked_range().is_some()
        || window.find.is_open()
        || window.settings_panel.is_open()
        || window.syntax_studio.is_open()
        || crate::ui_layers::resolve_active_modal(host, window, wk.as_str()).is_some()
        || crate::ui_layers::resolve_active_popover(host, window, wk.as_str()).is_some()
    {
        return None;
    }
    let is_read_only = pane.projection().is_read_only();
    let is_workspace = window.sub.session_mode.is_workspace();
    if (is_read_only && !is_workspace) || (!is_read_only && !window.editor_focused) {
        return None;
    }
    let revision = doc.revision();
    let sel_range = selection.range();
    let full_width = if is_workspace { 360. } else { 296. };
    let compact = !is_read_only && pane_width < full_width;
    let button = if compact { 27. } else { 30. };
    let headings_open = !is_read_only && window.selection_format_open;

    let cmd_btn = |key: &'static str, glyph: &'static Icon, label: String, cmd: Cmd| {
        let wk_c = wk.clone();
        button_base(key, label.clone(), theme)
            .help(label)
            .preserve_focus_on_press(true)
            .size(button, button)
            .center()
            .radius(5.0)
            .hover(theme.hover)
            .on_press(wk_c.on_tx(move |s, k, tx| {
                s.with_window_mut(k, |w| w.selection_format_open = false);
                actions::run(s, k, cmd, tx);
            }))
            .child(icon(glyph, 16.).color(theme.ink).a11y_hidden())
    };

    let wk_h = wk.clone();
    let heading_label = tr(if compact {
        "menu.selection_more"
    } else {
        "menu.heading"
    });
    let heading_btn = button_base("selection-headings-toggle", heading_label.clone(), theme)
        .help(heading_label)
        .preserve_focus_on_press(true)
        .expanded(headings_open)
        .size(button, button)
        .center()
        .radius(5.0)
        .fill(if headings_open {
            theme.active_tab
        } else {
            Color::TRANSPARENT
        })
        .hover(theme.hover)
        .on_press(wk_h.on_win(|w| {
            w.selection_format_open = !w.selection_format_open;
        }))
        .child(
            text(if compact {
                "•••"
            } else if headings_open {
                "H▾"
            } else {
                "H▴"
            })
            .font(theme.label_sm)
            .color(theme.ink)
            .a11y_hidden(),
        );

    let wk_agent = wk.clone();
    let agent_range = sel_range.clone();
    let agent_btn = button_base("selection-agent-prepare", tr("desk.prepare"), theme)
        .help(tr("desk.handoff"))
        .preserve_focus_on_press(true)
        .size(button, button)
        .center()
        .radius(5.0)
        .hover(theme.hover)
        .on_press(
            wk_agent.on_tx(move |s: &mut WorkbenchState, k: &str, tx: &mut Tx| {
                agent::open_draft_for_excerpt(
                    s,
                    k,
                    doc_id,
                    revision,
                    selection,
                    Excerpt::Range(agent_range.clone()),
                    tx,
                );
            }),
        )
        .child(
            text("AI")
                .font(theme.label_sm)
                .color(theme.accent)
                .a11y_hidden(),
        );

    let wk_search = wk.clone();
    let search_range = sel_range.clone();
    let search_btn = button_base("selection-search", tr("menu.search_workspace"), theme)
        .help(tr("menu.search_workspace"))
        .preserve_focus_on_press(true)
        .size(button, button)
        .center()
        .radius(5.0)
        .hover(theme.hover)
        .on_press(
            wk_search.on_tx(move |s: &mut WorkbenchState, k: &str, tx: &mut Tx| {
                let query = s
                    .workspace
                    .document(doc_id)
                    .map(|d| {
                        d.text()
                            .slice(search_range.start..search_range.end)
                            .into_owned()
                    })
                    .unwrap_or_default();
                if !query.is_empty() {
                    s.show_workspace_search(k, Some(query), tx);
                }
            }),
        )
        .child(
            icon(&crate::workbench_chrome::ICON_SEARCH, 15.)
                .color(theme.ink)
                .a11y_hidden(),
        );

    let divider = || el().w(1.).h(16.).mx(2.).fill(theme.rule);
    let wk_copy = wk.clone();
    let copy_label = tr("menu.copy");
    let copy_btn = button_base("selection-copy", copy_label.clone(), theme)
        .help(copy_label)
        .preserve_focus_on_press(true)
        .size(button, button)
        .center()
        .radius(5.0)
        .hover(theme.hover)
        .on_press(wk_copy.on_tx(|s, k, tx| {
            crate::workbench_host::dispatch_menu_command(s, k, crate::menus::MenuCommand::Copy, tx);
        }))
        .child(icon(&ICON_COPY, 16.).color(theme.ink).a11y_hidden());
    let mut main_row = row()
        .key("selection-main-row")
        .items_center()
        .gap(2.)
        .px(5.)
        .py(4.)
        .child(copy_btn)
        .child(divider());
    let mut content = col().items_center();
    if !is_read_only {
        let code = || {
            cmd_btn(
                "selection-code",
                &ICON_CODE,
                tr("menu.inline_code"),
                Cmd::ToggleCode,
            )
        };
        let strike = || {
            cmd_btn(
                "selection-strike",
                &ICON_STRIKE,
                tr("menu.strikethrough"),
                Cmd::ToggleStrikethrough,
            )
        };
        main_row = main_row
            .child(cmd_btn(
                "selection-bold",
                &ICON_BOLD,
                tr("menu.bold"),
                Cmd::ToggleBold,
            ))
            .child(cmd_btn(
                "selection-italic",
                &ICON_ITALIC,
                tr("menu.italic"),
                Cmd::ToggleItalic,
            ))
            .children((!compact).then(code))
            .child(cmd_btn(
                "selection-highlight",
                &ICON_HIGHLIGHT,
                tr("menu.highlight"),
                Cmd::ToggleHighlight,
            ))
            .children((!compact).then(strike))
            .child(cmd_btn(
                "selection-link",
                &ICON_LINK,
                tr("menu.insert_link"),
                Cmd::InsertLink,
            ))
            .child(heading_btn)
            .children((!compact || is_workspace).then(divider));
        if compact && headings_open {
            content = content.child(
                row()
                    .key("selection-compact-row")
                    .items_center()
                    .gap(4.)
                    .pt(3.)
                    .child(code())
                    .child(strike())
                    .child(divider())
                    .child(agent_btn),
            );
        } else if !compact {
            main_row = main_row.child(agent_btn);
        }
    }
    if is_workspace {
        main_row = main_row
            .child(cmd_btn(
                "selection-comment",
                &ICON_COMMENT,
                tr("menu.add_comment"),
                Cmd::AddComment,
            ))
            .child(search_btn);
    }
    if headings_open {
        let mut h_row = row()
            .key("selection-levels-row")
            .items_center()
            .gap(2.)
            .padding(4.)
            .border_sides([0., 0., 1., 0.], theme.rule.alpha(0.6));
        for (key, lbl, cmd) in [
            ("format-paragraph", "P", Cmd::SetParagraph),
            ("format-h1", "H1", Cmd::SetHeading1),
            ("format-h2", "H2", Cmd::SetHeading2),
            ("format-h3", "H3", Cmd::SetHeading3),
            ("format-h4", "H4", Cmd::SetHeading4),
            ("format-h5", "H5", Cmd::SetHeading5),
            ("format-h6", "H6", Cmd::SetHeading6),
        ] {
            let wk_l = wk.clone();
            h_row = h_row.child(
                button_base(key, lbl, theme)
                    .preserve_focus_on_press(true)
                    .size(button, button)
                    .center()
                    .radius(4.0)
                    .hover(theme.hover)
                    .on_press(wk_l.on_tx(move |s, k, tx| {
                        s.with_window_mut(k, |w| w.selection_format_open = false);
                        actions::run(s, k, cmd, tx);
                    }))
                    .child(
                        text(lbl)
                            .font(theme.caption_strong)
                            .color(theme.ink)
                            .a11y_hidden(),
                    ),
            );
        }
        content = content.child(h_row);
    }

    let target = if is_read_only {
        format!(
            "{}{}",
            window.active_pane_key_prefix(),
            crate::view::SELECTION_MARK
        )
    } else {
        crate::view::EDITOR_CARET.to_owned()
    };
    let card_content = content
        .child(main_row)
        .key("selection-formatting-bar")
        .frame_motion(rune::Anim::INSTANT)
        .instant_changes()
        .preserve_focus_on_press(true)
        .on_layout_tx(reveal_above_bar(wk, target))
        .on_press(|_s: &mut WorkbenchState, tx: &mut Tx| tx.live_only());
    let mut card = frosted_surface(card_content, theme, 11.);
    if theme.dark {
        card = card.fill(crate::theme::mix_surface(theme.raised, theme.ink, 0.033));
    }
    // Only the card receives pointer input. The fade prevents partly covered
    // text from competing with commands and leaves the scrollbar completely clear.
    let fade = el()
        .inert()
        .pin(Some(0.), Some(0.), Some(9.), Some(0.))
        .linear_gradient(
            0.,
            [
                (0., theme.paper),
                (0.55, theme.paper.alpha(0.86)),
                (1., theme.paper.alpha(0.)),
            ],
        );
    let inset = if has_corner && pane_width < 600. {
        43.
    } else {
        14.
    };
    let dock = col()
        .key("document-selection-dock")
        .pin(Some(0.), None, Some(0.), Some(0.))
        .items_center()
        .no_scroll_anchor()
        .frame_motion(rune::Anim::INSTANT)
        .instant_changes()
        .transition(crate::ui_kit::floating_bar_transition(8.0))
        .pt(12.)
        .pb(inset)
        .child(fade)
        .child(card);
    // Include the 12 pt fade above the main row (38 pt), heading row (+38 pt),
    // or all three compact rows (100 pt in total) in the bottom scroll inset.
    let clearance = inset
        + if headings_open {
            if compact { 112. } else { 88. }
        } else {
            50.
        };
    Some((dock, clearance))
}
