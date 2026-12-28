//! Find and replace over raw buffer text (docs §10.1).
//!
//! This searches the text exactly as stored; it never parses Markdown. The
//! search runs row by row, so the document is never copied into one `String`
//! and a match never spans a line break in this version.
//!
//! Long documents are searched off the UI thread: [`FindState::begin_query`]
//! hands out a [`FindJob`] that scans an immutable [`Rope`] snapshot, and
//! [`FindState::publish`] installs its result for the revision it ran on.

use pica_buffer::{
    BufferOffset, BulkEdit, BulkEditBuilder, EditError, Revision, Rope, TextEdit, TextSource,
    Transaction,
};
use regex::{CaptureLocations, Regex};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

/// Options that shape how a query is matched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FindOptions {
    /// Match letter case exactly.
    pub case_sensitive: bool,
    /// Match only whole words.
    pub whole_word: bool,
    /// Treat the query as a regular expression instead of literal text.
    pub regex: bool,
}

/// Why a query could not be compiled.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FindError {
    /// The regular expression is invalid.
    #[error("invalid search pattern: {0}")]
    InvalidPattern(String),
}

/// A query and its matches in one text revision.
#[derive(Clone, Debug, Default)]
pub struct FindState {
    query: String,
    options: FindOptions,
    pattern: Option<Regex>,
    hits: FindHighlights,
    searched: Option<Revision>,
}

/// Cheap immutable snapshot of the matches and active index for a frame.
/// Clones share the ordered ranges, including across selection changes.
#[derive(Clone, Debug, Default)]
pub struct FindHighlights {
    ranges: Option<Arc<Index>>,
    active: Option<(usize, Range<BufferOffset>)>,
}

impl FindHighlights {
    /// Creates a presentation-only highlight for a workspace search result.
    /// It does not create a replaceable query in the pane.
    #[must_use]
    pub fn single(range: Range<BufferOffset>) -> Self {
        if range.is_empty() {
            return Self::default();
        }
        Self {
            ranges: Some(Arc::new(Index::new(vec![range.clone()]))),
            active: Some((0, range)),
        }
    }

    fn index(&self) -> &Index {
        static EMPTY: Index = Index::EMPTY;
        self.ranges.as_deref().unwrap_or(&EMPTY)
    }

    /// The currently selected match, if this snapshot has one.
    #[must_use]
    pub fn active_range(&self) -> Option<&Range<BufferOffset>> {
        self.active.as_ref().map(|(_, hit)| hit)
    }

    /// Paint only the visible matches. Touching ranges with identical emphasis
    /// form one highlight, even for a regex matching every character.
    pub fn paint_ranges(
        &self,
        span: &Range<BufferOffset>,
    ) -> impl Iterator<Item = (Range<BufferOffset>, bool)> {
        let index = self.index();
        let start = index.through(span.start);
        let count = if span.is_empty() {
            0
        } else {
            index.starts_before(span.end).saturating_sub(start)
        };
        let active = self.active.as_ref().map(|(i, _)| *i);
        let mut hits = index.from(start).take(count).enumerate().peekable();
        std::iter::from_fn(move || {
            let (i, mut range) = hits.next()?;
            let selected = Some(start + i) == active;
            if !selected {
                while let Some((_, next)) =
                    hits.next_if(|(i, next)| Some(start + i) != active && next.start == range.end)
                {
                    range.end = next.end;
                }
            }
            Some((range, selected))
        })
    }

