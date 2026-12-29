//! Global Quick Note Inbox (`Documents/Pica/Inbox`) CLI grammar (`pica inbox`).

use std::path::PathBuf;

use clap::{Args, Subcommand};

/// Arguments of `pica inbox`.
#[derive(Debug, Args)]
pub struct InboxArgs {
    /// Override the global Quick Note Inbox directory (defaults to settings or `Documents/Pica/Inbox`).
    #[arg(long, global = true, value_name = "DIR")]
    pub inbox_dir: Option<PathBuf>,
    /// Override the configuration directory used to read `general.inbox_directory`.
    #[arg(long, global = true, value_name = "DIR")]
    pub config_dir: Option<PathBuf>,
    /// Emit machine-readable JSON output.
    #[arg(long, global = true)]
    pub json: bool,
    /// Action to run on the global Quick Note Inbox.
    #[command(subcommand)]
    pub action: InboxAction,
}

/// Subcommands under `pica inbox`.
#[derive(Debug, Subcommand)]
pub enum InboxAction {
    /// List Markdown notes in the global Quick Note Inbox (sorted newest first).
    List(InboxListArgs),
    /// Read one Inbox note's Markdown content and metadata.
    Read(InboxReadArgs),
    /// Create a new timestamped Quick Note inside the global Inbox.
    New(InboxNewArgs),
    /// Move one Inbox note (with all referenced media/files) into a target workspace.
    Move(InboxMoveArgs),
    /// Merge one Inbox note (with all referenced media/files) into an existing workspace note.
    Merge(InboxMergeArgs),
}

/// Arguments of `pica inbox list`.
#[derive(Debug, Args)]
pub struct InboxListArgs {
    /// Exclude empty / whitespace-only placeholder notes.
    #[arg(long)]
    pub non_empty: bool,
    /// Limit the number of notes returned.
    #[arg(long, value_parser = super::positive)]
    pub limit: Option<usize>,
}

/// Arguments of `pica inbox read`.
#[derive(Debug, Args)]
pub struct InboxReadArgs {
    /// Relative path of the note inside the Inbox (from `pica inbox list`).
    pub path: String,
}

/// Arguments of `pica inbox new`.
#[derive(Debug, Args)]
pub struct InboxNewArgs {
    /// Optional H1 title prefixed to the new Inbox note.
    #[arg(long, allow_hyphen_values = true)]
    pub title: Option<String>,
    /// Optional Markdown body text (mutually exclusive with `--stdin`).
    #[arg(long, conflicts_with = "stdin", allow_hyphen_values = true)]
    pub body: Option<String>,
    /// Read the Markdown body from stdin.
    #[arg(long)]
    pub stdin: bool,
    /// Preview the filename and content without writing to disk.
    #[arg(long)]
    pub dry_run: bool,
}

/// Arguments of `pica inbox move`.
#[derive(Debug, Args)]
pub struct InboxMoveArgs {
    /// Relative path of the Inbox note to move (from `pica inbox list`).
    pub path: String,
    /// Destination workspace root directory.
    #[arg(long, value_name = "DIR")]
    pub workspace: PathBuf,
    /// Optional subdirectory inside `--workspace` (defaults to workspace root).
    #[arg(long, value_name = "SUBDIR", default_value = "")]
    pub dir: String,
    /// Optional destination filename (defaults to a title-based or source filename).
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Keep the original note in the Inbox instead of deleting it after verified commit.
    #[arg(long)]
    pub keep_source: bool,
    /// Fail instead of adding a numeric suffix (`-2`, `-3`, ...) if the destination filename exists.
    #[arg(long)]
    pub fail_if_exists: bool,
    /// Preview the handoff plan (assets, rewritten links, target path, blockers) without touching disk.
    #[arg(long)]
    pub dry_run: bool,
}

/// Arguments of `pica inbox merge`.
#[derive(Debug, Args)]
pub struct InboxMergeArgs {
    /// Relative path of the Inbox note to merge (from `pica inbox list`).
    pub path: String,
    /// Destination workspace root directory.
    #[arg(long, value_name = "DIR")]
    pub workspace: PathBuf,
    /// Relative path of the existing destination Markdown note inside `--workspace`.
    #[arg(long, value_name = "NOTE")]
    pub target: String,
    /// Optional heading title or slug inside `--target` under which to append the note.
    #[arg(long, value_name = "HEADING")]
    pub heading: Option<String>,
    /// Optional Markdown separator line inserted before the merged content (e.g. `---`).
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
    pub separator: Option<String>,
    /// Keep the original note in the Inbox instead of deleting it after verified merge.
    #[arg(long)]
    pub keep_source: bool,
    /// Preview the merge plan (assets, target note, section insertion, blockers) without touching disk.
    #[arg(long)]
    pub dry_run: bool,
}
