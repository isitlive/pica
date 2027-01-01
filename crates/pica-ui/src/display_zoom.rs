//! Per-display whole-UI zoom calibration backed by Rune's native [`rune::Cx::zoom`].
//!
//! Instead of asking users to measure physical screen inches or viewing distance,
//! calibrating once on a physical monitor records its scale- and rotation-invariant
//! effective logical diagonal `L_eff* = L_win / zoom` in `state.toml`. When the OS
//! display scale changes (e.g. macOS "More Space", Windows 125%/150%/200%) or the
//! monitor rotates between landscape and portrait, Pica recomputes
//! `zoom = L_win / L_eff*` so perceived visual angle stays constant.

use pica_settings::DisplayZoomProfile;
use rune::{Cursor, El, Icon, Key, KeyEvent, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Slider};

use crate::i18n::tr;
use crate::status_chrome::STATUS_BAR_HEIGHT;
use crate::text_bounds::BoundedElExt;
use crate::theme::{WorkbenchTheme, frosted_surface};

/// Minimum allowed whole-UI zoom factor (`75%`).
pub(crate) const UI_ZOOM_MIN: f32 = 0.75;
/// Maximum allowed whole-UI zoom factor (`160%`).
pub(crate) const UI_ZOOM_MAX: f32 = 1.60;
/// Neutral unzoomed UI factor (`100%`).
pub(crate) const UI_ZOOM_DEFAULT: f32 = 1.00;

/// Ordered discrete steps for `Cmd+` / `Cmd-` and keyboard +/- adjustments.
pub(crate) const UI_ZOOM_STEPS: &[f32] = &[
    0.75, 0.80, 0.85, 0.90, 0.95, 1.00, 1.05, 1.10, 1.15, 1.20, 1.25, 1.30, 1.35, 1.40, 1.50, 1.60,
];

/// Quick-pick zoom percentage chips shown inside the floating calibration card.
pub(crate) const UI_ZOOM_PRESETS: &[f32] = &[0.85, 0.90, 1.00, 1.10, 1.15, 1.25, 1.40];

/// Element key of the floating display zoom calibration card.
pub(crate) const DISPLAY_ZOOM_CARD_KEY: &str = "display-zoom-calibration-card";
/// Element key of the status-bar zoom indicator button.
pub(crate) const STATUS_DISPLAY_ZOOM_KEY: &str = "status-display-zoom";

static ICON_DISPLAY: Icon = Icon {
    name: "pica-display",
    view: 16.0,
    body: r#"<rect x="1.75" y="2.5" width="12.5" height="8.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.35"/><path d="M5.5 13.5h5M8 11v2.5" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
};

/// Pure snapshot of the OS display currently hosting a Pica window.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DisplaySnapshot {
    /// Stable profile key persisted in `state.toml`.
    pub key: String,
    /// Human-readable display label (e.g. `"DELL U2723QE"`).
    pub label: String,
    /// Physical pixel dimensions `(w, h)`.
    pub physical_size: (u32, u32),
    /// Backing scale factor (`>= 1.0`).
    pub scale: f32,
    /// Logical width and height in OS window points (`physical_size / scale`).
    pub logical_size: (f32, f32),
    /// Rotation- and scaling-invariant logical diagonal `sqrt(lw^2 + lh^2)`.
    pub logical_diagonal: f32,
}

impl DisplaySnapshot {
    /// Extracts a normalized [`DisplaySnapshot`] from Rune's live [`rune::Display`].
    #[must_use]
    pub(crate) fn from_rune_display(display: &rune::Display) -> Self {
        let scale = if display.scale.is_finite() && display.scale > 0.0 {
            display.scale as f32
        } else {
            1.0
        };
        let lw = (display.size.0 as f32 / scale).max(1.0);
        let lh = (display.size.1 as f32 / scale).max(1.0);
        let logical_diagonal = lw.hypot(lh);
        let trimmed_name = display
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let is_generic = trimmed_name.is_some_and(|n| {
            n.eq_ignore_ascii_case("generic pnp monitor")
                || n.eq_ignore_ascii_case("unknown")
                || n.eq_ignore_ascii_case("virtual")
        });
        let key = if let Some(name) = trimmed_name
            && !is_generic
        {
            name.to_owned()
        } else if let Some(native_id) = display.native_id() {
            format!("display:{native_id:?}")
        } else if display.primary {
            "primary".to_owned()
        } else {
            format!("display:{}x{}", display.size.0, display.size.1)
        };
        let label = trimmed_name.map_or_else(|| tr("display_zoom.primary_display"), str::to_owned);
        Self {
            key,
            label,
            physical_size: display.size,
            scale,
            logical_size: (lw, lh),
            logical_diagonal,
        }
    }

