//! Published Artifacts (`#425`) stage rendered inside the unified `LocalHistory` modal.

use std::rc::Rc;

use pica_workbench::review_engine::ArtifactSummary;
use rune::{El, ScrollSpec, Tx, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Loader, ScrollBar as _, SegmentedControl};

use super::artifacts::{
    ARTIFACT_DIFF_KEY, ARTIFACT_LIST_KEY, ARTIFACT_PAGE_KEY, ArtifactCommand,
    ArtifactDiffCompareTarget, ArtifactHistoryHost,
};
use crate::diff_ui::{diff_mode_toggle, diff_stat_badges, virtual_diff_view};
use crate::i18n::{SIMPLIFIED_CHINESE, current_locale, tr, tr_fmt};
use crate::theme::{TNUM, WorkbenchTheme};
use crate::ui_kit::{button_base, empty_state};
use crate::workbench_editorial::editorial_status_dot;

fn drift_status(summary: &ArtifactSummary, theme: WorkbenchTheme) -> El {
    let (label, color) = if !summary.live_file_exists {
        (tr("artifacts.drift_missing"), theme.error)
    } else if summary.live_differs_from_latest {
        (tr("artifacts.drift_modified"), theme.warning)
    } else {
        (tr("artifacts.drift_synced"), theme.saved)
    };
    row()
        .items_center()
        .gap(5.0)
        .child(editorial_status_dot(color))
        .child(
            text(label)
                .font(theme.caption)
                .color(theme.muted)
                .truncate()
                .min_w(0.0)
                .shrink(),
        )
}

fn small_btn<S: 'static>(
    label: impl Into<String>,
    variant: ButtonVariant,
    key: impl Into<String>,
    kit: &Kit,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Small)
        .on_press(on_press)
        .build(kit)
        .key(key.into())
}

fn wrap_label() -> &'static str {
    if current_locale() == SIMPLIFIED_CHINESE {
        "自动换行"
    } else {
        "Wrap"
    }
}

/// Renders the Published Artifacts rail + diff detail pane inside the `LocalHistory` modal.
pub(super) fn published_artifacts_stage<S: 'static>(
    panel: &ArtifactHistoryHost,
    narrow: bool,
    theme: WorkbenchTheme,
    get: impl Fn(&S) -> &ArtifactHistoryHost + Clone + 'static,
    on_command: impl Fn(&mut S, ArtifactCommand, &mut Tx) + Clone + 'static,
) -> El {
    let kit = Rc::new(theme.kit());
    let mut stage = col()
        .key(ARTIFACT_PAGE_KEY)
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0);

    if let Some(error) = panel.error.as_deref() {
        let (_, err_bg) = theme.callout_colors(crate::theme::CalloutFamily::Danger);
        stage = stage.child(
            row()
                .key("artifact-error")
                .w_full()
                .min_w(0.0)
                .px(16.0)
                .py(8.0)
                .fill(err_bg)
                .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule)
                .child(
                    text(error.to_owned())
                        .font(theme.detail)
                        .color(theme.error)
                        .wrap_anywhere(),
                ),
        );
    }

    if panel.is_loading() && panel.summaries.is_empty() {
        return stage.child(
            row()
                .key("artifact-loading")
                .w_full()
                .grow(1.0)
                .center()
                .gap(8.0)
                .child(Loader::new().size(14.0).color(theme.accent).build(&kit))
                .child(
                    text(tr("artifacts.loading"))
                        .font(theme.ui)
                        .color(theme.muted),
                ),
        );
    }

    if panel.summaries.is_empty() {
        return stage.child(col().w_full().grow(1.0).min_h(0.0).center().px(20.0).child(
            empty_state(
                "artifact-empty",
                tr("artifacts.title"),
                Some(tr("artifacts.empty")),
                theme,
            ),
        ));
    }

    let list_col = render_list(panel, narrow, theme, &kit, on_command.clone());
    let detail_col = render_detail(panel, theme, &kit, get, on_command);
    stage.child(
        row()
            .key("artifact-body")
            .w_full()
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .child(list_col)
            .child(detail_col),
    )
}

