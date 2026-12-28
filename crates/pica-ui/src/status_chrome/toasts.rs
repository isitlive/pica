//! Split Sonner-style transient toast host: top-center micro-confirmations
//! (`top_stack`) and bottom-right actionable warning/error alerts (`bottom_stack`)
//! with independent hover/focus pause and OS window focus pause (`ToastPage`).

#[cfg(test)]
use super::STATUS_BAR_HEIGHT;
use super::{
    ACTION_TOAST_SECS, DEFAULT_TOAST_SECS, ERROR_TOAST_SECS, ResultAction, TOP_CENTER_TOAST_KEY,
    TaskActionPayload,
};
use crate::elevation::{ElevationLevel, apply_elevation};
use crate::text_bounds::BoundedElExt;
use crate::theme::{WorkbenchTheme, frosted_surface};
pub(crate) use crate::ui_kit::ToastSeverity;
use crate::ui_kit::{Tone, action_chip_tx};
use rune::{
    Color, Edge, El, Icon, LiveRegion, Spring, SpringPair, Transition, Tx, col, el, icon, row, text,
};
#[cfg(test)]
use rune_kit::ToastRegion;
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Toast, ToastEffect,
    ToastEvent, ToastPage, ToastStack, glyphs,
};

/// Screen surface determined strictly by task granularity and urgency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastPlacement {
    /// **Top-Center Micro-Toast**: instant or completed single-step confirmations.
    TopCenter,
    /// **Bottom-Right Alert / Progress Region**: actionable Errors & Warnings.
    BottomRight,
}

/// Content stored inside each entry of [`ToastHost`]'s [`rune_kit::ToastStack`]s.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToastItem {
    /// Severity tone and live-region role.
    pub severity: ToastSeverity,
    /// Primary toast headline.
    pub title: String,
    /// Optional supporting description line.
    pub description: Option<String>,
    /// Optional clickable primary action.
    pub action: Option<TaskActionPayload>,
    /// Auto-dismiss duration in seconds (`None` = persistent until dismissed).
    pub duration_secs: Option<f64>,
}

impl ToastItem {
    /// Resolves screen placement from severity/granularity.
    #[must_use]
    pub(crate) const fn placement(&self) -> ToastPlacement {
        match self.severity {
            ToastSeverity::Info | ToastSeverity::Success => ToastPlacement::TopCenter,
            ToastSeverity::Warning | ToastSeverity::Error => ToastPlacement::BottomRight,
        }
    }
}

/// Per-window split transient toast queue backed by two independent
/// [`rune_kit::ToastStack`] state machines (Top-Center vs. Bottom-Right).
#[derive(Clone, Debug)]
pub(crate) struct ToastHost {
    pub(super) top_stack: ToastStack<ToastItem>,
    pub(super) bottom_stack: ToastStack<ToastItem>,
    next_key: u64,
    last_now: f64,
    window_focused: bool,
    push_seq: u64,
    top_push_seq: u64,
    bottom_push_seq: u64,
}

