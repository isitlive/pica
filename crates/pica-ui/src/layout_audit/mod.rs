//! Minimal Rune runtime sanity & finite-geometry check for UI tests.
//!
//! Checks real framework health (`paint_keep_mismatches`, `live_only_warnings`,
//! `panic_report`, `duplicate_keys`, `portal_warnings`, sibling key-shift
//! warnings) and finite non-negative element geometry, plus `transient.rs`
//! mid-transition checks and `settle_math_and_layout`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub(crate) mod transient;

pub(crate) use self::transient::audit_transition_frames;

use std::time::{Duration, Instant};

use rune::{ElementInfo, Runtime};

use crate::state::WorkbenchState;
use crate::test_support::FRAME_DT;

/// One runtime or geometry violation discovered by [`audit_runtime`].
#[derive(Clone, Debug)]
pub(crate) struct LayoutViolation {
    pub check: &'static str,
    pub detail: String,
}

/// Summary of a single rendered Rune frame check.
#[derive(Clone, Debug, Default)]
pub(crate) struct LayoutAuditReport {
    pub violations: Vec<LayoutViolation>,
    pub total_elements: usize,
    pub checked_blocks: usize,
    pub checked_tables: usize,
}

impl LayoutAuditReport {
    pub(super) fn push(&mut self, check: &'static str, detail: impl Into<String>) {
        self.violations.push(LayoutViolation {
            check,
            detail: detail.into(),
        });
    }

    /// Panics with a readable list of violations if any check failed.
    #[track_caller]
    pub(crate) fn assert_clean(&self, scenario: &str) {
        if !self.violations.is_empty() {
            let mut msg = format!(
                "Layout/Rendering audit FAILED for '{scenario}' ({} violation(s); \
                 total={}, blocks={}, tables={}):\n",
                self.violations.len(),
                self.total_elements,
                self.checked_blocks,
                self.checked_tables,
            );
            for (idx, v) in self.violations.iter().take(25).enumerate() {
                msg.push_str(&format!("  {}. [{}] {}\n", idx + 1, v.check, v.detail));
            }
            if self.violations.len() > 25 {
                msg.push_str(&format!(
                    "  ... and {} more violation(s)\n",
                    self.violations.len() - 25
                ));
            }
            panic!("{msg}");
        }
    }
}

/// Runs runtime-health and finite-geometry checks against a settled `Runtime`.
#[must_use]
pub(crate) fn audit_runtime(rt: &Runtime<WorkbenchState>) -> LayoutAuditReport {
    let elements = rt.elements();
    let mut report = LayoutAuditReport {
        total_elements: elements.len(),
        ..LayoutAuditReport::default()
    };

    let live: Vec<&ElementInfo> = elements
        .iter()
        .filter(|el| !el.exiting && el.opacity > 0.01)
        .collect();

    for el in &live {
        let [x, y, w, h] = el.rect;
        if !(x.is_finite()
            && y.is_finite()
            && w.is_finite()
            && h.is_finite()
            && w >= -0.01
            && h >= -0.01)
        {
            report.push(
                "non_finite_geometry",
                format!(
                    "element key={:?} path={} has invalid rect {:?}",
                    el.key, el.path, el.rect
                ),
            );
        }
        if el.role == "table" && key_of(el).starts_with("rich-table-") {
            report.checked_tables += 1;
        }
    }

    let scroll_paths: Vec<&str> = live
        .iter()
        .filter(|e| {
            let k = key_of(e);
            k == "document-scroll" || k.ends_with("-document-scroll")
        })
        .map(|e| e.path.as_str())
        .collect();
    if !scroll_paths.is_empty() {
        for el in &live {
            if parse_block_index(key_of(el)).is_some()
                && scroll_paths
                    .iter()
                    .any(|scroll_path| is_descendant_of(&el.path, scroll_path))
            {
                report.checked_blocks += 1;
            }
        }
    }

    let pk = rt.paint_keep_mismatches();
    if pk > 0 {
        report.push(
            "paint_keep",
            format!("Rune PaintKeep self-check reported {pk} mismatch(es)"),
        );
    }
    let live_warns = rt.live_only_warnings();
    if !live_warns.is_empty() {
        report.push(
            "live_only",
            format!(
                "Rune live_only check reported {} stale-view warning(s): {:?}",
                live_warns.len(),
                live_warns
            ),
        );
    }
    if let Some(panic_rep) = rt.panic_report() {
        report.push(
            "panic_report",
            format!("Rune runtime captured a panic report: {panic_rep:?}"),
        );
    }
    let dup_keys = rt.duplicate_keys();
    if !dup_keys.is_empty() {
        report.push(
            "duplicate_keys",
            format!(
                "Rune reported {} duplicate sibling key(s): {:?}",
                dup_keys.len(),
                dup_keys
            ),
        );
    }
    let portal_warns = rt.portal_warnings();
    if !portal_warns.is_empty() {
        report.push(
            "portal_warnings",
            format!(
                "Rune reported {} portal warning(s): {:?}",
                portal_warns.len(),
                portal_warns
            ),
        );
    }
    if let Some(key_warns) = rt.key_warnings() {
        for warn in key_warns {
            if warn.contains("unkeyed sibling shift") || warn.contains("duplicate key") {
                report.push("key_warnings", warn.clone());
            }
        }
    }
    report
}

fn parse_block_index(key: &str) -> Option<usize> {
    let idx = key.find("block-")?;
    let suffix = &key[idx..];
    let tail = suffix.rsplit_once('-')?.1;
    let digits = tail.strip_prefix('s').unwrap_or(tail);
    digits.parse::<usize>().ok()
}

pub(super) fn key_of(el: &ElementInfo) -> &str {
    el.key.as_deref().unwrap_or("")
}

pub(super) fn is_descendant_of(child_path: &str, ancestor_path: &str) -> bool {
    child_path
        .strip_prefix(ancestor_path)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Polls until RaTeX background workers settle and promotes all ready math rasters
/// into the live Rune element tree.
pub(crate) fn settle_math_and_layout(rt: &mut Runtime<WorkbenchState>) {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut settled_streak = 0_u8;
    while Instant::now() < deadline {
        let commits_before = rt.stats.commits;
        rt.frame(FRAME_DT);
        let islands_ready = rt.state.app.islands.math.is_settled()
            && rt.state.app.islands.mermaid.is_settled()
            && rt.state.app.islands.highlight.is_settled();
        let bg_tasks_ready = rt.state.windows.values().all(|w| {
            !w.sub.workspace_stats.is_scanning()
                && w.sub.problems.is_settled()
                && w.sub.files_panel.is_note_titles_settled()
                && !w.sub.empty_stage_slot.is_running()
                && !w.sub.location_siblings_titles_slot.is_running()
                && !w.sub.path_probe_slot.is_running()
                && !w.sub.custom_syntax_slot.is_running()
                && w.sub.sidecar.is_settled()
                && !matches!(
                    w.search_host.outline().phase(),
                    crate::workspace_search::OutlinePhase::Loading
                )
        });
        let islands_changed = rt.state.app.islands.math.poll()
            | rt.state.app.islands.mermaid.poll()
            | rt.state.app.islands.highlight.poll();
        if islands_changed || rt.stats.commits != commits_before {
            if islands_changed {
                rt.invalidate();
            }
            settled_streak = 0;
            continue;
        }
        if islands_ready && bg_tasks_ready {
            settled_streak += 1;
            if settled_streak >= 3 {
                break;
            }
        } else {
            settled_streak = 0;
            std::thread::sleep(Duration::from_millis(12));
        }
    }
    rt.settle_all();
    rt.frame(FRAME_DT);
}
