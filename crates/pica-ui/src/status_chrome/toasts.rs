//! Unified Top-Center transient toast stack.
//!
//! All severities (`Info`, `Success`, `Warning`, `Error`) share one calm,
//! pointer-passthrough Top-Center stack pinned below the titlebar:
//! - **Newest on top** (slot 1 below titlebar), older entries slide down (`gap: 6pt`).
//! - **Enforced finite positive durations**: `Info/Success` 3.0s, action 5.0s,
//!   `Warning` 5.5s, `Error` 7.0s (no infinite toasts).
//! - **In-place deduplication**: matching `(severity, title, description)` or
//!   explicit `key` refreshes countdown in place without stacking duplicates.
//! - **Max 3 visible + severity protection**: evicts oldest `Info/Success` first;
//!   `Info/Success` never displaces an unread `Warning/Error`.
//! - **Hover / focus / window-blur pauses the ENTIRE stack** so interacting with
//!   one toast never causes neighboring cards to disappear mid-click.
//! - **Guaranteed wake fallback**: `next_due()` reschedules `Tx::wake_at` during
//!   `poll()` even when a toast was pushed without a `Tx` reference.

use std::collections::BTreeSet;

use pica_workbench::RuntimeErrorSeverity;
use rune::{
    Color, Edge, El, Icon, LiveRegion, Spring, SpringPair, Transition, Tx, col, el, icon, row, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, glyphs};

use super::{
    ACTION_TOAST_SECS, DEFAULT_TOAST_SECS, ERROR_TOAST_SECS, ResultAction, TOP_CENTER_TOAST_KEY,
    TaskActionPayload, WARNING_TOAST_SECS,
};
use crate::elevation::{ElevationLevel, apply_elevation};
use crate::text_bounds::BoundedElExt;
use crate::theme::WorkbenchTheme;
pub(crate) use crate::ui_kit::ToastSeverity;

/// Maximum number of simultaneously visible toasts in the Top-Center stack.
pub(crate) const MAX_VISIBLE_TOASTS: usize = 3;

/// Content stored inside each entry of [`ToastHost`].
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
    /// Optional requested finite duration in seconds (always clamped positive).
    pub duration_secs: Option<f64>,
}

#[derive(Clone, Debug)]
pub(crate) struct ToastEntry {
    pub(crate) id: u64,
    pub(crate) key: String,
    dedup_key: Option<String>,
    pub(crate) options: ToastItem,
    pub(crate) duration_secs: f64,
    remaining_secs: f64,
    resumed_at: Option<f64>,
    needs_clock_rebase: bool,
}

impl ToastEntry {
    fn remaining_at(&self, now: f64) -> f64 {
        match self.resumed_at {
            Some(started) => (self.remaining_secs - (now - started).max(0.0)).max(0.0),
            None => self.remaining_secs.max(0.0),
        }
    }

    fn due_at(&self) -> Option<f64> {
        self.resumed_at.map(|started| started + self.remaining_secs)
    }

    fn pause_at(&mut self, now: f64) {
        if let Some(started) = self.resumed_at.take() {
            self.remaining_secs = (self.remaining_secs - (now - started).max(0.0)).max(0.0);
        }
    }

    fn resume_at(&mut self, now: f64) {
        if self.resumed_at.is_none() {
            self.resumed_at = Some(now);
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn remaining_secs(&self) -> f64 {
        self.remaining_secs
    }
}

fn severity_priority(severity: ToastSeverity) -> u8 {
    match severity {
        ToastSeverity::Info | ToastSeverity::Success => 0,
        ToastSeverity::Warning | ToastSeverity::Error => 1,
    }
}

/// Resolves a guaranteed positive, finite auto-dismiss duration for a toast.
#[must_use]
pub(crate) fn resolve_toast_duration(
    severity: ToastSeverity,
    has_action: bool,
    requested: Option<f64>,
) -> f64 {
    if let Some(secs) = requested
        && secs.is_finite()
        && secs > 0.0
    {
        return secs.clamp(0.5, 30.0);
    }
    match severity {
        ToastSeverity::Error => ERROR_TOAST_SECS,
        ToastSeverity::Warning => WARNING_TOAST_SECS,
        ToastSeverity::Info | ToastSeverity::Success => {
            if has_action {
                ACTION_TOAST_SECS
            } else {
                DEFAULT_TOAST_SECS
            }
        }
    }
}

/// Per-window unified Top-Center transient toast stack.
#[derive(Clone, Debug)]
pub(crate) struct ToastHost {
    entries: Vec<ToastEntry>,
    next_id: u64,
    last_now: f64,
    has_observed_clock: bool,
    window_focused: bool,
    hovered_ids: BTreeSet<u64>,
    focused_ids: BTreeSet<u64>,
    pending_runtime_errors: Vec<(RuntimeErrorSeverity, String)>,
}

impl Default for ToastHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ToastHost {
    /// Creates an empty unified top-center toast host.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
            last_now: 0.0,
            has_observed_clock: false,
            window_focused: true,
            hovered_ids: BTreeSet::new(),
            focused_ids: BTreeSet::new(),
            pending_runtime_errors: Vec::new(),
        }
    }

