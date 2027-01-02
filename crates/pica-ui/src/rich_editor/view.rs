//! Z-axis in-app floating sheet UI for editing Math and Mermaid blocks.
//!
//! Follows `#583` UI prohibitions: single calm sheet surface, crisp 1px hairlines,
//! zero nested decorative cards, zero glow/glassmorphism noise, and draft-only
//! commits (`Apply` / `⌘↵`) with low-frequency debounced previews.

use rune::{Cursor, El, Key, KeyEvent, Phase, ScrollSpec, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, CodeEditor, ControlSize, IconButton, IconButtonVariant, ScrollBar as _,
    glyphs,
};

use crate::i18n::tr;
use crate::rich_islands::math::block_math_preview_slot;
use crate::state::{WinKey, WindowView, WorkbenchState};
use crate::theme::WorkbenchTheme;
use crate::view::blocks::object_toolbar::{ICON_DELETE_TRASH, ICON_EDIT_PEN, ICON_EXPORT_FILE};

use super::{
    DEFAULT_MATH_SPLIT_RATIO, DEFAULT_MERMAID_SPLIT_RATIO, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO,
    RichBlockDraft, RichDraftKind, apply_and_save_rich_editor, apply_rich_editor_draft,
    copy_rich_editor_draft, delete_rich_editor_block, dismiss_rich_editor,
    export_rich_editor_draft, force_discard_rich_editor, keep_editing_rich_editor,
    request_dismiss_rich_editor,
};

/// Height of the draggable horizontal split handle between preview and code panes.
const SPLIT_HANDLE_HEIGHT: f32 = 10.0;

/// Mounts the centered Z-axis floating editor dialog onto root `overlays`
/// without altering the underlying document viewport layout or scroll offset.
pub(crate) fn mount_rich_block_editor_overlay(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    let Some(draft) = window_view.window.sub.rich_editor.active.as_ref() else {
        if let Some(preview) = window_view.window.sub.rich_editor.image_preview.as_ref() {
            super::image_preview::mount_image_preview_overlay(
                window_view,
                preview,
                wk,
                theme,
                overlays,
            );
        } else if let Some(preview) = window_view.window.sub.rich_editor.mermaid_preview.as_ref() {
            super::mermaid_preview::mount_mermaid_preview_overlay(
                state,
                window_view,
                preview,
                wk,
                theme,
                overlays,
            );
        }
        return;
    };
    let vp_w = window_view.window.sub.viewport_width.max(640.0);
    let vp_h = window_view.window.sub.viewport_height.max(420.0);
    let sheet_w = (vp_w - 72.0).clamp(420.0, 960.0).floor();
    let sheet_max_h = (vp_h - 88.0).clamp(320.0, 760.0).floor();
    let scale = window_view.window.display_scale.max(1.0);
    let dirty = draft.is_dirty();
    let confirming_discard = dirty && window_view.window.sub.rich_editor.confirming_discard;
    let pending_preview = draft.is_preview_pending();

    let header = build_header(draft, wk, dirty, pending_preview, theme);
    let discard_bar = confirming_discard.then(|| build_discard_confirm_bar(wk, theme));
    let body_sheet_h = if confirming_discard {
        (sheet_max_h - 46.0).max(280.0)
    } else {
        sheet_max_h
    };
    let body = build_body(
        state,
        window_view,
        draft,
        wk,
        sheet_w,
        body_sheet_h,
        theme,
        scale,
    );

    let card_border = theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 });
    let wk_key = wk.clone();
    let wk_esc = wk.clone();
    let dialog = crate::elevation::apply_elevation(
        col()
            .key("rich-editor-dialog")
            .data(crate::theme::OpaqueFloatingSurface)
            .role("dialog")
            .label(draft.title())
            .w(sheet_w)
            .max_w(sheet_w)
            .h(sheet_max_h)
            .max_h(sheet_max_h)
            .radius(crate::workbench_chrome::FRAME_RADIUS)
            .clip_rounded(crate::workbench_chrome::FRAME_RADIUS)
            .fill(theme.canvas)
            .border(1.0, card_border)
            .transition(crate::ui_kit::overlay_transition(0.97))
            .on_press(|_s: &mut WorkbenchState, tx: &mut rune::Tx| tx.live_only())
            .on_escape(wk_esc.on_tx(dismiss_rich_editor))
            .on_key_preview(
                move |s: &mut WorkbenchState, ev: &KeyEvent, tx: &mut rune::Tx| {
                    let primary = if cfg!(any(target_os = "macos", target_os = "ios")) {
                        ev.mods.cmd
                    } else {
                        ev.mods.ctrl
                    };
                    if primary && !ev.mods.alt && !ev.mods.shift && matches!(ev.key, Key::Enter) {
                        apply_rich_editor_draft(s, wk_key.as_str(), tx);
                        return true;
                    }
                    let is_save_key = matches!(&ev.key, Key::Command('s' | 'S'))
                        || matches!(&ev.key, Key::Text(t) if t.eq_ignore_ascii_case("s"));
                    if primary && !ev.mods.alt && !ev.mods.shift && is_save_key {
                        apply_and_save_rich_editor(s, wk_key.as_str(), tx);
                        return true;
                    }
                    false
                },
            )
            .child(header)
            .children(discard_bar)
            .child(body),
        crate::elevation::ElevationLevel::Overlay,
        theme.dark,
    );

    let wk_bg = wk.clone();
    overlays.push(
        col()
            .key("rich-editor-backdrop")
            .role("presentation")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(theme.kit().c.scrim)
            .transition(crate::ui_kit::scrim_transition())
            .modal(true, |_: &mut WorkbenchState| {})
            .on_press(wk_bg.on_tx(|s, k, tx| request_dismiss_rich_editor(s, k, false, tx)))
            .child(dialog),
    );
}

