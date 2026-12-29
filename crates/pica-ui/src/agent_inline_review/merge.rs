//! Mathematically exact CoW-Rope multi-hunk coalescing for [`InlineReviewStore`].
//!
//! Guarantees that after any sequence of Agent edits—including partial overlaps,
//! enclosing 2..N existing hunks, zero-width pure deletions, pure insertions,
//! multi-edit transactions, and UTF-8 / CJK / emoji boundaries—all pending hunks
//! on a document remain strictly non-overlapping and `revert_all()` restores the
//! exact original bytes (#599 G3).

use std::ops::Range;

use pica_buffer::{BufferOffset, Rope, Selection, SelectionSet, TextSource as _};
use pica_editor::DocumentSession;
use pica_mcp::{AgentChange, AgentEditRange};
use pica_workspace::WorkspacePath;

use super::InlineChangeHunk;

struct WorkingHunk {
    id: u64,
    path: WorkspacePath,
    client: String,
    range: Range<BufferOffset>,
    before_text: String,
    unsaved_in_memory: bool,
}

fn ranges_overlap_for_merge(hunk: &Range<BufferOffset>, edit: &Range<BufferOffset>) -> bool {
    if hunk.start < hunk.end && edit.start < edit.end {
        hunk.start < edit.end && edit.start < hunk.end
    } else if hunk.start == hunk.end {
        // Pure deletion hunk sitting inside or on the boundary of the new edit.
        edit.start <= hunk.start && hunk.start <= edit.end
    } else {
        // Pure insertion edit landing inside or on the boundary of an existing hunk.
        hunk.start <= edit.start && edit.start <= hunk.end
    }
}

fn reconstruct_pre_change_rope(post_text: &Rope, edits: &[AgentEditRange]) -> Rope {
    let mut rope = post_text.clone();
    for edit in edits.iter().rev() {
        let limit = rope.end();
        let start = edit.after.start.min(limit);
        let end = edit.after.end.min(limit).max(start);
        let _ = rope.replace(start..end, &edit.before_text);
    }
    rope
}

fn inverse_offset(pos: BufferOffset, edits: &[AgentEditRange]) -> BufferOffset {
    let mut cur = pos.get();
    for edit in edits.iter().rev() {
        let a_start = edit.after.start.get();
        let a_end = edit.after.end.get();
        let b_start = edit.before.start.get();
        let b_end = edit.before.end.get();
        if cur >= a_end {
            cur = cur.saturating_sub(a_end).saturating_add(b_end);
        } else if cur > a_start {
            cur = b_start;
        }
    }
    BufferOffset::new(cur)
}

fn resolve_pre_range(
    hunk: &InlineChangeHunk,
    doc: &DocumentSession,
    pre_rope: &Rope,
    edits: &[AgentEditRange],
) -> Option<Range<BufferOffset>> {
    // Fast exact path: `last_range` already tracks the exact pre-change byte span
    // (updated on every Agent commit and user edit), so even zero-width pure
    // deletions and multi-hunk enclosures resolve to their exact original offset.
    if hunk.last_range.end <= pre_rope.end()
        && pre_rope.slice(hunk.last_range.clone()) == hunk.after_text
    {
        return Some(hunk.last_range.clone());
    }
    let cur = doc.tracked(hunk.track)?.primary().range();
    let limit = pre_rope.end();
    let start = inverse_offset(cur.start, edits).min(limit);
    let end = inverse_offset(cur.end, edits).min(limit).max(start);
    Some(start..end)
}

fn shift_offset(off: BufferOffset, delta: isize, limit: usize) -> BufferOffset {
    let next = (off.get() as isize)
        .saturating_add(delta)
        .clamp(0, limit as isize) as usize;
    BufferOffset::new(next)
}

