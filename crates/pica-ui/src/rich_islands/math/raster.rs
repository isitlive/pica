//! Direct RaTeX layout and `tiny-skia` glyph-outline math rasterizer.

use std::fmt;
use std::sync::{Arc, OnceLock};

use ab_glyph::{Font, FontRef, FontVec, GlyphId, OutlineCurve};
use pica_export::tiny_skia::{
    FillRule, LineCap, LineJoin, Mask, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform,
};
use ratex_font::FontId;
use ratex_font_loader::{OutlineSourceId, ParsedFontSet, SystemFontResolver, outline_cache};
use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_types::color::Color as RatexColor;
use ratex_types::display_item::{DisplayItem, DisplayList};
use ratex_types::math_style::MathStyle;
use ratex_types::path_command::PathCommand;
use rune::color::srgb_encode;
use rune::{Color, Pixels};

use crate::rich_islands::async_store::unpremultiply_rgba;

use super::extract::MathError;
use super::*;

/// Process-wide shared system Unicode/CJK/Emoji font resolver so large system
/// fonts (e.g., 23 MiB `Arial Unicode.ttf`) are discovered and parsed once across
/// all math worker threads instead of once per thread.
pub(super) static SHARED_SYSTEM_FONTS: OnceLock<Arc<SystemFontResolver>> = OnceLock::new();

#[must_use]
pub(super) fn shared_system_fonts() -> &'static Arc<SystemFontResolver> {
    SHARED_SYSTEM_FONTS.get_or_init(|| Arc::new(SystemFontResolver::new()))
}

const KATEX_FONT_COUNT: usize = 19;

const ALL_KATEX_FONTS: [FontId; KATEX_FONT_COUNT] = [
    FontId::MainRegular,
    FontId::MainBold,
    FontId::MainItalic,
    FontId::MainBoldItalic,
    FontId::MathItalic,
    FontId::MathBoldItalic,
    FontId::AmsRegular,
    FontId::CaligraphicRegular,
    FontId::FrakturRegular,
    FontId::FrakturBold,
    FontId::SansSerifRegular,
    FontId::SansSerifBold,
    FontId::SansSerifItalic,
    FontId::ScriptRegular,
    FontId::TypewriterRegular,
    FontId::Size1Regular,
    FontId::Size2Regular,
    FontId::Size3Regular,
    FontId::Size4Regular,
];

#[inline]
const fn katex_font_slot(font_id: FontId) -> Option<usize> {
    match font_id {
        FontId::MainRegular => Some(0),
        FontId::MainBold => Some(1),
        FontId::MainItalic => Some(2),
        FontId::MainBoldItalic => Some(3),
        FontId::MathItalic => Some(4),
        FontId::MathBoldItalic => Some(5),
        FontId::AmsRegular => Some(6),
        FontId::CaligraphicRegular => Some(7),
        FontId::FrakturRegular => Some(8),
        FontId::FrakturBold => Some(9),
        FontId::SansSerifRegular => Some(10),
        FontId::SansSerifBold => Some(11),
        FontId::SansSerifItalic => Some(12),
        FontId::ScriptRegular => Some(13),
        FontId::TypewriterRegular => Some(14),
        FontId::Size1Regular => Some(15),
        FontId::Size2Regular => Some(16),
        FontId::Size3Regular => Some(17),
        FontId::Size4Regular => Some(18),
        _ => None,
    }
}

type CachedOutlineCell = OnceLock<Option<Arc<[OutlineCurve]>>>;

/// Per-slot lock-free glyph outline table for one embedded KaTeX font.
struct KatexOutlineSlot {
    source_id: OutlineSourceId,
    units_per_em: f32,
    outlines: Box<[CachedOutlineCell]>,
}