    /// Concise hardware readout like `"2560×1440 · 2x"` or `"1920×1080 · 1.5x"`.
    #[must_use]
    pub(crate) fn spec_badge(&self) -> String {
        let w = self.logical_size.0.round() as u32;
        let h = self.logical_size.1.round() as u32;
        let scale_str = if (self.scale - self.scale.round()).abs() < 0.01 {
            format!("{}x", self.scale.round() as u32)
        } else {
            let raw = format!("{:.2}", self.scale);
            let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
            format!("{trimmed}x")
        };
        format!("{w}×{h} · {scale_str}")
    }
}

/// Per-window UI zoom & live calibration state owned inside `WindowSubsystems`.
#[derive(Clone, Debug)]
pub(crate) struct WindowDisplayZoomState {
    /// Active display hosting this window, if known.
    pub current_display: Option<DisplaySnapshot>,
    /// Last `WindowPlacement::display` rect reported by Rune for this window.
    pub last_placement_display: Option<((i32, i32), (u32, u32))>,
    /// Active whole-UI zoom factor applied via `Cx::zoom`.
    pub zoom: f32,
    /// Whether the interactive floating calibration card is currently open.
    pub calibrating: bool,
    /// Last observed global `App::on_displays` change generation.
    pub last_displays_epoch: u64,
}

impl Default for WindowDisplayZoomState {
    fn default() -> Self {
        Self {
            current_display: None,
            last_placement_display: None,
            zoom: UI_ZOOM_DEFAULT,
            calibrating: false,
            last_displays_epoch: 0,
        }
    }
}

impl WindowDisplayZoomState {
    /// Clamped, finite UI zoom factor for `Cx::zoom`.
    #[must_use]
    pub(crate) fn effective_zoom(&self) -> f32 {
        clamp_zoom(self.zoom)
    }

    /// Rounded whole-percent readout (`75..=160`).
    #[must_use]
    pub(crate) fn zoom_percent(&self) -> u16 {
        (self.effective_zoom() * 100.0).round() as u16
    }

    /// Whether zoom differs meaningfully from `100%`.
    #[must_use]
    pub(crate) fn is_custom(&self) -> bool {
        (self.effective_zoom() - UI_ZOOM_DEFAULT).abs() >= 0.005
    }

    /// Stable persistence key for the current display (falling back to `"primary"`).
    #[must_use]
    pub(crate) fn display_key(&self) -> &str {
        self.current_display
            .as_ref()
            .map_or("primary", |d| d.key.as_str())
    }

    /// Human-readable display title for the calibration card, settings, and tooltips.
    #[must_use]
    pub(crate) fn display_label(&self) -> String {
        self.current_display
            .as_ref()
            .map_or_else(|| tr("display_zoom.primary_display"), |d| d.label.clone())
    }

    /// Compact logical resolution & scale badge when a display is known.
    #[must_use]
    pub(crate) fn display_spec_badge(&self) -> Option<String> {
        self.current_display
            .as_ref()
            .map(DisplaySnapshot::spec_badge)
    }
}

impl WindowDisplayZoomState {
    /// Logical diagonal of the active display, or a sane desktop fallback (`1800 pt`).
    #[must_use]
    pub(crate) fn logical_diagonal(&self) -> f32 {
        self.current_display
            .as_ref()
            .map_or(1800.0, |d| d.logical_diagonal)
    }
}