pub(super) fn record_change_coalesced(
    hunks: &mut Vec<InlineChangeHunk>,
    next_id: &mut u64,
    active_hunk_id: &mut Option<u64>,
    doc: &mut DocumentSession,
    change: &AgentChange,
    client: &str,
) -> bool {
    if change.edits.is_empty() {
        return false;
    }

    let mut r_step = reconstruct_pre_change_rope(doc.text(), &change.edits);

    // Extract all existing hunks for `change.document`, resolve their exact pre-change
    // ranges, and untrack their old `TrackId`s so we re-bind clean disjoint tracks at the end.
    let mut other_hunks = Vec::with_capacity(hunks.len());
    let mut doc_hunks: Vec<WorkingHunk> = Vec::new();
    for h in hunks.drain(..) {
        if h.document == change.document {
            let pre_range = resolve_pre_range(&h, doc, &r_step, &change.edits);
            doc.untrack(h.track);
            if let Some(range) = pre_range {
                doc_hunks.push(WorkingHunk {
                    id: h.id,
                    path: h.path,
                    client: h.client,
                    range,
                    before_text: h.before_text,
                    unsaved_in_memory: h.unsaved_in_memory,
                });
            } else if *active_hunk_id == Some(h.id) {
                *active_hunk_id = None;
            }
        } else {
            other_hunks.push(h);
        }
    }
    doc_hunks.sort_by_key(|h| (h.range.start, h.range.end, h.id));

    let mut cumulative_shift: isize = 0;
    for edit in &change.edits {
        let step_limit = r_step.len();
        let e_start = shift_offset(edit.before.start, cumulative_shift, step_limit);
        let e_end = shift_offset(edit.before.end, cumulative_shift, step_limit).max(e_start);
        let e_pre = e_start..e_end;

        let mut overlapping = Vec::new();
        let mut disjoint = Vec::with_capacity(doc_hunks.len());
        for h in doc_hunks.drain(..) {
            if ranges_overlap_for_merge(&h.range, &e_pre) {
                overlapping.push(h);
            } else {
                disjoint.push(h);
            }
        }
        overlapping.sort_by_key(|h| (h.range.start, h.range.end, h.id));

        let union_start = overlapping
            .iter()
            .map(|h| h.range.start)
            .fold(e_pre.start, BufferOffset::min);
        let union_end = overlapping
            .iter()
            .map(|h| h.range.end)
            .fold(e_pre.end, BufferOffset::max);

        // Reconstruct exact pre-Agent `combined_before` across `union_start..union_end`
        // by splicing every absorbed hunk's original `before_text` into `r_step`.
        let mut combined_before = String::new();
        let mut cursor = union_start;
        for ov in &overlapping {
            if ov.range.start > cursor {
                combined_before.push_str(&r_step.slice(cursor..ov.range.start));
            }
            combined_before.push_str(&ov.before_text);
            cursor = cursor.max(ov.range.end);
        }
        if union_end > cursor {
            combined_before.push_str(&r_step.slice(cursor..union_end));
        }

        // Advance `r_step` by applying `edit` in current step coordinates.
        let _ = r_step.replace(e_pre.clone(), &edit.after_text);
        let delta: isize = (edit.after_text.len() as isize)
            - (e_pre.end.get().saturating_sub(e_pre.start.get()) as isize);
        let next_limit = r_step.len();
        let union_after_end = shift_offset(union_end, delta, next_limit).max(union_start);
        let union_after = union_start..union_after_end;

        // Shift every surviving disjoint hunk strictly after `e_pre.end`.
        for h in &mut disjoint {
            if h.range.start >= e_pre.end {
                h.range.start = shift_offset(h.range.start, delta, next_limit);
                h.range.end = shift_offset(h.range.end, delta, next_limit).max(h.range.start);
            }
        }

        let reused_id = overlapping.first().map(|h| h.id);
        let was_unsaved = overlapping.iter().any(|h| h.unsaved_in_memory);
        // Split multi-block insertions AND multi-block replacements (such as
        // `edit-section --op replace`) along top-level Markdown block boundaries
        // (outside fenced code and `$$` display math), matching unchanged blocks
        // via exact LCS so each modified or added paragraph/table/heading can be
        // accepted or discarded independently while preserving byte-exact revert.
        let after_text = r_step.slice(union_after.clone());
        let split_hunks = split_block_aligned_hunks(&combined_before, after_text.as_ref());
        if split_hunks.is_empty() {
            // Every top-level block was byte-identical after coalescing (no-op).
            if overlapping.iter().any(|h| *active_hunk_id == Some(h.id)) {
                *active_hunk_id = None;
            }
        } else if split_hunks.len() > 1
            || split_hunks[0].0 != combined_before
            || split_hunks[0].1 != (0..after_text.len())
        {
            let mut primary_id = reused_id;
            let mut first_new_id = None;
            for (sub_before, rel) in split_hunks {
                let id = primary_id.take().unwrap_or_else(|| {
                    *next_id = next_id.saturating_add(1);
                    *next_id
                });
                if first_new_id.is_none() {
                    first_new_id = Some(id);
                }
                let sub_start = BufferOffset::new(union_after.start.get() + rel.start);
                let sub_end = BufferOffset::new(union_after.start.get() + rel.end);
                disjoint.push(WorkingHunk {
                    id,
                    path: change.path.clone(),
                    client: client.to_owned(),
                    range: sub_start..sub_end,
                    before_text: sub_before,
                    unsaved_in_memory: was_unsaved || change.in_memory_only,
                });
            }
            if overlapping
                .iter()
                .skip(1)
                .any(|h| *active_hunk_id == Some(h.id))
            {
                *active_hunk_id = first_new_id;
            }
        } else {
            let merged_id = reused_id.unwrap_or_else(|| {
                *next_id = next_id.saturating_add(1);
                *next_id
            });
            // If any absorbed non-primary hunk held `active_hunk_id`, transfer focus to `merged_id`.
            if overlapping
                .iter()
                .skip(1)
                .any(|h| *active_hunk_id == Some(h.id))
            {
                *active_hunk_id = Some(merged_id);
            }
            disjoint.push(WorkingHunk {
                id: merged_id,
                path: change.path.clone(),
                client: client.to_owned(),
                range: union_after,
                before_text: combined_before,
                unsaved_in_memory: was_unsaved || change.in_memory_only,
            });
        }
        disjoint.sort_by_key(|h| (h.range.start, h.range.end, h.id));
        // Coalesce any zero-width pure deletion touching an adjacent hunk's boundary so
        // hunks remain strictly disjoint with unambiguous document ordering (#599 G3).
        let mut compacted: Vec<WorkingHunk> = Vec::with_capacity(disjoint.len());
        for h in disjoint {
            if let Some(prev) = compacted.last_mut()
                && prev.range.end == h.range.start
                && (prev.range.is_empty() || h.range.is_empty())
            {
                prev.range.end = h.range.end;
                prev.before_text.push_str(&h.before_text);
                prev.unsaved_in_memory |= h.unsaved_in_memory;
                if *active_hunk_id == Some(h.id) {
                    *active_hunk_id = Some(prev.id);
                }
            } else {
                compacted.push(h);
            }
        }
        doc_hunks = compacted;
        cumulative_shift = cumulative_shift.saturating_add(delta);
    }

    // Re-bind surviving non-noop hunks to fresh `TrackId`s on `doc`.
    let doc_end = doc.text().end();
    *hunks = other_hunks;
    for wh in doc_hunks {
        let start = wh.range.start.min(doc_end);
        let end = wh.range.end.min(doc_end).max(start);
        let clamped = start..end;
        let live_after = doc.text().slice(clamped.clone()).into_owned();
        if live_after == wh.before_text {
            if *active_hunk_id == Some(wh.id) {
                *active_hunk_id = None;
            }
            continue;
        }
        let track = doc.track(SelectionSet::single(Selection::new(
            clamped.start,
            clamped.end,
        )));
        if active_hunk_id.is_none() {
            *active_hunk_id = Some(wh.id);
        }
        hunks.push(InlineChangeHunk {
            id: wh.id,
            document: change.document,
            path: wh.path,
            client: wh.client,
            track,
            last_range: clamped,
            before_text: wh.before_text,
            after_text: live_after,
            unsaved_in_memory: wh.unsaved_in_memory,
        });
    }
    true
}

