//! From styled spans to runs: removing folds and merging neighbours.

use std::ops::Range;

use pica_buffer::BufferOffset;

use super::types::Run;
use super::walk::Span;

/// Turns the `spans` of a leaf into runs.
///
/// Every fold is cut out, the last visible line ending (when the visible text
/// ends with one) is dropped, and neighbouring pieces with equal style and
/// link that touch in the buffer are merged, except line endings, which stay
/// runs of their own. `folds` must be sorted and non-overlapping.
pub(super) fn into_runs(spans: &[Span], folds: &[Range<BufferOffset>]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::with_capacity(spans.len());
    let mut previous: Option<&Span> = None;
    let mut fold = 0;
    for span in spans {
        let mut start = span.range.start;
        loop {
            while folds.get(fold).is_some_and(|f| f.end <= start) {
                fold += 1;
            }
            let piece_range = match folds.get(fold) {
                Some(f) if f.start < span.range.end => {
                    let emitted = if f.start > start {
                        Some(start..f.start)
                    } else {
                        None
                    };
                    start = f.end;
                    if let Some(range) = emitted {
                        push_piece(&mut runs, &mut previous, range, span);
                    }
                    if start >= span.range.end {
                        break;
                    }
                    continue;
                }
                _ => start..span.range.end,
            };
            push_piece(&mut runs, &mut previous, piece_range, span);
            break;
        }
    }
    if previous.is_some_and(|span| span.line_ending) {
        runs.pop();
    }
    runs
}

#[inline]
fn push_piece<'a>(
    runs: &mut Vec<Run>,
    previous: &mut Option<&'a Span>,
    range: Range<BufferOffset>,
    span: &'a Span,
) {
    if let (Some(run), Some(before)) = (runs.last_mut(), *previous)
        && run.range.end == range.start
        && !before.line_ending
        && !span.line_ending
        && before.footnote_node_start == span.footnote_node_start
        && run.style == span.style
        && run.class == span.class
        && run.link.as_ref() == span.link.as_deref()
    {
        run.range.end = range.end;
    } else {
        runs.push(Run {
            range,
            style: span.style,
            class: span.class,
            link: span.link.as_deref().cloned(),
        });
    }
    *previous = Some(span);
}
