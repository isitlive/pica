//! W3C `TextQuoteSelector` Comments right-dock sidebar (`comments_panel`).
//!
//! Renders per-document sidecar comment threads without ever mutating `.md`
//! (`C-1..C-4`) and displays a read-only Workspace-required banner in
//! Single-File / Quick Note modes. Uses opaque tonal `ui_kit` cards with zero
//! `.backdrop_blur(...)` and avoids `role("option")` so Outline audits stay clean.

use crate::i18n::{tr, tr_fmt};
use crate::sidecar_host::ActiveDocSidecar;
use crate::theme::{WorkbenchTheme, focus_color};
use crate::ui_kit::{
    Tone, action_chip_tx, button_base, card, empty_state, notice_banner, single_line_input,
    status_badge,
};
use chrono::{DateTime, Local};
use pica_workspace::{
    AnchorMatch, CommentStatus, DocumentId, ResolvedCommentThread, TextQuoteSelector,
};
use rune::{
    Cursor, El, Icon, InputMode, ScrollSpec, TextEdit, TextStyle, Tx, col, icon, row, spacer, text,
};
use rune_kit::{ScrollBar as _, glyphs};
use std::rc::Rc;

pub(crate) const PAGE_SIZE: usize = 20;
pub(crate) const COMMENTS_PANEL_KEY: &str = "comments-panel";
pub(crate) const COMMENTS_NEW_BTN_KEY: &str = "comments-new-btn";
pub(crate) const COMMENTS_COMPOSER_INPUT_KEY: &str = "comments-composer-input";
pub(crate) const COMMENTS_COMPOSER_SUBMIT_KEY: &str = "comments-composer-submit";
pub(crate) const COMMENTS_FILTER_RESOLVED_KEY: &str = "comments-filter-resolved";
pub(crate) const COMMENTS_FILTER_ALL_KEY: &str = "comments-filter-all";
pub(crate) const COMMENTS_WORKSPACE_ONLY_KEY: &str = "comments-workspace-only";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum CommentFilter {
    #[default]
    Open,
    Resolved,
    All,
}