impl KatexOutlineSlot {
    fn from_font(font: &FontVec, source_id: OutlineSourceId) -> Self {
        let units_per_em = font.units_per_em().unwrap_or(1000.0);
        let glyph_count = font.glyph_count().min(2048);
        let mut outlines = Vec::with_capacity(glyph_count);
        for _ in 0..glyph_count {
            outlines.push(OnceLock::new());
        }
        Self {
            source_id,
            units_per_em,
            outlines: outlines.into_boxed_slice(),
        }
    }
}

/// Process-lifetime table of all 19 embedded KaTeX fonts and their lock-free
/// per-glyph `OnceLock` outline caches so concurrent math workers never rebuild
/// per-formula `HashMap`s or contend on a global `RwLock` for KaTeX glyphs.
pub(super) struct EmbeddedKatexTable {
    parsed: ParsedFontSet,
    slots: [Option<KatexOutlineSlot>; KATEX_FONT_COUNT],
}

impl EmbeddedKatexTable {
    fn load() -> Result<Self, String> {
        let probe_items: Vec<DisplayItem> = ALL_KATEX_FONTS
            .iter()
            .map(|id| DisplayItem::GlyphPath {
                x: 0.0,
                y: 0.0,
                scale: 1.0,
                font: id.as_str().to_owned(),
                char_code: u32::from(b'x'),
                color: RatexColor::BLACK,
            })
            .collect();
        let parsed = ratex_font_loader::load_fonts_for_items_parsed("", &probe_items)?;
        let mut slots: [Option<KatexOutlineSlot>; KATEX_FONT_COUNT] = std::array::from_fn(|_| None);
        for (id, font, source_id) in parsed.iter_with_source() {
            if let Some(slot) = katex_font_slot(*id) {
                slots[slot] = Some(KatexOutlineSlot::from_font(font, source_id));
            }
        }
        Ok(Self { parsed, slots })
    }

    #[inline]
    fn get(&self, font_id: FontId) -> Option<(&FontVec, &KatexOutlineSlot)> {
        let slot = katex_font_slot(font_id).and_then(|idx| self.slots[idx].as_ref())?;
        let font = self.parsed.get(&font_id)?;
        Some((font, slot))
    }

    #[inline]
    fn cached_outline(
        &self,
        font_id: FontId,
        font: &FontVec,
        slot: &KatexOutlineSlot,
        glyph_id: GlyphId,
    ) -> Option<Arc<[OutlineCurve]>> {
        let idx = usize::from(glyph_id.0);
        if let Some(cell) = slot.outlines.get(idx) {
            return cell
                .get_or_init(|| {
                    font.outline(glyph_id)
                        .map(|o| Arc::<[OutlineCurve]>::from(o.curves))
                })
                .clone();
        }
        outline_cache::get_or_compute_outline_fontvec(font_id, font, slot.source_id, glyph_id)
    }
}

static EMBEDDED_KATEX_FONTS: OnceLock<Result<EmbeddedKatexTable, String>> = OnceLock::new();

pub(super) fn shared_katex_fonts() -> Result<&'static EmbeddedKatexTable, MathError> {
    EMBEDDED_KATEX_FONTS
        .get_or_init(EmbeddedKatexTable::load)
        .as_ref()
        .map_err(|e| MathError::Raster(e.clone()))
}

pub(super) fn color_to_srgb_bytes(color: Color) -> [u8; 4] {
    let channel = |linear: f32| (srgb_encode(linear.clamp(0.0, 1.0)) * 255.0).round() as u8;
    let alpha = (color.a.clamp(0.0, 1.0) * 255.0).round() as u8;
    [channel(color.r), channel(color.g), channel(color.b), alpha]
}

pub(super) fn layout_math(
    source: &str,
    display: bool,
    color: [u8; 4],
) -> Result<DisplayList, MathError> {
    let ast = ratex_parser::parse(source).map_err(|err| MathError::Parse(err.to_string()))?;
    let style = if display {
        MathStyle::Display
    } else {
        MathStyle::Text
    };
    let [r, g, b, a] = color.map(|c| f32::from(c) / 255.0);
    let layout_options = LayoutOptions::default()
        .with_style(style)
        .with_color(RatexColor::new(r, g, b, a));
    let boxed = layout(&ast, &layout_options);
    validate_layout(&boxed).map_err(MathError::Layout)?;
    Ok(to_display_list(&boxed))
}

