use std::borrow::Cow;
use std::rc::Rc;

use rune::{El, Key, ScrollSpec, Tx, col, el, row, text};
#[cfg(test)]
use rune_kit::SegmentedControl;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Loader, ScrollBar as _};

use crate::i18n::tr;
#[cfg(test)]
use crate::i18n::tr_fmt;
#[cfg(test)]
use crate::theme::TNUM;
use crate::theme::WorkbenchTheme;
use crate::workbench_editorial::editorial_empty_state;

use super::state::ProblemsState;
#[cfg(test)]
use super::types::ProblemFilter;
use super::types::{DisplayRowKind, ProblemsCommand, WorkspaceFixNotice};
use super::view_rows::render_display_row;
use super::{PROBLEMS_LIST_KEY, PROBLEMS_PAGE_KEY, PROBLEMS_SCROLL_KEY};

/// Builds the Rune-native Workspace Problems main-pane page.
#[cfg(test)]
pub(crate) fn view<S: 'static>(
    state: &S,
    theme: WorkbenchTheme,
    width: f32,
    get: impl Fn(&S) -> &ProblemsState + Clone + 'static,
    on_command: impl Fn(&mut S, ProblemsCommand, &mut Tx) + Clone + 'static,
    close_button: Option<El>,
) -> El {
    let kit = Rc::new(theme.kit());
    let panel = get(state);
    let compact = width < 640.;
    let narrow = width < 360.;
    let counts = panel.counts();
    let scanning = panel.is_scanning();
    let visible_count = panel
        .display_rows
        .iter()
        .filter(|r| matches!(r.kind, DisplayRowKind::Diagnostic { .. }))
        .count();
    let count_color = if counts.errors > 0 {
        theme.error
    } else if counts.total > 0 {
        theme.warning
    } else {
        theme.muted
    };

    let (scan_cmd, cancel_cmd, fix_all_cmd, filter_cmd) = (
        on_command.clone(),
        on_command.clone(),
        on_command.clone(),
        on_command.clone(),
    );

    let mut scan_btn = Button::new(tr(if narrow {
        "problems.scan_short"
    } else {
        "problems.scan"
    }))
    .variant(if scanning {
        ButtonVariant::Loading
    } else {
        ButtonVariant::Neutral
    })
    .control_size(ControlSize::Small)
    .disabled(scanning)
    .on_press(move |s: &mut S, tx: &mut Tx| scan_cmd(s, ProblemsCommand::ScanWorkspace, tx));
    if scanning {
        scan_btn = scan_btn.leading(Loader::new().size(12.0).color(theme.accent).build(&kit));
    }

    let mut actions_bar = row()
        .key("problems-actions")
        .flex_wrap()
        .items_center()
        .gap(if compact { 4. } else { 8. });
    if !scanning || !compact {
        actions_bar = actions_bar.child(scan_btn.build(&kit).key("workspace-scan"));
    }
    if scanning {
        actions_bar = actions_bar.child(
            Button::new(tr(if narrow {
                "documents.cancel"
            } else {
                "problems.cancel_scan"
            }))
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S, tx: &mut Tx| cancel_cmd(s, ProblemsCommand::CancelScan, tx))
            .build(&kit)
            .key("workspace-cancel-scan")
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT),
        );
    }
    actions_bar = actions_bar.child(
        Button::new(tr("problems.fix_safe_all"))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .disabled(scanning || counts.fixable_files == 0)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                fix_all_cmd(s, ProblemsCommand::ApplyAllSafeFixes, tx)
            })
            .build(&kit)
            .key("workspace-fix-all"),
    );

    let filter_labels = [
        tr("problems.filter_all"),
        tr("problems.filter_errors"),
        tr("problems.filter_fixable"),
    ];
    let mut filter_control = SegmentedControl::new(&filter_labels, Some(panel.filter().index()))
        .label(tr("problems.workspace_title"));
    if !narrow {
        filter_control = filter_control
            .trailing(
                0,
                text(counts.total.to_string())
                    .font(theme.mono_xs.features(TNUM))
                    .color(theme.muted)
                    .a11y_hidden(),
            )
            .trailing(
                1,
                text(counts.errors.to_string())
                    .font(theme.mono_xs.features(TNUM))
                    .color(if counts.errors > 0 {
                        theme.error
                    } else {
                        theme.muted
                    })
                    .a11y_hidden(),
            )
            .trailing(
                2,
                text(counts.fixable.to_string())
                    .font(theme.mono_xs.features(TNUM))
                    .color(if counts.fixable > 0 {
                        theme.accent
                    } else {
                        theme.muted
                    })
                    .a11y_hidden(),
            );
    }
    let filter_control = filter_control
        .fit()
        .on_pick(move |s: &mut S, idx, tx| {
            filter_cmd(
                s,
                ProblemsCommand::SetFilter(ProblemFilter::from_index(idx)),
                tx,
            )
        })
        .build(&kit)
        .key("problems-filter");

    let title_group = row()
        .min_w(0.)
        .shrink()
        .gap(8.)
        .items_center()
        .child(
            text(tr("problems.workspace_title"))
                .font(theme.ui_strong)
                .color(theme.ink)
                .min_w(0.)
                .shrink()
                .truncate(),
        )
        .child(
            text(visible_count.to_string())
                .key("problems-visible-count")
                .font(theme.mono_xs.features(TNUM))
                .color(count_color),
        );

    let header = if compact {
        let mut top_row = row()
            .w_full()
            .min_w(0.)
            .items_center()
            .justify_between()
            .gap(6.)
            .child(title_group);
        if let Some(close) = close_button {
            top_row = top_row.child(close);
        }
        col()
            .key("problems-header")
            .w_full()
            .min_w(0.)
            .px(10.)
            .py(5.)
            .gap(4.)
            .fill(theme.paper)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
            .child(top_row)
            .child(actions_bar.w_full().min_w(0.))
    } else {
        let mut right_group = row()
            .items_center()
            .gap(8.)
            .shrink_by(0.)
            .child(actions_bar);
        if let Some(close) = close_button {
            right_group = right_group.child(close);
        }
        row()
            .key("problems-header")
            .w_full()
            .min_w(0.)
            .px(10.)
            .py(6.)
            .gap(8.)
            .items_center()
            .justify_between()
            .fill(theme.paper)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
            .child(title_group)
            .child(right_group)
    };

    let mut sub_bar = row()
        .key("problems-filter-bar")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(if compact { 4. } else { 10. })
        .px(10.)
        .py(4.)
        .fill(theme.canvas)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
        .child(filter_control);
    if let Some(report) = panel.workspace_report() {
        let summary = tr_fmt!("problems.scan_summary", files => report.files.len(), problems => report.problem_count(), skipped => report.skipped.len());
        sub_bar = sub_bar.child(
            text(summary)
                .key("problems-scan-summary")
                .font(theme.detail.features(TNUM))
                .color(theme.muted)
                .truncate()
                .min_w(0.0)
                .shrink(),
        );
    }

    let keyboard = get.clone();
    let page = col()
        .key(PROBLEMS_PAGE_KEY)
        .role("document")
        .label(tr("problems.workspace_title"))
        .focusable(true)
        .on_key(move |s: &mut S, event, tx| {
            if event.mods.ctrl || event.mods.cmd || event.mods.alt || event.mods.logo {
                return false;
            }
            move_to_diagnostic(keyboard(s), &event.key, tx)
        })
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(theme.paper)
        .child(header)
        .child(sub_bar);

    append_body_and_notice(page, state, theme, width, &kit, get, on_command)
}