/// Synchronizes one window's active display snapshot and saved zoom profile.
/// Returns `true` when the resolved display or zoom factor changed.
pub(crate) fn sync_window_display(
    state: &mut crate::state::WorkbenchState,
    window_key: &str,
    placement_display: Option<((i32, i32), (u32, u32))>,
    displays: &[rune::Display],
    tx: Option<&mut Tx>,
) -> bool {
    let epoch = state
        .app
        .displays_epoch
        .load(std::sync::atomic::Ordering::Relaxed);
    let isolated = state.isolated;
    let mut new_monitor_toast: Option<(String, String)> = None;
    let changed = state
        .with_window_mut(window_key, |window| {
            let effective_rect =
                placement_display.or(window.sub.display_zoom.last_placement_display);
            if placement_display.is_some() {
                window.sub.display_zoom.last_placement_display = placement_display;
            }
            window.sub.display_zoom.last_displays_epoch = epoch;
            let Some(snap) = resolve_display_for_rect(effective_rect, displays) else {
                return false;
            };
            let prev_display = window.sub.display_zoom.current_display.clone();
            let prev_zoom = window.sub.display_zoom.zoom;
            let next_zoom = window
                .sub
                .session_persistence
                .app_state
                .display_zoom(&snap.key)
                .map_or(UI_ZOOM_DEFAULT, |profile| {
                    effective_zoom_for_profile(profile, snap.logical_diagonal)
                });
            let is_new = !isolated
                && !rune::is_headless()
                && window
                    .sub
                    .session_persistence
                    .app_state
                    .observe_display(&snap.key);
            if is_new {
                window.sub.session_persistence.save_app_state_async();
                new_monitor_toast = Some((snap.key.clone(), snap.label.clone()));
            }
            window.sub.display_zoom.current_display = Some(snap.clone());
            window.sub.display_zoom.zoom = next_zoom;
            prev_display.as_ref() != Some(&snap) || (prev_zoom - next_zoom).abs() >= 0.005
        })
        .unwrap_or(false);

    if let Some((display_key, label)) = new_monitor_toast {
        let now = state
            .windows
            .get(window_key)
            .map_or(0.0, |w| w.sub.last_clock_secs);
        let item = crate::status_chrome::ToastItem {
            severity: crate::status_chrome::ToastSeverity::Info,
            title: crate::i18n::tr_fmt!("display_zoom.new_display_toast", name => label),
            description: Some(tr("display_zoom.new_display_desc")),
            action: Some(crate::status_chrome::TaskActionPayload::new(
                crate::status_chrome::ResultAction::OpenDisplayCalibration,
            )),
            duration_secs: Some(crate::status_chrome::WARNING_TOAST_SECS),
        };
        if let Some(w) = state.windows.get_mut(window_key) {
            w.sub
                .toasts
                .push(Some(format!("new-display:{display_key}")), item, now, tx);
        }
    }
    changed
}

/// Refreshes one window's active display against live `rune::displays()`.
pub(crate) fn refresh_window_display(
    state: &mut crate::state::WorkbenchState,
    window_key: &str,
    tx: Option<&mut Tx>,
) -> bool {
    let displays = rune::displays();
    sync_window_display(state, window_key, None, &displays, tx)
}

/// Opens the interactive floating display calibration card for `window_key`.
pub(crate) fn open_calibration(
    state: &mut crate::state::WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) {
    let _ = refresh_window_display(state, window_key, None);
    state.with_window_mut(window_key, |window| {
        if window.settings_panel.is_open() {
            window.settings_panel.set_open(false);
        }
        window.sub.clear_popover();
        window.sub.display_zoom.calibrating = true;
    });
    tx.focus_when_shown(DISPLAY_ZOOM_CARD_KEY, false);
}

/// Toggles the floating display calibration card for `window_key`.
pub(crate) fn toggle_calibration(
    state: &mut crate::state::WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) {
    let currently_open = state
        .windows
        .get(window_key)
        .is_some_and(|w| w.sub.display_zoom.calibrating);
    if currently_open {
        apply_action(state, window_key, DisplayZoomAction::Close, tx);
    } else {
        open_calibration(state, window_key, tx);
    }
}

