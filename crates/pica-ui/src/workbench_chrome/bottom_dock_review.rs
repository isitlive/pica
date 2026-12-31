//! Spacious, full-width Agent Review panel rendered inside the unified bottom
//! workbench dock (#730).
//!
//! Displays exactly two clear categories when pending items exist:
//! 1. Modified files & inline text hunks (`采纳 / 放弃`, `采纳此文件 / 放弃此文件`)
//! 2. Pending file operations (`Create` / `Rename` / `Export` -> `允许 / 拒绝`)

use rune::{Color, Cursor, El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{Badge, BadgeVariant, ScrollBar as _, glyphs};

use crate::agent_inline_review::{InlineHunkSnapshot, ReviewNavTarget, staged_file_proposals};
use crate::i18n::{tr, tr_fmt};
use crate::state::{WinKey, WindowView, WorkbenchRead as _, WorkbenchState};
use crate::theme::{TNUM, WorkbenchTheme};
use crate::ui_kit::{Tone, action_chip_tx, button_base};
use crate::workbench_editorial::editorial_empty_state;

const BOTTOM_DOCK_REVIEW_SCROLL_KEY: &str = "bottom-dock-review-scroll";

/// Builds the full-width Agent Review tab body inside the bottom dock.
pub(super) fn agent_review_panel_view(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    stage_w: f32,
    theme: WorkbenchTheme,
) -> El {
    let kit = theme.kit();
    let active_doc = window_view.active_document();
    let file_changes = state
        .app
        .inline_review
        .unified_file_changes(&state.workspace);
    let file_proposals = staged_file_proposals(&state.workspace);
    let compact = stage_w < 680.0;

    if file_changes.is_empty() && file_proposals.is_empty() {
        return col()
            .key("bottom-dock-review-empty")
            .w_full()
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .px(16.0)
            .items_start()
            .scroll(ScrollSpec::default())
            .child(editorial_empty_state(
                "bottom-dock-review-empty-card",
                tr("bottom_dock.review_empty_title"),
                crate::status_chrome::agent_access_hint(&state.applied_settings(wk.as_str()).mcp),
                theme,
            ))
            .scroll_bar(&kit);
    }

    let mut content = col()
        .key("bottom-dock-review-list")
        .w_full()
        .min_w(0.0)
        .pb(10.0);

    for (idx, entry) in file_changes.into_iter().enumerate() {
        let is_current = active_doc.is_some() && entry.document == active_doc;
        let full_rel = entry.path.as_str().to_owned();
        let (dir_prefix, file_name) = split_rel_path(&full_rel);
        let count_text = tr_fmt!("review.changes_file_count", count => entry.hunk_count);

        let jump_path = entry.path.clone();
        let jump_doc = entry.document;
        let jump_target = entry.first_target;
        let jump_range = entry.first_range.clone();
        let dec_doc = entry.document;

        let mut file_title = row()
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .gap(8.0)
            .child(
                icon(&glyphs::FILE_TEXT, 14.0)
                    .color(if is_current {
                        theme.accent
                    } else {
                        theme.muted
                    })
                    .shrink_by(0.0)
                    .a11y_hidden(),
            )
            .child(
                text(file_name.to_owned())
                    .font(theme.ui_strong)
                    .color(theme.ink)
                    .single_line()
                    .shrink_by(0.0),
            );
        if let Some(dir) = dir_prefix
            && !compact
        {
            file_title = file_title.child(
                text(dir.to_owned())
                    .font(theme.caption)
                    .color(theme.muted)
                    .truncate()
                    .min_w(0.0)
                    .shrink(),
            );
        }
        file_title = file_title.child(
            Badge::new(count_text.clone())
                .variant(if is_current {
                    BadgeVariant::Accent
                } else {
                    BadgeVariant::Neutral
                })
                .mono()
                .build(&kit),
        );

        let file_jump_btn = button_base(
            format!("bottom-dock-review-change-file-{idx}"),
            format!("{full_rel} ({count_text})"),
            theme,
        )
        .help(tr("bottom_dock.open_in_editor"))
        .preserve_focus_on_press(true)
        .grow(1.0)
        .min_w(0.0)
        .py(3.0)
        .px(4.0)
        .radius(5.0)
        .items_center()
        .on_press(wk.on_tx(move |s, k, tx| {
            crate::workbench_host::inline_review_jump_to_file(
                s,
                k,
                jump_path.clone(),
                jump_doc,
                jump_target,
                jump_range.clone(),
                tx,
            );
        }))
        .child(file_title);

        let file_header = row()
            .w_full()
            .min_w(0.0)
            .px(12.0)
            .py(6.0)
            .gap(8.0)
            .items_center()
            .fill(theme.sunken)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
            .child(file_jump_btn)
            .children((entry.hunk_count > 1).then(|| {
                row()
                    .shrink_by(0.0)
                    .items_center()
                    .gap(5.0)
                    .child(
                        action_chip_tx(
                            format!("bottom-dock-review-file-discard-{idx}"),
                            tr("bottom_dock.file_revert"),
                            Tone::Danger,
                            false,
                            false,
                            theme,
                            wk.on_tx(move |s, k, tx| {
                                crate::workbench_host::inline_review_decide_file_unified(
                                    s, k, dec_doc, false, tx,
                                );
                            }),
                        )
                        .h(22.0)
                        .preserve_focus_on_press(true),
                    )
                    .child(
                        action_chip_tx(
                            format!("bottom-dock-review-file-keep-{idx}"),
                            tr("bottom_dock.file_keep"),
                            Tone::Subtle,
                            true,
                            false,
                            theme,
                            wk.on_tx(move |s, k, tx| {
                                crate::workbench_host::inline_review_decide_file_unified(
                                    s, k, dec_doc, true, tx,
                                );
                            }),
                        )
                        .h(22.0)
                        .preserve_focus_on_press(true),
                    )
            }));
        content = content.child(file_header);

        if let Some(doc_id) = entry.document
            && let Some(doc) = state.workspace.document(doc_id)
        {
            let hunks = state.app.inline_review.snapshots_for_doc(doc_id, doc);
            let active_hunk = state.app.inline_review.active_hunk_id();
            for hunk in hunks {
                content = content.child(render_hunk_row(
                    &hunk,
                    active_hunk == Some(hunk.id),
                    compact,
                    wk,
                    theme,
                    &kit,
                ));
            }
        }
    }

    if !file_proposals.is_empty() {
        content = content.child(
            row()
                .w_full()
                .px(14.0)
                .py(6.0)
                .fill(theme.sunken)
                .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
                .child(
                    text(tr("review.changes_struct_section"))
                        .font(theme.caption_strong)
                        .color(theme.muted),
                ),
        );
        for item in file_proposals {
            let pid = item.proposal_id;
            let kind_label = match item.kind {
                "create" => tr("review.file_op_create"),
                "rename" => tr("review.file_op_rename"),
                "export" => tr("review.file_op_export"),
                other => other.to_owned(),
            };
            content = content.child(
                row()
                    .key(format!("bottom-dock-proposal-{pid}"))
                    .w_full()
                    .min_w(0.0)
                    .px(16.0)
                    .py(7.0)
                    .gap(10.0)
                    .items_center()
                    .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.45))
                    .child(
                        Badge::new(kind_label)
                            .variant(BadgeVariant::Subtle)
                            .build(&kit),
                    )
                    .child(
                        text(item.summary)
                            .font(theme.ui)
                            .color(theme.ink)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(
                        text(item.client)
                            .font(theme.caption)
                            .color(theme.muted)
                            .single_line()
                            .shrink_by(0.0),
                    )
                    .child(
                        action_chip_tx(
                            format!("bottom-dock-proposal-reject-{pid}"),
                            tr("review.reject_file_op"),
                            Tone::Danger,
                            false,
                            false,
                            theme,
                            wk.on_tx(move |s, k, tx| {
                                tx.instant();
                                let _ =
                                    crate::workbench_host::inline_review_decide_proposal_and_advance(
                                        s, k, pid, false, tx,
                                    );
                            }),
                        )
                        .h(22.0)
                        .preserve_focus_on_press(true),
                    )
                    .child(
                        action_chip_tx(
                            format!("bottom-dock-proposal-accept-{pid}"),
                            tr("review.allow_file_op"),
                            Tone::Primary,
                            true,
                            false,
                            theme,
                            wk.on_tx(move |s, k, tx| {
                                tx.instant();
                                let _ =
                                    crate::workbench_host::inline_review_decide_proposal_and_advance(
                                        s, k, pid, true, tx,
                                    );
                            }),
                        )
                        .h(22.0)
                        .preserve_focus_on_press(true),
                    ),
            );
        }
    }

    col()
        .key(BOTTOM_DOCK_REVIEW_SCROLL_KEY)
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content)
        .scroll_bar(&kit)
}

