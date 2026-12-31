//! Card-style interactive image preview overlay (`ImagePreviewState`).
//!
//! Opens when clicking an image inside a Markdown document (in `LiveWysiwyg`,
//! `Reading`, or table cells) and matches Pica's 10pt floating-card design
//! language: centered rounded `theme.paper` card with crisp 1px border, calm
//! backdrop scrim, smooth zoom & pan (`ZoomPan` + `Canvas`), progressive full-
//! resolution raster / dynamic SVG re-rasterization, prev/next document image
//! browsing, copy bitmap, and local file export.

use std::fs::File;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use pica_buffer::BufferOffset;
use pica_media::{Container, MAX_RASTER_DIMENSION, MediaKind, probe_reader};
use pica_workspace::DocumentId;
use rune::{
    Cursor, El, Image, ImageCache, ImageLimits, Key, KeyEvent, Latest, Phase, Pixels, Tx, Waker,
    col, el, icon, row, text,
};
use rune_kit::zoom_pan::{CanvasBounds, ZOOM_STEP, ZoomPanEvent, ZoomPanGeom};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Spinner, WheelMode, ZoomPan,
    glyphs,
};

use crate::i18n::tr;
use crate::rich_islands::svg_raster::{MAX_RASTER_SIDE as SVG_MAX_RASTER_SIDE, rasterize_svg_file};
use crate::rich_islands::{MediaSlot, detect_for_projection, local_destination};
use crate::state::{WinKey, WindowState, WindowView, WorkbenchState};
use crate::theme::{TNUM, WorkbenchTheme};
use crate::view::blocks::object_toolbar::{ICON_COPY_IMAGE, ICON_DELETE_TRASH, ICON_EXPORT_FILE};

use super::actions::{copy_image_to_clipboard, delete_rich_range_in_window};

/// Root dialog key for the floating card-style image preview.
pub(crate) const IMAGE_PREVIEW_DIALOG_KEY: &str = "image-preview-dialog";
/// Full-viewport backdrop scrim key behind the floating image preview card.
pub(crate) const IMAGE_PREVIEW_BACKDROP_KEY: &str = "image-preview-backdrop";
/// Focusable zoom/pan canvas element key inside the image preview card.
pub(crate) const IMAGE_PREVIEW_CANVAS_KEY: &str = "image-preview-canvas";

const PREVIEW_POLL_INTERVAL: Duration = Duration::from_millis(33);
const PREVIEW_MAX_ZOOM: f32 = 8.0;
const SVG_BASE_TARGET_PT: f32 = 1024.0;
const STREAM_ANIMATIONS_OVER_BYTES: u64 = 8 * 1024 * 1024;
const PREVIEW_MAX_PIXELS: u64 = 64 * 1024 * 1024;
const PREVIEW_MAX_ALLOC: u64 = 256 * 1024 * 1024;

/// One image entry available for browsing within the active Markdown document.
#[derive(Clone, Debug)]
pub(crate) struct ImagePreviewItem {
    pub(crate) alt: String,
    pub(crate) destination: String,
    pub(crate) abs_path: Option<PathBuf>,
    pub(crate) node_range: Option<Range<BufferOffset>>,
}

impl ImagePreviewItem {
    #[must_use]
    pub(crate) fn title(&self) -> String {
        let trimmed_alt = self.alt.trim();
        if !trimmed_alt.is_empty() {
            return trimmed_alt.to_owned();
        }
        let cleaned = self
            .destination
            .trim()
            .split(['?', '#'])
            .next()
            .unwrap_or(self.destination.trim());
        cleaned
            .rsplit(['/', '\\'])
            .find(|seg| !seg.is_empty())
            .unwrap_or(cleaned)
            .to_owned()
    }
}

struct PreviewProbeOutcome {
    generation: u64,
    is_svg: bool,
    natural_size: Option<[f32; 2]>,
    error: Option<String>,
}

struct PreviewSvgOutcome {
    generation: u64,
    result: Result<crate::rich_islands::svg_raster::RasterizedSvg, String>,
}

/// Active state for the floating card-style image preview modal.
pub(crate) struct ImagePreviewState {
    pub(crate) doc_id: DocumentId,
    pub(crate) pane_id: Option<pica_editor::PaneId>,
    pub(crate) can_delete: bool,
    pub(crate) doc_rel: String,
    pub(crate) items: Vec<ImagePreviewItem>,
    pub(crate) current: usize,
    pub(crate) zoom: ZoomPan,
    viewport_size: [f32; 2],
    scale_factor: f32,
    waker: Option<Waker>,
    generation: u64,
    fallback_pixels: Option<(Pixels, [u32; 2])>,
    is_svg: bool,
    probed: bool,
    natural_size: Option<[f32; 2]>,
    image_cache: Option<ImageCache>,
    decoded_image: Option<Image>,
    pending_raster: Option<Image>,
    raster_requested_px: u32,
    image_ready_reported: bool,
    svg_pixels: Option<(Pixels, [f32; 2])>,
    svg_requested_px: u32,
    probe_worker: Latest<PreviewProbeOutcome>,
    svg_worker: Latest<PreviewSvgOutcome>,
    error: Option<String>,
}

impl std::fmt::Debug for ImagePreviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImagePreviewState")
            .field("doc_id", &self.doc_id)
            .field("current", &self.current)
            .field("items_len", &self.items.len())
            .field("is_svg", &self.is_svg)
            .field("natural_size", &self.natural_size)
            .field("zoom", &self.zoom)
            .finish()
    }
}