    /// Returns only nonempty matches intersecting `span`, in order, along
    /// with whether each one is active. Borrowing individual ranges expands
    /// dense hits once. Use [Self::paint_ranges] to render without that copy.
    pub fn overlapping(
        &self,
        span: &Range<BufferOffset>,
    ) -> impl Iterator<Item = (&Range<BufferOffset>, bool)> {
        let ranges = self.index().slice();
        let start = ranges.partition_point(|m| m.end <= span.start);
        let end = span.end;
        let nonempty = !span.is_empty();
        ranges[start..]
            .iter()
            .take_while(move |m| nonempty && m.start < end)
            .enumerate()
            .map(move |(i, m)| {
                (
                    m,
                    self.active.as_ref().is_some_and(|(n, _)| *n == start + i),
                )
            })
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Compiles `query` according to `options`.
///
/// Plain queries are escaped and get a `\b` boundary only on a side that
/// starts or ends with a word character, since `\b` can never match next to
/// punctuation. Regex queries are wrapped in a group with `\b` on both sides
/// when `whole_word` is set.
fn compile(query: &str, options: FindOptions) -> Result<Regex, FindError> {
    let mut source = String::from(if options.case_sensitive { "" } else { "(?i)" });
    if options.regex {
        if options.whole_word {
            source.push_str(r"\b(?:");
            source.push_str(query);
            source.push_str(r")\b");
        } else {
            source.push_str(query);
        }
    } else {
        if options.whole_word && query.chars().next().is_some_and(is_word_char) {
            source.push_str(r"\b");
        }
        source.push_str(&regex::escape(query));
        if options.whole_word && query.chars().next_back().is_some_and(is_word_char) {
            source.push_str(r"\b");
        }
    }
    Regex::new(&source).map_err(|error| FindError::InvalidPattern(error.to_string()))
}

/// A compiled query that scans a text snapshot, safe to run on any thread.
#[derive(Clone, Debug)]
pub struct FindJob {
    pattern: Option<Regex>,
}

/// A nonempty match in a single logical line, borrowing the text already scanned.
pub struct LineMatch<'a> {
    /// Zero-based row.
    pub row: u32,
    line_start: BufferOffset,
    line: &'a str,
    matched: Range<usize>,
}

impl LineMatch<'_> {
    /// The entire row without its LF or CRLF terminator.
    #[must_use]
    pub fn line(&self) -> &str {
        self.line
    }

    /// UTF-8 byte range relative to the row.
    #[must_use]
    pub fn local_range(&self) -> Range<usize> {
        self.matched.clone()
    }

    /// Absolute UTF-8 byte range in the document.
    #[must_use]
    pub fn range(&self) -> Range<BufferOffset> {
        self.line_start + self.matched.start..self.line_start + self.matched.end
    }
}

impl FindJob {
    /// Returns the matches in `text` in document order, skipping empty ones,
    /// or `None` when `cancelled` turned true before the scan finished (it is
    /// checked between chunks, rows and matches).
    #[must_use]
    pub fn scan(
        &self,
        text: &Rope,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<Range<BufferOffset>>> {
        let mut matches = Vec::new();
        self.visit_matches(text, cancelled, |range| {
            matches.push(range);
            true
        })
        .then_some(matches)
    }

    /// Visits nonempty matches in order. Returns `false` when `cancelled`
    /// is set or `visit` stops early, without materializing other matches.
    pub fn visit_matches(
        &self,
        text: &Rope,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(Range<BufferOffset>) -> bool,
    ) -> bool {
        // Do not even seek the first rope chunk for a superseded request.
        !cancelled() && self.visit_line_matches(text.chunks(), cancelled, |hit| visit(hit.range()))
    }

    /// Searches a stream of UTF-8 chunks in order. Complete rows are borrowed.
    /// A row crossing a chunk boundary uses a single reusable scratch buffer.
    /// Returns false if cancelled or if the visitor stops early.
    pub fn visit_line_matches<'a>(
        &self,
        chunks: impl IntoIterator<Item = &'a str>,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(LineMatch<'_>) -> bool,
    ) -> bool {
        let Some(pattern) = &self.pattern else {
            return !cancelled();
        };
        let mut line_start = BufferOffset::ZERO;
        let mut row = 0u32;
        let mut scan = |raw: &str, terminated: bool| {
            if cancelled() {
                return false;
            }
            let line = if terminated {
                raw.strip_suffix('\r').unwrap_or(raw)
            } else {
                raw
            };
            for found in pattern.find_iter(line) {
                if cancelled()
                    || (!found.is_empty()
                        && !visit(LineMatch {
                            row,
                            line_start,
                            line,
                            matched: found.range(),
                        }))
                {
                    return false;
                }
            }
            line_start += raw.len() + usize::from(terminated);
            row = row.saturating_add(1);
            true
        };

        let mut partial = String::new();
        let mut chunks = chunks.into_iter().peekable();
        while let Some(mut chunk) = chunks.next() {
            if cancelled() {
                return false;
            }
            while let Some((fragment, rest)) = chunk.split_once('\n') {
                let raw = if partial.is_empty() {
                    fragment
                } else {
                    partial.push_str(fragment);
                    partial.as_str()
                };
                if !scan(raw, true) {
                    return false;
                }
                partial.clear();
                chunk = rest;
            }
            if partial.is_empty() && chunks.peek().is_none() {
                return scan(chunk, false) && !cancelled();
            }
            partial.push_str(chunk);
        }
        (partial.is_empty() || scan(&partial, false)) && !cancelled()
    }
}

