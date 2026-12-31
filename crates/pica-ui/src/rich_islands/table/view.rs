//! Top-level 2D table island view, stateless adaptive column layout, and overlay mounting.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use pica_buffer::BufferOffset;
use pica_editor::TableOp;
use rune::{Color, El, GridTrack, Span, Tx, col, el};

use crate::layout_engine::DocumentStyleSheet;
use crate::theme::WorkbenchTheme;

use super::INSERT_PREVIEW_BAR_PT;
use super::body::TableRows;
use super::menu::*;
use super::model::*;
use super::ops::*;
use super::view_rows::*;

pub(super) type TableCellClickCb<S> =
    Rc<dyn Fn(&mut S, Range<BufferOffset>, usize, usize, &mut Tx)>;
pub(super) type TableToggleMenuCb<S> =
    Rc<dyn Fn(&mut S, Range<BufferOffset>, (usize, usize), &mut Tx)>;
pub(super) type TableCloseMenuCb<S> = Rc<dyn Fn(&mut S, &mut Tx)>;
pub(super) type TableHoverOpCb<S> = Rc<dyn Fn(&mut S, Option<TableOp>, &mut Tx)>;
pub(super) type TableApplyOpCb<S> = Rc<dyn Fn(&mut S, Range<BufferOffset>, TableOp, &mut Tx)>;
pub(super) type TableDeleteCb<S> = Rc<dyn Fn(&mut S, Range<BufferOffset>, &mut Tx)>;
pub(super) type TableOpenDefinitionCb<S> =
    Rc<dyn Fn(&mut S, crate::definitions::DefinitionPopover, &mut Tx)>;
pub(super) type TableFollowLinkCb<S> = Rc<dyn Fn(&mut S, &str, &mut Tx)>;
pub(super) type TablePreviewImageCb<S> = Rc<dyn Fn(&mut S, &str, &str, &mut Tx)>;

/// Event callbacks wired by the host view into [`table_island_view`].
pub(crate) struct TableCallbacks<S: 'static> {
    /// The right-hand inspector owns the trigger when visible.
    pub inspector_trigger: bool,
    /// Fired when the user clicks a table cell `(table_range, row, column)`.
    pub on_cell_click: TableCellClickCb<S>,
    /// Fired when the user toggles the floating table actions trigger or right-clicks a cell.
    pub on_toggle_menu: TableToggleMenuCb<S>,
    /// Fired when the menu closes (Escape, outside press, or after selecting an action).
    pub on_close_menu: TableCloseMenuCb<S>,
    /// Fired when a menu item gains/loses hover or keyboard focus for live preview painting.
    pub on_hover_op: TableHoverOpCb<S>,
    /// Fired when an enabled [`TableOp`] is committed from the menu.
    pub on_apply_op: TableApplyOpCb<S>,
    /// Optional handler deleting the entire table as one undoable boundary transaction.
    pub on_delete_table: Option<TableDeleteCb<S>>,
    /// Optional handler opening an anchored footnote/term popover from a table cell.
    pub on_open_definition: Option<TableOpenDefinitionCb<S>>,
    /// Optional handler following a Markdown link on `Cmd/Ctrl+Click` inside a non-active cell.
    pub on_follow_link: Option<TableFollowLinkCb<S>>,
    /// Optional handler opening the card-style image preview when clicking a table-cell image.
    pub on_preview_image: Option<TablePreviewImageCb<S>>,
}