impl ImagePreviewState {
    #[must_use]
    pub(crate) fn current_item(&self) -> Option<&ImagePreviewItem> {
        self.items.get(self.current)
    }

    #[must_use]
    pub(crate) fn can_prev(&self) -> bool {
        self.current > 0
    }

    #[must_use]
    pub(crate) fn can_next(&self) -> bool {
        self.current + 1 < self.items.len()
    }

    #[must_use]
    pub(crate) fn zoom_percent(&self) -> u32 {
        (self.zoom.scale() * 100.0).round().max(1.0) as u32
    }

    pub(crate) fn zoom_in(&mut self, tx: &mut Tx) {
        self.zoom.zoom_by(ZOOM_STEP, tx);
        self.request_resolution();
    }

    pub(crate) fn zoom_out(&mut self, tx: &mut Tx) {
        self.zoom.zoom_by(1.0 / ZOOM_STEP, tx);
        self.request_resolution();
    }

    pub(crate) fn fit(&mut self, tx: &mut Tx) {
        self.zoom.fit(tx);
        self.request_resolution();
    }

    pub(crate) fn actual_size(&mut self, tx: &mut Tx) {
        let cur = self.zoom.scale().max(0.01);
        self.zoom.zoom_by(cur.recip(), tx);
        self.request_resolution();
    }

    /// Toggles between fitted view and detailed zoom around `at` on double-click:
    /// fitted -> `100%` (or `2×` current scale if already `>= 95%`), zoomed -> fit.
    pub(crate) fn toggle_double_click_zoom(&mut self, at: [f32; 2], tx: &mut Tx) {
        if self.zoom.fitted() {
            let cur = self.zoom.scale().max(0.01);
            let target = if cur < 0.95 {
                1.0
            } else {
                (cur * 2.0).min(PREVIEW_MAX_ZOOM)
            };
            self.zoom.zoom_at(target, at, tx);
        } else {
            self.zoom.fit(tx);
        }
        self.request_resolution();
    }

    fn seed_from_media_store(
        &mut self,
        media_store: Option<&crate::rich_islands::MediaIslandStore>,
    ) {
        let Some(item) = self.items.get(self.current).cloned() else {
            return;
        };
        self.generation = self.generation.wrapping_add(1);
        self.zoom = ZoomPan::new();
        self.fallback_pixels = None;
        self.is_svg = looks_like_svg(&item.destination, item.abs_path.as_deref());
        self.probed = false;
        self.natural_size = media_store
            .and_then(|s| s.known_size(&self.doc_rel, &item.destination))
            .map(|[w, h]| [w as f32, h as f32]);
        self.decoded_image = None;
        self.pending_raster = None;
        self.raster_requested_px = 0;
        self.image_ready_reported = false;
        self.svg_pixels = None;
        self.svg_requested_px = 0;
        self.probe_worker.cancel();
        self.svg_worker.cancel();
        self.error = None;

        if let Some(MediaSlot::ImageReady { pixels, size, .. }) =
            media_store.and_then(|s| s.snapshot(&self.doc_rel, &item.destination))
        {
            self.fallback_pixels = Some((pixels, size));
            if self.natural_size.is_none() {
                self.natural_size = Some([size[0] as f32, size[1] as f32]);
            }
        }

        if let Some(abs) = item.abs_path {
            let generation = self.generation;
            self.probe_worker
                .request((generation, abs), |(generation, path)| {
                    probe_preview_file(generation, path)
                });
        } else if self.fallback_pixels.is_none() {
            self.probed = true;
            self.error = Some(tr("media.missing"));
        } else {
            self.probed = true;
        }
    }

    fn effective_natural_size(&self) -> Option<[f32; 2]> {
        if self.is_svg
            && let Some((_, intrinsic)) = &self.svg_pixels
        {
            return Some(*intrinsic);
        }
        let decoded = self.decoded_image.as_ref().and_then(|img| {
            img.intrinsic_size()
                .or_else(|| img.size().map(|[w, h]| [w as f32, h as f32]))
        });
        if let Some([nw, nh]) = self.natural_size {
            let mut size = [nw.max(1.0), nh.max(1.0)];
            if let Some([dw, dh]) = decoded
                && (dw - dh).abs() > 0.5
                && (dw > dh) != (nw > nh)
            {
                size.swap(0, 1);
            }
            return Some(size);
        }
        decoded.or_else(|| {
            self.fallback_pixels
                .as_ref()
                .map(|(_, [w, h])| [(*w as f32).max(1.0), (*h as f32).max(1.0)])
        })
    }

    fn display_pixels(&self) -> Option<(&Pixels, [f32; 2])> {
        let natural = self.effective_natural_size()?;
        if self.is_svg {
            if let Some((pixels, intrinsic)) = &self.svg_pixels {
                return Some((pixels, *intrinsic));
            }
            if let Some((pixels, _)) = &self.fallback_pixels {
                return Some((pixels, natural));
            }
            return None;
        }
        if let Some(img) = &self.decoded_image
            && img.size().is_some()
            && img.error().is_none()
        {
            return Some((img.pixels(), natural));
        }
        if let Some((pixels, _)) = &self.fallback_pixels {
            return Some((pixels, natural));
        }
        None
    }

