//! Floating selection-anchored formatting pill for `LiveWysiwyg` text selections.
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

/// Mounts the floating formatting pill anchored above `EDITOR_CARET` when there
/// is an active non-empty, non-IME Markdown selection in `LiveWysiwyg` mode.
pub(crate) fn mount_selection_bar(
    window_view: &WindowView<'_>,
    wk: &WinKey,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    let window = window_view.window;
    if window.settings_panel.is_open()
        || window.syntax_studio.is_open()
        || window.find.is_open()
        || window.agent_draft.is_some()
        || window.pointer_pressing
        || !matches!(
            crate::workbench_chrome::effective_surface(window),
            crate::workbench_host::ActiveSurface::Document
        )
    {
        return;
    }
    let Some(doc_id) = window.active_document_id() else {
        return;
    };
    let Some((doc, pane)) = window_view.document_and_pane(doc_id) else {
        return;
    };
    if !window_view
        .document_path(doc_id)
        .is_some_and(|p| p.is_markdown())
        || pane.marked_range().is_some()
    {
        return;
    }
    let is_read_only = pane.projection().is_read_only();
    let is_workspace = window.sub.session_mode.is_workspace();
    if (is_read_only && !is_workspace) || (!is_read_only && !window.editor_focused) {
        return;
    }
    let selection = pane.selections().primary();
    if selection.is_empty()
        || window
            .workspace_hit_highlights(doc_id, None, pane, doc.revision())
            .is_some()
    {
        return;
    }
    let revision = doc.revision();
    let sel_range = selection.range();
    let headings_open = window.selection_format_open;

    let cmd_btn = |key: &'static str, glyph: &'static Icon, label: String, cmd: Cmd| {
        let wk_c = wk.clone();
        button_base(key, label.clone(), theme)
            .help(label)
            .preserve_focus_on_press(true)
            .size(26.0, 26.0)
            .center()
            .radius(5.0)
            .hover(theme.hover)
            .on_press(wk_c.on_tx(move |s, k, tx| actions::run(s, k, cmd, tx)))
            .child(icon(glyph, 14.0).color(theme.ink).a11y_hidden())
    };

    let wk_h = wk.clone();
    let heading_btn = button_base("selection-headings-toggle", tr("menu.heading"), theme)
        .help(tr("menu.heading"))
        .preserve_focus_on_press(true)
        .expanded(headings_open)
        .h(26.0)
        .px(7.0)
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
            text("H▾")
                .font(theme.caption_strong)
                .color(theme.ink)
                .a11y_hidden(),
        );

    let wk_agent = wk.clone();
    let agent_range = sel_range.clone();
    let agent_btn = button_base("selection-agent-prepare", tr("desk.prepare"), theme)
        .help(tr("desk.handoff"))
        .preserve_focus_on_press(true)
        .h(26.0)
        .px(7.0)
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
                .font(theme.caption_strong)
                .color(theme.accent)
                .a11y_hidden(),
        );

    let wk_search = wk.clone();
    let search_range = sel_range.clone();
    let search_btn = button_base("selection-search", tr("menu.find"), theme)
        .help(tr("menu.find"))
        .preserve_focus_on_press(true)
        .size(26.0, 26.0)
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
            icon(&crate::workbench_chrome::ICON_SEARCH, 13.5)
                .color(theme.ink)
                .a11y_hidden(),
        );

    let mut main_row = row().items_center().gap(2.0).px(5.0).py(4.0);
    if !is_read_only {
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
            .child(cmd_btn(
                "selection-code",
                &ICON_CODE,
                tr("menu.inline_code"),
                Cmd::ToggleCode,
            ))
            .child(cmd_btn(
                "selection-highlight",
                &ICON_HIGHLIGHT,
                tr("menu.highlight"),
                Cmd::ToggleHighlight,
            ))
            .child(cmd_btn(
                "selection-strike",
                &ICON_STRIKE,
                tr("menu.strikethrough"),
                Cmd::ToggleStrikethrough,
            ))
            .child(cmd_btn(
                "selection-link",
                &ICON_LINK,
                tr("menu.insert_link"),
                Cmd::InsertLink,
            ))
            .child(heading_btn)
            .child(el().w(1.0).h(16.0).mx(2.0).fill(theme.rule.alpha(0.6)));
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
    main_row = main_row.children((!is_read_only).then_some(agent_btn));

    let mut content = col().gap(2.0).child(main_row);
    if headings_open {
        let mut h_row = row()
            .items_center()
            .gap(2.0)
            .px(5.0)
            .pb(4.0)
            .pt(2.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.45));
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
                    .h(24.0)
                    .px(7.0)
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

    let (anchor, gap) = if is_read_only {
        (window.active_editor_key(), 8.0)
    } else {
        (crate::view::EDITOR_CARET.to_owned(), 16.0)
    };
    let card_content = content
        .key("selection-formatting-bar")
        .preserve_focus_on_press(true)
        .on_press(|_s: &mut WorkbenchState, tx: &mut Tx| tx.live_only());
    let card = frosted_surface(card_content, theme, 8.0)
        .anchored_fit(anchor, rune::Side::Top, rune::Align::Center, gap)
        .anchored_margin(8.0);
    overlays.push(card);
}