impl FindState {
    /// Creates a state with no query.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the query and options and discards all matches; call
    /// [`FindState::search`] afterwards. An empty query just clears the state.
    /// On error the previous query and matches are kept.
    ///
    /// # Errors
    ///
    /// Returns [`FindError::InvalidPattern`] when a regex query does not
    /// compile.
    pub fn set_query(&mut self, query: &str, options: FindOptions) -> Result<(), FindError> {
        let pattern = if query.is_empty() {
            None
        } else {
            Some(compile(query, options)?)
        };
        self.query = query.to_owned();
        self.options = options;
        self.pattern = pattern;
        self.hits = FindHighlights::default();
        self.searched = None;
        Ok(())
    }

    /// Returns the query.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Returns the options.
    #[must_use]
    pub fn options(&self) -> FindOptions {
        self.options
    }

    /// Compiles `query` and makes it current without touching the matches,
    /// so the previous ones stay visible while the returned job scans a
    /// snapshot. The matches no longer count as searched for any revision
    /// until [`FindState::publish`] installs the new ones. An empty query
    /// clears the state and yields a job that finds nothing. On error the
    /// previous query and matches are kept.
    ///
    /// # Errors
    ///
    /// Returns [`FindError::InvalidPattern`] when a regex query does not
    /// compile.
    pub fn begin_query(&mut self, query: &str, options: FindOptions) -> Result<FindJob, FindError> {
        let pattern = if query.is_empty() {
            None
        } else {
            Some(compile(query, options)?)
        };
        self.query = query.to_owned();
        self.options = options;
        self.pattern.clone_from(&pattern);
        self.searched = None;
        if pattern.is_none() {
            self.hits = FindHighlights::default();
        }
        Ok(FindJob { pattern })
    }

    /// Returns a job scanning for the current query, for a snapshot of a
    /// document that changed since the last search.
    #[must_use]
    pub fn job(&self) -> FindJob {
        FindJob {
            pattern: self.pattern.clone(),
        }
    }

    /// Installs the `matches` a [`FindJob`] found in the text at `revision`
    /// and clears the active match.
    pub fn publish(&mut self, matches: Vec<Range<BufferOffset>>, revision: Revision) {
        self.hits = FindHighlights {
            ranges: (!matches.is_empty()).then(|| Arc::new(Index::new(matches))),
            active: None,
        };
        self.searched = Some(revision);
    }

    /// Recomputes all matches against `text`, which is at `revision`, and
    /// clears the active match. Empty matches are skipped.
    pub fn search(&mut self, text: &Rope, revision: Revision) {
        self.search_cancellable(text, revision, || false);
    }

