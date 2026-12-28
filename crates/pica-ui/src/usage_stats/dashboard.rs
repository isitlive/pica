//! Files & Storage overview (disk breakdown + directory note-line donut chart)
//! and status-bar word count chip.

use rune::{El, col, el, row, text};

use super::text_stats::{
    ActiveDocWordCount, WorkspaceStats, format_bytes, format_grouped, format_status_word_count,
};
use crate::i18n::{tr, tr_fmt};
use crate::theme::{WorkbenchTheme, mix_surface};
use crate::ui_kit::button_base;

/// Renders workspace storage composition and directory note-line distribution
/// inside **Settings → Files & Storage**.
pub(crate) fn storage_overview(ws: &WorkspaceStats, theme: WorkbenchTheme) -> El {
    let mut section = col()
        .key("settings-storage-overview")
        .w_full()
        .min_w(0.0)
        .gap(16.0)
        .pt(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.55))
        .child(storage(ws, theme));
    if let Some(dir_dist) = super::dir_chart::directory_distribution(ws, theme) {
        section = section.child(dir_dist);
    }
    section
}

fn storage(ws: &WorkspaceStats, theme: WorkbenchTheme) -> El {
    let mut storage = col()
        .key("stats-media-storage-card")
        .w_full()
        .min_w(0.0)
        .gap(10.0);
    let mut bar = row().w_full().h(8.0).clip_rounded(4.0);
    let mut legend = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(16.0);
    let media_types = [
        ("stats-media-images", "stats.media_images", ws.images),
        ("stats-media-videos", "stats.media_videos", ws.videos),
        ("stats-media-audio", "stats.media_audio", ws.audio),
        ("stats-media-pdfs", "stats.media_pdfs", ws.pdfs),
    ];
    let populated = media_types.iter().filter(|(_, _, b)| b.count > 0).count();
    let slate_high = mix_surface(theme.paper, theme.ink, if theme.dark { 0.44 } else { 0.46 });
    let slate_mid = mix_surface(theme.paper, theme.ink, if theme.dark { 0.26 } else { 0.28 });
    let slate_low = mix_surface(theme.paper, theme.ink, if theme.dark { 0.14 } else { 0.15 });
    for (name, bytes, color) in [
        ("stats.storage_markdown", ws.markdown_bytes, theme.accent),
        ("stats.storage_media", ws.media_bytes(), slate_high),
        ("stats.storage_other", ws.other_bytes, slate_mid),
        ("stats.storage_git", ws.git_bytes, slate_low),
    ] {
        if bytes == 0 {
            continue;
        }
        bar = bar.child(
            el().grow(bytes as f32 / ws.total_bytes.max(1) as f32)
                .h_full()
                .fill(color),
        );
        let mut label = text(tr(name));
        if name == "stats.storage_media" {
            label = label.help(tr_fmt!(
                "stats.media_summary",
                count => format_grouped(ws.media_count() as u64),
                size => format_bytes(ws.media_bytes())
            ));
            if populated == 1
                && let Some((key, kind, b)) = media_types.iter().find(|(_, _, b)| b.count > 0)
            {
                label =
                    text(format!("{} × {}", tr(kind), format_grouped(b.count as u64))).key(*key);
            }
        }
        legend = legend.child(
            row()
                .items_center()
                .shrink_by(0.0)
                .gap(6.0)
                .child(el().size(8.0, 8.0).radius(4.0).fill(color))
                .child(label.font(theme.ui).color(theme.muted))
                .child(text(format_bytes(bytes)).font(theme.ui).color(theme.ink)),
        );
    }
    if ws.total_bytes > 0 {
        storage = storage.child(bar).child(legend);
    }
    if populated > 1 || (populated > 0 && ws.media_bytes() == 0) {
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
                    .font(theme.ui)
                    .color(theme.muted)
                    .help(format_bytes(bucket.bytes)),
                );
            }
        }
        storage = storage.child(media);
    }
    storage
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
