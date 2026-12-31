//! Unified quiet icon toolbar for atomic rich blocks in Live WYSIWYG mode
//! (block math, Mermaid diagrams, standalone images, and fenced code blocks).
//!
//! Keeps chrome minimal (`#583`): pure stroke icons with tooltips for Edit,
//! Copy, and Export (SVG / file), zero pill clutter or decorative badges.

use rune::{El, Icon, Tx, el, icon, row};
use rune_kit::glyphs;

use crate::state::WorkbenchState;
use crate::theme::WorkbenchTheme;
use crate::ui_kit::button_base;

/// Clean stroke pen icon representing explicit edit-mode entry.
pub(crate) static ICON_EDIT_PEN: Icon = Icon {
    name: "pica-rich-edit",
    view: 16.0,
    body: r#"<path d="M11.2 2.4L13.6 4.8L5.4 13H3V10.6L11.2 2.4Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><path d="M9.6 4L12 6.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" fill="none"/>"#,
};

/// Clean photo-frame icon for copying the actual image bitmap to clipboard.
pub(crate) static ICON_COPY_IMAGE: Icon = Icon {
    name: "pica-rich-copy-image",
    view: 16.0,
    body: r#"<rect x="2.2" y="2.8" width="11.6" height="10.4" rx="1.6" stroke="currentColor" stroke-width="1.35" fill="none"/><circle cx="6" cy="6.2" r="1.1" fill="currentColor"/><path d="M3.2 11.4L6.4 8.2L9 10.6L11 8.8L13 11.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Clean tray-arrow export icon for SVG / file export.
pub(crate) static ICON_EXPORT_FILE: Icon = Icon {
    name: "pica-rich-export",
    view: 16.0,
    body: r#"<path d="M8 2.6V9.8M5.2 7.2L8 10L10.8 7.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M3 10.8V12.6C3 13.04 3.36 13.4 3.8 13.4H12.2C12.64 13.4 13 13.04 13 12.6V10.8" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Clean stroke trash icon for one-click undoable deletion of rich blocks.
pub(crate) static ICON_DELETE_TRASH: Icon = Icon {
    name: "pica-rich-delete",
    view: 16.0,
    body: r#"<path d="M2.8 4.2H13.2M6 4.2V2.8H10V4.2M4.4 4.2L5 13.2H11L11.6 4.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Compact 22×22 icon button that quietly fades from `0 -> 1` inside an
/// enclosing `.hover_group()` unless `visible_at_rest` (active caret / edit
/// mode) is true — keeping reading flow calm (`#583`) while preserving full
/// hit-target & AccessKit discoverability at all times.
///
/// `.group_opacity(0.0, 1.0)` MUST live on the button itself (not on its child
/// glyph): `button_base` registers `.hover(theme.hover)`, which shadows the
/// enclosing card's `hover_group` for every descendant node in Rune.
#[must_use]
pub(crate) fn rich_icon_button_with_visibility<S: 'static>(
    key: String,
    glyph: &'static Icon,
    tooltip: String,
    active: bool,
    visible_at_rest: bool,
    theme: WorkbenchTheme,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let mut btn = button_base(key, tooltip.clone(), theme)
        .motion(rune::Spring::NONE)
        .help(tooltip)
        .preserve_focus_on_press(true)
        .size(22.0, 22.0)
        .shrink_by(0.0)
        .center()
        .radius(4.0)
        .on_press(on_press);
    if active {
        btn = btn.fill(theme.accent.alpha(0.14));
    } else if !visible_at_rest {
        btn = btn.group_opacity(0.0, 1.0);
    }
    let glyph_el = icon(glyph, 13.0)
        .color(if active { theme.accent } else { theme.muted })
        .a11y_hidden();
    btn.child(glyph_el)
}

/// Compact 22×22 destructive icon button (muted at rest inside `.hover_group()`,
/// soft danger wash on hover) for removing a rich object block with instant undo.
#[must_use]
pub(crate) fn rich_delete_icon_button_with_visibility<S: 'static>(
    key: String,
    tooltip: String,
    visible_at_rest: bool,
    theme: WorkbenchTheme,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let mut btn = button_base(key, tooltip.clone(), theme)
        .motion(rune::Spring::NONE)
        .help(tooltip)
        .preserve_focus_on_press(true)
        .size(22.0, 22.0)
        .shrink_by(0.0)
        .center()
        .radius(4.0)
        .hover(theme.error.alpha(if theme.dark { 0.20 } else { 0.14 }))
        .on_press(on_press);
    if !visible_at_rest {
        btn = btn.group_opacity(0.0, 1.0);
    }
    btn.child(
        icon(&ICON_DELETE_TRASH, 13.0)
            .color(theme.muted)
            .a11y_hidden(),
    )
}

/// Optional callbacks for a rich object's `[Edit] [Copy Image] [Copy] [Export] | [Delete]` icon bar.
pub(crate) struct RichObjectBarSpec<FE, FC, FX, FD> {
    pub key_stem: String,
    pub edit_active: bool,
    pub visible_at_rest: bool,
    pub copied: bool,
    pub edit_tip: String,
    pub copy_tip: String,
    pub export_tip: String,
    pub delete_tip: String,
    pub on_edit: Option<FE>,
    pub on_copy: Option<FC>,
    pub on_export: Option<FX>,
    pub on_delete: Option<FD>,
}

/// Builds the unified `[Edit] [Copy] [Export] | [Delete]` icon strip.
#[must_use]
pub(crate) fn rich_object_icon_bar<FE, FC, FX, FD>(
    spec: RichObjectBarSpec<FE, FC, FX, FD>,
    theme: WorkbenchTheme,
) -> El
where
    FE: Fn(&mut WorkbenchState, &mut Tx) + 'static,
    FC: Fn(&mut WorkbenchState, &mut Tx) + 'static,
    FX: Fn(&mut WorkbenchState, &mut Tx) + 'static,
    FD: Fn(&mut WorkbenchState, &mut Tx) + 'static,
{
    rich_object_icon_bar_with_copy_image(
        spec,
        None::<(String, fn(&mut WorkbenchState, &mut Tx))>,
        theme,
    )
}

/// Builds the unified icon strip with an optional `[Copy Image]` bitmap button
/// directly ahead of `[Copy Source]` (used by standalone & embedded image cards).
#[must_use]
pub(crate) fn rich_object_icon_bar_with_copy_image<FE, FI, FC, FX, FD>(
    spec: RichObjectBarSpec<FE, FC, FX, FD>,
    copy_image: Option<(String, FI)>,
    theme: WorkbenchTheme,
) -> El
where
    FE: Fn(&mut WorkbenchState, &mut Tx) + 'static,
    FI: Fn(&mut WorkbenchState, &mut Tx) + 'static,
    FC: Fn(&mut WorkbenchState, &mut Tx) + 'static,
    FX: Fn(&mut WorkbenchState, &mut Tx) + 'static,
    FD: Fn(&mut WorkbenchState, &mut Tx) + 'static,
{
    let visible = spec.visible_at_rest || spec.edit_active;
    let has_leading = spec.on_edit.is_some()
        || copy_image.is_some()
        || spec.on_copy.is_some()
        || spec.on_export.is_some();
    let mut bar = row()
        .key(format!("rich-obj-bar-{}", spec.key_stem))
        .motion(rune::Spring::NONE)
        .items_center()
        .gap(2.0)
        .shrink_by(0.0);

    if let Some(on_edit) = spec.on_edit {
        bar = bar.child(rich_icon_button_with_visibility(
            format!("rich-obj-edit-{}", spec.key_stem),
            &ICON_EDIT_PEN,
            spec.edit_tip,
            spec.edit_active,
            visible,
            theme,
            on_edit,
        ));
    }
    if let Some((tip, on_copy_image)) = copy_image {
        bar = bar.child(rich_icon_button_with_visibility(
            format!("rich-obj-copy-img-{}", spec.key_stem),
            &ICON_COPY_IMAGE,
            tip,
            false,
            visible,
            theme,
            on_copy_image,
        ));
    }
    if let Some(on_copy) = spec.on_copy {
        bar = bar.child(rich_icon_button_with_visibility(
            format!("rich-obj-copy-{}", spec.key_stem),
            if spec.copied {
                &glyphs::CHECK
            } else {
                &glyphs::COPY
            },
            spec.copy_tip,
            spec.copied,
            visible,
            theme,
            on_copy,
        ));
    }
    if let Some(on_export) = spec.on_export {
        bar = bar.child(rich_icon_button_with_visibility(
            format!("rich-obj-export-{}", spec.key_stem),
            &ICON_EXPORT_FILE,
            spec.export_tip,
            false,
            visible,
            theme,
            on_export,
        ));
    }
    if let Some(on_delete) = spec.on_delete {
        if has_leading {
            let mut sep = el()
                .w(1.0)
                .h(12.0)
                .mx(2.0)
                .fill(theme.rule.alpha(0.55))
                .a11y_hidden();
            if !visible {
                sep = sep.group_opacity(0.0, 1.0);
            }
            bar = bar.child(sep);
        }
        bar = bar.child(rich_delete_icon_button_with_visibility(
            format!("rich-obj-delete-{}", spec.key_stem),
            spec.delete_tip,
            visible,
            theme,
            on_delete,
        ));
    }
    bar
}

/// Maps a Markdown code fence language tag to a sensible export filename extension.
#[must_use]
pub(crate) fn code_language_extension(language: &str) -> &'static str {
    match language.trim().to_ascii_lowercase().as_str() {
        "rs" | "rust" => "rs",
        "py" | "python" => "py",
        "js" | "javascript" => "js",
        "ts" | "typescript" => "ts",
        "tsx" => "tsx",
        "jsx" => "jsx",
        "json" => "json",
        "yaml" | "yml" => "yml",
        "toml" => "toml",
        "html" | "htm" => "html",
        "css" => "css",
        "sql" => "sql",
        "sh" | "bash" | "zsh" | "shell" => "sh",
        "go" => "go",
        "c" => "c",
        "cpp" | "cc" | "cxx" | "c++" => "cpp",
        "java" => "java",
        "swift" => "swift",
        "kt" | "kotlin" => "kt",
        "md" | "markdown" => "md",
        "xml" | "svg" => "xml",
        _ => "txt",
    }
}
