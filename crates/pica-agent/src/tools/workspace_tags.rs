//! `workspace_tags`: CST-based workspace tag inventory (frontmatter + inline
//! `#tag`s) with usage frequency counts so AI agents reuse canonical tags.

use std::collections::{BTreeMap, BTreeSet};

use pica_buffer::Rope;
use pica_markdown::SyntaxTree;
pub(crate) use pica_markdown::tags::DocumentTags;
use pica_workspace::{ScanCancel, WorkspaceSession};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Tool, ToolContext, ToolKind, parse_args};
use crate::error::ToolError;

pub(super) struct WorkspaceTags;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    prefix: Option<String>,
}

/// Aggregated statistics for one canonical tag across the workspace.
#[derive(Clone, Debug)]
pub(crate) struct TagStats {
    pub(crate) tag: String,
    pub(crate) count: usize,
    pub(crate) frontmatter_count: usize,
    pub(crate) inline_count: usize,
    pub(crate) documents: BTreeSet<String>,
}

/// Whole-workspace tag scan summary.
#[derive(Clone, Debug)]
pub(crate) struct WorkspaceTagReport {
    pub(crate) total_documents: usize,
    pub(crate) tags: Vec<TagStats>,
    pub(crate) skipped: Vec<String>,
}

impl Tool for WorkspaceTags {
    fn name(&self) -> &'static str {
        "workspace_tags"
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Read
    }

    fn call(&self, ctx: &mut ToolContext<'_>, args: Value) -> Result<Value, ToolError> {
        let snapshot = ctx.gate.workspace.snapshot();
        let root = ctx.gate.workspace.root().to_path_buf();
        run_workspace_tags_snapshot(&snapshot, &root, args)
    }
}

/// Executes `workspace_tags` directly against an immutable [`pica_workspace::WorkspaceSnapshot`]
/// off the UI thread.
pub(crate) fn run_workspace_tags_snapshot(
    snapshot: &pica_workspace::WorkspaceSnapshot,
    workspace_root: &std::path::Path,
    args: Value,
) -> Result<Value, ToolError> {
    let args: Args = parse_args(args)?;
    let report = collect_workspace_tags_snapshot(snapshot);
    let prefix = args
        .prefix
        .as_deref()
        .map(|p| p.trim().trim_start_matches('#').to_lowercase())
        .filter(|p| !p.is_empty());

    let mut tags: Vec<Value> = report
        .tags
        .iter()
        .filter(|stat| {
            prefix
                .as_deref()
                .is_none_or(|p| stat.tag.to_lowercase().starts_with(p))
        })
        .map(|stat| {
            let docs: Vec<&str> = stat.documents.iter().map(String::as_str).collect();
            json!({
                "tag": stat.tag,
                "count": stat.count,
                "document_count": stat.documents.len(),
                "frontmatter_count": stat.frontmatter_count,
                "inline_count": stat.inline_count,
                "documents": docs,
            })
        })
        .collect();

    let total_unique = tags.len();
    if let Some(limit) = args.limit {
        tags.truncate(limit);
    }

    Ok(json!({
        "workspace": workspace_root.display().to_string(),
        "total_documents": report.total_documents,
        "total_unique_tags": total_unique,
        "tags": tags,
        "skipped": report.skipped,
    }))
}

/// Scans all visible Markdown files in `workspace` (open in-memory buffers first,
/// then disk files) using `pica-markdown`'s CST — zero regex parsing.
pub(crate) fn collect_workspace_tags(workspace: &WorkspaceSession) -> WorkspaceTagReport {
    let snapshot = workspace.snapshot();
    collect_workspace_tags_snapshot(&snapshot)
}

fn collect_workspace_tags_snapshot(
    snapshot: &pica_workspace::WorkspaceSnapshot,
) -> WorkspaceTagReport {
    // Group case-insensitively while preserving the most-frequent canonical spelling.
    let mut by_key: BTreeMap<String, TagAccumulator> = BTreeMap::new();
    let mut total_documents = 0_usize;

    let skipped = snapshot.visit_markdown_documents(&ScanCancel::new(), |path, rope, syntax| {
        total_documents += 1;
        let doc_tags = extract_document_tags(syntax, rope);
        record_doc_tags(&mut by_key, path.as_str(), &doc_tags);
    });

    let mut tags: Vec<TagStats> = by_key.into_values().map(TagAccumulator::finish).collect();
    tags.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| b.documents.len().cmp(&a.documents.len()))
            .then_with(|| a.tag.cmp(&b.tag))
    });

    WorkspaceTagReport {
        total_documents,
        tags,
        skipped: skipped.into_iter().map(|p| p.as_str().to_owned()).collect(),
    }
}

/// Extracts frontmatter tags and CST inline `#tags` from one parsed document.
pub(crate) fn extract_document_tags(syntax: &SyntaxTree, text: &Rope) -> DocumentTags {
    pica_markdown::tags::extract_document_tags(syntax, text)
}

struct TagAccumulator {
    spellings: BTreeMap<String, usize>,
    count: usize,
    frontmatter_count: usize,
    inline_count: usize,
    documents: BTreeSet<String>,
}

impl TagAccumulator {
    fn finish(self) -> TagStats {
        let canonical = self
            .spellings
            .into_iter()
            .max_by(|(a_name, a_cnt), (b_name, b_cnt)| {
                a_cnt.cmp(b_cnt).then_with(|| b_name.cmp(a_name))
            })
            .map(|(name, _)| name)
            .unwrap_or_default();
        TagStats {
            tag: canonical,
            count: self.count,
            frontmatter_count: self.frontmatter_count,
            inline_count: self.inline_count,
            documents: self.documents,
        }
    }
}

fn record_doc_tags(
    map: &mut BTreeMap<String, TagAccumulator>,
    path: &str,
    doc_tags: &DocumentTags,
) {
    for tag in &doc_tags.frontmatter {
        let key = tag.to_lowercase();
        let entry = map.entry(key).or_insert_with(|| TagAccumulator {
            spellings: BTreeMap::new(),
            count: 0,
            frontmatter_count: 0,
            inline_count: 0,
            documents: BTreeSet::new(),
        });
        *entry.spellings.entry(tag.clone()).or_insert(0) += 1;
        entry.count += 1;
        entry.frontmatter_count += 1;
        entry.documents.insert(path.to_owned());
    }
    for tag in &doc_tags.inline {
        let key = tag.to_lowercase();
        let entry = map.entry(key).or_insert_with(|| TagAccumulator {
            spellings: BTreeMap::new(),
            count: 0,
            frontmatter_count: 0,
            inline_count: 0,
            documents: BTreeSet::new(),
        });
        *entry.spellings.entry(tag.clone()).or_insert(0) += 1;
        entry.count += 1;
        entry.inline_count += 1;
        entry.documents.insert(path.to_owned());
    }
}
