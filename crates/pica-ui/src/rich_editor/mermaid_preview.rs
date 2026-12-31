//! Card-style interactive Mermaid preview overlay (`MermaidPreviewState`).
//!
//! Opens when clicking a Mermaid diagram in read-only `Reading` mode (matching
//! `ImagePreviewState`'s 10pt floating-card design language): centered rounded
//! `theme.canvas` outer card with crisp 1px border, `42px` header with live zoom
//! controls / copy / SVG & PNG export / close, and an inner `8pt` `theme.paper`
//! interactive `ZoomPan` canvas supporting wheel zoom, pinch zoom, drag pan,
//! and double-click zoom-in / fit toggle.

use rune::{El, Icon, Key, KeyEvent, Tx, col, el, icon, row, text};
use rune_kit::zoom_pan::ZOOM_STEP;
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, ZoomPan, glyphs,
};

use crate::i18n::tr;
use crate::rich_islands::render_mermaid_svg;
use crate::state::{WinKey, WindowView, WorkbenchState};
use crate::theme::WorkbenchTheme;
use crate::view::blocks::object_toolbar::ICON_EXPORT_FILE;

/// Root dialog key for the floating card-style Mermaid preview.
pub(crate) const MERMAID_PREVIEW_DIALOG_KEY: &str = "mermaid-preview-dialog";
/// Full-viewport backdrop scrim key behind the floating Mermaid preview card.
pub(crate) const MERMAID_PREVIEW_BACKDROP_KEY: &str = "mermaid-preview-backdrop";
/// Focusable zoom/pan canvas element key inside the Mermaid preview card.
pub(crate) const MERMAID_PREVIEW_CANVAS_KEY: &str = "mermaid-preview-canvas";
/// Capture subtree key used for PNG export of the Mermaid preview stage.
const MERMAID_PREVIEW_CAPTURE_KEY: &str = "mermaid-preview-capture";

/// Crisp stroke flowchart icon used in the Mermaid preview card header.
static ICON_MERMAID_DIAGRAM: Icon = Icon {
    name: "pica-mermaid-diagram",
    view: 16.0,
    body: r#"<rect x="2" y="2.5" width="4.5" height="3.5" rx="1" stroke="currentColor" stroke-width="1.3" fill="none"/><rect x="9.5" y="10" width="4.5" height="3.5" rx="1" stroke="currentColor" stroke-width="1.3" fill="none"/><rect x="9.5" y="2.5" width="4.5" height="3.5" rx="1" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M6.5 4.25H9.5M4.25 6V11.75H9.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Active state for the read-only card-style Mermaid preview modal.
#[derive(Debug)]
pub(crate) struct MermaidPreviewState {
    pub(crate) block_index: usize,
    pub(crate) source: String,
    pub(crate) zoom: ZoomPan,
}

impl MermaidPreviewState {
    #[must_use]
    pub(crate) fn zoom_percent(&self) -> u32 {
        (self.zoom.scale() * 100.0).round().max(1.0) as u32
    }

    pub(crate) fn zoom_in(&mut self, tx: &mut Tx) {
        self.zoom.zoom_by(ZOOM_STEP, tx);
    }

    pub(crate) fn zoom_out(&mut self, tx: &mut Tx) {
        self.zoom.zoom_by(1.0 / ZOOM_STEP, tx);
    }

    pub(crate) fn fit(&mut self, tx: &mut Tx) {
        self.zoom.fit(tx);
    }

    pub(crate) fn actual_size(&mut self, tx: &mut Tx) {
        let cur = self.zoom.scale().max(0.01);
        self.zoom.zoom_by(cur.recip(), tx);
    }
}

/// Opens the read-only floating card-style Mermaid preview in `window_key`.
pub(crate) fn open_mermaid_preview_at(
    state: &mut WorkbenchState,
    window_key: &str,
    block_index: usize,
    source: String,
    tx: &mut Tx,
) -> bool {
    let Some(window) = state.windows.get_mut(window_key) else {
        return false;
    };
    if !window.sub.rich_editor.is_open() {
        crate::window::shortcuts::capture_overlay_origin(window, tx);
    }
    window.dismiss_competing_transient_modals(Some(
        crate::ui_layers::ActiveModalLayer::RichBlockEditor,
    ));
    window.sub.rich_editor.active = None;
    window.sub.rich_editor.image_preview = None;
    window.sub.rich_editor.confirming_discard = false;
    window.sub.rich_editor.mermaid_preview = Some(MermaidPreviewState {
        block_index,
        source,
        zoom: ZoomPan::new(),
    });
    tx.focus_when_shown(MERMAID_PREVIEW_CANVAS_KEY, false);
    true
}

/// Closes the Mermaid preview card and restores previous surface focus.
pub(crate) fn dismiss_mermaid_preview(state: &mut WorkbenchState, window_key: &str, tx: &mut Tx) {
    if let Some(w) = state.windows.get_mut(window_key) {
        w.sub.rich_editor.mermaid_preview = None;
        crate::window::shortcuts::restore_surface_focus(w, tx);
    }
}

/// Copies the Mermaid diagram source to the clipboard and flashes a toast.
pub(crate) fn copy_mermaid_preview_source(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) {
    let Some(source) = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.rich_editor.mermaid_preview.as_ref())
        .map(|p| p.source.clone())
    else {
        return;
    };
    tx.copy(source);
    if let Some(w) = state.windows.get_mut(window_key) {
        w.sub
            .toasts
            .push_success(tr("editor.copied_code"), tx.clock(), Some(tx));
    }
}