/// Applies one [`DisplayZoomAction`] to `window_key`, persisting the resulting
/// scale-invariant profile for that physical display and syncing any sibling
/// windows currently hosted on the same display.
pub(crate) fn apply_action(
    state: &mut crate::state::WorkbenchState,
    window_key: &str,
    action: DisplayZoomAction,
    tx: &mut Tx,
) {
    if state
        .windows
        .get(window_key)
        .is_some_and(|w| w.sub.display_zoom.current_display.is_none())
    {
        let _ = refresh_window_display(state, window_key, None);
    }
    match action {
        DisplayZoomAction::Close => {
            state.with_window_mut(window_key, |window| {
                window.sub.display_zoom.calibrating = false;
                crate::window::shortcuts::restore_surface_focus(window, tx);
            });
        }
        DisplayZoomAction::Reset => {
            let target_key = state.with_window_mut(window_key, |window| {
                let dkey = window.sub.display_zoom.display_key().to_owned();
                window.sub.display_zoom.zoom = UI_ZOOM_DEFAULT;
                if window
                    .sub
                    .session_persistence
                    .app_state
                    .clear_display_zoom(&dkey)
                {
                    window.sub.session_persistence.save_app_state_async();
                }
                dkey
            });
            if let Some(dkey) = target_key {
                for (k, w) in &mut state.windows {
                    if k != window_key && w.sub.display_zoom.display_key() == dkey {
                        w.sub.display_zoom.zoom = UI_ZOOM_DEFAULT;
                        w.sub
                            .session_persistence
                            .app_state
                            .clear_display_zoom(&dkey);
                    }
                }
            }
            tx.instant();
        }
        DisplayZoomAction::SetZoom(raw) => {
            commit_zoom_value(state, window_key, raw, tx);
        }
        DisplayZoomAction::Step(delta) => {
            let current = state
                .windows
                .get(window_key)
                .map_or(UI_ZOOM_DEFAULT, |w| w.sub.display_zoom.effective_zoom());
            let next = step_zoom(current, delta);
            if (next - UI_ZOOM_DEFAULT).abs() < 0.005 && delta == 0 {
                apply_action(state, window_key, DisplayZoomAction::Reset, tx);
            } else {
                commit_zoom_value(state, window_key, next, tx);
            }
        }
    }
}

fn commit_zoom_value(
    state: &mut crate::state::WorkbenchState,
    window_key: &str,
    raw: f32,
    tx: &mut Tx,
) {
    let snapped = (clamp_zoom(raw) * 100.0).round() / 100.0;
    let updated = state.with_window_mut(window_key, |window| {
        let dkey = window.sub.display_zoom.display_key().to_owned();
        let diag = window.sub.display_zoom.logical_diagonal();
        window.sub.display_zoom.zoom = snapped;
        if (snapped - UI_ZOOM_DEFAULT).abs() < 0.005 {
            window
                .sub
                .session_persistence
                .app_state
                .clear_display_zoom(&dkey);
            window.sub.session_persistence.save_app_state_async();
            (dkey, None)
        } else {
            let profile = calibrate_profile(snapped, diag);
            window
                .sub
                .session_persistence
                .app_state
                .set_display_zoom(&dkey, profile);
            window.sub.session_persistence.save_app_state_async();
            (dkey, Some(profile))
        }
    });
    if let Some((dkey, profile)) = updated {
        for (k, w) in &mut state.windows {
            if k != window_key && w.sub.display_zoom.display_key() == dkey {
                w.sub.display_zoom.zoom = snapped;
                if let Some(p) = profile {
                    w.sub
                        .session_persistence
                        .app_state
                        .set_display_zoom(&dkey, p);
                } else {
                    w.sub
                        .session_persistence
                        .app_state
                        .clear_display_zoom(&dkey);
                }
            }
        }
    }
    tx.instant();
}

/// Clamps any raw zoom factor into `[UI_ZOOM_MIN, UI_ZOOM_MAX]`, defaulting non-finite inputs to `1.0`.
#[must_use]
pub(crate) fn clamp_zoom(raw: f32) -> f32 {
    if raw.is_finite() {
        raw.clamp(UI_ZOOM_MIN, UI_ZOOM_MAX)
    } else {
        UI_ZOOM_DEFAULT
    }
}

/// Steps `current` one notch up (`delta > 0`) or down (`delta < 0`) along [`UI_ZOOM_STEPS`].
#[must_use]
pub(crate) fn step_zoom(current: f32, delta: i32) -> f32 {
    let cur = clamp_zoom(current);
    if delta > 0 {
        UI_ZOOM_STEPS
            .iter()
            .copied()
            .find(|&step| step > cur + 0.005)
            .unwrap_or(UI_ZOOM_MAX)
    } else if delta < 0 {
        UI_ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&step| step < cur - 0.005)
            .unwrap_or(UI_ZOOM_MIN)
    } else {
        UI_ZOOM_DEFAULT
    }
}

