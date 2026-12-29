//! Files & Storage overview (usage/writing time, Human vs. Agent authorship,
//! Pica-managed storage breakdown, and full directory note-line distribution)
//! plus the status-bar word count chip.

use rune::{El, col, el, oklch_mapped, row, text};

use super::host::UsageInsightsSnapshot;
use super::text_stats::{
    ActiveDocWordCount, WorkspaceStats, format_bytes, format_duration_human, format_grouped,
    format_status_word_count,
};
use crate::i18n::{tr, tr_fmt};
use crate::theme::{TNUM, WorkbenchTheme, mix_surface};
use crate::ui_kit::button_base;

/// Renders Pica-managed workspace analytics, time/authorship provenance,
/// storage composition, and full directory note-line distribution inside
/// **Settings → Files & Storage**.
pub(crate) fn storage_overview(
    ws: &WorkspaceStats,
    insights: &UsageInsightsSnapshot,
    theme: WorkbenchTheme,
) -> El {
    let mut section = col()
        .key("settings-storage-overview")
        .w_full()
        .min_w(0.0)
        .gap(16.0)
        .pt(4.0)
        .child(usage_and_authorship_card(ws, insights, theme))
        .child(storage_card(ws, theme));
    if let Some(dir_dist) = super::dir_chart::directory_distribution(ws, theme) {
        section = section.child(dir_dist);
    }
    section
}

fn usage_and_authorship_card(
    ws: &WorkspaceStats,
    insights: &UsageInsightsSnapshot,
    theme: WorkbenchTheme,
) -> El {
    let tile = |key: &'static str, title: String, primary: String, sub: String| {
        col()
            .key(key)
            .grow(1.0)
            .min_w(140.0)
            .px(12.0)
            .py(10.0)
            .gap(4.0)
            .radius(8.0)
            .fill(theme.paper)
            .border(1.0, theme.rule.alpha(if theme.dark { 0.45 } else { 0.65 }))
            .child(text(title).font(theme.caption).color(theme.muted))
            .child(
                text(primary)
                    .font(theme.heading_sm.features(TNUM))
                    .color(theme.ink)
                    .single_line(),
            )
            .child(
                text(sub)
                    .font(theme.caption.features(TNUM))
                    .color(theme.muted)
                    .truncate(),
            )
    };

    let active_total = format_duration_human(insights.total_active_seconds);
    let active_today = tr_fmt!(
        "stats.today_prefix",
        v => format_duration_human(insights.today_active_seconds)
    );
    let writing_total = format_duration_human(insights.total_writing_seconds);
    let writing_today = tr_fmt!(
        "stats.today_prefix",
        v => format_duration_human(insights.today_writing_seconds)
    );
    let managed_size = format_bytes(ws.managed_total_bytes());
    let managed_sub =
        tr_fmt!("stats.dir_notes_count", n => format_grouped(ws.markdown_files as u64));

    let kpi_row = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .gap(10.0)
        .child(tile(
            "stats-kpi-usage-time",
            tr("stats.usage_time_label"),
            active_total,
            active_today,
        ))
        .child(tile(
            "stats-kpi-writing-time",
            tr("stats.writing_time_label"),
            writing_total,
            writing_today,
        ))
        .child(tile(
            "stats-kpi-managed-volume",
            tr("stats.managed_total_label"),
            managed_size,
            managed_sub,
        ));

    // Human vs. Agent authorship provenance bar
    let human_w = insights.lifetime_human_words;
    let agent_w = insights.lifetime_agent_words;
    let total_w = human_w.saturating_add(agent_w);
    let agent_color = if theme.dark {
        oklch_mapped(0.71, 0.10, 175.0)
    } else {
        oklch_mapped(0.55, 0.10, 175.0)
    };
    let (human_pct, agent_pct) = if total_w > 0 {
        let h = (human_w as f64 / total_w as f64) * 100.0;
        (h, 100.0 - h)
    } else {
        (0.0, 0.0)
    };
    let mut origin_bar = row()
        .w_full()
        .h(7.0)
        .clip_rounded(3.5)
        .fill(theme.rule.alpha(0.35));
    if total_w > 0 {
        if human_w > 0 {
            origin_bar = origin_bar.child(
                el().grow(human_w as f32 / total_w as f32)
                    .h_full()
                    .fill(theme.accent),
            );
        }
        if agent_w > 0 {
            origin_bar = origin_bar.child(
                el().grow(agent_w as f32 / total_w as f32)
                    .h_full()
                    .fill(agent_color),
            );
        }
    }

    let origin_legend = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(16.0)
        .child(
            row()
                .items_center()
                .gap(6.0)
                .shrink_by(0.0)
                .child(el().size(8.0, 8.0).radius(4.0).fill(theme.accent))
                .child(
                    text(tr("stats.origin_human"))
                        .font(theme.detail)
                        .color(theme.muted),
                )
                .child(
                    text(if total_w > 0 {
                        format!("{} ({human_pct:.0}%)", format_grouped(human_w))
                    } else {
                        format_grouped(human_w)
                    })
                    .font(theme.detail.features(TNUM))
                    .color(theme.ink),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(6.0)
                .shrink_by(0.0)
                .child(el().size(8.0, 8.0).radius(4.0).fill(agent_color))
                .child(
                    text(tr("stats.origin_agent"))
                        .font(theme.detail)
                        .color(theme.muted),
                )
                .child(
                    text(if total_w > 0 {
                        format!("{} ({agent_pct:.0}%)", format_grouped(agent_w))
                    } else {
                        format_grouped(agent_w)
                    })
                    .font(theme.detail.features(TNUM))
                    .color(theme.ink),
                ),
        );

    col()
        .key("stats-usage-origin-card")
        .w_full()
        .min_w(0.0)
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .radius(10.0)
        .fill(theme.sunken.alpha(if theme.dark { 0.62 } else { 0.72 }))
        .border(1.0, theme.rule.alpha(if theme.dark { 0.50 } else { 0.75 }))
        .child(
            text(tr("stats.usage_and_origin_title"))
                .font(theme.ui_strong)
                .color(theme.ink),
        )
        .child(kpi_row)
        .child(el().w_full().h(1.0).fill(theme.rule.alpha(0.38)))
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(
                    text(tr("stats.origin_title"))
                        .font(theme.caption_strong)
                        .color(theme.muted),
                )
                .child(origin_bar)
                .child(origin_legend),
        )
}

