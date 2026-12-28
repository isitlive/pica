//! Persistent document/workspace notice store and compact rows rendered inside
//! the unified Activity & Notices Center popover.

use pica_workbench::{NoticeCollection, NoticeDraft, NoticeEntry, NoticeKind, NoticeSeverity};
use pica_workspace::DocumentId;
use rune::{Color, El, Icon, Tx, col, row, text};
use rune_kit::{Kit, glyphs};

use super::small_ghost_button;
use super::status_bar::StatusAction;
use crate::i18n::tr;
use crate::text_bounds::BoundedElExt;
use crate::theme::WorkbenchTheme;
use crate::workbench_editorial::editorial_status_dot;

/// Per-window persistent notice store wrapping [`NoticeCollection<DocumentId>`].
///
/// Popover visibility is owned solely by [`crate::workbench_host::ActivePopover::ActivityCenter`].
#[derive(Clone, Debug, Default)]
pub(crate) struct NotificationCenterHost {
    notices: NoticeCollection<DocumentId>,
}

impl NotificationCenterHost {
    /// Creates an empty notice store.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Upserts a general informational notice.
    #[cfg(test)]
    pub(crate) fn show_notice(&mut self, text: impl Into<String>) -> u64 {
        let message = text.into();
        self.upsert(NoticeDraft::general(
            NoticeSeverity::Info,
            message.clone(),
            message,
        ))
    }

    /// Upserts a global notice of `kind` and `severity`.
    pub(crate) fn show_global(
        &mut self,
        kind: NoticeKind,
        severity: NoticeSeverity,
        summary: impl Into<String>,
        detail: impl Into<String>,
    ) -> u64 {
        self.upsert(NoticeDraft {
            document: None,
            kind,
            severity,
            path: None,
            summary: summary.into(),
            detail: detail.into(),
        })
    }

    /// Upserts a structured document notice, deduplicated by `(Option<DocumentId>, NoticeKind)`.
    pub(crate) fn show_document(&mut self, draft: NoticeDraft<DocumentId>) -> u64 {
        self.upsert(draft)
    }

    /// Upserts any [`NoticeDraft`] and returns its generation token.
    pub(crate) fn upsert(&mut self, draft: NoticeDraft<DocumentId>) -> u64 {
        self.notices.upsert(draft)
    }

    /// Captures the current generation for `(document, kind)` before an operation begins.
    #[must_use]
    pub(crate) fn generation(&self, document: DocumentId, kind: NoticeKind) -> u64 {
        self.notices.generation(document, kind)
    }

    /// Clears `(document, kind)` only if its generation still matches `generation`.
    pub(crate) fn clear_for(
        &mut self,
        document: DocumentId,
        kind: NoticeKind,
        generation: u64,
    ) -> bool {
        self.notices.clear_for(document, kind, generation)
    }

    /// Dismisses the single entry identified by `generation`.
    pub(crate) fn dismiss(&mut self, generation: u64) -> bool {
        self.notices.dismiss(generation)
    }

    /// Dismisses all entries; returns `true` if any existed.
    pub(crate) fn clear_all(&mut self) -> bool {
        let had = !self.notices.is_empty();
        self.notices.clear_all();
        had
    }

    /// All retained notices in chronological order.
    #[must_use]
    pub(crate) fn entries(&self) -> &[NoticeEntry<DocumentId>] {
        self.notices.entries()
    }

    /// Highest-severity notice (breaking ties by newest generation).
    #[must_use]
    pub(crate) fn prominent(&self) -> Option<&NoticeEntry<DocumentId>> {
        self.notices.entries().iter().max_by_key(|notice| {
            let rank = match notice.severity() {
                NoticeSeverity::Error => 2_u8,
                NoticeSeverity::Warning => 1,
                NoticeSeverity::Info => 0,
            };
            (rank, notice.generation())
        })
    }

