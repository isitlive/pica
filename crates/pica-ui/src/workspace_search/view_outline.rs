use std::fmt;
use std::rc::Rc;

#[cfg(test)]
use pica_workspace::DocumentId;
use pica_workspace::WorkspacePath;
use rune::{Color, Cursor, El, ScrollSpec, TextStyle, Tx, col, row, text};
use rune_kit::ScrollBar as _;

use super::outline::{Outline, OutlineEntry, OutlinePhase};
use super::search::OpenRequest;
use super::view_search::{
    OpenAny, ReportAny, ScheduleAny, SearchPalette, activate, loading, no_document, no_headings,
};
use super::{
    OUTLINE_COUNT_KEY, OUTLINE_KEY, OUTLINE_LIST_KEY, OUTLINE_REFRESH_KEY, OUTLINE_STATUS_KEY,
    outline_entry_key,
};
use crate::theme::WorkbenchTheme;

/// Show the heading count once in the outline tab, beside its label.
pub(crate) fn outline_count(count: usize, theme: WorkbenchTheme) -> El {
    text(count.to_string())
        .key(OUTLINE_COUNT_KEY)
        .font(theme.caption)
        .color(theme.muted)
        .a11y_hidden()
}

/// Optional CST + math rendering context for [`outline_view_with_math`].
#[derive(Clone, Copy)]
pub struct OutlineMathContext<'a> {
    /// Active document's immutable `Rope`.
    pub rope: &'a pica_buffer::Rope,
    /// Active document's canonical `pica-markdown` CST.
    pub tree: &'a pica_markdown::SyntaxTree,
    /// Shared asynchronous RaTeX math raster store.
    pub math: &'a crate::rich_islands::MathStore,
    /// Window display scale factor (`tx.scale()`).
    pub scale: f32,
}

/// Like [`outline_view_with_math`], styled with the applied theme and dynamic
/// live-host heading resolution so the caller can memoize the outline panel across body-text shifts.
#[allow(clippy::too_many_arguments)]
pub fn outline_view_with_theme_dynamic<S, E>(
    outline: &Outline,
    theme: WorkbenchTheme,
    current: Option<usize>,
    math_ctx: Option<OutlineMathContext<'_>>,
    refresh: impl Fn(&mut S, &mut Tx) + 'static,
    open: impl Fn(&mut S, OpenRequest, &mut Tx) -> Result<(), E> + 'static,
    report: impl Fn(&mut S, String, &mut Tx) + 'static,
    resolve_entry: impl Fn(&S, usize, &Tx) -> Option<OpenRequest> + 'static,
) -> El
where
    S: 'static,
    E: fmt::Display + 'static,
{
    outline_view_inner_theme(
        outline,
        theme,
        current,
        math_ctx,
        refresh,
        open,
        report,
        Some(Rc::new(resolve_entry)),
    )
}

type OutlineResolveAny<S> = Rc<dyn Fn(&S, usize, &Tx) -> Option<OpenRequest>>;