/// Builds a scale- and rotation-invariant [`DisplayZoomProfile`] for `zoom` on a
/// display with logical diagonal `logical_diagonal`.
#[must_use]
pub(crate) fn calibrate_profile(zoom: f32, logical_diagonal: f32) -> DisplayZoomProfile {
    let k = (clamp_zoom(zoom) * 100.0).round() / 100.0;
    let diag = if logical_diagonal.is_finite() && logical_diagonal >= 200.0 {
        logical_diagonal
    } else {
        1800.0
    };
    DisplayZoomProfile {
        effective_diagonal: (diag / k).clamp(200.0, 20_000.0),
        last_zoom: k,
    }
}

/// Computes the visual-angle-preserving zoom factor for `profile` at the display's
/// current `logical_diagonal` (snapped to 1% increments and clamped to `[0.75, 1.60]`).
#[must_use]
pub(crate) fn effective_zoom_for_profile(
    profile: DisplayZoomProfile,
    logical_diagonal: f32,
) -> f32 {
    if !profile.is_valid() {
        return UI_ZOOM_DEFAULT;
    }
    let raw = if logical_diagonal.is_finite() && logical_diagonal >= 200.0 {
        logical_diagonal / profile.effective_diagonal
    } else {
        profile.last_zoom
    };
    let snapped = (raw * 100.0).round() / 100.0;
    clamp_zoom(snapped)
}

/// Matches a window's placement display rect against `rune::displays()`, falling
/// back to the primary display (or first connected display).
#[must_use]
pub(crate) fn resolve_display_for_rect(
    placement_display: Option<((i32, i32), (u32, u32))>,
    displays: &[rune::Display],
) -> Option<DisplaySnapshot> {
    if displays.is_empty() {
        return None;
    }
    if let Some((pos, size)) = placement_display {
        if let Some(exact) = displays
            .iter()
            .find(|d| d.position == pos && d.size == size)
        {
            return Some(DisplaySnapshot::from_rune_display(exact));
        }
        // Fallback: largest overlapping display in physical desktop pixel space.
        let mut best_overlap = 0_i64;
        let mut best: Option<&rune::Display> = None;
        let ax0 = i64::from(pos.0);
        let ay0 = i64::from(pos.1);
        let ax1 = ax0 + i64::from(size.0);
        let ay1 = ay0 + i64::from(size.1);
        for d in displays {
            let bx0 = i64::from(d.position.0);
            let by0 = i64::from(d.position.1);
            let bx1 = bx0 + i64::from(d.size.0);
            let by1 = by0 + i64::from(d.size.1);
            let ow = (ax1.min(bx1) - ax0.max(bx0)).max(0);
            let oh = (ay1.min(by1) - ay0.max(by0)).max(0);
            let area = ow * oh;
            if area > best_overlap {
                best_overlap = area;
                best = Some(d);
            }
        }
        if let Some(found) = best {
            return Some(DisplaySnapshot::from_rune_display(found));
        }
    }
    let chosen = displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| displays.first())?;
    Some(DisplaySnapshot::from_rune_display(chosen))
}

/// Actions emitted by the interactive floating display calibration card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DisplayZoomAction {
    /// Set zoom directly to a specific factor (slider drag or preset chip).
    SetZoom(f32),
    /// Step zoom up (`+1`) or down (`-1`).
    Step(i32),
    /// Clear the current display's saved profile and reset to `100%`.
    Reset,
    /// Finish calibration and close the floating card.
    Close,
}