    /// Number of retained notices.
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.notices.entries().len()
    }

    /// Whether no notices are retained.
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.notices.is_empty()
    }

    /// Dismisses every global notice matching `kind`.
    pub(crate) fn clear_global_kind(&mut self, kind: NoticeKind) -> bool {
        let gens: Vec<u64> = self
            .notices
            .entries()
            .iter()
            .filter(|n| n.document().is_none() && n.kind() == kind)
            .map(NoticeEntry::generation)
            .collect();
        let had = !gens.is_empty();
        for gen_id in gens {
            self.dismiss(gen_id);
        }
        had
    }
}

/// Renders one persistent notice entry inside the unified Activity & Notices popover.
pub(super) fn notice_row_view<S: 'static>(
    notice: &NoticeEntry<DocumentId>,
    divider: bool,
    theme: WorkbenchTheme,
    kit: &Kit,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + Clone + 'static,
) -> El {
    let gen_id = notice.generation();
    let (_sev_icon, tone) = notice_severity_style(notice.severity(), theme);
    let kind_label = tr(match notice.kind() {
        NoticeKind::General => "status.notice_kind_general",
        NoticeKind::Save => "status.notice_kind_save",
        NoticeKind::Conflict => "status.notice_kind_conflict",
        NoticeKind::Compare => "status.notice_kind_compare",
        NoticeKind::Recovery => "status.notice_kind_recovery",
        NoticeKind::Watch => "status.notice_kind_watch",
    });

    let mut card = col()
        .key(format!("notice-card-{gen_id}"))
        .w_full()
        .min_w(0.0)
        .px(8.0)
        .py(8.0)
        .gap(4.0);
    if divider {
        card = card.border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.35));
    }
    card = card
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(6.0)
                .child(editorial_status_dot(tone))
                .child(
                    text(kind_label)
                        .font(theme.caption_strong)
                        .color(tone)
                        .truncate()
                        .min_w(0.0)
                        .shrink(),
                ),
        )
        .child(
            text(notice.summary())
                .key(format!("notice-summary-{gen_id}"))
                .font(theme.ui_strong)
                .color(theme.ink)
                .wrap_in_box(),
        );

    if let Some(path) = notice.path() {
        card = card.child(
            text(path)
                .key(format!("notice-path-{gen_id}"))
                .font(theme.caption)
                .color(theme.muted)
                .wrap_in_box(),
        );
    }
    if notice.detail() != notice.summary() {
        card = card.child(
            text(notice.detail())
                .key(format!("notice-detail-{gen_id}"))
                .font(theme.detail)
                .color(theme.muted)
                .wrap_in_box(),
        );
    }

    let mut actions = row().w_full().flex_wrap().items_center().gap(4.0).pt(2.0);
    if let Some(&doc_id) = notice.document() {
        let cb = on_action.clone();
        actions = actions.child(
            small_ghost_button(tr("status.notice_open_document"))
                .icon(&glyphs::FILE_TEXT)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    cb(s, StatusAction::CloseActivityCenter, tx);
                    cb(s, StatusAction::OpenNoticeDocument(doc_id), tx);
                })
                .build(kit)
                .key(format!("notice-open-{gen_id}")),
        );
    }
    let copied = notice.clipboard_text();
    actions = actions
        .child(
            small_ghost_button(tr("status.notice_copy"))
                .icon(&glyphs::COPY)
                .on_press(move |_s: &mut S, tx: &mut Tx| tx.copy(copied.clone()))
                .build(kit)
                .key(format!("notice-copy-{gen_id}")),
        )
        .child(
            small_ghost_button(tr("status.notice_dismiss"))
                .icon(&glyphs::CLOSE)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    on_action(s, StatusAction::DismissNotice(gen_id), tx)
                })
                .build(kit)
                .key(format!("notice-dismiss-{gen_id}")),
        );
    card.child(actions)
}

pub(super) fn notice_severity_style(
    severity: NoticeSeverity,
    theme: WorkbenchTheme,
) -> (&'static Icon, Color) {
    match severity {
        NoticeSeverity::Info => (&glyphs::INFO, theme.info),
        NoticeSeverity::Warning => (&glyphs::WARNING, theme.warning),
        NoticeSeverity::Error => (&glyphs::CIRCLE_X, theme.error),
    }
}
