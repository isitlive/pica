//! Compact status-bar popover showing active document word count, workspace
//! corpus totals, 7-day usage trend, and a direct link to Files & Storage.

use rune::{Align, El, Side, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Loader};

use super::ICON_STATS;
use super::host::UsageInsightsSnapshot;
use super::text_stats::{format_bytes, format_duration_human, format_grouped, format_word_volume};
use crate::i18n::tr;
use crate::theme::{TNUM, WorkbenchTheme, frosted_surface};

pub(crate) const STATS_POPOVER_KEY: &str = "stats-popover";
pub(crate) const STATS_MANAGE_STORAGE_KEY: &str = "stats-manage-storage";

/// Anchored popover rendered above `status-word-count` when clicked.
pub(crate) fn stats_popover_view<S: 'static>(
    snap: &UsageInsightsSnapshot,
    is_workspace: bool,
    anchor_key: &'static str,
    theme: WorkbenchTheme,
    on_manage_storage: impl Fn(&mut S, &mut Tx) + 'static,
    on_close: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let kit = theme.kit();
    let mut card = col()
        .key(STATS_POPOVER_KEY)
        .role("dialog")
        .label(tr("stats.nav_label"))
        .w(320.0)
        .px(14.0)
        .py(12.0)
        .gap(10.0)
        .focus_return(anchor_key)
        .on_press(|_: &mut S, tx: &mut Tx| tx.live_only())
        .on_escape(on_close);

    if let (Some(name), Some(doc)) = (&snap.active_doc_name, snap.active_doc_stats) {
        let reading = format_duration_human(doc.reading_seconds);
        card = card.child(
            col()
                .w_full()
                .gap(4.0)
                .pb(8.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(6.0)
                        .child(
                            row()
                                .items_center()
                                .gap(6.0)
                                .min_w(0.0)
                                .shrink()
                                .child(icon(&ICON_STATS, 13.0).color(theme.accent))
                                .child(
                                    text(name.clone())
                                        .font(theme.label_sm)
                                        .color(theme.ink)
                                        .min_w(0.0)
                                        .truncate(),
                                ),
                        )
                        .child(
                            text(reading)
                                .font(theme.caption.features(TNUM))
                                .color(theme.muted)
                                .shrink_by(0.0),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .items_baseline()
                        .gap(10.0)
                        .child(
                            text(format_grouped(doc.words as u64))
                                .font(theme.heading_md.features(TNUM))
                                .color(theme.ink),
                        )
                        .child(
                            text(format!(
                                "{} {} · {} {}",
                                format_grouped(doc.chars_no_ws as u64),
                                tr("stats.doc_chars"),
                                format_grouped(doc.lines as u64),
                                tr("stats.doc_lines"),
                            ))
                            .font(theme.caption.features(TNUM))
                            .color(theme.muted)
                            .min_w(0.0)
                            .truncate(),
                        ),
                ),
        );
    }

    if is_workspace {
        let ws_body = if let Some(ws) = snap.workspace.as_deref().filter(|w| !w.unavailable) {
            row()
                .key("stats-ws-metrics")
                .transition(rune::Transition::none())
                .mount_whole()
                .motion_intent(rune::MotionIntent::CUT)
                .w_full()
                .justify_between()
                .gap(8.0)
                .child(metric(
                    tr("stats.kpi_lines_title"),
                    format_grouped(ws.markdown_files as u64),
                    theme,
                ))
                .child(metric(
                    tr("stats.kpi_words_title"),
                    format_word_volume(ws.markdown_words),
                    theme,
                ))
                .child(metric(
                    tr("stats.kpi_size_title"),
                    format_bytes(ws.total_bytes),
                    theme,
                ))
        } else if snap.workspace_scanning {
            row()
                .key("stats-ws-scanning")
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT)
                .w_full()
                .items_center()
                .gap(8.0)
                .child(Loader::new().size(12.0).color(theme.accent).build(&kit))
                .child(
                    text(tr("stats.scanning"))
                        .font(theme.caption)
                        .color(theme.muted),
                )
        } else {
            el().key("stats-ws-empty")
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT)
        };
        card = card.child(ws_body);
    }

    // Compact 7-day activity bars
    let max_secs = snap
        .last_7_days
        .iter()
        .map(|d| d.active_seconds)
        .max()
        .unwrap_or(0)
        .max(1);
    let mut bars = row()
        .key("stats-popover-7d")
        .w_full()
        .h(34.0)
        .items_end()
        .gap(4.0);
    for day in &snap.last_7_days {
        let ratio = (day.active_seconds as f32 / max_secs as f32).clamp(0.0, 1.0);
        let h = (ratio * 24.0).max(if day.active_seconds > 0 { 4.0 } else { 2.0 });
        bars = bars.child(
            col().grow(1.0).min_w(0.0).items_center().gap(2.0).child(
                el().w_full()
                    .h(h)
                    .radius(2.0)
                    .fill(if day.active_seconds > 0 {
                        theme.accent.alpha(0.78)
                    } else {
                        theme.rule.alpha(0.45)
                    }),
            ),
        );
    }
    card = card.child(
        col()
            .w_full()
            .gap(4.0)
            .pt(6.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.55))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .child(
                        text(tr("stats.week"))
                            .font(theme.caption)
                            .color(theme.muted),
                    )
                    .child(
                        text(format_duration_human(snap.today_active_seconds))
                            .font(theme.caption.features(TNUM))
                            .color(theme.ink),
                    ),
            )
            .child(bars),
    );

    if is_workspace {
        card = card.child(
            row().w_full().justify_end().pt(2.0).child(
                Button::new(tr("stats.manage_storage"))
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(on_manage_storage)
                    .build(&kit)
                    .key(STATS_MANAGE_STORAGE_KEY),
            ),
        );
    }

    frosted_surface(card, theme, 10.0)
        .transition(crate::ui_kit::anchored_popover_transition(
            Side::Top,
            Align::End,
        ))
        .anchored_fit(anchor_key, Side::Top, Align::End, 6.0)
        .anchored_margin(8.0)
}

fn metric(label: String, value: String, theme: WorkbenchTheme) -> El {
    col()
        .min_w(0.0)
        .grow(1.0)
        .gap(2.0)
        .child(
            text(value)
                .font(theme.label_sm.features(TNUM))
                .color(theme.ink)
                .truncate(),
        )
        .child(
            text(label)
                .font(theme.caption)
                .color(theme.muted)
                .truncate(),
        )
}