    fn request_resolution(&mut self) {
        let Some(abs_path) = self.current_item().and_then(|i| i.abs_path.clone()) else {
            return;
        };
        if !self.probed || self.error.is_some() {
            return;
        }
        if self.is_svg {
            self.request_svg_raster(abs_path, false);
            return;
        }
        if self.pending_raster.is_some()
            || (self.decoded_image.is_some() && !self.image_ready_reported)
        {
            return;
        }
        let natural_opt = self.effective_natural_size();
        let waker = self
            .waker
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(|| {}) as Waker);
        let cache = self
            .image_cache
            .get_or_insert_with(|| ImageCache::new(waker));
        let Some(natural) = natural_opt else {
            let next = cache.file_scaled_with_limits(
                &abs_path,
                SVG_BASE_TARGET_PT,
                self.scale_factor,
                preview_image_limits(),
            );
            self.decoded_image = Some(next);
            self.image_ready_reported = false;
            return;
        };
        let source = natural[0].max(natural[1]).max(1.0);
        let demand = source * self.zoom.scale().max(0.1) * self.scale_factor;
        let desired = ((demand / 256.0).ceil() * 256.0)
            .clamp(512.0, 8192.0)
            .min(source.ceil()) as u32;
        let desired = desired.max(1);
        let current = self.raster_requested_px;
        if current > 0 && desired <= current && desired > current / 2 {
            return;
        }
        self.raster_requested_px = desired;
        let next =
            cache.file_scaled_with_limits(&abs_path, desired as f32, 1.0, preview_image_limits());
        if self.decoded_image.as_ref().and_then(Image::size).is_some() {
            self.pending_raster = Some(next);
        } else {
            self.decoded_image = Some(next);
            self.image_ready_reported = false;
        }
    }

    fn request_svg_raster(&mut self, abs_path: PathBuf, force: bool) {
        let base_pt = SVG_BASE_TARGET_PT
            .max(self.viewport_size[0])
            .max(self.viewport_size[1]);
        let natural_max = self
            .effective_natural_size()
            .map_or(base_pt, |[w, h]| w.max(h));
        let zoom_scale = self.zoom.scale().clamp(0.25, PREVIEW_MAX_ZOOM);
        let scale = self.scale_factor.clamp(2.0, 4.0);
        let target_pt = (natural_max * zoom_scale)
            .max(base_pt)
            .clamp(SVG_BASE_TARGET_PT, SVG_MAX_RASTER_SIDE as f32);
        let desired_px = (target_pt * scale)
            .ceil()
            .clamp(128.0, SVG_MAX_RASTER_SIDE as f32) as u32;
        if !force {
            let threshold = self
                .svg_requested_px
                .saturating_add(self.svg_requested_px / 4);
            if self.svg_requested_px >= SVG_MAX_RASTER_SIDE || desired_px <= threshold {
                return;
            }
        }
        self.svg_requested_px = desired_px;
        let input = (self.generation, abs_path, target_pt, scale);
        self.svg_worker
            .request(input, |(generation, path, target_pt, scale)| {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    rasterize_svg_file(&path, target_pt, scale)
                }))
                .unwrap_or_else(|_| Err("SVG rasterizer panicked".to_owned()));
                PreviewSvgOutcome { generation, result }
            });
    }

    /// Polls background probe, high-resolution raster decode, and SVG raster workers.
    pub(crate) fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        self.scale_factor = tx.scale().clamp(1.0, 4.0);

        if let Some(outcome) = self.probe_worker.take()
            && outcome.generation == self.generation
        {
            self.probed = true;
            self.is_svg = outcome.is_svg;
            if let Some(sz) = outcome.natural_size {
                self.natural_size = Some(sz);
            }
            if let Some(err) = outcome.error {
                if self.fallback_pixels.is_none() {
                    self.error = Some(err);
                }
            } else if self.is_svg {
                if let Some(abs) = self.current_item().and_then(|i| i.abs_path.clone()) {
                    self.request_svg_raster(abs, true);
                }
            } else {
                self.request_resolution();
            }
            tx.instant();
            changed = true;
        }

        if let Some(outcome) = self.svg_worker.take()
            && outcome.generation == self.generation
        {
            match outcome.result {
                Ok(raster) => {
                    let pixels =
                        Pixels::from_rgba(raster.pixel_size[0], raster.pixel_size[1], raster.rgba);
                    self.natural_size = Some(raster.intrinsic_size);
                    self.svg_pixels = Some((pixels, raster.intrinsic_size));
                    self.error = None;
                }
                Err(err) => {
                    if self.svg_pixels.is_none() && self.fallback_pixels.is_none() {
                        self.error = Some(err);
                    }
                }
            }
            tx.instant();
            changed = true;
        }

        if !self.image_ready_reported
            && let Some(img) = &self.decoded_image
        {
            if let Some(err) = img.error() {
                self.image_ready_reported = true;
                if self.fallback_pixels.is_none() {
                    self.error = Some(err.to_string());
                }
                tx.instant();
                changed = true;
            } else if img.size().is_some() {
                self.image_ready_reported = true;
                if self.natural_size.is_none() {
                    self.natural_size = img
                        .intrinsic_size()
                        .or_else(|| img.size().map(|[w, h]| [w as f32, h as f32]));
                }
                tx.instant();
                changed = true;
            }
        }

        if let Some(next) = &self.pending_raster {
            if next.error().is_some() {
                self.pending_raster = None;
            } else if next.size().is_some() {
                self.decoded_image = self.pending_raster.take();
                tx.instant();
                changed = true;
            }
        }

        self.request_resolution();

        let in_flight = self.probe_worker.is_pending()
            || self.svg_worker.is_pending()
            || self.pending_raster.is_some()
            || (self.decoded_image.is_some() && !self.image_ready_reported);
        if in_flight && tx.window_visible() {
            tx.wake_after(PREVIEW_POLL_INTERVAL);
        }

        changed
    }
}