impl Default for ToastHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ToastHost {
    /// Creates an empty split toast host.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            top_stack: ToastStack::default(),
            bottom_stack: ToastStack::default(),
            next_key: 1,
            last_now: 0.0,
            window_focused: true,
            push_seq: 0,
            top_push_seq: 0,
            bottom_push_seq: 0,
        }
    }

    /// Number of currently visible/queued toasts across both surfaces.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.top_stack.entries().len() + self.bottom_stack.entries().len()
    }

    /// Whether there are no active toasts on either surface.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.top_stack.entries().is_empty() && self.bottom_stack.entries().is_empty()
    }

    /// Most recently pushed active toast item.
    #[must_use]
    pub(crate) fn latest(&self) -> Option<&ToastItem> {
        let top = self.top_stack.entries().last();
        let bottom = self.bottom_stack.entries().last();
        match (top, bottom) {
            (Some(t), Some(b)) => {
                if self.bottom_push_seq >= self.top_push_seq {
                    Some(&b.options)
                } else {
                    Some(&t.options)
                }
            }
            (Some(t), None) => Some(&t.options),
            (None, Some(b)) => Some(&b.options),
            (None, None) => None,
        }
    }

    /// Earliest next logical clock timestamp when any running toast auto-dismisses.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn next_due(&self) -> Option<f64> {
        match (self.top_stack.next_due(), self.bottom_stack.next_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Returns `true` when the bottom-right alert stack is expanded (hovered or focused).
    #[must_use]
    pub(crate) fn is_bottom_expanded(&self) -> bool {
        self.bottom_stack.stack().expanded()
    }

    /// Most recent logical clock observed by this host.
    #[must_use]
    pub(crate) fn last_clock(&self) -> f64 {
        self.last_now
    }

    pub(crate) fn push_info(
        &mut self,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push_simple(ToastSeverity::Info, title, DEFAULT_TOAST_SECS, now, tx)
    }

    pub(crate) fn push_success(
        &mut self,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push_simple(ToastSeverity::Success, title, DEFAULT_TOAST_SECS, now, tx)
    }

    pub(crate) fn push_warning(
        &mut self,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push_simple(ToastSeverity::Warning, title, ACTION_TOAST_SECS, now, tx)
    }

    pub(crate) fn push_error(
        &mut self,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push_simple(ToastSeverity::Error, title, ERROR_TOAST_SECS, now, tx)
    }

    pub(crate) fn push_with_action(
        &mut self,
        severity: ToastSeverity,
        title: impl Into<String>,
        description: Option<String>,
        action: TaskActionPayload,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        let secs = if severity == ToastSeverity::Error {
            ERROR_TOAST_SECS
        } else {
            ACTION_TOAST_SECS
        };
        let item = ToastItem {
            severity,
            title: title.into(),
            description,
            action: Some(action),
            duration_secs: Some(secs),
        };
        self.push(None, item, now, tx)
    }

    fn push_simple(
        &mut self,
        severity: ToastSeverity,
        title: impl Into<String>,
        secs: f64,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push(
            None,
            ToastItem {
                severity,
                title: title.into(),
                description: None,
                action: None,
                duration_secs: Some(secs),
            },
            now,
            tx,
        )
    }

    pub(crate) fn dismiss_top_center(&mut self, now: f64, tx: Option<&mut Tx>) {
        self.step_top(ToastEvent::Dismissed { id: None, now }, now, tx);
    }

    /// Pushes a custom [`ToastItem`] into its surface's independent [`ToastStack`].
    pub(crate) fn push(
        &mut self,
        key: Option<String>,
        mut item: ToastItem,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        let is_top = item.placement() == ToastPlacement::TopCenter;
        if item.duration_secs.is_none() {
            item.duration_secs = Some(if is_top {
                if item.action.is_some() {
                    ACTION_TOAST_SECS
                } else {
                    DEFAULT_TOAST_SECS
                }
            } else if item.severity == ToastSeverity::Error {
                ERROR_TOAST_SECS
            } else {
                ACTION_TOAST_SECS
            });
        }
        let key = key.unwrap_or_else(|| {
            if is_top {
                TOP_CENTER_TOAST_KEY.to_owned()
            } else {
                let seq = self.next_key;
                self.next_key = self.next_key.saturating_add(1);
                format!("toast-{seq}")
            }
        });
        let secs = item.duration_secs;
        let ev = ToastEvent::Shown {
            key: key.clone(),
            options: item,
            secs,
            now,
        };
        self.push_seq = self.push_seq.saturating_add(1);
        if is_top {
            self.top_push_seq = self.push_seq;
        } else {
            self.bottom_push_seq = self.push_seq;
        }
        if is_top {
            self.step_top(ev, now, tx);
            self.top_stack
                .entries()
                .iter()
                .rev()
                .find(|e| e.key == key)
                .map_or(0, |e| e.id)
        } else {
            self.step_bottom(ev, now, tx);
            self.bottom_stack
                .entries()
                .iter()
                .rev()
                .find(|e| e.key == key)
                .map_or(0, |e| e.id)
        }
    }

    pub(crate) fn dismiss(&mut self, id: u64, now: f64, mut tx: Option<&mut Tx>) {
        if self.top_stack.entries().iter().any(|e| e.id == id) {
            self.step_top(
                ToastEvent::Dismissed { id: Some(id), now },
                now,
                tx.as_deref_mut(),
            );
        }
        if self.bottom_stack.entries().iter().any(|e| e.id == id) {
            self.step_bottom(ToastEvent::Dismissed { id: Some(id), now }, now, tx);
        }
    }

    pub(crate) fn set_top_hovered(&mut self, hovered: bool, now: f64, tx: Option<&mut Tx>) {
        let ev = if hovered {
            ToastEvent::PointerOver { now }
        } else {
            ToastEvent::PointerLeft { now }
        };
        self.step_top(ev, now, tx);
    }

    pub(crate) fn set_bottom_hovered(&mut self, hovered: bool, now: f64, tx: Option<&mut Tx>) {
        let ev = if hovered {
            ToastEvent::PointerOver { now }
        } else {
            ToastEvent::PointerLeft { now }
        };
        self.step_bottom(ev, now, tx);
    }

    /// Pauses or resumes both stacks when pointer hover/focus changes (test compat).
    #[cfg(test)]
    pub(crate) fn set_hovered(&mut self, hovered: bool, now: f64, mut tx: Option<&mut Tx>) {
        self.set_top_hovered(hovered, now, tx.as_deref_mut());
        self.set_bottom_hovered(hovered, now, tx);
    }

    /// Pauses auto-dismiss timers while the OS window is blurred/hidden and resumes on focus.
    pub(crate) fn set_window_focused(&mut self, focused: bool, now: f64, mut tx: Option<&mut Tx>) {
        if self.window_focused == focused {
            return;
        }
        self.window_focused = focused;
        let page = if focused {
            ToastPage::Shown
        } else {
            ToastPage::Hidden
        };
        self.step_top(ToastEvent::Page { page, now }, now, tx.as_deref_mut());
        self.step_bottom(ToastEvent::Page { page, now }, now, tx);
    }

    /// Advances toast timers at `now` across both stacks and schedules `tx.wake_at`.
    pub(crate) fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let a = self.step_top(ToastEvent::Tick { now }, now, Some(tx));
        let b = self.step_bottom(ToastEvent::Tick { now }, now, Some(tx));
        a || b
    }

    fn step_top(
        &mut self,
        event: ToastEvent<ToastItem>,
        now: f64,
        mut tx: Option<&mut Tx>,
    ) -> bool {
        self.last_now = now;
        let mut closed = false;
        for effect in self.top_stack.step(event) {
            match effect {
                ToastEffect::Closed(_) => closed = true,
                ToastEffect::WakeAt(due) => {
                    if let Some(tx) = tx.as_deref_mut() {
                        tx.wake_at(due);
                    }
                }
                ToastEffect::Pulse(_) => {}
            }
        }
        closed
    }

    fn step_bottom(
        &mut self,
        event: ToastEvent<ToastItem>,
        now: f64,
        mut tx: Option<&mut Tx>,
    ) -> bool {
        self.last_now = now;
        let mut closed = false;
        for effect in self.bottom_stack.step(event) {
            match effect {
                ToastEffect::Closed(_) => closed = true,
                ToastEffect::WakeAt(due) => {
                    if let Some(tx) = tx.as_deref_mut() {
                        tx.wake_at(due);
                    }
                }
                ToastEffect::Pulse(_) => {}
            }
        }
        closed
    }
}

