//! Flat matte toggle switch widget shared across Settings and panels.

use rune::{Cursor, El, Key, KeyEvent, Spring, Tx, el, row, text};

use crate::theme::{WorkbenchTheme, focus_color};

/// Restrained, flat matte toggle switch (30×16px pill, 12px solid thumb, zero
/// gloss/gradients/3D shadows) used across Settings and panels.
pub(crate) fn pica_switch<S: 'static>(
    checked: bool,
    label: impl Into<String>,
    show_label: bool,
    disabled: bool,
    theme: WorkbenchTheme,
    on_toggle: impl Fn(&mut S) + 'static,
) -> El {
    pica_switch_tx(
        checked,
        label,
        show_label,
        disabled,
        theme,
        move |s, _tx| {
            on_toggle(s);
        },
    )
}

/// Variant of [`pica_switch`] whose toggle callback also receives `&mut Tx`.
pub(crate) fn pica_switch_tx<S: 'static>(
    checked: bool,
    label: impl Into<String>,
    show_label: bool,
    disabled: bool,
    theme: WorkbenchTheme,
    on_toggle: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let label_str = label.into();
    let (track_fill, thumb_fill) = theme.switch_colors(checked, disabled);
    let track = row()
        .w(30.0)
        .h(16.0)
        .shrink_by(0.0)
        .pl(if checked { 16.0 } else { 2.0 })
        .items_center()
        .radius(8.0)
        .fill(track_fill)
        .motion(Spring::SNAPPY)
        .child(
            el().key("thumb")
                .size(12.0, 12.0)
                .shrink_by(0.0)
                .radius(6.0)
                .fill(thumb_fill)
                .a11y_hidden(),
        );

    let mut root = row()
        .role("switch")
        .label(label_str.clone())
        .checked(checked)
        .disabled(disabled)
        .shrink_by(0.0)
        .items_center()
        .gap(if show_label { 8.0 } else { 0.0 })
        .radius(8.0)
        .focus_ring(1.5, 2.0, focus_color(theme));

    if !disabled {
        let on_toggle = std::rc::Rc::new(on_toggle);
        let on_press_cb = std::rc::Rc::clone(&on_toggle);
        root = root
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut S, tx: &mut Tx| on_press_cb(s, tx))
            .on_key(move |s: &mut S, ev: &KeyEvent, tx| {
                let plain = !ev.mods.ctrl && !ev.mods.cmd && !ev.mods.alt && !ev.mods.shift;
                let activate =
                    matches!(&ev.key, Key::Enter) || matches!(&ev.key, Key::Text(ch) if ch == " ");
                if plain && activate {
                    on_toggle(s, tx);
                    true
                } else {
                    false
                }
            });
    }

    root = root.child(track);
    if show_label {
        root = root.child(
            text(label_str)
                .font(theme.detail)
                .color(if disabled { theme.muted } else { theme.ink })
                .a11y_hidden(),
        );
    }
    root
}