/// Mounts the centered 10pt card-style Mermaid preview overlay onto root `overlays`.
pub(crate) fn mount_mermaid_preview_overlay(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    preview: &MermaidPreviewState,
    wk: &WinKey,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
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

    let zoom_lens = wk.lens(|w| {
        &mut w
            .sub
            .rich_editor
            .mermaid_preview
            .as_mut()
            .unwrap_or_else(|| unreachable!("mermaid preview open"))
            .zoom
    });

    // Build the stage FIRST so `preview.zoom.measure(...)` updates the resolved
    // fit scale before the header renders the live zoom percentage readout.
    let stage_inner = state
        .app
        .islands
        .mermaid
        .render_preview_stage::<WorkbenchState>(
            "mermaid-preview-slot",
            MERMAID_PREVIEW_CANVAS_KEY,
            MERMAID_PREVIEW_CAPTURE_KEY,
            &preview.source,
            theme,
            canvas_w,
            canvas_h,
            &preview.zoom,
            zoom_lens,
        );

    let header = build_preview_header(preview, wk, theme);

    let body = col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .px(10.0)
        .pb(10.0)
        .child(
            el().key("mermaid-preview-body")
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

    let wk_key = wk.clone();
    let wk_esc = wk.clone();
    let title = tr("editor.mermaid_preview_title");
    let dialog = crate::elevation::apply_elevation(
        col()
            .key(MERMAID_PREVIEW_DIALOG_KEY)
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
            .on_escape(wk_esc.on_tx(dismiss_mermaid_preview))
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
            .key(MERMAID_PREVIEW_BACKDROP_KEY)
            .role("presentation")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(kit.c.scrim)
            .transition(crate::ui_kit::scrim_transition())
            .modal(true, |_: &mut WorkbenchState| {})
            .on_press(wk_bg.on_tx(dismiss_mermaid_preview))
            .child(dialog),
    );
}

fn build_preview_header(preview: &MermaidPreviewState, wk: &WinKey, theme: WorkbenchTheme) -> El {
    let kit = theme.kit();
    let pct = preview.zoom_percent();

    let left = row()
        .items_center()
        .gap(8.0)
        .min_w(0.0)
        .shrink()
        .child(
            icon(&ICON_MERMAID_DIAGRAM, 14.0)
                .color(theme.muted)
                .a11y_hidden(),
        )
        .child(
            text(tr("editor.mermaid_preview_title"))
                .key("mermaid-preview-title")
                .font(theme.label_sm)
                .color(theme.ink)
                .truncate(),
        );

    let wk_actual = wk.clone();
    let wk_out = wk.clone();
    let wk_fit = wk.clone();
    let wk_in = wk.clone();
    let wk_copy = wk.clone();
    let wk_svg = wk.clone();
    let wk_png = wk.clone();
    let wk_close = wk.clone();

    let export_src = preview.source.clone();
    let svg_name = format!("diagram-{}.svg", preview.block_index + 1);
    let png_name = format!("diagram-{}.png", preview.block_index + 1);

    let right = row()
        .items_center()
        .gap(4.0)
        .shrink_by(0.0)
        .child(
            Button::new(format!("{pct}%"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(wk_actual.on_tx(|s, k, tx| {
                    if let Some(p) = s
                        .windows
                        .get_mut(k)
                        .and_then(|w| w.sub.rich_editor.mermaid_preview.as_mut())
                    {
                        p.actual_size(tx);
                    }
                }))
                .build(&kit)
                .key("mermaid-preview-actual-size")
                .label(tr("mermaid.actual_size"))
                .help(tr("mermaid.actual_size")),
        )
        .child(
            IconButton::new(&glyphs::MINUS)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("mermaid.zoom_out"))
                .on_press(wk_out.on_tx(|s, k, tx| {
                    if let Some(p) = s
                        .windows
                        .get_mut(k)
                        .and_then(|w| w.sub.rich_editor.mermaid_preview.as_mut())
                    {
                        p.zoom_out(tx);
                    }
                }))
                .build(&kit)
                .key("mermaid-preview-zoom-out")
                .help(tr("mermaid.zoom_out")),
        )
        .child(
            IconButton::new(&glyphs::FIT)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("mermaid.fit"))
                .on_press(wk_fit.on_tx(|s, k, tx| {
                    if let Some(p) = s
                        .windows
                        .get_mut(k)
                        .and_then(|w| w.sub.rich_editor.mermaid_preview.as_mut())
                    {
                        p.fit(tx);
                    }
                }))
                .build(&kit)
                .key("mermaid-preview-fit")
                .help(tr("mermaid.fit")),
        )
        .child(
            IconButton::new(&glyphs::PLUS)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("mermaid.zoom_in"))
                .on_press(wk_in.on_tx(|s, k, tx| {
                    if let Some(p) = s
                        .windows
                        .get_mut(k)
                        .and_then(|w| w.sub.rich_editor.mermaid_preview.as_mut())
                    {
                        p.zoom_in(tx);
                    }
                }))
                .build(&kit)
                .key("mermaid-preview-zoom-in")
                .help(tr("mermaid.zoom_in")),
        )
        .child(header_divider(theme))
        .child(
            IconButton::new(&glyphs::COPY)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("editor.copy_source"))
                .on_press(wk_copy.on_tx(copy_mermaid_preview_source))
                .build(&kit)
                .key("mermaid-preview-copy")
                .help(tr("editor.copy_source")),
        )
        .child(
            IconButton::new(&ICON_EXPORT_FILE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("editor.export_svg"))
                .on_press(wk_svg.on_tx(move |s, k, tx| {
                    match render_mermaid_svg(export_src.as_str(), theme) {
                        Ok(svg) => crate::native_export::export_svg_file(
                            svg,
                            svg_name.clone(),
                            k.to_owned(),
                            tx,
                        ),
                        Err(err) => s.toast_warning(k, err, tx),
                    }
                }))
                .build(&kit)
                .key("mermaid-preview-export-svg")
                .help(tr("editor.export_svg")),
        )
        .child(
            Button::new("PNG")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(wk_png.on_tx(move |_s, k, tx| {
                    crate::native_export::export_subtree_as_png(
                        MERMAID_PREVIEW_CAPTURE_KEY.to_owned(),
                        png_name.clone(),
                        k.to_owned(),
                        tx,
                    );
                }))
                .build(&kit)
                .key("mermaid-preview-export-png")
                .help(tr("editor.export_png")),
        )
        .child(
            IconButton::new(&glyphs::CLOSE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(tr("components.close"))
                .on_press(wk_close.on_tx(dismiss_mermaid_preview))
                .build(&kit)
                .key("mermaid-preview-close")
                .help(tr("components.close")),
        );

    row()
        .key("mermaid-preview-header")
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
    let mut with_preview = |s: &mut WorkbenchState, f: fn(&mut MermaidPreviewState, &mut Tx)| {
        if let Some(p) = s
            .windows
            .get_mut(window_key)
            .and_then(|w| w.sub.rich_editor.mermaid_preview.as_mut())
        {
            f(p, tx);
        }
    };
    match &ev.key {
        Key::Command('=' | '+') if !m.alt => {
            with_preview(state, MermaidPreviewState::zoom_in);
            true
        }
        Key::Command('-' | '_') if !m.alt => {
            with_preview(state, MermaidPreviewState::zoom_out);
            true
        }
        Key::Command('0') if !m.alt => {
            with_preview(state, MermaidPreviewState::fit);
            true
        }
        Key::Text(t) if !m.alt && !m.logo && (t == "+" || t == "=") => {
            with_preview(state, MermaidPreviewState::zoom_in);
            true
        }
        Key::Text(t) if !m.alt && !m.logo && (t == "-" || t == "_") => {
            with_preview(state, MermaidPreviewState::zoom_out);
            true
        }
        Key::Text(t) if (bare || cmd_or_ctrl) && t == "0" => {
            with_preview(state, MermaidPreviewState::fit);
            true
        }
        Key::Text(t) if bare && t == "1" => {
            with_preview(state, MermaidPreviewState::actual_size);
            true
        }
        _ => false,
    }
}
