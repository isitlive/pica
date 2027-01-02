//! Escaping of text typed into a table cell.

/// Escapes `text` for storage in a pipe-table cell.
///
/// * `|` becomes `\|`, unless preceded by an odd number of consecutive
///   backslashes (matching the block parser's escaped-pipe rule);
/// * line breaks (`\r\n`, `\n`, `\r`) become `<br>`, after a space when the
///   text before ends with an odd number of backslashes (otherwise `\<`
///   would be an escape);
/// * leading and trailing whitespace is trimmed.
#[must_use]
pub fn escape_cell_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                push_break(&mut out, 0);
            }
            '\n' => push_break(&mut out, 0),
            '|' => {
                let backslashes = out.bytes().rev().take_while(|&b| b == b'\\').count();
                if backslashes % 2 == 0 {
                    out.push('\\');
                }
                out.push('|');
            }
            other => out.push(other),
        }
    }
    out
}

/// Escapes an insertion without trimming it. `previous` is the source character
/// immediately before the insertion, so a pipe after `\\` stays already escaped
/// and a line break cannot turn that backslash into an HTML escape.
#[must_use]
pub fn escape_cell_insert(text: &str, previous: Option<char>) -> String {
    let mut out = String::with_capacity(text.len());
    let initial_backslashes = usize::from(previous == Some('\\'));
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                push_break(&mut out, initial_backslashes);
            }
            '\n' => push_break(&mut out, initial_backslashes),
            '|' => {
                let own = out.bytes().rev().take_while(|&b| b == b'\\').count();
                let backslashes = if own == out.len() {
                    own + initial_backslashes
                } else {
                    own
                };
                if backslashes % 2 == 0 {
                    out.push('\\');
                }
                out.push('|');
            }
            other => out.push(other),
        }
    }
    out
}

/// Appends `<br>`, separated by a space from an unpaired backslash.
fn push_break(out: &mut String, initial_backslashes: usize) {
    let own = out.chars().rev().take_while(|&c| c == '\\').count();
    let backslashes = if own == out.chars().count() {
        initial_backslashes + own
    } else {
        own
    };
    if backslashes % 2 == 1 {
        out.push(' ');
    }
    out.push_str("<br>");
}

/// The two bytes of an escaped pipe (`\|`) inside a table cell when `offset`
/// falls between them, else `None`.
///
/// The backslash is what keeps the pipe cell content; an edit boundary
/// between the two bytes would separate them, and the pipe left behind
/// would split the cell (or, in the header row, end the table). Read from
/// the CST: a pipe token inside a `TableCell` is always an escaped one, and
/// the backslash token right before it is its escape.
pub(crate) fn escaped_pipe_around(
    syntax: &pica_markdown::SyntaxTree,
    offset: pica_buffer::BufferOffset,
) -> Option<std::ops::Range<pica_buffer::BufferOffset>> {
    use pica_markdown::{SyntaxKind, TokenKind};
    let start = pica_buffer::BufferOffset::new(offset.get().checked_sub(1)?);
    let top_kind = syntax
        .top_level_index_at(offset)
        .and_then(|idx| syntax.top_level_kind(idx))?;
    if !crate::syntax_query::can_contain_table(top_kind) {
        return None;
    }
    let block = syntax.top_level_block_at(offset)?;
    let pipe = block.token_at_offset(offset)?;
    let backslash = block.token_at_offset(start)?;
    let in_cell = pipe
        .parent()
        .ancestors()
        .any(|node| node.kind() == SyntaxKind::TableCell);
    (pipe.kind() == TokenKind::Pipe
        && pipe.range().start == offset
        && backslash.kind() == TokenKind::Backslash
        && backslash.range() == (start..offset)
        && in_cell)
        .then(|| start..pipe.range().end)
}

/// Fast-path wrapper around [`escaped_pipe_around`] that checks the two bytes
/// around `offset` in `text` before touching the CST.
pub(crate) fn escaped_pipe_around_in_text(
    text: &pica_buffer::Rope,
    syntax: &pica_markdown::SyntaxTree,
    offset: pica_buffer::BufferOffset,
) -> Option<std::ops::Range<pica_buffer::BufferOffset>> {
    use pica_buffer::{BufferOffset, TextSource};
    let pos = offset.get();
    if pos == 0 || pos >= text.len() {
        return None;
    }
    let prev = BufferOffset::new(pos - 1);
    let next = BufferOffset::new(pos + 1);
    if !text.is_char_boundary(prev) || !text.is_char_boundary(next) {
        return None;
    }
    if text.slice(prev..next) != "\\|" {
        return None;
    }
    escaped_pipe_around(syntax, offset)
}