impl CommentFilter {
    pub(crate) fn includes(self, status: CommentStatus) -> bool {
        self == Self::All || (self == Self::Open) == (status == CommentStatus::Open)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CapturedCommentAnchor {
    pub doc_id: DocumentId,
    pub selector: TextQuoteSelector,
}

#[derive(Default)]
pub(crate) struct CommentsPanelState {
    pub filter: CommentFilter,
    pub page: usize,
    pub expanded_replies: Option<String>,
    pub selected_thread: Option<String>,
    pub composer_open: bool,
    pub composer_anchor: Option<CapturedCommentAnchor>,
    pub composer_body: TextEdit,
    pub replying_thread: Option<String>,
    pub reply_body: TextEdit,
    pub confirming_delete: Option<String>,
    drafts: std::collections::HashMap<DocumentId, Draft>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CommentPanelAction {
    StartNewFromSelection,
    CancelComposer,
    SubmitNewComment,
    StartReply(String),
    CancelReply,
    CopyDraft,
    Page(usize),
    ToggleReplies(String),
    SubmitReply(String),
    ToggleStatus { thread_id: String, resolved: bool },
    AskDelete(String),
    CancelDelete,
    DeleteThread(String),
    JumpToThread(String),
    SelectThread(String),
    Refresh,
    SetFilter(CommentFilter),
}

pub(crate) type CommentActionFn<S> = Rc<dyn Fn(&mut S, CommentPanelAction, &mut Tx)>;
pub(crate) type CommentEditFn<S> = Rc<dyn Fn(&mut S) -> &mut TextEdit>;

pub(crate) struct CommentsPanelHooks<S: 'static> {
    pub width: f32,
    pub on_action: CommentActionFn<S>,
    pub edit_composer: CommentEditFn<S>,
    pub edit_reply: CommentEditFn<S>,
}

pub(crate) fn view<S: 'static>(
    panel: &CommentsPanelState,
    active: Option<&ActiveDocSidecar>,
    workspace_enabled: bool,
    has_active_doc: bool,
    theme: WorkbenchTheme,
    hooks: CommentsPanelHooks<S>,
) -> El {
    let threads = active.map_or(&[][..], |a| a.resolved.comments.as_slice());
    let root = full_col()
        .key(COMMENTS_PANEL_KEY)
        .role("region")
        .label(tr("comments.title"))
        .h_full()
        .min_h(0.0)
        .clip_rounded(0.0);

    if !workspace_enabled {
        let msg = format!(
            "{} — {}",
            tr("comments.workspace_only_title"),
            tr("comments.workspace_only_body")
        );
        return root.child(full_col().px(10.0).py(10.0).child(notice_banner(
            COMMENTS_WORKSPACE_ONLY_KEY,
            msg,
            Tone::Subtle,
            theme,
        )));
    }
    if !has_active_doc {
        return root.child(empty_state(
            "comments-no-doc",
            tr("comments.no_document"),
            None,
            theme,
        ));
    }

    let unavailable = active.is_none_or(|a| a.comments_error.is_some());
    let mut root = root;
    if unavailable {
        let mut message = notice_banner(
            "comments-load-error",
            tr("comments.load_error"),
            Tone::Warning,
            theme,
        );
        if let Some(reason) = active.and_then(|a| a.comments_error.as_deref()) {
            message = message.help(reason.to_owned());
        }
        root = root.child(
            full_col()
                .key("comments-error-wrap")
                .px(10.)
                .py(6.)
                .child(message),
        );
    }
    let open = threads
        .iter()
        .filter(|c| c.thread.status == CommentStatus::Open)
        .count();
    let count = match panel.filter {
        CommentFilter::Open => open,
        CommentFilter::Resolved => threads.len() - open,
        CommentFilter::All => threads.len(),
    };
    let pages = count.div_ceil(PAGE_SIZE);
    let page = panel.page.min(pages.saturating_sub(1));
    let writing = panel.composer_open || panel.replying_thread.is_some();
    if !threads.is_empty() || unavailable {
        root = root.child(toolbar(
            panel,
            threads.len(),
            open,
            unavailable,
            theme,
            &hooks,
        ));
    }
    if pages > 1 {
        root = root.child(pagination(page, pages, theme, &hooks.on_action));
    }

    let mut list = full_col()
        .key("comments-scroll-list")
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .px(10.)
        .py(8.)
        .gap(10.);
    if let Some(anchor) = panel
        .composer_anchor
        .as_ref()
        .filter(|_| panel.composer_open)
    {
        list = list.child(
            card(theme)
                .key("comments-composer-card")
                .role("region")
                .label(tr("comments.new"))
                .child(
                    text(tr("comments.new"))
                        .font(theme.label_sm)
                        .color(theme.ink),
                )
                .child(quote_excerpt(
                    &truncate_quote(&anchor.selector.exact, 100),
                    false,
                    theme,
                ))
                .child(render_input_footer(
                    [
                        COMMENTS_COMPOSER_INPUT_KEY,
                        COMMENTS_COMPOSER_SUBMIT_KEY,
                        "comments-composer-cancel",
                    ],
                    [tr("comments.new"), tr("comments.composer_placeholder")],
                    &panel.composer_body,
                    theme,
                    Rc::clone(&hooks.edit_composer),
                    &hooks.on_action,
                    [
                        if unavailable {
                            CommentPanelAction::CopyDraft
                        } else {
                            CommentPanelAction::SubmitNewComment
                        },
                        CommentPanelAction::CancelComposer,
                    ],
                )),
        );
    }

    // Keep a reply reachable when a filter, page or incoming edit hides
    // its parent. A deleted thread cannot accept another reply.
    let visible = threads
        .iter()
        .rev()
        .filter(|item| panel.filter.includes(item.thread.status))
        .skip(page * PAGE_SIZE)
        .take(PAGE_SIZE);
    if let Some(tid) = panel.replying_thread.as_deref()
        && !visible.clone().any(|item| item.thread.id == tid)
    {
        if let Some(item) = threads.iter().find(|item| item.thread.id == tid) {
            list = list.child(render_thread_card(item, panel, unavailable, theme, &hooks));
        } else {
            list = list.child(
                card(theme)
                    .key("comments-missing-thread")
                    .child(wrap_text(
                        tr("comments.reply_removed"),
                        theme.detail,
                        theme.muted,
                    ))
                    .child(reply_form(panel, tid, true, theme, &hooks)),
            );
        }
    }
    for item in visible {
        list = list.child(render_thread_card(item, panel, unavailable, theme, &hooks));
    }
    if count == 0 && !writing && !unavailable {
        let heading = match panel.filter {
            _ if threads.is_empty() => tr("comments.empty_all"),
            CommentFilter::Open => tr("comments.empty_open"),
            CommentFilter::Resolved => tr("comments.empty_resolved"),
            CommentFilter::All => tr("comments.empty_all"),
        };
        let mut empty = full_col()
            .key("comments-empty-state")
            .py(22.)
            .gap(10.)
            .items_center()
            .child(text(heading).font(theme.label_sm).color(theme.ink));
        if threads.is_empty() {
            empty = empty
                .child(
                    text(tr("comments.empty_hint"))
                        .font(theme.detail)
                        .color(theme.muted)
                        .wrap_anywhere(),
                )
                .child(new_button(true, theme, &hooks.on_action));
        } else {
            empty = empty.child(text_button(
                "comments-show-all",
                tr("comments.show_all"),
                theme.accent,
                theme,
                &hooks.on_action,
                CommentPanelAction::SetFilter(CommentFilter::All),
            ));
        }
        list = list.child(empty);
    }
    root.child(list.scroll_bar(&theme.kit()))
}

fn full_col() -> El {
    col().w_full().min_w(0.0)
}

fn wrap_row(gap: f32) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(gap)
}