fn preview_image_limits() -> ImageLimits {
    ImageLimits::new()
        .with_max_side(MAX_RASTER_DIMENSION)
        .with_max_pixels(PREVIEW_MAX_PIXELS)
        .with_max_alloc(PREVIEW_MAX_ALLOC)
        .with_stream_animations_over(STREAM_ANIMATIONS_OVER_BYTES)
}

fn looks_like_svg(dest: &str, abs_path: Option<&std::path::Path>) -> bool {
    let ext_is_svg = |s: &str| {
        let base = s.split(['?', '#']).next().unwrap_or(s);
        base.rsplit('.')
            .next()
            .is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
    };
    abs_path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
        || ext_is_svg(dest)
}

fn is_known_non_image_media_ext(dest: &str) -> bool {
    let base = dest.trim().split(['?', '#']).next().unwrap_or(dest.trim());
    let Some(ext) = base.rsplit('.').next() else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp3"
            | "wav"
            | "ogg"
            | "flac"
            | "m4a"
            | "aac"
            | "opus"
            | "mp4"
            | "mov"
            | "webm"
            | "mkv"
            | "avi"
    )
}

fn probe_preview_file(generation: u64, abs_path: PathBuf) -> PreviewProbeOutcome {
    let mut file = match File::open(&abs_path) {
        Ok(f) => f,
        Err(_) => {
            return PreviewProbeOutcome {
                generation,
                is_svg: false,
                natural_size: None,
                error: Some(tr("media.missing")),
            };
        }
    };
    match probe_reader(&mut file) {
        Ok(Some(probe)) if probe.kind == MediaKind::Image => PreviewProbeOutcome {
            generation,
            is_svg: probe.container == Container::Svg,
            natural_size: probe.raster_size.map(|[w, h]| [w as f32, h as f32]),
            error: None,
        },
        Ok(_) => PreviewProbeOutcome {
            generation,
            is_svg: false,
            natural_size: None,
            error: Some(tr("resource.image_failed")),
        },
        Err(_) => PreviewProbeOutcome {
            generation,
            is_svg: false,
            natural_size: None,
            error: Some(tr("resource.image_failed")),
        },
    }
}

/// Opens the floating card-style image preview for an image inside `doc_id`
/// (supports standalone images, inline paragraph images, and table-cell images
/// in both `LiveWysiwyg` and `Reading` modes).
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_image_preview_in_window(
    window: &mut WindowState,
    workspace: &pica_workspace::WorkspaceSession,
    media_store: Option<&crate::rich_islands::MediaIslandStore>,
    doc_id: DocumentId,
    destination: &str,
    alt: &str,
    node_range: Option<Range<BufferOffset>>,
    tx: &mut Tx,
) -> bool {
    let Some(doc) = workspace.document(doc_id) else {
        return false;
    };
    let doc_path = workspace.document_path(doc_id).cloned();
    let doc_rel = doc_path
        .as_ref()
        .map_or_else(String::new, |p| p.as_str().to_owned());
    let pane_id = window.active_pane_id(doc_id);
    let policy = pane_id
        .and_then(|pid| doc.pane(pid))
        .map_or(pica_editor::ProjectionPolicy::LiveWysiwyg, |p| {
            p.projection()
        });
    let can_delete = !policy.is_read_only();

    let resolve_abs = |dest: &str| -> Option<PathBuf> {
        let dp = doc_path.as_ref()?;
        let rel = local_destination(dest)?;
        workspace.media_files(dp).resolve_local_preview(rel)
    };

    let embeds = detect_for_projection(doc, policy);
    let mut items: Vec<ImagePreviewItem> = embeds
        .into_iter()
        .filter(|e| {
            if matches!(
                media_store.and_then(|s| s.snapshot(&doc_rel, &e.destination)),
                Some(MediaSlot::PlayerReady { .. })
                    | Some(MediaSlot::Failed {
                        kind: Some(MediaKind::Audio | MediaKind::Video),
                        ..
                    })
            ) {
                return false;
            }
            if is_known_non_image_media_ext(&e.destination) {
                return false;
            }
            true
        })
        .map(|e| {
            let abs_path = resolve_abs(&e.destination);
            ImagePreviewItem {
                alt: e.alt,
                destination: e.destination,
                abs_path,
                node_range: Some(e.node_range),
            }
        })
        .collect();

    let current = node_range
        .as_ref()
        .and_then(|nr| items.iter().position(|i| i.node_range.as_ref() == Some(nr)))
        .or_else(|| items.iter().position(|i| i.destination == destination))
        .unwrap_or_else(|| {
            let (clean_alt, _) = crate::rich_islands::parse_alt_with_size_spec(alt);
            items.push(ImagePreviewItem {
                alt: clean_alt.to_owned(),
                destination: destination.to_owned(),
                abs_path: resolve_abs(destination),
                node_range: node_range.clone(),
            });
            items.len() - 1
        });

    if !window.sub.rich_editor.is_open() {
        crate::window::shortcuts::capture_overlay_origin(window, tx);
    }
    window.dismiss_competing_transient_modals(Some(
        crate::ui_layers::ActiveModalLayer::RichBlockEditor,
    ));
    window.sub.rich_editor.active = None;
    window.sub.rich_editor.mermaid_preview = None;
    window.sub.rich_editor.confirming_discard = false;

    let vp_w = window.sub.viewport_width.max(640.0);
    let vp_h = window.sub.viewport_height.max(420.0);
    let card_w = (vp_w - 72.0).clamp(420.0, 1120.0).floor();
    let card_h = (vp_h - 88.0).clamp(320.0, 800.0).floor();
    let body_size = [(card_w - 24.0).max(200.0), (card_h - 56.0).max(180.0)];

    let probe_worker = Latest::default();
    let svg_worker = Latest::default();
    if let Some(waker) = window.sub.waker.clone() {
        probe_worker.set_waker(waker.clone());
        svg_worker.set_waker(waker);
    }

    let mut preview = ImagePreviewState {
        doc_id,
        pane_id,
        can_delete,
        doc_rel,
        items,
        current,
        zoom: ZoomPan::new(),
        viewport_size: body_size,
        scale_factor: window.display_scale.max(1.0),
        waker: window.sub.waker.clone(),
        generation: 0,
        fallback_pixels: None,
        is_svg: false,
        probed: false,
        natural_size: None,
        image_cache: None,
        decoded_image: None,
        pending_raster: None,
        raster_requested_px: 0,
        image_ready_reported: false,
        svg_pixels: None,
        svg_requested_px: 0,
        probe_worker,
        svg_worker,
        error: None,
    };
    preview.seed_from_media_store(media_store);
    window.sub.rich_editor.image_preview = Some(preview);
    tx.focus_when_shown(IMAGE_PREVIEW_CANVAS_KEY, false);
    true
}