pub(super) fn exceeds_pixel_budget(width_px: f32, height_px: f32) -> bool {
    !width_px.is_finite()
        || !height_px.is_finite()
        || width_px > MAX_SIDE_PX
        || height_px > MAX_SIDE_PX
        || f64::from(width_px) * f64::from(height_px) > MAX_PIXELS
}

/// A rasterized formula ready to paint as native Rune [`Pixels`].
#[derive(Clone)]
pub(crate) struct MathRaster {
    /// Decoded straight-alpha RGBA pixels ready for direct GPU atlas upload.
    pub pixels: Pixels,
    /// Logical width in points (`px_w / scale` for exact 1:1 texel mapping).
    pub width: f32,
    /// Logical height in points (`px_h / scale` for exact 1:1 texel mapping).
    pub height: f32,
    /// Baseline offset from top in logical points.
    pub baseline: f32,
    /// Decoded CPU byte cost accounted against [`MAX_CACHE_BYTES`].
    pub cost: usize,
}

impl fmt::Debug for MathRaster {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MathRaster")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("baseline", &self.baseline)
            .field("cost", &self.cost)
            .finish()
    }
}

/// Typesets and rasterizes `source` directly into [`MathRaster`] (`tiny-skia` → `Pixels`)
/// in a single pass with size, pixel-budget, and panic guards.
pub(crate) fn rasterize_math_direct(
    source: &str,
    display: bool,
    font_size: f32,
    color: [u8; 4],
    scale: f32,
) -> Result<MathRaster, MathError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(MathError::TooLong {
            len: source.len(),
            max: MAX_SOURCE_BYTES,
        });
    }
    if source.trim().is_empty() {
        return Err(MathError::Empty);
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rasterize_math_direct_unguarded(source, display, font_size, color, scale)
    }))
    .unwrap_or(Err(MathError::Internal))
}