/// Builds the header-free Workspace Problems list body for the unified bottom
/// workbench dock (whose single header already hosts tabs, filters, and scan/fix actions).
pub(crate) fn view_body<S: 'static>(
    state: &S,
    theme: WorkbenchTheme,
    width: f32,
    get: impl Fn(&S) -> &ProblemsState + Clone + 'static,
    on_command: impl Fn(&mut S, ProblemsCommand, &mut Tx) + Clone + 'static,
) -> El {
    let kit = Rc::new(theme.kit());
    let keyboard = get.clone();
    let page = col()
        .key(PROBLEMS_PAGE_KEY)
        .role("document")
        .label(tr("problems.workspace_title"))
        .focusable(true)
        .on_key(move |s: &mut S, event, tx| {
            if event.mods.ctrl || event.mods.cmd || event.mods.alt || event.mods.logo {
                return false;
            }
            move_to_diagnostic(keyboard(s), &event.key, tx)
        })
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(theme.paper);

    append_body_and_notice(page, state, theme, width, &kit, get, on_command)
}

fn append_body_and_notice<S: 'static>(
    mut page: El,
    state: &S,
    theme: WorkbenchTheme,
    width: f32,
    kit: &Rc<Kit>,
    get: impl Fn(&S) -> &ProblemsState + Clone + 'static,
    on_command: impl Fn(&mut S, ProblemsCommand, &mut Tx) + Clone + 'static,
) -> El {
    let panel = get(state);
    let compact = width < 640.;
    let counts = panel.counts();
    let scanning = panel.is_scanning();

    if let Some(notice) = panel.last_fix_notice() {
        page = page.child(render_fix_notice(notice, theme, kit, on_command.clone()));
    }

    let body = if panel.workspace_report().is_none() {
        render_empty_state(
            "problems-scanning-empty",
            tr("problems.scanning"),
            tr("problems.scanning_description"),
            scanning,
            theme,
            kit,
        )
    } else if panel.display_rows.is_empty() {
        let none = counts.total == 0;
        render_empty_state(
            "problems-no-rows",
            tr(if none {
                "problems.workspace_none"
            } else {
                "problems.no_filter_results"
            }),
            tr(if none {
                "problems.workspace_none_description"
            } else {
                "problems.no_filter_results_description"
            }),
            false,
            theme,
            kit,
        )
    } else {
        let row_count = panel.display_rows.len();
        let rows_version = panel.rows_version;
        let sticky_headers: Vec<usize> = panel
            .display_rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| matches!(r.kind, DisplayRowKind::FileHeader { .. }).then_some(i))
            .collect();
        let (key_get, build_get, build_kit, build_cmd) =
            (get.clone(), get, Rc::clone(kit), on_command);
        let list = col()
            .key(PROBLEMS_LIST_KEY)
            .role("list")
            .w_full()
            .virtual_rows(
                row_count,
                40.0,
                move |s: &S, idx| {
                    key_get(s)
                        .display_rows
                        .get(idx)
                        .map_or(Cow::Borrowed(""), |r| Cow::Borrowed(r.key.as_str()))
                },
                move |s: &S, idx| {
                    let st = build_get(s);
                    st.display_rows.get(idx).map_or_else(el, |r| {
                        render_display_row(
                            r,
                            st.is_scanning(),
                            compact,
                            theme,
                            &build_kit,
                            build_cmd.clone(),
                        )
                    })
                },
            )
            .virtual_rows_version(rows_version)
            .virtual_sticky_headers(sticky_headers);

        col()
            .key(PROBLEMS_SCROLL_KEY)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list)
            .scroll_bar(kit)
    };

    page.child(body)
}