/// Live projected text, inline spans, caret, IME preedit, and highlights for the
/// single table cell currently containing the editor's caret/selection.
pub(crate) struct ActiveCellDisplay {
    /// Active `(row, column)` cell (`0` = header row).
    pub cell: (usize, usize),
    /// Projected visible text (including any revealed inline delimiters and IME preedit).
    pub text: String,
    /// Styled inline spans derived from CST runs and IME preedit.
    pub spans: Vec<Span>,
    /// Strikethrough byte ranges.
    pub strikes: Vec<(usize, usize, Option<Color>)>,
    /// Superscript / subscript vertical baseline offsets.
    pub baseline_offsets: Vec<(Range<usize>, f32)>,
    /// Keycap or inline box decorations (e.g. `<kbd>`).
    pub span_boxes: Vec<(Range<usize>, rune::SpanBox)>,
    /// Zero-width inline anchors (e.g. for live floating `$math$` edit micro-popovers).
    pub inline_anchors: Vec<(usize, f32, El)>,
    /// Caret byte offset within `text`, if inside this cell.
    pub caret_at: Option<usize>,
    /// Selection, find-match, inline-code, diagnostic, and agent highlights.
    pub highlights: Vec<(Range<usize>, Color)>,
    /// Caret mount and blink display state for this active table cell.
    pub caret: crate::view::CaretDisplay,
    /// Stable leaf-compatible element key (`leaf-{start}-{end}-{idx}`) for pointer offset hits.
    pub leaf_key: String,
}

/// Computed stateless adaptive column geometry for a 2D table card.
#[derive(Clone, Debug)]
pub(super) struct AdaptiveTableLayout {
    /// Allocated logical width per column (exposed for unit tests).
    #[cfg(test)]
    pub col_widths: Vec<f32>,
    /// Grid tracks aligned 1:1 with `col_widths`.
    pub tracks: Vec<GridTrack>,
    /// Final width of the framed table card (content-hugging when narrow, page-fit when wide).
    pub card_width: f32,
    /// Total inner grid width (`> avail_w` only when `wide == true`).
    pub grid_width: f32,
    /// Whether horizontal scrolling is required (only when even compact readable floors exceed `avail_w`).
    pub wide: bool,
}

/// Renders an interactive, accessible 2D CST-backed GFM table with adaptive card
/// layout, cell click & right-click menu entry, live geometric preview bars,
/// and anchored [`rune_kit::Menu`] mounted in `overlay_layer`.
#[cfg(test)]
#[must_use]
pub(crate) fn table_island_view<S: 'static>(
    model: &TableModel,
    menu_state: &TableMenuState,
    theme: WorkbenchTheme,
    callbacks: TableCallbacks<S>,
    overlay_layer: &mut Vec<El>,
) -> El {
    table_island_view_configured(model, menu_state, theme, callbacks, overlay_layer, true)
}

/// Renders an interactive 2D CST-backed GFM table, optionally omitting the
/// structural row/column operations toolbar when `table_operations` is disabled.
#[cfg(test)]
#[must_use]
pub(crate) fn table_island_view_configured<S: 'static>(
    model: &TableModel,
    menu_state: &TableMenuState,
    theme: WorkbenchTheme,
    callbacks: TableCallbacks<S>,
    overlay_layer: &mut Vec<El>,
    show_ops_menu: bool,
) -> El {
    table_island_view_with_edit(
        model.clone(),
        [680., 720.],
        menu_state,
        theme,
        callbacks,
        Some(overlay_layer),
        show_ops_menu,
        None,
        None,
        None,
        None,
        None,
        None,
    )
}