fn build_discard_confirm_bar(wk: &WinKey, theme: WorkbenchTheme) -> El {
    let kit = theme.kit();
    let wk_keep = wk.clone();
    let wk_discard = wk.clone();
    let (warn_fg, warn_bg) = theme.callout_colors(crate::theme::CalloutFamily::Warning);
    col().w_full().px(10.0).pb(8.0).shrink_by(0.0).child(
        row()
            .key("rich-editor-discard-banner")
            .w_full()
            .h(38.0)
            .min_w(0.0)
            .shrink_by(0.0)
            .px(12.0)
            .items_center()
            .justify_between()
            .gap(10.0)
            .radius(8.0)
            .fill(warn_bg)
            .border(1.0, warn_fg.alpha(0.30))
            .child(
                text(tr("editor.rich_editor_discard_prompt"))
                    .font(theme.detail)
                    .color(theme.ink)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                row()
                    .items_center()
                    .gap(6.0)
                    .shrink_by(0.0)
                    .child(
                        Button::new(tr("editor.rich_editor_keep_editing"))
                            .variant(ButtonVariant::GhostMuted)
                            .control_size(ControlSize::Small)
                            .on_press(wk_keep.on_tx(keep_editing_rich_editor))
                            .build(&kit)
                            .key("rich-editor-keep-editing"),
                    )
                    .child(
                        Button::new(tr("editor.rich_editor_discard_confirm"))
                            .variant(ButtonVariant::Danger)
                            .control_size(ControlSize::Small)
                            .on_press(wk_discard.on_tx(force_discard_rich_editor))
                            .build(&kit)
                            .key("rich-editor-confirm-discard"),
                    ),
            ),
    )
}

