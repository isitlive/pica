//! Footnote (`[^id]`) popovers and inline chips powered by `pica-markdown` CST.

use pica_buffer::BufferOffset;
use pica_markdown::FootnoteIndex;
use rune::{El, Tx, col, row, text};

use crate::definitions_preview::render_rich_definition_body;
use crate::i18n::{tr, tr_fmt};
use crate::rich_islands::math::MathStore;
use crate::theme::{WorkbenchTheme, frosted_surface};
use crate::ui_kit::{Tone, action_chip_tx, button_base, icon_button_tx};

/// What kind of definition is shown inside the anchored popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DefinitionPopoverKind {
    /// A Markdown footnote reference (`[^id]`).
    Footnote {
        id: String,
        number: Option<u32>,
        body: String,
        def_offset: Option<BufferOffset>,
    },
}

/// Active anchored definition popover state for one workbench window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DefinitionPopover {
    pub anchor_key: String,
    pub doc_id: Option<pica_workspace::DocumentId>,
    pub kind: DefinitionPopoverKind,
}

/// Callback jumping to a buffer offset in the active document.
pub(crate) type JumpHandler<S> = Box<dyn Fn(&mut S, BufferOffset, &mut Tx)>;
/// Callback closing the active popover.
pub(crate) type ClosePopoverHandler<S> = Box<dyn Fn(&mut S, &mut Tx)>;

/// Action callbacks for the anchored definition popover.
pub(crate) struct PopoverActions<S: 'static> {
    pub on_jump: JumpHandler<S>,
    pub on_close: ClosePopoverHandler<S>,
}

/// Parses a raw footnote reference (`[^id]`), resolves its definition from
/// `footnotes`, and builds the clickable inline chip widget.
pub(crate) fn footnote_chip_for_raw<S: 'static>(
    raw: &str,
    anchor_key: String,
    footnotes: Option<&FootnoteIndex>,
    host_font_size: f32,
    theme: WorkbenchTheme,
    on_open: impl Fn(&mut S, DefinitionPopover, &mut Tx) + 'static,
) -> Option<(f32, f32, f32, El)> {
    let trimmed = raw.trim();
    let id = trimmed
        .strip_prefix("[^")
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    if id.is_empty() {
        return None;
    }
    let def = footnotes.and_then(|f| f.footnote(id));
    let number = def.and_then(|d| d.number);
    let body = def.map(|d| d.body_markdown.clone()).unwrap_or_default();
    let def_offset = def.map(|d| d.range.start);
    Some(footnote_chip_widget(
        anchor_key,
        id.to_owned(),
        number,
        body,
        def_offset,
        host_font_size,
        theme,
        on_open,
    ))
}

/// Builds a compact, quiet superscript footnote pill (`[^id]`) suitable for both
/// prose leaves and 2D table cells.
///
/// Returns `(width, height, baseline_from_top, element)` ready for `InlineBox`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn footnote_chip_widget<S: 'static>(
    anchor_key: String,
    id: String,
    number: Option<u32>,
    body: String,
    def_offset: Option<BufferOffset>,
    host_font_size: f32,
    theme: WorkbenchTheme,
    on_open: impl Fn(&mut S, DefinitionPopover, &mut Tx) + 'static,
) -> (f32, f32, f32, El) {
    let chip_text = number.map_or_else(|| id.clone(), |n| n.to_string());
    let char_count = chip_text.chars().count().max(1) as f32;
    let chip_w = (char_count * 6.5 + 10.0).clamp(18.0, 56.0);
    let chip_h = (host_font_size * 0.92).clamp(15.0, 18.0);
    // Align slightly elevated as a clean typographic superscript without expanding line height.
    let baseline = (chip_h * 0.88).min(chip_h);
    let key_for_open = anchor_key.clone();
    let payload = DefinitionPopover {
        anchor_key: key_for_open,
        doc_id: None,
        kind: DefinitionPopoverKind::Footnote {
            id: id.clone(),
            number,
            body,
            def_offset,
        },
    };
    let pill = button_base(anchor_key, format!("Footnote [^{id}]"), theme)
        .w(chip_w)
        .h(chip_h)
        .center()
        .radius(2.5)
        .hover(theme.hover)
        .on_press(move |state: &mut S, tx: &mut Tx| on_open(state, payload.clone(), tx))
        .child(
            text(chip_text)
                .font(theme.mono_xs)
                .color(theme.muted)
                .a11y_hidden(),
        );
    (chip_w + 3.0, chip_h, baseline, row().px(1.5).child(pill))
}