fn wrap_text(s: String, font: TextStyle, color: rune::Color) -> El {
    text(s)
        .font(font)
        .color(color)
        .w_full()
        .min_w(0.0)
        .wrap_anywhere()
}

// ── controls.rs ─────────────────────────────────────────────────────────────────
// Inspector controls, draft actions and pagination.

fn render_input_footer<S: 'static>(
    keys: [&'static str; 3],
    texts: [String; 2],
    value: &TextEdit,
    theme: WorkbenchTheme,
    edit_fn: CommentEditFn<S>,
    on_action: &CommentActionFn<S>,
    actions: [CommentPanelAction; 2],
) -> El {
    let [input_key, submit_key, cancel_key] = keys;
    let [label, placeholder] = texts;
    let [submit_action, cancel_action] = actions;
    let (submit_enter, submit_click) = (Rc::clone(on_action), Rc::clone(on_action));
    let sa_enter = submit_action.clone();
    let copy = submit_action == CommentPanelAction::CopyDraft;
    let can_post = !value.text.trim().is_empty();
    let input = single_line_input(
        input_key,
        value,
        InputMode::Text,
        placeholder,
        false,
        theme,
        move |s| edit_fn(s),
    )
    .label(label)
    .fill(theme.canvas)
    .on_submit(move |s, tx| {
        if can_post && !copy && !tx.key_repeat() {
            submit_enter(s, sa_enter.clone(), tx);
        }
    });
    let footer = wrap_row(5.0)
        .child(action_chip_tx(
            if copy {
                "comments-reply-copy"
            } else {
                submit_key
            },
            if copy {
                tr("comments.copy_draft")
            } else {
                tr("comments.post")
            },
            Tone::Primary,
            true,
            !can_post,
            theme,
            move |s, tx| submit_click(s, submit_action.clone(), tx),
        ))
        .child(text_button(
            cancel_key,
            tr("comments.cancel"),
            theme.muted,
            theme,
            on_action,
            cancel_action,
        ));
    full_col().gap(5.0).child(input).child(footer)
}

