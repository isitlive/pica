//! Resizable inspector and its secondary views.
use super::*;
use crate::state::RightInspectorTab as Tab;
/// Persistent right-rail navigation shared by all document tools.
pub(crate) fn outline_inspector_view(
    host: &WorkbenchState,
    window_view: &WindowView<'_>,
    cx: &mut Cx<WorkbenchState>,
    window_key: &str,
    theme: WorkbenchTheme,
) -> El {
    let window = window_view.window;
    let wk = WinKey::new(window_key);
    let open = outline_inspector_visible(window);
    let disclosure = theme.kit().motion.disclosure;
    let width = right_inspector_width(window);
    let is_narrow = window.sub.viewport_width < OUTLINE_INSPECTOR_MIN_VIEWPORT
        || (!both_panels_fit(window) && window.sub.dock.pane_count() > 1);
    let mut slot = row()
        .key("outline-inspector-slot")
        .w(if open { width } else { 0.0 })
        .shrink_by(0.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .clip_soft(0.0)
        .frame_motion(disclosure);
    if !open {
        return slot.child(
            el().key("outline-inspector-collapsed")
                .size(0.0, 0.0)
                .a11y_hidden()
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT),
        );
    }
    if !is_narrow {
        slot = slot.live_width(&window.outline_width_live);
    }
    let k_read = wk.clone();
    let k_live = wk.clone();
    let k_commit = wk.clone();
    let resize_handle = crate::ui_kit::resize_handle::<WorkbenchState>(
        "outline-resize-handle",
        "Resize outline panel",
        OUTLINE_INSPECTOR_MIN_W,
        OUTLINE_INSPECTOR_MAX_W,
        OUTLINE_INSPECTOR_DEFAULT_W,
        -1.0,
        theme,
        move |s| s.with_window(&k_read, |w| w.outline_inspector_width),
        move |s, next| {
            s.with_window_mut(&k_live, |w| {
                if (w.outline_width_live.get() - next).abs() > 0.01 {
                    w.outline_width_live.set(next);
                }
            });
        },
        move |s, final_w| {
            s.with_window_mut(&k_commit, |w| {
                w.outline_inspector_width = final_w;
                w.outline_width_live.set(final_w);
            });
        },
    );

    let active_tab = window.right_inspector_tab;
    let headings = window.search_host.outline().entries().len();
    let active_doc = window.active_document_id();
    let bookmark_count = active_doc
        .and_then(|id| {
            let doc = window_view.workspace.document(id)?;
            Some(crate::workbench_host::resolved_bookmarks_for_doc(window, id, doc).len())
        })
        .unwrap_or(0);
    let english = crate::i18n::current_locale() == crate::i18n::ENGLISH;
    let compact = width < 310.;
    let padding: f32 = if width < 220. {
        4.
    } else if compact {
        6.
    } else {
        8.
    };
    let tab_bar_sig = (
        window_key,
        host.app.locale.epoch(),
        theme.cache_signature(),
        active_tab,
        headings,
        bookmark_count,
        english,
        padding.to_bits(),
        width >= 204.,
    );
    let tab_bar = rune::region_with(
        format!("inspector-tab-bar-region-{window_key}"),
        tab_bar_sig,
        || {
            let make_tab = |key: &'static str, label: String, tab: Tab| {
                let selected = active_tab == tab;
                let k_tab = wk.clone();
                let accessible = if tab == Tab::Outline && selected {
                    format!("{label} ({headings})")
                } else if tab == Tab::Bookmarks && bookmark_count > 0 {
                    format!("{label} ({bookmark_count})")
                } else {
                    label.clone()
                };
                row()
                    .min_w(0.)
                    .grow(1.)
                    .h(26.)
                    .px(padding)
                    .gap(5.)
                    .center()
                    .radius(6.)
                    .key(key)
                    .role("tab")
                    .label(accessible)
                    .a11y_selected(selected)
                    .focusable(true)
                    .preserve_focus_on_press(true)
                    .cursor(Cursor::Pointer)
                    .fill(if selected {
                        theme.active_tab
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover(theme.hover)
                    .focus_ring(1.5, 1., crate::theme::focus_color(theme))
                    .on_press(move |s: &mut WorkbenchState| {
                        s.with_window_mut(&k_tab, |w| {
                            if w.right_inspector_tab != tab {
                                actions::show(w, tab);
                            }
                        });
                    })
                    .child(
                        text(label)
                            .min_w(0.)
                            .truncate()
                            .font(theme.ui)
                            .color(if selected { theme.ink } else { theme.muted })
                            .a11y_hidden(),
                    )
                    .children((tab == Tab::Outline && selected).then(|| {
                        crate::workspace_search::outline_count(headings, theme)
                            .transition(rune::Transition::none())
                            .motion_intent(rune::MotionIntent::CUT)
                    }))
                    .children(
                        (tab == Tab::Bookmarks
                            && bookmark_count > 0
                            && (!english || width >= 204.))
                            .then(|| {
                                el().key("inspector-bookmarks-dot")
                                    .size(5., 5.)
                                    .radius(3.)
                                    .fill(theme.accent)
                                    .transition(rune::Transition::none())
                                    .motion_intent(rune::MotionIntent::CUT)
                            }),
                    )
            };
            col().w_full().min_w(0.).child(
                row()
                    .key("inspector-tab-bar")
                    .role("tablist")
                    .w_full()
                    .min_w(0.)
                    .h(38.0)
                    .px(8.)
                    .gap(4.)
                    .items_center()
                    .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.48))
                    .child(make_tab("desk-outline", tr("panels.outline"), Tab::Outline))
                    .child(make_tab(
                        "inspector-tab-bookmarks",
                        tr("panels.bookmarks"),
                        Tab::Bookmarks,
                    )),
            )
        },
    );

    let body = match active_tab {
        crate::state::RightInspectorTab::Outline => {
            crate::view::outline_section(host, window_view, cx, window_key)
        }
        crate::state::RightInspectorTab::Bookmarks => {
            let (bookmarks, caret_line, last_id) = active_doc
                .and_then(|id| {
                    let (doc, pane) = window_view.document_and_pane(id)?;
                    let list = crate::workbench_host::resolved_bookmarks_for_doc(window, id, doc);
                    let line = doc
                        .text()
                        .offset_to_point(pane.selections().primary().head)
                        .row as usize
                        + 1;
                    let last = window
                        .sub
                        .doc_ephemeral(id)
                        .and_then(|e| e.last_bookmark_id.clone());
                    Some((list, line, last))
                })
                .unwrap_or_else(|| (Vec::new(), 1, None));
            let bm_sig = {
                use std::hash::{Hash as _, Hasher as _};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                window_key.hash(&mut h);
                host.app.locale.epoch().hash(&mut h);
                theme.cache_signature().hash(&mut h);
                active_doc.is_some().hash(&mut h);
                caret_line.hash(&mut h);
                last_id.hash(&mut h);
                bookmarks.len().hash(&mut h);
                for bm in &bookmarks {
                    bm.record.id.hash(&mut h);
                    bm.line.hash(&mut h);
                    bm.byte_offset.hash(&mut h);
                    bm.record.label.hash(&mut h);
                }
                h.finish()
            };
            rune::region_with(
                format!("inspector-bookmarks-region-{window_key}"),
                bm_sig,
                || {
                    let k_bm = wk.clone();
                    col().w_full().grow(1.0).min_w(0.0).min_h(0.0).child(
                        crate::bookmarks::view::bookmarks_inspector_panel::<WorkbenchState>(
                            &bookmarks,
                            caret_line,
                            last_id.as_deref(),
                            active_doc.is_some(),
                            theme,
                            move |s, action, tx| {
                                crate::workbench_host::dispatch_bookmark_ui_action(
                                    s, &k_bm, action, tx,
                                );
                            },
                        ),
                    )
                },
            )
        }
    };

    let mut rail = row()
        .key("outline-inspector")
        .w(width)
        .h_full()
        .min_h(0.0)
        .pin(Some(0.0), Some(0.0), None, Some(0.0))
        .fill(theme.canvas)
        .transition(rune::Transition::opacity().springs(rune::SpringPair::new(
            rune::Spring::new(0.18, 0.0),
            rune::Spring::new(0.22, 0.0),
        )));
    if !is_narrow {
        rail = rail.live_width(&window.outline_width_live);
    }
    let card = col()
        .key("outline-inspector-card")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .radius(super::width::FRAME_RADIUS)
        .clip_rounded(super::width::FRAME_RADIUS)
        .fill(theme.paper)
        .border(1.0, theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 }))
        .child(tab_bar)
        .child(
            col()
                .key("inspector-content")
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .clip_rounded(0.0)
                .child(
                    body.transition(rune::Transition::none())
                        .mount_whole()
                        .motion_intent(rune::MotionIntent::CUT),
                ),
        );

    slot.child(
        rail.pr(super::width::SHELL_INSET)
            .pb(super::width::BOTTOM_INSET)
            .children((!is_narrow).then_some(resize_handle))
            .child(card),
    )
}