fn render_list<S: 'static>(
    panel: &ArtifactHistoryHost,
    narrow: bool,
    theme: WorkbenchTheme,
    kit: &Kit,
    on_command: impl Fn(&mut S, ArtifactCommand, &mut Tx) + Clone + 'static,
) -> El {
    let mut list = col()
        .key(ARTIFACT_LIST_KEY)
        .w(if narrow { 176.0 } else { 228.0 })
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .pl(8.0)
        .pr(10.0)
        .py(8.0)
        .gap(6.0)
        .fill(theme.sunken.alpha(0.56))
        .border_sides([0.0, 1.0, 0.0, 0.0], theme.rule)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for summary in &panel.summaries {
        let active = panel.selected_id.as_deref() == Some(summary.id.as_str());
        let id_select = summary.id.clone();
        let cmd = on_command.clone();
        let body = col()
            .w_full()
            .min_w(0.0)
            .gap(3.0)
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(6.0)
                    .child(
                        text(summary.title.clone())
                            .font(theme.ui_strong)
                            .color(theme.ink)
                            .truncate()
                            .min_w(0.0)
                            .shrink(),
                    )
                    .child(
                        text(format!("v{}", summary.latest_version))
                            .font(theme.mono_xs.features(TNUM))
                            .color(if active { theme.accent } else { theme.muted })
                            .shrink_by(0.0),
                    ),
            )
            .child(
                text(summary.path.clone())
                    .font(theme.caption)
                    .color(theme.muted)
                    .wrap_anywhere(),
            )
            .child(drift_status(summary, theme));
        let mut btn = button_base(
            format!("artifact-item-{}", summary.id),
            summary.title.clone(),
            theme,
        )
        .w_full()
        .px(9.0)
        .py(7.0)
        .radius(6.0)
        .fill(if active {
            theme.accent.alpha(if theme.dark { 0.16 } else { 0.11 })
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(if active {
            theme.accent.alpha(if theme.dark { 0.20 } else { 0.14 })
        } else {
            theme.hover
        })
        .on_press(move |s: &mut S, tx: &mut Tx| {
            cmd(s, ArtifactCommand::SelectArtifact(id_select.clone()), tx);
        })
        .child(body.a11y_hidden());
        if active {
            btn = btn.border_sides([0.0, 0.0, 0.0, 2.0], theme.accent);
        }
        list = list.child(btn);
    }
    list.scroll_bar(kit)
}

fn render_detail<S: 'static>(
    panel: &ArtifactHistoryHost,
    theme: WorkbenchTheme,
    kit: &Rc<Kit>,
    get: impl Fn(&S) -> &ArtifactHistoryHost + Clone + 'static,
    on_command: impl Fn(&mut S, ArtifactCommand, &mut Tx) + Clone + 'static,
) -> El {
    let Some(history) = &panel.history else {
        return col().grow(1.0).min_w(0.0).min_h(0.0);
    };
    let selected_ver = panel.selected_version.unwrap_or(history.record.version);
    let (cmp_cmd, mode_cmd, wrap_cmd, restore_cmd) = (
        on_command.clone(),
        on_command.clone(),
        on_command.clone(),
        on_command.clone(),
    );
    let cmp_labels = [
        tr("artifacts.compare_previous"),
        tr("artifacts.compare_live"),
    ];
    let cmp_idx = usize::from(panel.compare_target == ArtifactDiffCompareTarget::LiveFile);

    let mut rev_chips = row()
        .key("artifact-revision-strip")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(6.0)
        .child(
            text(tr("artifacts.revisions"))
                .font(theme.caption)
                .color(theme.muted),
        );
    for rev in &history.revisions_newest_first {
        let ver = rev.version;
        let pick_cmd = on_command.clone();
        let meta =
            tr_fmt!("artifacts.version_meta", version => ver, author => rev.template.clone());
        let var = if ver == selected_ver {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Outline
        };
        rev_chips = rev_chips.child(small_btn(
            meta,
            var,
            format!("artifact-rev-v{ver}"),
            kit,
            move |s: &mut S, tx| pick_cmd(s, ArtifactCommand::SelectRevision(ver), tx),
        ));
    }

    let (adds, dels) = panel
        .diff
        .files()
        .first()
        .map_or((0, 0), |f| (f.additions(), f.deletions()));
    let mut toolbar = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(8.0)
        .child(
            text(history.record.path.clone())
                .font(theme.ui_strong)
                .color(theme.ink)
                .truncate()
                .min_w(0.0)
                .shrink(),
        );
    for stat in diff_stat_badges(adds, dels, theme) {
        toolbar = toolbar.child(stat);
    }
    let cmp_seg = SegmentedControl::new(&cmp_labels, Some(cmp_idx))
        .fit()
        .on_pick(move |s: &mut S, idx, tx| {
            let t = if idx == 1 {
                ArtifactDiffCompareTarget::LiveFile
            } else {
                ArtifactDiffCompareTarget::PreviousRevision
            };
            cmp_cmd(s, ArtifactCommand::SetCompareTarget(t), tx);
        })
        .build(kit)
        .key("artifact-compare-target");
    let mode_seg = diff_mode_toggle(
        "artifact-diff-mode",
        panel.diff.mode(),
        kit,
        move |s: &mut S, mode, tx| mode_cmd(s, ArtifactCommand::SetDiffMode(mode), tx),
    );
    let wrap_btn = small_btn(
        wrap_label(),
        if panel.diff.wrap() {
            ButtonVariant::Neutral
        } else {
            ButtonVariant::Ghost
        },
        "artifact-diff-wrap",
        kit,
        move |s: &mut S, tx| wrap_cmd(s, ArtifactCommand::ToggleDiffWrap, tx),
    );
    toolbar = toolbar
        .child(spacer())
        .child(cmp_seg)
        .child(mode_seg)
        .child(wrap_btn);

    let detail_header = col()
        .key("artifact-detail-header")
        .w_full()
        .min_w(0.0)
        .px(14.0)
        .py(8.0)
        .gap(6.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule)
        .child(toolbar)
        .child(rev_chips);

    let diff_area = if panel.diff.files().is_empty() {
        col()
            .key("artifact-diff-empty")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .px(20.0)
            .child(
                text(tr("artifacts.no_diff"))
                    .font(theme.ui)
                    .color(theme.muted)
                    .wrap_anywhere(),
            )
    } else {
        virtual_diff_view(
            ARTIFACT_DIFF_KEY,
            "artifact-diff-rows",
            &panel.diff,
            theme,
            kit,
            move |s: &S| &get(s).diff,
            None,
        )
    };

    let restore_btn = small_btn(
        tr("artifacts.restore"),
        ButtonVariant::Contrast,
        "artifact-restore-btn",
        kit,
        move |s: &mut S, tx| restore_cmd(s, ArtifactCommand::RestoreSelected, tx),
    );
    let footer = row()
        .w_full()
        .px(14.0)
        .py(9.0)
        .items_center()
        .justify_between()
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule)
        .child(
            text(tr_fmt!(
                "artifacts.version_meta",
                version => selected_ver,
                author => history
                    .revisions_newest_first
                    .iter()
                    .find(|r| r.version == selected_ver)
                    .map_or("", |r| r.template.as_str())
                    .to_owned()
            ))
            .font(theme.caption)
            .color(theme.muted)
            .min_w(0.0)
            .truncate(),
        )
        .child(restore_btn);

    col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(detail_header)
        .child(diff_area)
        .child(footer)
}