/// Opens the floating card-style image preview in `window_key`.
pub(crate) fn open_image_preview_at(
    state: &mut WorkbenchState,
    window_key: &str,
    doc_id: DocumentId,
    destination: &str,
    alt: &str,
    node_range: Option<Range<BufferOffset>>,
    tx: &mut Tx,
) -> bool {
    let Some(window) = state.windows.get_mut(window_key) else {
        return false;
    };
    window.cancel_composition_in(&mut state.workspace);
    open_image_preview_in_window(
        window,
        &state.workspace,
        Some(&state.app.islands.media),
        doc_id,
        destination,
        alt,
        node_range,
        tx,
    )
}

/// Steps to the previous (`delta = -1`) or next (`delta = +1`) image in the document.
pub(crate) fn browse_image_preview(
    state: &mut WorkbenchState,
    window_key: &str,
    delta: isize,
    tx: &mut Tx,
) {
    let Some(window) = state.windows.get_mut(window_key) else {
        return;
    };
    let Some(preview) = window.sub.rich_editor.image_preview.as_mut() else {
        return;
    };
    let Ok(cur) = isize::try_from(preview.current) else {
        return;
    };
    let Some(next) = cur.checked_add(delta).and_then(|v| usize::try_from(v).ok()) else {
        return;
    };
    if next >= preview.items.len() {
        return;
    }
    preview.current = next;
    preview.seed_from_media_store(Some(&state.app.islands.media));
    tx.instant();
}

/// Deletes the image currently viewed in `ImagePreview` (when editable and
/// backed by a live buffer range) as one atomic undoable transaction.
pub(crate) fn delete_current_preview_image(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) -> bool {
    let target = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.rich_editor.image_preview.as_ref())
        .and_then(|p| {
            if !p.can_delete {
                return None;
            }
            let pane_id = p.pane_id?;
            let range = p.current_item()?.node_range.clone()?;
            let rev = state.workspace.document(p.doc_id)?.revision();
            Some((p.doc_id, pane_id, rev, range))
        });
    if let Some((doc_id, pane_id, rev, range)) = target {
        delete_rich_range_in_window(state, window_key, doc_id, pane_id, rev, range, true, tx)
    } else {
        false
    }
}

/// Closes the image preview card and restores previous surface focus.
pub(crate) fn dismiss_image_preview(state: &mut WorkbenchState, window_key: &str, tx: &mut Tx) {
    if let Some(w) = state.windows.get_mut(window_key) {
        w.sub.rich_editor.image_preview = None;
        crate::window::shortcuts::restore_surface_focus(w, tx);
    }
}