/// Renders an interactive 2D GFM table that remains a crisp centered 2D card
/// even while the caret or selection is actively editing one cell (`active_edit`).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub(crate) fn table_island_view_with_edit<S: 'static>(
    model: TableModel,
    viewport: [f32; 2],
    menu_state: &TableMenuState,
    theme: WorkbenchTheme,
    callbacks: TableCallbacks<S>,
    overlay_layer: Option<&mut Vec<El>>,
    show_ops_menu: bool,
    active_edit: Option<&ActiveCellDisplay>,
    math_ctx: Option<TableMathContext<'_>>,
    media_ctx: Option<TableMediaContext<'_>>,
    footnotes: Option<&Rc<pica_markdown::FootnoteIndex>>,
    stylesheet: Option<&DocumentStyleSheet>,
    selection: Option<&Range<BufferOffset>>,
) -> El {
    let fallback_sheet;
    let sheet = match stylesheet {
        Some(s) => s,
        None => {
            fallback_sheet = DocumentStyleSheet::resolve(
                theme,
                &pica_settings::TypographySettings::default(),
                &pica_settings::SyntaxStylesSettings::default(),
            );
            &fallback_sheet
        }
    };
    let columns = model.columns.max(1);
    let rows = model.rows();
    let table_key = model.element_key().to_owned();
    let menu_key = format!("{table_key}-actions");
    let is_open = menu_state.is_open_for(&model.range);
    let active_cell = active_edit
        .map(|edit| edit.cell)
        .or_else(|| menu_state.active_cell_for(&model.range));
    let preview_op = menu_state.hovered_op_for(&model.range);

    let card_border = if is_open {
        theme.accent.alpha(0.58)
    } else if active_cell.is_some() {
        theme.accent.alpha(0.45)
    } else {
        theme.rule.alpha(if theme.dark { 0.48 } else { 0.56 })
    };
    let card_radius = sheet.table.radius.max(8.0);
    let layout = compute_adaptive_table_layout(&model, viewport[0], sheet);
    let wide = layout.wide;

    let mut grid = col().w_full();
    if wide {
        grid = grid.min_w(layout.grid_width);
    }

    if matches!(preview_op, Some(TableOp::InsertRow { at: 0 })) {
        grid = grid.child(insert_row_bar(&table_key, 0, theme));
    }

    // Mount open `rune_kit::Menu` overlay when rendering non-virtualized documents.
    if show_ops_menu
        && is_open
        && let Some(layer) = overlay_layer
    {
        let ref_cell = active_cell.unwrap_or((0, 0));
        mount_table_menu_overlay(
            &model,
            &menu_key,
            ref_cell,
            show_ops_menu,
            preview_op,
            theme,
            &callbacks,
            layer,
        );
    }

    let action_bar = (show_ops_menu && !callbacks.inspector_trigger).then(|| {
        let ref_cell = active_cell.unwrap_or((0, 0));
        build_table_action_bar(
            &model,
            &table_key,
            &menu_key,
            ref_cell,
            is_open,
            active_cell.is_some() || is_open,
            theme,
            &callbacks,
        )
    });

    let data = TableRows {
        model,
        tracks: layout.tracks,
        active: active_cell,
        preview: preview_op.cloned(),
        theme,
        sheet: *sheet,
        math: math_ctx.map(|c| (c.store.clone(), c.scale)),
        media: media_ctx.map(|c| (c.store.clone(), c.doc_rel.to_owned())),
        footnotes: footnotes.cloned(),
        selection: selection.cloned(),
        callbacks,
    };
    let mut header_row = build_row(&data, 0, active_edit);
    if data.model.body.len() >= 6 {
        header_row = header_row.sticky_top(0.0).stuck_shadow(rune::Shadow {
            x: 0.0,
            y: 1.0,
            blur: 4.0,
            spread: 0.0,
            color: Color::BLACK.alpha(if theme.dark { 0.28 } else { 0.08 }),
            inset: false,
        });
    }
    grid = grid.child(header_row);
    grid = data.append(grid, active_edit);

    if matches!(preview_op, Some(TableOp::InsertRow { at }) if *at >= rows) {
        grid = grid.child(insert_row_bar(&table_key, rows, theme));
    }

    // Keep `{table_key}-grid-frame` permanently mounted around `grid` so crossing
    // viewport thresholds preserves keyed paths cleanly. Mount `{table_key}-scroll`
    // as a non-interactive overlay rect only when `wide` so Find-in-table centering
    // targets bounded scroll containers only.
    let scroll_shell = el()
        .key(format!("{table_key}-grid-frame"))
        .motion(rune::Spring::NONE)
        .w_full()
        .min_w(0.0);
    let grid = if wide {
        if rows > super::body::EAGER_ROWS + 1 {
            scroll_shell
                .h((viewport[1] * 0.55).clamp(220., 620.))
                .scroll_xy()
                .child(grid)
        } else {
            scroll_shell.scroll_x().child(grid)
        }
    } else {
        scroll_shell.child(grid)
    };

    let mut table_col = col()
        .key(table_key.clone())
        .motion(rune::Spring::NONE)
        .role("table")
        .label(crate::i18n::tr_fmt!("a11y.table", rows => rows, columns => columns))
        .row_count(rows)
        .column_count(columns)
        .w_full()
        .fill(sheet.table.background.unwrap_or(theme.paper))
        .border(1.0, card_border)
        .radius(card_radius)
        .clip_rounded(card_radius)
        .child(grid);
    if wide {
        table_col = table_col.child(
            el().key(format!("{table_key}-scroll"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .a11y_hidden(),
        );
    }

    let mut card_shell = col()
        .key(format!("table-card-{table_key}"))
        .motion(rune::Spring::NONE)
        .hover_group()
        .hover_delays(Duration::ZERO, Duration::from_millis(140));
    card_shell = if wide {
        card_shell.w_full().min_w(0.0)
    } else {
        card_shell.w(layout.card_width).max_w(viewport[0].max(88.0))
    };
    if action_bar.is_some() {
        card_shell = card_shell.pt(25.0);
    }
    card_shell = card_shell.child(table_col);
    if let Some(bar) = action_bar {
        card_shell = card_shell.child(bar.pin(Some(0.0), Some(0.0), Some(0.0), None));
    }

    col()
        .key(format!("table-wrap-{table_key}"))
        .motion(rune::Spring::NONE)
        .w_full()
        .min_w(0.0)
        .items_center()
        .child(card_shell)
}

/// Mounts only the open `rune_kit::Menu` overlay for `model` (used by virtualized
/// documents where individual row builders do not own the top-level `overlays` vector).
#[allow(clippy::too_many_arguments)]
pub(crate) fn mount_active_table_menu_overlay<S: 'static>(
    model: &TableModel,
    menu_state: &TableMenuState,
    show_ops_menu: bool,
    theme: WorkbenchTheme,
    callbacks: &TableCallbacks<S>,
    overlay_layer: &mut Vec<El>,
) {
    if !menu_state.is_open_for(&model.range) {
        return;
    }
    let table_key = model.element_key();
    let menu_key = format!("{table_key}-actions");
    let ref_cell = menu_state.active_cell_for(&model.range).unwrap_or((0, 0));
    let preview_op = menu_state.hovered_op_for(&model.range);
    mount_table_menu_overlay(
        model,
        &menu_key,
        ref_cell,
        show_ops_menu,
        preview_op,
        theme,
        callbacks,
        overlay_layer,
    );
}

pub(super) fn insert_row_bar(table_key: &str, at: usize, theme: WorkbenchTheme) -> El {
    el().key(format!("{table_key}-preview-insert-row-{at}"))
        .w_full()
        .h(INSERT_PREVIEW_BAR_PT)
        .fill(theme.accent)
        .a11y_hidden()
}

/// Estimates natural cell pixel width from visible characters, inline math, and images.
fn estimate_cell_content_px(
    text: &str,
    math: &[CellMathSpan],
    images: &[CellImageSpan],
    font_size: f32,
    is_header: bool,
) -> f32 {
    let scale = if is_header {
        font_size * 1.05
    } else {
        font_size
    };
    let mut best_line = 0.0_f32;
    for line in text.split('\n') {
        let mut w = 0.0_f32;
        for ch in line.chars() {
            let factor = if (ch as u32) >= 0x1100 {
                1.04
            } else if matches!(
                ch,
                'i' | 'l' | 'I' | '|' | '!' | '.' | ',' | ':' | ';' | '\'' | ' '
            ) {
                0.38
            } else if matches!(ch, 'W' | 'M' | '@' | '%' | '#') {
                0.82
            } else if ch.is_ascii_uppercase() {
                0.68
            } else {
                0.57
            };
            w += factor * scale;
        }
        best_line = best_line.max(w);
    }
    if !math.is_empty() {
        let math_floor: f32 = math
            .iter()
            .map(|m| (m.source.chars().count().max(2) as f32 * 0.56 * scale + 10.0).max(32.0))
            .sum();
        best_line = best_line.max(math_floor);
    }
    if !images.is_empty() {
        let img_w: f32 = images
            .iter()
            .map(|img| img.width_px.unwrap_or(72).clamp(36, 160) as f32 + 6.0)
            .sum();
        best_line = best_line.max(img_w);
    }
    best_line
}

/// Computes stateless smart adaptive column widths and card sizing:
///
/// 1. **Content-hugging (`total_natural <= inner_avail`)**: the table card
///    shrinks to frame its content cleanly and centers inside the document
///    column instead of stretching full-width with empty whitespace.
/// 2. **Fit-to-page wrap (`total_min <= inner_avail < total_natural`)**:
///    short columns keep their exact natural width while remaining page width
///    is distributed across long text columns via damped water-filling so they
///    wrap inside the page with **zero horizontal scrolling**.
/// 3. **Ultra-wide fallback (`total_min > inner_avail`)**: activates bounded
///    horizontal scrolling only when column count genuinely exceeds compact
///    readable floors.
pub(super) fn compute_adaptive_table_layout(
    model: &TableModel,
    viewport_w: f32,
    sheet: &DocumentStyleSheet,
) -> AdaptiveTableLayout {
    let cols = model.columns.max(1);
    let avail_w = if viewport_w.is_finite() && viewport_w >= 88.0 {
        viewport_w
    } else {
        680.0
    };
    let border_w = 2.0_f32;
    let inner_avail = (avail_w - border_w).max(86.0);
    let cell_px = sheet.table.padding_x.max(8.0);
    let h_pad = cell_px * 2.0 + 8.0;
    let header_size = sheet.table_header_font.size;
    let body_size = sheet.table_body_font.size;

    let mut max_px = vec![0.0_f32; cols];
    let mut sum_px = vec![0.0_f32; cols];
    let mut count_nonempty = vec![0_u32; cols];

    for c in 0..cols {
        let cell = model.header.get(c).map_or("", String::as_str);
        let math = model.header_math.get(c).map_or(&[][..], Vec::as_slice);
        let imgs = model.header_images.get(c).map_or(&[][..], Vec::as_slice);
        let px = estimate_cell_content_px(cell, math, imgs, header_size, true);
        if px > 0.0 {
            max_px[c] = max_px[c].max(px);
            sum_px[c] += px;
            count_nonempty[c] += 1;
        }
    }
    for (r_idx, row_cells) in model.body.iter().enumerate() {
        let row_math = model.body_math.get(r_idx);
        let row_imgs = model.body_images.get(r_idx);
        for c in 0..cols {
            let cell = row_cells.get(c).map_or("", String::as_str);
            let math = row_math
                .and_then(|r| r.get(c))
                .map_or(&[][..], Vec::as_slice);
            let imgs = row_imgs
                .and_then(|r| r.get(c))
                .map_or(&[][..], Vec::as_slice);
            let px = estimate_cell_content_px(cell, math, imgs, body_size, false);
            if px > 0.0 {
                max_px[c] = max_px[c].max(px);
                sum_px[c] += px;
                count_nonempty[c] += 1;
            }
        }
    }

    let floor_cap = match cols {
        1..=3 => 112.0_f32,
        4 => 96.0_f32,
        5 => 84.0_f32,
        _ => 72.0_f32,
    };
    let mut natural_w = Vec::with_capacity(cols);
    let mut min_w = Vec::with_capacity(cols);
    let mut typical_w = Vec::with_capacity(cols);
    for c in 0..cols {
        let avg = if count_nonempty[c] > 0 {
            sum_px[c] / count_nonempty[c] as f32
        } else {
            0.0
        };
        let nat = (max_px[c] + h_pad).max(52.0);
        let typ = (avg * 0.45 + max_px[c] * 0.55 + h_pad).max(52.0);
        let floor = nat.min(floor_cap).max(48.0);
        natural_w.push(nat);
        typical_w.push(typ);
        min_w.push(floor);
    }

    let total_natural: f32 = natural_w.iter().sum();
    let total_min: f32 = min_w.iter().sum();

    if total_natural <= inner_avail {
        // Regime 1: Snug content-hugging card centered in the page.
        let mut col_widths = natural_w;
        let min_card_inner = 86.0_f32.min(inner_avail);
        let sum_now: f32 = col_widths.iter().sum();
        if sum_now < min_card_inner && sum_now > 0.0 {
            let scale = min_card_inner / sum_now;
            for w in &mut col_widths {
                *w *= scale;
            }
        }
        let grid_width: f32 = col_widths.iter().sum();
        let card_width = (grid_width + border_w).min(avail_w);
        let tracks = col_widths
            .iter()
            .map(|&w| GridTrack::new(0.0, w.max(1.0)))
            .collect();
        return AdaptiveTableLayout {
            #[cfg(test)]
            col_widths,
            tracks,
            card_width,
            grid_width,
            wide: false,
        };
    }

    if total_min <= inner_avail {
        // Regime 2: Fit-to-page smart wrap (zero horizontal scroll).
        // Water-fill remaining budget proportionally across unsaturated columns
        // so short columns keep their exact natural width and long columns share
        // remaining page space smoothly.
        let mut col_widths = min_w.clone();
        let mut remaining = (inner_avail - total_min).max(0.0);
        for _ in 0..cols {
            if remaining <= 0.25 {
                break;
            }
            let mut weights = vec![0.0_f32; cols];
            let mut weight_sum = 0.0_f32;
            for c in 0..cols {
                if col_widths[c] + 0.5 < natural_w[c] {
                    let excess = (typical_w[c] - min_w[c]).max(8.0);
                    let w = excess.powf(0.75);
                    weights[c] = w;
                    weight_sum += w;
                }
            }
            if weight_sum <= 0.0 {
                break;
            }
            let mut spent = 0.0_f32;
            let mut hit_cap = false;
            for c in 0..cols {
                if weights[c] <= 0.0 {
                    continue;
                }
                let share = remaining * (weights[c] / weight_sum);
                let room = (natural_w[c] - col_widths[c]).max(0.0);
                if share >= room {
                    col_widths[c] = natural_w[c];
                    spent += room;
                    hit_cap = true;
                } else {
                    col_widths[c] += share;
                    spent += share;
                }
            }
            remaining = (remaining - spent).max(0.0);
            if !hit_cap {
                break;
            }
        }
        let tracks = col_widths
            .iter()
            .map(|&w| GridTrack::new(0.0, w.max(1.0)))
            .collect();
        return AdaptiveTableLayout {
            #[cfg(test)]
            col_widths,
            tracks,
            card_width: avail_w,
            grid_width: inner_avail,
            wide: false,
        };
    }

    // Regime 3: Ultra-wide fallback (many columns exceed even compact floors).
    let mut col_widths = Vec::with_capacity(cols);
    let mut grid_width = 0.0_f32;
    for c in 0..cols {
        let extra = ((natural_w[c] - min_w[c]).max(0.0).sqrt() * 3.5).min(110.0);
        let w = min_w[c] + extra;
        grid_width += w;
        col_widths.push(w);
    }
    let tracks = col_widths
        .iter()
        .map(|&w| GridTrack::new(w, w.max(1.0)))
        .collect();
    AdaptiveTableLayout {
        #[cfg(test)]
        col_widths,
        tracks,
        card_width: avail_w,
        grid_width,
        wide: true,
    }
}
