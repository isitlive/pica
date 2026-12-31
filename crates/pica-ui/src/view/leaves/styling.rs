//! Caret inline slot builder, leaf font lookup, and canonical `RunStyle -> Span` styling.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use pica_editor::{LeafKind, RunStyle, TokenClass};
use rune::{Color, El, InlineAlign, InlineBox, Span, TextStyle, el, row, text};

use crate::document::{LeafSnapshot, TextRun};
use crate::input_modality::CaretModality;
use crate::layout_engine::DocumentStyleSheet;
use crate::theme::WorkbenchTheme;
use crate::view::inline_html::{baseline_offset_for_style, script_font_size};
use crate::view::{EDITOR_CARET, EDITOR_CARET_MODALITY, EDITOR_IME_CORNER_KEY};

/// Caret mount, blink, and input-method modality state for the active editor pane.
#[derive(Clone)]
pub(crate) enum CaretDisplay {
    Hidden,
    Visible {
        blink_on: bool,
        live_fill: rune::Live<Color>,
        onscreen: Rc<Cell<bool>>,
        upstream_right_dx: Option<f32>,
        modality: CaretModality,
        badge_scale: Option<rune::Live<f32>>,
    },
}

impl CaretDisplay {
    pub(crate) fn from_window(
        is_focused_pane: bool,
        window: &crate::state::WindowState,
        theme: WorkbenchTheme,
    ) -> Self {
        if is_focused_pane && window.editor_focused {
            let modality = window.caret_modality();
            let blink_on = window.caret_blink_visible || modality.composing || rune::is_headless();
            let fill = if blink_on {
                modality.caret_color(theme)
            } else {
                Color::TRANSPARENT
            };
            if window.caret_fill.get() != fill {
                window.caret_fill.set(fill);
            }
            let upstream_right_dx = window
                .caret_affinity
                .filter(|a| a.affinity == crate::state::CaretAffinity::Upstream)
                .map(|a| a.upstream_right_dx);
            let badge_scale = (modality.has_caret_hint()
                && !window.settings_panel.is_open()
                && !window.syntax_studio.is_open()
                && window.ime_indicator_visible(window.sub.last_clock_secs)
                && !ime_uses_corner(window, theme))
            .then(|| window.ime_badge_scale.clone());
            Self::Visible {
                blink_on,
                live_fill: window.caret_fill.clone(),
                onscreen: Rc::clone(&window.caret_onscreen),
                upstream_right_dx,
                modality,
                badge_scale,
            }
        } else {
            Self::Hidden
        }
    }
}

/// Leave a little overlap above the line, with a corner fallback for very tight type.
fn ime_uses_corner(window: &crate::state::WindowState, theme: WorkbenchTheme) -> bool {
    theme.body.line_px() - theme.body.size < 10.0
        || window
            .settings_panel
            .applied_settings()
            .editor
            .ime_indicator_position
            == pica_settings::ImeIndicatorPosition::Corner
}

/// Shows the current input mode without moving the text or taking focus.
pub(crate) fn editor_ime_corner_badge(
    is_focused_pane: bool,
    window: &crate::state::WindowState,
    theme: WorkbenchTheme,
    pane_width: f32,
) -> Option<El> {
    if !is_focused_pane
        || window.settings_panel.is_open()
        || window.syntax_studio.is_open()
        || !ime_uses_corner(window, theme)
        || !window.ime_indicator_visible(window.sub.last_clock_secs)
    {
        return None;
    }
    let modality = window.caret_modality();
    let label = modality.status_label();
    let (bg, fg) = modality_colors(theme);
    Some(
        row()
            .key(EDITOR_IME_CORNER_KEY)
            .role("status")
            .label(label.clone())
            .inert()
            .motion(rune::Spring::NONE)
            .max_w((pane_width - 28.0).max(0.0))
            .px(7.0)
            .py(3.0)
            .radius(7.0)
            .fill(bg)
            .pin(None, None, Some(18.0), Some(14.0))
            .child(
                text(label)
                    .font(theme.ui_strong)
                    .color(fg)
                    .min_w(0.0)
                    .truncate()
                    .a11y_hidden(),
            ),
    )
}

/// One surface for all languages. The character carries the meaning.
fn modality_colors(theme: WorkbenchTheme) -> (Color, Color) {
    (
        theme.accent,
        if theme.dark {
            theme.sunken
        } else {
            Color::WHITE
        },
    )
}