#[inline]
fn ratex_color_rgba8(color: &RatexColor) -> [u8; 4] {
    [
        (color.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (color.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (color.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (color.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

/// Checks whether every item in `items` uses the exact same RGBA8 color and
/// contains no stroked paths, enabling the 1-byte-per-pixel A8 `tiny_skia::Mask`
/// rasterization fast path (4× smaller working buffer + zero `unpremultiply_rgba`
/// divisions).
fn monochrome_fill_color(items: &[DisplayItem]) -> Option<[u8; 4]> {
    let mut uniform: Option<[u8; 4]> = None;
    for item in items {
        let rgba = match item {
            DisplayItem::GlyphPath { color, .. }
            | DisplayItem::Line { color, .. }
            | DisplayItem::Rect { color, .. } => ratex_color_rgba8(color),
            DisplayItem::Path { fill, color, .. } => {
                if !*fill {
                    return None;
                }
                ratex_color_rgba8(color)
            }
        };
        match uniform {
            None => uniform = Some(rgba),
            Some(prev) if prev != rgba => return None,
            Some(_) => {}
        }
    }
    uniform
}

fn fill_mask_rect(mask: &mut Mask, rect: Rect) {
    let path = PathBuilder::from_rect(rect);
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
}

fn tint_alpha_mask_to_straight_rgba(mask: &Mask, [r, g, b, base_a]: [u8; 4]) -> Vec<u8> {
    let alpha = mask.data();
    let mut rgba = vec![0u8; alpha.len() * 4];
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    if base_a == 255 {
        for (a, dst) in alpha.iter().copied().zip(pixels.iter_mut()) {
            if a != 0 {
                *dst = [r, g, b, a];
            }
        }
    } else if base_a > 0 {
        let ba = u16::from(base_a);
        for (a, dst) in alpha.iter().copied().zip(pixels.iter_mut()) {
            if a != 0 {
                let out_a = ((u16::from(a) * ba + 127) / 255) as u8;
                if out_a != 0 {
                    *dst = [r, g, b, out_a];
                }
            }
        }
    }
    rgba
}

pub(super) fn rasterize_math_direct_unguarded(
    source: &str,
    display: bool,
    font_size: f32,
    color: [u8; 4],
    scale: f32,
) -> Result<MathRaster, MathError> {
    let list = layout_math(source, display, color)?;
    let em_pt = font_size.max(1.0);
    let scale = scale.clamp(0.5, 4.0);
    let logical_w = (list.width * f64::from(em_pt)) as f32 + 2.0 * RASTER_MARGIN_PT;
    let logical_h = ((list.height + list.depth) * f64::from(em_pt)) as f32 + 2.0 * RASTER_MARGIN_PT;
    let width_px = (logical_w * scale).ceil();
    let height_px = (logical_h * scale).ceil();
    if exceeds_pixel_budget(width_px, height_px) {
        return Err(MathError::Layout(format!(
            "the formula would be {width_px:.0} by {height_px:.0} pixels"
        )));
    }
    let px_w = width_px.max(1.0) as u32;
    let px_h = height_px.max(1.0) as u32;

    let katex_fonts = shared_katex_fonts()?;
    let em_px = em_pt * scale;
    let margin_px = RASTER_MARGIN_PT * scale;
    let canvas_w = px_w as f32;
    let canvas_h = px_h as f32;

    let straight = if let Some(mono_rgba) = monochrome_fill_color(&list.items) {
        // Monochrome fast path: rasterize into an A8 mask (1 byte/pixel) and tint
        // directly to straight-alpha RGBA8 without premultiplication or division.
        let mut mask = Mask::new(px_w, px_h).ok_or_else(|| {
            MathError::Raster(format!("failed to allocate {px_w}x{px_h} alpha mask"))
        })?;
        for item in &list.items {
            match item {
                DisplayItem::GlyphPath {
                    x,
                    y,
                    scale: g_scale,
                    font,
                    char_code,
                    ..
                } => {
                    let gx = margin_px + (*x as f32) * em_px;
                    let gy = margin_px + (*y as f32) * em_px;
                    let glyph_em = (*g_scale as f32) * em_px;
                    if let Some(path) =
                        build_glyph_path_cached(gx, gy, glyph_em, font, *char_code, katex_fonts)
                    {
                        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
                    }
                }
                DisplayItem::Line {
                    x,
                    y,
                    width,
                    thickness,
                    dashed,
                    ..
                } => {
                    let lx = margin_px + (*x as f32) * em_px;
                    let lw = (*width as f32) * em_px;
                    let lh = ((*thickness as f32) * em_px).max(1.0);
                    let ly = margin_px + (*y as f32) * em_px - lh * 0.5;
                    let x0 = lx.max(0.0);
                    let x1 = (lx + lw).min(canvas_w);
                    let y0 = ly.max(0.0);
                    let y1 = (ly + lh).min(canvas_h);
                    if x1 <= x0 || y1 <= y0 {
                        continue;
                    }
                    if *dashed {
                        let dash = (lh * 3.0).max(2.0);
                        let period = dash * 2.0;
                        let start_k = ((x0 - lx) / period).floor().max(0.0);
                        let mut cx = lx + start_k * period;
                        for _ in 0..MAX_DASHES {
                            if cx >= x1 {
                                break;
                            }
                            let seg0 = cx.max(x0);
                            let seg1 = (cx + dash).min(x1);
                            if seg1 > seg0
                                && let Some(rect) = Rect::from_xywh(seg0, y0, seg1 - seg0, y1 - y0)
                            {
                                fill_mask_rect(&mut mask, rect);
                            }
                            cx += period;
                        }
                    } else if let Some(rect) = Rect::from_xywh(x0, y0, x1 - x0, y1 - y0) {
                        fill_mask_rect(&mut mask, rect);
                    }
                }
                DisplayItem::Rect {
                    x,
                    y,
                    width,
                    height,
                    ..
                } => {
                    let rx = margin_px + (*x as f32) * em_px;
                    let ry = margin_px + (*y as f32) * em_px;
                    let rw = (*width as f32) * em_px;
                    let rh = (*height as f32) * em_px;
                    let x0 = rx.max(0.0);
                    let y0 = ry.max(0.0);
                    let x1 = (rx + rw).min(canvas_w);
                    let y1 = (ry + rh).min(canvas_h);
                    if x1 > x0
                        && y1 > y0
                        && let Some(rect) = Rect::from_xywh(x0, y0, x1 - x0, y1 - y0)
                    {
                        fill_mask_rect(&mut mask, rect);
                    }
                }
                DisplayItem::Path { x, y, commands, .. } => {
                    if let Some(path) = build_display_path(
                        margin_px + (*x as f32) * em_px,
                        margin_px + (*y as f32) * em_px,
                        em_px,
                        commands,
                    ) {
                        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
                    }
                }
            }
        }
        tint_alpha_mask_to_straight_rgba(&mask, mono_rgba)
    } else {
        let mut pixmap = Pixmap::new(px_w, px_h)
            .ok_or_else(|| MathError::Raster(format!("failed to allocate {px_w}x{px_h} pixmap")))?;
        for item in &list.items {
            match item {
                DisplayItem::GlyphPath {
                    x,
                    y,
                    scale: g_scale,
                    font,
                    char_code,
                    color,
                } => {
                    let gx = margin_px + (*x as f32) * em_px;
                    let gy = margin_px + (*y as f32) * em_px;
                    let glyph_em = (*g_scale as f32) * em_px;
                    if let Some(path) =
                        build_glyph_path_cached(gx, gy, glyph_em, font, *char_code, katex_fonts)
                    {
                        let paint = ratex_paint(color);
                        pixmap.fill_path(
                            &path,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                DisplayItem::Line {
                    x,
                    y,
                    width,
                    thickness,
                    color,
                    dashed,
                } => {
                    let lx = margin_px + (*x as f32) * em_px;
                    let lw = (*width as f32) * em_px;
                    let lh = ((*thickness as f32) * em_px).max(1.0);
                    let ly = margin_px + (*y as f32) * em_px - lh * 0.5;
                    let x0 = lx.max(0.0);
                    let x1 = (lx + lw).min(canvas_w);
                    let y0 = ly.max(0.0);
                    let y1 = (ly + lh).min(canvas_h);
                    if x1 <= x0 || y1 <= y0 {
                        continue;
                    }
                    let paint = ratex_paint(color);
                    if *dashed {
                        let dash = (lh * 3.0).max(2.0);
                        let period = dash * 2.0;
                        let start_k = ((x0 - lx) / period).floor().max(0.0);
                        let mut cx = lx + start_k * period;
                        for _ in 0..MAX_DASHES {
                            if cx >= x1 {
                                break;
                            }
                            let seg0 = cx.max(x0);
                            let seg1 = (cx + dash).min(x1);
                            if seg1 > seg0
                                && let Some(rect) = Rect::from_xywh(seg0, y0, seg1 - seg0, y1 - y0)
                            {
                                pixmap.fill_rect(rect, &paint, Transform::identity(), None);
                            }
                            cx += period;
                        }
                    } else if let Some(rect) = Rect::from_xywh(x0, y0, x1 - x0, y1 - y0) {
                        pixmap.fill_rect(rect, &paint, Transform::identity(), None);
                    }
                }
                DisplayItem::Rect {
                    x,
                    y,
                    width,
                    height,
                    color,
                } => {
                    let rx = margin_px + (*x as f32) * em_px;
                    let ry = margin_px + (*y as f32) * em_px;
                    let rw = (*width as f32) * em_px;
                    let rh = (*height as f32) * em_px;
                    let x0 = rx.max(0.0);
                    let y0 = ry.max(0.0);
                    let x1 = (rx + rw).min(canvas_w);
                    let y1 = (ry + rh).min(canvas_h);
                    if x1 > x0
                        && y1 > y0
                        && let Some(rect) = Rect::from_xywh(x0, y0, x1 - x0, y1 - y0)
                    {
                        let paint = ratex_paint(color);
                        pixmap.fill_rect(rect, &paint, Transform::identity(), None);
                    }
                }
                DisplayItem::Path {
                    x,
                    y,
                    commands,
                    fill,
                    color,
                } => {
                    if let Some(path) = build_display_path(
                        margin_px + (*x as f32) * em_px,
                        margin_px + (*y as f32) * em_px,
                        em_px,
                        commands,
                    ) {
                        let paint = ratex_paint(color);
                        if *fill {
                            pixmap.fill_path(
                                &path,
                                &paint,
                                FillRule::Winding,
                                Transform::identity(),
                                None,
                            );
                        } else {
                            let stroke = Stroke {
                                width: (1.5 * scale).max(1.0),
                                line_cap: LineCap::Butt,
                                line_join: LineJoin::Miter,
                                ..Stroke::default()
                            };
                            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                        }
                    }
                }
            }
        }
        unpremultiply_rgba(pixmap.take())
    };

    let cost = straight.len();
    let pixels = Pixels::from_rgba(px_w, px_h, straight);
    Ok(MathRaster {
        pixels,
        width: px_w as f32 / scale,
        height: px_h as f32 / scale,
        baseline: RASTER_MARGIN_PT + (list.height * f64::from(em_pt)) as f32,
        cost,
    })
}

fn build_display_path(
    ox: f32,
    oy: f32,
    em_px: f32,
    commands: &[PathCommand],
) -> Option<pica_export::tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    for cmd in commands {
        match *cmd {
            PathCommand::MoveTo { x, y } => {
                pb.move_to(ox + (x as f32) * em_px, oy + (y as f32) * em_px);
            }
            PathCommand::LineTo { x, y } => {
                pb.line_to(ox + (x as f32) * em_px, oy + (y as f32) * em_px);
            }
            PathCommand::QuadTo { x1, y1, x, y } => {
                pb.quad_to(
                    ox + (x1 as f32) * em_px,
                    oy + (y1 as f32) * em_px,
                    ox + (x as f32) * em_px,
                    oy + (y as f32) * em_px,
                );
            }
            PathCommand::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                pb.cubic_to(
                    ox + (x1 as f32) * em_px,
                    oy + (y1 as f32) * em_px,
                    ox + (x2 as f32) * em_px,
                    oy + (y2 as f32) * em_px,
                    ox + (x as f32) * em_px,
                    oy + (y as f32) * em_px,
                );
            }
            PathCommand::Close => pb.close(),
        }
    }
    pb.finish()
}

pub(super) fn ratex_paint(color: &RatexColor) -> Paint<'static> {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    let [r, g, b, a] = ratex_color_rgba8(color);
    paint.set_color_rgba8(r, g, b, a);
    paint
}

pub(super) fn build_glyph_path_cached(
    px: f32,
    py: f32,
    glyph_em: f32,
    font_name: &str,
    char_code: u32,
    katex_fonts: &EmbeddedKatexTable,
) -> Option<pica_export::tiny_skia::Path> {
    let font_id = FontId::parse(font_name).unwrap_or(FontId::MainRegular);
    let ch = ratex_font::katex_ttf_glyph_char(font_id, char_code);

    if let Some((font, slot)) = katex_fonts.get(font_id) {
        let glyph_id = font.glyph_id(ch);
        if glyph_id.0 != 0
            && let Some(curves) = katex_fonts.cached_outline(font_id, font, slot, glyph_id)
            && let Some(path) = curves_to_path(px, py, glyph_em, slot.units_per_em, &curves)
        {
            return Some(path);
        }
    }

    // Fall back through KaTeX MainRegular → CjkRegular → EmojiFallback → CjkFallback.
    if font_id != FontId::MainRegular
        && let Some((main_font, main_slot)) = katex_fonts.get(FontId::MainRegular)
    {
        let main_gid = main_font.glyph_id(ch);
        if main_gid.0 != 0
            && let Some(curves) =
                katex_fonts.cached_outline(FontId::MainRegular, main_font, main_slot, main_gid)
            && let Some(path) = curves_to_path(px, py, glyph_em, main_slot.units_per_em, &curves)
        {
            return Some(path);
        }
    }

    for fallback_id in [
        FontId::CjkRegular,
        FontId::EmojiFallback,
        FontId::CjkFallback,
    ] {
        if let Ok(Some(resolved)) = shared_system_fonts().get(fallback_id) {
            let sys_font: &FontRef<'static> = resolved.font();
            let gid = sys_font.glyph_id(ch);
            if gid.0 != 0
                && let Some(curves) = outline_cache::get_or_compute_outline_with_source_id(
                    fallback_id,
                    sys_font,
                    resolved.source_id(),
                    gid,
                )
            {
                let units_per_em = sys_font.units_per_em().unwrap_or(1000.0);
                let mut em = glyph_em;
                if fallback_id == FontId::EmojiFallback && units_per_em > 0.0 {
                    let actual_advance_em = sys_font.h_advance_unscaled(gid) / units_per_em;
                    if actual_advance_em > 1.01 {
                        em *= 1.0 / actual_advance_em;
                    }
                }
                if let Some(path) = curves_to_path(px, py, em, units_per_em, &curves) {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn curves_to_path(
    px: f32,
    py: f32,
    em: f32,
    units_per_em: f32,
    curves: &[OutlineCurve],
) -> Option<pica_export::tiny_skia::Path> {
    if !units_per_em.is_finite() || units_per_em <= 0.0 {
        return None;
    }
    let scale = em / units_per_em;

    let mut pb = PathBuilder::new();
    let mut last_end: Option<(f32, f32)> = None;
    for curve in curves {
        let (start, end) = match curve {
            OutlineCurve::Line(p0, p1) => (
                (px + p0.x * scale, py - p0.y * scale),
                (px + p1.x * scale, py - p1.y * scale),
            ),
            OutlineCurve::Quad(p0, _, p2) => (
                (px + p0.x * scale, py - p0.y * scale),
                (px + p2.x * scale, py - p2.y * scale),
            ),
            OutlineCurve::Cubic(p0, _, _, p3) => (
                (px + p0.x * scale, py - p0.y * scale),
                (px + p3.x * scale, py - p3.y * scale),
            ),
        };
        let need_move = match last_end {
            None => true,
            Some((lx, ly)) => (lx - start.0).abs() > 0.01 || (ly - start.1).abs() > 0.01,
        };
        if need_move {
            if last_end.is_some() {
                pb.close();
            }
            pb.move_to(start.0, start.1);
        }
        match curve {
            OutlineCurve::Line(_, p1) => {
                pb.line_to(px + p1.x * scale, py - p1.y * scale);
            }
            OutlineCurve::Quad(_, p1, p2) => {
                pb.quad_to(
                    px + p1.x * scale,
                    py - p1.y * scale,
                    px + p2.x * scale,
                    py - p2.y * scale,
                );
            }
            OutlineCurve::Cubic(_, p1, p2, p3) => {
                pb.cubic_to(
                    px + p1.x * scale,
                    py - p1.y * scale,
                    px + p2.x * scale,
                    py - p2.y * scale,
                    px + p3.x * scale,
                    py - p3.y * scale,
                );
            }
        }
        last_end = Some(end);
    }
    if last_end.is_some() {
        pb.close();
    }
    pb.finish()
}