/// Splits a Markdown text along top-level blank-line boundaries (never splitting
/// inside fenced code blocks or `$$` display math), returning strictly contiguous
/// byte ranges covering `0..text.len()`.
///
/// Blank-line separators are attached to the **start** of the following block so
/// that independently reverting an added block removes its blank separator too
/// without leaving orphaned double blank lines.
fn split_top_level_blocks(text: &str, split_before_eol: bool) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut block_start = 0usize;
    let mut seen_content = false;
    let mut pending_split: Option<usize> = None;
    let mut last_content_eol: usize = 0;
    let mut fence: Option<(char, usize)> = None;
    let mut in_math = false;

    let mut pos = 0usize;
    while pos < text.len() {
        let line_end = text[pos..]
            .find('\n')
            .map_or(text.len(), |rel| pos + rel + 1);
        let line = &text[pos..line_end];
        let trimmed = line.trim();
        let is_blank = trimmed.is_empty();

        if is_blank {
            if seen_content && fence.is_none() && !in_math && pending_split.is_none() {
                let split_at = if split_before_eol {
                    last_content_eol
                } else {
                    pos
                };
                if split_at > block_start {
                    pending_split = Some(split_at);
                }
            }
        } else {
            if let Some(split_at) = pending_split.take()
                && split_at > block_start
            {
                ranges.push(block_start..split_at);
                block_start = split_at;
            }
            seen_content = true;
            let trimmed_eol = line.trim_end_matches(['\r', '\n']).len();
            last_content_eol = pos + trimmed_eol;

            if let Some((fch, flen)) = fence {
                let count = trimmed.chars().take_while(|&c| c == fch).count();
                if count >= flen && trimmed[count * fch.len_utf8()..].trim().is_empty() {
                    fence = None;
                }
            } else if !in_math && (trimmed.starts_with("```") || trimmed.starts_with("~~~")) {
                let fch = trimmed.chars().next().unwrap_or('`');
                let flen = trimmed.chars().take_while(|&c| c == fch).count();
                if flen >= 3 {
                    fence = Some((fch, flen));
                }
            } else if fence.is_none() && trimmed == "$$" {
                in_math = !in_math;
            }
        }
        pos = line_end;
    }

    if block_start < text.len() {
        ranges.push(block_start..text.len());
    }
    ranges
}