fn reply_form<S: 'static>(
    panel: &CommentsPanelState,
    id: &str,
    unavailable: bool,
    theme: WorkbenchTheme,
    hooks: &CommentsPanelHooks<S>,
) -> El {
    render_input_footer(
        [
            "comments-reply-input",
            "comments-reply-submit",
            "comments-reply-cancel",
        ],
        [tr("comments.reply"), tr("comments.reply_placeholder")],
        &panel.reply_body,
        theme,
        Rc::clone(&hooks.edit_reply),
        &hooks.on_action,
        [
            if unavailable {
                CommentPanelAction::CopyDraft
            } else {
                CommentPanelAction::SubmitReply(id.to_owned())
            },
            CommentPanelAction::CancelReply,
        ],
    )
    .key(format!("comment-reply-form-{id}"))
}

fn text_button<S: 'static>(
    key: impl Into<String>,
    label: String,
    ink: rune::Color,
    theme: WorkbenchTheme,
    on_action: &CommentActionFn<S>,
    action: CommentPanelAction,
) -> El {
    let act = Rc::clone(on_action);
    button_base(key, label.clone(), theme)
        .h(28.)
        .px(7.)
        .center()
        .radius(6.)
        .on_press(move |s: &mut S, tx: &mut Tx| act(s, action.clone(), tx))
        .child(text(label).font(theme.detail).color(ink).truncate())
}

fn icon_action<S: 'static>(
    key: impl Into<String>,
    label: String,
    symbol: &'static Icon,
    theme: WorkbenchTheme,
    hooks: &CommentActionFn<S>,
    action: CommentPanelAction,
) -> El {
    let act = Rc::clone(hooks);
    button_base(key, label.clone(), theme)
        .help(label)
        .size(28., 28.)
        .shrink_by(0.)
        .center()
        .radius(6.)
        .on_press(move |s: &mut S, tx: &mut Tx| act(s, action.clone(), tx))
        .child(icon(symbol, 15.).color(theme.muted).a11y_hidden())
}

fn new_button<S: 'static>(
    show_label: bool,
    theme: WorkbenchTheme,
    actions: &CommentActionFn<S>,
) -> El {
    let act = Rc::clone(actions);
    let label = tr("comments.new");
    let mut button = button_base(COMMENTS_NEW_BTN_KEY, label.clone(), theme)
        .help(label.clone())
        .h(28.)
        .px(6.)
        .gap(4.)
        .shrink_by(0.)
        .center()
        .radius(6.)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            act(s, CommentPanelAction::StartNewFromSelection, tx)
        })
        .child(icon(&glyphs::PLUS, 16.).color(theme.accent).a11y_hidden());
    if show_label {
        button = button
            .fill(theme.accent.alpha(0.10))
            .child(text(label).font(theme.label_sm).color(theme.accent));
    }
    button
}