#[allow(clippy::too_many_arguments)]
fn outline_view_inner_theme<S, E>(
    outline: &Outline,
    theme: WorkbenchTheme,
    current: Option<usize>,
    math_ctx: Option<OutlineMathContext<'_>>,
    refresh: impl Fn(&mut S, &mut Tx) + 'static,
    open: impl Fn(&mut S, OpenRequest, &mut Tx) -> Result<(), E> + 'static,
    report: impl Fn(&mut S, String, &mut Tx) + 'static,
    resolve_entry: Option<OutlineResolveAny<S>>,
) -> El
where
    S: 'static,
    E: fmt::Display + 'static,
{
    let palette = SearchPalette::from_theme(theme);
    let kit = theme.kit();
    let refresh: ScheduleAny<S> = Rc::new(refresh);
    let open: OpenAny<S> = Rc::new(move |state, request, tx| {
        open(state, request, tx).map_err(|error| error.to_string())
    });
    let report: ReportAny<S> = Rc::new(report);

    let is_failed = matches!(outline.phase(), OutlinePhase::Failed(_));
    let retry_button = is_failed.then(|| {
        let label = crate::i18n::tr("outline.refresh");
        crate::ui_kit::button_base(OUTLINE_REFRESH_KEY, label.clone(), theme)
            .help(label.clone())
            .h(22.0)
            .px(6.0)
            .center()
            .radius(4.0)
            .hover(palette.hover)
            .press(palette.active)
            .focus_ring(1.5, 1.0, palette.accent)
            .on_press({
                let refresh = Rc::clone(&refresh);
                move |host: &mut S, tx: &mut Tx| refresh(host, tx)
            })
            .child(
                text(label)
                    .font(theme.caption)
                    .color(palette.muted)
                    .a11y_hidden(),
            )
    });

    let count = outline.entries().len();
    let mut body = col().w_full().gap(2.0);
    match (
        outline.path(),
        outline.entries().is_empty(),
        outline.phase(),
    ) {
        (None, _, _) => body = body.child(no_document(palette)),
        (Some(path), true, OutlinePhase::Loading) => {
            body = body.child(loading(path, palette));
        }
        (Some(_), true, _) => body = body.child(no_headings(palette)),
        (Some(path), false, _) => {
            let document = std::sync::Arc::clone(&outline.document);
            let path_owned = path.clone();
            let math_owned =
                math_ctx.map(|m| (m.rope.clone(), m.tree.clone(), m.math.clone(), m.scale));
            // One set of keys for short and long notes. Rune brings the section
            // into view only when the selection changes, preserving manual scroll.
            let math_version = math_ctx.map(|m| (m.math.ready_epoch(), m.scale.to_bits()));
            body = col()
                .key("outline-virtual-rows")
                .motion(rune::Spring::NONE)
                .w_full()
                .gap(2.0)
                .virtual_rows_version((
                    path,
                    count,
                    outline.rows_signature(),
                    current,
                    theme.dark,
                    math_version,
                ))
                .virtual_keep_mounted_up_to(64)
                .reveal_selected(true)
                .virtual_selected_row(current.map(outline_entry_key).as_deref())
                .virtual_rows(
                    count,
                    26.0,
                    |_s: &S, index: usize| std::borrow::Cow::Owned(outline_entry_key(index)),
                    move |_s: &S, index: usize| {
                        let Some(entry) = document.entries().get(index) else {
                            return col().w_full();
                        };
                        let mctx = math_owned.as_ref().map(|(rope, tree, math, scale)| {
                            OutlineMathContext {
                                rope,
                                tree,
                                math,
                                scale: *scale,
                            }
                        });
                        outline_row(
                            index,
                            count,
                            entry,
                            current == Some(index),
                            &path_owned,
                            theme,
                            mctx,
                            Rc::clone(&open),
                            Rc::clone(&report),
                            resolve_entry.as_ref().map(Rc::clone),
                        )
                    },
                );
        }
    }

    let mut panel = col()
        .key(OUTLINE_KEY)
        .role("region")
        .label(crate::i18n::tr("a11y.outline"))
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(palette.canvas)
        .pt(8.0)
        .children(retry_button);
    if let Some(status) = outline_status(outline) {
        let failed = matches!(outline.phase(), OutlinePhase::Failed(_));
        panel = panel.child(
            text(status.clone())
                .key(OUTLINE_STATUS_KEY)
                .role("status")
                .label(status)
                .font(palette.detail)
                .color(if failed { palette.error } else { palette.muted })
                .wrap_anywhere()
                .w_full()
                .px(12.0)
                .pb(8.0),
        );
    }
    let list_viewport = col()
        .key(OUTLINE_LIST_KEY)
        .role("listbox")
        .label(crate::i18n::tr("a11y.headings"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .pl(8.0)
        .pr(14.0)
        .pt(4.0)
        .pb(14.0)
        .scroll(ScrollSpec::default())
        .scroll_anchor()
        .scroll_edge_fade(12.0)
        .child(body);
    panel.child(
        list_viewport
            .scroll_bar_styled(rune_kit::ScrollBarStyle::scroll_view(&kit))
            .grow(1.0)
            .min_h(0.0),
    )
}

#[allow(clippy::too_many_arguments)]
fn outline_row<S: 'static>(
    index: usize,
    count: usize,
    entry: &OutlineEntry,
    current: bool,
    path: &WorkspacePath,
    theme: WorkbenchTheme,
    math_ctx: Option<OutlineMathContext<'_>>,
    open: OpenAny<S>,
    report: ReportAny<S>,
    resolve_entry: Option<OutlineResolveAny<S>>,
) -> El {
    let fallback_request = OpenRequest::new(path.clone(), Some(entry.caret_range()));
    let indent = f32::from(entry.level.saturating_sub(1)) * 12.0;
    let location = crate::i18n::tr_fmt!("outline.heading_level", level => entry.level);
    // Reuse the exact face and ink used to pre-render heading math. Selection
    // changes the row and weight without invalidating any equation images.
    let (size, base_ink) = crate::rich_islands::outline_heading_style(entry.level, theme);
    let font = TextStyle {
        size,
        weight: if current || entry.level == 1 {
            620.0
        } else {
            430.0
        },
        ..theme.detail
    };
    let ink = if entry.title.trim().is_empty() {
        theme.muted
    } else {
        base_ink
    };
    let title_el = build_outline_title(index, entry, font, ink, math_ctx);

    row()
        .role("option")
        .label(format!("{}: {}", entry.display_title(), location))
        .position_in_set(index + 1, count)
        .focus_selected(current)
        .a11y_selected(current)
        .focusable(true)
        .w_full()
        .min_w(0.0)
        .min_h(24.0)
        .pl(10.0 + indent)
        .pr(8.0)
        .py(3.0)
        .fill(if current {
            theme.active_tab
        } else {
            Color::TRANSPARENT
        })
        .border_sides(
            [0., 0., 0., 2.],
            if current {
                theme.accent
            } else {
                Color::TRANSPARENT
            },
        )
        .items_center()
        .radius(5.0)
        .clip_rounded(5.0)
        .cursor(Cursor::Pointer)
        .hover(theme.hover)
        .press(theme.active_tab)
        .focus_ring(1.5, 1.0, theme.accent)
        .on_press(move |host: &mut S, tx: &mut Tx| {
            let req = resolve_entry
                .as_ref()
                .and_then(|resolver| resolver(host, index, tx))
                .unwrap_or_else(|| fallback_request.clone());
            activate(host, req, &open, &report, tx);
        })
        .child(title_el)
}

fn build_outline_title(
    index: usize,
    entry: &OutlineEntry,
    font: TextStyle,
    ink: Color,
    math_ctx: Option<OutlineMathContext<'_>>,
) -> El {
    if let Some(mc) = math_ctx
        && let Some(pieces) =
            crate::rich_islands::heading_inline_pieces(mc.rope, mc.tree, entry.range.start)
        && pieces
            .iter()
            .any(|p| matches!(p, crate::rich_islands::HeadingPiece::InlineMath(_)))
    {
        let mut display = String::new();
        let mut inline_boxes: Vec<(usize, rune::InlineBox, El)> = Vec::new();
        // Keep inline math boxes strictly inside even minimum-width outline rails
        // while preserving their exact aspect ratio.
        const OUTLINE_MATH_MAX_W: f32 = 132.0;
        for (piece_idx, piece) in pieces.into_iter().enumerate() {
            match piece {
                crate::rich_islands::HeadingPiece::Text(t) => display.push_str(&t),
                crate::rich_islands::HeadingPiece::InlineMath(latex) => {
                    if let Some((raw_w, raw_h, raw_baseline, math_el)) =
                        crate::rich_islands::inline_math_box_sized(
                            mc.math, &latex, font.size, ink, mc.scale,
                        )
                    {
                        let scale_fit = if raw_w > OUTLINE_MATH_MAX_W {
                            OUTLINE_MATH_MAX_W / raw_w
                        } else {
                            1.0
                        };
                        let w = (raw_w * scale_fit).max(4.0);
                        let h = (raw_h * scale_fit).max(8.0);
                        let baseline = (raw_baseline * scale_fit).clamp(0.0, h);
                        let fitted_el = if scale_fit < 0.999 {
                            math_el.w(w).h(h)
                        } else {
                            math_el
                        };
                        let at = display.len();
                        let key = format!("outline-math-{index}-{piece_idx}");
                        inline_boxes.push((
                            at,
                            rune::InlineBox::new(w + 3.0, h).baseline(baseline),
                            row().key(key).px(1.5).items_center().child(fitted_el),
                        ));
                    } else {
                        // Keep raw LaTeX readable while typesetting (~2-10ms).
                        display.push_str(&latex);
                    }
                }
            }
        }
        let mut t = text(display).font(font).color(ink).grow(1.0).min_w(0.0);
        if inline_boxes.is_empty() {
            t = t.truncate().a11y_hidden();
        } else {
            // Wrap headings that contain rasterized inline math so Parley never
            // elides trailing math boxes to 0x0 under single-line ellipsis truncation.
            t = t.wrap_anywhere();
        }
        for (at, slot, widget) in inline_boxes {
            t = t.inline(at, slot, widget);
        }
        return t;
    }

    text(entry.display_title().to_owned())
        .font(font)
        .color(ink)
        .grow(1.0)
        .min_w(0.0)
        .truncate()
        .a11y_hidden()
}

fn outline_status(outline: &Outline) -> Option<String> {
    match outline.phase() {
        OutlinePhase::Loading if !outline.entries().is_empty() => {
            Some(crate::i18n::tr_fmt!("outline.refreshing", path => outline
                    .path()
                    .map_or("the document", WorkspacePath::as_str)
                    .to_owned()))
        }
        OutlinePhase::Loading => None,
        OutlinePhase::Cancelled => Some(crate::i18n::tr("outline.stopped")),
        OutlinePhase::Failed(error) => Some(error.clone()),
        OutlinePhase::Idle | OutlinePhase::Ready => None,
    }
}

/// Builds the current-document outline panel.
///
/// `refresh` is the host's scheduling hook: it should capture a workspace
/// snapshot, call [`Outline::begin`] for the active document and publish the
/// result.
///
/// Clicking a heading calls `open` with the heading's path and an empty range
/// at the heading title start, so the host reveals the heading without
/// selecting its title. `dark` resolves the settings theme choice against the
/// system appearance ([`crate::settings::resolved_dark`]).
#[cfg(test)]
pub fn outline_view<S, E>(
    outline: &Outline,
    dark: bool,
    refresh: impl Fn(&mut S, &mut Tx) + 'static,
    open: impl Fn(&mut S, OpenRequest, &mut Tx) -> Result<DocumentId, E> + 'static,
    report: impl Fn(&mut S, String, &mut Tx) + 'static,
) -> El
where
    S: 'static,
    E: fmt::Display + 'static,
{
    outline_view_with_math(outline, dark, None, refresh, open, report)
}

/// Builds the current-document outline panel, rendering inline LaTeX math
/// (`$...$`) inside outline headings using the active document's canonical CST
/// when `math_ctx` is provided.
///
/// `refresh` is the host's scheduling hook: it should capture a workspace
/// snapshot, call [`Outline::begin`] for the active document and publish the
/// result.
///
/// Clicking a heading calls `open` with the heading's path and an empty range
/// at the heading title start, so the host reveals the heading without
/// selecting its title. `dark` resolves the settings theme choice against the
/// system appearance ([`crate::settings::resolved_dark`]).
#[cfg(test)]
pub fn outline_view_with_math<S, E>(
    outline: &Outline,
    dark: bool,
    math_ctx: Option<OutlineMathContext<'_>>,
    refresh: impl Fn(&mut S, &mut Tx) + 'static,
    open: impl Fn(&mut S, OpenRequest, &mut Tx) -> Result<DocumentId, E> + 'static,
    report: impl Fn(&mut S, String, &mut Tx) + 'static,
) -> El
where
    S: 'static,
    E: fmt::Display + 'static,
{
    outline_view_inner(outline, dark, math_ctx, refresh, open, report, None)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn outline_view_inner<S, E>(
    outline: &Outline,
    dark: bool,
    math_ctx: Option<OutlineMathContext<'_>>,
    refresh: impl Fn(&mut S, &mut Tx) + 'static,
    open: impl Fn(&mut S, OpenRequest, &mut Tx) -> Result<DocumentId, E> + 'static,
    report: impl Fn(&mut S, String, &mut Tx) + 'static,
    resolve_entry: Option<OutlineResolveAny<S>>,
) -> El
where
    S: 'static,
    E: fmt::Display + 'static,
{
    outline_view_inner_theme(
        outline,
        WorkbenchTheme::new(dark),
        None,
        math_ctx,
        refresh,
        move |s, request, tx| open(s, request, tx).map(drop),
        report,
        resolve_entry,
    )
}
