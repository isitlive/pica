//! GFM pipe tables (GFM §4.10).
//!
//! A table starts when a paragraph's last line is a header row and the next
//! line is a delimiter row with the same number of cells. Cells are split at
//! the block level on every `|` that is not preceded by an odd number of
//! consecutive backslashes; the backslash and pipe of `\|` stay inside the
//! cell as tokens.

use std::ops::Range;
use std::sync::Arc;

use pica_buffer::TextSource;

use super::build::{node, push_role, push_tokens, skip_spaces, trim_end_spaces};
use super::open::OpenKind;
use super::{Parser, Step};
use crate::green::{GreenChild, GreenNode};
use crate::syntax_kind::SyntaxKind;
use crate::text::{Cursor, is_blank, slice, sub};

/// Returns `true` when the `|` at `index` is preceded by an odd number of
/// consecutive backslashes (`\|`, `\\\|`, ...). An even number (`\\|`, ...)
/// escapes the backslashes themselves, leaving `|` as a real column delimiter.
fn is_escaped_pipe(bytes: &[u8], index: usize) -> bool {
    let mut backslashes = 0;
    let mut cursor = index;
    while cursor > 0 && bytes.get(cursor - 1) == Some(&b'\\') {
        backslashes += 1;
        cursor -= 1;
    }
    backslashes % 2 == 1
}

/// Splits a row (starting at its first non-space character, without the
/// line ending) into cell byte ranges. Returns `None` when it has no cell.
pub(super) fn parse_row(row: &str) -> Option<Vec<Range<usize>>> {
    let bytes = row.as_bytes();
    let mut cells = Vec::new();
    let mut prev_pipe: Option<usize> = None;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'|' && !is_escaped_pipe(bytes, index) {
            match prev_pipe {
                None => {
                    if index != 0 {
                        cells.push(0..index);
                    }
                }
                Some(start) => {
                    cells.push(start + 1..index);
                }
            }
            prev_pipe = Some(index);
        }
    }
    let Some(last) = prev_pipe else {
        return (!is_blank(row)).then(|| std::iter::once(0..row.len()).collect());
    };
    if !is_blank(sub(row, last + 1, row.len())) {
        cells.push(last + 1..row.len());
    }
    (!cells.is_empty()).then_some(cells)
}

/// Counts cells in a row without allocating `Vec<Range<usize>>`.
fn count_row_cells(row: &str) -> Option<usize> {
    let bytes = row.as_bytes();
    let mut count = 0_usize;
    let mut prev_pipe: Option<usize> = None;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'|' && !is_escaped_pipe(bytes, index) {
            if prev_pipe.is_some() || index != 0 {
                count += 1;
            }
            prev_pipe = Some(index);
        }
    }
    let Some(last) = prev_pipe else {
        return (!is_blank(row)).then_some(1);
    };
    if !is_blank(sub(row, last + 1, row.len())) {
        count += 1;
    }
    (count > 0).then_some(count)
}

/// Returns `true` when `cell` (trimmed of spaces/tabs) matches `:?-+?:?`.
#[inline]
fn is_valid_delimiter_cell(bytes: &[u8]) -> bool {
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && matches!(bytes[start], b' ' | b'\t') {
        start += 1;
    }
    while end > start && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    if start < end && bytes[start] == b':' {
        start += 1;
    }
    if end > start && bytes[end - 1] == b':' {
        end -= 1;
    }
    start < end && bytes[start..end].iter().all(|&b| b == b'-')
}

/// Returns the number of cells of a delimiter row, if `row` is one.
/// Zero-allocation fast path rejects non-table lines immediately.
fn delimiter_cells(row: &str) -> Option<usize> {
    let bytes = row.as_bytes();
    if !matches!(bytes.first(), Some(b'|' | b'-' | b':')) {
        return None;
    }
    let mut end = bytes.len();
    while end > 0 && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    let mut slice = &bytes[..end];
    if slice.first() == Some(&b'|') {
        slice = &slice[1..];
    }
    if slice.is_empty() {
        return None;
    }
    if slice.last() == Some(&b'|') {
        slice = &slice[..slice.len() - 1];
    }
    let mut count = 0_usize;
    for cell in slice.split(|&b| b == b'|') {
        if !is_valid_delimiter_cell(cell) {
            return None;
        }
        count += 1;
    }
    (count > 0).then_some(count)
}

/// Builds a row node from the line text after the container prefix.
fn row_node(
    kind: SyntaxKind,
    mut children: Vec<GreenChild>,
    line: &str,
    eol: &str,
) -> Arc<GreenNode> {
    let indent_end = skip_spaces(line, 0);
    push_tokens(&mut children, sub(line, 0, indent_end));
    let row = sub(line, indent_end, line.len());
    let cells = parse_row(row).unwrap_or_default();
    let mut position = 0;
    for cell in cells {
        push_tokens(&mut children, sub(row, position, cell.start));
        let text = sub(row, cell.start, cell.end);
        let content_start = skip_spaces(text, 0);
        let content_end = trim_end_spaces(text, content_start, text.len());
        let mut cell_children = Vec::new();
        push_tokens(&mut cell_children, sub(text, 0, content_start));
        let content = sub(text, content_start, content_end);
        if kind == SyntaxKind::TableDelimiterRow {
            push_tokens(&mut cell_children, content);
        } else {
            push_role(&mut cell_children, SyntaxKind::InlineContent, content);
        }
        push_tokens(&mut cell_children, sub(text, content_end, text.len()));
        children.push(GreenChild::Node(node(SyntaxKind::TableCell, cell_children)));
        position = cell.end;
    }
    push_tokens(&mut children, sub(row, position, row.len()));
    push_tokens(&mut children, eol);
    node(kind, children)
}