static REFRESH: Icon = Icon {
    name: "comments-refresh",
    view: 16.,
    body: r#"<path d="M13.75 6A6 6 0 1 0 13.5 10M13.75 2.25V6H10" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

fn toolbar<S: 'static>(
    panel: &CommentsPanelState,
    total: usize,
    open: usize,
    unavailable: bool,
    theme: WorkbenchTheme,
    hooks: &CommentsPanelHooks<S>,
) -> El {
    let narrow = hooks.width < 252.;
    let mut bar = full_col()
        .key("comments-toolbar")
        .px(10.)
        .py(5.)
        .gap(4.)
        .shrink_by(0.);
    let mut line = row()
        .key("comments-toolbar-line")
        .w_full()
        .min_w(0.)
        .items_center();
    if total > 0 {
        let mut filters = row()
            .key("comments-toolbar-filters")
            .min_w(0.)
            .flex_wrap()
            .items_center()
            .gap(2.);
        for (key, label, count, filter) in [
            (
                "comments-filter-open",
                tr("comments.filter_open"),
                open,
                CommentFilter::Open,
            ),
            (
                COMMENTS_FILTER_RESOLVED_KEY,
                tr("comments.filter_resolved"),
                total - open,
                CommentFilter::Resolved,
            ),
            (
                COMMENTS_FILTER_ALL_KEY,
                tr("comments.filter_all"),
                total,
                CommentFilter::All,
            ),
        ] {
            let act = Rc::clone(&hooks.on_action);
            let selected = panel.filter == filter;
            let accessible = format!("{label} ({count})");
            let mut button = button_base(key, accessible.clone(), theme)
                .help(accessible)
                .checked(selected)
                .h(28.)
                .px(if narrow { 4. } else { 6. })
                .gap(4.)
                .radius(6.)
                .center()
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    act(s, CommentPanelAction::SetFilter(filter), tx)
                })
                .child(
                    text(label)
                        .font(if selected {
                            theme.label_sm
                        } else {
                            theme.detail
                        })
                        .color(if selected { theme.ink } else { theme.muted }),
                );
            if selected {
                button = button.fill(theme.hover);
            }
            if filter == CommentFilter::Open && open > 0 && !narrow {
                let count = if open > 99 {
                    "99+".to_owned()
                } else {
                    open.to_string()
                };
                button = button.child(text(count).font(theme.caption_strong).color(theme.accent));
            }
            filters = filters.child(button);
        }
        if narrow {
            bar = bar.child(filters);
        } else {
            line = line.child(filters);
        }
    }
    if narrow && !panel.composer_open && !unavailable {
        line = line.child(new_button(true, theme, &hooks.on_action));
    }
    line = line.child(spacer().key("comments-toolbar-spacer"));
    if !narrow && !panel.composer_open && !unavailable {
        line = line.child(new_button(false, theme, &hooks.on_action));
    }
    bar.child(line.child(icon_action(
        "comments-refresh-btn",
        tr("comments.refresh"),
        &REFRESH,
        theme,
        &hooks.on_action,
        CommentPanelAction::Refresh,
    )))
}

fn pagination<S: 'static>(
    page: usize,
    pages: usize,
    theme: WorkbenchTheme,
    actions: &CommentActionFn<S>,
) -> El {
    let mut bar = row()
        .key("comments-pagination")
        .w_full()
        .px(10.)
        .items_center()
        .shrink_by(0.);
    if page > 0 {
        bar = bar.child(icon_action(
            "comments-prev",
            tr("comments.previous"),
            &glyphs::CHEVRON_LEFT,
            theme,
            actions,
            CommentPanelAction::Page(page - 1),
        ));
    }
    bar = bar
        .child(spacer())
        .child(
            text(format!("{} / {pages}", page + 1))
                .font(theme.detail)
                .color(theme.muted),
        )
        .child(spacer());
    if page + 1 < pages {
        bar = bar.child(icon_action(
            "comments-next",
            tr("comments.next"),
            &glyphs::CHEVRON_RIGHT,
            theme,
            actions,
            CommentPanelAction::Page(page + 1),
        ));
    }
    bar
}

// ── drafts.rs ─────────────────────────────────────────────────────────────────
// Unsubmitted comments belong to the open document and never enter its Markdown.

enum Draft {
    Comment(CapturedCommentAnchor, TextEdit),
    Reply(String, TextEdit),
}

impl CommentsPanelState {
    pub(crate) fn has_draft_for(&self, id: DocumentId, active: Option<DocumentId>) -> bool {
        self.drafts.contains_key(&id)
            || (self.writing().is_some()
                && self.composer_anchor.as_ref().map(|a| a.doc_id).or(active) == Some(id))
    }

    pub(crate) fn forget_document(&mut self, id: DocumentId, active: Option<DocumentId>) {
        self.drafts.remove(&id);
        if self.composer_anchor.as_ref().map(|a| a.doc_id).or(active) == Some(id) {
            self.close_composer();
            self.close_reply();
        }
    }

