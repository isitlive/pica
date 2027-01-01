//! Spacious, full-width Agent Review panel rendered inside the unified bottom
//! workbench dock (#730).
//!
//! Displays exactly two clear categories when pending items exist:
//! 1. Modified files & inline text hunks (`采纳 / 放弃`, `采纳此文件 / 放弃此文件`)
//! 2. Pending file operations (`Create` / `Rename` / `Export` -> `允许 / 拒绝`)

use rune::{Color, Cursor, El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{Badge, BadgeVariant, ScrollBar as _, glyphs};

use crate::agent_inline_review::{
    InlineHunkSnapshot, ReviewNavTarget, StagedFileProposalDetail, staged_file_proposals,
};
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
                crate::status_chrome::agent_access_hint(&state.applied_settings(wk.as_str()).agent),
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
        let active_proposal = state.app.inline_review.active_proposal_id();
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
            let nav_target = ReviewNavTarget::ProposalFile(pid);
            let is_active = active_proposal == Some(pid);
            let preview_open = state.app.inline_review.is_compare_expanded(nav_target);
            let source_mode = state.app.inline_review.is_source_mode(nav_target);
            let kind_label = match item.kind {
                "create" => tr("review.file_op_create"),
                "rename" => tr("review.file_op_rename"),
                "export" => tr("review.file_op_export"),
                other => other.to_owned(),
            };

            let mut detail_badges = row().shrink_by(0.0).items_center().gap(6.0);
            match &item.detail {
                StagedFileProposalDetail::Create {
                    line_count,
                    byte_len,
                    ..
                } => {
                    let size_label = format_compact_bytes(*byte_len);
                    detail_badges = detail_badges.child(
                        text(tr_fmt!(
                            "review.file_op_create_meta",
                            lines => line_count,
                            size => size_label
                        ))
                        .font(theme.caption.features(TNUM))
                        .color(theme.muted)
                        .single_line(),
                    );
                }
                StagedFileProposalDetail::Rename { updated_ref_files }
                    if *updated_ref_files > 0 =>
                {
                    detail_badges = detail_badges.child(
                        Badge::new(tr_fmt!(
                            "review.file_op_rename_refs",
                            count => updated_ref_files
                        ))
                        .variant(BadgeVariant::Subtle)
                        .build(&kit),
                    );
                }
                StagedFileProposalDetail::Rename { .. } => {}
                StagedFileProposalDetail::Export {
                    format,
                    dark_theme,
                    overwrite,
                } => {
                    let theme_word = tr(if *dark_theme {
                        "review.theme_dark"
                    } else {
                        "review.theme_light"
                    });
                    detail_badges = detail_badges.child(
                        Badge::new(format!("{format} · {theme_word}"))
                            .variant(BadgeVariant::Subtle)
                            .build(&kit),
                    );
                    if *overwrite {
                        detail_badges = detail_badges.child(
                            Badge::new(tr("review.file_op_export_overwrite"))
                                .variant(BadgeVariant::Warning)
                                .build(&kit),
                        );
                    }
                }
            }

            let title_summary = row()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(
                    Badge::new(kind_label)
                        .variant(BadgeVariant::Subtle)
                        .build(&kit),
                )
                .child(
                    text(item.summary.clone())
                        .font(theme.ui)
                        .color(theme.ink)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(detail_badges);

            let lead_el = if let Some(jump_path) = item.jump_path.clone() {
                let jump_doc = state.workspace.find_open(&jump_path);
                button_base(
                    format!("bottom-dock-proposal-jump-{pid}"),
                    item.summary.clone(),
                    theme,
                )
                .help(tr("bottom_dock.open_in_editor"))
                .preserve_focus_on_press(true)
                .grow(1.0)
                .min_w(0.0)
                .py(2.0)
                .px(4.0)
                .radius(5.0)
                .items_center()
                .on_press(wk.on_tx(move |s, k, tx| {
                    crate::workbench_host::inline_review_jump_to_file(
                        s,
                        k,
                        jump_path.clone(),
                        jump_doc,
                        nav_target,
                        pica_buffer::BufferOffset::ZERO..pica_buffer::BufferOffset::ZERO,
                        tx,
                    );
                }))
                .child(title_summary)
            } else {
                title_summary
            };

            let preview_btn =
                matches!(item.detail, StagedFileProposalDetail::Create { .. }).then(|| {
                    action_chip_tx(
                        format!("bottom-dock-proposal-preview-{pid}"),
                        tr(if preview_open {
                            "review.hide_preview"
                        } else {
                            "review.preview_content"
                        }),
                        Tone::Subtle,
                        preview_open,
                        false,
                        theme,
                        move |s: &mut WorkbenchState, tx| {
                            tx.instant();
                            crate::workbench_host::inline_review_toggle_compare_expanded(
                                s, nav_target,
                            );
                        },
                    )
                    .h(22.0)
                    .preserve_focus_on_press(true)
                });

            let header_row = row()
                .w_full()
                .min_w(0.0)
                .px(16.0)
                .py(7.0)
                .gap(8.0)
                .items_center()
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
                .child(lead_el)
                .children((!compact).then(|| {
                    text(item.client)
                        .font(theme.caption)
                        .color(theme.muted)
                        .single_line()
                        .shrink_by(0.0)
                }))
                .children(preview_btn)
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
                        Tone::Subtle,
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
                );

            let mut proposal_card = col()
                .key(format!("bottom-dock-proposal-{pid}"))
                .w_full()
                .min_w(0.0)
                .fill(if is_active {
                    theme.accent.alpha(if theme.dark { 0.10 } else { 0.06 })
                } else {
                    Color::TRANSPARENT
                })
                .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.45))
                .child(header_row);

            if preview_open
                && let StagedFileProposalDetail::Create { content: body, .. } = &item.detail
            {
                let preview_w = (stage_w - 64.0).max(200.0);
                let preview_body = if body.trim().is_empty() {
                    text(tr("review.file_op_empty_content"))
                        .font(theme.caption)
                        .color(theme.muted)
                } else if source_mode {
                    render_create_source_preview(body, theme)
                } else {
                    let sheet = crate::layout_engine::DocumentStyleSheet::default_for_theme(theme);
                    let env = crate::view::blocks::revision::VisualDiffEnv {
                        host: state,
                        sheet: &sheet,
                        theme,
                        scale: 1.0,
                        avail_width: preview_w,
                        key_prefix: "proposal-create-",
                    };
                    crate::view::blocks::revision::clean(
                        &env,
                        &format!("proposal-create-preview-{pid}"),
                        body,
                    )
                    .unwrap_or_else(|| render_create_source_preview(body, theme))
                };
                proposal_card = proposal_card.child(
                    col()
                        .key(format!("bottom-dock-proposal-preview-card-{pid}"))
                        .w_full()
                        .min_w(0.0)
                        .pl(27.0)
                        .pr(16.0)
                        .pb(10.0)
                        .child(
                            col()
                                .w_full()
                                .min_w(0.0)
                                .px(12.0)
                                .py(8.0)
                                .gap(6.0)
                                .radius(8.0)
                                .fill(theme.sunken)
                                .border(1.0, theme.rule.alpha(0.65))
                                .child(
                                    row()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap(8.0)
                                        .child(
                                            text(tr("review.preview_content"))
                                                .font(theme.micro)
                                                .color(theme.muted),
                                        )
                                        .child(
                                            action_chip_tx(
                                                format!("bottom-dock-proposal-source-{pid}"),
                                                tr(if source_mode {
                                                    "review.view_rendered"
                                                } else {
                                                    "review.view_source"
                                                }),
                                                Tone::Subtle,
                                                source_mode,
                                                false,
                                                theme,
                                                move |s: &mut WorkbenchState, tx| {
                                                    tx.instant();
                                                    crate::workbench_host::inline_review_toggle_source_mode(
                                                        s,
                                                        nav_target,
                                                    );
                                                },
                                            )
                                            .h(20.0)
                                            .preserve_focus_on_press(true),
                                        ),
                                )
                                .child(preview_body),
                        ),
                );
            }

            content = content.child(proposal_card);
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

fn format_compact_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

fn render_create_source_preview(body: &str, theme: WorkbenchTheme) -> El {
    const MAX_PREVIEW_LINES: usize = 40;
    let lines: Vec<&str> = body.lines().collect();
    let shown = lines.len().min(MAX_PREVIEW_LINES);
    let mut stack = col().w_full().min_w(0.0).gap(2.0);
    for (idx, line) in lines.iter().take(shown).enumerate() {
        stack = stack.child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(
                    text(format!("{:>3}", idx + 1))
                        .font(theme.mono_xs.features(TNUM))
                        .color(theme.muted)
                        .shrink_by(0.0),
                )
                .child(
                    text(if line.is_empty() { " " } else { *line })
                        .w_full()
                        .min_w(0.0)
                        .font(theme.source)
                        .color(theme.ink)
                        .wrap_anywhere(),
                ),
        );
    }
    if lines.len() > MAX_PREVIEW_LINES {
        stack = stack.child(
            text(tr_fmt!(
                "review.preview_truncated_lines",
                count => lines.len() - MAX_PREVIEW_LINES
            ))
            .font(theme.micro)
            .color(theme.muted)
            .pt(2.0),
        );
    }
    stack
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