fn render_fix_notice<S: 'static>(
    notice: &WorkspaceFixNotice,
    theme: WorkbenchTheme,
    kit: &Kit,
    on_command: impl Fn(&mut S, ProblemsCommand, &mut Tx) + Clone + 'static,
) -> El {
    let failed = notice.failed > 0;
    let tone = if failed { theme.error } else { theme.saved };
    let bg = if failed {
        theme.callout_colors(crate::theme::CalloutFamily::Danger).1
    } else {
        theme.sunken
    };
    let mut box_el = col()
        .key("problems-fix-notice")
        .w_full()
        .min_w(0.)
        .max_h(64.)
        .scroll(ScrollSpec::default())
        .px(14.0)
        .py(6.0)
        .gap(4.0)
        .fill(bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(
                    text(notice.summary_text())
                        .font(theme.ui)
                        .color(tone)
                        .min_w(0.)
                        .shrink()
                        .wrap_anywhere(),
                )
                .child(
                    Button::new(tr("components.close"))
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            on_command(s, ProblemsCommand::DismissFixNotice, tx)
                        })
                        .build(kit)
                        .key("problems-dismiss-fix-notice"),
                ),
        );
    for (idx, (path, error)) in notice.failures.iter().enumerate() {
        box_el = box_el.child(
            text(format!("{}: {error}", path.as_str()))
                .key(format!("problems-fix-failure-{idx}"))
                .font(theme.detail)
                .color(theme.error)
                .wrap_anywhere(),
        );
    }
    box_el.scroll_bar(kit)
}

fn render_empty_state(
    key: &'static str,
    title: String,
    description: String,
    loading: bool,
    theme: WorkbenchTheme,
    kit: &Kit,
) -> El {
    let mut box_el = col()
        .key("problems-empty-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .items_start()
        .scroll(ScrollSpec::default());
    if loading {
        box_el = box_el.child(
            row()
                .pt(24.0)
                .gap(8.0)
                .items_center()
                .child(Loader::new().size(16.0).color(theme.accent).build(kit)),
        );
    }
    box_el
        .child(editorial_empty_state(key, title, description, theme))
        .scroll_bar(kit)
}

/// Focus the jump target, including a virtual row not mounted at the moment.
fn move_to_diagnostic(panel: &ProblemsState, key: &Key, tx: &mut Tx) -> bool {
    if !matches!(key, Key::Home | Key::End | Key::Down | Key::Up) {
        return false;
    }
    let rows = &panel.display_rows;
    let current = tx
        .focused()
        .and_then(|k| k.strip_prefix("problem-jump-"))
        .and_then(|k| k.split_once('-'))
        .and_then(|(f, i)| Some((f.parse::<usize>().ok()?, i.parse::<usize>().ok()?)));
    let mut diagnostics = rows.iter().filter_map(|row| match row.kind {
        DisplayRowKind::Diagnostic {
            file_index,
            diagnostic_index,
            ..
        } => Some(((file_index, diagnostic_index), row.key.as_str())),
        _ => None,
    });
    let next = match key {
        Key::Up => diagnostics.rfind(|&(id, _)| current.is_none_or(|active| id < active)),
        Key::Down => diagnostics.find(|&(id, _)| current.is_none_or(|active| id > active)),
        Key::Home => diagnostics.next(),
        Key::End => diagnostics.next_back(),
        _ => None,
    };
    let Some(((file, index), row)) = next else {
        return false;
    };
    tx.scroll_center_in(PROBLEMS_SCROLL_KEY, row);
    tx.focus_when_shown(format!("problem-jump-{file}-{index}"), true);
    true
}