/// The zero-advance slot keeps both the caret and its language badge out of line layout.
/// Inline preedit retains the short cap above the caret, clear of the candidate window.
#[allow(clippy::too_many_arguments)]
pub(crate) fn caret_slot(
    theme: WorkbenchTheme,
    font: TextStyle,
    blink_on: bool,
    live_fill: &rune::Live<Color>,
    onscreen: Rc<Cell<bool>>,
    modality: CaretModality,
    badge_scale: Option<rune::Live<f32>>,
) -> (InlineBox, El) {
    caret_slot_with_offset(
        theme,
        font,
        blink_on,
        live_fill,
        onscreen,
        [0.0, 0.0],
        modality,
        badge_scale,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn caret_slot_with_offset(
    theme: WorkbenchTheme,
    font: TextStyle,
    blink_on: bool,
    live_fill: &rune::Live<Color>,
    onscreen: Rc<Cell<bool>>,
    offset_xy: [f32; 2],
    modality: CaretModality,
    badge_scale: Option<rune::Live<f32>>,
) -> (InlineBox, El) {
    // Extending the shaft above the em pushes the cap into the preceding line.
    let slot_h = font.size.max(1.0);
    let caret_w = modality.caret_width();
    let fill = if blink_on {
        modality.caret_color(theme)
    } else {
        Color::TRANSPARENT
    };
    let slot = InlineBox::new(0.0, slot_h).align(InlineAlign::TextCenter);
    let bar = el()
        .key(EDITOR_CARET)
        .no_scroll_anchor()
        .motion(rune::Spring::NONE)
        .size(caret_w, slot_h)
        .pin(Some(offset_xy[0]), Some(offset_xy[1]), None, None)
        .radius(caret_w * 0.35)
        .fill(fill)
        .live_fill(live_fill)
        .on_visible_any(move |visible, tx| {
            onscreen.set(visible);
            tx.live_only();
        })
        .ime_cursor()
        .a11y_hidden();

    let mut wrapper = el()
        .key("editor-caret-slot")
        .no_scroll_anchor()
        .motion(rune::Spring::NONE)
        .size(0.0, slot_h)
        .child(bar)
        .a11y_hidden();
    if let Some(scale) = badge_scale {
        // Keep the caret's lifetime, but draw outside clipping ancestors such
        // as table cells. Never move the badge away from an offscreen caret.
        wrapper = wrapper.portal(
            EDITOR_CARET_MODALITY,
            floating_badge(theme, modality, scale),
        );
    }
    (slot, wrapper)
}

fn floating_badge(
    theme: WorkbenchTheme,
    modality: CaretModality,
    badge_scale: rune::Live<f32>,
) -> El {
    let (badge_w, badge_h) = modality.above_badge_size();
    let label = modality.tag_label();
    let gap = if label.is_some() { 1.5 } else { 0.0 };
    let badge = row()
        .key(EDITOR_CARET_MODALITY)
        .label(modality.status_label())
        .no_scroll_anchor()
        .inert()
        .a11y_hidden()
        .motion(rune::Spring::NONE)
        .size(badge_w, badge_h)
        .anchored(EDITOR_CARET, rune::Side::Top, rune::Align::Center, gap)
        .anchored_flip(false)
        .anchored_shift(false);
    if let Some(badge_label) = label {
        let (badge_fill, badge_ink) = modality_colors(theme);
        let badge_font = TextStyle::new(13.0, 650.0).lh(15.0);
        badge
            .origin(0.5, 1.0)
            .live_scale(
                badge_scale
                    .smooth(rune::Spring::new(0.22, 0.04))
                    .rest(rune::Spring::new(0.25, 0.0)),
            )
            .center()
            .pt(1.0)
            .radius(5.0)
            .fill(badge_fill)
            .child(
                el().size(5.0, 5.0)
                    .pin(Some(badge_w * 0.5 - 2.5), None, None, Some(-1.25))
                    .radius(1.0)
                    .rotate(std::f32::consts::FRAC_PI_4)
                    .fill(badge_fill),
            )
            .child(
                text(badge_label)
                    .font(badge_font)
                    .color(badge_ink)
                    .single_line()
                    .a11y_hidden(),
            )
    } else {
        badge.radius(badge_h * 0.5).fill(theme.accent)
    }
}

pub(crate) fn leaf_font(
    leaf: &LeafSnapshot,
    is_live: bool,
    in_quote: bool,
    theme: WorkbenchTheme,
    sheet: &DocumentStyleSheet,
) -> TextStyle {
    if !is_live {
        return theme.source;
    }
    match leaf.kind {
        LeafKind::Heading { level } => sheet.heading(level).font,
        LeafKind::CodeBlock { .. } | LeafKind::Frontmatter | LeafKind::HtmlBlock => {
            sheet.code_block.font
        }
        LeafKind::Paragraph if in_quote => sheet.quote.font,
        _ => sheet.paragraph.font,
    }
}

pub(in crate::view) fn run_span(
    run: &TextRun,
    range: Range<usize>,
    kind: &LeafKind,
    theme: WorkbenchTheme,
    sheet: &DocumentStyleSheet,
    is_live: bool,
) -> Span {
    let host_box = sheet.block_for_leaf(kind);
    let host_size = if is_live {
        host_box.font.size
    } else {
        theme.source.size
    };
    let host_lh = if is_live {
        host_box.font.line_px()
    } else {
        theme.source.line_px()
    };
    styled_run_span(
        run.style,
        Some(run.class),
        range,
        host_size,
        host_lh,
        matches!(kind, LeafKind::Heading { .. }),
        matches!(kind, LeafKind::CodeBlock { .. }),
        theme,
        sheet,
        is_live,
    )
    .0
}

/// Canonical `RunStyle -> Span` projection shared across live document leaves
/// (`view/leaves`), interactive 2D GFM tables (`rich_islands/table.rs`), and
/// rich definition popovers (`definitions.rs`).
///
/// Returns `(span, strike_color, baseline_offset)` where `strike_color` is
/// `Some(color)` when the run should also register a Rune strikethrough range,
/// and `baseline_offset` is `Some(points)` when the run should shift its
/// vertical baseline (`^sup^` raised positive, `~sub~` lowered negative).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub(crate) fn styled_run_span(
    style: RunStyle,
    class: Option<TokenClass>,
    range: Range<usize>,
    host_size: f32,
    host_lh: f32,
    is_heading: bool,
    is_code_block: bool,
    theme: WorkbenchTheme,
    sheet: &DocumentStyleSheet,
    is_live: bool,
) -> (Span, Option<Color>, Option<f32>) {
    let mut span = Span::new(range.start, range.end);
    let is_syntax = style.contains(RunStyle::SYNTAX);

    if style.contains(RunStyle::STRONG) && !is_syntax {
        let st = sheet.strong;
        if is_live {
            span = st.apply_to_span(
                span.weight(st.weight.unwrap_or(700.0)),
                host_size,
                Some(theme.ink),
                st.safe_radius(host_lh),
            );
        } else {
            span = span.weight(st.weight.unwrap_or(700.0));
        }
    } else if is_heading {
        span = span.bold();
    }

    if style.contains(RunStyle::EMPHASIS) && !is_syntax {
        let em = sheet.emphasis;
        if is_live {
            span = em.apply_to_span(span, host_size, None, em.safe_radius(host_lh));
        } else if em.italic {
            span = span.italic();
        }
    } else if style.contains(RunStyle::EMPHASIS) {
        span = span.italic();
    }

    if style.contains(RunStyle::CODE)
        || style.contains(RunStyle::MATH)
        || style.contains(RunStyle::HTML)
    {
        span = span.mono();
        if is_live && !is_code_block && style.contains(RunStyle::CODE) && !is_syntax {
            let ic = sheet.inline_code;
            span = ic.apply_to_span(
                span.size(ic.resolved_size(host_size)),
                host_size,
                None,
                ic.safe_radius(host_lh),
            );
        }
    }
    if style.contains(RunStyle::FOOTNOTE_REF) && !is_syntax {
        span = span
            .size((host_size * 0.78).max(10.0))
            .weight(560.0)
            .color(theme.muted);
        if is_live {
            span = span.bg(theme.ink.alpha(if theme.dark { 0.08 } else { 0.055 }), 2.5);
        }
    } else if (style.contains(RunStyle::SUPERSCRIPT) || style.contains(RunStyle::SUBSCRIPT))
        && !is_syntax
    {
        span = span.size(script_font_size(host_size));
    }
    if style.contains(RunStyle::LINK) {
        let lk = sheet.link;
        let lk_color = lk.color.unwrap_or(theme.syntax.link);
        span = span.color(lk_color);
        if lk.underline {
            span = span.underline(lk_color.alpha(0.28));
        }
        if let Some(bg) = lk.background {
            span = span.bg(bg, lk.safe_radius(host_lh));
        }
    } else if !style.contains(RunStyle::FOOTNOTE_REF)
        && let Some(token_class) = class
    {
        let color = match token_class {
            TokenClass::Text | TokenClass::Heading | TokenClass::Table | TokenClass::Code => None,
            TokenClass::Marker
            | TokenClass::Delimiter
            | TokenClass::LinkTarget
            | TokenClass::Frontmatter
            | TokenClass::Html
            | TokenClass::Math => Some(theme.muted),
            TokenClass::Link => Some(theme.syntax.link),
        };
        if let Some(color) = color {
            span = span.color(color);
        }
    }
    let mut strike = None;
    if style.contains(RunStyle::STRIKETHROUGH) && !is_syntax {
        let sk_color = sheet.strikethrough.color.unwrap_or(theme.muted);
        span = span.color(sk_color);
        strike = Some(sk_color);
    }
    if style.contains(RunStyle::HIGHLIGHT) && !is_syntax {
        let hl = sheet.highlight;
        if is_live {
            span = hl.apply_to_span(span, host_size, Some(theme.ink), hl.safe_radius(host_lh));
        } else if let Some(bg) = hl.background {
            span = span.bg(bg.alpha(0.55), 2.0);
        }
    }
    if is_syntax {
        span = span.color(theme.muted);
    }
    let baseline = if is_live {
        baseline_offset_for_style(style, host_size, host_lh)
    } else {
        None
    };
    (span, strike, baseline)
}