    pub(crate) fn writing(&self) -> Option<&'static str> {
        if self.composer_open && !self.composer_body.text.trim().is_empty() {
            Some(COMMENTS_COMPOSER_INPUT_KEY)
        } else if self.replying_thread.is_some() && !self.reply_body.text.trim().is_empty() {
            Some("comments-reply-input")
        } else {
            None
        }
    }

    pub(crate) fn reveal(&mut self, id: &str, threads: &[ResolvedCommentThread]) {
        if let Some(thread) = threads.iter().find(|t| t.thread.id == id) {
            if !self.filter.includes(thread.thread.status) {
                self.filter = match thread.thread.status {
                    CommentStatus::Open => CommentFilter::Open,
                    CommentStatus::Resolved => CommentFilter::Resolved,
                };
            }
            self.page = threads
                .iter()
                .rev()
                .filter(|t| self.filter.includes(t.thread.status))
                .position(|t| t.thread.id == id)
                .unwrap_or(0)
                / PAGE_SIZE;
            self.selected_thread = Some(id.to_owned());
        }
    }

    pub(crate) fn open_composer(&mut self, anchor: CapturedCommentAnchor) {
        self.close_reply();
        self.confirming_delete = None;
        self.composer_open = true;
        self.composer_anchor = Some(anchor);
        self.composer_body = TextEdit::default();
    }

    pub(crate) fn close_composer(&mut self) {
        self.composer_open = false;
        self.composer_anchor = None;
        self.composer_body = TextEdit::default();
    }

    pub(crate) fn start_reply(&mut self, thread_id: String) {
        self.close_composer();
        self.confirming_delete = None;
        self.replying_thread = Some(thread_id.clone());
        self.selected_thread = Some(thread_id);
        self.reply_body = TextEdit::default();
    }

    pub(crate) fn close_reply(&mut self) {
        self.replying_thread = None;
        self.reply_body = TextEdit::default();
    }

    pub(crate) fn switch_document(
        &mut self,
        previous: Option<DocumentId>,
        next: Option<DocumentId>,
        is_open: impl Fn(DocumentId) -> bool,
    ) {
        if let Some(id) = previous
            && self.writing().is_some()
        {
            if let Some(anchor) = self.composer_anchor.take() {
                self.drafts.insert(
                    id,
                    Draft::Comment(anchor, std::mem::take(&mut self.composer_body)),
                );
            } else if let Some(tid) = self.replying_thread.take() {
                self.drafts
                    .insert(id, Draft::Reply(tid, std::mem::take(&mut self.reply_body)));
            }
        }
        self.selected_thread = None;
        self.page = 0;
        self.expanded_replies = None;
        self.confirming_delete = None;
        self.close_composer();
        self.close_reply();
        self.drafts.retain(|id, _| is_open(*id));
        match next.and_then(|id| self.drafts.remove(&id)) {
            Some(Draft::Comment(anchor, body)) => {
                self.open_composer(anchor);
                self.composer_body = body;
            }
            Some(Draft::Reply(tid, body)) => {
                self.start_reply(tid);
                self.reply_body = body;
            }
            None => {}
        }
    }
}

// ── thread.rs ─────────────────────────────────────────────────────────────────
// Comment content, quotes and replies.