/// Mounts the centered 10pt card-style image preview overlay onto root `overlays`.
pub(crate) fn mount_image_preview_overlay(
    window_view: &WindowView<'_>,
    preview: &ImagePreviewState,
    wk: &WinKey,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    let Some(item) = preview.current_item() else {
        return;
    };
    let kit = theme.kit();
    let vp_w = window_view.window.sub.viewport_width.max(640.0);
    let vp_h = window_view.window.sub.viewport_height.max(420.0);
    let card_w = (vp_w - 72.0).clamp(420.0, 1120.0).floor();
    let card_h = (vp_h - 88.0).clamp(320.0, 800.0).floor();
    let card_border = theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 });
    // Outer border (2px) + trough inset (10px left/right, 10px bottom) + 42px header + inner card border (2px).
    let stage_w = (card_w - 22.0).max(200.0);
    let stage_h = (card_h - 54.0).max(180.0);
    let canvas_w = (stage_w - 2.0).max(198.0);
    let canvas_h = (stage_h - 2.0).max(178.0);

    let title = item.title();
    let destination = item.destination.clone();
    let abs_path = item.abs_path.clone();
    let doc_id = preview.doc_id;
    let is_svg = preview.is_svg;

    // Measure ZoomPan FIRST so `preview.zoom.measure(...)` updates the resolved
    // fit scale before the header renders the live zoom percentage readout.
    let stage_inner = if let Some((pixels_ref, natural)) = preview.display_pixels() {
        let cw = natural[0].max(1.0);
        let ch = natural[1].max(1.0);
        let fit_w = (canvas_w - 48.0).max(1.0) / cw;
        let fit_h = (canvas_h - 48.0).max(1.0) / ch;
        let fit_scale = fit_w.min(fit_h).min(1.0);
        let min_scale = 0.1_f32.min(fit_scale * 0.5).max(0.02);

        let (scale, [ox, oy]) = preview.zoom.measure(ZoomPanGeom {
            content: [cw, ch],
            viewport: [canvas_w, canvas_h],
            padding: 24.0,
            min_scale,
            max_scale: PREVIEW_MAX_ZOOM.max(min_scale),
            grows: is_svg,
            bounds: CanvasBounds::Bounded,
        });
        let cursor = match (preview.zoom.panning(), preview.zoom.overflows()) {
            (true, _) => Cursor::Grabbing,
            (false, true) => Cursor::Grab,
            _ => Cursor::ZoomIn,
        };
        let pixels_el = el()
            .key("image-preview-pixels")
            .role("img")
            .label(title.clone())
            .border(1.0, theme.rule.alpha(if theme.dark { 0.45 } else { 0.55 }))
            .pixels(pixels_ref)
            .absolute(ox, oy)
            .size(cw, ch)
            .origin(0.0, 0.0)
            .scale(scale)
            .live_offset(preview.zoom.pan_live_binding());

        let wk_drag = wk.clone();
        let wk_wheel = wk.clone();
        let wk_mag = wk.clone();
        let wk_canvas_key = wk.clone();
        el().key(IMAGE_PREVIEW_CANVAS_KEY)
            .role("group")
            .label(title.clone())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .clip_soft(0.0)
            .focusable(true)
            .cursor(cursor)
            .on_drag(move |s: &mut WorkbenchState, drag, tx| {
                let Some(p) = s
                    .windows
                    .get_mut(wk_drag.as_str())
                    .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
                else {
                    return;
                };
                match drag.phase {
                    Phase::Down => {
                        tx.focus(IMAGE_PREVIEW_CANVAS_KEY, false);
                        p.zoom.handle_drag(drag, tx);
                    }
                    Phase::Move => p.zoom.handle_drag(drag, tx),
                    Phase::Up if drag.cancelled() => p.zoom.handle_drag(drag, tx),
                    Phase::Up => {
                        let was_panning = p.zoom.panning();
                        if !was_panning && drag.clicks == 2 {
                            p.zoom.step_event(ZoomPanEvent::Up { clicks: 1 }, tx);
                            p.toggle_double_click_zoom([drag.x, drag.y], tx);
                        } else {
                            p.zoom.handle_drag(drag, tx);
                        }
                    }
                }
            })
            .on_wheel(move |s: &mut WorkbenchState, ev, tx| {
                let Some(p) = s
                    .windows
                    .get_mut(wk_wheel.as_str())
                    .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
                else {
                    return false;
                };
                let handled = p.zoom.handle_wheel_with_mode(ev, WheelMode::Zoom, tx);
                if handled {
                    p.request_resolution();
                }
                handled
            })
            .on_magnify(move |s: &mut WorkbenchState, ev, tx| {
                let Some(p) = s
                    .windows
                    .get_mut(wk_mag.as_str())
                    .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
                else {
                    return false;
                };
                let handled = p.zoom.handle_magnify_with_mode(ev, WheelMode::Zoom, tx);
                if handled {
                    p.request_resolution();
                }
                handled
            })
            .on_key(move |s: &mut WorkbenchState, ev, tx| {
                let Some(p) = s
                    .windows
                    .get_mut(wk_canvas_key.as_str())
                    .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
                else {
                    return false;
                };
                let handled = p.zoom.handle_key(ev, tx);
                if handled {
                    p.request_resolution();
                }
                handled
            })
            .child(pixels_el)
    } else if let Some(err) = &preview.error {
        col()
            .key("image-preview-error")
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .padding(24.0)
            .gap(8.0)
            .center()
            .child(
                icon(&glyphs::WARNING, 22.0)
                    .color(theme.warning)
                    .a11y_hidden(),
            )
            .child(text(err.clone()).font(theme.ui).color(theme.ink))
            .child(
                text(destination.clone())
                    .font(theme.mono_xs)
                    .color(theme.muted)
                    .truncate(),
            )
    } else {
        col()
            .key("image-preview-loading")
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .gap(10.0)
            .center()
            .child(Spinner::new().size(22.0).color(theme.accent).build(&kit))
            .child(
                text(tr("resource.image_loading"))
                    .font(theme.detail)
                    .color(theme.muted),
            )
    };

    let body = col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .px(10.0)
        .pb(10.0)
        .child(
            el().key("image-preview-body")
                .w_full()
                .h(stage_h)
                .min_w(0.0)
                .min_h(0.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(theme.paper)
                .border(1.0, card_border)
                .child(stage_inner),
        );

    let header = build_preview_header(preview, &title, &destination, doc_id, abs_path, wk, theme);

    let wk_key = wk.clone();
    let wk_esc = wk.clone();
    let dialog = crate::elevation::apply_elevation(
        col()
            .key(IMAGE_PREVIEW_DIALOG_KEY)
            .data(crate::theme::OpaqueFloatingSurface)
            .role("dialog")
            .label(title)
            .w(card_w)
            .max_w(card_w)
            .h(card_h)
            .max_h(card_h)
            .radius(crate::workbench_chrome::FRAME_RADIUS)
            .clip_rounded(crate::workbench_chrome::FRAME_RADIUS)
            .fill(theme.canvas)
            .border(1.0, card_border)
            .transition(crate::ui_kit::overlay_transition(0.97))
            .on_press(|_s: &mut WorkbenchState, tx: &mut Tx| tx.live_only())
            .on_escape(wk_esc.on_tx(dismiss_image_preview))
            .on_key_preview(move |s: &mut WorkbenchState, ev: &KeyEvent, tx: &mut Tx| {
                handle_preview_key(s, wk_key.as_str(), ev, tx)
            })
            .child(header)
            .child(body),
        crate::elevation::ElevationLevel::Overlay,
        theme.dark,
    );

    let wk_bg = wk.clone();
    overlays.push(
        col()
            .key(IMAGE_PREVIEW_BACKDROP_KEY)
            .role("presentation")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(kit.c.scrim)
            .transition(crate::ui_kit::scrim_transition())
            .modal(true, |_: &mut WorkbenchState| {})
            .on_press(wk_bg.on_tx(dismiss_image_preview))
            .child(dialog),
    );
}