impl<S: TextSource + ?Sized> Parser<'_, S> {
    pub(super) fn start_table(&mut self, container: usize, cur: &mut Cursor<'_>) -> Step {
        if !self.dialect.tables || cur.indented || container + 1 != self.stack.len() {
            return Step::No;
        }
        let Some(OpenKind::Paragraph(paragraph)) = self.kind_at(container) else {
            return Step::No;
        };
        let Some(columns) = delimiter_cells(cur.rest_from(cur.next_nonspace)) else {
            return Step::No;
        };
        let Some(header) = paragraph.lines.last() else {
            return Step::No;
        };
        let header_text = slice(self.source, header.start..header.end);
        let header_row = sub(
            &header_text,
            skip_spaces(&header_text, 0),
            header_text.len(),
        );
        if count_row_cells(header_row) != Some(columns) {
            return Step::No;
        }

        // The header row leaves the paragraph; the lines before it (if any)
        // are finished as a paragraph of their own.
        let Some(mut block) = self.stack.pop() else {
            return Step::No;
        };
        let OpenKind::Paragraph(paragraph) = &mut block.kind else {
            self.stack.push(block);
            return Step::No;
        };
        let mut paragraph = std::mem::take(paragraph);
        let Some(header) = paragraph.lines.pop() else {
            return Step::No;
        };
        let table_clean = paragraph.lines.is_empty() && block.clean;
        if !paragraph.lines.is_empty() {
            self.finalize_paragraph(paragraph, block.clean);
        }
        self.add_child(OpenKind::Table);
        let header_text = slice(self.source, header.start..header.eol_end);
        let content_len = header.end - header.start;
        let header_node = row_node(
            SyntaxKind::TableHeaderRow,
            header.lead,
            sub(&header_text, 0, content_len),
            sub(&header_text, content_len, header_text.len()),
        );
        let lead = self.take_lead();
        let delimiter_node = row_node(
            SyntaxKind::TableDelimiterRow,
            lead,
            cur.rest_from(self.mark),
            cur.eol,
        );
        cur.advance_to_end();
        if let Some(tip) = self.stack.last_mut() {
            tip.clean = table_clean;
            tip.children.push(GreenChild::Node(header_node));
            tip.children.push(GreenChild::Node(delimiter_node));
        }
        Step::LineDone
    }

    /// Adds a body row to the open table at the tip.
    pub(super) fn add_table_row(&mut self, cur: &Cursor<'_>) {
        let lead = self.take_lead();
        let row = row_node(
            SyntaxKind::TableBodyRow,
            lead,
            cur.rest_from(self.mark),
            cur.eol,
        );
        if let Some(tip) = self.stack.last_mut() {
            tip.children.push(GreenChild::Node(row));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(row: &str) -> Option<Vec<&str>> {
        parse_row(row).map(|cells| cells.into_iter().map(|c| &row[c]).collect())
    }

    #[test]
    fn rows_split_on_unescaped_pipes() {
        assert_eq!(cells("| a | b |"), Some(vec![" a ", " b "]));
        assert_eq!(cells("a | b"), Some(vec!["a ", " b"]));
        assert_eq!(cells("| a \\| b |  "), Some(vec![" a \\| b "]));
        assert_eq!(cells("| a\\\\| b |"), Some(vec![" a\\\\", " b "]));
        assert_eq!(cells("| a\\\\\\| b |"), Some(vec![" a\\\\\\| b "]));
        assert_eq!(cells("| a\\\\\\\\| b |"), Some(vec![" a\\\\\\\\", " b "]));
        assert_eq!(
            cells("| 路径\\\\| 备注 |"),
            Some(vec![" 路径\\\\", " 备注 "])
        );
        assert_eq!(cells("||"), Some(vec![""]));
        assert_eq!(cells("|"), None);
        assert_eq!(cells("|   "), None);
        assert_eq!(cells("bar"), Some(vec!["bar"]));
        assert_eq!(cells("`a|b`"), Some(vec!["`a", "b`"]));
    }

    #[test]
    fn delimiter_rows() {
        assert_eq!(delimiter_cells("| --- | :-: |"), Some(2));
        assert_eq!(delimiter_cells(":--"), Some(1));
        assert_eq!(delimiter_cells("|---||"), None);
        assert_eq!(delimiter_cells("| -- | x |"), None);
        assert_eq!(delimiter_cells("| : |"), None);
    }
}