static TRASH: Icon = Icon {
    name: "comments-delete",
    view: 16.,
    body: r#"<path d="M2.5 4h11M6 4V2.25h4V4M4 4l.6 9.5h6.8L12 4M7 6.5v4.5M9 6.5v4.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static JUMP: Icon = Icon {
    name: "comments-jump",
    view: 16.,
    body: r#"<path d="M4 12l8-8M5 4h7v7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

fn author_meta_row(
    author: &str,
    agent: Option<&str>,
    created_ms: u64,
    extra_badges: &[(String, Tone)],
    theme: WorkbenchTheme,
) -> El {
    let mut r = wrap_row(4.0).child(
        text(author.to_owned())
            .font(theme.label_sm)
            .color(theme.ink)
            .truncate()
            .shrink(),
    );
    if let Some(a) = agent
        && !a.trim().is_empty()
    {
        r = r.child(status_badge(a.to_owned(), Tone::Accent, theme));
    }
    for (lbl, tone) in extra_badges {
        r = r.child(status_badge(lbl.clone(), *tone, theme));
    }
    let ts = format_comment_timestamp(created_ms);
    if !ts.is_empty() {
        r = r.child(text(ts).font(theme.caption).color(theme.muted));
    }
    r
}

fn render_thread_card<S: 'static>(
    item: &ResolvedCommentThread,
    panel: &CommentsPanelState,
    unavailable: bool,
    theme: WorkbenchTheme,
    hooks: &CommentsPanelHooks<S>,
) -> El {
    let thread = &item.thread;
    let id = &thread.id;
    let selected = panel.selected_thread.as_deref() == Some(id.as_str());
    let resolved = thread.status == CommentStatus::Resolved;
    let anchored = item.anchor.range().is_some();

    let mut badges: Vec<(String, Tone)> = Vec::new();
    if resolved && panel.filter != CommentFilter::Resolved {
        badges.push((tr("comments.badge_resolved"), Tone::Success));
    }
    match &item.anchor {
        AnchorMatch::Exact { .. } => {}
        AnchorMatch::Fuzzy { .. } => badges.push((tr("comments.badge_fuzzy"), Tone::Warning)),
        AnchorMatch::Orphaned => badges.push((tr("comments.badge_orphaned"), Tone::Warning)),
    }
    let meta = author_meta_row(
        &thread.author,
        thread.agent.as_deref(),
        thread.created_at_ms,
        &badges,
        theme,
    );

    let quote = truncate_quote(&thread.selector.exact, 140);
    let mut quote_box = quote_excerpt(&quote, anchored, theme);
    if anchored {
        let act = Rc::clone(&hooks.on_action);
        let jid = id.clone();
        quote_box = quote_box
            .role("button")
            .label(format!("{} {quote}", tr("comments.jump")))
            .help(tr("comments.jump"))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(theme.hover)
            .focus_ring(1.5, 1.0, focus_color(theme))
            .on_press(move |s: &mut S, tx: &mut Tx| {
                act(s, CommentPanelAction::JumpToThread(jid.clone()), tx)
            });
    }

    let mut box_el = col()
        .key(format!("comment-thread-{id}"))
        .role("region")
        .label(format!(
            "{}: {}",
            thread.author,
            truncate_quote(&thread.body, 60)
        ))
        .w_full()
        .min_w(0.0)
        .px(8.0)
        .py(10.0)
        .gap(8.0)
        .fill(if selected {
            theme.accent.alpha(if theme.dark { 0.09 } else { 0.06 })
        } else {
            rune::Color::TRANSPARENT
        })
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.45))
        .child(meta.key(format!("comment-meta-{id}")))
        .child(quote_box.key(format!("comment-quote-{id}")))
        .child(
            wrap_text(thread.body.clone(), theme.ui, theme.ink).key(format!("comment-body-{id}")),
        );

    if !thread.replies.is_empty() {
        let expanded = panel.expanded_replies.as_deref() == Some(id);
        let hidden = thread.replies.len().saturating_sub(3);
        if hidden > 0 {
            let label = if expanded {
                tr("comments.collapse_replies")
            } else {
                tr_fmt!("comments.more_replies", count => hidden)
            };
            box_el = box_el.child(text_button(
                format!("comment-replies-toggle-{id}"),
                label,
                theme.accent,
                theme,
                &hooks.on_action,
                CommentPanelAction::ToggleReplies(id.to_owned()),
            ));
        }
        let from = if expanded { 0 } else { hidden };
        box_el = box_el.child(
            render_replies(&thread.replies[from..], theme).key(format!("comment-replies-{id}")),
        );
    }
    if panel.replying_thread.as_deref() == Some(id) {
        return box_el.child(reply_form(panel, id, unavailable, theme, hooks));
    }
    if unavailable {
        return box_el;
    }

    let actions = if panel.confirming_delete.as_deref() == Some(id) {
        let cancel = Rc::clone(&hooks.on_action);
        let delete = Rc::clone(&hooks.on_action);
        let tid = id.clone();
        full_col()
            .gap(6.)
            .on_escape(move |s: &mut S, tx| cancel(s, CommentPanelAction::CancelDelete, tx))
            .child(wrap_text(
                tr("comments.confirm_delete"),
                theme.detail,
                theme.ink,
            ))
            .child(
                wrap_row(5.)
                    .child(text_button(
                        "comment-delete-cancel",
                        tr("comments.cancel"),
                        theme.ink,
                        theme,
                        &hooks.on_action,
                        CommentPanelAction::CancelDelete,
                    ))
                    .child(action_chip_tx(
                        "comment-delete-confirm",
                        tr("comments.delete"),
                        Tone::Danger,
                        false,
                        false,
                        theme,
                        move |s, tx| delete(s, CommentPanelAction::DeleteThread(tid.clone()), tx),
                    )),
            )
    } else {
        wrap_row(2.)
            .child(text_button(
                format!("comment-reply-btn-{id}"),
                tr("comments.reply"),
                theme.accent,
                theme,
                &hooks.on_action,
                CommentPanelAction::StartReply(id.clone()),
            ))
            .child(text_button(
                format!("comment-resolve-btn-{id}"),
                if resolved {
                    tr("comments.reopen")
                } else {
                    tr("comments.resolve")
                },
                theme.muted,
                theme,
                &hooks.on_action,
                CommentPanelAction::ToggleStatus {
                    thread_id: id.clone(),
                    resolved: !resolved,
                },
            ))
            .child(spacer())
            .child(icon_action(
                format!("comment-delete-btn-{id}"),
                tr("comments.delete"),
                &TRASH,
                theme,
                &hooks.on_action,
                CommentPanelAction::AskDelete(id.clone()),
            ))
    };
    let act_sel = Rc::clone(&hooks.on_action);
    let sel_id = id.clone();
    box_el
        .on_press(move |s: &mut S, tx: &mut Tx| {
            act_sel(s, CommentPanelAction::SelectThread(sel_id.clone()), tx)
        })
        .child(actions.key(format!("comment-actions-{id}")))
}

