//! Mermaid card and interactive `ZoomPan` view builders on [`MermaidStore`].

use super::*;

impl MermaidStore {
    /// Renders a Mermaid diagram card asynchronously: returns a lightweight loading
    /// placeholder on cache miss while a background worker parses, lays out, and
    /// prepares the diagram, or renders the cached result/error card immediately.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn render_card(
        &self,
        diagram_key: &str,
        source: &str,
        theme: WorkbenchTheme,
        max_width: f32,
    ) -> El {
        let viewport_w = sanitize_viewport_width(max_width);
        let trimmed = source.trim();
        match self.lookup_or_schedule(source, trimmed, theme) {
            LookupResult::Ready(diagram) => {
                let (w, h) = fitted_dimensions(diagram.size, viewport_w);
                col()
                    .key(diagram_key.to_owned())
                    .role("img")
                    .label(diagram_a11y_label(trimmed))
                    .w_full()
                    .padding(12.0)
                    .items_center()
                    .fill(diagram.surface)
                    .border_sides([1.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
                    .child(diagram.drawing(w, h))
            }
            LookupResult::Failed(message) => {
                error_fallback_card(diagram_key, trimmed, &message, theme)
            }
            LookupResult::Pending => loading_placeholder_card(diagram_key, trimmed, theme),
        }
    }

    /// Renders a Mermaid diagram (interactive `ZoomPan` when wider than `max_width`),
    /// framelessly when both `on_edit` and `on_export_png` are `None`.
    #[cfg(test)]
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_zoomable_card<S: 'static>(
        &self,
        diagram_key: &str,
        source: &str,
        theme: WorkbenchTheme,
        max_width: f32,
        zoom: Option<&ZoomPan>,
        zoom_lens: impl for<'a> Fn(&'a mut S) -> &'a mut ZoomPan + Clone + 'static,
        on_edit: Option<impl Fn(&mut S, &mut Tx) + Clone + 'static>,
        on_export_png: Option<impl Fn(&mut S, &mut Tx) + Clone + 'static>,
    ) -> El {
        self.render_zoomable_card_inner_styled(
            diagram_key,
            source,
            theme,
            max_width,
            zoom,
            zoom_lens,
            on_edit,
            on_export_png,
            None,
            Cursor::Pointer,
            None,
        )
    }

    /// Renders a Mermaid diagram inside a fixed-height floating editor preview
    /// pane with an always-available zoom toolbar and interactive `ZoomPan` canvas
    /// that fills `[viewport_w, viewport_h]` smoothly as the user drags the split.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_editor_preview_canvas<S: 'static>(
        &self,
        diagram_key: &str,
        capture_key: &str,
        source: &str,
        theme: WorkbenchTheme,
        viewport_w: f32,
        viewport_h: f32,
        zoom: &ZoomPan,
        zoom_lens: impl for<'a> Fn(&'a mut S) -> &'a mut ZoomPan + Clone + 'static,
    ) -> El {
        const TOOLBAR_H: f32 = 34.0;
        let vw = sanitize_viewport_width(viewport_w);
        let vh = viewport_h.max(100.0);
        let canvas_h = (vh - TOOLBAR_H).max(66.0);
        let trimmed = source.trim();
        let outcome = self.resolve_cached_outcome(diagram_key, source, trimmed, theme);
        match outcome {
            LookupResult::Ready(diagram) => {
                let canvas = build_interactive_mermaid_canvas(
                    format!("{diagram_key}-canvas"),
                    diagram_a11y_label(trimmed),
                    &diagram,
                    [vw, canvas_h],
                    16.0,
                    6.0,
                    zoom,
                    zoom_lens.clone(),
                );

                let toolbar = zoom_toolbar_quiet(diagram_key, zoom, theme, zoom_lens)
                    .h(TOOLBAR_H)
                    .px(10.0)
                    .shrink_by(0.0);

                col()
                    .key(diagram_key.to_owned())
                    .motion(rune::Spring::NONE)
                    .role("region")
                    .label(diagram_a11y_label(trimmed))
                    .w_full()
                    .h(vh)
                    .min_w(0.0)
                    .min_h(0.0)
                    .child(toolbar)
                    .child(
                        el().key(capture_key.to_owned())
                            .w_full()
                            .h(canvas_h)
                            .min_w(0.0)
                            .min_h(0.0)
                            .child(canvas),
                    )
            }
            LookupResult::Failed(message) => col()
                .key(diagram_key.to_owned())
                .w_full()
                .h(vh)
                .min_w(0.0)
                .min_h(0.0)
                .padding(16.0)
                .scroll(rune::ScrollSpec::default())
                .child(error_fallback_card(diagram_key, trimmed, &message, theme)),
            LookupResult::Pending => col()
                .key(diagram_key.to_owned())
                .w_full()
                .h(vh)
                .min_w(0.0)
                .min_h(0.0)
                .padding(16.0)
                .center()
                .child(loading_placeholder_card(diagram_key, trimmed, theme)),
        }
    }

    /// Renders a Mermaid diagram filling a modal preview card stage (without a
    /// duplicate inner toolbar, since the card header hosts zoom controls).
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_preview_stage<S: 'static>(
        &self,
        diagram_key: &str,
        canvas_key: &str,
        capture_key: &str,
        source: &str,
        theme: WorkbenchTheme,
        viewport_w: f32,
        viewport_h: f32,
        zoom: &ZoomPan,
        zoom_lens: impl for<'a> Fn(&'a mut S) -> &'a mut ZoomPan + Clone + 'static,
    ) -> El {
        let vw = sanitize_viewport_width(viewport_w);
        let vh = viewport_h.max(120.0);
        let trimmed = source.trim();
        let outcome = self.resolve_cached_outcome(diagram_key, source, trimmed, theme);
        match outcome {
            LookupResult::Ready(diagram) => {
                let canvas = build_interactive_mermaid_canvas(
                    canvas_key.to_owned(),
                    diagram_a11y_label(trimmed),
                    &diagram,
                    [vw, vh],
                    24.0,
                    8.0,
                    zoom,
                    zoom_lens,
                );
                el().key(capture_key.to_owned())
                    .motion(rune::Spring::NONE)
                    .w_full()
                    .h(vh)
                    .min_w(0.0)
                    .min_h(0.0)
                    .child(canvas)
            }
            LookupResult::Failed(message) => col()
                .key(diagram_key.to_owned())
                .w_full()
                .h(vh)
                .min_w(0.0)
                .min_h(0.0)
                .padding(20.0)
                .scroll(rune::ScrollSpec::default())
                .child(error_fallback_card(diagram_key, trimmed, &message, theme)),
            LookupResult::Pending => col()
                .key(diagram_key.to_owned())
                .w_full()
                .h(vh)
                .min_w(0.0)
                .min_h(0.0)
                .padding(20.0)
                .center()
                .child(loading_placeholder_card(diagram_key, trimmed, theme)),
        }
    }

    fn resolve_cached_outcome(
        &self,
        diagram_key: &str,
        source: &str,
        trimmed: &str,
        theme: WorkbenchTheme,
    ) -> LookupResult {
        match self.lookup_or_schedule(source, trimmed, theme) {
            LookupResult::Ready(diagram) => {
                let mut inner = lock(&self.shared.inner);
                if inner.last_ready.len() >= MAX_CACHE_ENTRIES
                    && !inner.last_ready.contains_key(diagram_key)
                {
                    inner.last_ready.clear();
                }
                inner
                    .last_ready
                    .insert(diagram_key.to_owned(), (theme.dark, Arc::clone(&diagram)));
                LookupResult::Ready(diagram)
            }
            LookupResult::Pending => lock(&self.shared.inner)
                .last_ready
                .get(diagram_key)
                .filter(|(dark, _)| *dark == theme.dark)
                .map_or(LookupResult::Pending, |(_, d)| {
                    LookupResult::Ready(Arc::clone(d))
                }),
            failed => failed,
        }
    }

    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_zoomable_card_with_actions_and_hint<S: 'static>(
        &self,
        diagram_key: &str,
        source: &str,
        theme: WorkbenchTheme,
        max_width: f32,
        zoom: Option<&ZoomPan>,
        zoom_lens: impl for<'a> Fn(&'a mut S) -> &'a mut ZoomPan + Clone + 'static,
        on_select: Option<impl Fn(&mut S, &mut Tx) + Clone + 'static>,
        press_cursor: Cursor,
        press_hint: Option<String>,
        actions: El,
    ) -> El {
        self.render_zoomable_card_inner_styled(
            diagram_key,
            source,
            theme,
            max_width,
            zoom,
            zoom_lens,
            on_select,
            None::<fn(&mut S, &mut Tx)>,
            Some(actions),
            press_cursor,
            press_hint,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_zoomable_card_inner_styled<S: 'static>(
        &self,
        diagram_key: &str,
        source: &str,
        theme: WorkbenchTheme,
        max_width: f32,
        zoom: Option<&ZoomPan>,
        zoom_lens: impl for<'a> Fn(&'a mut S) -> &'a mut ZoomPan + Clone + 'static,
        on_edit: Option<impl Fn(&mut S, &mut Tx) + Clone + 'static>,
        on_export_png: Option<impl Fn(&mut S, &mut Tx) + Clone + 'static>,
        extra_actions: Option<El>,
        press_cursor: Cursor,
        press_hint: Option<String>,
    ) -> El {
        let frameless = on_edit.is_none() && on_export_png.is_none() && extra_actions.is_none();
        let viewport_w = sanitize_viewport_width(max_width);
        let trimmed = source.trim();
        let outcome = match self.lookup_or_schedule(source, trimmed, theme) {
            LookupResult::Ready(diagram) => {
                let mut inner = lock(&self.shared.inner);
                if inner.last_ready.len() >= MAX_CACHE_ENTRIES
                    && !inner.last_ready.contains_key(diagram_key)
                {
                    inner.last_ready.clear();
                }
                inner
                    .last_ready
                    .insert(diagram_key.to_owned(), (theme.dark, Arc::clone(&diagram)));
                LookupResult::Ready(diagram)
            }
            LookupResult::Pending => lock(&self.shared.inner)
                .last_ready
                .get(diagram_key)
                .filter(|(dark, _)| *dark == theme.dark)
                .map_or(LookupResult::Pending, |(_, d)| {
                    LookupResult::Ready(Arc::clone(d))
                }),
            failed => failed,
        };
        match outcome {
            LookupResult::Ready(diagram) => {
                let capture_key = format!("{diagram_key}-capture");
                let manual_zoom = zoom.is_some_and(|state| !state.fitted());
                if diagram.size[0] <= viewport_w + 16.0 && !manual_zoom {
                    let (w, h) = fitted_dimensions(diagram.size, viewport_w);
                    let capture_body = col()
                        .key(capture_key)
                        .label(diagram_a11y_label(trimmed))
                        .w_full()
                        .padding(if frameless { 4.0 } else { 12.0 })
                        .items_center()
                        .child(diagram.drawing(w, h).a11y_hidden());
                    if let Some(actions) = extra_actions {
                        // Fitted non-zoomed diagrams stay frameless (#583): transparent,
                        // borderless, and without a permanent "Mermaid" caption; the quiet
                        // icon strip reveals cleanly on hover/active caret.
                        let header = row()
                            .key(format!("{diagram_key}-header"))
                            .w_full()
                            .px(4.0)
                            .pt(2.0)
                            .items_center()
                            .child(spacer())
                            .child(actions);
                        let mut body =
                            attach_edit_press_styled(capture_body, on_edit, press_cursor);
                        if let Some(tip) = press_hint {
                            body = body.help(tip);
                        }
                        return col()
                            .key(diagram_key.to_owned())
                            .motion(rune::Spring::NONE)
                            .role("img")
                            .label(diagram_a11y_label(trimmed))
                            .w_full()
                            .child(header)
                            .child(body);
                    }
                    if on_export_png.is_some() {
                        let kit = theme.kit();
                        let header = append_card_actions(
                            row()
                                .key(format!("{diagram_key}-header"))
                                .w_full()
                                .px(4.0)
                                .py(4.0)
                                .gap(6.0)
                                .items_center()
                                .child(text("Mermaid").font(theme.mono_xs).color(theme.muted))
                                .child(spacer()),
                            diagram_key,
                            &kit,
                            on_export_png,
                            on_edit.clone(),
                        );
                        let mut body =
                            attach_edit_press_styled(capture_body, on_edit, press_cursor);
                        if let Some(tip) = press_hint {
                            body = body.help(tip);
                        }
                        return col()
                            .key(diagram_key.to_owned())
                            .motion(rune::Spring::NONE)
                            .role("img")
                            .label(diagram_a11y_label(trimmed))
                            .w_full()
                            .fill(diagram.surface)
                            .border_sides([1.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
                            .child(header)
                            .child(body);
                    }
                    let mut card = col()
                        .key(diagram_key.to_owned())
                        .motion(rune::Spring::NONE)
                        .role("img")
                        .label(diagram_a11y_label(trimmed))
                        .w_full()
                        .child(capture_body);
                    if !frameless {
                        card = card
                            .fill(diagram.surface)
                            .border_sides([1.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55));
                    }
                    return attach_edit_press(card, on_edit);
                }

                let default_zoom;
                let (active_zoom, initial) = if let Some(zoom) = zoom {
                    (zoom, None)
                } else {
                    default_zoom = std::rc::Rc::new(ZoomPan::new());
                    (default_zoom.as_ref(), Some(default_zoom.clone()))
                };
                let zoom_lens = measured_lens(zoom_lens, initial);
                let viewport_h =
                    diagram.size[1].clamp(ZOOM_VIEWPORT_MIN_HEIGHT, ZOOM_VIEWPORT_MAX_HEIGHT);
                let drawing_el = diagram.drawing(diagram.size[0], diagram.size[1]);
                let canvas = Canvas::new(zoom_lens.clone(), diagram.size, drawing_el)
                    .key(format!("{diagram_key}-canvas"))
                    .label(diagram_a11y_label(trimmed))
                    .min_scale(
                        0.35_f32
                            .min((viewport_w - 24.0) / diagram.size[0])
                            .min((viewport_h - 24.0) / diagram.size[1]),
                    )
                    .max_scale(4.0)
                    .padding(12.0)
                    .build(active_zoom, [viewport_w, viewport_h]);

                let toolbar = zoom_toolbar(
                    diagram_key,
                    active_zoom,
                    theme,
                    zoom_lens,
                    on_edit,
                    on_export_png,
                    extra_actions,
                );
                let mut container = col()
                    .key(diagram_key.to_owned())
                    .motion(rune::Spring::NONE)
                    .role("region")
                    .label(diagram_a11y_label(trimmed))
                    .w_full()
                    .child(toolbar)
                    .child(el().key(capture_key).w_full().h(viewport_h).child(canvas));
                if !frameless {
                    container = container
                        .fill(diagram.surface)
                        .border_sides([1.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55));
                }
                container
            }
            LookupResult::Failed(message) => {
                let mut card = error_fallback_card(diagram_key, trimmed, &message, theme);
                if let Some(actions) = extra_actions {
                    card = col()
                        .w_full()
                        .child(
                            row()
                                .w_full()
                                .px(4.0)
                                .py(4.0)
                                .items_center()
                                .child(text("Mermaid").font(theme.mono_xs).color(theme.muted))
                                .child(spacer())
                                .child(actions),
                        )
                        .child(card);
                }
                attach_edit_press(card, on_edit)
            }
            LookupResult::Pending => {
                let mut card = loading_placeholder_card(diagram_key, trimmed, theme);
                if let Some(actions) = extra_actions {
                    card = col()
                        .w_full()
                        .child(
                            row()
                                .w_full()
                                .px(4.0)
                                .py(4.0)
                                .items_center()
                                .child(text("Mermaid").font(theme.mono_xs).color(theme.muted))
                                .child(spacer())
                                .child(actions),
                        )
                        .child(card);
                }
                attach_edit_press(card, on_edit)
            }
        }
    }
}

/// Interactive `ZoomPan` canvas for Mermaid floating editor and preview cards:
/// wheel zooms around pointer, drag pans, double-click toggles zoom-in <-> fit.
#[allow(clippy::too_many_arguments)]
fn build_interactive_mermaid_canvas<S: 'static>(
    canvas_key: String,
    label: String,
    diagram: &MermaidDiagram,
    viewport: [f32; 2],
    padding: f32,
    max_scale: f32,
    zoom: &ZoomPan,
    zoom_lens: impl for<'a> Fn(&'a mut S) -> &'a mut ZoomPan + Clone + 'static,
) -> El {
    let cw = diagram.size[0].max(1.0);
    let ch = diagram.size[1].max(1.0);
    let fit_w = (viewport[0] - padding * 2.0).max(64.0) / cw;
    let fit_h = (viewport[1] - padding * 2.0).max(48.0) / ch;
    let min_scale = 0.2_f32.min(fit_w).min(fit_h).max(0.05);
    let (scale, [ox, oy]) = zoom.measure(ZoomPanGeom {
        content: [cw, ch],
        viewport,
        padding,
        min_scale,
        max_scale: max_scale.max(min_scale),
        grows: false,
        bounds: CanvasBounds::Bounded,
    });
    let cursor = match (zoom.panning(), zoom.overflows()) {
        (true, _) => Cursor::Grabbing,
        (false, true) => Cursor::Grab,
        _ => Cursor::ZoomIn,
    };
    let drawing_el = diagram
        .drawing(cw, ch)
        .absolute(ox, oy)
        .size(cw, ch)
        .origin(0.0, 0.0)
        .scale(scale)
        .live_offset(zoom.pan_live_binding());

    let focus_key = canvas_key.clone();
    let drag_lens = zoom_lens.clone();
    let wheel_lens = zoom_lens.clone();
    let mag_lens = zoom_lens.clone();
    let key_lens = zoom_lens;
    el().key(canvas_key)
        .role("group")
        .label(label)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .clip_soft(0.0)
        .focusable(true)
        .cursor(cursor)
        .on_drag(move |s: &mut S, drag, tx| {
            let z = drag_lens(s);
            match drag.phase {
                Phase::Down => {
                    tx.focus(focus_key.clone(), false);
                    z.handle_drag(drag, tx);
                }
                Phase::Move => z.handle_drag(drag, tx),
                Phase::Up if drag.cancelled() => z.handle_drag(drag, tx),
                Phase::Up => {
                    let was_panning = z.panning();
                    if !was_panning && drag.clicks == 2 {
                        z.step_event(ZoomPanEvent::Up { clicks: 1 }, tx);
                        if z.fitted() {
                            let cur = z.scale().max(0.01);
                            let target = if cur < 0.95 {
                                1.0
                            } else {
                                (cur * 2.0).min(max_scale)
                            };
                            z.zoom_at(target, [drag.x, drag.y], tx);
                        } else {
                            z.fit(tx);
                        }
                    } else {
                        z.handle_drag(drag, tx);
                    }
                }
            }
        })
        .on_wheel(move |s: &mut S, ev, tx| {
            wheel_lens(s).handle_wheel_with_mode(ev, WheelMode::Zoom, tx)
        })
        .on_magnify(move |s: &mut S, ev, tx| {
            mag_lens(s).handle_magnify_with_mode(ev, WheelMode::Zoom, tx)
        })
        .on_key(move |s: &mut S, ev, tx| key_lens(s).handle_key(ev, tx))
        .child(drawing_el)
}