fn render_hunk_row(
    hunk: &InlineHunkSnapshot,
    is_active: bool,
    compact: bool,
    wk: &WinKey,
    theme: WorkbenchTheme,
    kit: &rune_kit::Kit,
) -> El {
    let hid = hunk.id;
    let doc_id = hunk.document;
    let jump_path = hunk.path.clone();
    let jump_range = hunk.range.clone();
    let before_snip = single_line_snippet(&hunk.before_text, 72);
    let after_snip = single_line_snippet(&hunk.after_text, 72);

    let mut diff_preview = col().grow(1.0).min_w(0.0).gap(3.0);
    if !before_snip.is_empty() {
        let before_len = before_snip.len();
        let before_label = tr("bottom_dock.hunk_before");
        diff_preview = diff_preview.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(6.0)
                .help(before_label)
                .child(
                    text("−")
                        .font(theme.mono_xs.features(TNUM))
                        .color(theme.error)
                        .shrink_by(0.0),
                )
                .child(
                    text(before_snip)
                        .font(theme.detail)
                        .color(theme.muted)
                        .strikes(vec![(0, before_len, Some(theme.error.alpha(0.65)))])
                        .truncate()
                        .min_w(0.0)
                        .grow(1.0),
                ),
        );
    }
    if !after_snip.is_empty() {
        let after_label = tr("bottom_dock.hunk_after");
        diff_preview = diff_preview.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(6.0)
                .help(after_label)
                .child(
                    text("+")
                        .font(theme.mono_xs.features(TNUM))
                        .color(theme.saved)
                        .shrink_by(0.0),
                )
                .child(
                    text(after_snip)
                        .font(theme.detail)
                        .color(theme.ink)
                        .truncate()
                        .min_w(0.0)
                        .grow(1.0),
                ),
        );
    }

    let jump_btn = row()
        .key(format!("bottom-dock-hunk-jump-{hid}"))
        .role("button")
        .label(format!("{}: #{}", hunk.path.file_name(), hid))
        .focusable(true)
        .preserve_focus_on_press(true)
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .min_w(0.0)
        .py(4.0)
        .px(6.0)
        .gap(10.0)
        .items_center()
        .radius(5.0)
        .hover(theme.hover)
        .on_press(wk.on_tx(move |s, k, tx| {
            crate::workbench_host::inline_review_jump_to_file(
                s,
                k,
                jump_path.clone(),
                Some(doc_id),
                ReviewNavTarget::Hunk(hid),
                jump_range.clone(),
                tx,
            );
        }))
        .child(diff_preview)
        .children((!compact).then(|| {
            Badge::new(hunk.client.clone())
                .variant(BadgeVariant::Subtle)
                .build(kit)
        }));

    row()
        .key(format!("bottom-dock-hunk-{hid}"))
        .w_full()
        .min_w(0.0)
        .px(16.0)
        .py(5.0)
        .gap(8.0)
        .items_center()
        .fill(if is_active {
            theme.accent.alpha(if theme.dark { 0.10 } else { 0.06 })
        } else {
            Color::TRANSPARENT
        })
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.45))
        .child(
            el().w(3.0)
                .h(22.0)
                .radius(1.5)
                .fill(if is_active {
                    theme.accent
                } else {
                    theme.rule.alpha(0.6)
                })
                .shrink_by(0.0)
                .a11y_hidden(),
        )
        .child(jump_btn)
        .child(spacer().w(0.0).grow(0.0))
        .child(
            row()
                .shrink_by(0.0)
                .items_center()
                .gap(4.0)
                .child(
                    action_chip_tx(
                        format!("bottom-dock-hunk-revert-{hid}"),
                        tr("review.inline_undo"),
                        Tone::Danger,
                        false,
                        false,
                        theme,
                        wk.on_tx(move |s, k, tx| {
                            let _ = crate::workbench_host::inline_review_revert_hunks_and_advance(
                                s,
                                k,
                                &[hid],
                                tx,
                            );
                        }),
                    )
                    .h(22.0)
                    .preserve_focus_on_press(true),
                )
                .child(
                    action_chip_tx(
                        format!("bottom-dock-hunk-keep-{hid}"),
                        tr("review.inline_keep"),
                        Tone::Subtle,
                        true,
                        false,
                        theme,
                        wk.on_tx(move |s, k, tx| {
                            let _ = crate::workbench_host::inline_review_keep_hunks_and_advance(
                                s,
                                k,
                                &[hid],
                                tx,
                            );
                        }),
                    )
                    .h(22.0)
                    .preserve_focus_on_press(true),
                ),
        )
}

fn split_rel_path(rel: &str) -> (Option<&str>, &str) {
    match rel.rsplit_once('/') {
        Some((dir, name)) if !dir.is_empty() => (Some(dir), name),
        _ => (None, rel),
    }
}

fn single_line_snippet(raw: &str, max_chars: usize) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let truncated: String = collapsed.chars().take(max_chars).collect();
        format!("{truncated}…")
    }
}
