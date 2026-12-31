//! Code and image visual diff helpers shared by `visual_diff_islands`.

use std::collections::HashSet;

use pica_buffer::Rope;
use pica_markdown::SyntaxTree;
use rune::{El, col, row, text};

use crate::agent_inline_review::block_diff::ParsedReviewBlock;
use crate::diff_ui::EditorialDiffStyle;

use super::visual_diff_islands::{DiffSide, VisualDiffEnv, wrap_rich_diff_wash};

pub(super) fn render_visual_code(
    env: &VisualDiffEnv<'_>,
    scope_key: &str,
    lang: Option<&str>,
    code: &str,
    counterpart: Option<(&Rope, &SyntaxTree, &ParsedReviewBlock)>,
    side: DiffSide,
    style: EditorialDiffStyle,
) -> El {
    let other_lines: HashSet<String> = counterpart
        .map(|(_, _, ob)| {
            extract_fenced_lang_and_body(&ob.norm_src)
                .1
                .lines()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let has_other = counterpart.is_some();
    let mut box_el = col()
        .key(format!("{scope_key}-code"))
        .w_full()
        .min_w(0.0)
        .px(10.0)
        .py(8.0)
        .gap(2.0)
        .radius(4.0)
        .fill(env.theme.sunken.alpha(0.75));
    if let Some(l) = lang.filter(|s| !s.is_empty()) {
        box_el = box_el.child(
            text(l.to_owned())
                .font(env.theme.mono_xs)
                .color(env.theme.muted),
        );
    }
    let lines: Vec<&str> = code.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        let changed = side != DiffSide::Neutral && (!has_other || !other_lines.contains(*line));
        let mut r = row()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(
                text(format!("{:>3}", idx + 1))
                    .font(env.theme.mono_xs)
                    .color(env.theme.muted)
                    .shrink_by(0.0),
            )
            .child(
                text(if line.is_empty() { " " } else { *line })
                    .w_full()
                    .min_w(0.0)
                    .font(env.theme.source)
                    .color(env.theme.ink)
                    .wrap_anywhere(),
            );
        if changed {
            r = r.radius(2.0).fill(if side == DiffSide::Before {
                style.del_bg.alpha(0.50)
            } else {
                style.ins_bg.alpha(0.50)
            });
        }
        box_el = box_el.child(r);
    }
    box_el
}

pub(super) fn render_visual_image(
    env: &VisualDiffEnv<'_>,
    scope_key: &str,
    norm_src: &str,
    side: DiffSide,
    style: EditorialDiffStyle,
) -> El {
    let (alt, raw_dest) = norm_src
        .trim()
        .strip_prefix("![")
        .and_then(|s| s.split_once("]("))
        .map(|(a, rest)| {
            let dest = rest
                .trim_end_matches(')')
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(['<', '>']);
            (a.trim(), dest)
        })
        .unwrap_or(("", norm_src.trim()));
    let clean_dest = raw_dest.split(['?', '#']).next().unwrap_or(raw_dest);
    let file_name = clean_dest
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(clean_dest);
    let primary = if !alt.is_empty() {
        alt.to_owned()
    } else if !file_name.is_empty() {
        file_name.to_owned()
    } else {
        crate::i18n::tr("resource.image")
    };
    let show_file_caption = !alt.is_empty() && !file_name.is_empty() && alt != file_name;

    let mut label_col = col().grow(1.0).min_w(0.0).gap(1.0).child(
        text(primary)
            .w_full()
            .min_w(0.0)
            .font(env.theme.detail)
            .color(env.theme.ink)
            .truncate(),
    );
    if show_file_caption {
        label_col = label_col.child(
            text(file_name.to_owned())
                .w_full()
                .min_w(0.0)
                .font(env.theme.micro)
                .color(env.theme.muted)
                .truncate(),
        );
    }

    let card = row()
        .key(format!("{scope_key}-img"))
        .w_full()
        .min_w(0.0)
        .px(10.0)
        .py(8.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .fill(
            env.theme
                .sunken
                .alpha(if env.theme.dark { 0.45 } else { 0.65 }),
        )
        .border(1.0, env.theme.rule.alpha(0.55))
        .help(raw_dest.to_owned())
        .child(
            rune::icon(&rune_kit::glyphs::FILE_IMAGE, 15.0)
                .color(env.theme.muted)
                .shrink_by(0.0)
                .a11y_hidden(),
        )
        .child(label_col);
    wrap_rich_diff_wash(card, side, style)
}

pub(super) fn extract_fenced_inner(norm_src: &str) -> String {
    extract_fenced_lang_and_body(norm_src).1
}

pub(super) fn extract_fenced_lang_and_body(norm_src: &str) -> (Option<String>, String) {
    let mut lines = norm_src.lines();
    let first = lines.next().unwrap_or("");
    let fence = if first.trim_start().starts_with("```") {
        "```"
    } else if first.trim_start().starts_with("~~~") {
        "~~~"
    } else {
        return (None, norm_src.to_owned());
    };
    let lang_raw = first
        .trim_start()
        .trim_start_matches(fence.chars().next().unwrap_or('`'))
        .trim();
    let lang = (!lang_raw.is_empty()).then(|| lang_raw.to_owned());
    let mut body: Vec<&str> = lines.collect();
    if body
        .last()
        .is_some_and(|l| l.trim_start().starts_with(fence))
    {
        body.pop();
    }
    (lang, body.join("\n"))
}