    /// Build a compact index directly from the scan. Cancellation leaves the
    /// previous index intact and never publishes a partial match count.
    pub fn search_cancellable(
        &mut self,
        text: &Rope,
        revision: Revision,
        cancelled: impl Fn() -> bool,
    ) -> bool {
        let bytes = text.len();
        let mut index = Index::EMPTY;
        if !self.job().visit_matches(text, cancelled, |range| {
            index.push(range, bytes);
            true
        }) {
            return false;
        }
        self.hits = FindHighlights {
            ranges: (index.len() > 0).then(|| Arc::new(index)),
            active: None,
        };
        self.searched = Some(revision);
        true
    }

    /// Returns the revision [`FindState::search`] last ran against, so a
    /// caller can tell whether the matches are stale.
    #[must_use]
    pub fn searched_revision(&self) -> Option<Revision> {
        self.searched
    }

    /// Returns the matches as a contiguous slice. For dense results this
    /// materializes the full list once. Use [Self::match_count] or
    /// [Self::match_at] to inspect the compact index directly.
    #[must_use]
    pub fn matches(&self) -> &[Range<BufferOffset>] {
        self.hits.index().slice()
    }

    /// Number of nonempty matches in this revision.
    #[must_use]
    pub fn match_count(&self) -> usize {
        self.hits.index().len()
    }

    /// The zero-based match in document order.
    #[must_use]
    pub fn match_at(&self, index: usize) -> Option<Range<BufferOffset>> {
        self.hits.index().get(index)
    }

    /// A snapshot for rendering only when the current query has completed for `revision`.
    #[must_use]
    pub fn highlights(&self, revision: Revision) -> FindHighlights {
        if self.searched == Some(revision) {
            self.hits.clone()
        } else {
            FindHighlights::default()
        }
    }

    /// Returns the index of the active match.
    #[must_use]
    pub fn active(&self) -> Option<usize> {
        self.hits.active.as_ref().map(|(i, _)| *i)
    }

    /// Activates the first match starting at or after `from`, wrapping to the
    /// first match of the document, and returns its range.
    pub fn select_next(&mut self, from: BufferOffset) -> Option<Range<BufferOffset>> {
        let after = self.hits.index().starts_before(from);
        let index = if after < self.match_count() { after } else { 0 };
        self.activate(index)
    }

    /// Activates the last match ending at or before `from`, wrapping to the
    /// last match of the document, and returns its range.
    pub fn select_previous(&mut self, from: BufferOffset) -> Option<Range<BufferOffset>> {
        let before = self.hits.index().through(from);
        let index = before
            .checked_sub(1)
            .or_else(|| self.match_count().checked_sub(1))?;
        self.activate(index)
    }

    /// Marks a hit active only when the editor selection exactly covers it.
    /// Moving the caret away therefore disarms a pending single replacement.
    pub fn sync_selection(&mut self, range: &Range<BufferOffset>) {
        let index = self.hits.index().starts_before(range.start);
        self.hits.active = (!range.is_empty() && self.match_at(index).as_ref() == Some(range))
            .then(|| (index, range.clone()));
    }

    fn activate(&mut self, index: usize) -> Option<Range<BufferOffset>> {
        let range = self.match_at(index)?;
        self.hits.active = Some((index, range.clone()));
        Some(range)
    }
}

// ── index.rs ─────────────────────────────────────────────────────────────────
// Sparse queries keep ordinary ranges. When those ranges would take more
// space than two bitmaps, mark the first and last byte of each nonempty
// match. Regex iteration is ordered and non-overlapping, so the two bitmaps
// have exactly the same ordering even across UTF-8 and word boundaries.

type Hit = Range<BufferOffset>;
const WORD: usize = u64::BITS as usize;

#[derive(Debug)]
struct Word {
    before: usize,
    bits: u64,
}

#[derive(Debug, Default)]
struct Positions {
    words: Vec<Word>,
    len: usize,
}

