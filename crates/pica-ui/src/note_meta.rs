//! Shared Markdown note-title extraction backed by `WorkspaceCatalog` with a
//! bounded 2 KiB disk-head fallback and zero-I/O live `Rope` inspection for open notes.

use std::io::Read as _;
use std::path::Path;

use pica_buffer::{Bias, BufferOffset, TextSource as _};
use pica_workspace::{FileStamp, WorkspaceCatalog, WorkspacePath, WorkspaceSession};

/// Maximum bytes read from a closed Markdown file header when falling back off the catalog.
pub(crate) const NOTE_HEAD_BYTES: usize = 2048;

/// Reads up to `max_bytes` from the start of `path` as lossy UTF-8 (empty on I/O failure).
pub(crate) fn read_head_utf8(path: &Path, max_bytes: usize) -> String {
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let mut buf = vec![0u8; max_bytes];
    let n = file.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Resolves the H1/frontmatter title for a closed Markdown file, checking the
/// persistent `WorkspaceCatalog` first and falling back to a bounded 2 KiB read.
pub(crate) fn read_note_title(
    catalog: Option<&WorkspaceCatalog>,
    rel_path: &str,
    abs_path: &Path,
) -> Option<String> {
    if let Some(cat) = catalog
        && let Ok(meta) = std::fs::metadata(abs_path)
        && let Some(stamp) = FileStamp::from_metadata(&meta)
        && let Some(summary) = cat.get_markdown_summary(rel_path, stamp, 0)
    {
        return summary.title;
    }
    let head = read_head_utf8(abs_path, NOTE_HEAD_BYTES);
    pica_workspace::extract_markdown_title(&head)
}

/// Extracts the H1/frontmatter title directly from an open document's live `Rope`,
/// returning `None` if `path` is not currently open in `session`.
pub(crate) fn extract_open_doc_title(
    session: &WorkspaceSession,
    path: &WorkspacePath,
) -> Option<Option<String>> {
    let doc_id = session.find_open(path)?;
    let doc = session.document(doc_id)?;
    let text = doc.text();
    let end = text.clip_offset(BufferOffset::new(NOTE_HEAD_BYTES), Bias::Left);
    let head = text.slice(BufferOffset::ZERO..end);
    Some(pica_workspace::extract_markdown_title(&head))
}