// ── view.rs ─────────────────────────────────────────────────────────────────
// Rendering for Top-Center micro-toast pills and Bottom-Right Sonner alert stacks.

impl ToastHost {
    #[cfg(test)]
    pub(crate) fn view<S: 'static>(
        &self,
        theme: WorkbenchTheme,
        now: f64,
        lens: impl Fn(&mut S) -> &mut ToastHost + Clone + 'static,
        on_action: impl Fn(&mut S, ResultAction, &mut Tx) + Clone + 'static,
    ) -> El {
        let mut container = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
        if let Some(top) = self.top_center_view(
            theme,
            crate::window::TITLEBAR_HEIGHT + 10.0,
            lens.clone(),
            on_action.clone(),
        ) {
            container = container.child(top);
        }
        container.child(self.bottom_right_view(theme, now, lens, on_action))
    }

    #[cfg(test)]
    pub(crate) fn top_center_view<S: 'static>(
        &self,
        theme: WorkbenchTheme,
        top_offset: f32,
        lens: impl Fn(&mut S) -> &mut ToastHost + Clone + 'static,
        on_action: impl Fn(&mut S, ResultAction, &mut Tx) + Clone + 'static,
    ) -> Option<El> {
        self.top_center_view_with_dismiss(theme, top_offset, lens, on_action, |_: &mut S| {})
    }

    pub(crate) fn top_center_view_with_dismiss<S: 'static>(
        &self,
        theme: WorkbenchTheme,
        top_offset: f32,
        lens: impl Fn(&mut S) -> &mut ToastHost + Clone + 'static,
        on_action: impl Fn(&mut S, ResultAction, &mut Tx) + Clone + 'static,
        on_dismiss: impl Fn(&mut S) + Clone + 'static,
    ) -> Option<El> {
        let entry = self.top_stack.entries().last()?;
        let id = entry.id;
        let item = &entry.options;
        let (lead_icon, tone, role) = toast_style(item.severity, theme);
        let pill_icon = if item.severity == ToastSeverity::Success {
            &glyphs::CHECK
        } else {
            lead_icon
        };
        let hover_lens = lens.clone();
        let focus_lens = lens.clone();
        let dismiss_lens = lens.clone();

        let label = match &item.description {
            Some(desc) if !desc.is_empty() => format!("{} · {desc}", item.title),
            _ => item.title.clone(),
        };

        let mut pill_row = row()
            .key(entry.key.clone())
            .role(role)
            .label(label.clone())
            .live_region(LiveRegion::Polite)
            .cursor(rune::Cursor::Pointer)
            .min_h(30.0)
            .max_w(460.0)
            .min_w(0.0)
            .pl(12.0)
            .pr(if item.action.is_some() { 6.0 } else { 12.0 })
            .py(4.0)
            .gap(8.0)
            .items_center()
            .hover_fill(theme.raised.alpha(if theme.dark { 0.96 } else { 0.98 }))
            .on_hover_change(move |s: &mut S, over, tx| {
                hover_lens(s).set_top_hovered(over, tx.clock(), Some(tx));
            })
            .on_focus_within_change(move |s: &mut S, focused, tx| {
                focus_lens(s).set_top_hovered(focused, tx.clock(), Some(tx));
            })
            .on_press(move |s: &mut S, tx: &mut Tx| {
                let clock = tx.clock();
                dismiss_lens(s).dismiss(id, clock, Some(tx));
                on_dismiss(s);
            })
            .child(icon(pill_icon, 13.0).color(tone).shrink_by(0.0))
            .child(
                text(label)
                    .key("toast-top-center-title")
                    .font(theme.label_sm)
                    .color(theme.ink)
                    .truncate()
                    .min_w(0.0)
                    .shrink(),
            );

        if let Some(payload) = &item.action {
            let action_lens = lens;
            let cb = on_action;
            let action = payload.action.clone();
            pill_row = pill_row.child(
                action_chip_tx(
                    "toast-inline-action",
                    payload.display_label(),
                    Tone::Accent,
                    false,
                    false,
                    theme,
                    move |s: &mut S, tx| {
                        let clock = tx.clock();
                        action_lens(s).dismiss(id, clock, Some(tx));
                        cb(s, action.clone(), tx);
                    },
                )
                .h(22.0)
                .radius(4.0),
            );
        }

        let pill = frosted_surface(pill_row, theme, 8.0).transition(
            Transition::move_edge(Edge::Top)
                .combined(Transition::opacity())
                .springs(SpringPair::new(Spring::SNAPPY, Spring::SMOOTH)),
        );

        Some(
            row()
                .key("top-center-toast-anchor")
                .pin(Some(0.0), Some(top_offset), Some(0.0), None)
                .justify_center()
                .wheel_passes_below()
                .child(pill),
        )
    }

    #[cfg(test)]
    pub(crate) fn bottom_right_view<S: 'static>(
        &self,
        theme: WorkbenchTheme,
        now: f64,
        lens: impl Fn(&mut S) -> &mut ToastHost + Clone + 'static,
        on_action: impl Fn(&mut S, ResultAction, &mut Tx) + Clone + 'static,
    ) -> El {
        let kit = theme.kit();
        let mut region = ToastRegion::new()
            .pin(None, None, Some(16.0), Some(STATUS_BAR_HEIGHT + 12.0))
            .gap(8.0);
        for el in self.build_bottom_right_alert_cards(theme, &kit, now, lens, on_action) {
            region = region.toast(el);
        }
        region.build(&kit)
    }

    pub(in crate::status_chrome) fn build_bottom_right_alert_cards<S: 'static>(
        &self,
        theme: WorkbenchTheme,
        kit: &Kit,
        now: f64,
        lens: impl Fn(&mut S) -> &mut ToastHost + Clone + 'static,
        on_action: impl Fn(&mut S, ResultAction, &mut Tx) + Clone + 'static,
    ) -> Vec<El> {
        const TOAST_WIDTH: f32 = 316.0;
        const TOAST_RADIUS: f32 = 8.0;
        const TOAST_PROGRESS_H: f32 = 2.5;
        const COLLAPSED_VISIBLE: usize = 3;

        let entries = self.bottom_stack.entries();
        let expanded = self.is_bottom_expanded();
        let visible_slice = if expanded || entries.len() <= COLLAPSED_VISIBLE {
            entries
        } else {
            &entries[entries.len() - COLLAPSED_VISIBLE..]
        };

        let mut cards = Vec::with_capacity(visible_slice.len());
        for entry in visible_slice {
            let id = entry.id;
            let item = &entry.options;
            let (lead_icon, tone, role) = toast_style(item.severity, theme);
            let live = if role == "alert" {
                LiveRegion::Assertive
            } else {
                LiveRegion::Polite
            };
            let hover_lens = lens.clone();
            let focus_lens = lens.clone();
            let close_lens = lens.clone();

            let mut content = col()
                .key("content")
                .contain_flex()
                .gap(3.0)
                .a11y_hidden()
                .child(
                    text(item.title.clone())
                        .key("title")
                        .font(theme.ui_strong)
                        .color(kit.c.text_base)
                        .wrap_in_box(),
                );
            if let Some(description) = &item.description {
                content = content.child(
                    text(description.clone())
                        .key("description")
                        .font(theme.detail)
                        .color(kit.c.text_muted)
                        .wrap_in_box(),
                );
            }

            let close_btn = IconButton::new(kit.glyph.close)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(rune::labels::label(rune::Label::Close))
                .on_press(move |s: &mut S| {
                    let host = close_lens(s);
                    let clock = host.last_clock();
                    host.dismiss(id, clock, None);
                })
                .build(kit)
                .cursor(rune::Cursor::Pointer)
                .key("close")
                .shrink_by(0.0);

            let top = row()
                .key("top")
                .w_full()
                .min_w(0.0)
                .gap(9.0)
                .items_start()
                .child(
                    el().key("icon")
                        .size(16.0, 18.0)
                        .shrink_by(0.0)
                        .center()
                        .a11y_hidden()
                        .child(icon(lead_icon, 14.5).color(tone)),
                )
                .child(content)
                .child(close_btn);

            let mut inner = col()
                .key("toast-inner")
                .w_full()
                .min_w(0.0)
                .px(10.0)
                .py(9.0)
                .gap(8.0)
                .clip_rounded(TOAST_RADIUS)
                .child(top);

            if let Some(payload) = &item.action {
                let action_lens = lens.clone();
                let cb = on_action.clone();
                let action = payload.action.clone();
                let btn = Button::new(payload.display_label())
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        let clock = tx.clock();
                        action_lens(s).dismiss(id, clock, Some(tx));
                        cb(s, action.clone(), tx);
                    })
                    .build(kit)
                    .cursor(rune::Cursor::Pointer);
                inner = inner.child(
                    row()
                        .key("actions")
                        .w_full()
                        .min_w(0.0)
                        .pl(25.0)
                        .gap(6.0)
                        .flex_wrap()
                        .child(btn),
                );
            }

            let mut surface = apply_elevation(
                col()
                    .w(TOAST_WIDTH)
                    .max_w(TOAST_WIDTH)
                    .min_w(0.0)
                    .radius(TOAST_RADIUS)
                    .fill(kit.c.layer_01),
                ElevationLevel::Toast,
                theme.dark,
            )
            .child(inner);

            if let Some(total) = item.duration_secs
                && let Some(fraction) = Toast::countdown_fraction(entry.timer, total, now)
            {
                let track = row()
                    .key("progress")
                    .pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(TOAST_PROGRESS_H)
                    .fill(kit.c.surface_base)
                    .a11y_hidden()
                    .child(
                        el().key("progress-fill")
                            .h_full()
                            .w_frac(fraction)
                            .fill(tone)
                            .a11y_hidden(),
                    );
                surface = surface.child(
                    el().key("progress-clip")
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .clip_rounded(TOAST_RADIUS)
                        .a11y_hidden()
                        .child(track),
                );
            }

            let mut toast_el = el()
                .key(entry.key.clone())
                .role(role)
                .label(item.title.clone())
                .live_region(live)
                .on_hover_change(move |s: &mut S, over, tx| {
                    hover_lens(s).set_bottom_hovered(over, tx.clock(), Some(tx));
                })
                .on_focus_within_change(move |s: &mut S, focused, tx| {
                    focus_lens(s).set_bottom_hovered(focused, tx.clock(), Some(tx));
                })
                .child(surface)
                .transition(Transition::move_edge(Edge::Bottom))
                .motion(Spring::new(0.28, 0.0));
            if let Some(description) = &item.description {
                toast_el = toast_el.description(description.clone());
            }
            cards.push(toast_el);
        }
        cards
    }
}

fn toast_style(
    severity: ToastSeverity,
    theme: WorkbenchTheme,
) -> (&'static Icon, Color, &'static str) {
    match severity {
        ToastSeverity::Info => (&glyphs::INFO, theme.info, "status"),
        ToastSeverity::Success => (&glyphs::CIRCLE_CHECK, theme.saved, "status"),
        ToastSeverity::Warning => (&glyphs::WARNING, theme.warning, "status"),
        ToastSeverity::Error => (&glyphs::CIRCLE_X, theme.error, "alert"),
    }
}