impl Positions {
    fn push(&mut self, byte: usize) {
        let i = byte / WORD;
        while self.words.len() <= i {
            self.words.push(Word {
                before: self.len,
                bits: 0,
            });
        }
        self.words[i].bits |= 1 << (byte % WORD);
        self.len += 1;
    }

    /// Count the marks strictly before this byte.
    fn before(&self, byte: usize) -> usize {
        let Some(word) = self.words.get(byte / WORD) else {
            return self.len;
        };
        let mask = (1 << (byte % WORD)) - 1;
        word.before + (word.bits & mask).count_ones() as usize
    }

    /// Seek once to the word containing the given ordinal and scan set bits.
    fn from(&self, ordinal: usize) -> impl Iterator<Item = usize> + '_ {
        let first = self
            .words
            .partition_point(|w| w.before <= ordinal)
            .saturating_sub(1);
        let skip = self.words.get(first).map_or(0, |w| ordinal - w.before);
        self.words[first..]
            .iter()
            .enumerate()
            .flat_map(move |(i, word)| {
                let mut bits = word.bits;
                std::iter::from_fn(move || {
                    if bits == 0 {
                        return None;
                    }
                    let bit = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    Some((first + i) * WORD + bit)
                })
            })
            .skip(skip)
    }
}

#[derive(Debug, Default)]
struct Dense {
    starts: Positions,
    last_bytes: Positions,
    // Only the legacy API explicitly requesting a contiguous slice needs this.
    flat: OnceLock<Vec<Hit>>,
}

impl Dense {
    fn push(&mut self, hit: Hit) {
        self.starts.push(hit.start.get());
        self.last_bytes.push(hit.end.get() - 1);
    }

    fn from(&self, index: usize) -> impl Iterator<Item = Hit> + '_ {
        self.starts
            .from(index)
            .zip(self.last_bytes.from(index))
            .map(|(start, last)| BufferOffset::new(start)..BufferOffset::new(last + 1))
    }
}

#[derive(Debug)]
struct Index {
    sparse: Vec<Hit>,
    dense: Option<Box<Dense>>,
}

impl Index {
    const EMPTY: Self = Self::new(Vec::new());

    const fn new(sparse: Vec<Hit>) -> Self {
        Self {
            sparse,
            dense: None,
        }
    }

    /// The scan is the sole producer. The threshold bounds conversion work
    /// on small notes and prevents allocating bitmaps for sparse matches.
    fn push(&mut self, hit: Hit, bytes: usize) {
        if let Some(dense) = &mut self.dense {
            dense.push(hit);
            return;
        }
        let words = bytes.div_ceil(WORD);
        let crossover = (words * 2 * size_of::<Word>() / size_of::<Hit>()).max(4096);
        if self.sparse.len() < crossover {
            self.sparse.push(hit);
            return;
        }
        let mut dense = Box::<Dense>::default();
        dense.starts.words.reserve_exact(words);
        dense.last_bytes.words.reserve_exact(words);
        for previous in std::mem::take(&mut self.sparse) {
            dense.push(previous);
        }
        dense.push(hit);
        self.dense = Some(dense);
    }

    fn len(&self) -> usize {
        self.dense
            .as_ref()
            .map_or(self.sparse.len(), |d| d.starts.len)
    }

    fn get(&self, index: usize) -> Option<Hit> {
        if index >= self.len() {
            return None;
        }
        if let Some(d) = &self.dense {
            d.from(index).next()
        } else {
            self.sparse.get(index).cloned()
        }
    }

    fn starts_before(&self, at: BufferOffset) -> usize {
        match &self.dense {
            Some(d) => d.starts.before(at.get()),
            None => self.sparse.partition_point(|m| m.start < at),
        }
    }

    fn through(&self, at: BufferOffset) -> usize {
        match &self.dense {
            Some(d) => d.last_bytes.before(at.get()),
            None => self.sparse.partition_point(|m| m.end <= at),
        }
    }