    /// Number of currently visible toasts (always `<= MAX_VISIBLE_TOASTS`).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no active toasts.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Active toast entries ordered newest-first (slot 0 = directly below titlebar).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn entries(&self) -> &[ToastEntry] {
        &self.entries
    }

    /// Clears all visible toasts and hover/focus pause tracking in tests.
    #[cfg(test)]
    pub(crate) fn clear_all(&mut self) {
        self.entries.clear();
        self.hovered_ids.clear();
        self.focused_ids.clear();
    }

    /// Most recently pushed active toast item (slot 0).
    #[must_use]
    pub(crate) fn latest(&self) -> Option<&ToastItem> {
        self.entries.first().map(|e| &e.options)
    }

    /// Whether countdown timers across the entire stack are currently paused.
    #[must_use]
    pub(crate) fn is_paused(&self) -> bool {
        !self.window_focused || !self.hovered_ids.is_empty() || !self.focused_ids.is_empty()
    }

    /// Earliest next logical clock timestamp when any active toast expires.
    /// Returns `None` while paused or empty.
    #[must_use]
    pub(crate) fn next_due(&self) -> Option<f64> {
        if self.is_paused() {
            return None;
        }
        self.entries
            .iter()
            .filter_map(ToastEntry::due_at)
            .min_by(f64::total_cmp)
    }

    /// Most recent logical clock observed by this host.
    #[must_use]
    pub(crate) fn last_clock(&self) -> f64 {
        self.last_now
    }

    /// Drains any real `Warning` / `Error` toast messages recorded since the
    /// last poll so `AppSubsystems::runtime_errors` stays complete across every
    /// call site (including direct `WindowState::push_toast_*` helpers).
    pub(crate) fn drain_runtime_errors(&mut self) -> Vec<(RuntimeErrorSeverity, String)> {
        std::mem::take(&mut self.pending_runtime_errors)
    }

    pub(crate) fn push_info(
        &mut self,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push_simple(ToastSeverity::Info, title, now, tx)
    }

    pub(crate) fn push_success(
        &mut self,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push_simple(ToastSeverity::Success, title, now, tx)
    }

    pub(crate) fn push_warning(
        &mut self,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push_simple(ToastSeverity::Warning, title, now, tx)
    }

    pub(crate) fn push_error(
        &mut self,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        self.push_simple(ToastSeverity::Error, title, now, tx)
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
        let duration = resolve_toast_duration(severity, true, None);
        let item = ToastItem {
            severity,
            title: title.into(),
            description,
            action: Some(action),
            duration_secs: Some(duration),
        };
        self.push(None, item, now, tx)
    }

    fn push_simple(
        &mut self,
        severity: ToastSeverity,
        title: impl Into<String>,
        now: f64,
        tx: Option<&mut Tx>,
    ) -> u64 {
        let duration = resolve_toast_duration(severity, false, None);
        self.push(
            None,
            ToastItem {
                severity,
                title: title.into(),
                description: None,
                action: None,
                duration_secs: Some(duration),
            },
            now,
            tx,
        )
    }

    /// Pushes a toast into the unified Top-Center stack enforcing:
    /// 1. Finite positive duration (never permanent)
    /// 2. In-place deduplication & timer refresh
    /// 3. Max 3 visible with `Warning`/`Error` protection over `Info`/`Success`
    /// 4. Newest on top (index 0)
    /// 5. Recording `Warning`/`Error` for the session runtime error log
    pub(crate) fn push(
        &mut self,
        key: Option<String>,
        mut item: ToastItem,
        now: f64,
        mut tx: Option<&mut Tx>,
    ) -> u64 {
        let needs_clock_rebase = tx.is_none() && now <= 0.0;
        let effective_now = if needs_clock_rebase {
            self.last_now
        } else if now > 0.0 || self.has_observed_clock {
            now.max(self.last_now)
        } else {
            0.0
        };
        if !needs_clock_rebase && effective_now > 0.0 {
            self.last_now = effective_now;
            self.has_observed_clock = true;
        }

        // Record real warnings/errors for the session runtime error log.
        match item.severity {
            ToastSeverity::Warning => {
                let full = format_error_log_message(&item);
                self.pending_runtime_errors
                    .push((RuntimeErrorSeverity::Warning, full));
            }
            ToastSeverity::Error => {
                let full = format_error_log_message(&item);
                self.pending_runtime_errors
                    .push((RuntimeErrorSeverity::Error, full));
            }
            ToastSeverity::Info | ToastSeverity::Success => {}
        }

        // Prune any already-expired entries before checking capacity/dedup.
        self.prune_expired(effective_now);

        let duration =
            resolve_toast_duration(item.severity, item.action.is_some(), item.duration_secs);
        item.duration_secs = Some(duration);
        let paused = self.is_paused();

        // Rule 2: In-place deduplication & timer refresh.
        if let Some(existing) = self.entries.iter_mut().find(|e| {
            (key.is_some() && e.dedup_key == key)
                || (e.options.severity == item.severity
                    && e.options.title == item.title
                    && e.options.description == item.description)
        }) {
            existing.options = item;
            existing.duration_secs = duration;
            existing.remaining_secs = duration;
            existing.resumed_at = (!paused).then_some(effective_now);
            existing.needs_clock_rebase = needs_clock_rebase;
            let id = existing.id;
            self.schedule_wake(tx.as_deref_mut());
            return id;
        }

        // Rule 3: Cap at MAX_VISIBLE_TOASTS (3) while protecting unread Warning/Error.
        if self.entries.len() >= MAX_VISIBLE_TOASTS {
            let incoming_prio = severity_priority(item.severity);
            let evict_idx = if incoming_prio == 0 {
                // Evict oldest Info/Success; NEVER evict an unread Warning/Error.
                self.entries
                    .iter()
                    .rposition(|e| severity_priority(e.options.severity) == 0)
            } else {
                // Prefer evicting oldest Info/Success; else FIFO oldest Warning/Error.
                self.entries
                    .iter()
                    .rposition(|e| severity_priority(e.options.severity) == 0)
                    .or_else(|| self.entries.len().checked_sub(1))
            };
            match evict_idx {
                Some(idx) => {
                    let removed = self.entries.remove(idx);
                    self.hovered_ids.remove(&removed.id);
                    self.focused_ids.remove(&removed.id);
                }
                None => {
                    // All 3 visible slots hold unread Warning/Error and incoming is Info/Success.
                    self.schedule_wake(tx.as_deref_mut());
                    return 0;
                }
            }
        }

        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let elem_key = key
            .clone()
            .unwrap_or_else(|| format!("{TOP_CENTER_TOAST_KEY}-{id}"));

        // Rule 1: Newest on top (slot 0).
        self.entries.insert(
            0,
            ToastEntry {
                id,
                key: elem_key,
                dedup_key: key,
                options: item,
                duration_secs: duration,
                remaining_secs: duration,
                resumed_at: (!paused).then_some(effective_now),
                needs_clock_rebase,
            },
        );
        self.schedule_wake(tx);
        id
    }

    pub(crate) fn dismiss(&mut self, id: u64, now: f64, mut tx: Option<&mut Tx>) {
        let was_paused = self.is_paused();
        if let Some(pos) = self.entries.iter().position(|e| e.id == id) {
            self.entries.remove(pos);
        }
        self.hovered_ids.remove(&id);
        self.focused_ids.remove(&id);
        self.sync_pause_transition(was_paused, now.max(self.last_now), tx.as_deref_mut());
        self.schedule_wake(tx);
    }

    pub(crate) fn set_entry_hovered(
        &mut self,
        id: u64,
        hovered: bool,
        now: f64,
        tx: Option<&mut Tx>,
    ) {
        let was_paused = self.is_paused();
        if hovered {
            if self.entries.iter().any(|e| e.id == id) {
                self.hovered_ids.insert(id);
            }
        } else {
            self.hovered_ids.remove(&id);
        }
        self.sync_pause_transition(was_paused, now.max(self.last_now), tx);
    }

    pub(crate) fn set_entry_focused(
        &mut self,
        id: u64,
        focused: bool,
        now: f64,
        tx: Option<&mut Tx>,
    ) {
        let was_paused = self.is_paused();
        if focused {
            if self.entries.iter().any(|e| e.id == id) {
                self.focused_ids.insert(id);
            }
        } else {
            self.focused_ids.remove(&id);
        }
        self.sync_pause_transition(was_paused, now.max(self.last_now), tx);
    }

    /// Pauses auto-dismiss timers while the OS window is blurred/hidden and resumes on focus.
    pub(crate) fn set_window_focused(&mut self, focused: bool, now: f64, tx: Option<&mut Tx>) {
        if self.window_focused == focused {
            return;
        }
        let was_paused = self.is_paused();
        self.window_focused = focused;
        self.sync_pause_transition(was_paused, now.max(self.last_now), tx);
    }

    /// Advances toast timers at `now` and ALWAYS reschedules `tx.wake_at(due)` for
    /// any active running toast so even toasts pushed without `tx` auto-dismiss reliably.
    pub(crate) fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        if now > 0.0 {
            self.has_observed_clock = true;
            // Rebase any toast that was pushed before the first observed frame clock.
            for entry in &mut self.entries {
                if entry.needs_clock_rebase {
                    entry.needs_clock_rebase = false;
                    if entry.resumed_at.is_some() {
                        entry.resumed_at = Some(now);
                    }
                }
            }
        }
        self.last_now = now.max(self.last_now);
        let closed = self.prune_expired(self.last_now);
        self.schedule_wake(Some(tx));
        closed
    }

    fn sync_pause_transition(&mut self, was_paused: bool, now: f64, tx: Option<&mut Tx>) {
        if now > 0.0 {
            self.last_now = now;
            self.has_observed_clock = true;
        }
        let is_paused = self.is_paused();
        if !was_paused && is_paused {
            for entry in &mut self.entries {
                entry.pause_at(now);
            }
        } else if was_paused && !is_paused {
            for entry in &mut self.entries {
                entry.resume_at(now);
            }
            self.schedule_wake(tx);
        }
    }

    fn prune_expired(&mut self, now: f64) -> bool {
        if self.is_paused() || self.entries.is_empty() {
            return false;
        }
        let before = self.entries.len();
        let mut removed_ids = Vec::new();
        self.entries.retain(|entry| {
            let keep = entry.remaining_at(now) > 1e-6;
            if !keep {
                removed_ids.push(entry.id);
            }
            keep
        });
        for id in removed_ids {
            self.hovered_ids.remove(&id);
            self.focused_ids.remove(&id);
        }
        self.entries.len() != before
    }

    fn schedule_wake(&self, tx: Option<&mut Tx>) {
        if let Some(tx) = tx
            && let Some(due) = self.next_due()
        {
            tx.wake_at(due);
        }
    }

    /// Renders the unified Top-Center toast stack pinned directly beneath the titlebar.
    ///
    /// The outer centering row is pointer- and wheel-passthrough; only individual
    /// toast cards respond to hover, focus, action clicks, and explicit close clicks.
    pub(crate) fn top_center_stack_view<S: 'static>(
        &self,
        theme: WorkbenchTheme,
        top_offset: f32,
        now: f64,
        lens: impl Fn(&mut S) -> &mut ToastHost + Clone + 'static,
        on_action: impl Fn(&mut S, ResultAction, &mut Tx) + Clone + 'static,
    ) -> Option<El> {
        if self.entries.is_empty() {
            return None;
        }
        let kit = theme.kit();
        let effective_now = now.max(self.last_now);
        let mut stack_col = col()
            .key(TOP_CENTER_TOAST_KEY)
            .items_center()
            .gap(6.0)
            .wheel_passes_below();

        for entry in &self.entries {
            stack_col = stack_col.child(build_toast_card(
                entry,
                effective_now,
                theme,
                &kit,
                lens.clone(),
                on_action.clone(),
            ));
        }

        Some(
            row()
                .key("top-center-toast-anchor")
                .pin(Some(0.0), Some(top_offset), Some(0.0), None)
                .justify_center()
                .wheel_passes_below()
                .child(stack_col),
        )
    }
}