/// Aligns top-level Markdown blocks between `before` and `after`, returning
/// strictly non-overlapping, sorted `(before_slice, after_range)` hunks whose
/// reverse replacement reconstructs `before` byte-for-byte.
fn split_block_aligned_hunks(before: &str, after: &str) -> Vec<(String, Range<usize>)> {
    if before == after {
        return Vec::new();
    }
    let split_before_eol = !before.ends_with('\n') && !after.ends_with('\n');
    let b_blocks = split_top_level_blocks(before, split_before_eol);
    let a_blocks = split_top_level_blocks(after, split_before_eol);

    if b_blocks.len() <= 1 && a_blocks.len() <= 1 {
        return vec![(before.to_owned(), 0..after.len())];
    }
    if a_blocks.is_empty() {
        return vec![(before.to_owned(), 0..0)];
    }
    if b_blocks.is_empty() {
        return a_blocks.into_iter().map(|r| (String::new(), r)).collect();
    }

    // Match byte-identical top-level blocks so unchanged paragraphs inside a
    // section rewrite emit zero review noise.
    let m = b_blocks.len();
    let n = a_blocks.len();
    let mut matches: Vec<(usize, usize)> = Vec::new();
    if m.saturating_mul(n) <= 4096 {
        let mut dp = vec![0u32; (m + 1) * (n + 1)];
        let stride = n + 1;
        for i in (0..m).rev() {
            let bs = &before[b_blocks[i].clone()];
            for j in (0..n).rev() {
                dp[i * stride + j] = if bs == &after[a_blocks[j].clone()] {
                    dp[(i + 1) * stride + (j + 1)] + 1
                } else {
                    dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0usize, 0usize);
        while i < m && j < n {
            if before[b_blocks[i].clone()] == after[a_blocks[j].clone()] {
                matches.push((i, j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    } else {
        // Bounded fallback for huge multi-block rewrites: match common prefix & suffix.
        let mut p = 0usize;
        while p < m && p < n && before[b_blocks[p].clone()] == after[a_blocks[p].clone()] {
            matches.push((p, p));
            p += 1;
        }
        let mut s = 0usize;
        while p + s < m
            && p + s < n
            && before[b_blocks[m - 1 - s].clone()] == after[a_blocks[n - 1 - s].clone()]
        {
            s += 1;
        }
        for k in (0..s).rev() {
            matches.push((m - 1 - k, n - 1 - k));
        }
    }

    // Sentinel closing the final gap after the last matched block.
    matches.push((m, n));

    let mut out: Vec<(String, Range<usize>)> = Vec::new();
    let (mut bi, mut ai) = (0usize, 0usize);
    for (mb, ma) in matches {
        let b_len = mb.saturating_sub(bi);
        let a_len = ma.saturating_sub(ai);
        if b_len == 0 && a_len == 0 {
            bi = mb + 1;
            ai = ma + 1;
            continue;
        }
        if a_len == 0 {
            // Pure block deletion at the start of the next matched after-block (or EOF).
            let anchor = if ma < n {
                a_blocks[ma].start
            } else {
                after.len()
            };
            let b_span = b_blocks[bi].start..b_blocks[mb - 1].end;
            out.push((before[b_span].to_owned(), anchor..anchor));
        } else if b_len == 0 {
            // Pure block insertion(s): one independent hunk per top-level block.
            for r in &a_blocks[ai..ma] {
                out.push((String::new(), r.clone()));
            }
        } else if b_len <= a_len {
            // Pair each before-block 1-to-1 with its corresponding after-block, and
            // emit any additional after-blocks as independent pure-insertion hunks.
            for k in 0..b_len {
                let mut b_range = b_blocks[bi + k].clone();
                let mut a_range = a_blocks[ai + k].clone();
                // Trim shared leading newline separators when both sides carry them.
                while b_range.start < b_range.end && a_range.start < a_range.end {
                    let bc = before.as_bytes()[b_range.start];
                    let ac = after.as_bytes()[a_range.start];
                    if bc == ac && matches!(bc, b'\n' | b'\r') {
                        b_range.start += 1;
                        a_range.start += 1;
                    } else {
                        break;
                    }
                }
                if before[b_range.clone()] != after[a_range.clone()] {
                    out.push((before[b_range].to_owned(), a_range));
                }
            }
            for r in &a_blocks[ai + b_len..ma] {
                out.push((String::new(), r.clone()));
            }
        } else {
            // More before-blocks than after-blocks: pair `0..a_len-1` 1-to-1 and
            // fold the remaining deleted before-blocks into the final paired hunk.
            for k in 0..a_len.saturating_sub(1) {
                let mut b_range = b_blocks[bi + k].clone();
                let mut a_range = a_blocks[ai + k].clone();
                while b_range.start < b_range.end && a_range.start < a_range.end {
                    let bc = before.as_bytes()[b_range.start];
                    let ac = after.as_bytes()[a_range.start];
                    if bc == ac && matches!(bc, b'\n' | b'\r') {
                        b_range.start += 1;
                        a_range.start += 1;
                    } else {
                        break;
                    }
                }
                if before[b_range.clone()] != after[a_range.clone()] {
                    out.push((before[b_range].to_owned(), a_range));
                }
            }
            let last_k = a_len - 1;
            let mut b_range = b_blocks[bi + last_k].start..b_blocks[mb - 1].end;
            let mut a_range = a_blocks[ai + last_k].clone();
            while b_range.start < b_range.end && a_range.start < a_range.end {
                let bc = before.as_bytes()[b_range.start];
                let ac = after.as_bytes()[a_range.start];
                if bc == ac && matches!(bc, b'\n' | b'\r') {
                    b_range.start += 1;
                    a_range.start += 1;
                } else {
                    break;
                }
            }
            if before[b_range.clone()] != after[a_range.clone()] {
                out.push((before[b_range].to_owned(), a_range));
            }
        }
        bi = mb + 1;
        ai = ma + 1;
    }

    out
}