    fn from(&self, index: usize) -> impl Iterator<Item = Hit> + '_ {
        self.sparse
            .get(index..)
            .unwrap_or_default()
            .iter()
            .cloned()
            .chain(self.dense.iter().flat_map(move |d| d.from(index)))
    }

    fn slice(&self) -> &[Hit] {
        match &self.dense {
            None => &self.sparse,
            Some(d) => d.flat.get_or_init(|| d.from(0).collect()),
        }
    }
}

// ── replace.rs ─────────────────────────────────────────────────────────────────
// Streaming, row-validated replacements with an optional output budget.

/// Which nonempty matches to replace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceScope {
    /// Only the currently selected match.
    Active,
    /// Every match in document order.
    All,
}

/// The whole operation failed before anything could be committed.
#[derive(Debug, thiserror::Error)]
pub enum ReplaceError {
    /// The caller cancelled before the batch could be published.
    #[error("replacement cancelled")]
    Cancelled,
    /// The expanded replacements exceed the caller's output budget.
    #[error("replacement output too large")]
    TooLarge,
    /// The edits no longer form a valid batch.
    #[error(transparent)]
    Invalid(#[from] EditError),
}

impl FindState {
    /// Replaces only the active match, following [`Self::replace_all`].
    #[must_use]
    pub fn replace_active(&self, text: &Rope, replacement: &str) -> Option<Transaction> {
        self.transaction(text, replacement, ReplaceScope::Active)
    }

    /// Returns one edit per changed match as one undoable transaction.
    /// For dense batches prefer [`Self::replace_batch`].
    ///
    /// Regex replacements expand captures like [`regex::Captures::expand`].
    /// Literal replacements are verbatim. Each match is revalidated against
    /// its full row to preserve anchors, word boundaries and stale-range safety.
    #[must_use]
    pub fn replace_all(&self, text: &Rope, replacement: &str) -> Option<Transaction> {
        self.transaction(text, replacement, ReplaceScope::All)
    }

    fn transaction(
        &self,
        text: &Rope,
        replacement: &str,
        scope: ReplaceScope,
    ) -> Option<Transaction> {
        let mut edits = Vec::new();
        self.visit(
            text,
            replacement,
            scope,
            usize::MAX,
            || false,
            |range, value| {
                edits.push(TextEdit::replace(range, value));
                Ok(())
            },
        )
        .ok()?;
        (!edits.is_empty()).then(|| Transaction::new(edits))
    }

    /// Prepares a single compact replacement for [`crate::DocumentSession::commit_bulk`].
    /// Preserves exact logical positions even across adjacent matches.
    /// Returns `None` if no match changes the current text.
    ///
    /// # Errors
    ///
    /// Returns [`ReplaceError::TooLarge`] if the total replacement bytes would
    /// exceed `limit`, or [`ReplaceError::Invalid`] for inconsistent coordinates.
    /// No partial batch is returned.
    pub fn replace_batch(
        &self,
        text: &Rope,
        replacement: &str,
        scope: ReplaceScope,
        limit: usize,
    ) -> Result<Option<BulkEdit>, ReplaceError> {
        self.replace_batch_cancellable(text, replacement, scope, limit, || false)
    }

