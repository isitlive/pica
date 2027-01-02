//! A sequential cursor-backed reader over a [`Rope`].

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ops::Range;

use super::Rope;
use super::summary::Chunk;
use crate::bias::Bias;
use crate::coords::BufferOffset;
use crate::sum_tree::Cursor;
use crate::text_source::TextSource;

/// The chunk the reader is currently positioned on.
#[derive(Clone, Copy)]
struct Cached<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

impl<'a> Cached<'a> {
    const EMPTY: Self = Self {
        start: 0,
        end: 0,
        text: "",
    };

    #[inline]
    fn from_cursor(cursor: &Cursor<'a, Chunk>) -> Option<Self> {
        let text = cursor.item()?.as_str();
        let start = cursor.start().len_utf8;
        Some(Self {
            start,
            end: start + text.len(),
            text,
        })
    }
}

/// A [`TextSource`] over a [`Rope`] backed by a persistent [`Cursor`]: reading
/// inside the current chunk costs two integer comparisons (no borrow check and
/// no tree descent), advancing into the next or previous chunk costs O(1)
/// amortized cursor stepping, and multi-chunk [`TextSource::slice`] stitches
/// directly from the live cursor without extra descents.
///
/// Created by [`Rope::reader`]. The cursor is per reader, so a reader is not
/// `Sync`; make one per thread.
pub struct RopeReader<'a> {
    rope: &'a Rope,
    last: Cell<Cached<'a>>,
    cursor: RefCell<Option<Cursor<'a, Chunk>>>,
}

impl<'a> RopeReader<'a> {
    pub(super) fn new(rope: &'a Rope) -> Self {
        Self {
            rope,
            last: Cell::new(Cached::EMPTY),
            cursor: RefCell::new(None),
        }
    }

    /// Like `Rope::is_char_boundary`, reusing the cursor when validating
    /// sequential replacements. `locate` uses `str::get` and returns an empty
    /// slice for byte offsets inside a code point.
    pub(crate) fn is_char_boundary(&self, offset: BufferOffset) -> bool {
        offset == self.rope.end() || !self.locate(offset).is_empty()
    }

    /// Positions the cursor and cached chunk on the chunk containing `offset`,
    /// returning `None` when `offset` is at or past the end of the rope.
    #[inline]
    fn locate_chunk(&self, offset: BufferOffset) -> Option<Cached<'a>> {
        let at = offset.get();
        let cached = self.last.get();
        if at >= cached.start && at < cached.end {
            return Some(cached);
        }
        if at >= self.rope.len() {
            return None;
        }
        self.locate_chunk_slow(offset, cached)
    }

    #[cold]
    fn locate_chunk_slow(&self, offset: BufferOffset, cached: Cached<'a>) -> Option<Cached<'a>> {
        let at = offset.get();
        let mut guard = self.cursor.borrow_mut();
        let cursor = match guard.as_mut() {
            Some(cursor) => {
                // O(1) sequential forward step into the next chunk.
                if cached.end > 0 && at >= cached.end {
                    cursor.next();
                    if let Some(next) = Cached::from_cursor(cursor)
                        && at >= next.start
                        && at < next.end
                    {
                        self.last.set(next);
                        return Some(next);
                    }
                } else if cached.start > 0 && at < cached.start {
                    // O(1) single-chunk step back (e.g. paragraph finalization).
                    if cursor.prev()
                        && let Some(prev) = Cached::from_cursor(cursor)
                        && at >= prev.start
                        && at < prev.end
                    {
                        self.last.set(prev);
                        return Some(prev);
                    }
                }
                cursor.seek(&offset, Bias::Right);
                cursor
            }
            None => guard.insert(self.rope.tree.cursor_at(&offset, Bias::Right)),
        };
        let found = Cached::from_cursor(cursor);
        self.last.set(found.unwrap_or(Cached::EMPTY));
        found
    }

    /// The text from `offset` to the end of its chunk; empty at or past EOF or
    /// on a non-character boundary.
    #[inline]
    fn locate(&self, offset: BufferOffset) -> &'a str {
        let Some(cached) = self.locate_chunk(offset) else {
            return "";
        };
        cached
            .text
            .get(offset.get() - cached.start..)
            .unwrap_or_default()
    }
}

impl TextSource for RopeReader<'_> {
    fn find_literal(&self, needle: &str) -> Option<BufferOffset> {
        self.rope.find_literal(needle)
    }

    fn len(&self) -> usize {
        self.rope.len()
    }

    fn chunk_at(&self, offset: BufferOffset) -> &str {
        self.locate(offset)
    }

    fn slice(&self, range: Range<BufferOffset>) -> Cow<'_, str> {
        let rope_len = self.rope.len();
        let start_raw = range.start.get().min(rope_len);
        let end_raw = range.end.get().min(rope_len).max(start_raw);
        if start_raw == end_raw {
            return Cow::Borrowed("");
        }
        // Fastest path: slice lies completely inside the current chunk.
        let cached = self.last.get();
        if start_raw >= cached.start && end_raw <= cached.end {
            let lo = start_raw - cached.start;
            let hi = end_raw - cached.start;
            if let Some(inside) = cached.text.get(lo..hi) {
                return Cow::Borrowed(inside);
            }
            let lo = cached.text.floor_char_boundary(lo);
            let hi = cached.text.floor_char_boundary(hi).max(lo);
            return Cow::Borrowed(&cached.text[lo..hi]);
        }

        let Some(first) = self.locate_chunk(BufferOffset::new(start_raw)) else {
            return Cow::Borrowed("");
        };
        if end_raw <= first.end {
            let lo = start_raw - first.start;
            let hi = end_raw - first.start;
            if let Some(inside) = first.text.get(lo..hi) {
                return Cow::Borrowed(inside);
            }
            let lo = first.text.floor_char_boundary(lo);
            let hi = first.text.floor_char_boundary(hi).max(lo);
            return Cow::Borrowed(&first.text[lo..hi]);
        }

        // Multi-chunk path: advance the already-positioned cursor sequentially,
        // keeping `self.last` synchronized with the cursor's current chunk.
        let lo = first.text.floor_char_boundary(start_raw - first.start);
        let mut out = String::with_capacity(end_raw.saturating_sub(first.start + lo));
        out.push_str(&first.text[lo..]);

        let mut guard = self.cursor.borrow_mut();
        let cursor = guard.get_or_insert_with(|| {
            self.rope
                .tree
                .cursor_at(&BufferOffset::new(first.start), Bias::Right)
        });
        loop {
            cursor.next();
            let Some(next) = Cached::from_cursor(cursor) else {
                self.last.set(Cached::EMPTY);
                break;
            };
            self.last.set(next);
            if next.start >= end_raw {
                break;
            }
            if end_raw <= next.end {
                let hi = next.text.floor_char_boundary(end_raw - next.start);
                out.push_str(&next.text[..hi]);
                break;
            }
            out.push_str(next.text);
        }
        Cow::Owned(out)
    }
}
