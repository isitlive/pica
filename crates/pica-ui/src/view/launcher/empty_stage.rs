//! Empty-document fallback and direct-start Workspace Empty Stage views.

use rune::{El, ScrollSpec, col, el, row, spacer, text};

use crate::state::{WinKey, WindowView, WorkbenchState};
use crate::theme::WorkbenchTheme;

pub(crate) fn empty_state(theme: WorkbenchTheme) -> El {
    col()
        .key("empty-state")
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .min_h(0.0)
        .center()
        .px(24.0)
        .py(32.0)
        .child(
            col()
                .w_full()
                .max_w(440.0)
                .items_center()
                .gap(10.0)
                .child(
                    text(crate::i18n::tr("welcome.empty_doc_title"))
                        .key("empty-title")
                        .font(theme.title)
                        .color(theme.ink)
                        .wrap_anywhere(),
                )
                .child(
                    text(crate::i18n::tr("welcome.empty_doc_subtitle"))
                        .key("empty-message")
                        .font(theme.ui)
                        .color(theme.muted)
                        .wrap_anywhere(),
                ),
        )
}

/// JetBrains/Craft-style direct-start writing stage displayed inside an open
/// Workspace when zero tabs are open. Offers one-click blank note creation,
/// Quick Open (`⌘P`), and up to 5 recently edited Markdown notes.
pub(crate) fn workspace_empty_stage_view(
    _state: &WorkbenchState,
    window_view: &WindowView<'_>,
    window_key: &str,
    theme: WorkbenchTheme,
) -> El {
    let kit = theme.kit();
    let wk = WinKey::new(window_key);
    let recent_notes = &window_view.window.sub.empty_stage_recent_notes;
    let compact_pane = window_view.window.sub.dock.pane_count() > 1
        || window_view.window.sub.viewport_width < 760.0;
    let pad_x: f32 = if compact_pane { 12.0 } else { 48.0 };
    let pad_y: f32 = if compact_pane { 24.0 } else { 48.0 };

    let mut stage = col()
        .key("empty-stage-card-content")
        .w_full()
        .min_w(0.0)
        .max_w(480.0)
        .items_center()
        .gap(18.0)
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(5.0)
                .child(
                    text(crate::i18n::tr("welcome.empty_doc_title"))
                        .key("empty-title")
                        .font(theme.title)
                        .color(theme.ink)
                        .wrap_anywhere(),
                )
                .child(
                    text(crate::i18n::tr("welcome.empty_doc_subtitle"))
                        .key("empty-message")
                        .font(theme.detail)
                        .color(theme.muted)
                        .wrap_anywhere(),
                ),
        )
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .justify_center()
                .flex_wrap()
                .gap(8.0)
                .child(
                    rune_kit::Button::new(crate::i18n::tr("welcome.new_blank_note"))
                        .variant(rune_kit::ButtonVariant::Submit)
                        .on_press(
                            wk.on_tx(crate::workbench_host::create_quick_blank_note_in_workspace),
                        )
                        .build(&kit)
                        .min_w(0.0)
                        .cursor(rune::Cursor::Pointer)
                        .key("empty-stage-new-note"),
                )
                .child(
                    rune_kit::Button::new(format!(
                        "{}  {}",
                        crate::i18n::tr("welcome.quick_open_hint"),
                        if cfg!(target_os = "macos") {
                            "⌘P"
                        } else {
                            "Ctrl+P"
                        }
                    ))
                    .variant(rune_kit::ButtonVariant::Outline)
                    .on_press(wk.on_tx(|s, k, tx| {
                        crate::workbench_host::dispatch_command_effect(
                            s,
                            k,
                            crate::commands::CommandEffect::QuickOpen,
                            tx,
                        );
                    }))
                    .build(&kit)
                    .min_w(0.0)
                    .cursor(rune::Cursor::Pointer)
                    .key("empty-stage-quick-open"),
                ),
        );

    if !recent_notes.is_empty() {
        let mut list = col()
            .key("empty-stage-recent-list")
            .w_full()
            .min_w(0.0)
            .gap(4.0);
        list = list.child(
            text(crate::i18n::tr("welcome.recent_in_workspace"))
                .font(theme.label_sm)
                .color(theme.muted)
                .w_full()
                .min_w(0.0)
                .truncate(),
        );
        for (idx, note) in recent_notes.iter().enumerate() {
            let rel = note.rel_path.clone();
            list = list.child(
                crate::ui_kit::button_base(
                    format!("empty-stage-recent-{idx}"),
                    note.title.clone(),
                    theme,
                )
                .w_full()
                .min_w(0.0)
                .px(8.0)
                .py(7.0)
                .gap(8.0)
                .items_center()
                .radius(5.0)
                .on_press(wk.on_tx(move |s, k, tx| {
                    let missing = s.workspace.resolve(&rel).ok().is_none_or(|wp| {
                        !s.workspace.absolute(&wp).is_file() && s.workspace.find_open(&wp).is_none()
                    });
                    if missing {
                        let msg = crate::i18n::tr_fmt!(
                            "documents.cannot_open",
                            path => rel.as_str(),
                            error => crate::i18n::tr("links.reason_missing")
                        );
                        s.toast_warning(k, msg, tx);
                        s.with_window_mut(k, |w| {
                            w.sub.empty_stage_recent_notes.retain(|n| n.rel_path != rel);
                        });
                        crate::workbench_host::schedule_empty_stage_recent_notes(s, k);
                        return;
                    }
                    if let Err(err) = crate::workbench_host::open_workspace_path_interactive(
                        s, k, &rel, false, tx,
                    ) {
                        let msg = crate::i18n::tr_fmt!(
                            "documents.cannot_open",
                            path => rel.as_str(),
                            error => err.to_string()
                        );
                        s.toast_warning(k, msg, tx);
                        s.with_window_mut(k, |w| {
                            w.sub.empty_stage_recent_notes.retain(|n| n.rel_path != rel);
                        });
                        crate::workbench_host::schedule_empty_stage_recent_notes(s, k);
                    }
                }))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(&note.title)
                                .font(theme.detail)
                                .color(theme.ink)
                                .truncate(),
                        )
                        .child(
                            text(&note.rel_path)
                                .font(theme.caption)
                                .color(theme.muted)
                                .truncate()
                                .a11y_hidden(),
                        ),
                ),
            );
        }
        stage = stage
            .child(el().w_full().h(1.0).fill(theme.rule.alpha(0.5)))
            .child(list);
    }

    // Center horizontally and visually vertically inside the card while remaining
    // scrollable without clipping on short viewports (min_h on flanking spacers).
    let top_pad = pad_y.min(28.0);
    rune_kit::ScrollBar::scroll_bar(
        col()
            .key("empty-state")
            .w_full()
            .min_w(0.0)
            .grow(1.0)
            .min_h(0.0)
            .items_center()
            .px(pad_x)
            .scroll(ScrollSpec::default())
            .child(spacer().min_h(top_pad))
            .child(stage)
            .child(spacer().min_h(top_pad)),
        &theme.kit(),
    )
}