#[allow(clippy::too_many_arguments)]
fn build_preview_header(
    preview: &ImagePreviewState,
    title: &str,
    destination: &str,
    doc_id: DocumentId,
    abs_path: Option<PathBuf>,
    wk: &WinKey,
    theme: WorkbenchTheme,
) -> El {
    let kit = theme.kit();
    let pct = preview.zoom_percent();

    let mut left = row()
        .items_center()
        .gap(8.0)
        .min_w(0.0)
        .shrink()
        .child(
            icon(&glyphs::FILE_IMAGE, 14.0)
                .color(theme.muted)
                .a11y_hidden(),
        )
        .child(
            text(title.to_owned())
                .key("image-preview-title")
                .font(theme.label_sm)
                .color(theme.ink)
                .truncate()
                .help(destination.to_owned()),
        );
    let has_dims = preview.effective_natural_size().is_some();
    if let Some([nw, nh]) = preview.effective_natural_size() {
        left = left.child(
            text(format!("{} × {}", nw.round() as u32, nh.round() as u32))
                .key("image-preview-dims")
                .font(theme.mono_xs.features(TNUM))
                .color(theme.muted)
                .shrink_by(0.0),
        );
    }
    if preview.items.len() > 1 {
        if has_dims {
            left = left.child(
                text("·")
                    .font(theme.mono_xs)
                    .color(theme.muted.alpha(0.65))
                    .shrink_by(0.0)
                    .a11y_hidden(),
            );
        }
        left = left.child(
            text(format!("{} / {}", preview.current + 1, preview.items.len()))
                .key("image-preview-counter")
                .font(theme.mono_xs.features(TNUM))
                .color(theme.muted)
                .shrink_by(0.0),
        );
    }

    let mut right = row().items_center().gap(4.0).shrink_by(0.0);

    if preview.items.len() > 1 {
        let wk_prev = wk.clone();
        let wk_next = wk.clone();
        right = right
            .child(
                IconButton::new(&glyphs::CHEVRON_LEFT)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .label(tr("resource.previous_image"))
                    .disabled(!preview.can_prev())
                    .on_press(wk_prev.on_tx(|s, k, tx| browse_image_preview(s, k, -1, tx)))
                    .build(&kit)
                    .key("image-preview-prev")
                    .help(tr("resource.previous_image")),
            )
            .child(
                IconButton::new(&glyphs::CHEVRON_RIGHT)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .label(tr("resource.next_image"))
                    .disabled(!preview.can_next())
                    .on_press(wk_next.on_tx(|s, k, tx| browse_image_preview(s, k, 1, tx)))
                    .build(&kit)
                    .key("image-preview-next")
                    .help(tr("resource.next_image")),
            )
            .child(header_divider(theme));
    }

    let wk_actual = wk.clone();
    let wk_out = wk.clone();
    let wk_fit = wk.clone();
    let wk_in = wk.clone();
    right = right
        .child(
            Button::new(format!("{pct}%"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(wk_actual.on_tx(|s, k, tx| {
                    if let Some(p) = s
                        .windows
                        .get_mut(k)
                        .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
                    {
                        p.actual_size(tx);
                    }
                }))
                .build(&kit)
                .key("image-preview-actual-size")
                .label(tr("menu.actual_size"))
                .help(tr("menu.actual_size")),
        )
        .child(
            IconButton::new(&glyphs::MINUS)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("menu.zoom_out"))
                .on_press(wk_out.on_tx(|s, k, tx| {
                    if let Some(p) = s
                        .windows
                        .get_mut(k)
                        .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
                    {
                        p.zoom_out(tx);
                    }
                }))
                .build(&kit)
                .key("image-preview-zoom-out")
                .help(tr("menu.zoom_out")),
        )
        .child(
            IconButton::new(&glyphs::FIT)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("editor.image_preview_fit"))
                .on_press(wk_fit.on_tx(|s, k, tx| {
                    if let Some(p) = s
                        .windows
                        .get_mut(k)
                        .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
                    {
                        p.fit(tx);
                    }
                }))
                .build(&kit)
                .key("image-preview-fit")
                .help(tr("editor.image_preview_fit")),
        )
        .child(
            IconButton::new(&glyphs::PLUS)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("menu.zoom_in"))
                .on_press(wk_in.on_tx(|s, k, tx| {
                    if let Some(p) = s
                        .windows
                        .get_mut(k)
                        .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
                    {
                        p.zoom_in(tx);
                    }
                }))
                .build(&kit)
                .key("image-preview-zoom-in")
                .help(tr("menu.zoom_in")),
        )
        .child(header_divider(theme));

    let wk_copy = wk.clone();
    let dest_copy = destination.to_owned();
    right = right.child(
        IconButton::new(&ICON_COPY_IMAGE)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(tr("editor.copy_image"))
            .on_press(wk_copy.on_tx(move |s, k, tx| {
                let _ = copy_image_to_clipboard(s, k, doc_id, &dest_copy, tx);
            }))
            .build(&kit)
            .key("image-preview-copy")
            .help(tr("editor.copy_image")),
    );

    if let Some(abs) = abs_path {
        let wk_export = wk.clone();
        let name = abs
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image.png")
            .to_owned();
        right = right.child(
            IconButton::new(&ICON_EXPORT_FILE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("editor.export_image"))
                .on_press(wk_export.on_tx(move |s, k, tx| {
                    crate::native_export::export_local_file_copy(
                        s,
                        abs.clone(),
                        name.clone(),
                        k.to_owned(),
                        tx,
                    );
                }))
                .build(&kit)
                .key("image-preview-export")
                .help(tr("editor.export_image")),
        );
    }

    if preview.can_delete
        && preview
            .current_item()
            .and_then(|i| i.node_range.as_ref())
            .is_some()
    {
        let wk_del = wk.clone();
        let delete_tip = tr("editor.delete_object");
        right = right.child(
            IconButton::new(&ICON_DELETE_TRASH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(delete_tip.clone())
                .on_press(wk_del.on_tx(|s, k, tx| {
                    let _ = delete_current_preview_image(s, k, tx);
                }))
                .build(&kit)
                .key("image-preview-delete")
                .help(delete_tip),
        );
    }

    let wk_close = wk.clone();
    right = right.child(
        IconButton::new(&glyphs::CLOSE)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(tr("components.close"))
            .on_press(wk_close.on_tx(dismiss_image_preview))
            .build(&kit)
            .key("image-preview-close")
            .help(tr("components.close")),
    );

    row()
        .key("image-preview-header")
        .w_full()
        .h(42.0)
        .min_w(0.0)
        .shrink_by(0.0)
        .px(14.0)
        .items_center()
        .justify_between()
        .gap(12.0)
        .child(left)
        .child(right)
}

