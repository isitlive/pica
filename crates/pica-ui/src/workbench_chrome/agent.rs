//! Explicit clipboard handoff. Only the current object or selection is shared.
use super::*;
use crate::ui_kit::{Tone, action_chip_tx};
use pica_buffer::{BufferOffset, Rope};
use rune::ScrollSpec;
use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

#[derive(Debug)]
pub(crate) struct Draft {
    pub(crate) id: DocumentId,
    tree: pica_markdown::SyntaxId,
    source: Range<BufferOffset>,
    rows: Vec<Range<usize>>,
}

#[derive(Debug, Clone)]
pub(crate) enum Excerpt {
    Range(Range<BufferOffset>),
}

impl Draft {
    fn current(&self, v: &WindowView<'_>) -> bool {
        v.active_document() == Some(self.id)
            && v.document_and_pane(self.id)
                .is_some_and(|(doc, _)| doc.syntax().id() == self.tree)
    }

    fn row_text<'a>(&'a self, text: &'a Rope, idx: usize) -> Option<Cow<'a, str>> {
        let r = self.rows.get(idx)?;
        Some(text.slice(BufferOffset::new(r.start)..BufferOffset::new(r.end)))
    }

    // Materialize the full selection only on an explicit copy, in one buffer.
    fn prompt(&self, text: &Rope, instruction: &str) -> String {
        let mut out = format!("{instruction}\n\n{}\n", tr("desk.excerpt"));
        out.reserve_exact(BufferOffset::range_len(&self.source));
        for part in text.chunks_in_range(self.source.clone()) {
            out.push_str(part);
        }
        out
    }
}

pub(crate) fn open_draft_for_excerpt(
    s: &mut WorkbenchState,
    k: &str,
    id: DocumentId,
    revision: pica_buffer::Revision,
    selection: pica_buffer::Selection,
    source: Excerpt,
    tx: &mut Tx,
) {
    let Some(v) = s.view(Some(k)) else {
        return;
    };
    let Some((doc, pane)) = v.document_and_pane(id) else {
        return;
    };
    if v.active_document() != Some(id)
        || doc.revision() != revision
        || pane.selections().primary() != selection
    {
        return;
    }
    let Excerpt::Range(range) = source;
    let rows = crate::preview_text::rope_chunks(doc.text(), range.clone());
    if rows.is_empty() {
        return;
    }
    let draft = Draft {
        id,
        tree: doc.syntax().id(),
        source: range,
        rows,
    };
    s.with_window_mut(k, |w| {
        w.dismiss_competing_transient_modals(Some(crate::ui_layers::ActiveModalLayer::AgentDraft));
        w.agent_instructions.entry(id).or_default();
        w.agent_draft = Some(draft);
    });
    tx.scroll_to_instant("agent-excerpt", 0., 0.);
    tx.focus_when_shown("agent-instruction", false);
}

fn preview(draft: &Draft, wk: &WinKey, t: WorkbenchTheme, width: f32) -> El {
    let mut hash = DefaultHasher::new();
    (draft.tree, &draft.source, width.to_bits(), t.dark).hash(&mut hash);
    let version = hash.finish();
    let wk = wk.clone();
    crate::diff_ui::virtual_diff_list(
        "agent-excerpt",
        "agent-excerpt-rows",
        draft.rows.len(),
        240.,
        version,
        0.,
        &t.kit(),
        |_: &WorkbenchState, idx| Cow::Owned(format!("agent-excerpt-row-{idx}")),
        move |s: &WorkbenchState, idx| {
            let Some(v) = s.view(Some(&wk)) else {
                return el();
            };
            let Some(draft) = v.window.agent_draft.as_ref().filter(|d| d.current(&v)) else {
                return el();
            };
            let Some((doc, _)) = v.document_and_pane(draft.id) else {
                return el();
            };
            let Some(part) = draft.row_text(doc.text(), idx) else {
                return el();
            };
            // A row break already supplies the last line break visually.
            let body = part
                .strip_suffix("\r\n")
                .or_else(|| part.strip_suffix('\n'))
                .unwrap_or(&part);
            text(body.to_owned())
                .w_full()
                .min_w(0.)
                .font(t.ui)
                .color(t.ink)
                .wrap_anywhere()
        },
    )
}