fn storage_card(ws: &WorkspaceStats, theme: WorkbenchTheme) -> El {
    let managed_media_bytes = ws.managed_media_bytes();
    let managed_total = ws.managed_total_bytes();
    let mut storage = col()
        .key("stats-media-storage-card")
        .w_full()
        .min_w(0.0)
        .px(16.0)
        .py(14.0)
        .gap(10.0)
        .radius(10.0)
        .fill(theme.sunken.alpha(if theme.dark { 0.62 } else { 0.72 }))
        .border(1.0, theme.rule.alpha(if theme.dark { 0.50 } else { 0.75 }))
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(
                    text(tr("stats.managed_total_label"))
                        .font(theme.ui_strong)
                        .color(theme.ink),
                )
                .child(
                    text(format_bytes(managed_total))
                        .font(theme.detail.features(TNUM))
                        .color(theme.muted),
                ),
        );

    let mut bar = row().w_full().h(8.0).clip_rounded(4.0);
    let mut legend = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(16.0);
    let media_types = [
        (
            "stats-media-images",
            "stats.media_images",
            ws.managed_images,
        ),
        (
            "stats-media-videos",
            "stats.media_videos",
            ws.managed_videos,
        ),
        ("stats-media-audio", "stats.media_audio", ws.managed_audio),
        ("stats-media-pdfs", "stats.media_pdfs", ws.pdfs),
    ];
    let populated = media_types.iter().filter(|(_, _, b)| b.count > 0).count();
    let slate_high = mix_surface(theme.paper, theme.ink, if theme.dark { 0.44 } else { 0.46 });
    let pdf_color = if theme.dark {
        oklch_mapped(0.72, 0.09, 75.0)
    } else {
        oklch_mapped(0.58, 0.10, 72.0)
    };
    for (name, bytes, color) in [
        ("stats.storage_markdown", ws.markdown_bytes, theme.accent),
        (
            "stats.storage_managed_media",
            managed_media_bytes,
            slate_high,
        ),
        ("stats.storage_pdfs", ws.pdfs.bytes, pdf_color),
    ] {
        if bytes == 0 {
            continue;
        }
        bar = bar.child(
            el().grow(bytes as f32 / managed_total.max(1) as f32)
                .h_full()
                .fill(color),
        );
        legend = legend.child(
            row()
                .items_center()
                .shrink_by(0.0)
                .gap(6.0)
                .child(el().size(8.0, 8.0).radius(4.0).fill(color))
                .child(text(tr(name)).font(theme.detail).color(theme.muted))
                .child(
                    text(format_bytes(bytes))
                        .font(theme.detail.features(TNUM))
                        .color(theme.ink),
                ),
        );
    }
    if managed_total > 0 {
        storage = storage.child(bar).child(legend);
    }
    if populated > 0 {
        let mut media = row().w_full().min_w(0.0).gap(16.0).flex_wrap();
        for (key, label, bucket) in media_types {
            if bucket.count > 0 {
                media = media.child(
                    text(format!(
                        "{}  {}",
                        tr(label),
                        format_grouped(bucket.count as u64)
                    ))
                    .key(key)
                    .font(theme.caption.features(TNUM))
                    .color(theme.muted)
                    .help(format_bytes(bucket.bytes)),
                );
            }
        }
        storage = storage.child(media);
    }
    storage.child(
        text(tr("stats.managed_scope_hint"))
            .font(theme.caption)
            .color(theme.muted.alpha(0.85))
            .wrap_anywhere(),
    )
}

/// Renders a quiet clickable word-count chip for the bottom status bar.
pub(crate) fn status_word_count_chip<S: 'static>(
    key: &'static str,
    wc: ActiveDocWordCount,
    compact: bool,
    theme: WorkbenchTheme,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    let label = format_status_word_count(wc, compact);
    let tip = tr_fmt!(
        "status.word_count_tooltip",
        words => format_grouped(wc.total.words as u64),
        chars => format_grouped(wc.total.chars_no_ws as u64),
        lines => format_grouped(wc.total.lines as u64),
        read => super::text_stats::status_reading_time(wc.total.reading_seconds)
    );
    button_base(key, tip.clone(), theme)
        .help(tip)
        .h(20.0)
        .px(6.0)
        .gap(4.0)
        .items_center()
        .radius(4.0)
        .on_press(on_press)
        .child(
            text(label)
                .font(theme.caption.features(crate::theme::TNUM))
                .color(theme.muted)
                .a11y_hidden(),
        )
}