/// Renders the interactive floating **Adjust Display** calibration card pinned
/// bottom-center above the status bar so the user tunes visual angle directly
/// against their live workspace.
#[must_use]
pub(crate) fn display_zoom_calibration_card<S: 'static>(
    state: &WindowDisplayZoomState,
    viewport_width: f32,
    theme: WorkbenchTheme,
    on_action: impl Fn(&mut S, DisplayZoomAction, &mut Tx) + Clone + 'static,
) -> El {
    let kit = theme.kit();
    let zoom = state.effective_zoom();
    let pct = state.zoom_percent();
    let display_label = state.display_label();
    let spec_badge = state.display_spec_badge();
    let card_w = (viewport_width - 32.0).clamp(300.0, 500.0);

    let mut title_meta = row()
        .items_center()
        .gap(6.0)
        .grow(1.0)
        .min_w(0.0)
        .child(icon(&ICON_DISPLAY, 15.0).color(theme.accent).a11y_hidden())
        .child(
            text(tr("display_zoom.title"))
                .font(theme.ui_strong)
                .color(theme.ink)
                .shrink_by(0.0),
        )
        .child(
            text(display_label)
                .key("display-zoom-monitor-name")
                .font(theme.caption)
                .color(theme.muted)
                .min_w(0.0)
                .truncate(),
        );
    if let Some(spec) = spec_badge {
        title_meta = title_meta.child(
            text(spec)
                .font(theme.mono_xs)
                .color(theme.muted)
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(theme.sunken)
                .shrink_by(0.0),
        );
    }

    let header = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(title_meta)
        .child(
            text(format!("{pct}%"))
                .key("display-zoom-percent")
                .font(theme.ui_strong.mono().features("'tnum' 1"))
                .color(theme.accent)
                .shrink_by(0.0),
        );

    let dec_cb = on_action.clone();
    let slider_cb = on_action.clone();
    let inc_cb = on_action.clone();
    let controls = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(
            Button::new("−")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(zoom <= UI_ZOOM_MIN + 0.005)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    dec_cb(s, DisplayZoomAction::Step(-1), tx);
                })
                .build(&kit)
                .key("display-zoom-dec")
                .cursor(Cursor::Pointer),
        )
        .child(
            Slider::new("display-zoom-slider", zoom)
                .range(UI_ZOOM_MIN..=UI_ZOOM_MAX)
                .step(0.05)
                .fill()
                .control_size(ControlSize::Small)
                .label(tr("display_zoom.title"))
                .hide_label()
                .value_text(format!("{pct}%"))
                .on_change_tx(move |s: &mut S, value, _done, tx: &mut Tx| {
                    slider_cb(s, DisplayZoomAction::SetZoom(value), tx);
                })
                .build(&kit),
        )
        .child(
            Button::new("+")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(zoom >= UI_ZOOM_MAX - 0.005)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    inc_cb(s, DisplayZoomAction::Step(1), tx);
                })
                .build(&kit)
                .key("display-zoom-inc")
                .cursor(Cursor::Pointer),
        );

    let mut presets = row().w_full().min_w(0.0).flex_wrap().gap(6.0);
    for &preset in UI_ZOOM_PRESETS {
        let preset_pct = (preset * 100.0).round() as u16;
        let active = (zoom - preset).abs() < 0.015;
        let preset_cb = on_action.clone();
        presets = presets.child(
            Button::new(format!("{preset_pct}%"))
                .variant(if active {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Outline
                })
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    preset_cb(s, DisplayZoomAction::SetZoom(preset), tx);
                })
                .build(&kit)
                .key(format!("display-zoom-preset-{preset_pct}"))
                .cursor(Cursor::Pointer),
        );
    }

    let hint_row = text(tr("display_zoom.hint"))
        .font(theme.caption)
        .color(theme.muted)
        .wrap_in_box()
        .w_full();

    let shortcut_hint = if cfg!(target_os = "macos") {
        "⌘+  ⌘−  ⌘0  ·  Esc"
    } else {
        "Ctrl+  Ctrl−  Ctrl0  ·  Esc"
    };
    let reset_cb = on_action.clone();
    let done_cb = on_action.clone();
    let footer = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .justify_between()
        .gap(8.0)
        .pt(2.0)
        .child(
            text(shortcut_hint)
                .font(theme.mono_xs)
                .color(theme.muted)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            row()
                .items_center()
                .gap(8.0)
                .shrink_by(0.0)
                .child(
                    Button::new(tr("display_zoom.reset"))
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .disabled(!state.is_custom())
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            reset_cb(s, DisplayZoomAction::Reset, tx);
                        })
                        .build(&kit)
                        .key("display-zoom-reset")
                        .cursor(Cursor::Pointer),
                )
                .child(
                    Button::new(tr("display_zoom.done"))
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            done_cb(s, DisplayZoomAction::Close, tx);
                        })
                        .build(&kit)
                        .key("display-zoom-done")
                        .cursor(Cursor::Pointer),
                ),
        );

    let key_cb = on_action;
    let inner = col()
        .key(DISPLAY_ZOOM_CARD_KEY)
        .role("dialog")
        .label(tr("display_zoom.title"))
        .focusable(true)
        .w(card_w)
        .px(16.0)
        .py(14.0)
        .gap(10.0)
        .on_press(|_: &mut S, tx: &mut Tx| tx.live_only())
        .on_key(
            move |s: &mut S, event: &KeyEvent, tx: &mut Tx| match &event.key {
                Key::Escape | Key::Enter => {
                    key_cb(s, DisplayZoomAction::Close, tx);
                    true
                }
                Key::Right | Key::Up => {
                    key_cb(s, DisplayZoomAction::Step(1), tx);
                    true
                }
                Key::Left | Key::Down => {
                    key_cb(s, DisplayZoomAction::Step(-1), tx);
                    true
                }
                Key::Text(ch) if ch == "+" || ch == "=" => {
                    key_cb(s, DisplayZoomAction::Step(1), tx);
                    true
                }
                Key::Text(ch) if ch == "-" || ch == "_" => {
                    key_cb(s, DisplayZoomAction::Step(-1), tx);
                    true
                }
                Key::Text(ch) if ch == "0" => {
                    key_cb(s, DisplayZoomAction::Reset, tx);
                    true
                }
                _ => false,
            },
        )
        .child(header)
        .child(controls)
        .child(presets)
        .child(hint_row)
        .child(footer);

    let card = frosted_surface(inner, theme, 12.0)
        .transition(crate::ui_kit::floating_bar_transition(12.0));

    // Pointer- and wheel-passthrough centering wrapper pinned cleanly above the bottom status bar.
    row()
        .key("display-zoom-overlay-host")
        .pin(Some(0.0), None, Some(0.0), Some(STATUS_BAR_HEIGHT + 16.0))
        .justify_center()
        .wheel_passes_below()
        .child(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_display(
        name: &str,
        pos: (i32, i32),
        size: (u32, u32),
        scale: f64,
        primary: bool,
    ) -> rune::Display {
        rune::Display {
            id: None,
            name: Some(name.to_owned()),
            position: pos,
            size,
            scale,
            primary,
        }
    }

    #[test]
    fn scale_and_rotation_preserve_constant_visual_angle_on_same_monitor() {
        // 27" 4K monitor configured at macOS "Looks like 2560x1440" (5120x2880 @ 2x).
        let at_1440 = DisplaySnapshot::from_rune_display(&fake_display(
            "DELL U2723QE",
            (0, 0),
            (5120, 2880),
            2.0,
            false,
        ));
        assert_eq!(at_1440.key, "DELL U2723QE");
        assert_eq!(at_1440.spec_badge(), "2560×1440 · 2x");

        // User calibrates to 115% on this screen.
        let profile = calibrate_profile(1.15, at_1440.logical_diagonal);

        // Switching the same monitor to "Looks like 1920x1080" (3840x2160 @ 2x)
        // scales down zoom proportionally so physical glyph height & visual angle stay identical.
        let at_1080 = DisplaySnapshot::from_rune_display(&fake_display(
            "DELL U2723QE",
            (0, 0),
            (3840, 2160),
            2.0,
            false,
        ));
        let zoom_1080 = effective_zoom_for_profile(profile, at_1080.logical_diagonal);
        assert!(
            (zoom_1080 - 0.86).abs() <= 0.01,
            "expected ~0.86 at 1080p scaling, got {zoom_1080}"
        );

        // Rotating 90 deg into portrait (2880x5120 @ 2x) preserves the exact diagonal & zoom.
        let portrait = DisplaySnapshot::from_rune_display(&fake_display(
            "DELL U2723QE",
            (0, 0),
            (2880, 5120),
            2.0,
            false,
        ));
        let zoom_portrait = effective_zoom_for_profile(profile, portrait.logical_diagonal);
        assert_eq!(zoom_portrait, 1.15);

        // Switching to "More Space" (3200x1800 @ 2x) scales zoom up to ~1.44.
        let more_space = DisplaySnapshot::from_rune_display(&fake_display(
            "DELL U2723QE",
            (0, 0),
            (6400, 3600),
            2.0,
            false,
        ));
        let zoom_more = effective_zoom_for_profile(profile, more_space.logical_diagonal);
        assert!(
            (zoom_more - 1.44).abs() <= 0.01,
            "expected ~1.44 at 3200x1800 scaling, got {zoom_more}"
        );
    }

    #[test]
    fn step_zoom_walks_steps_and_respects_bounds() {
        assert_eq!(step_zoom(1.0, 1), 1.05);
        assert_eq!(step_zoom(1.0, -1), 0.95);
        assert_eq!(step_zoom(1.60, 1), UI_ZOOM_MAX);
        assert_eq!(step_zoom(0.75, -1), UI_ZOOM_MIN);
        assert_eq!(step_zoom(1.25, 0), UI_ZOOM_DEFAULT);
    }

    #[test]
    fn resolve_display_matches_exact_or_overlapping_monitor() {
        let laptop = fake_display("Built-in Retina Display", (0, 0), (3024, 1964), 2.0, true);
        let desk = fake_display("DELL U2723QE", (3024, 0), (5120, 2880), 2.0, false);
        let list = [laptop, desk];

        let on_desk = resolve_display_for_rect(Some(((3024, 0), (5120, 2880))), &list).unwrap();
        assert_eq!(on_desk.key, "DELL U2723QE");

        let fallback = resolve_display_for_rect(None, &list).unwrap();
        assert_eq!(fallback.key, "Built-in Retina Display");
    }

    #[test]
    fn live_calibration_card_applies_rune_zoom_and_recomputes_across_monitors_and_scales() {
        let mut rt = crate::test_support::TestWorkbench::new()
            .with_file("note.md", "# Calibration\n\nLive prose text.")
            .open_markdown("note.md")
            .boot((1280.0, 840.0), false);
        rt.settle();
        assert!((rt.zoom() - 1.0).abs() < 0.001);
        assert!(rt.find(DISPLAY_ZOOM_CARD_KEY).is_none());
        assert!(rt.find(STATUS_DISPLAY_ZOOM_KEY).is_none());

        // Simulate landing on a 27" 4K monitor configured at "Looks like 2560x1440" (2x).
        let laptop = fake_display("Built-in Retina Display", (0, 0), (3024, 1964), 2.0, true);
        let desk_1440 = fake_display("DELL U2723QE", (3024, 0), (5120, 2880), 2.0, false);
        assert!(sync_window_display(
            &mut rt.state,
            crate::state::MAIN_WINDOW_KEY,
            Some(((3024, 0), (5120, 2880))),
            &[laptop.clone(), desk_1440.clone()],
            None,
        ));
        rt.invalidate();
        rt.settle();

        // Enter calibration mode via CommandEffect::CalibrateDisplayZoom.
        rt.state
            .windows
            .get_mut(crate::state::MAIN_WINDOW_KEY)
            .unwrap()
            .sub
            .display_zoom
            .calibrating = true;
        rt.invalidate();
        rt.settle();
        assert!(rt.find(DISPLAY_ZOOM_CARD_KEY).is_some());
        assert!(rt.find("display-zoom-preset-125").is_some());

        // Click 125% preset -> Rune Cx::zoom(1.25) engages & status pill appears.
        rt.click_settle("display-zoom-preset-125");
        assert!(
            (rt.zoom() - 1.25).abs() < 0.01,
            "expected Rune runtime zoom 1.25, got {}",
            rt.zoom()
        );
        assert!(rt.find(STATUS_DISPLAY_ZOOM_KEY).is_some());

        // Dragging window back to laptop restores laptop's 100% zoom cleanly.
        assert!(sync_window_display(
            &mut rt.state,
            crate::state::MAIN_WINDOW_KEY,
            Some(((0, 0), (3024, 1964))),
            &[laptop.clone(), desk_1440.clone()],
            None,
        ));
        rt.invalidate();
        rt.settle();
        assert!(
            (rt.zoom() - 1.0).abs() < 0.01,
            "expected laptop zoom 1.0, got {}",
            rt.zoom()
        );

        // Moving back onto the 27" monitor after changing OS scaling to 1920x1080 (2x)
        // preserves the calibrated visual angle (~94% instead of 125%).
        let desk_1080 = fake_display("DELL U2723QE", (3024, 0), (3840, 2160), 2.0, false);
        assert!(sync_window_display(
            &mut rt.state,
            crate::state::MAIN_WINDOW_KEY,
            Some(((3024, 0), (3840, 2160))),
            &[laptop, desk_1080],
            None,
        ));
        rt.invalidate();
        rt.settle();
        assert!(
            (rt.zoom() - 0.94).abs() <= 0.01,
            "expected scale-compensated zoom ~0.94 at 1080p scaling, got {}",
            rt.zoom()
        );

        // Clicking Reset restores 100%, and Done closes the calibration card.
        rt.click_settle("display-zoom-reset");
        assert!((rt.zoom() - 1.0).abs() < 0.005);
        rt.click_settle("display-zoom-done");
        assert!(rt.find(DISPLAY_ZOOM_CARD_KEY).is_none());
        assert!(rt.find(STATUS_DISPLAY_ZOOM_KEY).is_none());
    }
}