fn quote_excerpt(quote: &str, anchored: bool, theme: WorkbenchTheme) -> El {
    let mut quote_el = row()
        .w_full()
        .min_w(0.)
        .items_center()
        .gap(6.)
        .px(9.)
        .py(5.)
        .border_sides([0., 0., 0., 2.], theme.accent.alpha(0.55))
        .child(
            text(quote.to_owned())
                .font(theme.detail)
                .color(theme.muted)
                .grow(1.)
                .min_w(0.)
                .wrap_anywhere(),
        );
    if anchored {
        quote_el = quote_el.child(
            icon(&JUMP, 13.)
                .color(theme.muted)
                .a11y_hidden()
                .shrink_by(0.),
        );
    }
    quote_el
}

fn render_replies(replies: &[pica_workspace::CommentReply], theme: WorkbenchTheme) -> El {
    let mut list = full_col()
        .gap(5.0)
        .pl(8.0)
        .border_sides([0.0, 0.0, 0.0, 2.0], theme.rule.alpha(0.8));
    for r in replies {
        let meta = author_meta_row(&r.author, r.agent.as_deref(), r.created_at_ms, &[], theme);
        list = list.child(
            full_col()
                .key(format!("comment-reply-{}", r.id))
                .gap(2.0)
                .child(meta)
                .child(wrap_text(r.body.clone(), theme.detail, theme.ink)),
        );
    }
    list
}

// Display a compact quotation, preserving the original W3C selector on disk.
// Do not split or join every word of a selection spanning an entire document.
fn truncate_quote(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim_start();
    let title = trimmed.trim_start_matches('#');
    let raw = if (1..=6).contains(&(trimmed.len() - title.len()))
        && title.starts_with([' ', '\t'])
        && !title.trim_start().is_empty()
    {
        title
    } else {
        trimmed
    };
    let mut text = String::new();
    let mut space = false;
    let mut count = 0;
    for c in raw.chars() {
        if c.is_whitespace() {
            space = !text.is_empty();
            continue;
        }
        if count + usize::from(space) >= max_chars {
            text.push('…');
            break;
        }
        if space {
            text.push(' ');
            count += 1;
            space = false;
        }
        text.push(c);
        count += 1;
    }
    text
}

fn format_comment_timestamp(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(DateTime::from_timestamp_millis)
        .map(|utc| utc.with_timezone(&Local).format("%m-%d %H:%M").to_string())
        .unwrap_or_default()
}