    /// Like [`Self::replace_batch`] with cancellation for worker threads.
    ///
    /// # Errors
    ///
    /// Also returns [`ReplaceError::Cancelled`] when the job is obsolete.
    pub fn replace_batch_cancellable(
        &self,
        text: &Rope,
        replacement: &str,
        scope: ReplaceScope,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<BulkEdit>, ReplaceError> {
        let mut batch = BulkEditBuilder::new(text);
        self.visit(
            text,
            replacement,
            scope,
            limit,
            &cancelled,
            |range, value| batch.push(range, value),
        )?;
        if cancelled() {
            return Err(ReplaceError::Cancelled);
        }
        Ok(batch.finish()?)
    }

    fn visit(
        &self,
        text: &Rope,
        replacement: &str,
        scope: ReplaceScope,
        mut remaining: usize,
        cancelled: impl Fn() -> bool,
        mut write: impl FnMut(Range<BufferOffset>, &str) -> Result<(), EditError>,
    ) -> Result<(), ReplaceError> {
        if cancelled() {
            return Err(ReplaceError::Cancelled);
        }
        let Some(pattern) = &self.pattern else {
            return Ok(());
        };
        let mut expansion = (self.options.regex && replacement.contains('$'))
            .then(|| Expansion::new(pattern, replacement));
        let mut row: Option<(Range<BufferOffset>, Cow<'_, str>)> = None;
        let mut replace = |range: Range<BufferOffset>| {
            if !row
                .as_ref()
                .is_some_and(|(line, _)| line.start <= range.start && range.end <= line.end)
            {
                row = row_containing(text, &range);
            }
            let Some((line, content)) = &row else {
                return Ok(());
            };
            if range.start < line.start || range.end > line.end {
                return Ok(());
            }
            let local = range.start.bytes_since(line.start);
            let found = match &mut expansion {
                Some(exp) => pattern.captures_read_at(&mut exp.locations, content, local),
                None => pattern.find_at(content, local),
            };
            if !found.is_some_and(|m| m.start() == local && line.start + m.end() == range.end) {
                return Ok(());
            }
            let value = match &mut expansion {
                Some(exp) => exp.expand(content, remaining)?,
                None => replacement,
            };
            remaining = remaining
                .checked_sub(value.len())
                .ok_or(ReplaceError::TooLarge)?;
            // Identical replacements must not dirty the document, push undo
            // entries or collapse a peer's selection inside an unchanged hit.
            if content.get(local..range.end.bytes_since(line.start)) != Some(value) {
                write(range, value)?;
            }
            Ok::<_, ReplaceError>(())
        };
        match scope {
            ReplaceScope::Active => {
                if let Some(range) = self.hits.active_range() {
                    replace(range.clone())?;
                }
            }
            ReplaceScope::All => {
                for (i, range) in self.hits.index().from(0).enumerate() {
                    if i.is_multiple_of(256) && cancelled() {
                        return Err(ReplaceError::Cancelled);
                    }
                    replace(range)?;
                }
            }
        }
        Ok(())
    }
}

// Compile the same replacement language used by regex once per batch.
// Interleaved groups are (literal byte offset, capture index). Reusing
// locations and output avoids per-hit allocations. Check sizes before
// copying so even one reference to a very long row stays bounded.
struct Expansion {
    literals: String,
    groups: Vec<(usize, usize)>,
    locations: CaptureLocations,
    output: String,
}

impl Expansion {
    fn new(pattern: &Regex, replacement: &str) -> Self {
        let mut literals = String::new();
        let mut groups = Vec::new();
        regex_automata::util::interpolate::string(
            replacement,
            |group, dst| {
                if group < pattern.captures_len() {
                    groups.push((dst.len(), group));
                }
            },
            |name| pattern.capture_names().position(|n| n == Some(name)),
            &mut literals,
        );
        Self {
            literals,
            groups,
            locations: pattern.capture_locations(),
            output: String::new(),
        }
    }

    fn expand(&mut self, content: &str, remaining: usize) -> Result<&str, ReplaceError> {
        let mut room = remaining
            .checked_sub(self.literals.len())
            .ok_or(ReplaceError::TooLarge)?;
        self.output.clear();
        let mut start = 0;
        for &(end, group) in &self.groups {
            self.output.push_str(&self.literals[start..end]);
            start = end;
            if let Some((a, b)) = self.locations.get(group) {
                room = room.checked_sub(b - a).ok_or(ReplaceError::TooLarge)?;
                self.output.push_str(&content[a..b]);
            }
        }
        self.output.push_str(&self.literals[start..]);
        Ok(&self.output)
    }
}

/// Returns the row containing the start of `range` and its text, or `None`
/// when `range` is not a valid range of `text`.
fn row_containing<'t>(
    text: &'t Rope,
    range: &Range<BufferOffset>,
) -> Option<(Range<BufferOffset>, Cow<'t, str>)> {
    text.check_range(range).ok()?;
    let line = text.line_range(text.offset_to_point(range.start).row)?;
    let content = text.slice(line.clone());
    Some((line, content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FindOptions, FindState};
    use pica_buffer::{Revision, Rope};

    #[test]
    fn dense_navigation_and_paint_never_expand_the_full_list() {
        let text = format!(
            "{}{}{}",
            " \r\n".repeat(87),
            "a猫🙂bb\r\n".repeat(2500),
            "\n".repeat(85)
        );
        let rope = Rope::from(text.as_str());
        let mut state = FindState::new();
        state
            .set_query(
                ".",
                FindOptions {
                    regex: true,
                    ..FindOptions::default()
                },
            )
            .expect("regex");
        let revision = Revision::new(2);
        state.search(&rope, revision);
        let expected = state.job().scan(&rope, || false).expect("complete");
        assert_eq!(state.match_count(), expected.len());
        let index = state.hits.index();
        assert_eq!(index.from(0).collect::<Vec<_>>(), expected);
        for n in (0..=text.len() + 1).step_by(13) {
            let offset = BufferOffset::new(n);
            assert_eq!(
                index.starts_before(offset),
                expected.partition_point(|r| r.start < offset)
            );
            assert_eq!(
                index.through(offset),
                expected.partition_point(|r| r.end <= offset)
            );
        }
        for i in (0..expected.len()).step_by(37) {
            let range = &expected[i];
            assert_eq!(state.match_at(i).as_ref(), Some(range));
            assert_eq!(state.select_next(range.start).as_ref(), Some(range));
            assert_eq!(state.select_previous(range.end).as_ref(), Some(range));
            state.sync_selection(range);
            assert_eq!(state.active(), Some(i));
            let hits = state.highlights(revision);
            assert_eq!(
                hits.paint_ranges(range).collect::<Vec<_>>(),
                [(range.clone(), true)]
            );
        }
        let last = expected.last().expect("matches");
        state.sync_selection(last);
        assert_eq!(
            state
                .highlights(revision)
                .paint_ranges(&(last.start.saturating_sub(1)..last.end))
                .count(),
            2
        );
        assert!(state.replace_active(&rope, "z").is_some());
        assert_eq!(state.select_next(rope.end()), expected.first().cloned());
        assert_eq!(
            state.select_previous(BufferOffset::ZERO),
            Some(last.clone())
        );
        assert_eq!(state.match_at(expected.len()), None);
        let d = state.hits.index().dense.as_ref().expect("compact");
        assert!(d.flat.get().is_none());
        assert!(
            d.starts.words.len() * 2 * size_of::<Word>() < expected.len() * size_of::<Hit>() / 4
        );
        assert_eq!(state.matches(), expected);
    }

    #[test]
    fn a_cancelled_dense_query_leaves_the_last_complete_results_in_place() {
        let mut state = FindState::new();
        state.set_query("x", FindOptions::default()).expect("query");
        let rev = Revision::new(1);
        state.search(&Rope::from("ax"), rev);
        state.select_next(BufferOffset::ZERO);
        let count = std::cell::Cell::new(0);
        assert!(!state.search_cancellable(
            &Rope::from("x".repeat(20_000).as_str()),
            Revision::new(2),
            || {
                count.set(count.get() + 1);
                count.get() > 10_000
            }
        ));
        assert_eq!(state.searched_revision(), Some(rev));
        assert_eq!(state.match_count(), 1);
        assert_eq!(state.active(), Some(0));
    }
}