fn header_divider(theme: WorkbenchTheme) -> El {
    el().w(1.0)
        .h(14.0)
        .mx(2.0)
        .fill(theme.rule.alpha(0.6))
        .a11y_hidden()
}

fn handle_preview_key(
    state: &mut WorkbenchState,
    window_key: &str,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    let m = ev.mods;
    let bare = !m.cmd && !m.ctrl && !m.alt && !m.logo && !m.shift;
    let cmd_or_ctrl = (m.cmd || m.ctrl) && !m.alt && !m.logo;
    match &ev.key {
        Key::Left if bare => {
            browse_image_preview(state, window_key, -1, tx);
            true
        }
        Key::Right if bare => {
            browse_image_preview(state, window_key, 1, tx);
            true
        }
        Key::Command('=' | '+') if !m.alt => {
            if let Some(p) = state
                .windows
                .get_mut(window_key)
                .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
            {
                p.zoom_in(tx);
            }
            true
        }
        Key::Command('-' | '_') if !m.alt => {
            if let Some(p) = state
                .windows
                .get_mut(window_key)
                .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
            {
                p.zoom_out(tx);
            }
            true
        }
        Key::Command('0') if !m.alt => {
            if let Some(p) = state
                .windows
                .get_mut(window_key)
                .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
            {
                p.fit(tx);
            }
            true
        }
        Key::Text(t) if !m.alt && !m.logo && (t == "+" || t == "=") => {
            if let Some(p) = state
                .windows
                .get_mut(window_key)
                .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
            {
                p.zoom_in(tx);
            }
            true
        }
        Key::Text(t) if !m.alt && !m.logo && (t == "-" || t == "_") => {
            if let Some(p) = state
                .windows
                .get_mut(window_key)
                .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
            {
                p.zoom_out(tx);
            }
            true
        }
        Key::Text(t) if (bare || cmd_or_ctrl) && t == "0" => {
            if let Some(p) = state
                .windows
                .get_mut(window_key)
                .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
            {
                p.fit(tx);
            }
            true
        }
        Key::Text(t) if bare && t == "1" => {
            if let Some(p) = state
                .windows
                .get_mut(window_key)
                .and_then(|w| w.sub.rich_editor.image_preview.as_mut())
            {
                p.actual_size(tx);
            }
            true
        }
        _ => false,
    }
}