/// Builds the anchored frosted popover for a Markdown footnote, supporting
/// inline Markdown (`**bold**`, `*italic*`, `` `code` ``, `==highlight==`) and live
/// RaTeX `$math$`.
pub(crate) fn definition_popover_view<S: 'static>(
    popover: &DefinitionPopover,
    math: Option<(&MathStore, f32)>,
    theme: WorkbenchTheme,
    actions: PopoverActions<S>,
) -> El {
    let PopoverActions { on_jump, on_close } = actions;

    let (badge, body_md, def_offset) = match &popover.kind {
        DefinitionPopoverKind::Footnote {
            id,
            number,
            body,
            def_offset,
        } => {
            let label = number.map_or_else(
                || format!("[^ {id} ]"),
                |n| tr_fmt!("definitions.footnote_badge", id => format!("#{n} [^{id}]")),
            );
            (label, body.as_str(), *def_offset)
        }
    };

    let body_el = render_rich_definition_body(body_md, math, theme);
    let header_left = row().items_center().gap(6.0).min_w(0.0).shrink().child(
        text(&badge)
            .font(theme.mono_xs)
            .color(theme.accent)
            .truncate()
            .min_w(0.0)
            .shrink(),
    );
    let close_rc = std::rc::Rc::new(on_close);
    let close_btn_cb = std::rc::Rc::clone(&close_rc);
    let close_esc_cb = close_rc;
    let mut card = col()
        .key("definition-popover-card")
        .role("dialog")
        .label(badge)
        .w(376.0)
        .max_w(412.0)
        .min_w(0.0)
        .px(14.0)
        .py(11.0)
        .gap(7.0)
        .on_press(|_: &mut S, tx: &mut Tx| tx.live_only())
        .on_escape(move |s: &mut S, tx| close_esc_cb(s, tx))
        .child(
            row()
                .key("definition-popover-header")
                .w_full()
                .min_w(0.0)
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(header_left)
                .child(icon_button_tx(
                    "definition-popover-close",
                    "×",
                    tr("definitions.close"),
                    20.0,
                    theme,
                    move |s: &mut S, tx| close_btn_cb(s, tx),
                )),
        )
        .child(
            col()
                .key("definition-popover-body")
                .w_full()
                .min_w(0.0)
                .child(body_el),
        );

    if let Some(offset) = def_offset {
        card = card.child(
            row()
                .key("definition-popover-footer")
                .w_full()
                .min_w(0.0)
                .pt(6.0)
                .gap(6.0)
                .wrap()
                .items_center()
                .justify_end()
                .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.55))
                .child(action_chip_tx(
                    "definition-popover-jump",
                    tr("definitions.jump_to_definition"),
                    Tone::Neutral,
                    false,
                    false,
                    theme,
                    move |s: &mut S, tx| on_jump(s, offset, tx),
                )),
        );
    }

    frosted_surface(card, theme, 10.0)
        .key("definition-popover")
        .transition(crate::ui_kit::anchored_popover_transition(
            rune::Side::Top,
            rune::Align::Start,
        ))
        .anchored_fit(
            &popover.anchor_key,
            rune::Side::Top,
            rune::Align::Start,
            6.0,
        )
        .anchored_margin(8.0)
}