fn build_toast_card<S: 'static>(
    entry: &ToastEntry,
    now: f64,
    theme: WorkbenchTheme,
    kit: &Kit,
    lens: impl Fn(&mut S) -> &mut ToastHost + Clone + 'static,
    on_action: impl Fn(&mut S, ResultAction, &mut Tx) + Clone + 'static,
) -> El {
    const TOAST_MIN_W: f32 = 240.0;
    const TOAST_MAX_W: f32 = 440.0;
    const TOAST_RADIUS: f32 = 10.0;
    const TOAST_PROGRESS_H: f32 = 2.0;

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
        .gap(2.0)
        .a11y_hidden()
        .child(
            text(item.title.clone())
                .key(format!("{}-title", entry.key))
                .font(theme.ui_strong)
                .color(theme.ink)
                .wrap_in_box(),
        );
    if let Some(description) = &item.description
        && !description.is_empty()
    {
        content = content.child(
            text(description.clone())
                .key(format!("{}-description", entry.key))
                .font(theme.detail)
                .color(theme.muted)
                .wrap_in_box(),
        );
    }

    let mut header = row()
        .key("top")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .items_center()
        .child(
            el().key("icon")
                .size(16.0, 16.0)
                .shrink_by(0.0)
                .center()
                .a11y_hidden()
                .child(icon(lead_icon, 14.0).color(tone)),
        )
        .child(content);

    if let Some(payload) = &item.action {
        let action_lens = lens;
        let cb = on_action;
        let action = payload.action.clone();
        header = header.child(
            Button::new(payload.display_label())
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    let clock = tx.clock();
                    action_lens(s).dismiss(id, clock, Some(tx));
                    cb(s, action.clone(), tx);
                })
                .build(kit)
                .cursor(rune::Cursor::Pointer)
                .key(format!("{}-action", entry.key))
                .shrink_by(0.0),
        );
    }

    let close_btn = IconButton::new(kit.glyph.close)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(rune::labels::label(rune::Label::Close))
        .on_press(move |s: &mut S, tx: &mut Tx| {
            let clock = tx.clock();
            close_lens(s).dismiss(id, clock, Some(tx));
        })
        .build(kit)
        .cursor(rune::Cursor::Pointer)
        .key(format!("{}-close", entry.key))
        .shrink_by(0.0);

    header = header.child(close_btn);

    let border_color = match item.severity {
        ToastSeverity::Error => theme.error.alpha(if theme.dark { 0.42 } else { 0.34 }),
        ToastSeverity::Warning => theme.warning.alpha(if theme.dark { 0.42 } else { 0.34 }),
        ToastSeverity::Info | ToastSeverity::Success => {
            theme.rule.alpha(if theme.dark { 0.72 } else { 0.90 })
        }
    };

    let fraction = (entry.remaining_at(now) / entry.duration_secs.max(0.1)).clamp(0.0, 1.0) as f32;
    let progress_bar = el()
        .key("progress-clip")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .clip_rounded(TOAST_RADIUS)
        .a11y_hidden()
        .child(
            row()
                .key("progress")
                .pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(TOAST_PROGRESS_H)
                .fill(theme.rule.alpha(0.22))
                .a11y_hidden()
                .child(
                    el().key("progress-fill")
                        .h_full()
                        .w_frac(fraction)
                        .fill(tone.alpha(0.75))
                        .a11y_hidden(),
                ),
        );

    let surface = apply_elevation(
        col()
            .min_w(TOAST_MIN_W)
            .max_w(TOAST_MAX_W)
            .radius(TOAST_RADIUS)
            .fill(theme.raised)
            .border(1.0, border_color),
        ElevationLevel::Toast,
        theme.dark,
    )
    .child(
        col()
            .key("toast-inner")
            .w_full()
            .min_w(0.0)
            .pl(12.0)
            .pr(6.0)
            .py(7.0)
            .clip_rounded(TOAST_RADIUS)
            .child(header),
    )
    .child(progress_bar);

    let mut card = el()
        .key(entry.key.clone())
        .role(role)
        .label(item.title.clone())
        .live_region(live)
        .frame_motion(Spring::SNAPPY)
        .on_hover_change(move |s: &mut S, over, tx| {
            hover_lens(s).set_entry_hovered(id, over, tx.clock(), Some(tx));
        })
        .on_focus_within_change(move |s: &mut S, focused, tx| {
            focus_lens(s).set_entry_focused(id, focused, tx.clock(), Some(tx));
        })
        .child(surface)
        .transition(
            Transition::move_edge(Edge::Top)
                .combined(Transition::opacity())
                .springs(SpringPair::new(Spring::SNAPPY, Spring::SMOOTH)),
        );
    if let Some(description) = &item.description {
        card = card.description(description.clone());
    }
    card
}

fn format_error_log_message(item: &ToastItem) -> String {
    match &item.description {
        Some(desc) if !desc.trim().is_empty() => format!("{} — {}", item.title, desc.trim()),
        _ => item.title.clone(),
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
