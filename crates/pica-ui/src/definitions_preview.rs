//! Rich inline Markdown + RaTeX preview renderer for footnote and glossary popovers.

use pica_buffer::{Rope, TextSource as _};
use pica_editor::RunStyle;
use pica_markdown::{DialectFlags, SyntaxTree};
use rune::{Color, El, InlineAlign, InlineBox, Span, TextStyle, row, text};

use crate::i18n::tr;
use crate::rich_islands::math::{MathStore, inline_math_box_sized};
use crate::theme::WorkbenchTheme;

/// Renders short definition Markdown (`**bold**`, `*italic*`, `` `code` ``, `==highlight==`,
/// `~~strike~~`, links, and `$inline math$`) using Pica's canonical `pica-markdown` CST,
/// shared [`crate::view::styled_run_span`], and RaTeX math store.
pub(super) fn render_rich_definition_body(
    markdown: &str,
    math: Option<(&MathStore, f32)>,
    theme: WorkbenchTheme,
) -> El {
    let font = theme.detail;
    let trimmed = markdown.trim();
    if trimmed.is_empty() {
        return text(tr("definitions.missing_body"))
            .w_full()
            .min_w(0.0)
            .font(font)
            .color(theme.muted)
            .wrap_anywhere();
    }

    let sheet = crate::layout_engine::DocumentStyleSheet::default_for_theme(theme);
    let rope = Rope::from(trimmed);
    let tree = SyntaxTree::parse(&rope, DialectFlags::pica());
    let mut display = String::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut strikes: Vec<(usize, usize, Option<Color>)> = Vec::new();
    let mut baseline_offsets: Vec<(std::ops::Range<usize>, f32)> = Vec::new();
    let mut inline_boxes: Vec<(usize, InlineBox, El)> = Vec::new();
    let mut math_idx = 0_usize;

    for (block_i, block) in tree.root().child_nodes().enumerate() {
        if block_i > 0 && !display.is_empty() {
            display.push('\n');
        }
        if let Some(content) =
            pica_markdown::cst::child_of_kind(&block, pica_markdown::SyntaxKind::InlineContent)
        {
            let resolved = tree.inline(&rope, &content);
            collect_inline_preview(
                &rope,
                &resolved,
                font,
                theme,
                &sheet,
                math,
                &mut display,
                &mut spans,
                &mut strikes,
                &mut baseline_offsets,
                &mut inline_boxes,
                &mut math_idx,
            );
        } else {
            let slice = rope.slice(block.range());
            let s = slice.trim();
            if !s.is_empty() {
                display.push_str(s);
            }
        }
    }

    if display.is_empty() && inline_boxes.is_empty() {
        display.push_str(trimmed);
    }

    let mut out = text(display)
        .w_full()
        .min_w(0.0)
        .font(font)
        .color(theme.ink.alpha(0.92))
        .wrap_anywhere()
        .spans(spans)
        .strikes(strikes);
    if !baseline_offsets.is_empty() {
        out = out.span_baseline_offsets(baseline_offsets);
    }
    for (at, slot, widget) in inline_boxes {
        out = out.inline(at, slot, widget);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn collect_inline_preview(
    rope: &Rope,
    node: &pica_markdown::RedNode,
    font: TextStyle,
    theme: WorkbenchTheme,
    sheet: &crate::layout_engine::DocumentStyleSheet,
    math: Option<(&MathStore, f32)>,
    display: &mut String,
    spans: &mut Vec<Span>,
    strikes: &mut Vec<(usize, usize, Option<Color>)>,
    baseline_offsets: &mut Vec<(std::ops::Range<usize>, f32)>,
    inline_boxes: &mut Vec<(usize, InlineBox, El)>,
    math_idx: &mut usize,
) {
    use pica_markdown::{RedElement, SyntaxKind};

    let push_styled =
        |style: RunStyle,
         start: usize,
         end: usize,
         spans: &mut Vec<Span>,
         strikes: &mut Vec<(usize, usize, Option<Color>)>,
         baseline_offsets: &mut Vec<(std::ops::Range<usize>, f32)>| {
            if end > start {
                let (sp, strike, baseline) = crate::view::styled_run_span(
                    style,
                    None,
                    start..end,
                    font.size,
                    font.line_px(),
                    false,
                    false,
                    theme,
                    sheet,
                    true,
                );
                spans.push(sp);
                if let Some(sk) = strike {
                    strikes.push((start, end, Some(sk)));
                }
                if let Some(bl) = baseline {
                    baseline_offsets.push((start..end, bl));
                }
            }
        };

    for child in node.children() {
        match child {
            RedElement::Token(tok) => display.push_str(&rope.slice(tok.range())),
            RedElement::Node(inner) => match inner.kind() {
                SyntaxKind::OpenDelim | SyntaxKind::CloseDelim => {}
                SyntaxKind::CharacterReference => {
                    let raw = rope.slice(inner.range());
                    if let Some(decoded) = pica_markdown::decode_reference(&raw) {
                        display.push_str(&decoded);
                    } else {
                        display.push_str(&raw);
                    }
                }
                SyntaxKind::Strong
                | SyntaxKind::Emphasis
                | SyntaxKind::Highlight
                | SyntaxKind::Strikethrough
                | SyntaxKind::Superscript
                | SyntaxKind::Subscript => {
                    let style = match inner.kind() {
                        SyntaxKind::Strong => RunStyle::STRONG,
                        SyntaxKind::Emphasis => RunStyle::EMPHASIS,
                        SyntaxKind::Highlight => RunStyle::HIGHLIGHT,
                        SyntaxKind::Superscript => RunStyle::SUPERSCRIPT,
                        SyntaxKind::Subscript => RunStyle::SUBSCRIPT,
                        _ => RunStyle::STRIKETHROUGH,
                    };
                    let start = display.len();
                    collect_inline_preview(
                        rope,
                        &inner,
                        font,
                        theme,
                        sheet,
                        math,
                        display,
                        spans,
                        strikes,
                        baseline_offsets,
                        inline_boxes,
                        math_idx,
                    );
                    push_styled(
                        style,
                        start,
                        display.len(),
                        spans,
                        strikes,
                        baseline_offsets,
                    );
                }
                SyntaxKind::CodeSpan => {
                    let start = display.len();
                    display.push_str(&pica_markdown::cst::code_span_text(rope, &inner, false));
                    push_styled(
                        RunStyle::CODE,
                        start,
                        display.len(),
                        spans,
                        strikes,
                        baseline_offsets,
                    );
                }
                SyntaxKind::InlineMath => {
                    let body = pica_markdown::cst::child_of_kind(&inner, SyntaxKind::MathBody)
                        .map(|b| rope.slice(b.range()).to_string())
                        .unwrap_or_default();
                    let trimmed = body.trim();
                    if let Some((store, scale)) = math
                        && let Some((w, h, baseline, el)) =
                            inline_math_box_sized(store, trimmed, font.size, theme.ink, scale)
                    {
                        let at = display.len();
                        let idx = *math_idx;
                        *math_idx += 1;
                        let fitted_w = w.min(310.0);
                        let fitted_h = if w > 310.0 {
                            (h * (310.0 / w)).max(8.0)
                        } else {
                            h
                        };
                        inline_boxes.push((
                            at,
                            InlineBox::new(fitted_w + 4.0, fitted_h)
                                .baseline(baseline.min(fitted_h))
                                .align(InlineAlign::Baseline),
                            row()
                                .key(format!("definition-popover-math-{idx}"))
                                .px(2.0)
                                .items_center()
                                .child(el.w(fitted_w).h(fitted_h)),
                        ));
                    } else {
                        let start = display.len();
                        display.push_str(trimmed);
                        if display.len() > start {
                            spans.push(Span::new(start, display.len()).mono().color(theme.accent));
                        }
                    }
                }
                SyntaxKind::Link => {
                    let start = display.len();
                    if let Some(lt) =
                        pica_markdown::cst::child_of_kind(&inner, SyntaxKind::LinkText)
                    {
                        let s = pica_markdown::cst::text_without_prefixes(rope, &lt);
                        let stripped = s
                            .strip_prefix('[')
                            .and_then(|x| x.strip_suffix(']'))
                            .unwrap_or(&s);
                        display.push_str(stripped);
                    }
                    push_styled(
                        RunStyle::LINK,
                        start,
                        display.len(),
                        spans,
                        strikes,
                        baseline_offsets,
                    );
                }
                _ => collect_inline_preview(
                    rope,
                    &inner,
                    font,
                    theme,
                    sheet,
                    math,
                    display,
                    spans,
                    strikes,
                    baseline_offsets,
                    inline_boxes,
                    math_idx,
                ),
            },
        }
    }
}