fn build_header(
    draft: &RichBlockDraft,
    wk: &WinKey,
    dirty: bool,
    pending_preview: bool,
    theme: WorkbenchTheme,
) -> El {
    let kit = theme.kit();
    let mut left = row()
        .items_center()
        .gap(8.0)
        .min_w(0.0)
        .shrink()
        .child(
            icon(&ICON_EDIT_PEN, 14.0)
                .color(if dirty { theme.accent } else { theme.muted })
                .a11y_hidden(),
        )
        .child(
            text(draft.title())
                .font(theme.label_sm)
                .color(theme.ink)
                .truncate(),
        );
    if dirty {
        left = left.child(
            el().key("rich-editor-dirty-dot")
                .label(tr("editor.rich_editor_modified"))
                .help(tr("editor.rich_editor_modified"))
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(theme.accent),
        );
    }
    if pending_preview {
        left = left.child(
            text(tr("editor.rich_editor_updating"))
                .key("rich-editor-updating")
                .font(theme.micro)
                .color(theme.muted),
        );
    }

    let export_tip = tr("editor.export_svg");
    let copy_tip = tr("editor.copy_source");

    let wk_copy = wk.clone();
    let wk_export = wk.clone();
    let wk_cancel = wk.clone();
    let wk_apply = wk.clone();

    let wk_png = wk.clone();
    let wk_delete = wk.clone();
    let delete_tip = tr("editor.delete_object");
    let png_name = match draft.kind {
        RichDraftKind::Math { .. } => format!("formula-{}.png", draft.block_index + 1),
        RichDraftKind::Mermaid { .. } => format!("diagram-{}.png", draft.block_index + 1),
    };
    let right = row()
        .items_center()
        .gap(6.0)
        .shrink_by(0.0)
        .child(
            IconButton::new(&glyphs::COPY)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(copy_tip.clone())
                .on_press(wk_copy.on_tx(copy_rich_editor_draft))
                .build(&kit)
                .key("rich-editor-copy")
                .help(copy_tip),
        )
        .child(
            IconButton::new(&ICON_EXPORT_FILE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(export_tip.clone())
                .on_press(
                    wk_export.on_tx(move |s, k, tx| export_rich_editor_draft(s, k, theme, tx)),
                )
                .build(&kit)
                .key("rich-editor-export")
                .help(export_tip),
        )
        .child(
            Button::new("PNG")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(wk_png.on_tx(move |_s, k, tx| {
                    crate::native_export::export_subtree_as_png(
                        "rich-editor-preview-capture".to_owned(),
                        png_name.clone(),
                        k.to_owned(),
                        tx,
                    );
                }))
                .build(&kit)
                .key("rich-editor-export-png")
                .help(tr("editor.export_png")),
        )
        .child(
            IconButton::new(&ICON_DELETE_TRASH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(delete_tip.clone())
                .on_press(wk_delete.on_tx(|s, k, tx| {
                    let _ = delete_rich_editor_block(s, k, tx);
                }))
                .build(&kit)
                .key("rich-editor-delete")
                .help(delete_tip),
        )
        .child(
            el().w(1.0)
                .h(14.0)
                .mx(2.0)
                .fill(theme.rule.alpha(0.6))
                .a11y_hidden(),
        )
        .child(
            Button::new(tr("editor.rich_editor_cancel"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(wk_cancel.on_tx(dismiss_rich_editor))
                .build(&kit)
                .key("rich-editor-cancel"),
        )
        .child(
            Button::new(tr("editor.rich_editor_apply"))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .disabled(!dirty)
                .on_press(wk_apply.on_tx(|s, k, tx| {
                    let _ = apply_rich_editor_draft(s, k, tx);
                }))
                .build(&kit)
                .key("rich-editor-apply"),
        );

    row()
        .key("rich-editor-header")
        .w_full()
        .h(42.0)
        .min_w(0.0)
        .shrink_by(0.0)
        .px(14.0)
        .items_center()
        .justify_between()
        .gap(12.0)
        .child(left)
        .child(right)
}

#[allow(clippy::too_many_arguments)]
fn build_body(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    draft: &RichBlockDraft,
    wk: &WinKey,
    sheet_w: f32,
    sheet_max_h: f32,
    theme: WorkbenchTheme,
    scale: f32,
) -> El {
    let kit = theme.kit();
    let card_border = theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 });
    // Outer border (2px) + header (42px) + bottom trough inset (10px).
    let body_h = (sheet_max_h - 54.0).max(220.0).floor();
    let inner_card_w = (sheet_w - 22.0).max(240.0);
    let usable_h = (body_h - SPLIT_HANDLE_HEIGHT).max(170.0);
    let min_editor_h = 100.0_f32.min(usable_h * 0.45);
    let min_preview_h = (usable_h * MIN_SPLIT_RATIO)
        .max(108.0)
        .min((usable_h - min_editor_h).max(80.0));
    let max_preview_h = (usable_h * MAX_SPLIT_RATIO)
        .min((usable_h - min_editor_h).max(min_preview_h))
        .max(min_preview_h);

    match &draft.kind {
        RichDraftKind::Math {
            source,
            eq_label,
            preview_source,
            ..
        } => {
            let applied = window_view.window.settings_panel.applied_settings();
            let sheet = crate::layout_engine::DocumentStyleSheet::resolve(
                theme,
                &applied.typography,
                &applied.styles,
            );
            let ratio = window_view
                .window
                .sub
                .rich_editor
                .math_split_ratio
                .clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
            let preview_h = (usable_h * ratio)
                .round()
                .clamp(min_preview_h, max_preview_h);
            let editor_h = (usable_h - preview_h).max(min_editor_h).floor();
            let preview_inner = block_math_preview_slot(
                &state.app.islands.math,
                "rich-editor-preview-slot",
                preview_source,
                theme,
                &sheet,
                scale,
                eq_label.as_deref(),
                Some((inner_card_w - 48.0).max(200.0)),
            )
            .key("rich-editor-preview-capture");
            let preview_scroll = col()
                .key("rich-editor-preview")
                .w_full()
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .px(24.0)
                .py(16.0)
                .items_center()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    col()
                        .w_full()
                        .min_h((preview_h - 34.0).max(48.0))
                        .center()
                        .child(preview_inner),
                )
                .scroll_bar(&kit);
            let preview_pane = el()
                .key("rich-editor-preview-card")
                .w_full()
                .h(preview_h)
                .min_w(0.0)
                .shrink_by(0.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(theme.paper)
                .border(1.0, card_border)
                .child(preview_scroll);
            let split_handle = build_split_handle(
                wk,
                false,
                preview_h,
                usable_h,
                min_preview_h,
                max_preview_h,
                theme,
            );
            let wk_edit = wk.clone();
            let editor = CodeEditor::new(source)
                .key("rich-editor-source")
                .label(tr("editor.rich_editor_math"))
                .style(theme.mono_sm)
                .line_numbers(true)
                .scroll_bar(true)
                .highlight_active_line(true)
                .highlight_matching_brackets(true)
                .plain()
                .height((editor_h - 2.0).max(80.0))
                .on_edit(move |s: &mut WorkbenchState| {
                    let Some(w) = s.windows.get_mut(wk_edit.as_str()) else {
                        unreachable!("window missing during rich editor edit");
                    };
                    let Some(RichBlockDraft {
                        kind: RichDraftKind::Math { source, .. },
                        ..
                    }) = w.sub.rich_editor.active.as_mut()
                    else {
                        unreachable!("math draft missing during edit");
                    };
                    source
                })
                .build(&kit);
            let editor_pane = col()
                .key("rich-editor-source-card")
                .w_full()
                .h(editor_h)
                .min_w(0.0)
                .min_h(0.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(theme.paper)
                .border(1.0, card_border)
                .child(editor);
            col()
                .key("rich-editor-body-math")
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .px(10.0)
                .pb(10.0)
                .child(preview_pane)
                .child(split_handle)
                .child(editor_pane)
        }
        RichDraftKind::Mermaid {
            source,
            preview_source,
            ..
        } => {
            let ratio = window_view
                .window
                .sub
                .rich_editor
                .mermaid_split_ratio
                .clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
            let preview_h = (usable_h * ratio)
                .round()
                .clamp(min_preview_h, max_preview_h);
            let editor_h = (usable_h - preview_h).max(min_editor_h).floor();
            let preview_w = (inner_card_w - 2.0).max(220.0);
            let zoom_lens = wk.lens(|w| &mut w.sub.rich_editor.mermaid_zoom);
            let diagram = state
                .app
                .islands
                .mermaid
                .render_editor_preview_canvas::<WorkbenchState>(
                    "rich-editor-mermaid-slot",
                    "rich-editor-preview-capture",
                    preview_source,
                    theme,
                    preview_w,
                    (preview_h - 2.0).max(96.0),
                    &window_view.window.sub.rich_editor.mermaid_zoom,
                    zoom_lens,
                );
            let preview_pane = el()
                .key("rich-editor-preview")
                .w_full()
                .h(preview_h)
                .min_w(0.0)
                .shrink_by(0.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(theme.paper)
                .border(1.0, card_border)
                .child(diagram);
            let split_handle = build_split_handle(
                wk,
                true,
                preview_h,
                usable_h,
                min_preview_h,
                max_preview_h,
                theme,
            );
            let wk_edit = wk.clone();
            let editor = CodeEditor::new(source)
                .key("rich-editor-source")
                .label(tr("editor.rich_editor_mermaid"))
                .style(theme.mono_sm)
                .line_numbers(true)
                .scroll_bar(true)
                .highlight_active_line(true)
                .highlight_matching_brackets(true)
                .plain()
                .height((editor_h - 2.0).max(80.0))
                .on_edit(move |s: &mut WorkbenchState| {
                    let Some(w) = s.windows.get_mut(wk_edit.as_str()) else {
                        unreachable!("window missing during rich editor edit");
                    };
                    let Some(RichBlockDraft {
                        kind: RichDraftKind::Mermaid { source, .. },
                        ..
                    }) = w.sub.rich_editor.active.as_mut()
                    else {
                        unreachable!("mermaid draft missing during edit");
                    };
                    source
                })
                .build(&kit);
            let editor_pane = col()
                .key("rich-editor-source-card")
                .w_full()
                .h(editor_h)
                .min_w(0.0)
                .min_h(0.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(theme.paper)
                .border(1.0, card_border)
                .child(editor);
            col()
                .key("rich-editor-body-mermaid-stacked")
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .px(10.0)
                .pb(10.0)
                .child(preview_pane)
                .child(split_handle)
                .child(editor_pane)
        }
    }
}

/// Interactive horizontal drag handle (`Cursor::ResizeNs`) sitting inside the
/// `theme.canvas` trough between the top preview card and bottom code card
/// (matching Pica's `vertical_resize_handle`). Dragging downward grows the
/// preview card, dragging upward grows the code card, and double-clicking
/// restores the default split ratio.
fn build_split_handle(
    wk: &WinKey,
    is_mermaid: bool,
    start_preview_h: f32,
    usable_h: f32,
    min_preview_h: f32,
    max_preview_h: f32,
    theme: WorkbenchTheme,
) -> El {
    let default_ratio = if is_mermaid {
        DEFAULT_MERMAID_SPLIT_RATIO
    } else {
        DEFAULT_MATH_SPLIT_RATIO
    };
    let label = tr("editor.rich_editor_resize_split");
    let wk_drag = wk.clone();
    row()
        .key("rich-editor-split-handle")
        .role("separator")
        .preserve_focus_on_press(true)
        .label(label.clone())
        .help(label)
        .w_full()
        .h(SPLIT_HANDLE_HEIGHT)
        .shrink_by(0.0)
        .center()
        .radius(4.0)
        .cursor(Cursor::ResizeNs)
        .hover(theme.accent.alpha(if theme.dark { 0.16 } else { 0.12 }))
        .on_drag(move |s: &mut WorkbenchState, drag, tx| {
            let apply_ratio = |state: &mut WorkbenchState, next_ratio: f32| {
                let clamped = next_ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                if let Some(w) = state.windows.get_mut(wk_drag.as_str()) {
                    if is_mermaid {
                        w.sub.rich_editor.mermaid_split_ratio = clamped;
                    } else {
                        w.sub.rich_editor.math_split_ratio = clamped;
                    }
                }
            };
            match drag.phase {
                Phase::Down if drag.clicks >= 2 => {
                    drag.data = f32::NAN;
                    apply_ratio(s, default_ratio);
                    tx.instant();
                }
                Phase::Down => {
                    drag.data = start_preview_h.clamp(min_preview_h, max_preview_h);
                    tx.live_only();
                }
                Phase::Move => {
                    if drag.clicks >= 2 || !drag.data.is_finite() {
                        tx.live_only();
                        return;
                    }
                    let next_h = (drag.data + drag.dy)
                        .round()
                        .clamp(min_preview_h, max_preview_h);
                    apply_ratio(s, next_h / usable_h.max(1.0));
                    tx.instant();
                }
                Phase::Up => {
                    if drag.clicks >= 2 || !drag.data.is_finite() {
                        tx.live_only();
                        return;
                    }
                    let final_h = if drag.cancelled() {
                        drag.data.clamp(min_preview_h, max_preview_h)
                    } else {
                        (drag.data + drag.dy)
                            .round()
                            .clamp(min_preview_h, max_preview_h)
                    };
                    apply_ratio(s, final_h / usable_h.max(1.0));
                    tx.instant();
                }
            }
        })
        .child(
            el().w(40.0)
                .h(3.0)
                .radius(1.5)
                .fill(theme.rule.alpha(if theme.dark { 0.85 } else { 0.95 }))
                .a11y_hidden(),
        )
}
