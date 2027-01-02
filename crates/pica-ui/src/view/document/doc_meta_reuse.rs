//! Incremental CST metadata reuse and dirty-range byte/block rebasing
//! for [`CachedDocMetadata`].

use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use pica_buffer::{BufferOffset, TextSource as _};
use pica_markdown::SyntaxKind;

use super::super::chrome_tabs::fast_hash_bytes;

#[inline]
fn shift_usize(v: usize, delta: isize) -> usize {
    (v as isize + delta).max(0) as usize
}

#[inline]
fn shift_byte_range(r: &Range<usize>, delta: isize) -> Range<usize> {
    shift_usize(r.start, delta)..shift_usize(r.end, delta)
}

#[inline]
fn shift_buf_range(r: &Range<BufferOffset>, delta: isize) -> Range<BufferOffset> {
    BufferOffset::new(shift_usize(r.start.get(), delta))
        ..BufferOffset::new(shift_usize(r.end.get(), delta))
}

/// Returns `Some(meta)` when incremental CST diff guarantees that position-bearing
/// metadata cached in [`crate::state::CachedDocMetadata`] can either be reused
/// verbatim or cheaply rebased in `O(headings + footnotes + details + math)`
/// without rescanning the document.
///
/// Covers:
/// 1. **Untouched suffix/prefix**: no heading section, `<details>`, math block,
///    footnote, or custom block is affected.
/// 2. **Dirty-range leaf edits (in-place typing AND Enter/Backspace paragraph
///    splits/merges)**: editing safe non-heading, non-math, non-HTML, non-footnote
///    leaf blocks (`BlankLines`, `Paragraph`, `FencedCodeBlock`, `IndentedCodeBlock`,
///    `Table`, `ThematicBreak`), incrementally rebasing `heading_sections` (block
///    indices, `content_block_count`, and byte ranges), `html_details_blocks`,
///    `footnotes`, and `math_block_numbers` without falling back to 6 full-doc CST walks.
pub(in crate::view) fn try_reuse_doc_meta(
    prev_syntax: &pica_markdown::SyntaxTree,
    new_syntax: &pica_markdown::SyntaxTree,
    new_text: &pica_buffer::Rope,
    meta: &crate::state::CachedDocMetadata,
) -> Option<crate::state::CachedDocMetadata> {
    if prev_syntax.reference_epoch() != new_syntax.reference_epoch() {
        return None;
    }
    if !meta.custom_blocks.is_empty() || !meta.protected_ranges.is_empty() {
        return None;
    }
    let change = new_syntax.changed_blocks_since(prev_syntax.id())?;
    // A paste, replace-all or history jump can invalidate most blocks.
    // Proving reuse with a tree seek per block then costs more than the
    // normal marker scans. Keep this check local, including on long lines.
    if change.old.len() > 64 || change.new.len() > 64 {
        return None;
    }
    let has_custom_block_rules = !meta.compiled_custom_syntax.block_rules().is_empty();
    let has_custom_inline_rules = !meta.compiled_custom_syntax.inline_rules().is_empty();

    let is_safe_leaf = |kind: Option<SyntaxKind>| {
        matches!(
            kind,
            Some(
                SyntaxKind::Paragraph
                    | SyntaxKind::BlankLines
                    | SyntaxKind::Heading
                    | SyntaxKind::ThematicBreak
                    | SyntaxKind::FencedCodeBlock
                    | SyntaxKind::IndentedCodeBlock
                    | SyntaxKind::Table
            )
        )
    };

    let is_non_heading_leaf = |kind: Option<SyntaxKind>| {
        matches!(
            kind,
            Some(
                SyntaxKind::BlankLines
                    | SyntaxKind::Paragraph
                    | SyntaxKind::ThematicBreak
                    | SyntaxKind::FencedCodeBlock
                    | SyntaxKind::IndentedCodeBlock
                    | SyntaxKind::Table
            )
        )
    };

    let block_is_clean = |idx: usize, inspected: &mut usize| -> bool {
        let kind = new_syntax.top_level_kind(idx);
        if !is_safe_leaf(kind) {
            return false;
        }
        if has_custom_inline_rules
            && matches!(
                kind,
                Some(SyntaxKind::FencedCodeBlock | SyntaxKind::IndentedCodeBlock)
            )
        {
            return false;
        }
        if matches!(
            kind,
            Some(SyntaxKind::Paragraph | SyntaxKind::Heading | SyntaxKind::Table)
        ) && let Some(range) = new_syntax.top_level_range(idx)
        {
            *inspected += range.end.bytes_since(range.start);
            if *inspected > 128 * 1024 {
                return false;
            }
            let raw = new_text.slice(range);
            if has_custom_block_rules
                && matches!(kind, Some(SyntaxKind::Paragraph | SyntaxKind::Heading))
                && raw.contains(":::")
            {
                return false;
            }
            if has_custom_inline_rules
                && raw
                    .bytes()
                    .any(|b| matches!(b, b'`' | b'$' | b'<' | b'\\' | b'@' | b':' | b'.'))
            {
                return false;
            }
        }
        true
    };

    // Fast path 1: neither <details> nor heading sections nor math block numbers nor footnotes overlap.
    let no_metadata_overlap = meta.footnotes.is_empty()
        && meta
            .html_details_blocks
            .last()
            .is_none_or(|last| change.old.start > last.end_block_index)
        && meta
            .heading_sections
            .last()
            .is_none_or(|last| change.old.start > last.end_block_index)
        && meta.math_block_numbers.is_empty();
    if no_metadata_overlap {
        if change
            .old
            .clone()
            .any(|idx| !is_safe_leaf(prev_syntax.top_level_kind(idx)))
        {
            return None;
        }
        let mut inspected = 0;
        if change
            .new
            .clone()
            .any(|idx| !block_is_clean(idx, &mut inspected))
        {
            return None;
        }
        return Some(meta.clone());
    }

    // Fast path 2: local non-heading, non-math, non-HTML, non-footnote leaf edit
    // (supports BOTH same-length typing AND Enter/Backspace paragraph splits/merges!).
    let mut old_content_blocks: usize = 0;
    for idx in change.old.clone() {
        let prev_kind = prev_syntax.top_level_kind(idx);
        if !is_non_heading_leaf(prev_kind) {
            return None;
        }
        if prev_kind != Some(SyntaxKind::BlankLines) {
            old_content_blocks += 1;
        }
    }

    let mut inspected = 0;
    let mut new_content_blocks: usize = 0;
    for idx in change.new.clone() {
        let new_kind = new_syntax.top_level_kind(idx);
        if !is_non_heading_leaf(new_kind) {
            return None;
        }
        if new_kind != Some(SyntaxKind::BlankLines) {
            new_content_blocks += 1;
            if let Some(range) = new_syntax.top_level_range(idx) {
                if range.end.bytes_since(range.start) > 128 * 1024 {
                    return None;
                }
                let raw = new_text.slice(range);
                if raw.contains("$$") || raw.contains("\\[") {
                    return None;
                }
            }
            if !block_is_clean(idx, &mut inspected) {
                return None;
            }
        }
    }

    let prev_len = prev_syntax.root().range().end.get();
    let new_len = new_syntax.root().range().end.get();
    let byte_delta = new_len as isize - prev_len as isize;
    let block_delta = change.new.len() as isize - change.old.len() as isize;
    let content_delta = new_content_blocks as isize - old_content_blocks as isize;

    // Exact byte span in `prev_syntax` covered by `change.old` (or insertion point when empty).
    let (edit_old_start_byte, edit_old_end_byte) = if change.old.is_empty() {
        let pos = if change.old.start == 0 {
            0
        } else {
            prev_syntax
                .top_level_range(change.old.start - 1)
                .map_or(prev_len, |r| r.end.get())
        };
        (pos, pos)
    } else {
        let s = prev_syntax
            .top_level_range(change.old.start)
            .map_or(0, |r| r.start.get());
        let e = prev_syntax
            .top_level_range(change.old.end - 1)
            .map_or(prev_len, |r| r.end.get());
        (s, e)
    };

    // 1. Validate & rebase footnotes: no footnote definition may overlap the edited byte span.
    let next_footnotes = if meta.footnotes.is_empty() {
        Rc::clone(&meta.footnotes)
    } else {
        let mut any_shifted = false;
        for def in meta.footnotes.footnotes.values() {
            if def.range.start.get() < edit_old_end_byte
                && def.range.end.get() > edit_old_start_byte
            {
                return None;
            }
            if byte_delta != 0 && def.range.start.get() >= edit_old_end_byte {
                any_shifted = true;
            }
        }
        if any_shifted {
            let mut rebased = (*meta.footnotes).clone();
            for def in rebased.footnotes.values_mut() {
                if def.range.start.get() >= edit_old_end_byte {
                    def.range = shift_buf_range(&def.range, byte_delta);
                }
            }
            Rc::new(rebased)
        } else {
            Rc::clone(&meta.footnotes)
        }
    };

    // 2. Validate & rebase `<details>` blocks: edits may not touch opener/closer blocks.
    let next_details = if meta.html_details_blocks.is_empty() {
        Rc::clone(&meta.html_details_blocks)
    } else if byte_delta == 0 && block_delta == 0 {
        for d in meta.html_details_blocks.iter() {
            let touches_opener =
                change.old.start <= d.start_block_index && d.start_block_index < change.old.end;
            let touches_closer =
                change.old.start <= d.end_block_index && d.end_block_index < change.old.end;
            if touches_opener || touches_closer {
                return None;
            }
        }
        Rc::clone(&meta.html_details_blocks)
    } else {
        let mut rebased = (*meta.html_details_blocks).clone();
        for d in &mut rebased {
            let touches_opener =
                change.old.start <= d.start_block_index && d.start_block_index < change.old.end;
            let touches_closer =
                change.old.start <= d.end_block_index && d.end_block_index < change.old.end;
            if touches_opener || touches_closer {
                return None;
            }
            if d.start_block_index >= change.old.end {
                d.start_block_index = shift_usize(d.start_block_index, block_delta);
                d.end_block_index = shift_usize(d.end_block_index, block_delta);
                d.byte_range = shift_byte_range(&d.byte_range, byte_delta);
                d.opener_byte_range = shift_byte_range(&d.opener_byte_range, byte_delta);
                d.closer_byte_range = shift_byte_range(&d.closer_byte_range, byte_delta);
            } else if d.end_block_index >= change.old.end {
                // Edit strictly inside a multi-block `<details>...</details>` body.
                d.end_block_index = shift_usize(d.end_block_index, block_delta);
                d.byte_range.end = shift_usize(d.byte_range.end, byte_delta);
                d.closer_byte_range = shift_byte_range(&d.closer_byte_range, byte_delta);
            }
        }
        Rc::new(rebased)
    };

    // 3. Rebase `math_block_numbers` (keyed by start byte offset).
    let (next_math_nums, next_math_sig) = if meta.math_block_numbers.is_empty() || byte_delta == 0 {
        (Rc::clone(&meta.math_block_numbers), meta.math_num_sig)
    } else {
        let mut any_shifted = false;
        for &offset in meta.math_block_numbers.keys() {
            if offset >= edit_old_start_byte && offset < edit_old_end_byte {
                return None;
            }
            if offset >= edit_old_end_byte {
                any_shifted = true;
            }
        }
        if any_shifted {
            let mut rebased = BTreeMap::new();
            let mut m_sig = meta.math_block_numbers.len() as u64;
            for (&offset, label) in meta.math_block_numbers.iter() {
                let next_off = if offset >= edit_old_end_byte {
                    shift_usize(offset, byte_delta)
                } else {
                    offset
                };
                m_sig = m_sig
                    .wrapping_mul(0x0100_0000_01b3)
                    .wrapping_add(next_off as u64);
                m_sig ^= fast_hash_bytes(label.as_bytes());
                rebased.insert(next_off, label.clone());
            }
            (Rc::new(rebased), m_sig)
        } else {
            (Rc::clone(&meta.math_block_numbers), meta.math_num_sig)
        }
    };

    // 4. Rebase `heading_sections` (block indices, content counts, and byte ranges).
    let next_headings = if meta.heading_sections.is_empty()
        || (byte_delta == 0 && block_delta == 0 && content_delta == 0)
    {
        Rc::clone(&meta.heading_sections)
    } else {
        let mut rebased = (*meta.heading_sections).clone();
        let prev_total_blocks = prev_syntax.top_level_count();
        for sec in &mut rebased {
            if change.old.start <= sec.heading_block_index
                && sec.heading_block_index < change.old.end
            {
                return None;
            }
            if sec.heading_block_index >= change.old.end {
                sec.heading_block_index = shift_usize(sec.heading_block_index, block_delta);
                sec.end_block_index = shift_usize(sec.end_block_index, block_delta);
                sec.heading_byte_range = shift_byte_range(&sec.heading_byte_range, byte_delta);
                sec.body_byte_range = shift_byte_range(&sec.body_byte_range, byte_delta);
            } else {
                // Does this section enclose the edit (either overlapping `change.old`,
                // or appending right at the end of a trailing EOF section)?
                let encloses = if change.old.is_empty() {
                    sec.end_block_index >= change.old.start
                        || (change.old.start == prev_total_blocks
                            && sec.end_block_index + 1 == prev_total_blocks)
                } else {
                    sec.end_block_index >= change.old.start
                };
                if encloses {
                    let next_end = shift_usize(sec.end_block_index, block_delta);
                    let next_content =
                        (sec.content_block_count as isize + content_delta).max(0) as usize;
                    sec.end_block_index = next_end;
                    sec.content_block_count = next_content;
                    if sec.end_block_index > sec.heading_block_index {
                        let first_body_start = new_syntax
                            .top_level_range(sec.heading_block_index + 1)
                            .map_or(sec.heading_byte_range.end, |r| r.start.get());
                        let last_body_end = new_syntax
                            .top_level_range(sec.end_block_index)
                            .map_or(first_body_start, |r| r.end.get());
                        sec.body_byte_range = first_body_start..last_body_end.max(first_body_start);
                    } else {
                        sec.body_byte_range =
                            sec.heading_byte_range.end..sec.heading_byte_range.end;
                    }
                }
            }
        }
        Rc::new(rebased)
    };

    let mut next_meta = meta.clone();
    next_meta.footnotes = next_footnotes;
    next_meta.html_details_blocks = next_details;
    next_meta.math_block_numbers = next_math_nums;
    next_meta.math_num_sig = next_math_sig;
    next_meta.heading_sections = next_headings;
    Some(next_meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pica_buffer::{BufferOffset, InputEdit, Rope};
    use pica_markdown::{
        CompiledSyntaxRules, CustomSyntaxRuleSet, DialectFlags, FootnoteIndex, SyntaxTree,
    };
    use std::collections::BTreeMap;

    #[test]
    fn heading_and_math_doc_reuses_doc_meta_on_paragraph_typing() {
        let src =
            "# Heading 1\n\nAlpha paragraph.\n\n$$\nx^2\n$$\n\n## Heading 2\n\nBeta paragraph.\n";
        let prev_rope = Rope::from(src);
        let prev_tree = SyntaxTree::parse(&prev_rope, DialectFlags::pica());
        let mut math_nums = BTreeMap::new();
        math_nums.insert(4usize, "(1)".to_owned());
        let meta = crate::state::CachedDocMetadata {
            footnotes: Rc::new(FootnoteIndex::default()),
            math_block_numbers: Rc::new(math_nums),
            math_num_sig: 1,
            custom_syntax_sig: 0,
            compiled_custom_syntax: Rc::new(CompiledSyntaxRules::compile(
                &CustomSyntaxRuleSet::default(),
            )),
            custom_blocks: Rc::new(Vec::new()),
            protected_ranges: Rc::new(Vec::new()),
            html_details_blocks: Rc::new(Vec::new()),
            heading_sections: Rc::new(crate::section_fold::scan_heading_sections(
                &prev_tree, &prev_rope,
            )),
        };

        let insert_at = src.find("paragraph.").unwrap();
        let inserted = "extended ";
        let mut new_rope = prev_rope.clone();
        new_rope
            .replace(
                BufferOffset::new(insert_at)..BufferOffset::new(insert_at),
                inserted,
            )
            .unwrap();
        let new_tree = prev_tree.reparse(
            &new_rope,
            InputEdit {
                start: BufferOffset::new(insert_at),
                old_end: BufferOffset::new(insert_at),
                new_end: BufferOffset::new(insert_at + inserted.len()),
            },
        );
        let reused = try_reuse_doc_meta(&prev_tree, &new_tree, &new_rope, &meta)
            .expect("in-place paragraph typing in heading+math doc must reuse doc_meta");
        let fresh = crate::section_fold::scan_heading_sections(&new_tree, &new_rope);
        assert_eq!(*reused.heading_sections, fresh);
        assert_eq!(*reused.math_block_numbers, *meta.math_block_numbers);
    }

    #[test]
    fn paragraph_split_enter_reuses_and_rebases_headings_footnotes_details_and_math() {
        let src = concat!(
            "# Section 1\n\n",
            "Alpha beta paragraph with ref[^1].\n\n",
            "<details>\n<summary>Info</summary>\n\nHidden body\n\n</details>\n\n",
            "$$\nx^2 + y^2\n$$\n\n",
            "## Section 2\n\n",
            "Trailing paragraph.\n\n",
            "[^1]: Footnote body.\n",
        );
        let prev_rope = Rope::from(src);
        let prev_tree = SyntaxTree::parse(&prev_rope, DialectFlags::pica());
        let math_nums = crate::view::leaves::collect_math_block_numbers(&prev_rope, &prev_tree);
        let meta = crate::state::CachedDocMetadata {
            footnotes: Rc::new(FootnoteIndex::extract(&prev_tree, &prev_rope)),
            math_block_numbers: Rc::new(math_nums),
            math_num_sig: 1,
            custom_syntax_sig: 0,
            compiled_custom_syntax: Rc::new(CompiledSyntaxRules::compile(
                &CustomSyntaxRuleSet::default(),
            )),
            custom_blocks: Rc::new(Vec::new()),
            protected_ranges: Rc::new(Vec::new()),
            html_details_blocks: Rc::new(crate::view::scan_html_details_blocks(
                &prev_tree, &prev_rope,
            )),
            heading_sections: Rc::new(crate::section_fold::scan_heading_sections(
                &prev_tree, &prev_rope,
            )),
        };

        // Split the first paragraph into two paragraphs via Enter+Enter.
        let split_at = src.find("beta").unwrap();
        let inserted = "\n\n";
        let mut new_rope = prev_rope.clone();
        new_rope
            .replace(
                BufferOffset::new(split_at)..BufferOffset::new(split_at),
                inserted,
            )
            .unwrap();
        let new_tree = prev_tree.reparse(
            &new_rope,
            InputEdit {
                start: BufferOffset::new(split_at),
                old_end: BufferOffset::new(split_at),
                new_end: BufferOffset::new(split_at + inserted.len()),
            },
        );
        let reused = try_reuse_doc_meta(&prev_tree, &new_tree, &new_rope, &meta)
            .expect("paragraph Enter split with footnotes+<details>+math must reuse doc_meta");
        assert_eq!(
            *reused.heading_sections,
            crate::section_fold::scan_heading_sections(&new_tree, &new_rope)
        );
        assert_eq!(
            *reused.html_details_blocks,
            crate::view::scan_html_details_blocks(&new_tree, &new_rope)
        );
        assert_eq!(
            *reused.footnotes,
            FootnoteIndex::extract(&new_tree, &new_rope)
        );
        assert_eq!(
            *reused.math_block_numbers,
            crate::view::leaves::collect_math_block_numbers(&new_rope, &new_tree)
        );
    }
}