fn copy(s: &mut WorkbenchState, k: &str, tx: &mut Tx) {
    let Some(v) = s.view(Some(k)) else {
        return;
    };
    let Some(draft) = v.window.agent_draft.as_ref().filter(|d| d.current(&v)) else {
        return;
    };
    let id = draft.id;
    let Some((doc, _)) = v.document_and_pane(id) else {
        return;
    };
    let Some(instruction) = v
        .window
        .agent_instructions
        .get(&id)
        .map(|edit| edit.text.trim())
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    tx.copy(draft.prompt(doc.text(), instruction));
    s.with_window_mut(k, |w| {
        w.agent_draft = None;
        w.agent_instructions.remove(&id);
    });
    tx.focus(s.active_editor_key(k), false);
    s.toast_success(k, tr("desk.prompt_copied"), tx);
}

pub(crate) fn modal_view(v: &WindowView<'_>, wk: &WinKey, t: WorkbenchTheme) -> Option<El> {
    let body = view(v, wk, t)?;
    let dismiss = wk.on_win_tx(|w, tx| {
        w.agent_draft = None;
        tx.focus(w.active_editor_key(), false);
    });
    let modal_w = (v.window.sub.viewport_width - 48.0).clamp(320.0, 520.0);
    let modal_h = (v.window.sub.viewport_height - 48.0).clamp(320.0, 540.0);
    let card = crate::theme::frosted_surface(body, t, 10.0)
        .w(modal_w)
        .h(modal_h)
        .transition(crate::ui_kit::overlay_transition(0.97))
        .on_press(|_: &mut WorkbenchState| {});
    Some(
        col()
            .key("agent-draft-overlay")
            .role("dialog")
            .label(tr("desk.excerpt_title"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(Color::BLACK.alpha(if t.dark { 0.45 } else { 0.25 }))
            .transition(crate::ui_kit::scrim_transition())
            .modal(true, |_: &mut WorkbenchState| {})
            .on_press(dismiss)
            .child(card),
    )
}

pub(super) fn view(v: &WindowView<'_>, wk: &WinKey, t: WorkbenchTheme) -> Option<El> {
    let draft = v.window.agent_draft.as_ref().filter(|d| d.current(v))?;
    let id = draft.id;
    let instruction = v.window.agent_instructions.get(&id)?;
    let width = (v.window.sub.viewport_width - 48.0).clamp(320.0, 520.0) - 28.0;
    let input = rune::text_input(instruction, t.ui)
        .key("agent-instruction")
        .role("textbox")
        .label(tr("desk.instruction"))
        .placeholder(tr("desk.instruction"), t.muted)
        .w_full()
        .min_w(0.)
        .h(92.)
        .padding(10.)
        .radius(8.)
        .fill(t.paper)
        .color(t.ink)
        .caret(t.accent, t.selection)
        .focus_ring(1.5, 1., crate::theme::focus_color(t))
        .scroll(ScrollSpec::default())
        .on_edit(wk.lens(move |w| w.agent_instructions.entry(id).or_default()));
    let back = wk.on_win_tx(|w, tx| {
        w.agent_draft = None;
        tx.focus(w.active_editor_key(), false);
    });
    let label = tr("desk.copy_prompt");
    Some(
        col()
            .key("agent-draft")
            .w_full()
            .min_w(0.)
            .h_full()
            .min_h(0.)
            .padding(14.)
            .gap(12.)
            .on_escape(back.clone())
            .child(
                row()
                    .w_full()
                    .min_w(0.)
                    .items_center()
                    .gap(4.)
                    .child(
                        button_base("agent-back", tr("desk.return_actions"), t)
                            .help(tr("desk.return_actions"))
                            .size(28., 28.)
                            .center()
                            .radius(6.)
                            .on_press(back)
                            .child(
                                icon(&glyphs::CHEVRON_LEFT, 15.)
                                    .color(t.muted)
                                    .a11y_hidden(),
                            ),
                    )
                    .child(
                        text(tr("desk.excerpt_title"))
                            .font(t.heading_sm)
                            .color(t.ink)
                            .min_w(0.)
                            .truncate(),
                    ),
            )
            .child(
                text(tr("desk.handoff"))
                    .font(t.detail)
                    .color(t.muted)
                    .wrap_anywhere(),
            )
            .child(input)
            .child(text(tr("desk.excerpt")).font(t.label_sm).color(t.muted))
            .child(preview(draft, wk, t, width))
            .child(
                action_chip_tx(
                    "agent-copy",
                    if width < 252. {
                        tr("menu.copy")
                    } else {
                        label.clone()
                    },
                    Tone::Primary,
                    false,
                    instruction.text.trim().is_empty(),
                    t,
                    wk.on_tx(copy),
                )
                .label(label.clone())
                .help(label),
            ),
    )
}
